//! `obd2-descoberta`: descobre quais leituras da montadora (serviço 0x22,
//! "ler dado por identificador") a central do motor e a do câmbio respondem.
//! Veja `docs/DESCOBERTA-PIDS.md`.
//!
//! Só leitura: cada pergunta passa por [`Elm327::read_manufacturer`], que
//! aceita apenas os serviços 0x21 e 0x22, e o endereço vem de [`Central`],
//! que só conhece as duas centrais de 29 bits que o Onix 2022 usa. Nenhuma
//! pergunta abre sessão de diagnóstico, pede senha ou aciona peças.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use obd_core::ObdError;
use obd_core::elm327::{Addressing, Elm327};
use obd_core::response::{assemble_messages, check_errors, clean_lines, filter_responses};
use serde::Deserialize;

pub mod sim;

/// Identificador UDS padronizado para o chassi, excluído dos arquivos.
const DID_CHASSI: u16 = 0xF190;

/// Centrais que a ferramenta sabe perguntar. Motor e câmbio são os endereços
/// que o Onix 2022 respondeu nos ensaios de 04–05/12/2026 (motor) e os do
/// mesmo padrão da GM para o câmbio. [`Central::Outra`] é qualquer outro
/// endereço de 29 bits (`DAxx`), achado por [`procurar_centrais`]: carroceria,
/// direção, freios, painel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Central {
    Motor,
    Cambio,
    Outra(u8),
}

impl Central {
    /// As duas centrais da varredura padrão.
    pub const TODAS: [Central; 2] = [Central::Motor, Central::Cambio];

    fn unidade(self) -> u8 {
        match self {
            Central::Motor => 0x11,
            Central::Cambio => 0x18,
            Central::Outra(u) => u,
        }
    }

    /// Sigla usada no OBDb e nos arquivos: `DA11`, `DA18`, `DA40`...
    pub fn sigla(self) -> String {
        format!("DA{:02X}", self.unidade())
    }

    pub fn nome(self) -> String {
        match self {
            Central::Motor => "motor".into(),
            Central::Cambio => "câmbio".into(),
            Central::Outra(_) => self.sigla(),
        }
    }

    /// `DA11`, `da40` ou só `40`. O endereço do testador (F1) não vale.
    pub fn de_sigla(s: &str) -> Option<Self> {
        let s = s.trim();
        let hex = match s.get(..2) {
            Some(p) if p.eq_ignore_ascii_case("DA") && s.len() == 4 => &s[2..],
            _ if s.len() == 2 => s,
            _ => return None,
        };
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let u = u8::from_str_radix(hex, 16).ok()?;
        Some(match u {
            0xF1 => return None,
            0x11 => Central::Motor,
            0x18 => Central::Cambio,
            u => Central::Outra(u),
        })
    }

    pub fn endereco(self) -> Addressing {
        let unidade = format!("{:02X}", self.unidade());
        Addressing {
            header: format!("DA{unidade}F1"),
            receive: format!("18DAF1{unidade}"),
            flow_control: false,
        }
    }
}

/// O que a central disse sobre um identificador.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    /// Resposta positiva: os bytes depois do eco do identificador.
    Responde(Vec<u8>),
    /// Recusa 0x31 ("fora da faixa"): o identificador não existe.
    NaoExiste,
    /// Outra recusa (0x22 condições, 0x33 acesso, 0x7F sessão...): o
    /// identificador provavelmente existe, mas não responde agora.
    Condicao(u8),
    /// Nenhuma resposta.
    Silencio,
    /// Falha do adaptador ou da porta.
    Erro(String),
}

impl Resultado {
    /// Texto da coluna `resultado` e da coluna `dados` do arquivo.
    pub fn colunas(&self) -> (String, String) {
        match self {
            Resultado::Responde(b) => ("responde".into(), hex(b)),
            Resultado::NaoExiste => ("nao_existe".into(), String::new()),
            Resultado::Condicao(c) => (format!("condicao_{c:02X}"), String::new()),
            Resultado::Silencio => ("silencio".into(), String::new()),
            Resultado::Erro(e) => ("erro".into(), e.replace([';', '\n', '\r'], " ")),
        }
    }

    fn de_colunas(resultado: &str, dados: &str) -> Option<Self> {
        Some(match resultado {
            "responde" => Resultado::Responde(de_hex(dados)?),
            "nao_existe" => Resultado::NaoExiste,
            "silencio" => Resultado::Silencio,
            "erro" => Resultado::Erro(dados.into()),
            r => {
                let hex = r.strip_prefix("condicao_")?;
                if hex.len() != 2 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                Resultado::Condicao(u8::from_str_radix(hex, 16).ok()?)
            }
        })
    }

    /// Silêncio, erro e "aguarde" (0x78) são perguntados de novo quando a
    /// varredura continua.
    pub fn definitivo(&self) -> bool {
        !matches!(
            self,
            Resultado::Silencio | Resultado::Erro(_) | Resultado::Condicao(0x78)
        )
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

fn de_hex(s: &str) -> Option<Vec<u8>> {
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) || !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Pergunta um identificador a uma central pelo caminho normal do núcleo.
/// A recusa 0x78 ("aguarde") é perguntada de novo uma vez.
pub fn perguntar(elm: &mut Elm327, central: Central, did: u16) -> Resultado {
    let endereco = central.endereco();
    let mut aguardou = false;
    loop {
        return match elm.read_manufacturer(&endereco, 0x22, &did.to_be_bytes()) {
            Ok(dados) => Resultado::Responde(dados),
            Err(e) => match de_erro(e) {
                Resultado::Condicao(0x78) if !aguardou => {
                    aguardou = true;
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
                r => r,
            },
        };
    }
}

fn de_erro(e: ObdError) -> Resultado {
    match e {
        ObdError::NegativeResponse(0x31) => Resultado::NaoExiste,
        ObdError::NegativeResponse(c) => Resultado::Condicao(c),
        ObdError::NoData | ObdError::Timeout => Resultado::Silencio,
        e => Resultado::Erro(e.to_string()),
    }
}

/// Identificador que toda central de diagnóstico tem (sessão ativa).
/// Serve só para saber quem responde: o conteúdo nunca é guardado.
const DID_SESSAO: u16 = 0xF186;

/// Endereços que a ferramenta não pergunta: o do testador (F1).
fn endereco_valido(u: u8) -> bool {
    u != 0xF1
}

/// Descobre quais centrais existem no carro. Pergunta o identificador `F186`
/// (só leitura) a cada endereço `DA00`..`DAFF` e anota quem respondeu, mesmo
/// com recusa: uma recusa também prova que a central existe. Guarda só o
/// endereço e o tipo de resposta, nunca os bytes.
///
/// `progresso` recebe quantos endereços já foram perguntados (de 256).
/// Para quando `parar` fica verdadeiro.
pub fn procurar_centrais(
    elm: &mut Elm327,
    parar: &AtomicBool,
    mut progresso: impl FnMut(usize),
) -> Vec<(u8, String)> {
    let mut achadas = Vec::new();
    for (i, u) in (0..=0xFFu8).filter(|&u| endereco_valido(u)).enumerate() {
        if parar.load(Ordering::Relaxed) {
            break;
        }
        progresso(i);
        let tipo = match perguntar(elm, Central::Outra(u), DID_SESSAO) {
            // Os bytes da resposta são descartados de propósito.
            Resultado::Responde(_) => "responde".to_string(),
            Resultado::NaoExiste => "recusou_31".to_string(),
            Resultado::Condicao(c) => format!("condicao_{c:02X}"),
            Resultado::Silencio | Resultado::Erro(_) => {
                if elm.link_lost() {
                    break;
                }
                continue;
            }
        };
        if elm.link_lost() {
            break;
        }
        achadas.push((u, tipo));
    }
    achadas
}

/// Faz as perguntas, pelo caminho rápido quando dá.
///
/// Caminho rápido: com o endereço da central já ajustado, manda `22xxxx1`.
/// O dígito final diz ao ELM327 que só uma resposta virá, e ele entrega
/// assim que ela chega, sem esperar o tempo limite (no Onix, 50 ms → 16 ms
/// por pedido no teste de velocidade de 01/12/2026). O texto passa pelo
/// filtro de leitura do programa ([`Elm327::raw_command`]). Se o adaptador
/// não entende o dígito (`?`), a ferramenta volta ao caminho normal.
pub struct Perguntador {
    pub rapido: bool,
    /// Central cujo endereço está ajustado no adaptador agora.
    pronto: Option<Central>,
}

impl Perguntador {
    pub fn novo(rapido: bool) -> Self {
        Self {
            rapido,
            pronto: None,
        }
    }

    pub fn perguntar(&mut self, elm: &mut Elm327, central: Central, did: u16) -> Resultado {
        if self.rapido && self.pronto == Some(central) {
            match rapido(elm, did) {
                Rapido::Resultado(Resultado::Condicao(0x78)) => {
                    std::thread::sleep(Duration::from_millis(300));
                    if let Err(e) = elm.battery_voltage() {
                        self.pronto = None;
                        return de_erro(e);
                    }
                    return match elm.read_manufacturer(
                        &central.endereco(),
                        0x22,
                        &did.to_be_bytes(),
                    ) {
                        Ok(bytes) => Resultado::Responde(bytes),
                        Err(e) => {
                            self.pronto = None;
                            de_erro(e)
                        }
                    };
                }
                Rapido::Resultado(Resultado::Erro(e)) => {
                    self.pronto = None;
                    return Resultado::Erro(e);
                }
                Rapido::Resultado(r) => return r,
                Rapido::MultiframeIncompleto => {
                    // Resposta multi-frame cortada pelo dígito '1': refaz sem '1'
                    // mantendo o modo rápido ativo para os próximos DIDs curtos.
                }
                Rapido::Recusado => self.rapido = false,
            }
        }
        let r = perguntar(elm, central, did);
        // Só uma resposta da central prova que o endereço ficou ajustado
        // (um silêncio pode vir de um ATSH/ATCRA que falhou no meio).
        let respondeu = matches!(
            r,
            Resultado::Responde(_) | Resultado::NaoExiste | Resultado::Condicao(_)
        );
        self.pronto = respondeu.then_some(central);
        r
    }

    /// Uma leitura padrão desfaz o endereço da central.
    pub fn esquecer(&mut self) {
        self.pronto = None;
    }
}

enum Rapido {
    Resultado(Resultado),
    /// O adaptador não aceitou o dígito (`?`).
    Recusado,
    /// O dígito `'1'` cortou uma resposta ISO-TP multi-frame no primeiro quadro.
    MultiframeIncompleto,
}

/// Detecta sinais de início de resposta ISO-TP multi-frame nas linhas brutas:
/// linha de tamanho de 3 dígitos hex (`00C`, `014`), quadro indexado (`0: 62...`)
/// ou PCI de primeiro quadro (`10 xx` com ou sem cabeçalho CAN).
fn parece_multiframe(linhas: &[String]) -> bool {
    linhas.iter().any(|linha| {
        let trimmed = linha.trim();
        if let Some((idx, rest)) = trimmed.split_once(':') {
            let idx = idx.trim();
            if idx.len() == 1
                && u8::from_str_radix(idx, 16) == Ok(0)
                && rest.bytes().any(|b| b.is_ascii_hexdigit())
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || b.is_ascii_whitespace())
            {
                return true;
            }
        }
        let compact: String = trimmed
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        if compact.is_empty() || !compact.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        // Linha de tamanho ISO-TP (3 dígitos hex, ex.: "00C", "014").
        if compact.len() == 3 {
            return usize::from_str_radix(&compact, 16).is_ok_and(|n| n > 0);
        }
        // Primeiro quadro ISO-TP sem cabeçalho (`10 0C 62 ...`).
        if compact.len() >= 4
            && compact.len().is_multiple_of(2)
            && u8::from_str_radix(&compact[..2], 16).is_ok_and(|pci| pci >> 4 == 1)
        {
            return true;
        }
        // Primeiro quadro com cabeçalho CAN 11-bit (`7E8 10 0C 62 ...`).
        if compact.len() >= 7
            && !compact.len().is_multiple_of(2)
            && u16::from_str_radix(&compact[..3], 16).is_ok_and(|id| id <= 0x7FF)
            && u8::from_str_radix(&compact[3..5], 16).is_ok_and(|pci| pci >> 4 == 1)
        {
            return true;
        }
        // Primeiro quadro com cabeçalho CAN 29-bit (`18DAF111 10 0C 62 ...`).
        compact.len() >= 12
            && compact.len().is_multiple_of(2)
            && u32::from_str_radix(&compact[..8], 16).is_ok_and(|id| id <= 0x1FFF_FFFF)
            && u8::from_str_radix(&compact[8..10], 16).is_ok_and(|pci| pci >> 4 == 1)
    })
}

fn rapido(elm: &mut Elm327, did: u16) -> Rapido {
    let cmd = format!("22{did:04X}1");
    let bruto = match elm.raw_command(&cmd, Duration::from_millis(1_000)) {
        Ok(t) => t,
        Err(e) => return Rapido::Resultado(de_erro(e)),
    };
    let linhas = clean_lines(&bruto, &cmd);
    match check_errors(&linhas) {
        Err(ObdError::UnknownCommand) => return Rapido::Recusado,
        Err(e) => return Rapido::Resultado(de_erro(e)),
        Ok(()) => {}
    }
    let eco = did.to_be_bytes();
    match filter_responses(assemble_messages(&linhas), 0x22, &eco) {
        // Resposta só com o eco, sem dados: igual ao caminho normal.
        Ok(m) if m[0].len() <= 1 + eco.len() => Rapido::Resultado(Resultado::Silencio),
        Ok(m) => Rapido::Resultado(Resultado::Responde(m[0][1 + eco.len()..].to_vec())),
        Err(ObdError::NoData) if parece_multiframe(&linhas) => Rapido::MultiframeIncompleto,
        Err(e) => Rapido::Resultado(de_erro(e)),
    }
}

/// Uma linha do arquivo da varredura: `DA11;005C;responde;7B`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linha {
    pub central: Central,
    pub did: u16,
    pub resultado: Resultado,
}

pub const CABECALHO: &str = "central;did;resultado;dados";

impl Linha {
    pub fn texto(&self) -> String {
        let (r, d) = self.resultado.colunas();
        format!("{};{:04X};{r};{d}", self.central.sigla(), self.did)
    }

    pub fn de_texto(l: &str) -> Option<Self> {
        let mut c = l.split(';');
        let central = Central::de_sigla(c.next()?)?;
        let id = c.next()?;
        if !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let did = u16::from_str_radix(id, 16).ok()?;
        let codigo = c.next()?;
        let dados = c.next()?;
        let resultado = Resultado::de_colunas(codigo, dados)?;
        if c.next().is_some() || id.len() != 4 || did == DID_CHASSI {
            return None;
        }
        match &resultado {
            Resultado::Responde(b) if b.is_empty() => return None,
            Resultado::Condicao(_) if codigo.len() != "condicao_00".len() => return None,
            Resultado::NaoExiste | Resultado::Silencio | Resultado::Condicao(_)
                if !dados.is_empty() =>
            {
                return None;
            }
            _ => {}
        }
        Some(Self {
            central,
            did,
            resultado,
        })
    }
}

/// Lê o corpo após o cabeçalho de uma varredura com procedência válida.
pub fn ler_varredura(texto: &str) -> Result<Vec<Linha>, String> {
    let linhas = texto
        .lines()
        .enumerate()
        .map(|(i, linha)| {
            Linha::de_texto(linha).ok_or_else(|| format!("linha {} do CSV é inválida.", i + 3))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(mesclar_varredura(linhas))
}

/// Uma pergunta repetida vale pela última resposta da mesma central.
pub fn mesclar_varredura(linhas: impl IntoIterator<Item = Linha>) -> Vec<Linha> {
    let mut posicao: HashMap<(Central, u16), usize> = HashMap::new();
    let mut out: Vec<Linha> = Vec::new();
    for l in linhas {
        match posicao.get(&(l.central, l.did)) {
            Some(&i) => out[i] = l,
            None => {
                posicao.insert((l.central, l.did), out.len());
                out.push(l);
            }
        }
    }
    out
}

/// Identificadores com resposta definitiva numa central (não precisam ser
/// perguntados de novo).
pub fn feitos(linhas: &[Linha], central: Central) -> HashSet<u16> {
    linhas
        .iter()
        .filter(|l| l.central == central && l.resultado.definitivo())
        .map(|l| l.did)
        .collect()
}

#[derive(Debug, Clone, Deserialize)]
pub struct Hipotese {
    pub fonte: String,
    pub nome: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Candidata {
    pub central: String,
    pub did: String,
    pub hipoteses: Vec<Hipotese>,
}

#[derive(Deserialize)]
struct Catalogo {
    candidatas: Vec<Candidata>,
}

fn catalogo() -> &'static [Candidata] {
    static CACHE: std::sync::OnceLock<Vec<Candidata>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            serde_json::from_str::<Catalogo>(include_str!("../data/candidatas_gm.json"))
                .expect("candidatas_gm.json é válido")
                .candidatas
        })
        .as_slice()
}

/// Candidatas do OBDb (gerado por `tools/obdb_gm_dids.py`).
pub fn candidatas() -> Vec<Candidata> {
    catalogo().to_vec()
}

/// Nome que o OBDb dá a um identificador, quando tem.
pub fn nome_obdb(central: Central, did: u16) -> Option<String> {
    let did = format!("{did:04X}");
    let sigla = central.sigla();
    catalogo()
        .iter()
        .find(|c| c.central == sigla && c.did == did)
        .and_then(|c| c.hipoteses.first())
        .map(|h| h.nome.clone())
}

/// Ordem das perguntas: primeiro as candidatas do OBDb dessa central, depois
/// a faixa pedida (`None` = só as candidatas), sem repetir nem refazer o que
/// já tem resposta definitiva.
pub fn ordem(central: Central, faixa: Option<(u16, u16)>, feitos: &HashSet<u16>) -> Vec<u16> {
    let mut vistos = feitos.clone();
    let mut out = Vec::new();
    let sigla = central.sigla();
    let cand = catalogo()
        .iter()
        .filter(|c| c.central == sigla)
        .filter_map(|c| u16::from_str_radix(&c.did, 16).ok());
    let resto = faixa.into_iter().flat_map(|(a, b)| a..=b);
    for did in cand.chain(resto) {
        if did != DID_CHASSI && vistos.insert(did) {
            out.push(did);
        }
    }
    out
}

/// Como a varredura terminou.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fim {
    Terminou,
    /// A pessoa pediu para parar (Enter).
    Parada,
    /// O carro deixou de responder até a rotação padrão: a ferramenta para.
    CarroNaoResponde,
}

/// A cada quantas perguntas a ferramenta confere se o motor continua
/// respondendo a leitura padrão de rotação.
pub const CHECAGEM_A_CADA: usize = 200;

/// Silêncios seguidos que levam a uma checagem antecipada.
const SILENCIOS_PARA_CHECAR: usize = 3;

/// O carro ainda responde à rotação padrão (`010C`)?
pub fn carro_responde(elm: &mut Elm327, p: &mut Perguntador) -> bool {
    p.esquecer();
    (0..2).any(|_| elm.read_pid(0x0C).is_ok())
}

/// Pergunta cada identificador de `dids`, anota cada resposta assim que chega
/// (`anotar`) e para sozinha se o carro deixar de responder.
pub fn varrer(
    elm: &mut Elm327,
    p: &mut Perguntador,
    central: Central,
    dids: &[u16],
    parar: &AtomicBool,
    mut anotar: impl FnMut(&Linha) -> std::io::Result<()>,
    mut progresso: impl FnMut(usize, usize),
) -> Result<Fim, String> {
    let mut silencios = 0;
    for (i, &did) in dids.iter().enumerate() {
        if parar.load(Ordering::Relaxed) {
            return Ok(Fim::Parada);
        }
        let resultado = p.perguntar(elm, central, did);
        if elm.link_lost() {
            return Err("conexão perdida durante a varredura".into());
        }
        silencios = if !matches!(resultado, Resultado::Silencio | Resultado::Erro(_)) {
            0
        } else {
            silencios + 1
        };
        let linha = Linha {
            central,
            did,
            resultado,
        };
        anotar(&linha).map_err(|e| format!("não consegui gravar o arquivo: {e}"))?;
        let feitas = i + 1;
        if (feitas % CHECAGEM_A_CADA == 0 || silencios >= SILENCIOS_PARA_CHECAR)
            && !carro_responde(elm, p)
        {
            return Ok(Fim::CarroNaoResponde);
        }
        if silencios >= SILENCIOS_PARA_CHECAR {
            silencios = 0;
        }
        progresso(feitas, dids.len());
    }
    Ok(Fim::Terminou)
}

/// Leituras padrão gravadas junto com as da montadora, para comparar:
/// rotação, água, ar, MAP, velocidade, tensão do módulo, borboleta, carga,
/// avanço, pressão barométrica, ar ambiente, fluxo de ar.
pub const PIDS_PADRAO: &[u8] = &[
    0x0C, 0x05, 0x0F, 0x0B, 0x0D, 0x42, 0x11, 0x04, 0x0E, 0x33, 0x46, 0x10,
];

/// Uma volta da gravação: lê as leituras padrão (de 6 em 6) e cada
/// identificador da lista. Cada valor vira uma linha `ms;origem;chave;valor`.
pub fn rodada(
    elm: &mut Elm327,
    p: &mut Perguntador,
    pids: &[u8],
    dids: &[(Central, u16)],
    inicio: Instant,
) -> Vec<String> {
    let ms = || inicio.elapsed().as_millis();
    let mut out = Vec::new();
    p.esquecer();
    for grupo in pids.chunks(6) {
        if elm.link_lost() {
            return out;
        }
        if let Ok(v) = elm.read_live_pids(grupo) {
            for (chave, valor, _) in v {
                out.push(format!("{};pid;{chave};{valor}", ms()));
            }
        }
    }
    for &(central, did) in dids {
        if elm.link_lost() {
            return out;
        }
        let (r, d) = p.perguntar(elm, central, did).colunas();
        let valor = if r == "responde" { d } else { format!("-{r}") };
        out.push(format!("{};{};{did:04X};{valor}", ms(), central.sigla()));
    }
    out
}

/// Resumo legível da varredura: quantos de cada tipo, e a lista dos que
/// responderam, com o nome do OBDb quando há.
pub fn resumo(linhas: &[Linha]) -> String {
    let mut t = String::new();
    let mut centrais: Vec<Central> = Vec::new();
    for l in linhas {
        if !centrais.contains(&l.central) {
            centrais.push(l.central);
        }
    }
    centrais.sort_by_key(|c| (c.unidade() != 0x11, c.unidade() != 0x18, c.unidade()));
    for central in centrais {
        let da: Vec<&Linha> = linhas.iter().filter(|l| l.central == central).collect();
        if da.is_empty() {
            continue;
        }
        let conta = |f: fn(&Resultado) -> bool| da.iter().filter(|l| f(&l.resultado)).count();
        let responde = conta(|r| matches!(r, Resultado::Responde(_)));
        let condicao = conta(|r| matches!(r, Resultado::Condicao(c) if *c != 0x78));
        let pendente = conta(|r| matches!(r, Resultado::Condicao(0x78)));
        let silencio = conta(|r| matches!(r, Resultado::Silencio | Resultado::Erro(_)));
        if pendente > 0 {
            let _ = writeln!(
                t,
                "Central do {} ({}): {} perguntas, {responde} responderam, {condicao} existem mas não responderam agora, {pendente} pendentes (0x78), {silencio} sem resposta.",
                central.nome(),
                central.sigla(),
                da.len()
            );
        } else {
            let _ = writeln!(
                t,
                "Central do {} ({}): {} perguntas, {responde} responderam, {condicao} existem mas não responderam agora, {silencio} sem resposta.",
                central.nome(),
                central.sigla(),
                da.len()
            );
        }
        for l in &da {
            if let Resultado::Responde(b) = &l.resultado {
                let nome = nome_obdb(central, l.did)
                    .map(|n| format!("  (OBDb: {n})"))
                    .unwrap_or_default();
                let _ = writeln!(t, "  22 {:04X} = {}{nome}", l.did, hex(b));
            }
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enderecos_sao_os_do_onix() {
        let m = Central::Motor.endereco();
        assert_eq!(
            (m.header.as_str(), m.receive.as_str()),
            ("DA11F1", "18DAF111")
        );
        let c = Central::Cambio.endereco();
        assert_eq!(
            (c.header.as_str(), c.receive.as_str()),
            ("DA18F1", "18DAF118")
        );
    }

    #[test]
    fn linha_vai_e_volta() {
        for r in [
            Resultado::Responde(vec![0x7B, 0x00]),
            Resultado::NaoExiste,
            Resultado::Condicao(0x22),
            Resultado::Silencio,
        ] {
            let l = Linha {
                central: Central::Cambio,
                did: 0x1940,
                resultado: r,
            };
            assert_eq!(Linha::de_texto(&l.texto()), Some(l));
        }
        assert_eq!(Linha::de_texto(CABECALHO), None);
        assert_eq!(Linha::de_texto("# comentário"), None);
        assert_eq!(Linha::de_texto("DA11;005C;responde;7"), None);
    }

    #[test]
    fn continua_de_onde_parou() {
        let texto = "DA11;0001;nao_existe;\nDA11;0002;silencio;\nDA11;0003;responde;01\nDA18;0001;nao_existe;\n";
        let linhas = ler_varredura(texto).unwrap();
        let f = feitos(&linhas, Central::Motor);
        // O silêncio é perguntado de novo; o câmbio não conta para o motor.
        assert_eq!(f, HashSet::from([0x0001, 0x0003]));
        // A mesma pergunta repetida vale pela última resposta.
        let de_novo = ler_varredura(&format!(
            "{texto}DA11;0002;responde;05\nDA11;0004;condicao_78;\n"
        ))
        .unwrap();
        assert_eq!(de_novo.len(), 5);
        assert_eq!(de_novo[1].resultado, Resultado::Responde(vec![5]));
        assert!(
            !feitos(&de_novo, Central::Motor).contains(&0x0004),
            "0x78 é perguntado de novo"
        );
        let o = ordem(Central::Motor, Some((0x0000, 0x0004)), &f);
        assert!(o.ends_with(&[0x0000, 0x0002, 0x0004]));
        assert!(!o.contains(&0x0001) && !o.contains(&0x0003));
    }

    #[test]
    fn candidatas_vem_primeiro_e_sem_repetir() {
        let o = ordem(Central::Motor, Some((0x0000, 0xFFFF)), &HashSet::new());
        assert_eq!(o.len(), 0xFFFF);
        assert!(!o.contains(&DID_CHASSI));
        // A temperatura do óleo, já conferida no Onix, é candidata do OBDb.
        let pos = o.iter().position(|&d| d == 0x005C).unwrap();
        assert!(pos < 200, "005C deveria vir entre as candidatas");
        let so = ordem(Central::Cambio, None, &HashSet::new());
        assert!(!so.is_empty() && so.len() < 50);
        assert!(so.contains(&0x1940));
    }

    #[test]
    fn nome_vem_do_obdb() {
        assert!(nome_obdb(Central::Motor, 0x005C).unwrap().contains("oil"));
        assert_eq!(nome_obdb(Central::Motor, 0xABCD), None);
    }

    #[test]
    fn hex_sem_sinal() {
        assert!(Central::de_sigla("+1").is_none());
        assert!(de_hex("+1").is_none());
        assert!(Linha::de_texto("DA11;+001;responde;01").is_none());
    }
    #[test]
    fn resposta_pendente_ressincroniza_antes_de_repetir() {
        use obd_core::transport::scripted::ScriptedTransport;
        let t = ScriptedTransport::new()
            .expect("ATSHDA11F1", "OK\r>")
            .expect("ATCRA18DAF111", "OK\r>")
            .expect("22005C", "62 00 5C 7B\r>")
            .expect("2212341", "7F 22 78\r>")
            .expect("ATRV", "12.4V\r>")
            .expect("221234", "62 12 34 AA\r>");
        let mut elm = Elm327::new(Box::new(t), Default::default());
        elm.info.protocol_number = "7".into();
        let mut p = Perguntador::novo(true);
        assert_eq!(
            p.perguntar(&mut elm, Central::Motor, 0x005C),
            Resultado::Responde(vec![0x7B])
        );
        assert_eq!(
            p.perguntar(&mut elm, Central::Motor, 0x1234),
            Resultado::Responde(vec![0xAA])
        );
    }
    #[test]
    fn rapido_refaz_sem_digito_quando_multiframe_e_cortado_mas_mantem_silencio() {
        use obd_core::elm327::ElmConfig;
        use obd_core::transport::scripted::ScriptedTransport;

        // 1) Primeiro DID configura o endereço da central no Perguntador.
        // 2) Segundo DID (0x1234) em modo rápido (`2212341`) recebe só o 1º quadro
        //    ISO-TP cortado (`00A\r0: 62 12 34 AA BB CC\r>`): deve refazer sem `'1'`
        //    (`221234`) e retornar os 7 bytes completos, mantendo `p.rapido = true`.
        // 3) Terceiro DID (0x1235) em modo rápido recebe `NO DATA`: não deve refazer.
        let t = ScriptedTransport::new()
            .expect("ATSHDA11F1", "OK\r>")
            .expect("ATCRA18DAF111", "OK\r>")
            .expect("22005C", "62 00 5C 7B\r>")
            .expect("2212341", "00A\r0: 62 12 34 AA BB CC\r>")
            .expect("221234", "00A\r0: 62 12 34 AA BB CC\r1: DD EE FF 11\r>")
            .expect("2212351", "NO DATA\r>");
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        elm.info.protocol_number = "7".into();

        let mut p = Perguntador::novo(true);
        assert_eq!(
            p.perguntar(&mut elm, Central::Motor, 0x005C),
            Resultado::Responde(vec![0x7B])
        );
        assert_eq!(
            p.perguntar(&mut elm, Central::Motor, 0x1234),
            Resultado::Responde(vec![0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x11])
        );
        assert!(
            p.rapido,
            "modo rápido deve continuar ativo após multi-frame"
        );
        assert_eq!(
            p.perguntar(&mut elm, Central::Motor, 0x1235),
            Resultado::Silencio
        );

        // Testes diretos do detector de primeiro quadro ISO-TP.
        assert!(parece_multiframe(&[
            "00C".into(),
            "0: 62 12 34 01 02 03".into()
        ]));
        assert!(parece_multiframe(&["0: 62 12 34 01 02 03".into()]));
        assert!(parece_multiframe(&["10 0C 62 12 34 01 02 03".into()]));
        assert!(parece_multiframe(&["7E8 10 0C 62 12 34 01 02 03".into()]));
        assert!(!parece_multiframe(&["NO DATA".into()]));
        assert!(!parece_multiframe(&["62 12 34 01".into()]));
    }

    #[test]
    fn rapido_trata_banner_de_reinicio_como_erro_e_reconfigura_endereco() {
        use obd_core::elm327::ElmConfig;
        use obd_core::transport::Transport;
        use obd_core::transport::scripted::ScriptedTransport;
        use std::sync::{Arc, Mutex};

        struct RecordingTransport {
            inner: ScriptedTransport,
            sent: Arc<Mutex<Vec<String>>>,
        }

        impl Transport for RecordingTransport {
            fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
                self.sent
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(data).trim().to_string());
                self.inner.write_all(data)
            }
            fn read(&mut self, buf: &mut [u8], timeout: Duration) -> obd_core::Result<usize> {
                self.inner.read(buf, timeout)
            }
            fn describe(&self) -> String {
                "recording".into()
            }
        }

        // 1) Primeiro DID ajusta o endereço da central no Perguntador e no núcleo.
        // 2) Segundo DID em modo rápido recebe banner STN2120 (reinício do adaptador):
        //    deve retornar Resultado::Erro, esquecer `self.pronto` e invalidar o
        //    endereçamento em cache no núcleo.
        // 3) Terceiro DID deve efetivamente reenviar ATSH/ATCRA antes de 221235.
        let sent = Arc::new(Mutex::new(Vec::new()));
        let t = ScriptedTransport::new()
            .expect("ATSHDA11F1", "OK\r>")
            .expect("ATCRA18DAF111", "OK\r>")
            .expect("22005C", "62 00 5C 7B\r>")
            .expect("2212341", "STN2120 v5.6.5\r>")
            .expect("ATSHDA11F1", "OK\r>")
            .expect("ATCRA18DAF111", "OK\r>")
            .expect("221235", "62 12 35 AA\r>");
        let mut elm = Elm327::new(
            Box::new(RecordingTransport {
                inner: t,
                sent: sent.clone(),
            }),
            ElmConfig::default(),
        );
        elm.info.protocol_number = "7".into();

        let mut p = Perguntador::novo(true);
        assert_eq!(
            p.perguntar(&mut elm, Central::Motor, 0x005C),
            Resultado::Responde(vec![0x7B])
        );
        assert!(matches!(
            p.perguntar(&mut elm, Central::Motor, 0x1234),
            Resultado::Erro(_)
        ));
        assert!(p.pronto.is_none(), "reinício deve limpar endereço em cache");
        assert_eq!(
            p.perguntar(&mut elm, Central::Motor, 0x1235),
            Resultado::Responde(vec![0xAA])
        );
        assert_eq!(
            sent.lock().unwrap().as_slice(),
            [
                "ATSHDA11F1",
                "ATCRA18DAF111",
                "22005C",
                "2212341",
                "ATSHDA11F1",
                "ATCRA18DAF111",
                "221235",
            ],
            "após reinício, o núcleo deve reenviar ATSH e ATCRA antes do próximo DID"
        );
    }

    #[test]
    fn resumo_separa_resposta_pendente_78() {
        let linhas = vec![
            Linha {
                central: Central::Motor,
                did: 0x0001,
                resultado: Resultado::Responde(vec![0x01]),
            },
            Linha {
                central: Central::Motor,
                did: 0x0002,
                resultado: Resultado::Condicao(0x22),
            },
            Linha {
                central: Central::Motor,
                did: 0x0003,
                resultado: Resultado::Condicao(0x78),
            },
            Linha {
                central: Central::Motor,
                did: 0x0004,
                resultado: Resultado::Silencio,
            },
        ];
        let texto = resumo(&linhas);
        assert!(
            texto.contains("1 responderam, 1 existem mas não responderam agora, 1 pendentes (0x78), 1 sem resposta."),
            "resumo inesperado: {texto}"
        );
    }

    #[test]
    fn procurar_centrais_para_quando_link_lost() {
        use obd_core::elm327::ElmConfig;
        use obd_core::transport::Transport;
        struct PerdeConexao;
        impl Transport for PerdeConexao {
            fn write_all(&mut self, _: &[u8]) -> obd_core::Result<()> {
                Err(ObdError::Connection("cabo desligado".into()))
            }
            fn read(&mut self, _: &mut [u8], _: std::time::Duration) -> obd_core::Result<usize> {
                Err(ObdError::Connection("cabo desligado".into()))
            }
            fn describe(&self) -> String {
                "perde-conexao".into()
            }
        }
        let mut elm = Elm327::new(Box::new(PerdeConexao), ElmConfig::default());
        elm.info.protocol_number = "7".into();
        let parar = AtomicBool::new(false);
        let mut chamadas = 0usize;
        let achadas = procurar_centrais(&mut elm, &parar, |_| chamadas += 1);
        assert!(achadas.is_empty());
        assert_eq!(chamadas, 1, "deve parar logo após perder a conexão");
        assert!(elm.link_lost());
    }
}

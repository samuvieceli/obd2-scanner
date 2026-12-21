//! Teste das hipóteses de conexão do Onix (`--onix`).
//!
//! Na gravação de 09/12/2026 o painel caiu de 7 para 3,1 voltas por segundo
//! quando entraram as leituras da montadora (serviço 22): a cada volta o
//! programa troca o endereço do adaptador para a central do motor
//! (`ATSH DA11F1`, `ATCRA 18DAF111`) e depois volta ao endereço geral
//! (`ATSH DB33F1`, `ATCRA`). Este teste mede, no carro, várias maneiras de
//! ler o mesmo painel e compara voltas por segundo, leituras por segundo e
//! erros com a maneira atual.
//!
//! Só leitura (regras P1 e P2): pedidos do modo 01 e do serviço 22 (ler dado
//! por identificador) e comandos AT temporários de endereço (`ATSH` só para
//! endereços de diagnóstico, `ATCRA`, `ATH0/1`). Tudo passa pelo filtro do
//! núcleo ([`obd_core::safety`]) e por [`comando_permitido`]; no fim a
//! ferramenta manda `ATD` e `ATZ`, que desfazem tudo.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use obd_core::elm327::Elm327;
use obd_core::response::{assemble_messages, clean_lines};
use obd_core::safety::{check_terminal_command, normalize};
use obd_core::{ObdError, Result};
use serde::Serialize;

use crate::{Estatisticas, Pedido, UM_QUADRO, classificar, estatisticas, montar_grupos};

/// Parâmetros do modo 01 de um painel típico do Onix: `(PID, bytes)`.
/// Só entram os que o carro diz suportar.
pub const PIDS_PAINEL: &[(u8, usize)] = &[
    (0x0C, 2), // rotação
    (0x0D, 1), // velocidade
    (0x05, 1), // água
    (0x04, 1), // carga
    (0x11, 1), // acelerador
    (0x0B, 1), // pressão do coletor
    (0x0F, 1), // ar de admissão
    (0x06, 1), // correção curta
    (0x07, 1), // correção longa
    (0x0E, 1), // avanço
    (0x2F, 1), // nível do tanque
    (0x44, 2), // lambda pedida
    (0x33, 1), // pressão barométrica (para conferir o turbo calculado)
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Central {
    Motor,
    Cambio,
}

impl Central {
    pub fn cabecalho(self) -> &'static str {
        match self {
            Central::Motor => "DA11F1",
            Central::Cambio => "DA18F1",
        }
    }
    pub fn filtro(self) -> &'static str {
        match self {
            Central::Motor => "18DAF111",
            Central::Cambio => "18DAF118",
        }
    }
    pub fn sigla(self) -> &'static str {
        match self {
            Central::Motor => "11",
            Central::Cambio => "18",
        }
    }
}

/// PIDs do modo 01 que mudam devagar (temperaturas, nível): o programa os
/// lê a cada 1 s, como estes testes. Regra do dono (09/12/2026): o que tem
/// inércia pode ser lido mais devagar; o que é crítico e muda rápido
/// (turbo, rotação, carga, avanço, mistura) fica em toda volta.
pub const PIDS_LENTOS: &[u8] = &[0x05, 0x0F, 0x2F, 0x33];

/// Uma leitura da montadora no painel.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Did {
    pub central: Central,
    pub id: u16,
    /// Bytes de dados da resposta.
    pub bytes: usize,
    /// De quanto em quanto tempo o programa lê (0 = toda volta).
    pub intervalo_ms: u64,
    /// Muda devagar (temperatura, câmbio): pode ser lida menos vezes.
    pub lento: bool,
}

impl Did {
    pub fn chave(&self) -> String {
        format!("22{:04X}", self.id)
    }
}

/// As leituras da montadora do painel de 09/12 (pressão pedida, pressão do
/// turbo e óleo), mais a temperatura do câmbio, com os intervalos que o
/// programa usa hoje.
pub fn dids_padrao() -> Vec<Did> {
    vec![
        Did {
            central: Central::Motor,
            id: 0x328A,
            bytes: 2,
            intervalo_ms: 0,
            lento: false,
        },
        Did {
            central: Central::Motor,
            id: 0x20E3,
            bytes: 2,
            intervalo_ms: 0,
            lento: false,
        },
        Did {
            central: Central::Motor,
            id: 0x005C,
            bytes: 1,
            intervalo_ms: 1_000,
            lento: true,
        },
        Did {
            central: Central::Cambio,
            id: 0x1940,
            bytes: 1,
            intervalo_ms: 1_000,
            lento: true,
        },
    ]
}

/// Para onde vão as perguntas do serviço 22.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Endereco22 {
    /// Troca para a central e volta ao geral para o modo 01 (como hoje).
    Troca,
    /// Tudo, inclusive o modo 01, pelo endereço da central do motor.
    Motor,
    /// Pelo endereço geral (`DB33F1`), sem trocar nunca.
    Geral,
}

/// Uma maneira de ler o painel.
#[derive(Debug, Clone, Serialize)]
pub struct Estrategia {
    pub id: String,
    pub titulo: String,
    /// Ajustes temporários do adaptador durante a rodada (`ATAT2`,
    /// `ATST xx`); desfeitos no fim com `ATAT1` e `ATST32`.
    pub ajustes: Vec<&'static str>,
    pub endereco: Endereco22,
    /// Manda o filtro `ATCRA` junto com o cabeçalho.
    pub filtro: bool,
    /// Perfil salvo do Vgate + Onix: grupos do modo 01 que cabem numa
    /// mensagem só. Sem ele, até 6 PIDs por pergunta (modo padrão).
    pub grupos_curtos: bool,
    pub digito_01: bool,
    pub digito_22: bool,
    /// Vários DIDs da mesma central numa pergunta só (até 3).
    pub agrupar_22: bool,
    pub ler_22: bool,
    /// Intervalo mínimo das leituras rápidas do motor (turbo), por cima do
    /// padrão (0 = toda volta). Só referência: nunca recomendado.
    pub minimo_rapidos_ms: u64,
    /// Intervalo das leituras lentas do motor (modo 01 lento e óleo); o
    /// programa usa 1 s.
    pub lentos_ms: u64,
    /// Intervalo mínimo das leituras do câmbio (ms), por cima do padrão.
    pub minimo_cambio_ms: u64,
    /// DIDs que não são pedidos porque o programa pode calcular o valor
    /// (o `20E3` é a pressão do coletor `010B` menos a barométrica).
    pub calcula: Vec<u16>,
}

impl Estrategia {
    /// Lê o motor (turbo, óleo) menos vezes que o painel de hoje, ou nem lê
    /// o serviço 22: só referência, nunca recomendada (decisão do dono em
    /// 09/12/2026: o turbo fica na velocidade das outras leituras). Ler o
    /// câmbio mais devagar é aceito.
    pub fn le_menos(&self) -> bool {
        !self.ler_22 || self.minimo_rapidos_ms > 0
    }
}

fn est(id: &str, titulo: &str, endereco: Endereco22) -> Estrategia {
    Estrategia {
        id: id.into(),
        titulo: titulo.into(),
        ajustes: vec![],
        endereco,
        filtro: true,
        grupos_curtos: true,
        digito_01: true,
        digito_22: false,
        agrupar_22: false,
        ler_22: true,
        minimo_rapidos_ms: 0,
        lentos_ms: 1_000,
        minimo_cambio_ms: 0,
        calcula: vec![],
    }
}

/// As hipóteses, na ordem em que rodam. A primeira imita o programa atual.
pub fn estrategias() -> Vec<Estrategia> {
    use Endereco22::*;
    let mut v = vec![est(
        "atual",
        "Como o programa faz hoje: troca de endereço a cada volta, 22 sem dígito",
        Troca,
    )];
    let mut e = est(
        "sem_perfil",
        "Como hoje, mas sem o perfil salvo (até 6 PIDs por pergunta, sem dígito)",
        Troca,
    );
    e.grupos_curtos = false;
    e.digito_01 = false;
    v.push(e);
    let mut e = est("atual_digito22", "Como hoje + dígito 1 no 22", Troca);
    e.digito_22 = true;
    v.push(e);
    let mut e = est(
        "troca_sem_filtro",
        "Troca só o cabeçalho (sem ATCRA) + dígito 1 no 22",
        Troca,
    );
    e.filtro = false;
    e.digito_22 = true;
    v.push(e);
    let mut e = est(
        "agrupado",
        "Vários DIDs numa pergunta 22, sem dígito",
        Troca,
    );
    e.agrupar_22 = true;
    v.push(e);
    let mut e = est(
        "agrupado_digito",
        "Vários DIDs numa pergunta 22 + dígito 1",
        Troca,
    );
    e.agrupar_22 = true;
    e.digito_22 = true;
    v.push(e);
    let mut e = est(
        "motor",
        "Tudo pelo endereço do motor (DA11F1), inclusive o modo 01, + dígito 1",
        Motor,
    );
    e.digito_22 = true;
    v.push(e);
    let mut e = est(
        "motor_sem_filtro",
        "Tudo pelo endereço do motor, sem ATCRA, + dígito 1",
        Motor,
    );
    e.filtro = false;
    e.digito_22 = true;
    v.push(e);
    let mut e = est(
        "motor_agrupado",
        "Tudo pelo endereço do motor + DIDs agrupados, sem dígito no 22",
        Motor,
    );
    e.agrupar_22 = true;
    v.push(e);
    v.push(est(
        "geral",
        "22 pelo endereço geral (DB33F1), sem trocar nunca, sem dígito",
        Geral,
    ));
    let mut e = est(
        "geral_digito",
        "22 pelo endereço geral, sem trocar nunca, + dígito 1",
        Geral,
    );
    e.digito_22 = true;
    v.push(e);
    let mut e = est("cambio_devagar", "Como hoje, câmbio só a cada 5 s", Troca);
    e.minimo_cambio_ms = 5_000;
    v.push(e);
    let mut e = est(
        "turbo_devagar",
        "Como hoje, turbo e óleo só a cada 1 s (só referência, não recomendada)",
        Troca,
    );
    e.minimo_rapidos_ms = 1_000;
    v.push(e);
    // Pressão do turbo calculada (010B menos barométrica), sem pedir 20E3:
    // o turbo continua em toda volta, pelo modo 01.
    for (base, id) in [
        ("atual", "turbo_calculado"),
        ("motor", "motor_turbo_calculado"),
        ("geral_digito", "geral_digito_turbo_calculado"),
    ] {
        if let Some(b) = v.iter().find(|e| e.id == base) {
            let mut e = b.clone();
            e.id = id.into();
            e.titulo = format!(
                "{} + pressão do turbo calculada (010B menos barométrica), sem pedir 22 20E3",
                b.titulo
            );
            e.calcula = vec![0x20E3];
            v.push(e);
        }
    }
    let mut e = est(
        "lentos_devagar",
        "Como hoje, itens lentos (água, ar, tanque, óleo, câmbio) a cada 5 s; turbo e o resto em toda volta",
        Troca,
    );
    e.lentos_ms = 5_000;
    e.minimo_cambio_ms = 5_000;
    v.push(e);
    // Combinações das ideias mais promissoras com os itens lentos devagar.
    for base in ["motor", "geral_digito", "troca_sem_filtro"] {
        if let Some(b) = v.iter().find(|e| e.id == base) {
            let mut e = b.clone();
            e.id = format!("{base}_lentos_devagar");
            e.titulo = format!("{} + itens lentos a cada 5 s", b.titulo);
            e.lentos_ms = 5_000;
            e.minimo_cambio_ms = 5_000;
            v.push(e);
        }
    }
    let mut e = est(
        "so_modo01",
        "Só o modo 01, sem 22 (teto de velocidade)",
        Troca,
    );
    e.ler_22 = false;
    v.push(e);
    v.extend(sem_perfil(&v));
    v
}

/// As mesmas ideias sem o perfil salvo (até 6 PIDs por pergunta, nenhum
/// dígito), mais ajustes do tempo de espera do adaptador, que só fazem
/// diferença quando não há dígito.
fn sem_perfil(com: &[Estrategia]) -> Vec<Estrategia> {
    let ideias = [
        "troca_sem_filtro",
        "agrupado",
        "motor",
        "motor_sem_filtro",
        "motor_agrupado",
        "geral",
        "cambio_devagar",
        "lentos_devagar",
        "turbo_devagar",
        "so_modo01",
    ];
    let tirar = |e: &Estrategia, id: String, titulo: String| {
        let mut x = e.clone();
        x.id = id;
        x.titulo = titulo;
        x.grupos_curtos = false;
        x.digito_01 = false;
        x.digito_22 = false;
        x
    };
    let mut v = Vec::new();
    for e in com.iter().filter(|e| ideias.contains(&e.id.as_str())) {
        let titulo = e
            .titulo
            .replace(" + dígito 1 no 22", "")
            .replace(", + dígito 1", "")
            .replace(" + dígito 1", "")
            .replace(", sem dígito no 22", "")
            .replace(", sem dígito", "");
        v.push(tirar(
            e,
            format!("sp_{}", e.id),
            format!("SEM PERFIL: {titulo}"),
        ));
    }
    let atual = &com[0];
    let mut add = |base: &Estrategia, id: &str, titulo: &str, ajustes: Vec<&'static str>| {
        let mut x = tirar(base, id.into(), titulo.into());
        x.ajustes = ajustes;
        v.push(x);
    };
    add(
        atual,
        "sp_espera_curta",
        "SEM PERFIL: como hoje, com espera adaptativa agressiva (ATAT2)",
        vec!["ATAT2"],
    );
    add(
        atual,
        "sp_espera_fixa",
        "SEM PERFIL: como hoje, com espera fixa de 60 ms (ATAT0 + ATST0F)",
        vec!["ATAT0", "ATST0F"],
    );
    if let Some(m) = com.iter().find(|e| e.id == "motor") {
        add(
            m,
            "sp_motor_espera_curta",
            "SEM PERFIL: tudo pelo endereço do motor, com ATAT2",
            vec!["ATAT2"],
        );
    }
    if let Some(g) = com.iter().find(|e| e.id == "geral") {
        add(
            g,
            "sp_geral_espera_curta",
            "SEM PERFIL: 22 pelo endereço geral, com ATAT2",
            vec!["ATAT2"],
        );
    }
    v
}

/// O que a ferramenta aceita mandar neste teste, além do filtro do núcleo:
/// modo 01 (1 a 6 PIDs), serviço 22 com 1 a 3 DIDs, cada um com dígito
/// opcional, e os comandos AT de endereço e de cabeçalhos.
pub fn comando_permitido(cmd: &str) -> bool {
    let c = normalize(cmd);
    if check_terminal_command(&c).is_err() {
        return false;
    }
    if let Some(at) = c.strip_prefix("AT") {
        let espera = matches!(at, "AT0" | "AT1" | "AT2")
            || at
                .strip_prefix("ST")
                .is_some_and(|h| h.len() == 2 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        return espera
            || matches!(at, "H0" | "H1" | "CRA" | "SHDB33F1")
            || matches!(at, "SHDA11F1" | "SHDA18F1" | "CRA18DAF111" | "CRA18DAF118");
    }
    if !c.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let base = if c.len() % 2 == 1 {
        let d = c.as_bytes()[c.len() - 1];
        if !(b'1'..=b'9').contains(&d) {
            return false;
        }
        &c[..c.len() - 1]
    } else {
        &c[..]
    };
    (base.starts_with("01") && (4..=14).contains(&base.len()))
        || (base.starts_with("22") && matches!(base.len(), 6 | 10 | 14))
}

/// Resultado de um pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Falha {
    Aguardando,
    SemDados,
    /// O adaptador respondeu `?`.
    RecusaAdaptador,
    /// A central respondeu `7F 22 xx`.
    RecusaCentral,
    Timeout,
    /// Resposta com menos bytes que o esperado.
    Cortada,
    Erro,
}

impl Falha {
    pub fn nome(self) -> &'static str {
        match self {
            Falha::SemDados => "sem dados",
            Falha::RecusaAdaptador => "adaptador recusou (?)",
            Falha::Aguardando => "central pediu mais tempo (78)",
            Falha::RecusaCentral => "central recusou (7F)",
            Falha::Timeout => "sem resposta em 2 s",
            Falha::Cortada => "resposta cortada",
            Falha::Erro => "erro",
        }
    }
}

/// Interpreta a resposta a um pedido 22 com `dids` (`(id, bytes)`):
/// devolve as leituras obtidas, quantas centrais responderam e a falha.
pub fn classificar_22(
    raw: &str,
    enviado: &str,
    dids: &[(u16, usize)],
) -> (Vec<(String, f64)>, usize, Option<Falha>) {
    let linhas = clean_lines(raw, enviado);
    let compacta = |l: &str| {
        l.chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase()
    };
    if linhas.iter().any(|l| compacta(l) == "?") {
        return (vec![], 0, Some(Falha::RecusaAdaptador));
    }
    let mensagens = assemble_messages(&linhas);
    let positivas: Vec<&Vec<u8>> = mensagens
        .iter()
        .filter(|m| m.first() == Some(&0x62))
        .collect();
    let mut melhor: Vec<(String, f64)> = Vec::new();
    for m in &positivas {
        let mut i = 1;
        let mut lidos = Vec::new();
        for &(id, n) in dids {
            if m.get(i..i + 2) != Some(&id.to_be_bytes()[..]) || i + 2 + n > m.len() {
                break;
            }
            let v = m[i + 2..i + 2 + n]
                .iter()
                .fold(0.0, |a, &b| a * 256.0 + f64::from(b));
            lidos.push((format!("22{id:04X}"), v));
            i += 2 + n;
        }
        if lidos.len() > melhor.len() {
            melhor = lidos;
        }
    }
    let falha = if melhor.len() == dids.len() {
        None
    } else if !melhor.is_empty() || !positivas.is_empty() {
        Some(Falha::Cortada)
    } else if mensagens.iter().any(|m| m.starts_with(&[0x7f, 0x22, 0x78])) {
        Some(Falha::Aguardando)
    } else if mensagens
        .iter()
        .any(|m| m.first() == Some(&0x7F) && m.get(1) == Some(&0x22))
    {
        Some(Falha::RecusaCentral)
    } else if linhas.iter().any(|l| compacta(l).contains("NODATA")) {
        Some(Falha::SemDados)
    } else if linhas
        .iter()
        .any(|l| !compacta(l).is_empty() && compacta(l).bytes().all(|b| b.is_ascii_hexdigit()))
    {
        Some(Falha::Cortada)
    } else {
        Some(Falha::Erro)
    };
    (melhor, positivas.len(), falha)
}

/// Endereço em que o adaptador está agora (o que a ferramenta mandou).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Endereco {
    cabecalho: &'static str,
    filtro: Option<&'static str>,
}

const GERAL: Endereco = Endereco {
    cabecalho: "DB33F1",
    filtro: None,
};

/// Medidas de uma rodada (uma estratégia, uma passada).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Rodada {
    pub estrategia: String,
    pub passada: usize,
    pub duracao_s: f64,
    pub voltas: usize,
    pub voltas_s: f64,
    pub leituras: usize,
    pub leituras_s: f64,
    pub pedidos: usize,
    pub comandos_at: usize,
    pub at_falhos: usize,
    pub at_por_volta: f64,
    pub falhas: BTreeMap<Falha, usize>,
    pub pct_falha: f64,
    /// Pedidos em que mais de uma central respondeu.
    pub varias_centrais: usize,
    pub ms_01: Estatisticas,
    pub ms_22: Estatisticas,
    pub ms_at: Estatisticas,
    /// Por chave (`010C`, `22328A`...): quantas leituras boas.
    pub leituras_por_chave: BTreeMap<String, usize>,
    /// Por chave: mediana do valor bruto (para comparar com a maneira atual).
    pub valor_mediano: BTreeMap<String, f64>,
    /// Até 6 respostas com falha, como vieram.
    pub exemplos: Vec<String>,
}

impl Rodada {
    pub fn total_falhas(&self) -> usize {
        self.falhas.values().sum()
    }
}

/// Limite de falhas recuperáveis consecutivas numa rodada antes de abortar.
pub const MAX_FALHAS_SEGUIDAS: usize = 10;

struct Medidor<'a> {
    elm: &'a mut Elm327,
    agora: Option<Endereco>,
    r: Rodada,
    falhas_seguidas: usize,
    ms01: Vec<f64>,
    ms22: Vec<f64>,
    msat: Vec<f64>,
    valores: HashMap<String, Vec<f64>>,
}

impl Medidor<'_> {
    fn falha(&mut self, f: Falha, bruto: String) -> Result<()> {
        *self.r.falhas.entry(f).or_default() += 1;
        if self.r.exemplos.len() < 6 {
            self.r.exemplos.push(bruto.clone());
        }
        if f == Falha::Aguardando {
            self.falhas_seguidas = 0;
            return Ok(());
        }
        self.falhas_seguidas += 1;
        if self.falhas_seguidas >= MAX_FALHAS_SEGUIDAS {
            return Err(ObdError::Connection(format!(
                "{MAX_FALHAS_SEGUIDAS} falhas consecutivas na rodada ({bruto})"
            )));
        }
        Ok(())
    }

    fn enviar(
        &mut self,
        cmd: &str,
        timeout: Duration,
    ) -> Result<(f64, std::result::Result<String, ObdError>)> {
        if !comando_permitido(cmd) {
            return Err(ObdError::Refused("blocked_write"));
        }
        let t0 = Instant::now();
        let raw = self.elm.raw_command(cmd, timeout);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        match raw {
            Err(e) if crate::erro_fatal_enlace(&e) || self.elm.link_lost() => Err(e),
            Ok(_) if self.elm.link_lost() => Err(ObdError::NotConnected),
            Ok(ref t) if crate::resposta_indica_reinicio(cmd, t) => Err(ObdError::AdapterReset),
            r => Ok((ms, r)),
        }
    }

    fn at(&mut self, cmd: &str) -> Result<()> {
        let (ms, raw) = self.enviar(cmd, Duration::from_millis(1_500))?;
        self.r.comandos_at += 1;
        self.msat.push(ms);
        let ok = raw.is_ok_and(|t| clean_lines(&t, cmd).iter().any(|l| l.trim() == "OK"));
        if ok {
            self.falhas_seguidas = 0;
        } else {
            self.r.at_falhos += 1;
            // Estado desconhecido: na próxima troca manda tudo de novo.
            self.agora = None;
            self.falhas_seguidas += 1;
            if self.falhas_seguidas >= MAX_FALHAS_SEGUIDAS {
                return Err(ObdError::Connection(format!(
                    "{MAX_FALHAS_SEGUIDAS} falhas consecutivas em comandos AT ({cmd})"
                )));
            }
        }
        Ok(())
    }

    fn ir(&mut self, alvo: &Endereco) -> Result<()> {
        if self.agora.as_ref() == Some(alvo) {
            return Ok(());
        }
        let antes = self.agora.clone();
        let falhos = self.r.at_falhos;
        if antes.as_ref().map(|a| a.cabecalho) != Some(alvo.cabecalho) {
            self.at(&format!("ATSH{}", alvo.cabecalho))?;
        }
        if antes.as_ref().map(|a| a.filtro) != Some(alvo.filtro) {
            match alvo.filtro {
                Some(f) => self.at(&format!("ATCRA{f}"))?,
                None => self.at("ATCRA")?,
            }
        }
        // Só um endereço confirmado (todos os AT desta troca deram OK) é
        // dado como conhecido; senão a próxima troca manda tudo de novo.
        self.agora = (self.r.at_falhos == falhos).then(|| alvo.clone());
        Ok(())
    }

    fn guardar(&mut self, lidos: Vec<(String, f64)>) {
        for (k, v) in lidos {
            self.r.leituras += 1;
            *self.r.leituras_por_chave.entry(k.clone()).or_default() += 1;
            self.valores.entry(k).or_default().push(v);
        }
    }

    fn pedir_01(&mut self, p: &Pedido, digito: bool) -> Result<()> {
        let cmd = if digito {
            format!("{}1", p.cmd)
        } else {
            p.cmd.clone()
        };
        let (ms, raw) = self.enviar(&cmd, Duration::from_millis(2_000))?;
        self.r.pedidos += 1;
        self.ms01.push(ms);
        match raw {
            Ok(t) => {
                let (res, respostas, valores) = classificar(&t, &cmd, p);
                if respostas > 1 {
                    self.r.varias_centrais += 1;
                }
                self.guardar(valores);
                let f = match res {
                    crate::Resultado::Ok => None,
                    crate::Resultado::SemDados => Some(Falha::SemDados),
                    crate::Resultado::Recusado => Some(Falha::RecusaAdaptador),
                    crate::Resultado::RecusaCentral => Some(Falha::RecusaCentral),
                    crate::Resultado::Aguardando => Some(Falha::Aguardando),
                    crate::Resultado::Timeout => Some(Falha::Timeout),
                    crate::Resultado::Cortada => Some(Falha::Cortada),
                    crate::Resultado::Erro => Some(Falha::Erro),
                };
                if let Some(f) = f {
                    if f == Falha::SemDados {
                        *self.r.falhas.entry(f).or_default() += 1;
                        self.falhas_seguidas = 0;
                    } else {
                        self.falha(f, format!("{cmd}: {}", t.replace(['\r', '\n'], " ").trim()))?;
                    }
                } else {
                    self.falhas_seguidas = 0;
                }
            }
            Err(ObdError::Timeout) => {
                self.falha(Falha::Timeout, format!("{cmd}: sem resposta em 2 s"))?;
            }
            Err(e) => self.falha(Falha::Erro, format!("{cmd}: {e}"))?,
        }
        Ok(())
    }

    fn pedir_22(&mut self, dids: &[(u16, usize)], digito: bool) -> Result<()> {
        let mut cmd = "22".to_string();
        for (id, _) in dids {
            let _ = write!(cmd, "{id:04X}");
        }
        if digito {
            cmd.push('1');
        }
        let (ms, raw) = self.enviar(&cmd, Duration::from_millis(2_000))?;
        self.r.pedidos += 1;
        self.ms22.push(ms);
        match raw {
            Ok(t) => {
                let (lidos, respostas, falha) = classificar_22(&t, &cmd, dids);
                if respostas > 1 {
                    self.r.varias_centrais += 1;
                }
                self.guardar(lidos);
                if let Some(f) = falha {
                    if f == Falha::SemDados {
                        *self.r.falhas.entry(f).or_default() += 1;
                        self.falhas_seguidas = 0;
                    } else {
                        self.falha(f, format!("{cmd}: {}", t.replace(['\r', '\n'], " ").trim()))?;
                    }
                } else {
                    self.falhas_seguidas = 0;
                }
            }
            Err(ObdError::Timeout) => {
                self.falha(Falha::Timeout, format!("{cmd}: sem resposta em 2 s"))?;
            }
            Err(e) => self.falha(Falha::Erro, format!("{cmd}: {e}"))?,
        }
        Ok(())
    }
}

/// O painel: grupos do modo 01 (uma mensagem por resposta) e as leituras 22.
#[derive(Debug, Clone)]
pub struct Painel {
    /// PIDs que mudam rápido, em toda volta: com o perfil (uma mensagem por
    /// resposta) e sem ele (até 6 PIDs por pergunta).
    pub rapidos: Vec<Pedido>,
    pub rapidos_padrao: Vec<Pedido>,
    /// PIDs lentos ([`PIDS_LENTOS`]), lidos a cada `lentos_ms`.
    pub lentos: Vec<Pedido>,
    pub lentos_padrao: Vec<Pedido>,
    pub dids: Vec<Did>,
}

impl Painel {
    pub fn novo(pids: &[(u8, usize)], dids: Vec<Did>) -> Self {
        let (lentos, rapidos): (Vec<_>, Vec<_>) =
            pids.iter().partition(|(p, _)| PIDS_LENTOS.contains(p));
        Self {
            rapidos: montar_grupos(&rapidos, UM_QUADRO),
            rapidos_padrao: montar_grupos(&rapidos, 6),
            lentos: montar_grupos(&lentos, UM_QUADRO),
            lentos_padrao: montar_grupos(&lentos, 6),
            dids,
        }
    }
}

fn endereco_de(c: Central, filtro: bool) -> Endereco {
    Endereco {
        cabecalho: c.cabecalho(),
        filtro: filtro.then(|| c.filtro()),
    }
}

/// Roda uma estratégia por `duracao` e devolve as medidas.
pub fn rodar(
    elm: &mut Elm327,
    painel: &Painel,
    e: &Estrategia,
    passada: usize,
    duracao: Duration,
) -> Result<Rodada> {
    let mut m = Medidor {
        elm,
        agora: None,
        r: Rodada {
            estrategia: e.id.clone(),
            passada,
            ..Default::default()
        },
        falhas_seguidas: 0,
        ms01: vec![],
        ms22: vec![],
        msat: vec![],
        valores: HashMap::new(),
    };
    // Ponto de partida igual para todas: endereço geral, sem cabeçalhos.
    m.at("ATH0")?;
    m.ir(&GERAL)?;
    for a in &e.ajustes {
        m.at(a)?;
    }
    let base_at = m.r.comandos_at;
    let mut proxima: HashMap<u16, Instant> = HashMap::new();
    let mut proximos_lentos = Instant::now();
    let t0 = Instant::now();
    while t0.elapsed() < duracao {
        // Modo 01.
        let onde01 = match e.endereco {
            Endereco22::Motor => endereco_de(Central::Motor, e.filtro),
            _ => GERAL,
        };
        m.ir(&onde01)?;
        let (rapidos, lentos) = if e.grupos_curtos {
            (&painel.rapidos, &painel.lentos)
        } else {
            (&painel.rapidos_padrao, &painel.lentos_padrao)
        };
        for p in rapidos {
            m.pedir_01(p, e.digito_01)?;
        }
        if Instant::now() >= proximos_lentos {
            proximos_lentos = Instant::now() + Duration::from_millis(e.lentos_ms);
            for p in lentos {
                m.pedir_01(p, e.digito_01)?;
            }
        }
        // Serviço 22, central por central.
        if e.ler_22 {
            let agora = Instant::now();
            for central in [Central::Motor, Central::Cambio] {
                let devidos: Vec<&Did> = painel
                    .dids
                    .iter()
                    .filter(|d| d.central == central && !e.calcula.contains(&d.id))
                    .filter(|d| proxima.get(&d.id).is_none_or(|t| agora >= *t))
                    .collect();
                if devidos.is_empty() {
                    continue;
                }
                for d in &devidos {
                    let minimo = match (central, d.lento) {
                        (Central::Cambio, _) => e.minimo_cambio_ms,
                        (Central::Motor, true) => e.lentos_ms,
                        (Central::Motor, false) => e.minimo_rapidos_ms,
                    };
                    let ms = d.intervalo_ms.max(minimo);
                    if ms > 0 {
                        proxima.insert(d.id, agora + Duration::from_millis(ms));
                    }
                }
                let onde = match e.endereco {
                    Endereco22::Geral => GERAL,
                    _ => endereco_de(central, e.filtro),
                };
                m.ir(&onde)?;
                let lista: Vec<(u16, usize)> = devidos.iter().map(|d| (d.id, d.bytes)).collect();
                let tamanho = if e.agrupar_22 { 3 } else { 1 };
                for pedaco in lista.chunks(tamanho) {
                    m.pedir_22(pedaco, e.digito_22)?;
                }
            }
        }
        m.r.voltas += 1;
    }
    let mut r = m.r;
    let s = t0.elapsed().as_secs_f64();
    r.duracao_s = (s * 10.0).round() / 10.0;
    let por_s = |n: usize| {
        if s > 0.0 {
            (n as f64 / s * 10.0).round() / 10.0
        } else {
            0.0
        }
    };
    r.voltas_s = por_s(r.voltas);
    r.leituras_s = por_s(r.leituras);
    r.comandos_at -= base_at;
    r.at_por_volta = if r.voltas > 0 {
        (r.comandos_at as f64 / r.voltas as f64 * 100.0).round() / 100.0
    } else {
        0.0
    };
    // Comandos AT que falharam contam como falha, junto com os pedidos.
    let enviados = r.pedidos + r.comandos_at;
    r.pct_falha = if enviados > 0 {
        ((r.total_falhas() + r.at_falhos) as f64 / enviados as f64 * 1000.0).round() / 10.0
    } else {
        0.0
    };
    r.ms_01 = estatisticas(&m.ms01);
    r.ms_22 = estatisticas(&m.ms22);
    r.ms_at = estatisticas(&m.msat);
    r.valor_mediano = m
        .valores
        .iter()
        .map(|(k, v)| (k.clone(), crate::mediana(v)))
        .collect();
    // Volta ao geral para a próxima estratégia (e para a restauração final).
    if !m.elm.link_lost() {
        let _ = m
            .elm
            .raw_command("ATSHDB33F1", Duration::from_millis(1_500));
        let _ = m.elm.raw_command("ATCRA", Duration::from_millis(1_500));
        if !e.ajustes.is_empty() {
            let _ = m.elm.raw_command("ATAT1", Duration::from_millis(1_500));
            let _ = m.elm.raw_command("ATST32", Duration::from_millis(1_500));
        }
    }
    Ok(r)
}

/// Quem responde a cada DID pelo endereço geral (com cabeçalhos ligados).
#[derive(Debug, Clone, Serialize)]
pub struct Sondagem {
    pub did: String,
    /// Centrais que responderam (`11` = motor, `18` = câmbio...).
    pub centrais: Vec<String>,
    pub positiva: bool,
    pub bruto: String,
}

/// Pergunta cada DID pelo endereço geral com `ATH1`, para saber quem
/// responde, e desliga os cabeçalhos no fim.
fn parse_sondagem_line(line: &str) -> Option<(String, bool)> {
    let c: String = line
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    if c.len() < 12 || !c.starts_with("18DAF1") {
        return None;
    }
    let quem = c
        .get(6..8)
        .filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))?;
    // Byte de controle (1 ou 2 bytes) e depois o serviço.
    let pci = c
        .get(8..10)?
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then_some(c.as_bytes()[8])?;
    let positiva = match pci {
        b'0' => c.get(10..12) == Some("62"),
        b'1' => c.get(12..14) == Some("62"),
        _ => return None,
    };
    Some((quem.to_string(), positiva))
}

pub fn sondar(elm: &mut Elm327, dids: &[Did]) -> Result<Vec<Sondagem>> {
    let mut out = Vec::new();
    for c in ["ATSHDB33F1", "ATCRA", "ATH1"] {
        if !comando_permitido(c) {
            return Err(ObdError::Refused("blocked_write"));
        }
        // Um tempo esgotado aqui só deixa a sondagem menos confiável.
        match elm.raw_command(c, Duration::from_millis(1_500)) {
            Err(e) if crate::erro_fatal_enlace(&e) || elm.link_lost() => return Err(e),
            Ok(_) if elm.link_lost() => return Err(ObdError::NotConnected),
            Ok(ref t) if crate::resposta_indica_reinicio(c, t) => {
                return Err(ObdError::AdapterReset);
            }
            _ => {}
        }
    }
    for d in dids {
        let cmd = d.chave();
        if !comando_permitido(&cmd) {
            continue;
        }
        let raw = match elm.raw_command(&cmd, Duration::from_millis(2_000)) {
            Ok(_) if elm.link_lost() => return Err(ObdError::NotConnected),
            Ok(t) if crate::resposta_indica_reinicio(&cmd, &t) => {
                return Err(ObdError::AdapterReset);
            }
            Ok(t) => t,
            Err(e) if crate::erro_fatal_enlace(&e) || elm.link_lost() => {
                if !elm.link_lost() {
                    let _ = elm.raw_command("ATH0", Duration::from_millis(1_500));
                }
                return Err(e);
            }
            Err(e) => e.to_string(),
        };
        let linhas = clean_lines(&raw, &cmd);
        let mut centrais = Vec::new();
        let mut positiva = false;
        for l in &linhas {
            if let Some((quem, pos)) = parse_sondagem_line(l) {
                if !centrais.contains(&quem) {
                    centrais.push(quem);
                }
                if pos {
                    positiva = true;
                }
            }
        }
        out.push(Sondagem {
            did: cmd,
            centrais,
            positiva,
            bruto: linhas.join(" | ").chars().take(160).collect(),
        });
    }
    match elm.raw_command("ATH0", Duration::from_millis(1_500)) {
        Err(e) if crate::erro_fatal_enlace(&e) || elm.link_lost() => Err(e),
        Ok(_) if elm.link_lost() => Err(ObdError::NotConnected),
        Ok(ref t) if crate::resposta_indica_reinicio("ATH0", t) => Err(ObdError::AdapterReset),
        // Cada rodada começa com ATH0 de novo.
        _ => Ok(out),
    }
}

/// Uma estratégia somando as passadas, comparada com a maneira atual.
#[derive(Debug, Clone, Serialize)]
pub struct Comparacao {
    pub estrategia: String,
    pub titulo: String,
    pub voltas_s: f64,
    pub leituras_s: f64,
    pub pct_falha: f64,
    pub at_por_volta: f64,
    /// Ganho de voltas por segundo sobre a atual (%).
    pub ganho_voltas: f64,
    pub ganho_leituras: f64,
    /// Chaves que a atual lê e esta não leu nenhuma vez.
    pub faltando: Vec<String>,
    /// Chaves com valor bem diferente do da atual (outra central respondeu?).
    pub diferentes: Vec<String>,
    pub le_menos: bool,
    pub veredito: String,
}

fn somar(
    rs: &[&Rodada],
) -> (
    f64,
    f64,
    f64,
    f64,
    BTreeMap<String, usize>,
    BTreeMap<String, f64>,
) {
    let dur: f64 = rs.iter().map(|r| r.duracao_s).sum();
    let voltas: usize = rs.iter().map(|r| r.voltas).sum();
    let leituras: usize = rs.iter().map(|r| r.leituras).sum();
    let pedidos: usize = rs.iter().map(|r| r.pedidos + r.comandos_at).sum();
    let falhas: usize = rs.iter().map(|r| r.total_falhas() + r.at_falhos).sum();
    let at: usize = rs.iter().map(|r| r.comandos_at).sum();
    let mut por_chave = BTreeMap::new();
    let mut valores: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for r in rs {
        for (k, n) in &r.leituras_por_chave {
            *por_chave.entry(k.clone()).or_default() += n;
        }
        for (k, v) in &r.valor_mediano {
            valores.entry(k.clone()).or_default().push(*v);
        }
    }
    let med = valores
        .into_iter()
        .map(|(k, v)| (k, crate::mediana(&v)))
        .collect();
    let d = |x: f64| if dur > 0.0 { x / dur } else { 0.0 };
    let pct = if pedidos > 0 {
        falhas as f64 / pedidos as f64 * 100.0
    } else {
        0.0
    };
    let atv = if voltas > 0 {
        at as f64 / voltas as f64
    } else {
        0.0
    };
    (
        d(voltas as f64),
        d(leituras as f64),
        pct,
        atv,
        por_chave,
        med,
    )
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Compara cada estratégia com a `atual` (a primeira da lista).
pub fn comparar(estr: &[Estrategia], rodadas: &[Rodada]) -> Vec<Comparacao> {
    let de = |id: &str| {
        rodadas
            .iter()
            .filter(|r| r.estrategia == id)
            .collect::<Vec<_>>()
    };
    let Some(base_id) = estr.first().map(|e| e.id.as_str()) else {
        return vec![];
    };
    let (bv, bl, _, _, bchaves, bvalores) = somar(&de(base_id));
    estr.iter()
        .filter(|e| !de(&e.id).is_empty())
        .map(|e| {
            let (v, l, pct, atv, chaves, valores) = somar(&de(&e.id));
            let ganho = |x: f64, b: f64| {
                if b > 0.0 {
                    r1((x / b - 1.0) * 100.0)
                } else {
                    0.0
                }
            };
            // Item rápido (turbo, rotação, carga...) lido em menos de 80% das
            // voltas também conta como faltando: a regra é toda volta.
            let voltas: usize = de(&e.id).iter().map(|r| r.voltas).sum();
            let lentos22: Vec<String> = dids_padrao()
                .iter()
                .filter(|d| d.lento)
                .map(Did::chave)
                .collect();
            let rapido = |k: &str| {
                let pid01 = k
                    .strip_prefix("01")
                    .and_then(|p| u8::from_str_radix(p, 16).ok());
                match pid01 {
                    Some(p) => !PIDS_LENTOS.contains(&p),
                    None => !lentos22.iter().any(|l| l == k),
                }
            };
            let faltando: Vec<String> = bchaves
                .keys()
                .filter(|k| {
                    let n = chaves.get(*k).copied().unwrap_or(0);
                    n == 0 || (rapido(k) && !e.le_menos() && (n as f64) < 0.8 * voltas as f64)
                })
                .filter(|k| e.ler_22 || !k.starts_with("22"))
                .filter(|k| !e.calcula.iter().any(|d| **k == format!("22{d:04X}")))
                .cloned()
                .collect();
            // Só o serviço 22: o modo 01 muda sozinho (marcha lenta, carga)
            // e vem sempre da central do motor.
            let diferentes: Vec<String> = bvalores
                .iter()
                .filter(|(k, _)| k.starts_with("22"))
                .filter_map(|(k, b)| {
                    let x = valores.get(k)?;
                    ((x - b).abs() > (b.abs() * 0.10).max(3.0)).then(|| k.clone())
                })
                .collect();
            let gv = ganho(v, bv);
            let veredito = if e.id == base_id {
                "base de comparação".to_string()
            } else if !faltando.is_empty() {
                format!(
                    "NÃO SERVE: não leu (ou leu em poucas voltas) {}",
                    faltando.join(" ")
                )
            } else if pct > 2.0 {
                format!("NÃO SERVE: {:.1}% de falhas", pct)
            } else if !diferentes.is_empty() {
                format!(
                    "CONFERIR: valores diferentes da atual em {} (outra central respondeu?)",
                    diferentes.join(" ")
                )
            } else if gv >= 10.0 && pct <= 0.5 {
                if !e.ler_22 {
                    format!(
                        "mais rápida (+{gv:.0}%), mas sem as leituras da montadora: só referência"
                    )
                } else if e.le_menos() {
                    format!("mais rápida (+{gv:.0}%), mas lê o turbo menos vezes: só referência")
                } else if !e.calcula.is_empty() {
                    format!(
                        "MELHOR: +{gv:.0}% voltas/s, lê tudo (conferir a conta 010B menos 0133 contra o 22 20E3 da atual)"
                    )
                } else {
                    format!("MELHOR: +{gv:.0}% voltas/s, lê tudo")
                }
            } else if gv <= -10.0 {
                format!("pior ({gv:.0}%)")
            } else if pct > 0.5 {
                format!("igual ou pouco melhor, mas {:.1}% de falhas", pct)
            } else {
                format!("igual ({gv:+.0}%)")
            };
            Comparacao {
                estrategia: e.id.clone(),
                titulo: e.titulo.clone(),
                voltas_s: r1(v),
                leituras_s: r1(l),
                pct_falha: (pct * 100.0).round() / 100.0,
                at_por_volta: (atv * 100.0).round() / 100.0,
                ganho_voltas: gv,
                ganho_leituras: ganho(l, bl),
                faltando,
                diferentes,
                le_menos: e.le_menos(),
                veredito,
            }
        })
        .collect()
}

/// A melhor estratégia que lê tudo, na frequência de hoje.
pub fn recomendacao(c: &[Comparacao]) -> String {
    let melhor = |calculada: bool| {
        c.iter()
            .filter(|x| x.veredito.starts_with("MELHOR"))
            .filter(|x| x.veredito.contains("conferir a conta") == calculada)
            .max_by(|a, b| a.voltas_s.total_cmp(&b.voltas_s))
    };
    let linha = |b: &Comparacao| {
        format!(
            "\"{}\" ({}): {:.1} voltas/s ({:+.0}%), {:.1} leituras/s, {:.2}% de falhas.",
            b.estrategia, b.titulo, b.voltas_s, b.ganho_voltas, b.leituras_s, b.pct_falha
        )
    };
    // A pressão do turbo calculada ainda precisa ser conferida contra a
    // leitura da central: só entra como alternativa, se for mais rápida.
    let mut t = match melhor(false) {
        Some(b) => format!("Recomendação (turbo lido em toda volta): {}", linha(b)),
        None => "Nenhuma maneira que lê o turbo da central em toda volta foi pelo menos 10% mais rápida sem erros: manter a atual.".into(),
    };
    if let Some(calc) = melhor(true)
        && melhor(false).is_none_or(|b| calc.voltas_s > b.voltas_s)
    {
        t.push_str(&format!(
            "\nAlternativa, se a conta do turbo bater com a central: {}",
            linha(calc)
        ));
    }
    t
}

/// Relatório completo do teste.
#[derive(Debug, Clone, Serialize)]
pub struct RelatorioOnix {
    pub ferramenta: String,
    pub versao: String,
    pub simulado: bool,
    pub conexao: String,
    pub adaptador: String,
    pub protocolo: String,
    pub pids_01: Vec<String>,
    pub dids: Vec<Did>,
    pub duracao_por_rodada_s: f64,
    pub passadas: usize,
    pub sondagem: Vec<Sondagem>,
    pub rodadas: Vec<Rodada>,
    pub comparacoes: Vec<Comparacao>,
    pub recomendacao: String,
    pub adaptador_restaurado: bool,
    /// O teste parou antes do fim (o relatório traz o que foi medido).
    pub interrompido: Option<String>,
}

/// Ordem das rodadas: ida na ordem da lista e volta ao contrário, para que
/// o aquecimento do motor ou a variação do rádio não favoreçam ninguém.
pub fn ordem(n: usize, passadas: usize) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    for p in 0..passadas {
        if p % 2 == 0 {
            v.extend((0..n).map(|i| (i, p + 1)));
        } else {
            v.extend((0..n).rev().map(|i| (i, p + 1)));
        }
    }
    v
}

pub fn texto(r: &RelatorioOnix) -> String {
    let mut s = String::new();
    let mut l = |t: String| {
        s.push_str(&t);
        s.push('\n');
    };
    l("=== Teste das hipóteses de conexão do Onix ===".into());
    if r.simulado {
        l("(SIMULADOR: nenhum carro nem adaptador foram usados)".into());
    }
    l(format!(
        "Ferramenta: {} {} | Conexão: {} | Adaptador: {} | Protocolo: {}",
        r.ferramenta, r.versao, r.conexao, r.adaptador, r.protocolo
    ));
    if let Some(i) = &r.interrompido {
        l(format!(
            "ATENÇÃO: o teste parou antes do fim ({i}). Abaixo, o que deu para medir."
        ));
    }
    l(format!(
        "Modo 01: {} (lentos, a cada 1 s como o programa: {})",
        r.pids_01.join(" "),
        PIDS_LENTOS
            .iter()
            .map(|p| format!("01{p:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    ));
    l(format!(
        "Serviço 22: {}",
        r.dids
            .iter()
            .map(|d| format!(
                "{} ({}{})",
                d.chave(),
                if d.central == Central::Motor {
                    "motor"
                } else {
                    "câmbio"
                },
                if d.lento {
                    format!(", lenta: a cada {} ms", d.intervalo_ms)
                } else {
                    ", toda volta".into()
                }
            ))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    l(format!(
        "{} passadas de {} s por maneira (ida e volta)",
        r.passadas, r.duracao_por_rodada_s
    ));
    l(String::new());
    if !r.sondagem.is_empty() {
        l("-- Quem responde ao 22 pelo endereço geral (11 = motor, 18 = câmbio):".into());
        for x in &r.sondagem {
            l(format!(
                "   {}: {} {} | {}",
                x.did,
                if x.centrais.is_empty() {
                    "ninguém".to_string()
                } else {
                    x.centrais.join(" e ")
                },
                if x.positiva {
                    "(resposta boa)"
                } else {
                    "(sem resposta boa)"
                },
                x.bruto
            ));
        }
        l(String::new());
    }
    l("-- Resultado por maneira (somando as passadas):".into());
    l(format!(
        "   {:<32} {:>8} {:>8} {:>9} {:>8} {:>7}  {}",
        "maneira", "voltas/s", "ganho", "leituras/s", "falhas%", "AT/volta", "veredito"
    ));
    for c in &r.comparacoes {
        l(format!(
            "   {:<32} {:>8.1} {:>7.0}% {:>9.1} {:>8.2} {:>7.2}  {}",
            c.estrategia,
            c.voltas_s,
            c.ganho_voltas,
            c.leituras_s,
            c.pct_falha,
            c.at_por_volta,
            c.veredito
        ));
    }
    l(String::new());
    l("-- O que cada maneira faz:".into());
    for c in &r.comparacoes {
        l(format!("   {}: {}", c.estrategia, c.titulo));
    }
    l(String::new());
    l("-- Detalhe de cada rodada:".into());
    for x in &r.rodadas {
        let falhas = if x.falhas.is_empty() {
            "nenhuma".to_string()
        } else {
            x.falhas
                .iter()
                .map(|(f, n)| format!("{n} {}", f.nome()))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let chaves22 = x
            .leituras_por_chave
            .iter()
            .filter(|(k, _)| k.starts_with("22"))
            .map(|(k, n)| format!("{k}={:.1}/s", *n as f64 / x.duracao_s.max(0.1)))
            .collect::<Vec<_>>()
            .join(" ");
        l(format!(
            "   [{} #{}] {:.1} voltas/s, {:.1} leituras/s, {} pedidos, {} AT, ms típico 01 {:.1} / 22 {:.1} / AT {:.1}, várias centrais {}, falhas: {}{}",
            x.estrategia,
            x.passada,
            x.voltas_s,
            x.leituras_s,
            x.pedidos,
            x.comandos_at,
            x.ms_01.mediana_ms,
            x.ms_22.mediana_ms,
            x.ms_at.mediana_ms,
            x.varias_centrais,
            falhas,
            if chaves22.is_empty() {
                String::new()
            } else {
                format!(" | 22: {chaves22}")
            }
        ));
        for e in &x.exemplos {
            l(format!("      falha: {e}"));
        }
    }
    l(String::new());
    // Para conferir o turbo calculado: valores brutos da maneira atual.
    if let Some(a) = r.rodadas.iter().find(|x| x.estrategia == "atual") {
        let v = |k: &str| {
            a.valor_mediano
                .get(k)
                .map_or("sem leitura".to_string(), |x| format!("{x:.0}"))
        };
        l(format!(
            "Conta do turbo (maneira atual, valores brutos): 010B = {} kPa, 0133 = {} kPa, 22 20E3 = {}",
            v("010B"),
            v("0133"),
            v("2220E3")
        ));
    }
    l(r.recomendacao.clone());
    l(format!(
        "Adaptador restaurado no fim (ATD + ATZ): {}",
        if r.adaptador_restaurado {
            "sim"
        } else {
            "NÃO: desligue e ligue o adaptador"
        }
    ));
    s
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_deixa_passar_leitura_e_enderecos_conhecidos() {
        for ok in [
            "ATSHDA11F1",
            "ATSH DA18F1",
            "ATSHDB33F1",
            "ATCRA",
            "ATCRA18DAF111",
            "ATH1",
            "ATAT2",
            "ATST0F",
            "22328A",
            "22328A1",
            "22328A20E3005C",
            "010C0D1",
        ] {
            assert!(comando_permitido(ok), "{ok}");
        }
        for nao in [
            "2E328A01",
            "3101FF00",
            "1003",
            "2701",
            "ATSH7E0",
            "ATSHDA10F1",
            "ATFCSH18DA11F1",
            "ATPP0CSV00",
            "22328A20E3005C11",
            "2232",
            "0410",
            "ATZ",
            "ATST1",
            "ATAT3",
        ] {
            assert!(!comando_permitido(nao), "{nao}");
        }
    }

    #[test]
    fn le_resposta_agrupada_em_varios_quadros() {
        let raw = "22328A20E3005C\r00C\r0: 62 32 8A 27 10 20\r1: E3 00 32 00 5C 7B\r\r>";
        let (v, n, f) = classificar_22(
            raw,
            "22328A20E3005C",
            &[(0x328A, 2), (0x20E3, 2), (0x005C, 1)],
        );
        assert_eq!(f, None);
        assert_eq!(n, 1);
        assert_eq!(
            v,
            [
                ("22328A".to_string(), 10000.0),
                ("2220E3".to_string(), 50.0),
                ("22005C".to_string(), 123.0)
            ]
        );
    }

    #[test]
    fn recusa_da_central_e_sem_dados() {
        let d = [(0x328A, 2)];
        assert_eq!(
            classificar_22("7F 22 31\r>", "22328A", &d).2,
            Some(Falha::RecusaCentral)
        );
        assert_eq!(
            classificar_22("NO DATA\r>", "22328A", &d).2,
            Some(Falha::SemDados)
        );
        assert_eq!(
            classificar_22("?\r>", "22328A1", &d).2,
            Some(Falha::RecusaAdaptador)
        );
        assert_eq!(
            classificar_22("62 32 8A 27\r>", "22328A", &d).2,
            Some(Falha::Cortada)
        );
    }

    #[test]
    fn cada_ideia_tambem_roda_sem_o_perfil() {
        let v = estrategias();
        let sp: Vec<&Estrategia> = v.iter().filter(|e| e.id.starts_with("sp_")).collect();
        assert!(sp.len() >= 12, "{}", sp.len());
        assert!(
            sp.iter()
                .all(|e| !e.grupos_curtos && !e.digito_01 && !e.digito_22)
        );
        for id in [
            "sp_motor",
            "sp_geral",
            "sp_agrupado",
            "sp_turbo_devagar",
            "sp_espera_curta",
        ] {
            assert!(sp.iter().any(|e| e.id == id), "{id}");
        }
        let mut ids: Vec<&str> = v.iter().map(|e| e.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), v.len(), "ids repetidos");
    }

    #[test]
    fn ordem_vai_e_volta() {
        assert_eq!(
            ordem(3, 2),
            [(0, 1), (1, 1), (2, 1), (2, 2), (1, 2), (0, 2)]
        );
    }

    #[test]
    fn a_primeira_hipotese_imita_o_programa() {
        let e = &estrategias()[0];
        assert_eq!(e.id, "atual");
        assert_eq!(e.endereco, Endereco22::Troca);
        assert!(
            e.filtro
                && e.grupos_curtos
                && e.digito_01
                && !e.digito_22
                && !e.agrupar_22
                && !e.le_menos()
        );
    }

    #[test]
    fn sondagem_ignora_utf8_multibyte_e_nao_hex_sem_panic() {
        assert_eq!(parse_sondagem_line("18DAF1112162AB"), None);
        assert_eq!(
            classificar_22("7F 22 78\r>", "221234", &[(0x1234, 1)]).2,
            Some(Falha::Aguardando)
        );
        assert_eq!(parse_sondagem_line("18DAF1é0620000"), None);
        assert_eq!(parse_sondagem_line("18DAF1ZZ0462F190"), None);
        assert_eq!(
            parse_sondagem_line("18DA F111 04 62 F1 90"),
            Some(("11".into(), true))
        );
        assert_eq!(
            parse_sondagem_line("18DAF111037F2231"),
            Some(("11".into(), false))
        );
    }
}

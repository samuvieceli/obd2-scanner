//! Testes de velocidade e de qualidade da conexão com o adaptador ELM327.
//!
//! Esta ferramenta é separada do programa principal e **só lê**: pedidos dos
//! modos 01 e 09 (os mesmos parâmetros que o app lê) e alguns comandos AT
//! temporários, que o `ATZ` desfaz e que nunca gravam na memória do adaptador
//! (regras P1 e P2). Ao terminar, o adaptador volta ao normal.
//!
//! * Teste rápido: o dígito de número de respostas (`010C1`) encurta a espera?
//!   Rodadas A-B-A-B-A para descartar variação.
//! * Bateria completa ([`bateria`]): vários parâmetros por pedido, tempos de
//!   espera, formato das respostas, quem responde duas vezes, tempo mínimo do
//!   Bluetooth e estabilidade por vários minutos.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use obd_core::elm327::Elm327;
use obd_core::response::{assemble_messages, clean_lines};
use obd_core::safety::check_terminal_command;
use obd_core::{ObdError, Result};
use serde::Serialize;

pub mod bateria;
pub mod hipoteses;
pub mod sim;
pub mod sim_onix;

/// PIDs do modo 01 usados: `(PID, bytes de dados)`. Todos já lidos pelo app.
pub const PIDS_MODO01: &[(u8, usize)] = &[
    (0x0C, 2), // rotação
    (0x0D, 1), // velocidade
    (0x05, 1), // temperatura do líquido
    (0x04, 1), // carga do motor
    (0x11, 1), // posição do acelerador
    (0x0B, 1), // pressão do coletor
    (0x0F, 1), // temperatura do ar
];

/// Um pedido OBD (sem o dígito de respostas).
#[derive(Debug, Clone)]
pub struct Pedido {
    /// `010C`, `010C0D05`, `0900`...
    pub cmd: String,
    pub modo: u8,
    /// PIDs pedidos, na ordem, com os bytes de dados de cada um.
    pub pids: Vec<(u8, usize)>,
}

impl Pedido {
    pub fn novo(modo: u8, pids: Vec<(u8, usize)>) -> Self {
        let mut cmd = format!("{modo:02X}");
        for (p, _) in &pids {
            cmd.push_str(&format!("{p:02X}"));
        }
        Self { cmd, modo, pids }
    }
}

/// Um pedido por PID do modo 01.
pub fn montar_pedidos(pids: &[(u8, usize)]) -> Vec<Pedido> {
    pids.iter().map(|p| Pedido::novo(1, vec![*p])).collect()
}

/// Tamanho de grupo que junta os PIDs enquanto a resposta cabe numa única
/// mensagem do carro (CAN: até 7 bytes), sem quadros extras.
pub const UM_QUADRO: usize = usize::MAX;

/// Divide os PIDs em grupos de `tamanho` (0 = 6, o máximo do CAN) ou, com
/// [`UM_QUADRO`], em grupos cuja resposta cabe em uma única mensagem.
pub fn montar_grupos(pids: &[(u8, usize)], tamanho: usize) -> Vec<Pedido> {
    if tamanho == UM_QUADRO {
        let mut grupos: Vec<Vec<(u8, usize)>> = Vec::new();
        let mut bytes = 1; // o 0x41 da resposta
        for &p in pids {
            let cabe = bytes + 1 + p.1 <= 7;
            match grupos.last_mut() {
                Some(g) if cabe => {
                    g.push(p);
                    bytes += 1 + p.1;
                }
                _ => {
                    grupos.push(vec![p]);
                    bytes = 2 + p.1;
                }
            }
        }
        return grupos.into_iter().map(|g| Pedido::novo(1, g)).collect();
    }
    let n = if tamanho == 0 { 6 } else { tamanho.min(6) };
    pids.chunks(n)
        .map(|c| Pedido::novo(1, c.to_vec()))
        .collect()
}

/// Só deixa passar pedidos de leitura: modo 01 com 1 a 6 PIDs, ou só o `0900`
/// (nunca o chassi, `0902`), e no
/// máximo um dígito 1-9 no fim. Qualquer outra coisa é recusada.
pub fn pedido_permitido(cmd: &str) -> bool {
    let c = obd_core::safety::normalize(cmd);
    if !c.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let (base, digito_ok) = if c.len() % 2 == 1 {
        (
            &c[..c.len() - 1],
            matches!(c.as_bytes()[c.len() - 1], b'1'..=b'9'),
        )
    } else {
        (&c[..], true)
    };
    let tamanho_ok = (base == "0900")
        || (base.len() == 4 && base.starts_with("01"))
        || (base.starts_with("01") && (4..=14).contains(&base.len()));
    digito_ok && tamanho_ok && check_terminal_command(base).is_ok()
}

#[test]
fn pedido_invalido_nao_panica() {
    assert!(!pedido_permitido("010é"));
    assert_eq!(
        classificar("7F 01 12\r>", "010C", &Pedido::novo(1, vec![(12, 2)])).0,
        Resultado::RecusaCentral
    );
    assert_eq!(
        classificar("7F 01 78\r>", "010C", &Pedido::novo(1, vec![(12, 2)])).0,
        Resultado::Aguardando
    );
}
/// Comandos AT permitidos para variar a configuração durante a bateria.
/// São ajustes temporários (o `ATZ` desfaz); nada é gravado no adaptador.
pub fn at_permitido(cmd: &str) -> bool {
    let c = obd_core::safety::normalize(cmd);
    let ok = c == "ATRV"
        || c == "ATS0"
        || c == "ATS1"
        || c.strip_prefix("ATAT")
            .is_some_and(|d| matches!(d, "0" | "1" | "2"))
        || c.strip_prefix("ATST")
            .is_some_and(|h| h.len() == 2 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    ok && check_terminal_command(&c).is_ok()
}

/// Resultado de um pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resultado {
    Ok,
    SemDados,
    /// O adaptador respondeu `?` (não entende o comando).
    Recusado,
    RecusaCentral,
    Aguardando,
    Timeout,
    /// Resposta com menos bytes que o esperado.
    Cortada,
    Erro,
}

#[derive(Debug, Clone)]
pub struct Amostra {
    pub ms: f64,
    pub resultado: Resultado,
    pub respostas: usize,
    /// `(comando do PID, valor)` de cada PID lido na primeira resposta.
    pub valores: Vec<(String, f64)>,
    /// Texto bruto, guardado só quando houve falha.
    pub bruto: Option<String>,
}

/// Interpreta a resposta bruta do adaptador ao pedido `p`.
pub fn classificar(raw: &str, enviado: &str, p: &Pedido) -> (Resultado, usize, Vec<(String, f64)>) {
    let linhas = clean_lines(raw, enviado);
    let compacta = |l: &str| {
        l.chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase()
    };
    if linhas.iter().any(|l| compacta(l) == "?") {
        return (Resultado::Recusado, 0, vec![]);
    }
    let sem_dados = linhas.iter().any(|l| compacta(l).contains("NODATA"));
    let mensagens = assemble_messages(&linhas);
    let (mut respostas, mut completa, mut parcial) = (0, false, false);
    let mut valores = Vec::new();
    for m in mensagens
        .iter()
        .filter(|m| m.first() == Some(&(p.modo + 0x40)))
    {
        respostas += 1;
        let mut i = 1;
        let mut lidos = Vec::new();
        let mut ok = true;
        for &(pid, n) in &p.pids {
            if m.get(i) != Some(&pid) || i + 1 + n > m.len() {
                ok = false;
                break;
            }
            let v = m[i + 1..i + 1 + n]
                .iter()
                .fold(0.0, |a, &b| a * 256.0 + f64::from(b));
            lidos.push((format!("{:02X}{pid:02X}", p.modo), v));
            i += 1 + n;
        }
        if ok {
            if !completa {
                valores = lidos;
                completa = true;
            }
        } else {
            parcial = true;
            if !completa && lidos.len() > valores.len() {
                valores = lidos;
            }
        }
    }
    let resultado = if respostas == 0
        && mensagens
            .iter()
            .any(|m| m.starts_with(&[0x7F, p.modo, 0x78]))
    {
        Resultado::Aguardando
    } else if respostas == 0
        && mensagens
            .iter()
            .any(|m| m.starts_with(&[0x7f, p.modo]) && m.len() >= 3)
    {
        Resultado::RecusaCentral
    } else if respostas == 0 && sem_dados {
        Resultado::SemDados
    } else if respostas == 0 && linhas.iter().any(|l| !compacta(l).is_empty()) {
        // Havia texto de resposta, mas nenhuma mensagem completa: quadro perdido.
        let dados = linhas
            .iter()
            .any(|l| compacta(l).bytes().all(|b| b.is_ascii_hexdigit()));
        if dados {
            Resultado::Cortada
        } else {
            Resultado::Erro
        }
    } else if respostas == 0 {
        Resultado::Erro
    } else if !completa && parcial {
        Resultado::Cortada
    } else {
        Resultado::Ok
    };
    (resultado, respostas, valores)
}

/// Erros que indicam perda do enlace ou reinício do adaptador: não faz
/// sentido continuar enviando comandos nesta rodada.
pub fn erro_fatal_enlace(e: &ObdError) -> bool {
    matches!(
        e,
        ObdError::Connection(_)
            | ObdError::Io(_)
            | ObdError::Port(..)
            | ObdError::NotConnected
            | ObdError::AdapterReset
    )
}

/// Detecta reinício inesperado do adaptador (`LV RESET` ou banner de boot)
/// numa resposta bruta quando o comando enviado não foi `ATZ`/`ATI`.
pub fn resposta_indica_reinicio(cmd: &str, raw: &str) -> bool {
    let sent = cmd.trim().to_ascii_uppercase();
    if sent == "ATZ" || sent == "ATI" {
        return false;
    }
    clean_lines(raw, cmd).iter().any(|line| {
        let up = line.to_ascii_uppercase();
        up.contains("LV RESET")
            || up.starts_with("ELM327")
            || up.starts_with("STN")
            || up.starts_with("OBDLINK")
            || up.starts_with("VLINKER")
    })
}

/// Faz um pedido e mede o tempo (do envio até o `>` do adaptador).
pub fn pedir(elm: &mut Elm327, p: &Pedido, digito: Option<u8>) -> Result<Amostra> {
    let cmd = match digito {
        Some(d) => format!("{}{d}", p.cmd),
        None => p.cmd.clone(),
    };
    if !pedido_permitido(&cmd) {
        return Err(ObdError::Refused("blocked_write"));
    }
    let t0 = Instant::now();
    let raw = elm.raw_command(&cmd, Duration::from_millis(2_000));
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let falha = |resultado, bruto: String| Amostra {
        ms,
        resultado,
        respostas: 0,
        valores: vec![],
        bruto: Some(bruto),
    };
    match raw {
        Ok(raw) => {
            if elm.link_lost() {
                return Err(ObdError::NotConnected);
            }
            if resposta_indica_reinicio(&cmd, &raw) {
                return Err(ObdError::AdapterReset);
            }
            let (resultado, respostas, valores) = classificar(&raw, &cmd, p);
            let bruto = (resultado != Resultado::Ok && resultado != Resultado::SemDados)
                .then(|| format!("{cmd}: {}", raw.replace(['\r', '\n'], " ").trim()));
            Ok(Amostra {
                ms,
                resultado,
                respostas,
                valores,
                bruto,
            })
        }
        Err(e) if erro_fatal_enlace(&e) || elm.link_lost() => Err(e),
        Err(ObdError::Timeout) => Ok(falha(
            Resultado::Timeout,
            format!("{cmd}: sem resposta em 2 s"),
        )),
        Err(e) => Ok(falha(Resultado::Erro, format!("{cmd}: {e}"))),
    }
}

/// Manda um comando AT permitido e diz se o adaptador o aceitou.
pub fn enviar_at(elm: &mut Elm327, cmd: &str) -> Result<bool> {
    if !at_permitido(cmd) {
        return Err(ObdError::Refused("blocked_adapter_memory"));
    }
    let raw = elm.raw_command(cmd, Duration::from_millis(1_500))?;
    if elm.link_lost() {
        return Err(ObdError::NotConnected);
    }
    if resposta_indica_reinicio(cmd, &raw) {
        return Err(ObdError::AdapterReset);
    }
    let linhas = clean_lines(&raw, cmd);
    Ok(!linhas.iter().any(|l| l.trim() == "?"))
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Estatisticas {
    pub n: usize,
    pub media_ms: f64,
    pub mediana_ms: f64,
    pub p95_ms: f64,
    pub min_ms: f64,
    pub max_ms: f64,
}

fn arred(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

pub fn mediana(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let m = s.len() / 2;
    if s.len() % 2 == 1 {
        s[m]
    } else {
        (s[m - 1] + s[m]) / 2.0
    }
}

pub fn estatisticas(ms: &[f64]) -> Estatisticas {
    if ms.is_empty() {
        return Estatisticas::default();
    }
    let mut s = ms.to_vec();
    s.sort_by(f64::total_cmp);
    let rank = ((0.95 * s.len() as f64).ceil() as usize).clamp(1, s.len());
    Estatisticas {
        n: s.len(),
        media_ms: arred(s.iter().sum::<f64>() / s.len() as f64),
        mediana_ms: arred(mediana(&s)),
        p95_ms: arred(s[rank - 1]),
        min_ms: arred(s[0]),
        max_ms: arred(s[s.len() - 1]),
    }
}

/// Como pedir e como o adaptador deve estar configurado numa rodada.
#[derive(Debug, Clone, Default)]
pub struct Variante {
    /// Comandos AT temporários aplicados antes da rodada (depois de um `ATZ`).
    pub at: Vec<String>,
    /// Dígito de número de respostas (`None` = pedido normal).
    pub digito: Option<u8>,
    /// Vários PIDs por pedido (até 6) em vez de um por vez.
    pub multi: bool,
    /// Tamanho dos grupos quando `multi` (0 = 6; [`UM_QUADRO`] = cabe em uma mensagem).
    pub grupo: usize,
}

/// Um pedido da rodada, para o CSV de análise.
#[derive(Debug, Clone)]
pub struct Registro {
    pub t_s: f64,
    pub cmd: String,
    pub resultado: Resultado,
    pub ms: f64,
    pub respostas: usize,
}

/// Uma rodada de medição.
#[derive(Debug, Clone, Serialize)]
pub struct Rodada {
    pub nome: String,
    pub descricao: String,
    /// `None` = pedidos normais (A); `Some(n)` = com o dígito n.
    pub digito: Option<u8>,
    pub duracao_s: f64,
    pub pedidos: usize,
    pub pedidos_por_s: f64,
    /// Parâmetros lidos por segundo (um pedido em grupo traz vários).
    pub leituras_por_s: f64,
    pub latencia: Estatisticas,
    pub ok: usize,
    pub sem_dados: usize,
    pub recusados: usize,
    pub timeouts: usize,
    pub cortadas: usize,
    pub erros: usize,
    /// Encerrada antes do tempo por 10 falhas seguidas.
    pub interrompida: bool,
    pub respostas_por_pedido: f64,
    /// Mediana dos valores lidos, por pedido.
    pub valores: BTreeMap<String, f64>,
    /// Até 5 exemplos do texto recebido nas falhas.
    pub exemplos_falha: Vec<String>,
    /// Quantos pedidos caíram em cada faixa de tempo (ms).
    pub histograma_ms: BTreeMap<String, usize>,
    /// Mediana do tempo em cada segundo da rodada (mostra variação ao longo do tempo).
    pub mediana_por_segundo_ms: Vec<f64>,
    #[serde(skip)]
    pub registros: Vec<Registro>,
    #[serde(skip)]
    pub latencias_ms: Vec<f64>,
    #[serde(skip)]
    pub valores_brutos: BTreeMap<String, Vec<f64>>,
}

impl Rodada {
    pub fn falhas(&self) -> usize {
        self.pedidos - self.ok - self.sem_dados
    }
}

/// Ordem das rodadas do teste rápido: A, B(d1), A, B(d2), A...
pub fn plano(digitos: &[u8]) -> Vec<(String, Option<u8>)> {
    let mut v = vec![("A1".to_string(), None)];
    for (i, d) in digitos.iter().enumerate() {
        v.push((format!("B{d}"), Some(*d)));
        v.push((format!("A{}", i + 2), None));
    }
    v
}

pub struct Medida<'a> {
    pub elm: &'a mut Elm327,
    /// PIDs do modo 01 suportados pelo carro.
    pub pids: Vec<(u8, usize)>,
    /// Um pedido por PID do modo 01.
    pub unicos: Vec<Pedido>,
}

impl<'a> Medida<'a> {
    pub fn novo(elm: &'a mut Elm327, pids: Vec<(u8, usize)>) -> Self {
        let unicos = montar_pedidos(&pids);
        Self { elm, pids, unicos }
    }

    /// Pedidos que a variante usa: um por PID ou em grupos.
    pub fn lista(&self, v: &Variante) -> Vec<Pedido> {
        if v.multi {
            montar_grupos(&self.pids, v.grupo)
        } else {
            self.unicos.clone()
        }
    }
}

/// Roda uma rodada por `duracao`. `progresso` recebe uma linha a cada ~5 s.
pub fn rodar(
    m: &mut Medida<'_>,
    nome: &str,
    descricao: &str,
    v: &Variante,
    duracao: Duration,
    progresso: &mut dyn FnMut(&str),
) -> Result<Rodada> {
    let lista = m.lista(v);
    if lista.is_empty() {
        return Err(ObdError::NoData);
    }
    let inicio = Instant::now();
    let mut ultimo_aviso = inicio;
    let (mut pedidos, mut ok, mut sem_dados, mut recusados, mut timeouts, mut cortadas, mut erros) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut total_respostas, mut leituras) = (0usize, 0usize);
    let mut lat = Vec::new();
    let mut brutos: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut exemplos = Vec::new();
    let mut registros = Vec::new();
    // Depois de uma falha o programa confere o adaptador antes do próximo
    // pedido: esse tempo extra não é do pedido e fica fora da estatística.
    let mut apos_falha = false;
    let mut seguidas = 0usize;
    let mut interrompida = false;
    let mut i = 0usize;
    while inicio.elapsed() < duracao {
        let p = &lista[i % lista.len()];
        i += 1;
        let a = pedir(m.elm, p, v.digito)?;
        pedidos += 1;
        match a.resultado {
            Resultado::Ok => ok += 1,
            Resultado::SemDados => sem_dados += 1,
            Resultado::Recusado | Resultado::RecusaCentral => recusados += 1,
            Resultado::Aguardando => sem_dados += 1,
            Resultado::Timeout => timeouts += 1,
            Resultado::Cortada => cortadas += 1,
            Resultado::Erro => erros += 1,
        }
        total_respostas += a.respostas;
        registros.push(Registro {
            t_s: inicio.elapsed().as_secs_f64(),
            cmd: p.cmd.clone(),
            resultado: a.resultado,
            ms: a.ms,
            respostas: a.respostas,
        });
        if a.resultado == Resultado::Ok {
            leituras += a.valores.len();
            if !apos_falha {
                lat.push(a.ms);
            }
        }
        for (k, val) in a.valores {
            brutos.entry(k).or_default().push(val);
        }
        if let Some(b) = a.bruto
            && exemplos.len() < 5
        {
            exemplos.push(b.chars().take(80).collect());
        }
        apos_falha = !matches!(
            a.resultado,
            Resultado::Ok | Resultado::SemDados | Resultado::Aguardando
        );
        seguidas = if apos_falha { seguidas + 1 } else { 0 };
        if seguidas >= 10 {
            interrompida = true;
            progresso(&format!(
                "  {nome}: 10 falhas seguidas, rodada encerrada mais cedo"
            ));
            break;
        }
        if ultimo_aviso.elapsed() >= Duration::from_secs(5) {
            ultimo_aviso = Instant::now();
            progresso(&format!(
                "  {nome}: {:.0} s de {:.0} s, {pedidos} pedidos",
                inicio.elapsed().as_secs_f64(),
                duracao.as_secs_f64()
            ));
        }
    }
    let dur = inicio.elapsed().as_secs_f64().max(0.001);
    let valores = brutos
        .iter()
        .map(|(k, v)| (k.clone(), arred(mediana(v))))
        .collect();
    let mut histograma = BTreeMap::new();
    for &ms in &lat {
        let faixa = if ms >= 200.0 {
            "200+".to_string()
        } else {
            format!(
                "{:03}-{:03}",
                (ms / 10.0) as u32 * 10,
                (ms / 10.0) as u32 * 10 + 10
            )
        };
        *histograma.entry(faixa).or_insert(0) += 1;
    }
    let mut por_s: Vec<Vec<f64>> = Vec::new();
    for r in registros.iter().filter(|r| r.resultado == Resultado::Ok) {
        let i = r.t_s as usize;
        if por_s.len() <= i {
            por_s.resize(i + 1, Vec::new());
        }
        por_s[i].push(r.ms);
    }
    Ok(Rodada {
        nome: nome.to_string(),
        descricao: descricao.to_string(),
        digito: v.digito,
        duracao_s: arred(dur),
        pedidos,
        pedidos_por_s: arred(pedidos as f64 / dur),
        leituras_por_s: arred(leituras as f64 / dur),
        latencia: estatisticas(&lat),
        ok,
        sem_dados,
        recusados,
        timeouts,
        cortadas,
        erros,
        interrompida,
        respostas_por_pedido: if ok + cortadas > 0 {
            (total_respostas as f64 / (ok + cortadas) as f64 * 100.0).round() / 100.0
        } else {
            0.0
        },
        valores,
        exemplos_falha: exemplos,
        histograma_ms: histograma,
        mediana_por_segundo_ms: por_s.iter().map(|v| arred(mediana(v))).collect(),
        registros,
        latencias_ms: lat,
        valores_brutos: brutos,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Veredito {
    Ganhou,
    Piorou,
    SemDiferenca,
    ErroNoAdaptador,
    Inconclusivo,
}

#[derive(Debug, Clone, Serialize)]
pub struct Comparacao {
    /// O que foi testado, ex.: `o dígito 1`.
    pub rotulo: String,
    pub digito: Option<u8>,
    pub mediana_a_ms: f64,
    pub mediana_b_ms: f64,
    /// Positivo = B é mais rápido.
    pub ganho_ms: f64,
    pub ganho_pct: f64,
    /// Parâmetros por segundo em A e em B (importa nos pedidos em grupo).
    pub leituras_por_s_a: f64,
    pub leituras_por_s_b: f64,
    pub respostas_a: f64,
    pub respostas_b: f64,
    pub taxa_falha_a_pct: f64,
    pub taxa_falha_b_pct: f64,
    /// Maior diferença entre os valores lidos em A e em B, em % do valor.
    pub diferenca_valores_pct: f64,
    /// B foi melhor (ou pior) que as duas rodadas A vizinhas.
    pub consistente: bool,
    pub veredito: Veredito,
    pub texto: String,
}

fn media_resp(rs: &[&Rodada]) -> f64 {
    let (s, n) = rs.iter().fold((0.0, 0.0), |(s, n), r| {
        let peso = (r.ok + r.cortadas) as f64;
        (s + r.respostas_por_pedido * peso, n + peso)
    });
    if n == 0.0 {
        0.0
    } else {
        (s / n * 100.0).round() / 100.0
    }
}

fn pct_falha(rs: &[&Rodada]) -> f64 {
    let p: usize = rs.iter().map(|r| r.pedidos).sum();
    let f: usize = rs.iter().map(|r| r.falhas()).sum();
    if p == 0 {
        0.0
    } else {
        (f as f64 / p as f64 * 1000.0).round() / 10.0
    }
}

/// Compara a rodada `b` com as rodadas `a` (referência). `vizinhas` são as
/// rodadas A imediatamente antes e depois de B.
pub fn comparar_par(
    rotulo: &str,
    digito: Option<u8>,
    a: &[&Rodada],
    b: &Rodada,
    vizinhas: &[&Rodada],
) -> Comparacao {
    let pool_a: Vec<f64> = a
        .iter()
        .flat_map(|r| r.latencias_ms.iter().copied())
        .collect();
    let med_a = mediana(&pool_a);
    let med_b = mediana(&b.latencias_ms);
    let ganho = med_a - med_b;
    let pct = if med_a > 0.0 {
        ganho / med_a * 100.0
    } else {
        0.0
    };
    let meds: Vec<f64> = vizinhas.iter().map(|r| mediana(&r.latencias_ms)).collect();
    let limite = (3.0f64).max(med_a * 0.05);
    let melhor = !meds.is_empty() && meds.iter().all(|v| v - med_b >= limite);
    let pior = !meds.is_empty() && meds.iter().all(|v| med_b - v >= limite);
    let mut dif = 0.0f64;
    for (k, vb) in &b.valores_brutos {
        let va: Vec<f64> = a
            .iter()
            .filter_map(|r| r.valores_brutos.get(k))
            .flatten()
            .copied()
            .collect();
        if va.is_empty() || vb.is_empty() {
            continue;
        }
        let (ma, mb) = (mediana(&va), mediana(vb));
        let ref_ = ma.abs().max(mb.abs());
        if ref_ > 0.0 {
            dif = dif.max((ma - mb).abs() / ref_ * 100.0);
        }
    }
    let (ra, rb) = (media_resp(a), b.respostas_por_pedido);
    let (fa, fb) = (pct_falha(a), pct_falha(&[b]));
    let lps_a = if a.is_empty() {
        0.0
    } else {
        arred(a.iter().map(|r| r.leituras_por_s).sum::<f64>() / a.len() as f64)
    };
    let poucos = pool_a.len() < 20 || b.latencias_ms.len() < 10;
    let recusou =
        b.pedidos > 0 && (b.recusados * 2 >= b.pedidos || b.ok == 0 && b.sem_dados < b.pedidos);
    let (veredito, mut texto) = if recusou {
        (
            Veredito::ErroNoAdaptador,
            format!(
                "Erro neste adaptador: com {rotulo} ele recusou ou falhou em {fb:.0}% dos pedidos (sem isso: {fa:.0}%). Não use esse recurso com ele."
            ),
        )
    } else if poucos {
        (
            Veredito::Inconclusivo,
            format!(
                "Poucas medições para concluir sobre {rotulo}. Repita com um tempo maior (--duracao)."
            ),
        )
    } else if melhor && ganho >= limite {
        (
            Veredito::Ganhou,
            format!(
                "Com {rotulo} ganhou {ganho:.1} ms por pedido ({pct:.0}% mais rápido): mediana de {med_a:.1} ms para {med_b:.1} ms."
            ),
        )
    } else if pior && -ganho >= limite {
        (
            Veredito::Piorou,
            format!(
                "Com {rotulo} ficou {:.1} ms mais lento por pedido: mediana de {med_a:.1} ms para {med_b:.1} ms.",
                -ganho
            ),
        )
    } else {
        (
            Veredito::SemDiferenca,
            format!(
                "Sem diferença com {rotulo}: mediana de {med_a:.1} ms (A) contra {med_b:.1} ms (B), dentro da variação entre as rodadas A."
            ),
        )
    };
    if matches!(veredito, Veredito::Ganhou) && rb + 0.2 < ra {
        texto.push_str(&format!(" Atenção: nesse modo vieram menos respostas por pedido ({rb:.2} contra {ra:.2}); o ganho pode vir de ignorar a resposta de uma das centrais."));
    }
    if fb > fa + 2.0 && !matches!(veredito, Veredito::ErroNoAdaptador) {
        texto.push_str(&format!(
            " Atenção: mais falhas com {rotulo} ({fb:.1}% contra {fa:.1}%)."
        ));
    }
    if dif > 10.0 {
        texto.push_str(&format!(" Atenção: valores lidos diferem até {dif:.0}% entre A e B (pode ser só o carro mudando de rotação)."));
    }
    Comparacao {
        rotulo: rotulo.to_string(),
        digito,
        mediana_a_ms: arred(med_a),
        mediana_b_ms: arred(med_b),
        ganho_ms: arred(ganho),
        ganho_pct: arred(pct),
        leituras_por_s_a: lps_a,
        leituras_por_s_b: b.leituras_por_s,
        respostas_a: ra,
        respostas_b: rb,
        taxa_falha_a_pct: fa,
        taxa_falha_b_pct: fb,
        diferenca_valores_pct: arred(dif),
        consistente: melhor || pior,
        veredito,
        texto,
    }
}

/// Para testes de agrupamento o que importa é quantos parâmetros são lidos por
/// segundo, não o tempo de cada pedido (um grupo curto traz menos leituras).
pub fn ajustar_por_leituras(c: &mut Comparacao) {
    if !matches!(
        c.veredito,
        Veredito::Ganhou | Veredito::Piorou | Veredito::SemDiferenca
    ) || c.leituras_por_s_a <= 0.0
    {
        return;
    }
    let pct = (c.leituras_por_s_b - c.leituras_por_s_a) / c.leituras_por_s_a * 100.0;
    let (veredito, verbo) = if pct >= 10.0 {
        (Veredito::Ganhou, "ganhou")
    } else if pct <= -10.0 {
        (Veredito::Piorou, "piorou")
    } else {
        (Veredito::SemDiferenca, "não mudou")
    };
    c.veredito = veredito;
    c.ganho_pct = arred(pct);
    c.texto = format!(
        "Com {} a velocidade de leitura {verbo}: {:.1} -> {:.1} leituras por segundo ({pct:+.0}%); tempo por pedido {:.1} -> {:.1} ms.",
        c.rotulo, c.leituras_por_s_a, c.leituras_por_s_b, c.mediana_a_ms, c.mediana_b_ms
    );
}

/// Compara cada rodada B (com dígito) do teste rápido com todas as rodadas A.
pub fn comparar(rodadas: &[Rodada]) -> Vec<Comparacao> {
    let a: Vec<&Rodada> = rodadas.iter().filter(|r| r.digito.is_none()).collect();
    let mut out = Vec::new();
    for (idx, b) in rodadas.iter().enumerate() {
        let Some(d) = b.digito else { continue };
        let vizinhas: Vec<&Rodada> = [idx.checked_sub(1), Some(idx + 1)]
            .into_iter()
            .flatten()
            .filter_map(|i| rodadas.get(i))
            .filter(|r| r.digito.is_none())
            .collect();
        out.push(comparar_par(
            &format!("o dígito {d}"),
            Some(d),
            &a,
            b,
            &vizinhas,
        ));
    }
    out
}

/// Relatório do teste rápido (sem chassi/VIN: a ferramenta nunca lê o chassi).
#[derive(Debug, Clone, Serialize)]
pub struct Relatorio {
    pub ferramenta: String,
    pub versao: String,
    pub conexao: String,
    pub adaptador: String,
    pub protocolo: String,
    pub pedidos_usados: Vec<String>,
    pub duracao_por_rodada_s: f64,
    pub rodadas: Vec<Rodada>,
    pub comparacoes: Vec<Comparacao>,
    pub veredito_geral: String,
    pub adaptador_restaurado: bool,
    pub simulado: bool,
}

pub fn veredito_geral(c: &[Comparacao]) -> String {
    // Prefere o ganho que não perde respostas de nenhuma central.
    let completo = |c: &&Comparacao| c.respostas_b + 0.2 >= c.respostas_a;
    let ganhos = || c.iter().filter(|c| c.veredito == Veredito::Ganhou);
    let escolhido = ganhos()
        .filter(completo)
        .max_by(|a, b| a.ganho_ms.total_cmp(&b.ganho_ms))
        .or_else(|| ganhos().max_by(|a, b| a.ganho_ms.total_cmp(&b.ganho_ms)));
    if let Some(g) = escolhido {
        let aviso = if completo(&g) {
            ""
        } else {
            " (mas perdendo respostas de uma das centrais)"
        };
        return format!(
            "GANHOU {:.1} ms por pedido com {} ({:.0}% mais rápido){aviso}.",
            g.ganho_ms, g.rotulo, g.ganho_pct
        );
    }
    if !c.is_empty() && c.iter().all(|c| c.veredito == Veredito::ErroNoAdaptador) {
        return "ERRO NESTE ADAPTADOR: ele não aceita o dígito de número de respostas.".into();
    }
    if c.iter().any(|c| c.veredito == Veredito::Inconclusivo) {
        return "INCONCLUSIVO: poucas medições; repita com --duracao maior.".into();
    }
    if c.iter().any(|c| c.veredito == Veredito::Piorou) {
        return "PIOROU: o dígito deixou os pedidos mais lentos.".into();
    }
    "SEM DIFERENÇA: o dígito não encurtou o tempo neste adaptador e carro.".into()
}

pub fn linha_rodada(x: &Rodada) -> String {
    format!(
        "  {:<9} {:>4} pedidos {:>5.1}/s ({:>5.1} leituras/s) | mediana {:>6.1} ms  média {:>6.1}  p95 {:>6.1}  mín {:>6.1}  máx {:>6.1} | respostas/pedido {:.2} | sem dados {}, recusados {}, timeouts {}, cortadas {}, outros erros {}{}",
        x.nome,
        x.pedidos,
        x.pedidos_por_s,
        x.leituras_por_s,
        x.latencia.mediana_ms,
        x.latencia.media_ms,
        x.latencia.p95_ms,
        x.latencia.min_ms,
        x.latencia.max_ms,
        x.respostas_por_pedido,
        x.sem_dados,
        x.recusados,
        x.timeouts,
        x.cortadas,
        x.erros,
        if x.interrompida {
            " | ENCERRADA MAIS CEDO (10 falhas seguidas)"
        } else {
            ""
        }
    )
}

pub fn linha_comparacao(c: &Comparacao) -> String {
    format!(
        "{}\n  A {:.1} ms -> B {:.1} ms | leituras/s {:.1} -> {:.1} | respostas/pedido {:.2} -> {:.2} | falhas {:.1}% -> {:.1}% | valores diferem até {:.1}%{}",
        c.texto,
        c.mediana_a_ms,
        c.mediana_b_ms,
        c.leituras_por_s_a,
        c.leituras_por_s_b,
        c.respostas_a,
        c.respostas_b,
        c.taxa_falha_a_pct,
        c.taxa_falha_b_pct,
        c.diferenca_valores_pct,
        if c.consistente {
            " | resultado repetido nas rodadas A vizinhas"
        } else {
            ""
        }
    )
}

pub fn texto(r: &Relatorio) -> String {
    let mut s = String::new();
    let mut l = |t: String| {
        s.push_str(&t);
        s.push('\n');
    };
    l("=== Teste de velocidade do adaptador ===".into());
    if r.simulado {
        l("(SIMULADOR: nenhum carro nem adaptador foram usados)".into());
    }
    l(format!("Conexão: {}", r.conexao));
    l(format!("Adaptador: {}", r.adaptador));
    l(format!("Protocolo: {}", r.protocolo));
    l(format!(
        "Pedidos: {} (só leitura, modos 01 e 09)",
        r.pedidos_usados.join(" ")
    ));
    l(String::new());
    l("Rodadas (A = pedido normal, B = com o dígito de respostas):".into());
    for x in &r.rodadas {
        l(linha_rodada(x));
        for e in &x.exemplos_falha {
            l(format!("      falha: {e}"));
        }
    }
    l(String::new());
    for c in &r.comparacoes {
        l(linha_comparacao(c));
    }
    l(String::new());
    l(format!("VEREDITO: {}", r.veredito_geral));
    l(if r.adaptador_restaurado {
        "Adaptador restaurado (ATD e ATZ).".into()
    } else {
        "Não deu para restaurar o adaptador sozinho: desligue e ligue o adaptador na tomada do carro.".into()
    });
    s
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_leitura_simples_passa() {
        for ok in [
            "010C",
            "010c",
            "010C1",
            "0900",
            "09002",
            "01 0D",
            "010C0D05",
            "010C0D051",
            "010C0D0504110B",
            "010C0D0504110B1",
        ] {
            assert!(pedido_permitido(ok), "{ok}");
        }
        for ruim in [
            "04",
            "ATZ",
            "ATSP6",
            "2201",
            "010C0",
            "010CA",
            "010",
            "03",
            "14",
            "0A00",
            "0902",
            "09000D",
            "010C0D0504110B0F",
            "0100010203040506070809",
        ] {
            assert!(!pedido_permitido(ruim), "{ruim}");
        }
    }

    #[test]
    fn so_at_temporario_passa() {
        for ok in ["ATRV", "ATS0", "ATS1", "ATAT0", "ATAT2", "ATST0A", "ATST10"] {
            assert!(at_permitido(ok), "{ok}");
        }
        for ruim in [
            "ATZ",
            "ATPP 0C SV 19",
            "ATSD01",
            "ATBRD23",
            "ATCV1200",
            "ATSP6",
            "ATSH7E0",
            "ATCAF0",
            "ATLP",
            "ATST",
            "ATST100",
            "ATATA",
            "ATWM01",
        ] {
            assert!(!at_permitido(ruim), "{ruim}");
        }
    }

    #[test]
    fn classifica_respostas() {
        let rpm = Pedido::novo(1, vec![(0x0C, 2)]);
        assert_eq!(
            classificar("41 0C 1A F8\r\r>", "010C", &rpm).0,
            Resultado::Ok
        );
        assert_eq!(
            classificar("41 0C 1A F8\r\r>", "010C", &rpm).2,
            vec![("010C".to_string(), 6904.0)]
        );
        assert_eq!(
            classificar("41 0C 1A F8\r41 0C 1A F9\r\r>", "010C", &rpm).1,
            2
        );
        assert_eq!(
            classificar("NO DATA\r\r>", "010C", &rpm).0,
            Resultado::SemDados
        );
        assert_eq!(classificar("?\r\r>", "010C1", &rpm).0, Resultado::Recusado);
        assert_eq!(
            classificar("41 0C 1A\r\r>", "010C", &rpm).0,
            Resultado::Cortada
        );
        assert_eq!(
            classificar("CAN ERROR\r\r>", "010C", &rpm).0,
            Resultado::Erro
        );
        let grupo = Pedido::novo(1, vec![(0x0C, 2), (0x0D, 1)]);
        let (r, n, v) = classificar("41 0C 1A F8 0D 32\r\r>", "010C0D", &grupo);
        assert_eq!((r, n, v.len()), (Resultado::Ok, 1, 2));
        assert_eq!(
            classificar("41 0C 1A F8 0D\r\r>", "010C0D", &grupo).0,
            Resultado::Cortada
        );
        // Resposta parcial de outra central antes da resposta completa do motor.
        let (r, n, v) = classificar("41 0C 1A F8\r41 0C 1A F8 0D 32\r\r>", "010C0D", &grupo);
        assert_eq!(
            (r, n, v),
            (
                Resultado::Ok,
                2,
                vec![("010C".to_string(), 6904.0), ("010D".to_string(), 50.0)]
            )
        );
        let (r, n, v) = classificar("41 0D 32\r41 0C 1A F8 0D 32\r\r>", "010C0D", &grupo);
        assert_eq!((r, n, v.len()), (Resultado::Ok, 2, 2));
    }

    #[test]
    fn montar_pedidos_exclui_0900_para_comparacao_modo01() {
        let pedidos: Vec<String> = montar_pedidos(PIDS_MODO01)
            .into_iter()
            .map(|p| p.cmd)
            .collect();
        let grupos1: Vec<String> = montar_grupos(PIDS_MODO01, 1)
            .into_iter()
            .map(|p| p.cmd)
            .collect();
        assert_eq!(pedidos, grupos1);
        assert!(!pedidos.iter().any(|c| c == "0900"));
    }

    #[test]
    fn grupos_que_cabem_em_uma_mensagem() {
        let pids = [
            (0x0C, 2),
            (0x0D, 1),
            (0x05, 1),
            (0x04, 1),
            (0x11, 1),
            (0x0F, 1),
        ];
        let g: Vec<String> = montar_grupos(&pids, UM_QUADRO)
            .into_iter()
            .map(|p| p.cmd)
            .collect();
        assert_eq!(g, ["010C0D", "01050411", "010F"]);
        let seis: Vec<String> = montar_grupos(&pids, 0).into_iter().map(|p| p.cmd).collect();
        assert_eq!(seis, ["010C0D0504110F"]);
        let dois: Vec<String> = montar_grupos(&pids, 2).into_iter().map(|p| p.cmd).collect();
        assert_eq!(dois.len(), 3);
        // Todo grupo montado passa pelo filtro de segurança.
        for cmd in g.iter().chain(&seis) {
            assert!(
                pedido_permitido(cmd) && pedido_permitido(&format!("{cmd}1")),
                "{cmd}"
            );
        }
    }

    #[test]
    fn comparacao_por_leituras_decide_pelo_total() {
        let mut c = Comparacao {
            rotulo: "x".into(),
            digito: Some(1),
            mediana_a_ms: 63.6,
            mediana_b_ms: 14.0,
            ganho_ms: 49.6,
            ganho_pct: 78.0,
            leituras_por_s_a: 91.0,
            leituras_por_s_b: 60.0,
            respostas_a: 1.0,
            respostas_b: 1.0,
            taxa_falha_a_pct: 0.0,
            taxa_falha_b_pct: 0.0,
            diferenca_valores_pct: 0.0,
            consistente: true,
            veredito: Veredito::Ganhou,
            texto: String::new(),
        };
        ajustar_por_leituras(&mut c);
        assert_eq!(c.veredito, Veredito::Piorou, "{}", c.texto);
        c.leituras_por_s_b = 140.0;
        c.veredito = Veredito::Ganhou;
        ajustar_por_leituras(&mut c);
        assert_eq!(c.veredito, Veredito::Ganhou);
        c.leituras_por_s_b = 93.0;
        ajustar_por_leituras(&mut c);
        assert_eq!(c.veredito, Veredito::SemDiferenca);
        c.veredito = Veredito::ErroNoAdaptador;
        ajustar_por_leituras(&mut c);
        assert_eq!(c.veredito, Veredito::ErroNoAdaptador);
    }

    #[test]
    fn estatisticas_basicas() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        let e = estatisticas(&v);
        assert_eq!(
            (e.n, e.min_ms, e.max_ms, e.p95_ms, e.mediana_ms),
            (100, 1.0, 100.0, 95.0, 50.5)
        );
    }
}

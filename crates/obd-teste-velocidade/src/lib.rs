//! Teste de velocidade do adaptador ELM327.
//!
//! Hipótese: com duas centrais respondendo a cada pergunta, o adaptador espera
//! o tempo limite adaptativo antes de entregar a resposta. O ELM327 aceita um
//! dígito no fim do pedido OBD (`010C1`) dizendo quantas respostas esperar, o
//! que poderia encurtar essa espera.
//!
//! Esta ferramenta é separada do programa principal e **só lê**: pedidos dos
//! modos 01 e 09 (mesmos PIDs que o app lê), nada de escrita, apagar códigos
//! ou comandos de configuração permanente (regras P1 e P2). O que ela faz:
//! rodadas alternadas A (pedido normal) e B (com o dígito), em A-B-A-B-A, para
//! descartar variação, e compara tempo, erros, respostas e valores.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use obd_core::elm327::Elm327;
use obd_core::response::clean_lines;
use obd_core::safety::check_terminal_command;
use obd_core::{ObdError, Result};
use serde::Serialize;

pub mod sim;

/// Pedidos usados: `(modo+PID, bytes de dados esperados)`. São PIDs que o app
/// já lê; todos de leitura (modos 01 e 09).
pub const PEDIDOS: &[(&str, usize)] = &[
    ("010C", 2), // rotação
    ("010D", 1), // velocidade
    ("0105", 1), // temperatura do líquido
    ("0104", 1), // carga do motor
    ("0111", 1), // posição do acelerador
    ("010B", 1), // pressão do coletor
    ("010F", 1), // temperatura do ar
    ("0900", 4), // PIDs do modo 09 suportados (não lê o chassi)
];

/// Só deixa passar pedidos de leitura simples: modo 01 ou 09, um PID, e no
/// máximo um dígito 1-9 no fim. Qualquer outra coisa é recusada.
pub fn pedido_permitido(cmd: &str) -> bool {
    let c = obd_core::safety::normalize(cmd);
    let (base, digito_ok) = match c.len() {
        4 => (c.as_str(), true),
        5 => (&c[..4], matches!(c.as_bytes()[4], b'1'..=b'9')),
        _ => return false,
    };
    digito_ok
        && base.bytes().all(|b| b.is_ascii_hexdigit())
        && (base.starts_with("01") || base.starts_with("09"))
        && check_terminal_command(base).is_ok()
}

/// Resultado de um pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resultado {
    Ok,
    SemDados,
    /// O adaptador respondeu `?` (não entende o comando).
    Recusado,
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
    pub valor: Option<f64>,
}

/// Interpreta a resposta bruta do adaptador a `cmd` (sem o dígito).
pub fn classificar(
    raw: &str,
    enviado: &str,
    base: &str,
    bytes: usize,
) -> (Resultado, usize, Option<f64>) {
    let prefixo = format!(
        "{:02X}{}",
        u8::from_str_radix(&base[..2], 16).unwrap_or(0) + 0x40,
        &base[2..]
    );
    let linhas = clean_lines(raw, enviado);
    let mut respostas = 0;
    let mut valor = None;
    let mut cortada = false;
    let mut recusado = false;
    let mut sem_dados = false;
    for l in &linhas {
        let c: String = l
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        if c == "?" {
            recusado = true;
        } else if c.contains("NODATA") {
            sem_dados = true;
        } else if let Some(dados) = c.strip_prefix(&prefixo) {
            if dados.len() % 2 != 0 || !dados.bytes().all(|b| b.is_ascii_hexdigit()) {
                cortada = true;
            } else if dados.len() / 2 < bytes {
                respostas += 1;
                cortada = true;
            } else {
                respostas += 1;
                if valor.is_none() {
                    let mut v = 0.0;
                    for i in 0..bytes {
                        v = v * 256.0
                            + f64::from(
                                u8::from_str_radix(&dados[2 * i..2 * i + 2], 16).unwrap_or(0),
                            );
                    }
                    valor = Some(v);
                }
            }
        }
    }
    let r = if recusado {
        Resultado::Recusado
    } else if respostas == 0 && sem_dados {
        Resultado::SemDados
    } else if cortada {
        Resultado::Cortada
    } else if respostas == 0 {
        Resultado::Erro
    } else {
        Resultado::Ok
    };
    (r, respostas, valor)
}

/// Faz um pedido e mede o tempo (do envio até o `>` do adaptador).
pub fn pedir(elm: &mut Elm327, base: &str, bytes: usize, digito: Option<u8>) -> Result<Amostra> {
    let cmd = match digito {
        Some(d) => format!("{base}{d}"),
        None => base.to_string(),
    };
    if !pedido_permitido(&cmd) {
        return Err(ObdError::Refused("blocked_write"));
    }
    let t0 = Instant::now();
    let raw = elm.raw_command(&cmd, Duration::from_millis(2_000));
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    match raw {
        Ok(raw) => {
            let (resultado, respostas, valor) = classificar(&raw, &cmd, base, bytes);
            Ok(Amostra {
                ms,
                resultado,
                respostas,
                valor,
            })
        }
        Err(ObdError::Timeout) => Ok(Amostra {
            ms,
            resultado: Resultado::Timeout,
            respostas: 0,
            valor: None,
        }),
        Err(ObdError::NotConnected) => Err(ObdError::NotConnected),
        Err(ObdError::Io(e)) => Err(ObdError::Io(e)),
        Err(_) => Ok(Amostra {
            ms,
            resultado: Resultado::Erro,
            respostas: 0,
            valor: None,
        }),
    }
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

/// Uma rodada de medição.
#[derive(Debug, Clone, Serialize)]
pub struct Rodada {
    pub nome: String,
    /// `None` = pedidos normais (A); `Some(n)` = com o dígito n (B).
    pub digito: Option<u8>,
    pub duracao_s: f64,
    pub pedidos: usize,
    pub pedidos_por_s: f64,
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
    #[serde(skip)]
    pub latencias_ms: Vec<f64>,
    #[serde(skip)]
    pub valores_brutos: BTreeMap<String, Vec<f64>>,
}

impl Rodada {
    pub fn falhas(&self) -> usize {
        self.pedidos - self.ok - self.sem_dados
    }
    pub fn taxa_falha(&self) -> f64 {
        if self.pedidos == 0 {
            0.0
        } else {
            self.falhas() as f64 / self.pedidos as f64
        }
    }
}

/// Ordem das rodadas: A, B(d1), A, B(d2), A...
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
    /// Pedidos a alternar (já filtrados pelo que o carro suporta).
    pub pedidos: Vec<(String, usize)>,
}

/// Roda uma rodada por `duracao`. `progresso` recebe uma linha a cada ~5 s.
pub fn rodar(
    m: &mut Medida<'_>,
    nome: &str,
    digito: Option<u8>,
    duracao: Duration,
    progresso: &mut dyn FnMut(&str),
) -> Result<Rodada> {
    let inicio = Instant::now();
    let mut ultimo_aviso = inicio;
    let (mut pedidos, mut ok, mut sem_dados, mut recusados, mut timeouts, mut cortadas, mut erros) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut total_respostas = 0usize;
    let mut lat = Vec::new();
    let mut brutos: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut apos_falha = false;
    let mut seguidas = 0usize;
    let mut interrompida = false;
    let mut i = 0usize;
    while inicio.elapsed() < duracao {
        let (base, bytes) = m.pedidos[i % m.pedidos.len()].clone();
        i += 1;
        let a = pedir(m.elm, &base, bytes, digito)?;
        pedidos += 1;
        match a.resultado {
            Resultado::Ok => ok += 1,
            Resultado::SemDados => sem_dados += 1,
            Resultado::Recusado => recusados += 1,
            Resultado::Timeout => timeouts += 1,
            Resultado::Cortada => cortadas += 1,
            Resultado::Erro => erros += 1,
        }
        total_respostas += a.respostas;
        // Depois de uma falha o programa confere o adaptador antes do próximo
        // pedido: esse tempo extra não é do pedido e fica fora da estatística.
        if a.resultado == Resultado::Ok && !apos_falha {
            lat.push(a.ms);
        }
        if let Some(v) = a.valor {
            brutos.entry(base).or_default().push(v);
        }
        apos_falha = !matches!(a.resultado, Resultado::Ok | Resultado::SemDados);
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
    let dur = inicio.elapsed().as_secs_f64();
    let valores = brutos
        .iter()
        .map(|(k, v)| (k.clone(), arred(mediana(v))))
        .collect();
    Ok(Rodada {
        nome: nome.to_string(),
        digito,
        duracao_s: arred(dur),
        pedidos,
        pedidos_por_s: arred(pedidos as f64 / dur.max(0.001)),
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
    pub digito: u8,
    pub mediana_a_ms: f64,
    pub mediana_b_ms: f64,
    /// Positivo = B (com dígito) é mais rápido.
    pub ganho_ms: f64,
    pub ganho_pct: f64,
    pub respostas_a: f64,
    pub respostas_b: f64,
    pub taxa_falha_a_pct: f64,
    pub taxa_falha_b_pct: f64,
    /// Maior diferença entre os valores lidos em A e em B, em % do valor.
    pub diferenca_valores_pct: f64,
    /// A rodada B foi melhor (ou pior) que as duas rodadas A vizinhas.
    pub consistente: bool,
    pub veredito: Veredito,
    pub texto: String,
}

fn media_resp(rs: &[&Rodada]) -> f64 {
    let (s, n) = rs.iter().fold((0.0, 0.0), |(s, n), r| {
        (s + r.respostas_por_pedido * r.ok as f64, n + r.ok as f64)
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

/// Compara cada rodada B com todas as rodadas A.
pub fn comparar(rodadas: &[Rodada]) -> Vec<Comparacao> {
    let a: Vec<&Rodada> = rodadas.iter().filter(|r| r.digito.is_none()).collect();
    let pool_a: Vec<f64> = a
        .iter()
        .flat_map(|r| r.latencias_ms.iter().copied())
        .collect();
    let med_a = mediana(&pool_a);
    let mut out = Vec::new();
    for (idx, b) in rodadas.iter().enumerate() {
        let Some(d) = b.digito else { continue };
        let med_b = mediana(&b.latencias_ms);
        let ganho = med_a - med_b;
        let pct = if med_a > 0.0 {
            ganho / med_a * 100.0
        } else {
            0.0
        };
        let vizinhas: Vec<f64> = [idx.checked_sub(1), Some(idx + 1)]
            .into_iter()
            .flatten()
            .filter_map(|i| rodadas.get(i))
            .filter(|r| r.digito.is_none())
            .map(|r| mediana(&r.latencias_ms))
            .collect();
        let limite = (3.0f64).max(med_a * 0.05);
        let melhor = !vizinhas.is_empty() && vizinhas.iter().all(|v| v - med_b >= limite);
        let pior = !vizinhas.is_empty() && vizinhas.iter().all(|v| med_b - v >= limite);
        // Valores lidos: mediana por pedido em A (todas as rodadas) contra B.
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
        let (ra, rb) = (media_resp(&a), b.respostas_por_pedido);
        let (fa, fb) = (pct_falha(&a), pct_falha(&[b]));
        let poucos = pool_a.len() < 20 || b.latencias_ms.len() < 10;
        let recusou =
            b.pedidos > 0 && (b.recusados * 2 >= b.pedidos || b.ok == 0 && b.sem_dados < b.pedidos);
        let (veredito, mut texto) = if recusou {
            (
                Veredito::ErroNoAdaptador,
                format!(
                    "Erro neste adaptador: com o dígito {d} ele recusou ou falhou em {fb:.0}% dos pedidos (sem o dígito: {fa:.0}%). Não use esse recurso com ele."
                ),
            )
        } else if poucos {
            (
                Veredito::Inconclusivo,
                format!(
                    "Poucas medições para concluir sobre o dígito {d}. Repita com um tempo maior (--duracao)."
                ),
            )
        } else if melhor && ganho >= limite {
            (
                Veredito::Ganhou,
                format!(
                    "Com o dígito {d} ganhou {ganho:.1} ms por pedido ({pct:.0}% mais rápido): mediana de {med_a:.1} ms para {med_b:.1} ms."
                ),
            )
        } else if pior && -ganho >= limite {
            (
                Veredito::Piorou,
                format!(
                    "Com o dígito {d} ficou {:.1} ms mais lento por pedido: mediana de {med_a:.1} ms para {med_b:.1} ms.",
                    -ganho
                ),
            )
        } else {
            (
                Veredito::SemDiferenca,
                format!(
                    "Sem diferença com o dígito {d}: mediana de {med_a:.1} ms (A) contra {med_b:.1} ms (B), dentro da variação entre as rodadas A."
                ),
            )
        };
        if matches!(veredito, Veredito::Ganhou) && rb + 0.2 < ra {
            texto.push_str(&format!(
                " Atenção: nesse modo vieram menos respostas por pedido ({rb:.2} contra {ra:.2}); o ganho pode vir de ignorar a resposta de uma das centrais."
            ));
        }
        if fb > fa + 2.0 && !matches!(veredito, Veredito::ErroNoAdaptador) {
            texto.push_str(&format!(
                " Atenção: mais falhas com o dígito ({fb:.1}% contra {fa:.1}%)."
            ));
        }
        if dif > 10.0 {
            texto.push_str(&format!(" Atenção: valores lidos diferem até {dif:.0}% entre A e B (pode ser só o carro mudando de rotação)."));
        }
        out.push(Comparacao {
            digito: d,
            mediana_a_ms: arred(med_a),
            mediana_b_ms: arred(med_b),
            ganho_ms: arred(ganho),
            ganho_pct: arred(pct),
            respostas_a: ra,
            respostas_b: rb,
            taxa_falha_a_pct: fa,
            taxa_falha_b_pct: fb,
            diferenca_valores_pct: arred(dif),
            consistente: melhor || pior,
            veredito,
            texto,
        });
    }
    out
}

/// Relatório completo (sem chassi/VIN: a ferramenta nunca lê o chassi).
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
            "GANHOU {:.1} ms por pedido com o dígito {} ({:.0}% mais rápido){aviso}.",
            g.ganho_ms, g.digito, g.ganho_pct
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
        l(format!(
            "  {:<3} {:>4} pedidos {:>5.1}/s | mediana {:>6.1} ms  média {:>6.1}  p95 {:>6.1}  mín {:>6.1}  máx {:>6.1} | respostas/pedido {:.2} | sem dados {}, recusados {}, timeouts {}, cortadas {}, outros erros {}{}",
            x.nome,
            x.pedidos,
            x.pedidos_por_s,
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
        ));
    }
    l(String::new());
    for c in &r.comparacoes {
        l(format!("Dígito {}: {}", c.digito, c.texto));
        l(format!(
            "  A {:.1} ms -> B {:.1} ms | respostas/pedido {:.2} -> {:.2} | falhas {:.1}% -> {:.1}% | valores diferem até {:.1}%{}",
            c.mediana_a_ms,
            c.mediana_b_ms,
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
        ));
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
        for ok in ["010C", "010c", "010C1", "0900", "09002", "01 0D"] {
            assert!(pedido_permitido(ok), "{ok}");
        }
        for ruim in [
            "04", "0100FF", "ATZ", "ATSP6", "2201", "010C0", "010CA", "0902", "010", "03", "14",
            "0A00",
        ] {
            if ruim == "0902" {
                // Chassi é modo 09 válido e de leitura; a ferramenta apenas não o pede.
                assert!(pedido_permitido(ruim));
            } else {
                assert!(!pedido_permitido(ruim), "{ruim}");
            }
        }
    }

    #[test]
    fn classifica_respostas() {
        assert_eq!(
            classificar("41 0C 1A F8\r\r>", "010C", "010C", 2),
            (Resultado::Ok, 1, Some(6904.0))
        );
        assert_eq!(
            classificar("41 0C 1A F8\r41 0C 1A F9\r\r>", "010C", "010C", 2).1,
            2
        );
        assert_eq!(
            classificar("NO DATA\r\r>", "010C", "010C", 2).0,
            Resultado::SemDados
        );
        assert_eq!(
            classificar("?\r\r>", "010C1", "010C", 2).0,
            Resultado::Recusado
        );
        assert_eq!(
            classificar("41 0C 1A\r\r>", "010C", "010C", 2).0,
            Resultado::Cortada
        );
        assert_eq!(
            classificar("CAN ERROR\r\r>", "010C", "010C", 2).0,
            Resultado::Erro
        );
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

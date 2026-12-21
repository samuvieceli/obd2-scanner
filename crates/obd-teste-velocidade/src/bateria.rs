//! Bateria completa: vários testes seguidos, cada um comparado com a
//! configuração normal, mais testes de qualidade da conexão. Gera um relatório
//! completo para análise (texto, JSON e CSV com todos os pedidos).

use std::time::{Duration, Instant};

use obd_core::Result;
use obd_core::elm327::Elm327;
use serde::Serialize;

use crate::{
    Comparacao, Medida, Pedido, Resultado, Rodada, UM_QUADRO, Variante, Veredito,
    ajustar_por_leituras, comparar_par, enviar_at, estatisticas, linha_comparacao, linha_rodada,
    mediana, pedir, rodar,
};

/// Um teste: a configuração normal (A) contra uma variação (B), em A-B-A.
pub struct Experimento {
    pub id: &'static str,
    pub titulo: &'static str,
    /// A pergunta que o teste responde, em linguagem simples.
    pub hipotese: &'static str,
    pub rotulo: &'static str,
    /// Compara pelas leituras por segundo (testes de agrupamento).
    pub por_leituras: bool,
    pub base: Variante,
    pub teste: Variante,
}

fn v(at: &[&str], digito: Option<u8>, multi: bool) -> Variante {
    Variante {
        at: at.iter().map(|s| s.to_string()).collect(),
        digito,
        multi,
        grupo: 0,
    }
}

fn grupo(digito: Option<u8>, tamanho: usize) -> Variante {
    Variante {
        at: vec![],
        digito,
        multi: true,
        grupo: tamanho,
    }
}

pub fn experimentos() -> Vec<Experimento> {
    vec![
        Experimento {
            id: "grupo",
            titulo: "Vários parâmetros por pedido, com o dígito 1",
            hipotese: "O app pede até 6 parâmetros de uma vez. O dígito 1 também acelera assim?",
            rotulo: "o dígito 1 com vários parâmetros por pedido",
            por_leituras: true,
            base: v(&[], None, true),
            teste: v(&[], Some(1), true),
        },
        Experimento {
            id: "um_quadro",
            titulo: "Grupos curtos (cabem em uma mensagem) com o dígito 1",
            hipotese: "Grupos pequenos, que o carro responde em uma única mensagem, funcionam com o dígito 1 e leem mais por segundo que os 6 de hoje?",
            rotulo: "grupos curtos com o dígito 1",
            por_leituras: true,
            base: grupo(None, 0),
            teste: grupo(Some(1), UM_QUADRO),
        },
        Experimento {
            id: "um_quadro_normal",
            titulo: "Grupos curtos (cabem em uma mensagem), modo normal",
            hipotese: "Só o tamanho do grupo já muda a velocidade de leitura, sem o dígito?",
            rotulo: "grupos curtos sem o dígito",
            por_leituras: true,
            base: grupo(None, 0),
            teste: grupo(None, UM_QUADRO),
        },
        Experimento {
            id: "sem_espacos",
            titulo: "Respostas sem espaços (ATS0), com o dígito 1",
            hipotese: "Respostas mais curtas na linha serial poupam alguns milissegundos?",
            rotulo: "respostas sem espaços (ATS0)",
            por_leituras: false,
            base: v(&[], Some(1), false),
            teste: v(&["ATS0"], Some(1), false),
        },
        Experimento {
            id: "adaptativo2",
            titulo: "Espera adaptativa agressiva (ATAT2)",
            hipotese: "Um modo em que o adaptador aprende a esperar menos dispensa o dígito?",
            rotulo: "a espera adaptativa agressiva (ATAT2)",
            por_leituras: false,
            base: v(&[], None, false),
            teste: v(&["ATAT2"], None, false),
        },
        Experimento {
            id: "espera_40",
            titulo: "Espera fixa de 40 ms (ATAT0 + ATST0A)",
            hipotese: "Uma espera fixa curta acelera sem perder respostas?",
            rotulo: "a espera fixa de 40 ms",
            por_leituras: false,
            base: v(&[], None, false),
            teste: v(&["ATAT0", "ATST0A"], None, false),
        },
        Experimento {
            id: "espera_64",
            titulo: "Espera fixa de 64 ms (ATAT0 + ATST10)",
            hipotese: "Uma espera fixa um pouco maior é mais segura e ainda mais rápida?",
            rotulo: "a espera fixa de 64 ms",
            por_leituras: false,
            base: v(&[], None, false),
            teste: v(&["ATAT0", "ATST10"], None, false),
        },
    ]
}

#[derive(Debug, Clone, Serialize)]
pub struct ResultadoExperimento {
    pub id: String,
    pub titulo: String,
    pub hipotese: String,
    pub rodadas: Vec<Rodada>,
    pub comparacao: Option<Comparacao>,
    /// Quando o teste não pôde rodar (o adaptador recusou um comando).
    pub observacao: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PisoLink {
    pub comando: String,
    pub pedidos: usize,
    pub falhas: usize,
    pub mediana_ms: f64,
    pub p95_ms: f64,
    pub min_ms: f64,
    pub max_ms: f64,
    pub leitura: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RespostasPorPedido {
    pub pedido: String,
    pub pedidos: usize,
    pub media_respostas: f64,
    pub max_respostas: usize,
    pub mediana_ms: f64,
    pub falhas: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Estabilidade {
    pub minutos: f64,
    pub configuracao: String,
    pub fatias: Vec<Rodada>,
    pub pedidos: usize,
    pub falhas: usize,
    pub falhas_por_mil: f64,
    pub tempos_acima_de_150_ms: usize,
    pub maior_pausa_ms: f64,
    /// Variação da mediana entre a primeira e a última fatia, em %.
    pub deriva_pct: f64,
    pub nota: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Conexao {
    pub porta: String,
    pub velocidade: u32,
    pub detectada_automaticamente: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdaptadorInfo {
    pub versao: String,
    pub protocolo: String,
    pub clone_provavel: bool,
    pub tensao_inicial: String,
    pub tensao_final: String,
    pub comandos_nao_aceitos: Vec<String>,
    pub pids_suportados: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Bateria {
    pub ferramenta: String,
    pub versao: String,
    pub inicio_unix: u64,
    pub duracao_total_s: f64,
    pub sistema: String,
    pub simulado: bool,
    pub conexao: Conexao,
    pub adaptador: AdaptadorInfo,
    pub piso_link: Option<PisoLink>,
    pub respostas_por_pedido: Vec<RespostasPorPedido>,
    pub experimentos: Vec<ResultadoExperimento>,
    pub estabilidade: Option<Estabilidade>,
    pub conclusoes: Vec<String>,
    pub adaptador_restaurado: bool,
}

/// Reinicia o adaptador, aplica a configuração da variante e descarta uns
/// pedidos de aquecimento (o primeiro depois do reinício procura o protocolo).
/// Devolve `false` se o adaptador recusou algum comando.
pub fn preparar(m: &mut Medida<'_>, var: &Variante) -> Result<bool> {
    m.elm.reset_adapter()?;
    for cmd in &var.at {
        if !enviar_at(m.elm, cmd)? {
            return Ok(false);
        }
    }
    let lista = m.lista(var);
    for p in lista
        .iter()
        .cycle()
        .take(6)
        .cloned()
        .collect::<Vec<Pedido>>()
    {
        pedir(m.elm, &p, var.digito)?;
    }
    Ok(true)
}

/// Tensão que o próprio adaptador mede (`ATRV`), como texto.
pub fn tensao(elm: &mut Elm327) -> String {
    elm.raw_command("ATRV", Duration::from_millis(1_500))
        .ok()
        .and_then(|r| {
            obd_core::response::clean_lines(&r, "ATRV")
                .into_iter()
                .next()
        })
        .unwrap_or_else(|| "sem resposta".into())
}

/// Tempo de um comando que não vai ao carro: o mínimo do rádio e da porta.
pub fn medir_piso(elm: &mut Elm327, n: usize) -> Result<PisoLink> {
    let mut ms = Vec::new();
    let mut falhas = 0;
    let mut leitura = "sem resposta".to_owned();
    for _ in 0..n {
        if elm.link_lost() {
            return Err(obd_core::ObdError::NotConnected);
        }
        let t0 = Instant::now();
        match elm.battery_voltage() {
            Err(e) if elm.link_lost() || matches!(e, obd_core::ObdError::AdapterReset) => {
                return Err(e);
            }
            Ok(v) => {
                ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                leitura = format!("{v:.1}V");
            }
            Err(_) => falhas += 1,
        }
    }
    let e = estatisticas(&ms);
    Ok(PisoLink {
        comando: "ATRV".into(),
        pedidos: n,
        falhas,
        mediana_ms: e.mediana_ms,
        p95_ms: e.p95_ms,
        min_ms: e.min_ms,
        max_ms: e.max_ms,
        leitura,
    })
}

/// Quantas respostas cada pedido recebe (mostra quais têm mais de uma central).
pub fn medir_respostas(m: &mut Medida<'_>, por_pedido: usize) -> Result<Vec<RespostasPorPedido>> {
    let mut out = Vec::new();
    for p in m.unicos.clone() {
        let (mut resp, mut ms, mut falhas) = (Vec::new(), Vec::new(), 0);
        for _ in 0..por_pedido {
            let a = pedir(m.elm, &p, None)?;
            match a.resultado {
                Resultado::Ok => {
                    resp.push(a.respostas);
                    ms.push(a.ms);
                }
                Resultado::SemDados => {}
                _ => falhas += 1,
            }
        }
        out.push(RespostasPorPedido {
            pedido: p.cmd.clone(),
            pedidos: por_pedido,
            media_respostas: if resp.is_empty() {
                0.0
            } else {
                (resp.iter().sum::<usize>() as f64 / resp.len() as f64 * 100.0).round() / 100.0
            },
            max_respostas: resp.iter().copied().max().unwrap_or(0),
            mediana_ms: (mediana(&ms) * 10.0).round() / 10.0,
            falhas,
        });
    }
    Ok(out)
}

/// Roda um experimento: A, B, A.
pub fn rodar_experimento(
    m: &mut Medida<'_>,
    e: &Experimento,
    duracao: Duration,
    progresso: &mut dyn FnMut(&str),
) -> Result<ResultadoExperimento> {
    let mut res = ResultadoExperimento {
        id: e.id.into(),
        titulo: e.titulo.into(),
        hipotese: e.hipotese.into(),
        rodadas: vec![],
        comparacao: None,
        observacao: None,
    };
    for (nome, var, desc) in [
        (format!("{}-A1", e.id), &e.base, "normal"),
        (format!("{}-B", e.id), &e.teste, "variação"),
        (format!("{}-A2", e.id), &e.base, "normal"),
    ] {
        progresso(&format!("Rodada {nome} ({desc})..."));
        if !preparar(m, var)? {
            res.observacao = Some(format!(
                "O adaptador não aceitou um dos comandos ({}): teste pulado.",
                var.at.join(" ")
            ));
            res.rodadas.clear();
            return Ok(res);
        }
        res.rodadas
            .push(rodar(m, &nome, desc, var, duracao, progresso)?);
    }
    let a = [&res.rodadas[0], &res.rodadas[2]];
    let mut c = comparar_par(e.rotulo, e.teste.digito, &a, &res.rodadas[1], &a);
    if e.por_leituras {
        ajustar_por_leituras(&mut c);
    }
    res.comparacao = Some(c);
    Ok(res)
}

/// Mede a estabilidade por vários minutos, em fatias de 60 s.
pub fn rodar_estabilidade(
    m: &mut Medida<'_>,
    minutos: f64,
    var: &Variante,
    progresso: &mut dyn FnMut(&str),
) -> Result<Estabilidade> {
    if !minutos.is_finite() || minutos <= 0.0 {
        return Err(obd_core::ObdError::Connection("duração inválida".into()));
    }
    if !preparar(m, var)? {
        return Err(obd_core::ObdError::UnknownCommand);
    }
    let fatias_n = (minutos.ceil() as usize).max(1);
    let dur = Duration::from_secs_f64((minutos * 60.0 / fatias_n as f64).max(0.2));
    let mut fatias = Vec::new();
    let inicio = Instant::now();
    for i in 1..=fatias_n {
        progresso(&format!("Estabilidade: minuto {i} de {fatias_n}..."));
        let offset = inicio.elapsed().as_secs_f64();
        let mut fatia = rodar(m, &format!("E{i}"), "estabilidade", var, dur, progresso)?;
        for x in &mut fatia.registros {
            x.t_s += offset;
        }
        fatias.push(fatia);
    }
    let pedidos: usize = fatias.iter().map(|r| r.pedidos).sum();
    let falhas: usize = fatias.iter().map(|r| r.falhas()).sum();
    let lentos = fatias
        .iter()
        .flat_map(|r| &r.latencias_ms)
        .filter(|&&x| x > 150.0)
        .count();
    let mut pausa = 0.0f64;
    let mut ant: Option<f64> = None;
    for r in &fatias {
        for x in r.registros.iter().filter(|x| x.resultado == Resultado::Ok) {
            if let Some(a) = ant {
                pausa = pausa.max((x.t_s - a) * 1000.0);
            }
            ant = Some(x.t_s);
        }
    }
    let deriva = if fatias.len() >= 2 {
        let (primeira, ultima) = (
            mediana(&fatias[0].latencias_ms),
            mediana(&fatias[fatias.len() - 1].latencias_ms),
        );
        if primeira > 0.0 {
            (ultima - primeira) / primeira * 100.0
        } else {
            0.0
        }
    } else {
        0.0
    };
    let por_mil = if pedidos > 0 {
        falhas as f64 / pedidos as f64 * 1000.0
    } else {
        0.0
    };
    let nota = if pedidos == 0 {
        "Sem medições.".to_string()
    } else if por_mil <= 2.0 && deriva.abs() <= 20.0 && lentos * 200 <= pedidos {
        "Conexão estável: poucas falhas e tempo constante.".to_string()
    } else if por_mil > 20.0 {
        "Conexão instável: muitas falhas. Veja a lista de falhas no relatório.".to_string()
    } else {
        "Conexão com algumas oscilações: veja os tempos por minuto e as falhas.".to_string()
    };
    Ok(Estabilidade {
        minutos,
        configuracao: format!("dígito {:?}, AT {:?}", var.digito, var.at),
        pedidos,
        falhas,
        falhas_por_mil: (por_mil * 10.0).round() / 10.0,
        tempos_acima_de_150_ms: lentos,
        maior_pausa_ms: (pausa * 10.0).round() / 10.0,
        deriva_pct: (deriva * 10.0).round() / 10.0,
        nota,
        fatias,
    })
}

/// Frases de conclusão em linguagem simples, para quem lê (e para a análise).
pub fn conclusoes(b: &Bateria) -> Vec<String> {
    let mut c = Vec::new();
    if let Some(p) = &b.piso_link {
        c.push(format!(
            "Piso do rádio/porta: um comando que não vai ao carro leva {:.1} ms (mediana; mínimo {:.1}, p95 {:.1}). Nenhum pedido ao carro pode ser mais rápido que isso.",
            p.mediana_ms, p.min_ms, p.p95_ms
        ));
    }
    let duas: Vec<&str> = b
        .respostas_por_pedido
        .iter()
        .filter(|r| r.media_respostas > 1.05)
        .map(|r| r.pedido.as_str())
        .collect();
    if !b.respostas_por_pedido.is_empty() {
        c.push(if duas.is_empty() {
            "Só uma central responde a cada pedido testado.".to_string()
        } else {
            format!("Mais de uma central responde a: {}.", duas.join(", "))
        });
    }
    for e in &b.experimentos {
        match (&e.comparacao, &e.observacao) {
            (Some(x), _) => c.push(format!("{}: {}", e.titulo, x.texto)),
            (_, Some(o)) => c.push(format!("{}: {o}", e.titulo)),
            _ => {}
        }
    }
    let melhor = b
        .experimentos
        .iter()
        .flat_map(|e| &e.rodadas)
        .chain(b.estabilidade.iter().flat_map(|s| &s.fatias))
        .max_by(|a, b| a.leituras_por_s.total_cmp(&b.leituras_por_s));
    if let Some(m) = melhor {
        c.push(format!(
            "Maior taxa medida: {:.1} leituras por segundo na rodada {} ({}).",
            m.leituras_por_s, m.nome, m.descricao
        ));
    }
    if let Some(s) = &b.estabilidade {
        c.push(format!(
            "Estabilidade em {:.0} min: {} falhas em {} pedidos ({:.1} por mil), {} tempos acima de 150 ms, maior pausa {:.0} ms, mediana variou {:+.1}%. {}",
            s.minutos, s.falhas, s.pedidos, s.falhas_por_mil, s.tempos_acima_de_150_ms, s.maior_pausa_ms, s.deriva_pct, s.nota
        ));
    }
    let ganhos: Vec<&str> = b
        .experimentos
        .iter()
        .filter_map(|e| e.comparacao.as_ref())
        .filter(|x| x.veredito == Veredito::Ganhou)
        .map(|x| x.rotulo.as_str())
        .collect();
    c.push(if ganhos.is_empty() {
        "Nenhuma das variações testadas foi mais rápida que a configuração normal.".to_string()
    } else {
        format!("Variações que aceleraram: {}.", ganhos.join("; "))
    });
    c
}

pub fn texto(b: &Bateria) -> String {
    let mut s = String::new();
    let mut l = |t: String| {
        s.push_str(&t);
        s.push('\n');
    };
    l("=== Relatório completo da conexão ===".into());
    if b.simulado {
        l("(SIMULADOR: nenhum carro nem adaptador foram usados)".into());
    }
    l(format!(
        "Ferramenta: {} {} | Sistema: {} | Duração: {:.0} s",
        b.ferramenta, b.versao, b.sistema, b.duracao_total_s
    ));
    l(format!(
        "Conexão: {} a {} baud{}",
        b.conexao.porta,
        b.conexao.velocidade,
        if b.conexao.detectada_automaticamente {
            " (detectada automaticamente)"
        } else {
            ""
        }
    ));
    l(format!(
        "Adaptador: {} | Protocolo: {} | Clone provável: {}",
        b.adaptador.versao,
        b.adaptador.protocolo,
        if b.adaptador.clone_provavel {
            "sim"
        } else {
            "não"
        }
    ));
    l(format!(
        "Tensão medida pelo adaptador: início {} | fim {}",
        b.adaptador.tensao_inicial, b.adaptador.tensao_final
    ));
    if !b.adaptador.comandos_nao_aceitos.is_empty() {
        l(format!(
            "Comandos que o adaptador não aceitou na preparação: {}",
            b.adaptador.comandos_nao_aceitos.join(" ")
        ));
    }
    l(format!(
        "Parâmetros do modo 01 suportados e usados: {}",
        b.adaptador.pids_suportados.join(" ")
    ));
    l(String::new());
    if let Some(p) = &b.piso_link {
        l(format!(
            "-- Piso do rádio/porta ({} x {}): mediana {:.1} ms, mín {:.1}, p95 {:.1}, máx {:.1}, falhas {} | leitura: {}",
            p.pedidos, p.comando, p.mediana_ms, p.min_ms, p.p95_ms, p.max_ms, p.falhas, p.leitura
        ));
    }
    if !b.respostas_por_pedido.is_empty() {
        l("-- Respostas por pedido (quantas centrais respondem):".into());
        for r in &b.respostas_por_pedido {
            l(format!(
                "   {} : média {:.2}, máximo {}, mediana {:.1} ms, falhas {}",
                r.pedido, r.media_respostas, r.max_respostas, r.mediana_ms, r.falhas
            ));
        }
    }
    l(String::new());
    for e in &b.experimentos {
        l(format!("== {} ==", e.titulo));
        l(format!("   Pergunta: {}", e.hipotese));
        for r in &e.rodadas {
            l(linha_rodada(r));
            for f in &r.exemplos_falha {
                l(format!("      falha: {f}"));
            }
        }
        if let Some(c) = &e.comparacao {
            l(linha_comparacao(c));
        }
        if let Some(o) = &e.observacao {
            l(format!("   {o}"));
        }
        l(String::new());
    }
    if let Some(st) = &b.estabilidade {
        l(format!(
            "== Estabilidade ({:.0} min, {}) ==",
            st.minutos, st.configuracao
        ));
        for r in &st.fatias {
            l(linha_rodada(r));
            for f in &r.exemplos_falha {
                l(format!("      falha: {f}"));
            }
        }
        l(format!("   {}", st.nota));
        l(String::new());
    }
    l("== CONCLUSÕES ==".into());
    for c in &b.conclusoes {
        l(format!(" * {c}"));
    }
    l(if b.adaptador_restaurado {
        "Adaptador restaurado (ATD e ATZ).".into()
    } else {
        "Não deu para restaurar o adaptador sozinho: desligue e ligue o adaptador na tomada do carro.".into()
    });
    s
}

/// CSV com todos os pedidos, para análise em planilha.
pub fn csv(b: &Bateria) -> String {
    let mut s = String::from("rodada,descricao,t_s,pedido,resultado,ms,respostas\n");
    let rodadas = b
        .experimentos
        .iter()
        .flat_map(|e| e.rodadas.iter())
        .chain(b.estabilidade.iter().flat_map(|e| e.fatias.iter()));
    for r in rodadas {
        for x in &r.registros {
            s.push_str(&format!(
                "{},\"{}\",{:.3},{},{:?},{:.2},{}\n",
                r.nome,
                r.descricao.replace('"', "\"\""),
                x.t_s,
                x.cmd,
                x.resultado,
                x.ms,
                x.respostas
            ));
        }
    }
    s
}

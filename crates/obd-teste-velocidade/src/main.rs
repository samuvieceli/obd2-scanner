//! `obd2-teste-velocidade`: ferramenta de teste separada do programa principal.
//! Veja `docs/TESTE-VELOCIDADE.md`.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use obd_core::elm327::{Elm327, ElmConfig};
use obd_core::transport::serial::{list_ports, open_auto};
use obd_core::transport::{COMMON_BAUD_RATES, Transport};
use obd_teste_velocidade::bateria::{self, AdaptadorInfo, Bateria, Conexao};
use obd_teste_velocidade::hipoteses::{self, Painel, RelatorioOnix};
use obd_teste_velocidade::sim::{AdaptadorSimulado, Cenario};
use obd_teste_velocidade::sim_onix::{OnixConexao, OpcoesOnix};
use obd_teste_velocidade::{
    Medida, PIDS_MODO01, Relatorio, Variante, comparar, plano, rodar, texto, veredito_geral,
};

const AJUDA: &str = "\
Testes de velocidade e de qualidade da conexão com o adaptador ELM327.
Só leitura: não grava nada no carro nem na memória do adaptador.

Uso: obd2-teste-velocidade [opções]
  (sem opções)        bateria completa (uns 12 minutos) com relatório detalhado
  --rapido            só o teste rápido (uns 2,5 minutos): o dígito de respostas acelera?
  --onix              hipóteses do Onix 2022 para o serviço 22, com e sem o
                      perfil salvo (uns 10 minutos; motor ligado, carro parado)
  --passadas 2        com --onix: quantas passadas (ida e volta) por maneira
  --listar            lista as portas COM e sai
  --porta COM3        porta do adaptador (padrão: detecta sozinho)
  --baud 38400        velocidade da porta (padrão: detecta sozinho)
  --duracao 30        segundos de cada rodada (padrão: 30; na bateria, 15)
  --estabilidade 3    minutos do teste de estabilidade da bateria (0 desliga)
  --digitos 1,2       dígitos do teste rápido (padrão: 1,2)
  --saida PASTA       onde gravar o relatório (padrão: pasta atual)
  --sem-pausa         não espera Enter no fim
  --simulador         usa um adaptador de mentira (não precisa de carro)
  --cenario NOME      com --simulador: ganha (padrão), igual ou recusa
  --ajuda             mostra este texto
";

struct Opcoes {
    listar: bool,
    bateria: bool,
    onix: bool,
    passadas: usize,
    porta: Option<String>,
    baud: Option<u32>,
    duracao: Option<f64>,
    estabilidade: f64,
    digitos: Vec<u8>,
    saida: PathBuf,
    pausa: bool,
    simulador: bool,
    cenario: Cenario,
}

fn ler_opcoes() -> Result<Option<Opcoes>, String> {
    let mut o = Opcoes {
        listar: false,
        bateria: true,
        onix: false,
        passadas: 2,
        porta: None,
        baud: None,
        duracao: None,
        estabilidade: 3.0,
        digitos: vec![1, 2],
        saida: PathBuf::from("."),
        pausa: true,
        simulador: false,
        cenario: Cenario::Ganha,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut valor = |nome: &str| it.next().ok_or(format!("falta o valor depois de {nome}"));
        match a.as_str() {
            "--ajuda" | "-h" | "--help" => return Ok(None),
            "--listar" => o.listar = true,
            "--bateria" => o.bateria = true,
            "--rapido" => o.bateria = false,
            "--onix" => o.onix = true,
            "--passadas" => {
                o.passadas = valor("--passadas")?
                    .parse()
                    .ok()
                    .filter(|n| (1..=6).contains(n))
                    .ok_or("--passadas aceita de 1 a 6")?;
            }
            "--sem-pausa" => o.pausa = false,
            "--simulador" => {
                o.simulador = true;
                o.pausa = false;
            }
            "--porta" => o.porta = Some(valor("--porta")?),
            "--baud" => o.baud = Some(valor("--baud")?.parse().map_err(|_| "baud inválido")?),
            "--duracao" => {
                let d: f64 = valor("--duracao")?
                    .parse()
                    .map_err(|_| "duração inválida")?;
                if !(0.2..=600.0).contains(&d) {
                    return Err(
                        "a duração de cada rodada deve ficar entre 0,2 e 600 segundos".into(),
                    );
                }
                o.duracao = Some(d);
            }
            "--estabilidade" => {
                o.estabilidade = valor("--estabilidade")?
                    .parse()
                    .map_err(|_| "minutos inválidos")?;
                if !(0.0..=60.0).contains(&o.estabilidade) {
                    return Err("a estabilidade aceita de 0 a 60 minutos".into());
                }
            }
            "--digitos" => {
                o.digitos = valor("--digitos")?
                    .split(',')
                    .map(|d| d.trim().parse::<u8>().ok().filter(|d| (1..=9).contains(d)))
                    .collect::<Option<Vec<_>>>()
                    .filter(|v| !v.is_empty())
                    .ok_or("--digitos aceita números de 1 a 9 separados por vírgula")?;
            }
            "--saida" => o.saida = PathBuf::from(valor("--saida")?),
            "--cenario" => {
                let t = valor("--cenario")?;
                o.cenario =
                    Cenario::de_texto(&t).ok_or("cenário deve ser ganha, igual ou recusa")?;
            }
            outro => return Err(format!("opção desconhecida: {outro} (use --ajuda)")),
        }
    }
    Ok(Some(o))
}

fn esperar_enter(pausa: bool) {
    if pausa {
        print!("\nPressione Enter para fechar...");
        let _ = std::io::stdout().flush();
        let _ = std::io::stdin().lock().lines().next();
    }
}

/// Devolve o adaptador ao estado de fábrica da sessão: `ATD` (padrões) e `ATZ`.
fn restaurar(elm: &mut Elm327) -> bool {
    match elm.restore_tool_defaults() {
        Ok(()) => true,
        Err(error) => {
            eprintln!("Não foi possível confirmar a restauração do adaptador: {error}.");
            false
        }
    }
}

struct Ligado {
    elm: Elm327,
    chave: Option<Arc<AtomicBool>>,
    conexao: Conexao,
}

/// Portas a tentar: a pedida, ou todas as que podem ser de adaptador
/// (Bluetooth de saída primeiro, depois USB; as de entrada ficam de fora).
fn candidatas(o: &Opcoes) -> Vec<String> {
    if let Some(p) = &o.porta {
        return vec![p.clone()];
    }
    list_ports()
        .into_iter()
        .filter(|p| !matches!(p.kind.as_str(), "bluetooth_in" | "pci"))
        .map(|p| p.name)
        .collect()
}

/// Com mais de uma porta possível e sem `--porta`, a ferramenta não testa todas
/// (mandaria comandos a aparelhos que não são o adaptador, como GPS ou
/// impressora 3D): mostra a lista e deixa a pessoa escolher uma.
fn escolher_porta(portas: Vec<String>, interativo: bool) -> Result<Vec<String>, String> {
    if portas.len() <= 1 {
        return Ok(portas);
    }
    let lista = portas.join(", ");
    if !interativo {
        return Err(format!(
            "Há mais de uma porta serial ({lista}). Diga qual é a do adaptador com --porta (use --listar para ver detalhes)."
        ));
    }
    println!("Há mais de uma porta serial. Qual é a do seu adaptador?");
    for (i, p) in portas.iter().enumerate() {
        println!("  {}) {p}", i + 1);
    }
    print!("Digite o número e Enter: ");
    let _ = std::io::stdout().flush();
    let linha = std::io::stdin().lock().lines().next().and_then(Result::ok);
    linha
        .and_then(|l| l.trim().parse::<usize>().ok())
        .filter(|n| (1..=portas.len()).contains(n))
        .map(|n| vec![portas[n - 1].clone()])
        .ok_or_else(|| format!("Escolha inválida. Portas: {lista}."))
}

/// Detecta a porta e a velocidade (quando não foram dadas), abre e prepara o
/// adaptador. No Bluetooth o Windows só termina de ligar o rádio depois de
/// abrir a porta e a primeira escrita pode falhar: tenta até 3 voltas.
fn conectar(o: &Opcoes) -> Result<Ligado, String> {
    if o.simulador {
        let (mut elm, chave) = if o.onix {
            let (s, chave, _) = OnixConexao::novo(OpcoesOnix::default());
            (Elm327::new(Box::new(s), ElmConfig::default()), chave)
        } else {
            let (s, chave) = AdaptadorSimulado::novo(o.cenario);
            (Elm327::new(Box::new(s), ElmConfig::default()), chave)
        };
        if let Err(error) = elm.initialize() {
            restaurar(&mut elm);
            return Err(error.to_string());
        }
        return Ok(Ligado {
            elm,
            chave: Some(chave),
            conexao: Conexao {
                porta: "simulador".into(),
                velocidade: 0,
                detectada_automaticamente: false,
            },
        });
    }
    let taxas: Vec<u32> = o
        .baud
        .map_or_else(|| COMMON_BAUD_RATES.to_vec(), |b| vec![b]);
    let mut ultimo = String::new();
    let escolhida = escolher_porta(candidatas(o), o.pausa)?;
    for volta in 1..=3 {
        let portas = if escolhida.is_empty() {
            candidatas(o)
        } else {
            escolhida.clone()
        };
        if portas.is_empty() {
            return Err("Nenhuma porta serial encontrada. Pareie o adaptador Bluetooth no Windows ou ligue o cabo USB e tente de novo.".into());
        }
        if volta > 1 {
            println!("Tentando de novo (volta {volta} de 3)...");
            std::thread::sleep(Duration::from_secs(3));
        }
        for porta in portas {
            println!("Testando a porta {porta}...");
            let (t, achada) = match open_auto(&porta, &taxas) {
                Ok(x) => x,
                Err(e) => {
                    ultimo = format!(
                        "Não consegui abrir {porta}: {e}. Feche o OBD2 Scanner e outros programas que usem o adaptador."
                    );
                    continue;
                }
            };
            let velocidade = achada.unwrap_or(taxas[0]);
            if achada.is_none() && o.porta.is_none() {
                ultimo = format!("A porta {porta} não respondeu como adaptador ELM327.");
                continue;
            }
            let mut elm = Elm327::new(Box::new(t) as Box<dyn Transport>, ElmConfig::default());
            match elm.initialize() {
                Ok(_) => {
                    println!("Adaptador encontrado em {porta} a {velocidade} baud.");
                    return Ok(Ligado {
                        elm,
                        chave: None,
                        conexao: Conexao {
                            porta,
                            velocidade,
                            detectada_automaticamente: o.porta.is_none() || o.baud.is_none(),
                        },
                    });
                }
                Err(e) => {
                    let _ = restaurar(&mut elm);
                    ultimo = format!(
                        "Falei com {porta} a {velocidade} baud, mas não com o carro: {e}. Ligue a ignição."
                    );
                }
            }
        }
    }
    Err(format!(
        "{ultimo} Confira: adaptador encaixado e com luz acesa, ignição ligada, Bluetooth pareado, OBD2 Scanner fechado (rode com --listar para ver as portas)."
    ))
}

fn medida_de<'a>(elm: &'a mut Elm327) -> (Medida<'a>, Vec<String>) {
    let suportados = elm.info.supported_pids.clone();
    let pids: Vec<(u8, usize)> = PIDS_MODO01
        .iter()
        .copied()
        .filter(|(p, _)| suportados.is_empty() || suportados.contains(p))
        .collect();
    let nomes = pids.iter().map(|(p, _)| format!("01{p:02X}")).collect();
    (Medida::novo(elm, pids), nomes)
}

fn gravar(
    o: &Opcoes,
    prefixo: &str,
    txt: &str,
    json: &str,
    csv: Option<&str>,
) -> Result<(), String> {
    let carimbo = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    use std::io::Write;
    let erro = |e: std::io::Error| format!("não consegui gravar o relatório: {e}");
    std::fs::create_dir_all(&o.saida).map_err(erro)?;
    let mut i = 0;
    let (base, mut text_file) = loop {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!("-{i}")
        };
        let base = o.saida.join(format!("{prefixo}-{carimbo}{suffix}"));
        i += 1;
        if base.with_extension("json").try_exists().map_err(erro)?
            || base.with_extension("csv").try_exists().map_err(erro)?
        {
            continue;
        }
        match std::fs::File::create_new(base.with_extension("txt")) {
            Ok(file) => break (base, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(erro(e)),
        }
    };
    text_file.write_all(txt.as_bytes()).map_err(erro)?;
    std::fs::File::create_new(base.with_extension("json"))
        .and_then(|mut f| f.write_all(json.as_bytes()))
        .map_err(erro)?;
    if let Some(c) = csv {
        std::fs::File::create_new(base.with_extension("csv"))
            .and_then(|mut f| f.write_all(c.as_bytes()))
            .map_err(erro)?;
        println!(
            "Relatório gravado em {0}.txt, .json e .csv (todos os pedidos)",
            base.display()
        );
    } else {
        println!("Relatório gravado em {0}.txt e .json", base.display());
    }
    Ok(())
}

fn executar(o: &Opcoes) -> Result<(), String> {
    println!("Conectando e preparando o adaptador (pode levar alguns segundos)...");
    let inicio = Instant::now();
    let mut lig = conectar(o)?;
    let info = lig.elm.info.clone();
    let tensao_inicial = bateria::tensao(&mut lig.elm);
    println!(
        "Adaptador: {} | Protocolo: {} | Tensão: {}",
        info.version, info.protocol, tensao_inicial
    );
    if let Some(c) = &lig.chave {
        c.store(true, Ordering::Relaxed);
    }
    let chave = lig.chave.clone();
    let conexao = lig.conexao.clone();
    if o.onix {
        let r = rodar_onix(o, &mut lig.elm, &info, &conexao);
        let restaurado = restaurar(&mut lig.elm);
        return match r {
            Ok(mut r) => {
                r.adaptador_restaurado = restaurado;
                let t = hipoteses::texto(&r);
                println!("\n{t}");
                gravar(
                    o,
                    "teste-onix",
                    &t,
                    &serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?,
                    None,
                )
            }
            Err(e) => Err(format!(
                "Teste interrompido: {e}. Adaptador {}.",
                if restaurado {
                    "restaurado"
                } else {
                    "não restaurado: desligue e ligue de novo"
                }
            )),
        };
    }
    let (mut medida, usados) = medida_de(&mut lig.elm);
    println!(
        "Parâmetros: {}\nNão dirija durante o teste.\n",
        usados.join(" ")
    );
    let mut resultado = if o.bateria {
        rodar_bateria(
            o,
            &mut medida,
            &info,
            conexao,
            usados,
            tensao_inicial,
            inicio,
        )
    } else {
        rodar_rapido(o, &mut medida, &info, conexao, usados)
    };
    let _ = chave;
    if let Ok(Saida::Bateria(ref mut relatorio)) = resultado {
        relatorio.adaptador.tensao_final = bateria::tensao(&mut lig.elm);
    }
    let restaurado = restaurar(&mut lig.elm);
    match resultado {
        Ok(Saida::Rapido(mut r)) => {
            r.adaptador_restaurado = restaurado;
            let t = texto(&r);
            println!("\n{t}");
            gravar(
                o,
                "teste-velocidade",
                &t,
                &serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?,
                None,
            )
        }
        Ok(Saida::Bateria(mut b)) => {
            b.adaptador_restaurado = restaurado;
            b.duracao_total_s = (inicio.elapsed().as_secs_f64() * 10.0).round() / 10.0;
            b.conclusoes = bateria::conclusoes(&b);
            let t = bateria::texto(&b);
            println!("\n{t}");
            gravar(
                o,
                "relatorio-conexao",
                &t,
                &serde_json::to_string_pretty(&b).map_err(|e| e.to_string())?,
                Some(&bateria::csv(&b)),
            )
        }
        Err(e) => Err(format!(
            "Teste interrompido: {e}. Adaptador {}.",
            if restaurado {
                "restaurado"
            } else {
                "não restaurado: desligue e ligue de novo"
            }
        )),
    }
}

/// Teste das hipóteses do Onix: sondagem pelo endereço geral e cada
/// maneira de ler o painel, em ida e volta.
fn rodar_onix(
    o: &Opcoes,
    elm: &mut Elm327,
    info: &obd_core::elm327::AdapterInfo,
    conexao: &Conexao,
) -> Result<RelatorioOnix, String> {
    // Os endereços do teste são de CAN 29 bits (o Onix 2022 usa o protocolo 7).
    if !o.simulador && !matches!(info.known_protocol(), Some("7" | "9")) {
        return Err(format!(
            "o teste --onix é para carros em CAN 29 bits (como o Onix 2022), e este carro está no protocolo {}",
            info.protocol
        ));
    }
    let suportados = &info.supported_pids;
    let pids: Vec<(u8, usize)> = hipoteses::PIDS_PAINEL
        .iter()
        .copied()
        .filter(|(p, _)| suportados.is_empty() || suportados.contains(p))
        .collect();
    let painel = Painel::novo(&pids, hipoteses::dids_padrao());
    let estr = hipoteses::estrategias();
    let dur = o.duracao.unwrap_or(8.0);
    let ordem = hipoteses::ordem(estr.len(), o.passadas);
    println!(
        "{} maneiras x {} passadas de {dur} s (cerca de {:.0} min). Motor ligado, carro parado, não mexa no acelerador.\n",
        estr.len(),
        o.passadas,
        (ordem.len() as f64 * dur / 60.0).ceil()
    );
    println!("Perguntando quem responde ao serviço 22 pelo endereço geral...");
    let sondagem = hipoteses::sondar(elm, &painel.dids)
        .map_err(|err| parcial(o, elm, err, || serde_json::json!({"sondagem":[]})))?;
    let mut rodadas = Vec::new();
    let mut interrompido = None;
    for (n, (i, passada)) in ordem.iter().enumerate() {
        let est = &estr[*i];
        println!(
            "[{}/{}] {} (passada {passada})...",
            n + 1,
            ordem.len(),
            est.id
        );
        // Uma queda da conexão no meio não joga fora o que já foi medido.
        let r = match hipoteses::rodar(elm, &painel, est, *passada, Duration::from_secs_f64(dur)) {
            Ok(r) => r,
            Err(x) => {
                let msg = format!("na maneira {} (passada {passada}): {x}", est.id);
                println!("        parou: {msg}");
                interrompido = Some(msg);
                break;
            }
        };
        println!(
            "        {:.1} voltas/s, {:.1} leituras/s, {} falhas",
            r.voltas_s,
            r.leituras_s,
            r.total_falhas()
        );
        rodadas.push(r);
    }
    let comparacoes = hipoteses::comparar(&estr, &rodadas);
    Ok(RelatorioOnix {
        ferramenta: "obd2-teste-velocidade".into(),
        versao: env!("CARGO_PKG_VERSION").into(),
        simulado: o.simulador,
        conexao: if o.simulador {
            "simulador (Onix)".into()
        } else {
            format!("{} @ {}", conexao.porta, conexao.velocidade)
        },
        adaptador: info.version.clone(),
        protocolo: info.protocol.clone(),
        pids_01: pids.iter().map(|(p, _)| format!("01{p:02X}")).collect(),
        dids: painel.dids.clone(),
        duracao_por_rodada_s: dur,
        passadas: o.passadas,
        sondagem,
        recomendacao: hipoteses::recomendacao(&comparacoes),
        comparacoes,
        rodadas,
        adaptador_restaurado: false,
        interrompido,
    })
}

enum Saida {
    Rapido(Box<Relatorio>),
    Bateria(Box<Bateria>),
}

fn parcial(
    o: &Opcoes,
    elm: &Elm327,
    erro: obd_core::ObdError,
    dados: impl FnOnce() -> serde_json::Value,
) -> String {
    if !elm.link_lost()
        && !matches!(
            erro,
            obd_core::ObdError::AdapterReset | obd_core::ObdError::NotConnected
        )
    {
        return erro.to_string();
    }
    let texto =
        format!("Teste incompleto. Motivo: {erro}. Somente etapas concluídas foram salvas.");
    let dados = serde_json::json!({"incompleto":true,"motivo":erro.to_string(),"simulado":o.simulador,"etapas":dados()});
    match gravar(o, "teste-parcial", &texto, &dados.to_string(), None) {
        Ok(()) => erro.to_string(),
        Err(falha) => format!("{erro}. {falha}"),
    }
}
fn rodar_rapido(
    o: &Opcoes,
    medida: &mut Medida<'_>,
    info: &obd_core::elm327::AdapterInfo,
    conexao: Conexao,
    usados: Vec<String>,
) -> Result<Saida, String> {
    let dur = o.duracao.unwrap_or(30.0);
    let rodadas_plano = plano(&o.digitos);
    println!(
        "{} rodadas de {dur} s (cerca de {} s no total).\n",
        rodadas_plano.len(),
        (rodadas_plano.len() as f64 * dur).round()
    );
    let mut rodadas = Vec::new();
    for (nome, digito) in &rodadas_plano {
        println!(
            "Rodada {nome}{}...",
            digito.map_or(String::new(), |d| format!(" (dígito {d})"))
        );
        let v = Variante {
            digito: *digito,
            ..Default::default()
        };
        let desc = if digito.is_some() {
            "com dígito"
        } else {
            "normal"
        };
        rodadas.push(
            rodar(
                medida,
                nome,
                desc,
                &v,
                Duration::from_secs_f64(dur),
                &mut |l| println!("{l}"),
            )
            .map_err(|e| parcial(o, medida.elm, e, || serde_json::json!({"rodadas":rodadas})))?,
        );
    }
    let comparacoes = comparar(&rodadas);
    Ok(Saida::Rapido(Box::new(Relatorio {
        ferramenta: "obd2-teste-velocidade".into(),
        versao: env!("CARGO_PKG_VERSION").into(),
        conexao: if o.simulador {
            format!("simulador ({:?})", o.cenario)
        } else {
            format!("{} @ {}", conexao.porta, conexao.velocidade)
        },
        adaptador: info.version.clone(),
        protocolo: info.protocol.clone(),
        pedidos_usados: usados,
        duracao_por_rodada_s: dur,
        rodadas,
        veredito_geral: veredito_geral(&comparacoes),
        comparacoes,
        adaptador_restaurado: false,
        simulado: o.simulador,
    })))
}

fn rodar_bateria(
    o: &Opcoes,
    medida: &mut Medida<'_>,
    info: &obd_core::elm327::AdapterInfo,
    conexao: Conexao,
    usados: Vec<String>,
    tensao_inicial: String,
    inicio: Instant,
) -> Result<Saida, String> {
    let dur = Duration::from_secs_f64(o.duracao.unwrap_or(15.0));
    let mut p = |l: &str| println!("{l}");
    println!("Medindo o tempo mínimo do rádio...");
    let piso = bateria::medir_piso(medida.elm, 60)
        .map_err(|err| parcial(o, medida.elm, err, || serde_json::json!({})))?;
    println!("Verificando quantas centrais respondem a cada pedido...");
    let respostas = bateria::medir_respostas(medida, 8)
        .map_err(|err| parcial(o, medida.elm, err, || serde_json::json!({"piso":piso})))?;
    let mut experimentos = Vec::new();
    let salvar = |elm: &Elm327, err, etapas: &Vec<_>| {
        parcial(
            o,
            elm,
            err,
            || serde_json::json!({"piso":piso,"respostas":respostas,"experimentos":etapas}),
        )
    };
    for ex in bateria::experimentos() {
        println!("\n== {} ==", ex.titulo);
        experimentos.push(
            bateria::rodar_experimento(medida, &ex, dur, &mut p)
                .map_err(|err| salvar(medida.elm, err, &experimentos))?,
        );
    }
    let estabilidade = if o.estabilidade > 0.0 {
        println!("\n== Estabilidade ({} min) ==", o.estabilidade);
        let var = Variante {
            digito: Some(1),
            ..Default::default()
        };
        Some(
            bateria::rodar_estabilidade(medida, o.estabilidade, &var, &mut p)
                .map_err(|err| salvar(medida.elm, err, &experimentos))?,
        )
    } else {
        None
    };
    let sistema = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    let inicio_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .saturating_sub(inicio.elapsed().as_secs());
    Ok(Saida::Bateria(Box::new(Bateria {
        ferramenta: "obd2-teste-velocidade".into(),
        versao: env!("CARGO_PKG_VERSION").into(),
        inicio_unix,
        duracao_total_s: 0.0,
        sistema,
        simulado: o.simulador,
        conexao,
        adaptador: AdaptadorInfo {
            versao: info.version.clone(),
            protocolo: info.protocol.clone(),
            clone_provavel: info.likely_clone,
            tensao_inicial,
            tensao_final: String::new(),
            comandos_nao_aceitos: info.unsupported_at.clone(),
            pids_suportados: usados,
        },
        piso_link: Some(piso),
        respostas_por_pedido: respostas,
        experimentos,
        estabilidade,
        conclusoes: vec![],
        adaptador_restaurado: false,
    })))
}

fn main() {
    let o = match ler_opcoes() {
        Ok(Some(o)) => o,
        Ok(None) => {
            print!("{AJUDA}");
            return;
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if o.listar {
        let portas = list_ports();
        if portas.is_empty() {
            println!("Nenhuma porta serial encontrada.");
        }
        for p in portas {
            println!("{}  [{}]  {}", p.name, p.kind, p.description);
        }
        esperar_enter(o.pausa);
        return;
    }
    let r = executar(&o);
    if let Err(e) = &r {
        eprintln!("\n{e}");
    }
    esperar_enter(o.pausa);
    if r.is_err() {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod testes {
    use super::escolher_porta;

    #[test]
    fn uma_porta_segue_sozinha_e_varias_exigem_escolha() {
        assert_eq!(
            escolher_porta(vec!["COM3".into()], false).unwrap(),
            ["COM3"]
        );
        assert!(escolher_porta(vec![], false).unwrap().is_empty());
        let e = escolher_porta(vec!["COM3".into(), "COM5".into()], false).unwrap_err();
        assert!(e.contains("--porta") && e.contains("COM5"));
    }
}

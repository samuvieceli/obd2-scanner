//! `obd2-teste-velocidade`: ferramenta de teste separada do programa principal.
//! Veja `docs/TESTE-VELOCIDADE.md`.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use obd_core::elm327::{Elm327, ElmConfig};
use obd_core::transport::Transport;
use obd_core::transport::serial::{SerialTransport, list_ports};
use obd_teste_velocidade::sim::{AdaptadorSimulado, Cenario};
use obd_teste_velocidade::{
    Medida, PEDIDOS, Relatorio, comparar, plano, rodar, texto, veredito_geral,
};

const AJUDA: &str = "\
Teste de velocidade do adaptador ELM327 (só leitura, não grava nada no carro).

Uso: obd2-teste-velocidade [opções]
  --listar            lista as portas COM e sai
  --porta COM4        porta do adaptador (padrão: COM4)
  --baud 38400        velocidade da porta (padrão: 38400)
  --duracao 30        segundos de cada rodada (padrão: 30)
  --digitos 1,2       dígitos de número de respostas a testar (padrão: 1,2)
  --saida PASTA       onde gravar o relatório (padrão: pasta atual)
  --sem-pausa         não espera Enter no fim
  --simulador         usa um adaptador de mentira (não precisa de carro)
  --cenario NOME      com --simulador: ganha (padrão), igual ou recusa
  --ajuda             mostra este texto
";

struct Opcoes {
    listar: bool,
    porta: String,
    baud: u32,
    duracao: f64,
    digitos: Vec<u8>,
    saida: PathBuf,
    pausa: bool,
    simulador: bool,
    cenario: Cenario,
}

fn ler_opcoes() -> Result<Option<Opcoes>, String> {
    let mut o = Opcoes {
        listar: false,
        porta: "COM4".into(),
        baud: 38_400,
        duracao: 30.0,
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
            "--sem-pausa" => o.pausa = false,
            "--simulador" => {
                o.simulador = true;
                o.pausa = false;
            }
            "--porta" => o.porta = valor("--porta")?,
            "--baud" => o.baud = valor("--baud")?.parse().map_err(|_| "baud inválido")?,
            "--duracao" => {
                o.duracao = valor("--duracao")?
                    .parse()
                    .map_err(|_| "duração inválida")?;
                if !(0.2..=600.0).contains(&o.duracao) {
                    return Err(
                        "a duração de cada rodada deve ficar entre 0,2 e 600 segundos".into(),
                    );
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
    let d = elm.raw_command("ATD", Duration::from_millis(1_500)).is_ok();
    let z = elm.raw_command("ATZ", Duration::from_millis(5_000)).is_ok();
    d && z
}

/// Abre a porta e prepara o adaptador. No Bluetooth, o Windows só termina de
/// ligar o rádio depois de abrir a porta, e a primeira escrita pode falhar:
/// por isso tenta até 3 vezes, reabrindo a porta com uma pausa.
fn conectar(
    o: &Opcoes,
) -> Result<
    (
        Elm327,
        Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ),
    String,
> {
    if o.simulador {
        let (s, chave) = AdaptadorSimulado::novo(o.cenario);
        let mut elm = Elm327::new(Box::new(s), ElmConfig::default());
        elm.initialize().map_err(|e| e.to_string())?;
        return Ok((elm, Some(chave)));
    }
    let mut ultimo = String::new();
    for tentativa in 1..=3 {
        if tentativa > 1 {
            println!("Tentando de novo ({tentativa} de 3)...");
            std::thread::sleep(Duration::from_secs(3));
        }
        let t: Box<dyn Transport> = match SerialTransport::open(&o.porta, o.baud) {
            Ok(t) => Box::new(t),
            Err(e) => {
                ultimo = format!(
                    "Não consegui abrir {}: {e}. Feche o OBD2 Scanner e outros programas que usem o adaptador e confira a porta com --listar.",
                    o.porta
                );
                continue;
            }
        };
        let mut elm = Elm327::new(t, ElmConfig::default());
        match elm.initialize() {
            Ok(_) => return Ok((elm, None)),
            Err(e) => {
                let _ = restaurar(&mut elm);
                ultimo = format!(
                    "Não consegui falar com o adaptador em {} a {}: {e}. Confira: adaptador encaixado e com luz acesa, ignição ligada, Bluetooth pareado, OBD2 Scanner fechado e a porta certa (rode com --listar e use a porta marcada como bluetooth, não a bluetooth_in).",
                    o.porta, o.baud
                );
            }
        }
    }
    Err(ultimo)
}

fn executar(o: &Opcoes) -> Result<(), String> {
    println!("Conectando e preparando o adaptador (pode levar alguns segundos)...");
    let (mut elm, chave) = conectar(o)?;
    let info = elm.info.clone();
    let pedidos: Vec<(String, usize)> = PEDIDOS
        .iter()
        .filter(|(c, _)| {
            c.starts_with("09")
                || info.supported_pids.is_empty()
                || info
                    .supported_pids
                    .contains(&u8::from_str_radix(&c[2..], 16).unwrap_or(0))
        })
        .map(|(c, n)| (c.to_string(), *n))
        .collect();
    println!("Adaptador: {} | Protocolo: {}", info.version, info.protocol);
    println!(
        "Pedidos: {}",
        pedidos
            .iter()
            .map(|p| p.0.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let rodadas_plano = plano(&o.digitos);
    println!(
        "{} rodadas de {} s (cerca de {} s no total). Não dirija durante o teste.\n",
        rodadas_plano.len(),
        o.duracao,
        (rodadas_plano.len() as f64 * o.duracao).round()
    );
    if let Some(c) = &chave {
        c.store(true, Ordering::Relaxed);
    }
    let usados: Vec<String> = pedidos.iter().map(|p| p.0.clone()).collect();
    let mut medida = Medida {
        elm: &mut elm,
        pedidos,
    };
    let mut rodadas = Vec::new();
    let mut falha = None;
    for (nome, digito) in &rodadas_plano {
        println!(
            "Rodada {nome}{}...",
            digito.map_or(String::new(), |d| format!(" (dígito {d})"))
        );
        match rodar(
            &mut medida,
            nome,
            *digito,
            Duration::from_secs_f64(o.duracao),
            &mut |l| println!("{l}"),
        ) {
            Ok(r) => rodadas.push(r),
            Err(e) => {
                falha = Some(e.to_string());
                break;
            }
        }
    }
    let restaurado = restaurar(&mut elm);
    if let Some(f) = falha {
        return Err(format!(
            "Teste interrompido: {f}. Adaptador {}.",
            if restaurado {
                "restaurado"
            } else {
                "não restaurado: desligue e ligue de novo"
            }
        ));
    }
    let comparacoes = comparar(&rodadas);
    let relatorio = Relatorio {
        ferramenta: "obd2-teste-velocidade".into(),
        versao: env!("CARGO_PKG_VERSION").into(),
        conexao: if o.simulador {
            format!("simulador ({:?})", o.cenario)
        } else {
            format!("{} @ {}", o.porta, o.baud)
        },
        adaptador: info.version.clone(),
        protocolo: info.protocol.clone(),
        pedidos_usados: usados,
        duracao_por_rodada_s: o.duracao,
        rodadas,
        veredito_geral: veredito_geral(&comparacoes),
        comparacoes,
        adaptador_restaurado: restaurado,
        simulado: o.simulador,
    };
    let t = texto(&relatorio);
    println!("\n{t}");
    let carimbo = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let _ = std::fs::create_dir_all(&o.saida);
    let base = o.saida.join(format!("teste-velocidade-{carimbo}"));
    let json = serde_json::to_string_pretty(&relatorio).map_err(|e| e.to_string())?;
    std::fs::write(base.with_extension("txt"), &t)
        .map_err(|e| format!("não consegui gravar o relatório: {e}"))?;
    std::fs::write(base.with_extension("json"), json)
        .map_err(|e| format!("não consegui gravar o relatório: {e}"))?;
    println!("Relatório gravado em {}.txt e .json", base.display());
    Ok(())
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

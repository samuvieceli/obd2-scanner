//! `obd2-descoberta`: ferramenta de teste separada do programa principal.
//! Veja `docs/DESCOBERTA-PIDS.md`.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use obd_core::elm327::{Elm327, ElmConfig};
use obd_core::transport::serial::{list_ports, open_auto};
use obd_core::transport::{COMMON_BAUD_RATES, Transport};
use obd_core::vin::decode_vin;
use obd_descoberta_did::sim::OnixSimulado;
use obd_descoberta_did::*;

mod csv;
use csv::{Procedencia, Tipo};

const AJUDA: &str = "\
Descobre quais leituras da montadora (serviço 22) o carro responde.
Só leitura: não grava nada no carro nem na memória do adaptador.

Uso: obd2-descoberta --ensaio CODIGO [opções]
  --ensaio CODIGO      código local exclusivo deste ensaio (ex.: teste-01).
                       Use até 16 letras ASCII, dígitos, hífens ou sublinhados.
                       Repita o código para o mesmo carro e ensaio, sem usar chassi.
  (só --ensaio)        varredura completa: primeiro as ~130 candidatas do OBDb,
                       depois a faixa de DIDs das centrais do motor e da
                       do câmbio. Pode parar (Enter) e continuar depois: a
                       ferramenta segue de onde parou.
  --so-candidatas      só as candidatas do OBDb (uns 2 minutos)
  --central NOME       motor, cambio ou ambas (padrão: ambas). Também aceita o
                       endereço de outra central (DA40) e vários separados por
                       vírgula (motor,DA40)
  --listar-centrais    pergunta a cada endereço quem existe no carro (uns 2
                       minutos) e grava centrais-onix-<número>.csv
  --faixa 0000-FFFF    faixa da varredura completa
  --gravar             gravação: lê em ciclo as leituras que responderam na
                       varredura, junto com as leituras padrão
  --arquivo NOME       CSV da varredura na pasta do ensaio ou caminho absoluto
                       (padrão: descoberta-onix.csv)
  --sem-digito         não usa o caminho rápido (dígito 1 no fim do pedido)
  --listar             lista as portas COM e sai
  --porta COM3         porta do adaptador (padrão: detecta sozinho)
  --baud 38400         velocidade da porta (padrão: detecta sozinho)
  --saida PASTA        raiz para real/ensaio-CODIGO ou simulador/ensaio-CODIGO
                       (padrão: pasta atual)
  --simulador          usa um Onix de mentira (não precisa de carro)
  --sem-pausa          não espera Enter no fim
  --ajuda              mostra este texto
";

struct Opcoes {
    ensaio: String,
    listar: bool,
    gravar: bool,
    listar_centrais: bool,
    candidatas_so: bool,
    centrais: Vec<Central>,
    /// `--central` foi dado (senão a gravação usa todas as do arquivo).
    centrais_dadas: bool,
    faixa: (u16, u16),
    arquivo: String,
    rapido: bool,
    porta: Option<String>,
    baud: Option<u32>,
    saida: PathBuf,
    simulador: bool,
    pausa: bool,
}

fn ler_opcoes() -> Result<Option<Opcoes>, String> {
    let mut o = Opcoes {
        ensaio: String::new(),
        listar: false,
        gravar: false,
        listar_centrais: false,
        candidatas_so: false,
        centrais: Central::TODAS.to_vec(),
        centrais_dadas: false,
        faixa: (0x0000, 0xFFFF),
        arquivo: "descoberta-onix.csv".into(),
        rapido: true,
        porta: None,
        baud: None,
        saida: PathBuf::from("."),
        simulador: false,
        pausa: true,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut valor = |nome: &str| it.next().ok_or(format!("falta o valor depois de {nome}"));
        match a.as_str() {
            "--ajuda" | "-h" | "--help" => return Ok(None),
            "--listar" => o.listar = true,
            "--gravar" => o.gravar = true,
            "--listar-centrais" => o.listar_centrais = true,
            "--so-candidatas" => o.candidatas_so = true,
            "--sem-digito" => o.rapido = false,
            "--sem-pausa" => o.pausa = false,
            "--simulador" => {
                o.simulador = true;
                o.pausa = false;
            }
            "--ensaio" => {
                let codigo = valor("--ensaio")?;
                if !(1..=16).contains(&codigo.len())
                    || !codigo
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Err(
                        "--ensaio: use de 1 a 16 letras ASCII, dígitos, hífens ou sublinhados."
                            .into(),
                    );
                }
                o.ensaio = codigo.to_ascii_lowercase();
            }
            "--central" => {
                let mut lista = Vec::new();
                for nome in valor("--central")?.split(',') {
                    let nome = nome.trim();
                    let achadas = match nome.to_lowercase().as_str() {
                        "motor" => vec![Central::Motor],
                        "cambio" | "câmbio" => vec![Central::Cambio],
                        "ambas" => Central::TODAS.to_vec(),
                        _ => match Central::de_sigla(nome) {
                            Some(c) => vec![c],
                            None => {
                                return Err(format!(
                                    "--central: não entendi \"{nome}\" (use motor, cambio, ambas ou um endereço como DA40)"
                                ));
                            }
                        },
                    };
                    for c in achadas {
                        if !lista.contains(&c) {
                            lista.push(c);
                        }
                    }
                }
                o.centrais = lista;
                o.centrais_dadas = true;
            }
            "--faixa" => {
                let t = valor("--faixa")?;
                let (a, b) = t.split_once('-').ok_or("--faixa no formato 0000-FFFF")?;
                let n = |x: &str| {
                    x.trim()
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit())
                        .then(|| u16::from_str_radix(x.trim(), 16).ok())
                        .flatten()
                };
                o.faixa = match (n(a), n(b)) {
                    (Some(a), Some(b)) if a <= b => (a, b),
                    _ => return Err("--faixa no formato 0000-FFFF (início menor que o fim)".into()),
                };
            }
            "--arquivo" => o.arquivo = valor("--arquivo")?,
            "--porta" => o.porta = Some(valor("--porta")?),
            "--baud" => o.baud = Some(valor("--baud")?.parse().map_err(|_| "baud inválido")?),
            "--saida" => o.saida = PathBuf::from(valor("--saida")?),
            outro => return Err(format!("opção desconhecida: {outro} (use --ajuda)")),
        }
    }
    if !o.listar && o.ensaio.is_empty() {
        return Err("Informe --ensaio com um código local (ex.: teste-01). Use --ajuda.".into());
    }
    if !Path::new(&o.arquivo)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
    {
        return Err("--arquivo deve terminar em .csv.".into());
    }
    Ok(Some(o))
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
        for p in list_ports() {
            println!("{}  ({})", p.name, p.kind);
        }
        return;
    }
    // Um só leitor do teclado para o programa todo (o Enter de parar, as
    // marcas da gravação e o Enter final).
    let teclas = teclado();
    let codigo = match rodar(&o, &teclas) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("\nNão deu para terminar: {e}");
            1
        }
    };
    if o.pausa {
        while teclas.try_recv().is_ok() {}
        print!("\nAperte Enter para fechar.");
        let _ = std::io::stdout().flush();
        let _ = teclas.recv();
    }
    std::process::exit(codigo);
}

/// Linhas digitadas pela pessoa, lidas numa linha de execução à parte.
fn teclado() -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines() {
            let Ok(l) = l else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    rx
}

fn rodar(o: &Opcoes, teclas: &mpsc::Receiver<String>) -> Result<(), String> {
    println!("OBD2 Scanner: descoberta de leituras da montadora (só leitura).");
    rodar_conectado(o, teclas, conectar(o)?)
}

fn rodar_conectado(
    o: &Opcoes,
    teclas: &mpsc::Receiver<String>,
    mut elm: Elm327,
) -> Result<(), String> {
    if !elm.info.is_can() {
        return finalizar(
            elm,
            Err("o carro não fala CAN; esta ferramenta só serve para CAN.".into()),
        );
    }
    let ano = ano_modelo(&mut elm);
    println!(
        "Ano-modelo pelo chassi: {}",
        ano.map_or("não informado".into(), |a| a.to_string())
    );
    let antes = codigos(&mut elm);
    println!("Códigos de falha antes: {}", texto_codigos(&antes));
    let procedencia = Procedencia {
        origem: if o.simulador { "simulador" } else { "real" },
        ensaio: &o.ensaio,
        ano,
    };
    let pasta = o
        .saida
        .join(procedencia.origem)
        .join(format!("ensaio-{}", o.ensaio));
    let resultado = std::fs::create_dir_all(&pasta)
        .map_err(|e| format!("não consegui criar {}: {e}", pasta.display()))
        .and_then(|()| {
            if o.listar_centrais {
                listar_centrais(o, &mut elm, &pasta, &procedencia, teclas)
            } else if o.gravar {
                gravacao(o, &mut elm, &pasta, &procedencia, teclas)
            } else {
                varredura(o, &mut elm, &pasta, &procedencia, teclas)
            }
        });
    let _ = elm.standard_addressing();
    let depois = codigos(&mut elm);
    println!("Códigos de falha depois: {}", texto_codigos(&depois));
    for ((a, d), service) in antes.iter().zip(&depois).zip(["03", "07"]) {
        println!("Serviço {service} — {}", comparar(a.as_ref(), d.as_ref()));
    }
    finalizar(elm, resultado)
}

fn finalizar<T>(mut elm: Elm327, resultado: Result<T, String>) -> Result<T, String> {
    let restauracao = elm.restore_tool_defaults();
    elm.close();
    match (resultado, restauracao) {
        (resultado, Ok(())) => resultado,
        (Ok(_), Err(error)) => Err(format!(
            "Não foi possível confirmar a restauração do adaptador: {error}."
        )),
        (Err(motivo), Err(error)) => Err(format!(
            "{motivo} Também não foi possível confirmar a restauração do adaptador: {error}."
        )),
    }
}

fn ano_modelo(elm: &mut Elm327) -> Option<u16> {
    let vin = elm.read_vin()?;
    let agora = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(2026, |d| 1970 + d.as_secs() / 31_556_952) as u16;
    decode_vin(&vin, agora).model_year
}

fn dedup_preservando_ordem(codigos: Vec<String>) -> Vec<String> {
    let mut vistos = std::collections::HashSet::new();
    codigos
        .into_iter()
        .filter(|c| vistos.insert(c.clone()))
        .collect()
}

type Leitura = obd_core::elm327::DtcRead;
fn codigos(elm: &mut Elm327) -> [Option<Leitura>; 2] {
    [3, 7].map(|mode| elm.read_dtc_service(mode).ok())
}
fn texto_codigos(c: &[Option<Leitura>; 2]) -> String {
    c.iter()
        .zip(["03", "07"])
        .map(|(r, s)| {
            let text = match r {
                Some(r) if !r.codes.is_empty() => format!(
                    "{}{}",
                    dedup_preservando_ordem(r.codes.iter().map(ToString::to_string).collect())
                        .join(", "),
                    if r.complete() {
                        ""
                    } else {
                        " (leitura parcial)"
                    }
                ),
                Some(r) if r.complete() => "nenhum".into(),
                _ => "leitura inconclusiva".into(),
            };
            format!("{s} — {text}")
        })
        .collect::<Vec<_>>()
        .join(" / ")
}
fn comparar(a: Option<&Leitura>, d: Option<&Leitura>) -> String {
    let (Some(a), Some(d)) = (a.filter(|r| r.complete()), d.filter(|r| r.complete())) else {
        return "Sem duas leituras completas. Não é possível determinar se há códigos novos."
            .into();
    };
    let novos: Vec<_> = d
        .codes
        .iter()
        .filter(|c| !a.codes.contains(c))
        .map(ToString::to_string)
        .collect();
    if novos.is_empty() {
        "Nenhum código novo neste serviço.".into()
    } else {
        format!(
            "Novos neste serviço — {}. Não apague os códigos.",
            novos.join(", ")
        )
    }
}

fn varredura(
    o: &Opcoes,
    elm: &mut Elm327,
    pasta: &Path,
    procedencia: &Procedencia<'_>,
    teclas: &mpsc::Receiver<String>,
) -> Result<(), String> {
    let arquivo = pasta.join(&o.arquivo);
    let (mut f, linhas, novo) = csv::abrir_varredura(&arquivo, procedencia)?;
    if !novo {
        println!(
            "Continuando a varredura de {} ({} respostas já anotadas).",
            arquivo.display(),
            linhas.len()
        );
    }
    let faixa = (!o.candidatas_so).then_some(o.faixa);
    let parar = AtomicBool::new(false);
    while teclas.try_recv().is_ok() {}
    println!("Para parar a qualquer momento, aperte Enter. Dá para continuar depois.");
    let mut p = Perguntador::novo(o.rapido);
    let mut todas = linhas.clone();
    for &central in &o.centrais {
        let feitos: HashSet<u16> = feitos(&linhas, central);
        let dids = ordem(central, faixa, &feitos);
        if dids.is_empty() {
            println!(
                "Central do {}: nada a perguntar (já completa).",
                central.nome()
            );
            continue;
        }
        println!(
            "\nCentral do {} ({}): {} perguntas.",
            central.nome(),
            central.sigla(),
            dids.len()
        );
        let inicio = Instant::now();
        let mut ultima = Instant::now();
        let fim = varrer(
            elm,
            &mut p,
            central,
            &dids,
            &parar,
            |l| {
                if let Resultado::Responde(b) = &l.resultado {
                    println!("  achei 22 {:04X} = {}", l.did, hex(b));
                }
                todas.push(l.clone());
                writeln!(f, "{}", l.texto())?;
                f.flush()
            },
            |feitas, total| {
                if teclas.try_recv().is_ok() {
                    parar.store(true, Ordering::Relaxed);
                }
                if ultima.elapsed() >= Duration::from_secs(10) || feitas == total {
                    ultima = Instant::now();
                    let s = inicio.elapsed().as_secs_f64();
                    let falta = s / feitas as f64 * (total - feitas) as f64;
                    println!(
                        "  {feitas} de {total} ({:.0}%), {:.0} por segundo, faltam uns {:.0} min",
                        feitas as f64 * 100.0 / total as f64,
                        feitas as f64 / s.max(0.001),
                        falta / 60.0
                    );
                }
            },
        )?;
        match fim {
            Fim::Terminou => println!("Central do {} terminada.", central.nome()),
            Fim::Parada => {
                println!("Parado a pedido. Rode de novo para continuar de onde parou.");
                break;
            }
            Fim::CarroNaoResponde => {
                println!(
                    "O carro parou de responder até a rotação padrão. A ferramenta parou por segurança. Confira o painel, desligue e ligue o carro e rode de novo para continuar."
                );
                break;
            }
        }
    }
    if !p.rapido && o.rapido {
        println!("(O adaptador não aceitou o caminho rápido; usei o normal.)");
    }
    let resumo = resumo(&mesclar_varredura(todas));
    let txt = gravar_resumo_sem_sobrescrever(&arquivo, &resumo)?;
    println!(
        "\n{resumo}\nArquivos: {} e {}",
        arquivo.display(),
        txt.display()
    );
    Ok(())
}

fn gravar_resumo_sem_sobrescrever(arquivo: &Path, conteudo: &str) -> Result<PathBuf, String> {
    let erro = |e: std::io::Error| format!("não consegui gravar: {e}");
    let base = arquivo.with_extension("resumo.txt");
    for n in 1..=1000u32 {
        let candidato = if n == 1 {
            base.clone()
        } else {
            arquivo.with_extension(format!("resumo-{n}.txt"))
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidato)
        {
            Ok(mut f) => {
                f.write_all(conteudo.as_bytes()).map_err(erro)?;
                return Ok(candidato);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(erro(e)),
        }
    }
    Err("não encontrei nome livre para salvar o resumo".into())
}

/// `--listar-centrais`: quem existe no carro. Só leitura (identificador F186
/// de cada endereço); grava o endereço e o tipo de resposta, nunca os bytes.
fn listar_centrais(
    o: &Opcoes,
    elm: &mut Elm327,
    pasta: &Path,
    procedencia: &Procedencia<'_>,
    teclas: &mpsc::Receiver<String>,
) -> Result<(), String> {
    let parar = AtomicBool::new(false);
    while teclas.try_recv().is_ok() {}
    println!("Perguntando a cada endereço quem existe no carro. Enter para parar.");
    let achadas = procurar_centrais(elm, &parar, |i| {
        if i % 32 == 0 {
            println!("  {i} de 255 endereços...");
        }
        if teclas.try_recv().is_ok() {
            parar.store(true, Ordering::Relaxed);
        }
    });
    if elm.link_lost() && achadas.is_empty() {
        return Err("conexão perdida durante a busca de centrais".into());
    }
    let (destino, mut arquivo) = criar_saida(
        pasta,
        if elm.link_lost() {
            "centrais-onix-parcial"
        } else {
            "centrais-onix"
        },
    )?;
    let mut texto = procedencia.cabecalho(Tipo::Centrais);
    println!("\nCentrais que responderam:");
    for (u, tipo) in &achadas {
        let c = Central::de_sigla(&format!("{u:02X}")).unwrap_or(Central::Outra(*u));
        let como = if tipo == "responde" {
            "respondeu"
        } else {
            "existe (recusou a pergunta, é normal)"
        };
        println!("  {} ({}): {como}", c.sigla(), c.nome());
        texto.push_str(&format!("{};{tipo}\n", c.sigla()));
    }
    if achadas.is_empty() {
        println!("  nenhuma");
    }
    arquivo
        .write_all(texto.as_bytes())
        .map_err(|e| format!("não consegui gravar: {e}"))?;
    if elm.link_lost() {
        return Err(format!(
            "conexão perdida, busca incompleta em {}",
            destino.display()
        ));
    }
    println!(
        "\nArquivo: {}\nPara varrer uma delas (ex.: DA40) neste ensaio: obd2-descoberta{} --ensaio {} --saida \"{}\" --central DA40",
        destino.display(),
        if o.simulador { " --simulador" } else { "" },
        o.ensaio,
        o.saida.display(),
    );
    Ok(())
}

fn gravacao(
    o: &Opcoes,
    elm: &mut Elm327,
    pasta: &Path,
    procedencia: &Procedencia<'_>,
    teclas: &mpsc::Receiver<String>,
) -> Result<(), String> {
    let arquivo = pasta.join(&o.arquivo);
    let dids: Vec<(Central, u16)> = csv::ler_para_gravacao(&arquivo, procedencia)?
        .into_iter()
        .filter(|l| !o.centrais_dadas || o.centrais.contains(&l.central))
        .filter(|l| matches!(l.resultado, Resultado::Responde(_)))
        .map(|l| (l.central, l.did))
        .collect();
    if dids.is_empty() {
        return Err("a varredura não tem nenhuma leitura que respondeu.".into());
    }
    let suportados = elm.info.supported_pids.clone();
    let pids: Vec<u8> = PIDS_PADRAO
        .iter()
        .copied()
        .filter(|p| suportados.is_empty() || suportados.contains(p))
        .collect();
    let (destino, mut f) = criar_saida(pasta, "gravacao-onix")?;
    let erro = |e: std::io::Error| format!("não consegui gravar: {e}");
    f.write_all(procedencia.cabecalho(Tipo::Gravacao).as_bytes())
        .map_err(erro)?;
    println!(
        "Gravando {} leituras padrão e {} da montadora em {}.",
        pids.len(),
        dids.len(),
        destino.display()
    );
    println!(
        "Marque cada etapa digitando o número e Enter: 1 = motor frio, ignição ligada sem partida; 2 = partida a frio e marcha lenta; 3 = uso normal; 4 = depois do uso. Para um gesto, digite o nome (ex.: ar ligado) e Enter. Para terminar, digite fim e Enter."
    );
    let inicio = Instant::now();
    let mut p = Perguntador::novo(o.rapido);
    let mut voltas = 0u64;
    let mut mudas = 0;
    let mut ultima = Instant::now();
    loop {
        let mut acabou = false;
        while let Ok(l) = teclas.try_recv() {
            let l = l.trim().replace(';', ",");
            if l.eq_ignore_ascii_case("fim") {
                acabou = true;
            } else if !l.is_empty() {
                writeln!(f, "{};marca;;{l}", inicio.elapsed().as_millis()).map_err(erro)?;
                println!("  marcado: {l}");
            }
        }
        if acabou || (o.simulador && voltas >= 3) {
            break;
        }
        let linhas = rodada(elm, &mut p, &pids, &dids, inicio);
        // Sem nenhuma leitura padrão em 3 voltas seguidas, o carro parou de
        // responder (ignição desligada, adaptador solto): a gravação termina.
        mudas = if linhas.iter().any(|l| l.contains(";pid;")) {
            0
        } else {
            mudas + 1
        };
        for l in linhas {
            writeln!(f, "{l}").map_err(erro)?;
        }
        if elm.link_lost() {
            f.flush().map_err(erro)?;
            return Err(format!(
                "conexão perdida, gravação parcial em {}",
                destino.display()
            ));
        }
        if mudas >= 3 {
            println!(
                "O carro parou de responder às leituras padrão; a gravação terminou. Rode de novo para continuar em outro arquivo."
            );
            break;
        }
        f.flush().map_err(erro)?;
        voltas += 1;
        if ultima.elapsed() >= Duration::from_secs(30) {
            ultima = Instant::now();
            println!(
                "  {voltas} voltas em {:.0} min",
                inicio.elapsed().as_secs_f64() / 60.0
            );
        }
    }
    println!(
        "Gravação terminada: {voltas} voltas em {}.",
        destino.display()
    );
    Ok(())
}

fn criar_saida(pasta: &Path, prefixo: &str) -> Result<(PathBuf, File), String> {
    let carimbo = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let destino = pasta.join(format!("{prefixo}-{carimbo}.csv"));
    let arquivo = File::create_new(&destino)
        .map_err(|e| format!("não consegui criar {}: {e}", destino.display()))?;
    Ok((destino, arquivo))
}

/// Abre a porta pedida (ou a única porta possível) e prepara o adaptador.
fn conectar(o: &Opcoes) -> Result<Elm327, String> {
    if o.simulador {
        let (s, _) = OnixSimulado::novo();
        let mut elm = Elm327::new(Box::new(s), ElmConfig::default());
        if let Err(error) = elm.initialize() {
            return finalizar(elm, Err(error.to_string()));
        }
        return Ok(elm);
    }
    let portas: Vec<String> = match &o.porta {
        Some(p) => vec![p.clone()],
        None => list_ports()
            .into_iter()
            .filter(|p| !matches!(p.kind.as_str(), "bluetooth_in" | "pci"))
            .map(|p| p.name)
            .collect(),
    };
    if portas.len() > 1 {
        return Err(format!(
            "há mais de uma porta serial ({}). Diga qual é a do adaptador com --porta.",
            portas.join(", ")
        ));
    }
    let porta = portas.into_iter().next().ok_or(
        "nenhuma porta serial encontrada. Pareie o adaptador Bluetooth ou ligue o cabo USB.",
    )?;
    let taxas: Vec<u32> = o
        .baud
        .map_or_else(|| COMMON_BAUD_RATES.to_vec(), |b| vec![b]);
    println!("Abrindo {porta}...");
    let (t, _) = open_auto(&porta, &taxas).map_err(|e| {
        format!("não consegui abrir {porta}: {e}. Feche o OBD2 Scanner e outros programas que usem o adaptador.")
    })?;
    let mut elm = Elm327::new(Box::new(t) as Box<dyn Transport>, ElmConfig::default());
    if let Err(error) = elm.initialize() {
        let motivo = format!("falei com {porta}, mas não com o carro: {error}. Ligue a ignição.");
        return finalizar(elm, Err(motivo));
    }
    Ok(elm)
}

#[cfg(test)]
mod tests;

//! Testes de regressão de F11: perda de enlace, reinício do adaptador e
//! limite de falhas consecutivas na ferramenta de velocidade.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use obd_core::elm327::{Elm327, ElmConfig};
use obd_core::transport::Transport;
use obd_core::{ObdError, Result};
use obd_teste_velocidade::hipoteses::{self, MAX_FALHAS_SEGUIDAS, Painel};
use obd_teste_velocidade::{Medida, Variante};

enum Resposta {
    Ok(&'static str),
    Err(fn() -> ObdError),
}

struct TransporteScript {
    fila: VecDeque<Resposta>,
    padrao: Resposta,
    pendente: Vec<u8>,
    prox_erro: Option<ObdError>,
    chamadas: Arc<AtomicUsize>,
}

impl TransporteScript {
    fn sempre_erro(erro: fn() -> ObdError) -> (Self, Arc<AtomicUsize>) {
        let chamadas = Arc::new(AtomicUsize::new(0));
        (
            Self {
                fila: VecDeque::new(),
                padrao: Resposta::Err(erro),
                pendente: Vec::new(),
                prox_erro: None,
                chamadas: Arc::clone(&chamadas),
            },
            chamadas,
        )
    }

    fn com_fila(fila: Vec<Resposta>, padrao: Resposta) -> (Self, Arc<AtomicUsize>) {
        let chamadas = Arc::new(AtomicUsize::new(0));
        (
            Self {
                fila: fila.into(),
                padrao,
                pendente: Vec::new(),
                prox_erro: None,
                chamadas: Arc::clone(&chamadas),
            },
            chamadas,
        )
    }
}

impl Transport for TransporteScript {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        let cmd = std::str::from_utf8(data).unwrap_or("").trim();
        self.pendente.clear();
        self.prox_erro = None;
        if cmd.eq_ignore_ascii_case("ATI") && !matches!(self.padrao, Resposta::Err(_)) {
            self.pendente.extend_from_slice(b"ELM327 v1.5\r\n>");
            return Ok(());
        }
        self.chamadas.fetch_add(1, Ordering::Relaxed);
        match self.fila.pop_front().as_ref().unwrap_or(&self.padrao) {
            Resposta::Ok(texto) => {
                self.pendente.extend_from_slice(texto.as_bytes());
                Ok(())
            }
            Resposta::Err(f) => {
                let err = f();
                if matches!(err, ObdError::Timeout) {
                    self.prox_erro = Some(err);
                    Ok(())
                } else {
                    Err(err)
                }
            }
        }
    }

    fn read(&mut self, buf: &mut [u8], _timeout: Duration) -> Result<usize> {
        if let Some(err) = self.prox_erro.take() {
            return Err(err);
        }
        let n = self.pendente.len().min(buf.len());
        buf[..n].copy_from_slice(&self.pendente[..n]);
        self.pendente.drain(..n);
        Ok(n)
    }

    fn describe(&self) -> String {
        "script-f11".into()
    }
}

fn painel_simples() -> Painel {
    Painel::novo(&[(0x0C, 2), (0x0D, 1)], hipoteses::dids_padrao())
}

#[test]
fn erro_fatal_interrompe_rodada_e_sondagem_no_primeiro_comando() {
    type CasoFatal = (&'static str, fn() -> ObdError, fn(&ObdError) -> bool);
    let casos: [CasoFatal; 4] = [
        (
            "Connection",
            || ObdError::Connection("enlace perdido".into()),
            |e| matches!(e, ObdError::Connection(_)),
        ),
        (
            "Io",
            || ObdError::Io(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "pipe")),
            |e| matches!(e, ObdError::Io(_)),
        ),
        (
            "Port",
            || ObdError::Port("COM9", "porta ausente".into()),
            |e| matches!(e, ObdError::Port(..)),
        ),
        (
            "NotConnected",
            || ObdError::NotConnected,
            |e| matches!(e, ObdError::NotConnected),
        ),
    ];

    let painel = painel_simples();
    let est = &hipoteses::estrategias()[0];

    for (nome, erro, confere) in casos {
        // hipoteses::rodar
        let (t, chamadas) = TransporteScript::sempre_erro(erro);
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        let err = hipoteses::rodar(&mut elm, &painel, est, 1, Duration::from_millis(200))
            .expect_err(nome);
        assert!(confere(&err), "{nome}: erro inesperado {err:?}");
        assert_eq!(
            chamadas.load(Ordering::Relaxed),
            1,
            "{nome}: não deve girar em spin-loop"
        );

        // hipoteses::sondar
        let (t, chamadas) = TransporteScript::sempre_erro(erro);
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        let err = hipoteses::sondar(&mut elm, &painel.dids).expect_err(nome);
        assert!(confere(&err), "{nome} em sondar: {err:?}");
        assert_eq!(chamadas.load(Ordering::Relaxed), 1, "{nome} em sondar");

        // obd_teste_velocidade::rodar (modo bateria)
        let (t, chamadas) = TransporteScript::sempre_erro(erro);
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        let mut m = Medida::novo(&mut elm, vec![(0x0C, 2)]);
        let err = obd_teste_velocidade::rodar(
            &mut m,
            "A",
            "f11",
            &Variante::default(),
            Duration::from_millis(200),
            &mut |_| {},
        )
        .expect_err(nome);
        assert!(confere(&err), "{nome} em lib::rodar: {err:?}");
        assert_eq!(chamadas.load(Ordering::Relaxed), 1, "{nome} em lib::rodar");
    }
}

#[test]
fn reinicio_do_adaptador_aborta_rodada_e_sondagem() {
    let painel = painel_simples();
    let est = &hipoteses::estrategias()[0];

    for banner in ["ELM327 v1.5\r\n>", "LV RESET\r\n>"] {
        let (t, chamadas) = TransporteScript::com_fila(vec![], Resposta::Ok(banner));
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        let err = hipoteses::rodar(&mut elm, &painel, est, 1, Duration::from_millis(200))
            .expect_err("banner deve encerrar rodada");
        assert!(matches!(err, ObdError::AdapterReset), "{banner}: {err:?}");
        assert_eq!(chamadas.load(Ordering::Relaxed), 1);

        let (t, chamadas) = TransporteScript::com_fila(vec![], Resposta::Ok(banner));
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        let err =
            hipoteses::sondar(&mut elm, &painel.dids).expect_err("banner deve encerrar sondagem");
        assert!(matches!(err, ObdError::AdapterReset), "{banner}: {err:?}");
        assert_eq!(chamadas.load(Ordering::Relaxed), 1);
    }
}

#[test]
fn falhas_recuperaveis_consecutivas_encerram_mas_falha_transitoria_continua() {
    let painel = Painel::novo(&[(0x0C, 2)], vec![]);
    let est = hipoteses::estrategias()
        .into_iter()
        .find(|e| e.id == "so_modo01")
        .expect("so_modo01");

    // 1. Sequência contínua de erros recuperáveis (CAN ERROR / Timeout): aborta ao atingir MAX_FALHAS_SEGUIDAS.
    let (t, chamadas) = TransporteScript::com_fila(
        vec![
            Resposta::Ok("OK\r\n>"),
            Resposta::Ok("OK\r\n>"),
            Resposta::Ok("OK\r\n>"),
        ],
        Resposta::Ok("CAN ERROR\r\n>"),
    );
    let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
    let err = hipoteses::rodar(&mut elm, &painel, &est, 1, Duration::from_secs(2))
        .expect_err("falhas recuperáveis consecutivas devem encerrar a rodada");
    assert!(matches!(err, ObdError::Connection(_)), "{err:?}");
    assert_eq!(chamadas.load(Ordering::Relaxed), 3 + MAX_FALHAS_SEGUIDAS);

    // 2. Controle negativo: 2 falhas transitórias seguidas de leituras válidas concluem com Ok.
    let (t, _) = TransporteScript::com_fila(
        vec![
            Resposta::Ok("OK\r\n>"), // ATH0
            Resposta::Ok("OK\r\n>"), // ATSH
            Resposta::Ok("OK\r\n>"), // ATCRA
            Resposta::Ok("CAN ERROR\r\n>"),
            Resposta::Err(|| ObdError::Timeout),
        ],
        Resposta::Ok("41 0C 0C 80\r\n>"),
    );
    let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
    let rodada = hipoteses::rodar(&mut elm, &painel, &est, 1, Duration::from_millis(60))
        .expect("falha transitória seguida de leitura válida não deve abortar");
    assert!(rodada.leituras > 0);
    assert_eq!(rodada.total_falhas(), 2);
}

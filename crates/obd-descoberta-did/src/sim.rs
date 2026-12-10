//! Onix simulado, para testar a ferramenta sem carro.
//!
//! Usa o carro virtual do núcleo e responde por cima dele às perguntas do
//! serviço 0x22 enviadas às centrais do motor (`DA11F1`) e do câmbio
//! (`DA18F1`), como o Onix 2022 fez nos ensaios. Guarda cada linha enviada,
//! para os testes conferirem que só saíram pedidos de leitura.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use obd_core::Result;
use obd_core::simulator::{Simulator, SimulatorOptions};
use obd_core::transport::Transport;

/// Identificadores que existem no Onix simulado, com a resposta.
const MOTOR: &[(u16, &[u8])] = &[
    (0x005C, &[0x7B]),       // óleo 83 °C
    (0x1154, &[0x7A]),       // óleo calculado 82 °C
    (0x0042, &[0x31, 0x2A]), // tensão do módulo 12,586 V
    (0x119D, &[0x5E]),       // pressão barométrica 94 kPa
    (0x7A01, &[0x12, 0x34]), // um que nenhuma lista pública tem
];
const CAMBIO: &[(u16, &[u8])] = &[(0x1940, &[0x70])];
/// Uma central de carroceria (`DA40`): só responde a sessão ativa (F186).
const CARROCERIA: &[(u16, &[u8])] = &[(0xF186, &[0x01])];
/// Existe, mas recusa por condição (0x22).
const CONDICAO: u16 = 0x2222;
/// Fica em silêncio.
const SILENCIO: u16 = 0x4444;
/// Sempre pede para aguardar (0x78).
const AGUARDE: u16 = 0x7878;

pub struct OnixSimulado {
    inner: Simulator,
    cabecalho: String,
    pendente: Vec<u8>,
    saida: VecDeque<u8>,
    enviados: Arc<Mutex<Vec<String>>>,
    /// Depois de quantos pedidos 22 o carro "desliga" (teste da parada).
    desliga_apos: Option<usize>,
    pedidos_22: usize,
    /// Responde `?` ao dígito de número de respostas, como alguns clones.
    recusa_digito: bool,
}

impl OnixSimulado {
    /// Devolve o adaptador e a lista das linhas que ele recebeu.
    pub fn novo() -> (Self, Arc<Mutex<Vec<String>>>) {
        let enviados = Arc::new(Mutex::new(Vec::new()));
        let s = Self {
            inner: Simulator::new(SimulatorOptions {
                time_scale: 1.0,
                ..Default::default()
            }),
            cabecalho: "7DF".into(),
            pendente: Vec::new(),
            saida: VecDeque::new(),
            enviados: enviados.clone(),
            desliga_apos: None,
            pedidos_22: 0,
            recusa_digito: false,
        };
        (s, enviados)
    }

    /// O carro para de responder (a tudo) depois de `n` pedidos 22.
    pub fn desligando_apos(mut self, n: usize) -> Self {
        self.desliga_apos = Some(n);
        self
    }

    /// Adaptador que não entende o dígito `22xxxx1`.
    pub fn recusando_digito(mut self) -> Self {
        self.recusa_digito = true;
        self
    }

    fn perguntar(&mut self, cmd: &str) -> Result<String> {
        self.inner.write_all(format!("{cmd}\r").as_bytes())?;
        let mut texto = Vec::new();
        let fim = Instant::now() + Duration::from_millis(500);
        let mut buf = [0u8; 256];
        while Instant::now() < fim && !texto.ends_with(b">") {
            let n = self.inner.read(&mut buf, Duration::from_millis(10))?;
            texto.extend_from_slice(&buf[..n]);
        }
        Ok(String::from_utf8_lossy(&texto).into_owned())
    }

    fn resposta_22(&self, did: u16) -> String {
        let tabela = match self.cabecalho.as_str() {
            "DA11F1" => MOTOR,
            "DA18F1" => CAMBIO,
            "DA40F1" => CARROCERIA,
            _ => return "NO DATA".into(),
        };
        let [a, b] = did.to_be_bytes();
        if did == SILENCIO {
            return "NO DATA".into();
        }
        if did == CONDICAO && tabela == MOTOR {
            return "7F 22 22".into();
        }
        if did == AGUARDE && tabela == MOTOR {
            return "7F 22 78".into();
        }
        match tabela.iter().find(|(d, _)| *d == did) {
            Some((_, dados)) => {
                let mut t = format!("62 {a:02X} {b:02X}");
                for x in *dados {
                    t.push_str(&format!(" {x:02X}"));
                }
                t
            }
            None => "7F 22 31".into(),
        }
    }

    fn comando(&mut self, linha: &str) -> Result<()> {
        let c: String = linha
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        self.enviados.lock().unwrap().push(c.clone());
        if let Some(h) = c.strip_prefix("ATSH") {
            self.cabecalho = h.to_string();
        }
        if matches!(c.as_str(), "ATZ" | "ATD" | "ATWS") {
            self.cabecalho = "7DF".into();
        }
        let desligado = self.desliga_apos.is_some_and(|n| self.pedidos_22 >= n);
        if desligado && !c.starts_with("AT") {
            self.saida.extend(b"NO DATA\r\r>".iter().copied());
            return Ok(());
        }
        let leitura_22 = matches!(c.len(), 6 | 7) && c.starts_with("22");
        if leitura_22 && c.bytes().all(|b| b.is_ascii_hexdigit()) {
            if c.len() == 7 && self.recusa_digito {
                self.saida.extend(b"?\r\r>".iter().copied());
                return Ok(());
            }
            self.pedidos_22 += 1;
            let did = u16::from_str_radix(&c[2..6], 16).unwrap_or(0);
            let r = self.resposta_22(did);
            self.saida.extend(format!("{r}\r\r>").bytes());
            return Ok(());
        }
        let t = self.perguntar(linha)?;
        self.saida.extend(t.bytes());
        Ok(())
    }
}

impl Transport for OnixSimulado {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.pendente.extend_from_slice(data);
        while let Some(pos) = self.pendente.iter().position(|&b| b == b'\r') {
            let linha: Vec<u8> = self.pendente.drain(..=pos).collect();
            let linha = String::from_utf8_lossy(&linha).trim().to_string();
            self.comando(&linha)?;
        }
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8], _timeout: Duration) -> Result<usize> {
        let n = buf.len().min(self.saida.len());
        for (i, b) in self.saida.drain(..n).enumerate() {
            buf[i] = b;
        }
        Ok(n)
    }

    fn clear_input(&mut self) -> Result<()> {
        self.saida.clear();
        Ok(())
    }

    fn describe(&self) -> String {
        "Onix simulado".into()
    }
}

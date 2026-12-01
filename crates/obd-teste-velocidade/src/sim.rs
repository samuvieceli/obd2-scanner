//! Adaptador simulado para testar a ferramenta sem carro.
//!
//! Usa o simulador do núcleo (um carro virtual) e põe por cima o comportamento
//! da hipótese: o carro tem duas centrais que respondem a cada pedido; sem o
//! dígito o adaptador espera o tempo limite adaptativo antes de entregar;
//! com o dígito `n` entrega assim que chegam `n` respostas.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use obd_core::Result;
use obd_core::simulator::{Simulator, SimulatorOptions};
use obd_core::transport::Transport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cenario {
    /// Duas centrais; o dígito evita a espera adaptativa (a hipótese vale).
    Ganha,
    /// Duas centrais, mas sem espera extra: o dígito não muda nada.
    Igual,
    /// Adaptador que não entende o dígito e responde `?`.
    Recusa,
}

impl Cenario {
    pub fn de_texto(t: &str) -> Option<Self> {
        match t {
            "ganha" => Some(Self::Ganha),
            "igual" => Some(Self::Igual),
            "recusa" => Some(Self::Recusa),
            _ => None,
        }
    }
}

pub struct AdaptadorSimulado {
    inner: Simulator,
    cenario: Cenario,
    base_ms: u64,
    espera_ms: u64,
    medindo: Arc<AtomicBool>,
    pendente: Vec<u8>,
    saida: VecDeque<u8>,
}

impl AdaptadorSimulado {
    /// Devolve o adaptador e a chave que liga o comportamento da hipótese
    /// (fica desligada durante a inicialização do adaptador).
    pub fn novo(cenario: Cenario) -> (Self, Arc<AtomicBool>) {
        let medindo = Arc::new(AtomicBool::new(false));
        let s = Self {
            inner: Simulator::new(SimulatorOptions {
                time_scale: 1.0,
                ..Default::default()
            }),
            cenario,
            base_ms: 6,
            espera_ms: if cenario == Cenario::Igual { 0 } else { 30 },
            medindo: medindo.clone(),
            pendente: Vec::new(),
            saida: VecDeque::new(),
        };
        (s, medindo)
    }

    /// Pergunta ao carro virtual e devolve o texto até o `>`.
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

    fn comando(&mut self, linha: &str) -> Result<()> {
        let c: String = linha
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        let hex = c.bytes().all(|b| b.is_ascii_hexdigit());
        if !self.medindo.load(Ordering::Relaxed) || c.starts_with("AT") || !hex || c.len() < 4 {
            let t = self.perguntar(linha)?;
            self.saida.extend(t.bytes());
            return Ok(());
        }
        let digito = (c.len() % 2 == 1).then(|| c.as_bytes()[c.len() - 1] - b'0');
        if digito.is_some() && self.cenario == Cenario::Recusa {
            self.saida.extend(b"?\r\r>".iter().copied());
            return Ok(());
        }
        let base = &c[..4];
        let texto = self.perguntar(base)?;
        let linhas: Vec<&str> = texto
            .split(['\r', '\n'])
            .map(str::trim)
            .filter(|l| !l.is_empty() && *l != ">")
            .collect();
        let resposta = linhas.iter().find(|l| {
            l.replace(' ', "")
                .starts_with(if &base[..2] == "01" { "41" } else { "49" })
        });
        let Some(resposta) = resposta else {
            // Sem dados / erro: repete o que o carro virtual disse.
            self.saida.extend(texto.bytes());
            return Ok(());
        };
        // As duas centrais respondem.
        let todas = [*resposta, *resposta];
        let (entregues, espera) = match digito {
            None => (2, self.espera_ms),
            Some(n) if n <= 2 => (n as usize, 0),
            Some(_) => (2, self.espera_ms),
        };
        sleep(Duration::from_millis(self.base_ms + espera));
        for l in &todas[..entregues] {
            self.saida.extend(format!("{l}\r").bytes());
        }
        self.saida.extend(b"\r>".iter().copied());
        Ok(())
    }
}

impl Transport for AdaptadorSimulado {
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
        "simulador".into()
    }
}

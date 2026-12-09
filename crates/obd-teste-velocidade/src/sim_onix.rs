//! Onix simulado para o teste das hipóteses de conexão (`--onix`).
//!
//! Usa o carro virtual do núcleo para a preparação do adaptador e para os
//! valores do modo 01. Por cima dele imita o que importa no Onix 2022:
//!
//! * duas centrais de 29 bits: motor (`DA11F1`, responde `18DAF111`) e
//!   câmbio (`DA18F1`, responde `18DAF118`); o endereço geral é `DB33F1`;
//! * leituras da montadora (serviço 22) que só a central dona conhece; pelo
//!   endereço geral, a central que não conhece fica calada;
//! * cada comando custa um tempo de rádio; sem o dígito de respostas o
//!   adaptador ainda espera o tempo limite antes de entregar;
//! * o filtro `ATCRA` descarta respostas de outra central.
//!
//! As opções [`OpcoesOnix`] ligam os casos ruins (geral calado, pergunta
//! agrupada recusada) para os testes conferirem que a ferramenta os aponta.
//! Guarda cada linha enviada, para os testes conferirem que só saíram
//! pedidos de leitura.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use obd_core::Result;
use obd_core::simulator::{Simulator, SimulatorOptions};
use obd_core::transport::Transport;

/// Leituras da montadora que o Onix simulado conhece: `(central, DID, dados)`.
const DIDS: &[(&str, u16, &[u8])] = &[
    ("11", 0x328A, &[0x27, 0x10]), // pressão pedida
    ("11", 0x20E3, &[0x00, 0x32]), // pressão do turbo
    ("11", 0x005C, &[0x7B]),       // óleo 83 °C
    ("18", 0x1940, &[0x70]),       // câmbio 72 °C
    ("18", 0x280D, &[0x6E]),       // câmbio, segunda leitura 70 °C
];

#[derive(Debug, Clone, Copy)]
pub struct OpcoesOnix {
    /// Pelo endereço geral (`DB33F1`), a central dona responde ao serviço 22.
    pub geral_responde_22: bool,
    /// A central aceita vários DIDs numa pergunta só.
    pub aceita_agrupado: bool,
    /// A cada quantos `ATSH`/`ATCRA` um responde `?` (clone instável).
    pub at_falha_a_cada: Option<usize>,
    /// Tempo de rádio de cada comando (ms).
    pub base_ms: u64,
    /// Espera do adaptador sem o dígito de respostas (ms).
    pub espera_ms: u64,
    /// PIDs do modo 01 que o motor só responde pelo endereço geral.
    pub so_geral_01: &'static [u8],
}

impl Default for OpcoesOnix {
    fn default() -> Self {
        Self {
            geral_responde_22: true,
            aceita_agrupado: true,
            at_falha_a_cada: None,
            base_ms: 4,
            espera_ms: 25,
            so_geral_01: &[],
        }
    }
}

pub struct OnixConexao {
    inner: Simulator,
    o: OpcoesOnix,
    medindo: Arc<AtomicBool>,
    cabecalho: String,
    filtro: Option<String>,
    com_cabecalhos: bool,
    /// `ATAT0/1/2` e `ATST xx` (unidades de 4 ms).
    modo_at: u8,
    st: Option<u64>,
    enderecos: usize,
    pendente: Vec<u8>,
    saida: VecDeque<u8>,
    enviados: Arc<Mutex<Vec<String>>>,
}

pub type Enviados = Arc<Mutex<Vec<String>>>;

impl OnixConexao {
    /// Devolve o adaptador, a chave que liga a imitação do Onix (desligada
    /// durante a preparação) e a lista das linhas recebidas.
    pub fn novo(o: OpcoesOnix) -> (Self, Arc<AtomicBool>, Enviados) {
        let medindo = Arc::new(AtomicBool::new(false));
        let enviados = Arc::new(Mutex::new(Vec::new()));
        let s = Self {
            inner: Simulator::new(SimulatorOptions {
                time_scale: 1.0,
                ..Default::default()
            }),
            o,
            medindo: medindo.clone(),
            cabecalho: "DB33F1".into(),
            filtro: None,
            com_cabecalhos: false,
            modo_at: 1,
            st: None,
            enderecos: 0,
            pendente: Vec::new(),
            saida: VecDeque::new(),
            enviados: enviados.clone(),
        };
        (s, medindo, enviados)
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

    /// Espera de quem não sabe quantas respostas virão.
    fn espera(&self) -> u64 {
        match (self.modo_at, self.st) {
            (2, _) => self.o.espera_ms * 2 / 3,
            (0, Some(st)) => (st * 4).min(self.o.espera_ms * 3),
            (0, None) => self.o.espera_ms * 3,
            _ => self.o.espera_ms,
        }
    }

    /// Centrais (`11`, `18`) que recebem o pedido com o cabeçalho atual.
    fn destinos(&self) -> Vec<&'static str> {
        match self.cabecalho.as_str() {
            "DA11F1" => vec!["11"],
            "DA18F1" => vec!["18"],
            "DB33F1" => vec!["11", "18"],
            _ => vec![],
        }
    }

    fn passa_filtro(&self, central: &str) -> bool {
        self.filtro
            .as_deref()
            .is_none_or(|f| f == format!("18DAF1{central}"))
    }

    fn escrever(&mut self, central: &str, bytes: &[u8]) {
        let hex = |b: &[u8]| {
            b.iter()
                .map(|x| format!("{x:02X}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        if bytes.len() <= 7 {
            let linha = if self.com_cabecalhos {
                format!("18 DA F1 {central} {:02X} {}", bytes.len(), hex(bytes))
            } else {
                hex(bytes)
            };
            self.saida.extend(format!("{linha}\r").bytes());
            return;
        }
        if self.com_cabecalhos {
            // Mensagem longa com cabeçalhos: quadro inicial (1x) e quadros
            // seguintes (2x), como o adaptador mostra com ATH1.
            let mut primeiro = vec![0x10 | (bytes.len() >> 8) as u8, bytes.len() as u8];
            primeiro.extend_from_slice(&bytes[..6]);
            self.saida
                .extend(format!("18 DA F1 {central} {}\r", hex(&primeiro)).bytes());
            for (n, pedaco) in bytes[6..].chunks(7).enumerate() {
                let mut quadro = vec![0x20 | ((n + 1) % 16) as u8];
                quadro.extend_from_slice(pedaco);
                quadro.resize(8, 0);
                self.saida
                    .extend(format!("18 DA F1 {central} {}\r", hex(&quadro)).bytes());
            }
            return;
        }
        // Mensagem longa: linha do tamanho e quadros numerados.
        self.saida.extend(format!("{:03X}\r", bytes.len()).bytes());
        let mut i = 0;
        for (n, pedaco) in std::iter::once(&bytes[..6])
            .chain(bytes[6..].chunks(7))
            .enumerate()
        {
            self.saida
                .extend(format!("{:X}: {}\r", n % 16, hex(pedaco)).bytes());
            i += pedaco.len();
        }
        debug_assert_eq!(i, bytes.len());
    }

    /// Resposta de uma central ao serviço 22 (`None`: fica calada).
    fn resposta_22(&self, central: &str, dids: &[u16], geral: bool) -> Option<Vec<u8>> {
        let conhece = |d: u16| {
            DIDS.iter()
                .find(|(c, id, _)| *c == central && *id == d)
                .map(|x| x.2)
        };
        if geral && (!self.o.geral_responde_22 || conhece(dids[0]).is_none()) {
            // Pergunta geral: quem não conhece não responde (ISO 14229).
            return None;
        }
        if dids.len() > 1 && !self.o.aceita_agrupado {
            return Some(vec![0x7F, 0x22, 0x13]);
        }
        let mut r = vec![0x62];
        for &d in dids {
            let Some(dados) = conhece(d) else {
                return Some(vec![0x7F, 0x22, 0x31]);
            };
            r.extend(d.to_be_bytes());
            r.extend_from_slice(dados);
        }
        Some(r)
    }

    fn medir(&mut self, c: &str) -> Result<()> {
        sleep(Duration::from_millis(self.o.base_ms));
        if c.starts_with("ATSH") || c.starts_with("ATCRA") {
            self.enderecos += 1;
            if self
                .o
                .at_falha_a_cada
                .is_some_and(|n| self.enderecos.is_multiple_of(n))
            {
                self.saida.extend(b"?\r\r>".iter().copied());
                return Ok(());
            }
        }
        if let Some(h) = c.strip_prefix("ATSH") {
            self.cabecalho = h.to_string();
            self.saida.extend(b"OK\r\r>".iter().copied());
            return Ok(());
        }
        if let Some(f) = c.strip_prefix("ATCRA") {
            self.filtro = (!f.is_empty()).then(|| f.to_string());
            self.saida.extend(b"OK\r\r>".iter().copied());
            return Ok(());
        }
        if let Some(d) = c.strip_prefix("ATAT") {
            self.modo_at = d.parse().unwrap_or(1);
            self.saida.extend(b"OK\r\r>".iter().copied());
            return Ok(());
        }
        if let Some(h) = c.strip_prefix("ATST") {
            self.st = u64::from_str_radix(h, 16).ok();
            self.saida.extend(b"OK\r\r>".iter().copied());
            return Ok(());
        }
        if c == "ATH0" || c == "ATH1" {
            self.com_cabecalhos = c == "ATH1";
            self.saida.extend(b"OK\r\r>".iter().copied());
            return Ok(());
        }
        let hex = c.len() >= 4 && c.bytes().all(|b| b.is_ascii_hexdigit());
        if c.starts_with("AT") || !hex {
            if c == "ATZ" || c == "ATD" {
                self.cabecalho = "DB33F1".into();
                self.filtro = None;
                self.com_cabecalhos = false;
                self.modo_at = 1;
                self.st = None;
            }
            let t = self.perguntar(c)?;
            self.saida.extend(t.bytes());
            return Ok(());
        }
        let impar = c.len() % 2 == 1;
        let digito = impar.then(|| usize::from(c.as_bytes()[c.len() - 1] - b'0'));
        let base = &c[..c.len() - usize::from(impar)];
        let geral = self.cabecalho == "DB33F1";
        let mut respostas: Vec<(&str, Vec<u8>)> = Vec::new();
        match &base[..2] {
            "01" => {
                // Só a central do motor responde ao modo 01; o texto vem do
                // carro virtual como está (uma ou várias linhas).
                let pids = obd_core::response::parse_hex_line(&base[2..]).unwrap_or_default();
                let so_geral = !geral && pids.iter().any(|p| self.o.so_geral_01.contains(p));
                if self.destinos().contains(&"11") && self.passa_filtro("11") && !so_geral {
                    let texto = self.perguntar(base)?;
                    let linhas: Vec<String> = texto
                        .split(['\r', '\n'])
                        .map(str::trim)
                        .filter(|l| !l.is_empty() && *l != ">")
                        .map(String::from)
                        .collect();
                    if linhas.iter().any(|l| l.replace(' ', "").contains("41")) {
                        let espera = if digito == Some(1) { 0 } else { self.espera() };
                        sleep(Duration::from_millis(espera));
                        if self.com_cabecalhos {
                            // Com ATH1, cada quadro leva o endereço do motor.
                            for m in obd_core::response::assemble_messages(&linhas) {
                                self.escrever("11", &m);
                            }
                        } else {
                            for l in linhas {
                                self.saida.extend(format!("{l}\r").bytes());
                            }
                        }
                        self.saida.extend(b"\r>".iter().copied());
                        return Ok(());
                    }
                }
            }
            "22" if base.len() >= 6 && (base.len() - 2).is_multiple_of(4) => {
                let dids: Vec<u16> = (2..base.len())
                    .step_by(4)
                    .filter_map(|i| u16::from_str_radix(&base[i..i + 4], 16).ok())
                    .collect();
                for central in self.destinos() {
                    if self.passa_filtro(central)
                        && let Some(r) = self.resposta_22(central, &dids, geral)
                    {
                        respostas.push((central, r));
                    }
                }
            }
            _ => {}
        }
        let espera = match digito {
            Some(n) if n <= respostas.len() => 0,
            _ => self.espera(),
        };
        sleep(Duration::from_millis(espera));
        if respostas.is_empty() {
            self.saida.extend(b"NO DATA\r\r>".iter().copied());
            return Ok(());
        }
        let n = digito.map_or(respostas.len(), |d| d.min(respostas.len()));
        for (central, b) in respostas.into_iter().take(n) {
            self.escrever(central, &b);
        }
        self.saida.extend(b"\r>".iter().copied());
        Ok(())
    }

    fn comando(&mut self, linha: &str) -> Result<()> {
        let c: String = linha
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        self.enviados.lock().unwrap().push(c.clone());
        if self.medindo.load(Ordering::Relaxed) {
            return self.medir(&c);
        }
        let t = self.perguntar(linha)?;
        self.saida.extend(t.bytes());
        Ok(())
    }
}

impl Transport for OnixConexao {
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
        "Onix simulado (conexão)".into()
    }
}

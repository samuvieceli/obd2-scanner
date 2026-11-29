//! Wi-Fi ELM327 adapters expose a plain TCP socket (often 192.168.0.10:35000).

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::Transport;
use crate::{ObdError, Result};

pub struct TcpTransport {
    stream: TcpStream,
    label: String,
}

impl TcpTransport {
    /// Fails with `wifi_unreachable` when nothing answers at that address:
    /// usually the computer is not on the adapter's Wi-Fi network.
    pub fn connect(host: &str, port: u16, timeout: Duration) -> Result<Self> {
        let unreachable = |e: &dyn std::fmt::Display| {
            ObdError::Port("wifi_unreachable", format!("{host}:{port}: {e}"))
        };
        let deadline = Instant::now() + timeout;
        let addr = if let Ok(ip) = host.parse::<IpAddr>() {
            SocketAddr::new(ip, port)
        } else {
            let (tx, rx) = mpsc::sync_channel(1);
            let host = host.to_owned();
            std::thread::Builder::new()
                .name("obd-dns".into())
                .spawn(move || {
                    let result = (host.as_str(), port)
                        .to_socket_addrs()
                        .map(|mut addrs| addrs.next());
                    let _ = tx.send(result);
                })
                .map_err(|e| unreachable(&e))?;
            rx.recv_timeout(timeout)
                .map_err(|e| unreachable(&e))?
                .map_err(|e| unreachable(&e))?
                .ok_or_else(|| unreachable(&"address not found"))?
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(unreachable(&"connection timed out"));
        }
        let stream = TcpStream::connect_timeout(&addr, remaining).map_err(|e| unreachable(&e))?;
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        Ok(Self {
            stream,
            label: format!("Wi-Fi {host}:{port}"),
        })
    }
}

impl Transport for TcpTransport {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.stream.write_all(data)?;
        self.stream.flush()?;
        Ok(())
    }

    fn write_all_with_timeout(&mut self, data: &[u8], timeout: Duration) -> Result<()> {
        self.stream
            .set_write_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        self.write_all(data)
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
        self.stream
            .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        match self.stream.read(buf) {
            Ok(0) => Err(ObdError::Connection(
                "the adapter closed the connection".into(),
            )),
            Ok(n) => Ok(n),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    /// Drops only what already arrived, without waiting for more.
    fn clear_input(&mut self) -> Result<()> {
        self.stream.set_nonblocking(true)?;
        let mut buf = [0u8; 256];
        let mut result = Err(ObdError::Connection("too much pending adapter data".into()));
        for _ in 0..64 {
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    result = Err(ObdError::Connection(
                        "the adapter closed the connection".into(),
                    ));
                    break;
                }
                Ok(_) => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    result = Ok(());
                    break;
                }
                Err(e) => {
                    result = Err(e.into());
                    break;
                }
            }
        }
        self.stream.set_nonblocking(false)?;
        result
    }

    fn describe(&self) -> String {
        self.label.clone()
    }
}

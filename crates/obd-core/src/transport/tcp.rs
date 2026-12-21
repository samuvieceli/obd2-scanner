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
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or(ObdError::Timeout)?;
        let addresses = if let Ok(ip) = host.parse::<IpAddr>() {
            vec![SocketAddr::new(ip, port)]
        } else {
            use std::sync::atomic::{AtomicUsize, Ordering};
            const MAX_DNS_LOOKUPS: usize = 4;
            static ACTIVE_DNS: AtomicUsize = AtomicUsize::new(0);
            struct DnsSlot;
            impl Drop for DnsSlot {
                fn drop(&mut self) {
                    ACTIVE_DNS.fetch_sub(1, Ordering::AcqRel);
                }
            }
            if ACTIVE_DNS
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n < MAX_DNS_LOOKUPS).then_some(n + 1)
                })
                .is_err()
            {
                return Err(unreachable(&"too many DNS lookups already in progress"));
            }
            let (tx, rx) = mpsc::sync_channel(1);
            let host = host.to_owned();
            std::thread::Builder::new()
                .name("obd-dns".into())
                .spawn(move || {
                    let _slot = DnsSlot;
                    let result = (host.as_str(), port)
                        .to_socket_addrs()
                        .map(Iterator::collect::<Vec<_>>);
                    let _ = tx.send(result);
                })
                .map_err(|e| {
                    ACTIVE_DNS.fetch_sub(1, Ordering::AcqRel);
                    unreachable(&e)
                })?;
            rx.recv_timeout(timeout)
                .map_err(|e| unreachable(&e))?
                .map_err(|e| unreachable(&e))?
        };
        let stream = connect_addresses(&addresses, deadline).map_err(|e| unreachable(&e))?;
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        Ok(Self {
            stream,
            label: format!("Wi-Fi {host}:{port}"),
        })
    }
}

fn connect_addresses(addresses: &[SocketAddr], deadline: Instant) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::new(ErrorKind::AddrNotAvailable, "address not found");
    for (index, address) in addresses.iter().enumerate() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "connection timed out",
            ));
        }
        // Leave time for the other addresses if the OS waits for this one.
        let share = remaining / (addresses.len() - index) as u32;
        match TcpStream::connect_timeout(address, share.max(Duration::from_nanos(1))) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(last)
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
        read_result(self.stream.read(buf))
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
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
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
        let nb = self.stream.set_nonblocking(false);
        result?;
        nb?;
        Ok(())
    }

    fn describe(&self) -> String {
        self.label.clone()
    }
}

/// What one socket read means for the driver. `0` bytes is the other side
/// closing; silence and an interrupted wait (a signal, `Interrupted`, which
/// the system says to simply retry) are "nothing yet", not a lost link.
fn read_result(r: std::io::Result<usize>) -> Result<usize> {
    match r {
        Ok(0) => Err(ObdError::Connection(
            "the adapter closed the connection".into(),
        )),
        Ok(n) => Ok(n),
        Err(e) if super::nothing_yet(e.kind()) => Ok(0),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn local() -> (TcpListener, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    #[test]
    fn tries_the_next_address_when_the_first_is_unreachable() {
        let (listener, _) = local();
        let reachable = listener.local_addr().unwrap();
        let refused = SocketAddr::new(reachable.ip(), 0);
        let stream = connect_addresses(
            &[refused, reachable],
            Instant::now() + Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(stream.peer_addr().unwrap(), reachable);
    }

    #[test]
    fn answer_arrives_in_pieces_and_silence_is_not_an_error() {
        let (listener, port) = local();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.write_all(b"41 0C").unwrap();
            std::thread::sleep(Duration::from_millis(100));
            s.write_all(b" 1A F8\r>").unwrap();
            std::thread::sleep(Duration::from_millis(400));
        });
        let mut t = TcpTransport::connect("127.0.0.1", port, Duration::from_secs(2)).unwrap();
        let mut buf = [0u8; 64];
        let mut got = Vec::new();
        for _ in 0..20 {
            let n = t.read(&mut buf, Duration::from_millis(50)).unwrap();
            got.extend_from_slice(&buf[..n]);
            if got.ends_with(b">") {
                break;
            }
        }
        assert_eq!(got, b"41 0C 1A F8\r>");
        // Nothing more coming: a timeout is Ok(0), not a failure.
        assert_eq!(t.read(&mut buf, Duration::from_millis(30)).unwrap(), 0);
        server.join().unwrap();
    }

    #[test]
    fn a_closed_adapter_is_a_lost_link() {
        let (listener, port) = local();
        let server = std::thread::spawn(move || drop(listener.accept().unwrap()));
        let mut t = TcpTransport::connect("127.0.0.1", port, Duration::from_secs(2)).unwrap();
        server.join().unwrap();
        let mut buf = [0u8; 8];
        assert!(matches!(
            t.read(&mut buf, Duration::from_millis(500)),
            Err(ObdError::Connection(_))
        ));
        assert!(t.clear_input().is_err());
    }

    #[test]
    fn an_interrupted_wait_is_not_a_lost_link() {
        use std::io::Error;
        assert_eq!(
            read_result(Err(Error::from(ErrorKind::Interrupted))).unwrap(),
            0
        );
        assert_eq!(
            read_result(Err(Error::from(ErrorKind::TimedOut))).unwrap(),
            0
        );
        assert_eq!(read_result(Ok(5)).unwrap(), 5);
        assert!(matches!(read_result(Ok(0)), Err(ObdError::Connection(_))));
        assert!(matches!(
            read_result(Err(Error::from(ErrorKind::ConnectionReset))),
            Err(ObdError::Io(_))
        ));
    }

    #[test]
    fn nobody_listening_says_wifi_unreachable() {
        let (listener, port) = local();
        drop(listener);
        let Err(error) = TcpTransport::connect("127.0.0.1", port, Duration::from_secs(1)) else {
            panic!("connected to nothing");
        };
        assert_eq!(error.code(), "wifi_unreachable");
    }
}

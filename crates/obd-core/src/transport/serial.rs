//! Serial transport: USB cables and Bluetooth classic (SPP) adapters.
//! On Windows a paired Bluetooth classic adapter shows up as a COM port
//! ("Standard Serial over Bluetooth link"), so the same code serves both.

use std::io::{Read, Write};
use std::time::Duration;

use serialport::{SerialPort, SerialPortType};

use super::{PortInfo, Transport};
use crate::{ObdError, Result};

pub struct SerialTransport {
    port: Box<dyn SerialPort>,
    label: String,
    last_timeout: Option<Duration>,
}

impl SerialTransport {
    pub fn open(name: &str, baud_rate: u32) -> Result<Self> {
        let initial_timeout = Duration::from_millis(50);
        let port = serialport::new(name, baud_rate)
            .timeout(initial_timeout)
            .open()
            .map_err(|e| {
                let detail = format!("{name}: {e}");
                match open_problem(name, &e) {
                    Some(code) => ObdError::Port(code, detail),
                    None => ObdError::Connection(detail),
                }
            })?;
        Ok(Self {
            port,
            label: format!("{name} @ {baud_rate}"),
            last_timeout: Some(initial_timeout),
        })
    }

    fn ensure_timeout(&mut self, timeout: Duration) -> Result<()> {
        let clamped = timeout.max(Duration::from_millis(1));
        if self.last_timeout != Some(clamped) {
            self.port
                .set_timeout(clamped)
                .map_err(|e| ObdError::Connection(e.to_string()))?;
            self.last_timeout = Some(clamped);
        }
        Ok(())
    }
}

impl Transport for SerialTransport {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.port.write_all(data)?;
        Ok(())
    }

    fn write_all_with_timeout(&mut self, data: &[u8], timeout: Duration) -> Result<()> {
        self.ensure_timeout(timeout)?;
        self.write_all(data)
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
        self.ensure_timeout(timeout)?;
        read_result(self.port.read(buf))
    }

    fn clear_input(&mut self) -> Result<()> {
        self.port
            .clear(serialport::ClearBuffer::Input)
            .map_err(|e| ObdError::Connection(e.to_string()))
    }

    fn describe(&self) -> String {
        self.label.clone()
    }
}

/// What one port read means for the driver: silence and an interrupted wait
/// (`Interrupted`, which the system says to simply retry) are "nothing
/// yet". Treating them as a pulled cable would close the port, end a
/// recording or start a reconnection for nothing.
fn read_result(r: std::io::Result<usize>) -> Result<usize> {
    match r {
        Ok(n) => Ok(n),
        Err(e) if super::nothing_yet(e.kind()) => Ok(0),
        Err(e) => Err(e.into()),
    }
}

/// List serial ports, marking which ones look like Bluetooth or USB.
/// On Windows the Bluetooth ports are told apart (see [`super::bt_ports`]):
/// outgoing ones, which work, come first with the adapter's name; incoming
/// ones (`bluetooth_in`) go last.
pub fn list_ports() -> Vec<PortInfo> {
    let Ok(ports) = serialport::available_ports() else {
        return Vec::new();
    };
    let bt = super::bt_ports::bluetooth_ports();
    let mut list: Vec<PortInfo> = ports
        .into_iter()
        .map(|p| {
            let (kind, description) = match &p.port_type {
                SerialPortType::UsbPort(usb) => (
                    "usb",
                    [usb.manufacturer.clone(), usb.product.clone()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                SerialPortType::BluetoothPort => ("bluetooth", String::new()),
                SerialPortType::PciPort => ("pci", String::new()),
                SerialPortType::Unknown => ("unknown", String::new()),
            };
            let known = bt
                .iter()
                .find(|b| b.port.eq_ignore_ascii_case(&p.port_name));
            let kind = match known {
                Some(b) if b.incoming => "bluetooth_in",
                Some(_) => "bluetooth",
                None => kind,
            };
            PortInfo {
                name: p.port_name,
                kind: kind.into(),
                description: known.and_then(|b| b.device.clone()).unwrap_or(description),
            }
        })
        .collect();
    list.sort_by_key(|p| match p.kind.as_str() {
        "bluetooth" => 0,
        "usb" => 1,
        "bluetooth_in" => 3,
        _ => 2,
    });
    list
}

/// Opens `name` once and finds the speed an ELM327 answers at on that same
/// handle. Opening a Bluetooth COM port makes Windows connect to the adapter
/// (several seconds), and some clones refuse a second connection right after
/// the first one is closed, so the port is never opened twice to probe.
/// Returns the open port and the speed found (`None`: no quick answer).
pub fn open_auto(name: &str, rates: &[u32]) -> Result<(SerialTransport, Option<u32>)> {
    let first = rates.first().copied().unwrap_or(38_400);
    let mut t = SerialTransport::open(name, first)?;
    let found = probe_baud_rate(t.port.as_mut(), rates);
    let rate = found.unwrap_or(first);
    if t.port.baud_rate().ok() != Some(rate) {
        t.port
            .set_baud_rate(rate)
            .map_err(|e| ObdError::Connection(format!("{name}: {e}")))?;
    }
    t.label = format!("{name} @ {rate}");
    Ok((t, found))
}

/// Quickly finds the speed an ELM327 answers at: sends two harmless DEL
/// characters plus CR (never repeats a previous command) and waits briefly for
/// the `>` prompt. Much faster than a full `ATZ` per speed.
/// Technique from python-OBD / pyOBD (GPL-2.0-or-later).
fn probe_baud_rate(port: &mut dyn SerialPort, rates: &[u32]) -> Option<u32> {
    for &rate in rates {
        if port.set_baud_rate(rate).is_err() {
            continue;
        }
        let _ = port.clear(serialport::ClearBuffer::All);
        if let Err(e) = port.write_all(b"\x7F\x7F\r") {
            if !super::nothing_yet(e.kind()) {
                return None;
            }
            continue;
        }
        let _ = port.flush();
        let deadline = std::time::Instant::now() + Duration::from_millis(400);
        let mut got = Vec::new();
        let mut buf = [0u8; 256];
        while std::time::Instant::now() < deadline {
            match port.read(&mut buf) {
                Ok(n) if n > 0 => {
                    got.extend_from_slice(&buf[..n]);
                    if got.contains(&b'>') {
                        return Some(rate);
                    }
                }
                Ok(_) => {}
                Err(e) if super::nothing_yet(e.kind()) => {}
                Err(_) => return None,
            }
        }
        if String::from_utf8_lossy(&got)
            .to_ascii_uppercase()
            .contains("ELM")
        {
            return Some(rate);
        }
    }
    None
}

/// The port is a Bluetooth classic one: its speed setting does not matter
/// (the link is radio, not a wire), so trying other speeds is pointless.
pub fn is_bluetooth(name: &str) -> bool {
    list_ports()
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case(name) && p.kind.starts_with("bluetooth"))
}

/// Why a port could not be opened, as a code the interface explains:
/// `port_missing` (unplugged, or the pairing was removed), `port_busy`
/// (another program has it open) or `bt_unreachable` (a Bluetooth adapter
/// that is off, out of range or in a car with the ignition off).
/// `None`: no better explanation than the system message.
pub fn open_problem(name: &str, err: &serialport::Error) -> Option<&'static str> {
    let port = list_ports()
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(name));
    classify_open_error(port.as_ref().map(|p| p.kind.as_str()), &err.kind)
}

fn classify_open_error(kind: Option<&str>, err: &serialport::ErrorKind) -> Option<&'static str> {
    match (kind, err) {
        (None, _) => Some("port_missing"),
        // The port exists, so "not found / access denied" means it is in use.
        (Some(_), serialport::ErrorKind::NoDevice) => Some("port_busy"),
        (Some(k), _) if k.starts_with("bluetooth") => Some("bt_unreachable"),
        _ => None,
    }
}

/// What identifies a USB adapter whatever COM number Windows gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbIdentity {
    pub vid: u16,
    pub pid: u16,
    /// Missing on many cheap clones (CH340 chips have none).
    pub serial_number: Option<String>,
}

fn usb_ports() -> Vec<(String, UsbIdentity)> {
    serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| match p.port_type {
            SerialPortType::UsbPort(u) => Some((
                p.port_name,
                UsbIdentity {
                    vid: u.vid,
                    pid: u.pid,
                    serial_number: u.serial_number.filter(|s| !s.trim().is_empty()),
                },
            )),
            _ => None,
        })
        .collect()
}

/// The USB identity of `port`, if it is a USB adapter plugged in now.
pub fn usb_identity(port: &str) -> Option<UsbIdentity> {
    usb_ports()
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(port))
        .map(|(_, id)| id)
}

/// The port where the same identifiable USB adapter is now.
pub fn find_usb_port(id: &UsbIdentity) -> Option<String> {
    pick_usb_port(id, &usb_ports())
}

/// A chip model or a duplicated serial number cannot identify an adapter.
fn pick_usb_port(id: &UsbIdentity, ports: &[(String, UsbIdentity)]) -> Option<String> {
    id.serial_number.as_ref()?;
    unique_port(ports.iter().filter(|(_, p)| p == id).map(|(name, _)| name))
}

/// Stable OS identity for a reconnect, independent of the COM number.
pub enum SerialIdentity {
    Usb(UsbIdentity),
    Bluetooth(String),
}

struct PresentPort {
    name: String,
    is_usb: bool,
}

fn present_ports() -> Option<Vec<PresentPort>> {
    serialport::available_ports().ok().map(|ports| {
        ports
            .into_iter()
            .map(|p| PresentPort {
                name: p.port_name,
                is_usb: matches!(p.port_type, serialport::SerialPortType::UsbPort(_)),
            })
            .collect()
    })
}

fn is_present_non_usb(port: &str, present: &[PresentPort]) -> bool {
    let mut matched = false;
    for p in present.iter().filter(|p| p.name.eq_ignore_ascii_case(port)) {
        if p.is_usb {
            return false;
        }
        matched = true;
    }
    matched
}

/// Returns the single Bluetooth address bound to outgoing `port`, or `None` if
/// the COM port has no outgoing Bluetooth entry, an entry without an address,
/// or conflicting addresses registered on the same COM name.
fn unique_bluetooth_address_for_port(
    port: &str,
    bt_ports: &[super::bt_ports::BtPort],
) -> Option<String> {
    let mut found: Option<String> = None;
    for entry in bt_ports
        .iter()
        .filter(|p| !p.incoming && p.port.eq_ignore_ascii_case(port))
    {
        let addr = entry.address.as_ref()?;
        match &found {
            None => found = Some(addr.clone()),
            Some(prev) if prev.eq_ignore_ascii_case(addr) => {}
            Some(_) => return None,
        }
    }
    found
}

fn bluetooth_identity_of(
    port: &str,
    bt_ports: &[super::bt_ports::BtPort],
    present: Option<&[PresentPort]>,
) -> Option<String> {
    let present = present?;
    if !is_present_non_usb(port, present) {
        return None;
    }
    let address = unique_bluetooth_address_for_port(port, bt_ports)?;
    let matched = pick_bluetooth_port(&address, bt_ports, Some(present))?;
    matched.eq_ignore_ascii_case(port).then_some(address)
}

fn resolve_serial_identity(
    port: &str,
    bluetooth: &[super::bt_ports::BtPort],
    usb: &[(String, UsbIdentity)],
    present: Option<&[PresentPort]>,
) -> Option<SerialIdentity> {
    let is_present_usb = present.is_some_and(|list| {
        list.iter()
            .any(|p| p.name.eq_ignore_ascii_case(port) && p.is_usb)
    });
    if !is_present_usb && bluetooth.iter().any(|p| p.port.eq_ignore_ascii_case(port)) {
        let address = bluetooth_identity_of(port, bluetooth, present)?;
        return Some(SerialIdentity::Bluetooth(address));
    }
    let (_, id) = usb
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(port))?;
    pick_usb_port(id, usb)?;
    Some(SerialIdentity::Usb(id.clone()))
}

impl SerialIdentity {
    pub fn of_port(port: &str) -> Option<Self> {
        let bluetooth = super::bt_ports::bluetooth_ports();
        let present = present_ports();
        let usb = usb_ports();
        resolve_serial_identity(port, &bluetooth, &usb, present.as_deref())
    }

    pub fn find_port(&self) -> Option<String> {
        match self {
            Self::Usb(id) => find_usb_port(id),
            Self::Bluetooth(address) => pick_bluetooth_port(
                address,
                &super::bt_ports::bluetooth_ports(),
                present_ports().as_deref(),
            ),
        }
    }
}

fn pick_bluetooth_port(
    address: &str,
    ports: &[super::bt_ports::BtPort],
    present: Option<&[PresentPort]>,
) -> Option<String> {
    let present = present?;
    let mut matched: Option<String> = None;
    for p in ports.iter().filter(|p| {
        !p.incoming
            && p.address
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(address))
            && is_present_non_usb(&p.port, present)
            && unique_bluetooth_address_for_port(&p.port, ports)
                .is_some_and(|a| a.eq_ignore_ascii_case(address))
    }) {
        match &matched {
            None => matched = Some(p.port.clone()),
            Some(prev) if prev.eq_ignore_ascii_case(&p.port) => {}
            Some(_) => return None,
        }
    }
    matched
}

fn unique_port<'a>(mut matches: impl Iterator<Item = &'a String>) -> Option<String> {
    let name = matches.next()?;
    matches.next().is_none().then(|| name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb(vid: u16, pid: u16, serial: Option<&str>) -> UsbIdentity {
        UsbIdentity {
            vid,
            pid,
            serial_number: serial.map(String::from),
        }
    }

    #[test]
    fn finds_the_adapter_on_its_new_com_port() {
        let ftdi = usb(0x0403, 0x6001, Some("A50285BI"));
        let ports = vec![
            ("COM3".to_string(), usb(0x0403, 0x6001, Some("OTHER"))),
            ("COM7".to_string(), ftdi.clone()),
        ];
        assert_eq!(pick_usb_port(&ftdi, &ports).as_deref(), Some("COM7"));
        assert_eq!(pick_usb_port(&ftdi, &ports[..1]), None);
    }

    #[test]
    fn an_interrupted_read_is_not_a_pulled_cable() {
        use std::io::{Error, ErrorKind};
        assert_eq!(
            read_result(Err(Error::from(ErrorKind::Interrupted))).unwrap(),
            0
        );
        assert_eq!(
            read_result(Err(Error::from(ErrorKind::TimedOut))).unwrap(),
            0
        );
        assert_eq!(read_result(Ok(3)).unwrap(), 3);
        // A port that went away is still a lost link.
        assert!(matches!(
            read_result(Err(Error::from(ErrorKind::BrokenPipe))),
            Err(ObdError::Io(_))
        ));
    }

    #[test]
    fn explains_why_a_port_did_not_open() {
        use serialport::ErrorKind as K;
        assert_eq!(
            classify_open_error(None, &K::NoDevice),
            Some("port_missing")
        );
        assert_eq!(
            classify_open_error(Some("usb"), &K::NoDevice),
            Some("port_busy")
        );
        let other = K::Io(std::io::ErrorKind::Other);
        assert_eq!(
            classify_open_error(Some("bluetooth"), &other),
            Some("bt_unreachable")
        );
        assert_eq!(classify_open_error(Some("usb"), &other), None);
    }

    #[test]
    fn a_single_clone_without_serial_number_cannot_be_identified() {
        let ch340 = usb(0x1A86, 0x7523, None);
        let one = vec![("COM5".to_string(), ch340.clone())];
        assert_eq!(pick_usb_port(&ch340, &one), None);
    }

    #[test]
    fn duplicate_usb_serial_numbers_cannot_be_identified() {
        let adapter = usb(0x0403, 0x6001, Some("SAME"));
        let two = vec![
            ("COM5".to_string(), adapter.clone()),
            ("COM6".to_string(), adapter.clone()),
        ];
        assert_eq!(pick_usb_port(&adapter, &two), None);
    }

    #[test]
    fn bluetooth_reconnect_follows_the_paired_address() {
        use crate::transport::bt_ports::BtPort;
        let paired = |port: &str, address: &str| BtPort {
            port: port.into(),
            incoming: false,
            address: Some(address.into()),
            device: Some("OBDII".into()),
        };
        let address = "001da568988b";
        let mut ports = vec![paired("COM5", "009988776655"), paired("COM9", address)];
        let present = vec![
            PresentPort {
                name: "COM5".into(),
                is_usb: false,
            },
            PresentPort {
                name: "COM9".into(),
                is_usb: false,
            },
            PresentPort {
                name: "COM10".into(),
                is_usb: false,
            },
        ];
        assert_eq!(
            pick_bluetooth_port(address, &ports, Some(&present)).as_deref(),
            Some("COM9")
        );
        ports.push(paired("COM10", address));
        assert_eq!(pick_bluetooth_port(address, &ports, Some(&present)), None);
    }

    #[test]
    fn ensure_timeout_skips_redundant_set_timeout_syscalls() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct StubPort {
            timeout: Duration,
            set_calls: Arc<AtomicUsize>,
        }
        impl Read for StubPort {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                Ok(0)
            }
        }
        impl Write for StubPort {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl SerialPort for StubPort {
            fn name(&self) -> Option<String> {
                None
            }
            fn baud_rate(&self) -> serialport::Result<u32> {
                Ok(38400)
            }
            fn data_bits(&self) -> serialport::Result<serialport::DataBits> {
                Ok(serialport::DataBits::Eight)
            }
            fn flow_control(&self) -> serialport::Result<serialport::FlowControl> {
                Ok(serialport::FlowControl::None)
            }
            fn parity(&self) -> serialport::Result<serialport::Parity> {
                Ok(serialport::Parity::None)
            }
            fn stop_bits(&self) -> serialport::Result<serialport::StopBits> {
                Ok(serialport::StopBits::One)
            }
            fn timeout(&self) -> Duration {
                self.timeout
            }
            fn set_baud_rate(&mut self, _: u32) -> serialport::Result<()> {
                Ok(())
            }
            fn set_data_bits(&mut self, _: serialport::DataBits) -> serialport::Result<()> {
                Ok(())
            }
            fn set_flow_control(&mut self, _: serialport::FlowControl) -> serialport::Result<()> {
                Ok(())
            }
            fn set_parity(&mut self, _: serialport::Parity) -> serialport::Result<()> {
                Ok(())
            }
            fn set_stop_bits(&mut self, _: serialport::StopBits) -> serialport::Result<()> {
                Ok(())
            }
            fn set_timeout(&mut self, timeout: Duration) -> serialport::Result<()> {
                self.timeout = timeout;
                self.set_calls.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
            fn write_request_to_send(&mut self, _: bool) -> serialport::Result<()> {
                Ok(())
            }
            fn write_data_terminal_ready(&mut self, _: bool) -> serialport::Result<()> {
                Ok(())
            }
            fn read_clear_to_send(&mut self) -> serialport::Result<bool> {
                Ok(false)
            }
            fn read_data_set_ready(&mut self) -> serialport::Result<bool> {
                Ok(false)
            }
            fn read_ring_indicator(&mut self) -> serialport::Result<bool> {
                Ok(false)
            }
            fn read_carrier_detect(&mut self) -> serialport::Result<bool> {
                Ok(false)
            }
            fn bytes_to_read(&self) -> serialport::Result<u32> {
                Ok(0)
            }
            fn bytes_to_write(&self) -> serialport::Result<u32> {
                Ok(0)
            }
            fn clear(&self, _: serialport::ClearBuffer) -> serialport::Result<()> {
                Ok(())
            }
            fn try_clone(&self) -> serialport::Result<Box<dyn SerialPort>> {
                Err(serialport::Error::new(
                    serialport::ErrorKind::NoDevice,
                    "stub",
                ))
            }
            fn set_break(&self) -> serialport::Result<()> {
                Ok(())
            }
            fn clear_break(&self) -> serialport::Result<()> {
                Ok(())
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let mut transport = SerialTransport {
            port: Box::new(StubPort {
                timeout: Duration::from_millis(50),
                set_calls: calls.clone(),
            }),
            label: "stub".into(),
            last_timeout: Some(Duration::from_millis(50)),
        };
        let mut buf = [0u8; 8];
        // Same timeout as initial: zero syscalls.
        transport.read(&mut buf, Duration::from_millis(50)).unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        // Changed timeout: one syscall, then repeated calls reuse it.
        transport
            .write_all_with_timeout(b"ATI\r", Duration::from_millis(200))
            .unwrap();
        transport
            .read(&mut buf, Duration::from_millis(200))
            .unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        // Zero timeout clamps to 1 ms and is cached as 1 ms.
        transport.read(&mut buf, Duration::ZERO).unwrap();
        transport.read(&mut buf, Duration::from_millis(1)).unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn m3_bluetooth_cross_checks_present_ports_and_rejects_ghost_incoming_or_ambiguous() {
        use super::super::bt_ports::BtPort;
        let bt = |port: &str, incoming: bool, addr: Option<&str>, dev: Option<&str>| BtPort {
            port: port.into(),
            incoming,
            address: addr.map(String::from),
            device: dev.map(String::from),
        };
        let non_usb = |name: &str| PresentPort {
            name: name.into(),
            is_usb: false,
        };
        let usb_present = |name: &str| PresentPort {
            name: name.into(),
            is_usb: true,
        };
        let addr_a = "001da568988b";
        let addr_b = "aabbccddeeff";
        let registry = vec![
            bt("COM3", false, Some(addr_a), Some("OBDII")), // ghost (not present)
            bt("COM7", false, Some(addr_a), Some("OBDII-New")), // present outgoing (renamed)
            bt("COM8", true, Some(addr_a), Some("OBDII-In")), // incoming: must never match
            bt("COM9", false, Some(addr_b), Some("Other")), // different adapter
        ];
        let present = vec![non_usb("COM7"), non_usb("COM8"), non_usb("COM9")];

        // Ghost COM3 ignored; single present outgoing COM7 matches in both of_port and find_port.
        assert_eq!(
            bluetooth_identity_of("COM3", &registry, Some(&present)),
            None
        );
        assert_eq!(
            bluetooth_identity_of("COM8", &registry, Some(&present)),
            None
        );
        assert_eq!(
            bluetooth_identity_of("COM7", &registry, Some(&present)).as_deref(),
            Some(addr_a)
        );
        assert_eq!(
            pick_bluetooth_port(addr_a, &registry, Some(&present)).as_deref(),
            Some("COM7")
        );

        // Two present outgoing ports for the same address -> ambiguous -> None.
        let both_present = vec![non_usb("COM3"), non_usb("COM7"), non_usb("COM9")];
        assert_eq!(
            bluetooth_identity_of("COM7", &registry, Some(&both_present)),
            None
        );
        assert_eq!(
            pick_bluetooth_port(addr_a, &registry, Some(&both_present)),
            None
        );

        // Enumeration unavailable -> None (never reconnects blindly).
        assert_eq!(bluetooth_identity_of("COM7", &registry, None), None);
        assert_eq!(pick_bluetooth_port(addr_a, &registry, None), None);

        // Only another adapter present -> never reconnects to addr_b.
        let only_b = vec![non_usb("COM9")];
        assert_eq!(pick_bluetooth_port(addr_a, &registry, Some(&only_b)), None);

        // Conflict COM -> Bluetooth address: two different Bluetooth addresses bound to same COM7
        // must be rejected in both directions (of_port and find_port).
        let conflict_registry = vec![
            bt("COM7", false, Some(addr_a), Some("Adapter-A")),
            bt("COM7", false, Some(addr_b), Some("Adapter-B")),
        ];
        let com7_bt = vec![non_usb("COM7")];
        assert_eq!(
            bluetooth_identity_of("COM7", &conflict_registry, Some(&com7_bt)),
            None
        );
        assert_eq!(
            pick_bluetooth_port(addr_a, &conflict_registry, Some(&com7_bt)),
            None
        );
        assert_eq!(
            pick_bluetooth_port(addr_b, &conflict_registry, Some(&com7_bt)),
            None
        );

        // Stale Bluetooth registry entry whose COM7 is currently owned by a USB adapter:
        // Bluetooth matching must refuse COM7, while resolve_serial_identity identifies the USB device.
        let com7_usb = vec![usb_present("COM7")];
        let usb_id = usb(0x0403, 0x6001, Some("FTDI1234"));
        let usb_list = vec![("COM7".to_string(), usb_id.clone())];
        assert_eq!(
            bluetooth_identity_of("COM7", &registry, Some(&com7_usb)),
            None
        );
        assert_eq!(
            pick_bluetooth_port(addr_a, &registry, Some(&com7_usb)),
            None
        );
        assert!(matches!(
            resolve_serial_identity("COM7", &registry, &usb_list, Some(&com7_usb)),
            Some(SerialIdentity::Usb(ref id)) if id == &usb_id
        ));
    }
}

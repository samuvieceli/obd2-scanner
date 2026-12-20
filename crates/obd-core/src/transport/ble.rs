//! Bluetooth Low Energy (BLE) adapters, common in models made for iPhone
//! (Vgate iCar Pro BLE, Veepeak BLE, OBDLink CX, many "V-LINK" clones).
//!
//! BLE has no serial port: the adapter exposes a GATT *service* with one
//! characteristic we write commands to and one that *notifies* answers.
//! Vendors use different UUIDs, so we pick them by their properties and
//! prefer the services known from popular adapters.
//!
//! btleplug is asynchronous; this transport owns a small Tokio runtime and
//! exposes the same blocking [`Transport`] interface as every other backend.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError, TrySendError};
use std::time::{Duration, Instant};

use btleplug::api::bleuuid::uuid_from_u16;
use btleplug::api::{
    Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::runtime::Runtime;

use super::Transport;
use crate::{ObdError, Result};

const NOTIFICATION_LIMIT: usize = 256;
const NOTIFICATION_BYTES: usize = 512;

/// Services used by popular ELM327 BLE adapters, most common first.
const KNOWN_SERVICES: [u16; 3] = [0xFFF0, 0xFFE0, 0x18F0];
/// Serial-like services with long ids, also seen on OBD adapters: Vgate
/// vLinker, Nordic UART and Microchip/ISSC transparent UART.
const KNOWN_LONG_SERVICES: [u128; 3] = [
    0xE7810A71_73AE_499D_8C15_FAA9AEF0C3F2,
    0x6E400001_B5A3_F393_E0A9_E50E24DCCA9E,
    0x49535343_FE7D_4AE5_8FA9_9FAFD205E455,
];
/// Standard services that never carry adapter data.
const IGNORED_SERVICES: [u16; 4] = [0x1800, 0x1801, 0x180A, 0x180F];
/// Firmware update services (Nordic DFU, Nordic legacy DFU, TI OAD, Dialog
/// SUOTA, Silicon Labs OTA, Cypress/Infineon bootloader, Zephyr MCUmgr SMP):
/// they also have write and notify characteristics, and writing OBD
/// commands there must never happen.
const FIRMWARE_UPDATE_SERVICES: [u128; 7] = [
    0x0000FE59_0000_1000_8000_00805F9B34FB,
    0x00001530_1212_EFDE_1523_785FEABCD123,
    0xF000FFC0_0451_4000_B000_000000000000,
    0x0000FEF5_0000_1000_8000_00805F9B34FB,
    0x1D14D6EE_FD63_4FA1_BFA4_8F47B42119F0,
    0x00060000_F8CE_11E4_ABF4_0002A5D5C51B,
    0x8D53DC1D_1DB7_4CD3_868B_8A527460AA84,
];
/// Conservative write size: fits the default BLE MTU (23 bytes − 3).
const CHUNK: usize = 20;

/// A BLE device found by [`scan`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BleDevice {
    /// Platform identifier (Bluetooth address on Windows).
    pub id: String,
    pub name: String,
    /// Signal strength in dBm, when known.
    pub rssi: Option<i16>,
    /// The name looks like an OBD adapter.
    pub likely_obd: bool,
}

fn err(e: impl std::fmt::Display) -> ObdError {
    ObdError::Connection(format!("Bluetooth LE: {e}"))
}

fn runtime() -> Result<Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(err)
}

/// The computer's Bluetooth radio. Failing here means Bluetooth is off or
/// missing (`ble_unavailable`), not that the OBD adapter is far away.
async fn first_adapter() -> Result<Adapter> {
    let unavailable = |e: &dyn std::fmt::Display| ObdError::Port("ble_unavailable", e.to_string());
    let manager = Manager::new().await.map_err(|e| unavailable(&e))?;
    manager
        .adapters()
        .await
        .map_err(|e| unavailable(&e))?
        .into_iter()
        .next()
        .ok_or_else(|| unavailable(&"no Bluetooth adapter found on this computer"))
}

fn looks_like_obd(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    [
        "OBD",
        "ELM",
        "VLINK",
        "V-LINK",
        "VGATE",
        "ICAR",
        "VEEPEAK",
        "KONNWEI",
        "CARISTA",
        "IOS-VLINK",
    ]
    .iter()
    .any(|k| n.contains(k))
}

async fn describe(p: &Peripheral) -> Option<BleDevice> {
    let props = p.properties().await.ok().flatten()?;
    let name = props.local_name.unwrap_or_default();
    Some(BleDevice {
        id: p.id().to_string(),
        likely_obd: looks_like_obd(&name),
        name,
        rssi: props.rssi,
    })
}

/// Scans for nearby BLE devices for `duration`. Likely OBD adapters first.
pub fn scan(duration: Duration) -> Result<Vec<BleDevice>> {
    runtime()?.block_on(async {
        let adapter = first_adapter().await?;
        adapter
            .start_scan(ScanFilter::default())
            .await
            .map_err(err)?;
        tokio::time::sleep(duration).await;
        let _ = adapter.stop_scan().await;
        let mut out = Vec::new();
        for p in adapter.peripherals().await.map_err(err)? {
            if let Some(d) = describe(&p).await {
                out.push(d);
            }
        }
        out.sort_by(|a, b| {
            (b.likely_obd, !b.name.is_empty(), b.rssi.unwrap_or(-127)).cmp(&(
                a.likely_obd,
                !a.name.is_empty(),
                a.rssi.unwrap_or(-127),
            ))
        });
        Ok(out)
    })
}

/// Chooses the (write, notify) characteristic pair of an adapter.
pub fn pick_characteristics(chars: &[Characteristic]) -> Option<(Characteristic, Characteristic)> {
    let ignored: Vec<u128> = IGNORED_SERVICES
        .iter()
        .map(|&u| uuid_from_u16(u).as_u128())
        .chain(FIRMWARE_UPDATE_SERVICES)
        .collect();
    let usable: Vec<&Characteristic> = chars
        .iter()
        .filter(|c| !ignored.contains(&c.service_uuid.as_u128()))
        .collect();
    let can_write = |c: &Characteristic| {
        c.properties
            .intersects(CharPropFlags::WRITE | CharPropFlags::WRITE_WITHOUT_RESPONSE)
    };
    let can_notify = |c: &Characteristic| {
        c.properties
            .intersects(CharPropFlags::NOTIFY | CharPropFlags::INDICATE)
    };
    // Services in preference order: known ones, then any other.
    let mut services: Vec<_> = KNOWN_SERVICES
        .iter()
        .map(|&u| uuid_from_u16(u))
        .chain(
            KNOWN_LONG_SERVICES
                .iter()
                .map(|&u| uuid::Uuid::from_u128(u)),
        )
        .collect();
    for c in &usable {
        if !services.contains(&c.service_uuid) {
            services.push(c.service_uuid);
        }
    }
    services.into_iter().find_map(|svc| {
        let in_svc = || {
            usable
                .iter()
                .copied()
                .filter(move |c| c.service_uuid == svc)
        };
        let n = in_svc().find(|c| can_notify(c))?;
        // FFF0 adapters answer on FFF1 and listen on FFF2; some clones mark
        // FFF1 writable too, but commands written there are ignored. Prefer
        // a writable characteristic other than the one that answers; use the
        // same one only when it is the only choice (FFE0/FFE1 adapters).
        let w = in_svc()
            .find(|c| can_write(c) && c.uuid != n.uuid)
            .or_else(|| in_svc().find(|c| can_write(c)))?;
        Some((w.clone(), n.clone()))
    })
}

pub struct BleTransport {
    rt: Option<Runtime>,
    peripheral: Peripheral,
    write_char: Characteristic,
    write_type: WriteType,
    rx: Receiver<Vec<u8>>,
    overflow: Arc<AtomicBool>,
    pending: Vec<u8>,
    label: String,
}

impl BleTransport {
    /// Connects to the device with this `id` (from [`scan`]).
    pub fn open(id: &str, name: &str) -> Result<Self> {
        Self::open_with_timeout(id, name, Duration::from_secs(15), None)
    }

    pub fn open_with_timeout(
        id: &str,
        name: &str,
        timeout: Duration,
        cancelled: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<Self> {
        let rt = runtime()?;
        let (peripheral, write_char, notify_char, stream) = rt.block_on(async {
            let mut scanning_adapter: Option<Adapter> = None;
            let result = {
                let opening = async {
                    let adapter = first_adapter().await?;
                    adapter
                        .start_scan(ScanFilter::default())
                        .await
                        .map_err(err)?;
                    scanning_adapter = Some(adapter);
                    // The device must be seen by this adapter instance before connecting.
                    let deadline = Instant::now() + Duration::from_secs(8);
                    let peripheral = loop {
                        let found = scanning_adapter
                            .as_ref()
                            .expect("scanning adapter set")
                            .peripherals()
                            .await
                            .map_err(err)?
                            .into_iter()
                            .find(|p| p.id().to_string() == id);
                        if let Some(p) = found {
                            break p;
                        }
                        if Instant::now() > deadline {
                            return Err(err(format!(
                                "device \"{name}\" not found; is it powered and nearby?"
                            )));
                        }
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    };
                    if let Some(adapter) = scanning_adapter.take() {
                        let _ = adapter.stop_scan().await;
                    }
                    peripheral.connect().await.map_err(err)?;
                    peripheral.discover_services().await.map_err(err)?;
                    let chars: Vec<Characteristic> =
                        peripheral.characteristics().into_iter().collect();
                    let (w, n) = pick_characteristics(&chars).ok_or_else(|| {
                        err(
                            "this device does not look like an OBD adapter (no serial-like service)",
                        )
                    })?;
                    // Listen before subscribing: btleplug drops notifications that
                    // arrive while nobody holds a stream, so the first answer of a
                    // fast adapter could otherwise be lost.
                    let stream = peripheral.notifications().await.map_err(err)?;
                    peripheral.subscribe(&n).await.map_err(err)?;
                    Ok::<_, ObdError>((peripheral, w, n, stream))
                };
                let mut opening = std::pin::pin!(opening);
                let deadline = Instant::now().checked_add(timeout).ok_or(ObdError::Timeout)?;
                loop {
                    if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
                    {
                        break Err(ObdError::NotConnected);
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break Err(err("adapter connection timed out"));
                    }
                    match tokio::time::timeout(
                        remaining.min(Duration::from_millis(100)),
                        &mut opening,
                    )
                    .await
                    {
                        Ok(result) => break result,
                        Err(_) => continue,
                    }
                }
            };
            if let Some(adapter) = scanning_adapter.take() {
                let _ = adapter.stop_scan().await;
            }
            result
        })?;

        let (tx, rx) = mpsc::sync_channel(NOTIFICATION_LIMIT);
        let overflow = Arc::new(AtomicBool::new(false));
        let notify_overflow = overflow.clone();
        let notify_uuid = notify_char.uuid;
        rt.spawn(async move {
            let mut stream = stream;
            while let Some(n) = stream.next().await {
                if n.uuid != notify_uuid {
                    continue;
                }
                if n.value.len() > NOTIFICATION_BYTES {
                    notify_overflow.store(true, Ordering::Release);
                    continue;
                }
                match tx.try_send(n.value) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => notify_overflow.store(true, Ordering::Release),
                    Err(TrySendError::Disconnected(_)) => break,
                }
            }
        });
        let write_type = if write_char
            .properties
            .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
        {
            WriteType::WithoutResponse
        } else {
            WriteType::WithResponse
        };
        Ok(Self {
            rt: Some(rt),
            peripheral,
            write_char,
            write_type,
            rx,
            overflow,
            pending: Vec::new(),
            label: format!("BLE {}", if name.is_empty() { id } else { name }),
        })
    }
}

impl Transport for BleTransport {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.write_all_with_timeout(data, Duration::from_secs(2))
    }

    fn write_all_with_timeout(&mut self, data: &[u8], timeout: Duration) -> Result<()> {
        let Some(rt) = self.rt.as_ref() else {
            return Err(err("adapter transport closed"));
        };
        rt.block_on(async {
            tokio::time::timeout(timeout, async {
                for chunk in data.chunks(CHUNK) {
                    if let Err(e) = self
                        .peripheral
                        .write(&self.write_char, chunk, self.write_type)
                        .await
                    {
                        if self.write_type != WriteType::WithoutResponse
                            || !self.write_char.properties.contains(CharPropFlags::WRITE)
                        {
                            return Err(err(e));
                        }
                        self.write_type = WriteType::WithResponse;
                        self.peripheral
                            .write(&self.write_char, chunk, self.write_type)
                            .await
                            .map_err(err)?;
                    }
                }
                Ok(())
            })
            .await
            .map_err(|_| err("adapter write timed out"))?
        })
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
        if self.overflow.load(Ordering::Acquire) {
            return Err(err("adapter notification queue overflowed"));
        }
        if buf.is_empty() {
            return Ok(0);
        }
        if self.pending.is_empty() {
            match self.rx.recv_timeout(timeout) {
                Ok(v) => self.pending = v,
                Err(RecvTimeoutError::Timeout) => return Ok(0),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(err("the adapter disconnected"));
                }
            }
        }
        if self.overflow.load(Ordering::Acquire) {
            return Err(err("adapter notification queue overflowed"));
        }
        let n = self.pending.len().min(buf.len());
        buf[..n].copy_from_slice(&self.pending[..n]);
        self.pending.drain(..n);
        Ok(n)
    }

    /// Drops the answers already received, without waiting for more.
    fn clear_input(&mut self) -> Result<()> {
        self.pending.clear();
        self.overflow.store(false, Ordering::Release);
        for _ in 0..=NOTIFICATION_LIMIT {
            match self.rx.try_recv() {
                Ok(_) => {}
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err(err("the adapter disconnected")),
            }
        }
        Err(err("too much pending adapter data"))
    }

    fn describe(&self) -> String {
        self.label.clone()
    }
}

/// Runs `cleanup` on `rt` and drops `rt` safely, spawning a helper OS thread
/// when called from inside an active Tokio runtime so neither `block_on` nor
/// `Runtime::drop` can panic.
fn shutdown_runtime(rt: Runtime, cleanup: impl FnOnce(&Runtime) + Send + 'static) {
    let run = move || {
        cleanup(&rt);
        drop(rt);
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        let _ = std::thread::Builder::new()
            .name("ble-drop".into())
            .spawn(run);
    } else {
        run();
    }
}

impl Drop for BleTransport {
    fn drop(&mut self) {
        let Some(rt) = self.rt.take() else {
            return;
        };
        let peripheral = self.peripheral.clone();
        shutdown_runtime(rt, move |rt| {
            let _ = rt.block_on(async {
                tokio::time::timeout(Duration::from_millis(250), peripheral.disconnect()).await
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn ch(service: u16, uuid: u16, props: CharPropFlags) -> Characteristic {
        Characteristic {
            uuid: uuid_from_u16(uuid),
            service_uuid: uuid_from_u16(service),
            properties: props,
            descriptors: BTreeSet::new(),
        }
    }

    #[test]
    fn picks_fff0_pair_and_skips_standard_services() {
        let chars = vec![
            ch(0x180A, 0x2A29, CharPropFlags::READ),
            ch(0x1801, 0x2A05, CharPropFlags::INDICATE),
            ch(0xFFF0, 0xFFF1, CharPropFlags::NOTIFY),
            ch(0xFFF0, 0xFFF2, CharPropFlags::WRITE),
        ];
        let (w, n) = pick_characteristics(&chars).unwrap();
        assert_eq!(w.uuid, uuid_from_u16(0xFFF2));
        assert_eq!(n.uuid, uuid_from_u16(0xFFF1));
    }

    #[test]
    fn writes_to_fff2_even_when_fff1_is_writable_too() {
        let chars = vec![
            ch(0xFFF0, 0xFFF1, CharPropFlags::NOTIFY | CharPropFlags::WRITE),
            ch(0xFFF0, 0xFFF2, CharPropFlags::WRITE_WITHOUT_RESPONSE),
        ];
        let (w, n) = pick_characteristics(&chars).unwrap();
        assert_eq!(w.uuid, uuid_from_u16(0xFFF2));
        assert_eq!(n.uuid, uuid_from_u16(0xFFF1));
    }

    #[test]
    fn never_picks_a_firmware_update_service() {
        let dfu = |uuid: u128, props| Characteristic {
            uuid: uuid::Uuid::from_u128(uuid),
            service_uuid: uuid::Uuid::from_u128(0x0000FE59_0000_1000_8000_00805F9B34FB),
            properties: props,
            descriptors: BTreeSet::new(),
        };
        let only_dfu = vec![dfu(
            0x8EC90001_F315_4F60_9FB8_838830DAEA50,
            CharPropFlags::WRITE | CharPropFlags::NOTIFY,
        )];
        assert!(pick_characteristics(&only_dfu).is_none());
        // Every listed update service, even with UART-like properties.
        for svc in FIRMWARE_UPDATE_SERVICES {
            let c = Characteristic {
                service_uuid: uuid::Uuid::from_u128(svc),
                ..dfu(
                    0xDA2E7828_FBCE_4E01_AE9E_261174997C48,
                    CharPropFlags::WRITE_WITHOUT_RESPONSE | CharPropFlags::NOTIFY,
                )
            };
            assert!(pick_characteristics(&[c]).is_none());
        }
    }

    #[test]
    fn finds_the_vlinker_service() {
        let svc = 0xE7810A71_73AE_499D_8C15_FAA9AEF0C3F2;
        let c = Characteristic {
            uuid: uuid::Uuid::from_u128(0xBEF8D6C9_9C21_4C9E_B632_BD58C1009F9F),
            service_uuid: uuid::Uuid::from_u128(svc),
            properties: CharPropFlags::WRITE | CharPropFlags::NOTIFY,
            descriptors: BTreeSet::new(),
        };
        let other = ch(0xABCD, 0x1234, CharPropFlags::WRITE | CharPropFlags::NOTIFY);
        let (w, _) = pick_characteristics(&[other, c.clone()]).unwrap();
        assert_eq!(w.uuid, c.uuid);
    }

    #[test]
    fn single_characteristic_for_both_directions() {
        let chars = vec![ch(
            0xFFE0,
            0xFFE1,
            CharPropFlags::NOTIFY | CharPropFlags::WRITE_WITHOUT_RESPONSE,
        )];
        let (w, n) = pick_characteristics(&chars).unwrap();
        assert_eq!(w.uuid, n.uuid);
    }

    #[test]
    fn names() {
        assert!(looks_like_obd("IOS-Vlink"));
        assert!(looks_like_obd("OBDII"));
        assert!(!looks_like_obd("Galaxy Buds"));
    }

    #[test]
    fn shutdown_runtime_does_not_panic_inside_or_outside_tokio() {
        use std::sync::mpsc;

        // Outside Tokio runtime.
        let rt_out = runtime().unwrap();
        let (tx, rx) = mpsc::channel();
        shutdown_runtime(rt_out, move |rt| {
            rt.block_on(async {});
            let _ = tx.send(true);
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)), Ok(true));

        // Inside an active Tokio runtime: must offload to a separate thread without panicking.
        let outer = runtime().unwrap();
        let (tx2, rx2) = mpsc::channel();
        outer.block_on(async move {
            let inner = runtime().unwrap();
            shutdown_runtime(inner, move |rt| {
                rt.block_on(async {});
                let _ = tx2.send(true);
            });
        });
        assert_eq!(rx2.recv_timeout(Duration::from_secs(2)), Ok(true));
    }
}

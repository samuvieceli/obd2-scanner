//! Vehicle identification: Mode 09 items, VIN and the engine unit.

use super::*;

fn is_fatal_identity_error(err: &ObdError) -> bool {
    matches!(
        err,
        ObdError::AdapterReset
            | ObdError::NotConnected
            | ObdError::Io(_)
            | ObdError::Connection(_)
            | ObdError::Port(..)
    )
}

impl Elm327 {
    /// Mode 09 items that the vehicle reports. String items use the same
    /// transport decoding as vehicle identity. Other items retain their bytes.
    pub fn read_vehicle_items(&mut self) -> Result<Vec<(u8, String)>> {
        let ids = self.diagnostic_ids(0x09, None)?;
        let mut out = Vec::new();
        for &id in ids.as_deref().unwrap_or(&[0x02, 0x04, 0x0A]) {
            let messages = match self.request(0x09, &[id]) {
                Ok(messages) => messages,
                Err(
                    ObdError::NoData | ObdError::NegativeResponse(_) | ObdError::UnknownCommand,
                ) => continue,
                Err(err) => return Err(err),
            };
            let value = if matches!(id, 0x02 | 0x04 | 0x0A) {
                assemble_mode09_string(&messages, self.info.is_can())
            } else {
                let records: Vec<_> = messages
                    .iter()
                    .filter_map(|m| m.get(2..))
                    .filter(|m| !m.is_empty())
                    .map(|record| {
                        record
                            .iter()
                            .map(|byte| format!("{byte:02X}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .collect();
                (!records.is_empty()).then(|| records.join(" / "))
            };
            if let Some(value) = value {
                out.push((id, value));
            }
        }
        Ok(out)
    }

    pub fn read_vin(&mut self) -> Option<String> {
        let can = self.info.is_can();
        let messages = self.request(0x09, &[0x02]).ok()?;
        if can {
            messages.iter().find_map(|message| {
                assemble_mode09_string(std::slice::from_ref(message), true)
                    .filter(|vin| crate::vin::valid_vehicle_vin(vin))
            })
        } else {
            assemble_mode09_string(&messages, false)
                .filter(|vin| crate::vin::valid_vehicle_vin(vin))
        }
    }

    /// VIN, calibration ID and ECU name (mode 09). Missing items stay `None`.
    pub fn read_vehicle_identity(&mut self) -> VehicleIdentity {
        self.try_read_vehicle_identity().unwrap_or_default()
    }

    /// Like [`Self::read_vehicle_identity`], propagating fatal link/reset errors
    /// instead of returning an empty identity.
    pub fn try_read_vehicle_identity(&mut self) -> Result<VehicleIdentity> {
        if self.link_lost {
            return Err(ObdError::NotConnected);
        }
        if self.info.is_can() && !self.live_headers_unsupported {
            match self.read_headed_identity() {
                Ok(identity) => {
                    let restored = self.restore_standard_headers();
                    if restored.is_ok()
                        && let Some(identity) = identity
                    {
                        if is_engine_sender(identity.ecu_address.unwrap_or(0))
                            || identity.ecu_name.as_deref().is_some_and(is_engine_name)
                        {
                            self.engine_sender = identity.ecu_address;
                        }
                        return Ok(identity);
                    }
                    if let Err(err) = restored
                        && (self.link_lost || is_fatal_identity_error(&err))
                    {
                        return Err(err);
                    }
                    if self.link_lost {
                        return Err(ObdError::NotConnected);
                    }
                }
                Err(err) => {
                    if !self.link_lost {
                        let _ = self.restore_standard_headers();
                    }
                    return Err(err);
                }
            }
        }
        let can = self.info.is_can();
        let read_vin = |me: &mut Self| -> Result<Option<String>> {
            if me.link_lost {
                return Err(ObdError::NotConnected);
            }
            match me.request(0x09, &[0x02]) {
                Ok(messages) => Ok(if can {
                    messages.iter().find_map(|message| {
                        assemble_mode09_string(std::slice::from_ref(message), true)
                            .filter(|vin| crate::vin::valid_vehicle_vin(vin))
                    })
                } else {
                    assemble_mode09_string(&messages, false)
                        .filter(|vin| crate::vin::valid_vehicle_vin(vin))
                }),
                Err(err) if is_fatal_identity_error(&err) || me.link_lost => Err(err),
                Err(_) => Ok(None),
            }
        };
        let read = |me: &mut Self, pid: u8| -> Result<Option<String>> {
            if me.link_lost {
                return Err(ObdError::NotConnected);
            }
            match me.request(0x09, &[pid]) {
                Ok(m) => Ok(assemble_mode09_string(&m, can)),
                Err(err) if is_fatal_identity_error(&err) || me.link_lost => Err(err),
                Err(_) => Ok(None),
            }
        };
        // First data byte of a mode 01 answer (`41 PID A`).
        let byte = |me: &mut Self, pid: u8| -> Result<Option<u8>> {
            if me.link_lost {
                return Err(ObdError::NotConnected);
            }
            match me.request(0x01, &[pid]) {
                Ok(msgs) => Ok(msgs.iter().find_map(|m| m.get(2).copied())),
                Err(err) if is_fatal_identity_error(&err) || me.link_lost => Err(err),
                Err(_) => Ok(None),
            }
        };
        let probe_locations = self.info.pid_support(0x13, "oxygen_sensor_locations") != Some(false);
        let vin = read_vin(self)?;
        let calibration_id = read(self, 0x04)?;
        let ecu_name = read(self, 0x0A)?;
        let obd_standard = byte(self, 0x1C)?;
        let fuel_type = byte(self, 0x51)?;
        let oxygen_sensor_locations = if probe_locations {
            byte(self, 0x13)?.map(oxygen_sensor_locations)
        } else {
            None
        };
        Ok(VehicleIdentity {
            vin,
            calibration_id,
            ecu_name,
            ecu_address: None,
            obd_standard,
            fuel_type,
            oxygen_sensor_locations,
        })
    }

    pub(super) fn read_headed_identity(&mut self) -> Result<Option<VehicleIdentity>> {
        let probe_locations = self.info.pid_support(0x13, "oxygen_sensor_locations") != Some(false);
        let mut read = |mode: u8, pid: u8| -> Result<Vec<(u32, Vec<u8>)>> {
            if self.link_lost {
                return Err(ObdError::NotConnected);
            }
            match self.live_can_messages(&format!("{mode:02X}{pid:02X}"), true) {
                Ok(Some(messages)) => Ok(messages
                    .into_iter()
                    .filter(|(_, data)| data.starts_with(&[mode + 0x40, pid]) && data.len() > 2)
                    .collect()),
                Ok(None) => Ok(Vec::new()),
                Err(err) if is_fatal_identity_error(&err) || self.link_lost => Err(err),
                Err(_) => Ok(Vec::new()),
            }
        };
        let names = read(9, 0x0A)?;
        let calibrations = read(9, 0x04)?;
        let vins = read(9, 0x02)?;
        let senders = names.iter().chain(&calibrations).chain(&vins);
        let Some(preferred) = senders
            .clone()
            .map(|(id, _)| *id)
            .find(|id| is_engine_sender(*id))
            .or_else(|| {
                names.iter().find_map(|(id, bytes)| {
                    let name = assemble_mode09_string(std::slice::from_ref(bytes), true)?;
                    is_engine_name(&name).then_some(*id)
                })
            })
            .or_else(|| senders.map(|(id, _)| *id).min())
        else {
            return Ok(None);
        };
        let vin_for = |candidate| {
            vins.iter()
                .filter(|(id, _)| *id == candidate)
                .find_map(|(_, bytes)| {
                    assemble_mode09_string(std::slice::from_ref(bytes), true)
                        .filter(|vin| crate::vin::valid_vehicle_vin(vin))
                })
        };
        let sender = if vin_for(preferred).is_some() {
            preferred
        } else {
            vins.iter()
                .map(|(id, _)| *id)
                .find(|id| vin_for(*id).is_some())
                .unwrap_or(preferred)
        };
        let vin = vin_for(sender);
        let from_sender = |messages: Vec<(u32, Vec<u8>)>| {
            messages
                .into_iter()
                .filter(|(id, _)| *id == sender)
                .map(|(_, m)| m)
                .collect::<Vec<_>>()
        };
        let calibration_id = assemble_mode09_string(&from_sender(calibrations), true);
        let ecu_name = assemble_mode09_string(&from_sender(names), true);
        let mut byte = |pid| -> Result<Option<u8>> {
            match read(1, pid) {
                Ok(msgs) => Ok(from_sender(msgs).first().and_then(|m| m.get(2).copied())),
                Err(err) => Err(err),
            }
        };
        let obd_standard = byte(0x1C)?;
        let fuel_type = byte(0x51)?;
        let oxygen_sensor_locations = if probe_locations {
            byte(0x13)?.map(oxygen_sensor_locations)
        } else {
            None
        };
        Ok(Some(VehicleIdentity {
            vin,
            calibration_id,
            ecu_name,
            ecu_address: Some(sender),
            obd_standard,
            fuel_type,
            oxygen_sensor_locations,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Transport;
    use crate::transport::scripted::ScriptedTransport;
    use std::sync::Mutex;

    struct RecordingTransport {
        inner: ScriptedTransport,
        sent: Arc<Mutex<Vec<String>>>,
    }

    impl Transport for RecordingTransport {
        fn write_all(&mut self, data: &[u8]) -> Result<()> {
            self.sent
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(data).trim().to_string());
            self.inner.write_all(data)
        }
        fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
            self.inner.read(buf, timeout)
        }
        fn describe(&self) -> String {
            "recording".into()
        }
    }

    #[test]
    fn read_vehicle_identity_stops_immediately_on_adapter_reset_and_link_lost() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("090A", "LV RESET\r>")
            .expect("ATH0", "OK\r>");
        let mut elm = Elm327::new(
            Box::new(RecordingTransport {
                inner: t,
                sent: sent.clone(),
            }),
            ElmConfig {
                command_timeout_ms: 100,
                ..Default::default()
            },
        );
        elm.info.protocol_number = "6".into();

        let id = elm.read_vehicle_identity();
        assert!(id.vin.is_none());
        let cmds = sent.lock().unwrap().clone();
        assert_eq!(cmds, vec!["ATH1", "090A", "ATH0"]);

        // Already link_lost: must send zero commands.
        let sent2 = Arc::new(Mutex::new(Vec::new()));
        let mut elm2 = Elm327::new(
            Box::new(RecordingTransport {
                inner: ScriptedTransport::new(),
                sent: sent2.clone(),
            }),
            ElmConfig::default(),
        );
        elm2.close();
        let id2 = elm2.read_vehicle_identity();
        assert!(id2.vin.is_none());
        assert!(sent2.lock().unwrap().is_empty());
    }

    #[test]
    fn read_vehicle_identity_stops_unheaded_fallback_on_fatal_error() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let t = ScriptedTransport::new().expect("0902", "LV RESET\r>");
        let mut elm = Elm327::new(
            Box::new(RecordingTransport {
                inner: t,
                sent: sent.clone(),
            }),
            ElmConfig {
                command_timeout_ms: 100,
                ..Default::default()
            },
        );
        // Non-CAN protocol exercises the unheaded path directly.
        elm.info.protocol_number = "3".into();
        let id = elm.read_vehicle_identity();
        assert!(id.vin.is_none());
        assert_eq!(sent.lock().unwrap().as_slice(), ["0902"]);
    }

    #[test]
    fn try_read_vehicle_identity_propagates_fatal_error_during_mode01_reads() {
        // Headed CAN path: Mode 09 succeeds, then Mode 01 PID 0x1C hits an adapter reboot.
        let sent = Arc::new(Mutex::new(Vec::new()));
        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("090A", "7E8 06 49 0A 01 45 43 4D\r>")
            .expect("0904", "NO DATA\r>")
            .expect("0902", "NO DATA\r>")
            .expect("011C", "STN2120 v5.6.5\r>")
            .expect("ATH0", "OK\r>");
        let mut elm = Elm327::new(
            Box::new(RecordingTransport {
                inner: t,
                sent: sent.clone(),
            }),
            ElmConfig {
                command_timeout_ms: 100,
                ..Default::default()
            },
        );
        elm.info.protocol_number = "6".into();
        assert!(matches!(
            elm.try_read_vehicle_identity(),
            Err(ObdError::AdapterReset)
        ));
        let cmds = sent.lock().unwrap().clone();
        assert_eq!(cmds, vec!["ATH1", "090A", "0904", "0902", "011C", "ATH0"]);

        // Unheaded path: Mode 09 returns NO DATA, then Mode 01 PID 0x1C hits OBDLink reboot.
        let sent2 = Arc::new(Mutex::new(Vec::new()));
        let t2 = ScriptedTransport::new()
            .expect("0902", "NO DATA\r>")
            .expect("0904", "NO DATA\r>")
            .expect("090A", "NO DATA\r>")
            .expect("011C", "OBDLink MX+\r>");
        let mut elm2 = Elm327::new(
            Box::new(RecordingTransport {
                inner: t2,
                sent: sent2.clone(),
            }),
            ElmConfig {
                command_timeout_ms: 100,
                ..Default::default()
            },
        );
        elm2.info.protocol_number = "3".into();
        assert!(matches!(
            elm2.try_read_vehicle_identity(),
            Err(ObdError::AdapterReset)
        ));
        assert_eq!(
            sent2.lock().unwrap().as_slice(),
            ["0902", "0904", "090A", "011C"]
        );

        // Control: normal headed CAN read succeeds and returns decoded identity fields.
        let t3 = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("090A", "7E8 06 49 0A 01 45 43 4D\r>")
            .expect("0904", "NO DATA\r>")
            .expect("0902", "NO DATA\r>")
            .expect("011C", "7E8 03 41 1C 06\r>")
            .expect("0151", "7E8 03 41 51 11\r>")
            .expect("ATH0", "OK\r>");
        let mut elm3 = Elm327::new(
            Box::new(t3),
            ElmConfig {
                command_timeout_ms: 100,
                ..Default::default()
            },
        );
        elm3.info.protocol_number = "6".into();
        let ok = elm3.try_read_vehicle_identity().unwrap();
        assert_eq!(ok.ecu_name.as_deref(), Some("ECM"));
        assert_eq!(ok.obd_standard, Some(0x06));
        assert_eq!(ok.fuel_type, Some(0x11));
    }
}

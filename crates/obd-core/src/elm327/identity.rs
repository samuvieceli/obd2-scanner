//! Vehicle identification: Mode 09 items, VIN and the engine unit.

use super::*;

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
        if self.info.is_can() && !self.live_headers_unsupported {
            let identity = self.read_headed_identity();
            if self.restore_standard_headers().is_ok()
                && let Some(identity) = identity
            {
                if is_engine_sender(identity.ecu_address.unwrap_or(0))
                    || identity.ecu_name.as_deref().is_some_and(is_engine_name)
                {
                    self.engine_sender = identity.ecu_address;
                }
                return identity;
            }
        }
        let can = self.info.is_can();
        let read = |me: &mut Self, pid: u8| -> Option<String> {
            me.request(0x09, &[pid])
                .ok()
                .and_then(|m| assemble_mode09_string(&m, can))
        };
        // First data byte of a mode 01 answer (`41 PID A`).
        let byte = |me: &mut Self, pid: u8| -> Option<u8> {
            let msgs = me.request(0x01, &[pid]).ok()?;
            msgs.iter().find_map(|m| m.get(2).copied())
        };
        let probe_locations = self.info.pid_support(0x13, "oxygen_sensor_locations") != Some(false);
        VehicleIdentity {
            vin: self.read_vin(),
            calibration_id: read(self, 0x04),
            ecu_name: read(self, 0x0A),
            ecu_address: None,
            obd_standard: byte(self, 0x1C),
            fuel_type: byte(self, 0x51),
            oxygen_sensor_locations: if probe_locations {
                byte(self, 0x13).map(oxygen_sensor_locations)
            } else {
                None
            },
        }
    }

    pub(super) fn read_headed_identity(&mut self) -> Option<VehicleIdentity> {
        let probe_locations = self.info.pid_support(0x13, "oxygen_sensor_locations") != Some(false);
        let mut read = |mode: u8, pid: u8| {
            self.live_can_messages(&format!("{mode:02X}{pid:02X}"), true)
                .ok()
                .flatten()
                .unwrap_or_default()
                .into_iter()
                .filter(|(_, data)| data.starts_with(&[mode + 0x40, pid]) && data.len() > 2)
                .collect::<Vec<_>>()
        };
        let names = read(9, 0x0A);
        let calibrations = read(9, 0x04);
        let vins = read(9, 0x02);
        let senders = names.iter().chain(&calibrations).chain(&vins);
        let preferred = senders
            .clone()
            .map(|(id, _)| *id)
            .find(|id| is_engine_sender(*id))
            .or_else(|| {
                names.iter().find_map(|(id, bytes)| {
                    let name = assemble_mode09_string(std::slice::from_ref(bytes), true)?;
                    is_engine_name(&name).then_some(*id)
                })
            })
            .or_else(|| senders.map(|(id, _)| *id).min())?;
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
        let mut byte = |pid| {
            from_sender(read(1, pid))
                .first()
                .and_then(|m| m.get(2).copied())
        };
        Some(VehicleIdentity {
            vin,
            calibration_id,
            ecu_name,
            ecu_address: Some(sender),
            obd_standard: byte(0x1C),
            fuel_type: byte(0x51),
            oxygen_sensor_locations: if probe_locations {
                byte(0x13).map(oxygen_sensor_locations)
            } else {
                None
            },
        })
    }
}

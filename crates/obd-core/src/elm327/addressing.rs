//! OBD requests, manufacturer addressing and the header format.

use super::*;

fn check_read_service(mode: u8) -> Result<()> {
    crate::safety::check_terminal_command(&format!("{mode:02X}"))
        .map_err(|blocked| ObdError::Refused(blocked.code()))
}

pub(super) fn validate_addressing(to: &Addressing) -> Result<()> {
    let header_hex = !to.header.is_empty() && to.header.bytes().all(|b| b.is_ascii_hexdigit());
    let header_ok =
        header_hex && crate::safety::check_terminal_command(&format!("ATSH{}", to.header)).is_ok();
    let receive_ok = to.receive.is_empty()
        || (matches!(to.receive.len(), 3 | 8) && to.receive.bytes().all(|b| b.is_ascii_hexdigit()));
    if header_ok && receive_ok {
        Ok(())
    } else {
        Err(ObdError::Refused("blocked_write"))
    }
}

impl Elm327 {
    /// Sends a read-only OBD request (`mode` + `data`) and returns the positive
    /// answers, one per responding ECU. Write/clear services are refused.
    pub fn request(&mut self, mode: u8, data: &[u8]) -> Result<Vec<Vec<u8>>> {
        check_read_service(mode)?;
        self.standard_addressing()?;
        self.request_as_set(mode, data)
    }

    /// [`Self::request`] with the addressing as it is now.
    pub(crate) fn request_as_set(&mut self, mode: u8, data: &[u8]) -> Result<Vec<Vec<u8>>> {
        check_read_service(mode)?;
        let mut cmd = format!("{mode:02X}");
        for b in data {
            cmd.push_str(&format!("{b:02X}"));
        }
        let messages = self.reply_messages(&cmd)?;
        // Mode 02 echoes the PID but the frame number is part of the answer.
        let echo_len = if mode == 0x02 { 1 } else { data.len() };
        filter_responses(messages, mode, &data[..echo_len.min(data.len())])
    }

    pub(super) fn restore_standard_headers(&mut self) -> Result<()> {
        if self.restore_headers {
            self.at_confirmed("ATH0")?;
            self.restore_headers = false;
        }
        Ok(())
    }

    /// Restore the temporary display format before releasing the adapter,
    /// even though shutdown cancelled pending OBD requests.
    pub fn finish_live_reading(&mut self) {
        if !(self.restore_headers || self.addressing.is_some() || !self.addressing_ready)
            || self.link_lost
        {
            return;
        }
        let cancellation = self.cancelled.take();
        let deadline = self.deadline.replace(
            Instant::now()
                .checked_add(Duration::from_millis(250))
                .unwrap_or_else(Instant::now),
        );
        // Header format first, then the address of a manufacturer request
        // (header, receive filter, flow control). Best effort within the
        // short deadline: a failure leaves the state marked for the next
        // request, which restores it before anything else.
        let _ = self.restore_addressing();
        self.deadline = deadline;
        self.cancelled = cancellation;
    }

    pub(super) fn reply_messages(&mut self, cmd: &str) -> Result<Vec<Vec<u8>>> {
        self.checked_reply_messages(cmd)
            .map(|(messages, _)| messages)
    }

    pub(super) fn checked_reply_messages(&mut self, cmd: &str) -> Result<(Vec<Vec<u8>>, bool)> {
        self.restore_standard_headers()?;
        let lines = self.command_with_retry(cmd)?;
        if self.info.is_can() && has_interleaved_frames(&lines) {
            self.log(
                LogDirection::Info,
                &format!("{cmd}: long answers from several units mixed, asking again with headers"),
            );
            self.at_required("ATH1")?;
            self.restore_headers = true;
            let headed = self.command_with_retry(cmd);
            self.restore_standard_headers()?;
            let mut incomplete = false;
            let messages = crate::response::checked_can_with_senders(&headed?, &mut incomplete);
            Ok((
                messages.into_iter().map(|(_, data)| data).collect(),
                incomplete,
            ))
        } else {
            Ok(crate::response::checked_messages(&lines))
        }
    }

    /// Manufacturer request (service 0x21 or 0x22 only: both only read) to
    /// one control unit. Returns the data after the service and identifier
    /// echo. CAN only.
    pub fn read_manufacturer(
        &mut self,
        to: &Addressing,
        service: u8,
        id: &[u8],
    ) -> Result<Vec<u8>> {
        if !matches!(service, 0x21 | 0x22) {
            return Err(ObdError::Refused("blocked_write"));
        }
        if !self.info.is_can() {
            return Err(ObdError::Refused("maker_needs_can"));
        }
        let msgs = if self.live_route.as_ref() == Some(to) {
            if let Err(error) = self.select_address(to) {
                if matches!(error, ObdError::UnknownCommand | ObdError::NoData) {
                    self.route_failed(&error);
                }
                return Err(error);
            }
            self.read_routed_manufacturer(to, service, id)?
        } else {
            self.select_address(to)?;
            let msgs = self.request_as_set(service, id)?;
            self.confirm_route(to);
            msgs
        };
        if msgs.is_empty() || msgs[0].len() <= 1 + id.len() {
            return Err(ObdError::NoData);
        }
        Ok(msgs[0][1 + id.len()..].to_vec())
    }

    pub(crate) fn select_address(&mut self, to: &Addressing) -> Result<()> {
        validate_addressing(to)?;
        if !self.addressing_ready || self.addressing.as_ref() != Some(to) {
            // From one unit straight to another when nothing else (flow
            // control) needs undoing: the broadcast in between only cost
            // two more commands per switch.
            let direct = self.addressing_ready
                && self
                    .addressing
                    .as_ref()
                    .is_some_and(|from| !from.flow_control);
            if !direct {
                self.standard_addressing()?;
            }
            // Recorded first and marked unfinished, so a failure below is
            // undone (back to broadcast) before the next request of any kind.
            self.addressing = Some(to.clone());
            self.addressing_ready = false;
            self.at_confirmed(&format!("ATSH{}", to.header))?;
            self.at_confirmed(&format!("ATCRA{}", to.receive))?;
            if to.flow_control {
                let full = if to.header.len() == 6 {
                    format!("18{}", to.header)
                } else {
                    to.header.clone()
                };
                self.at_required(&format!("ATFCSH{full}"))?;
                self.at_required("ATFCSD300000")?;
                self.at_required("ATFCSM1")?;
            }
            self.addressing_ready = true;
        }
        Ok(())
    }

    pub(crate) fn begin_headed_read(&mut self) -> Result<()> {
        self.standard_addressing()?;
        self.restore_headers = true;
        self.at_confirmed("ATH1")
    }

    /// Puts back the usual broadcast addressing after manufacturer requests
    /// (header 7DF or DB33F1, no receive filter, automatic flow control).
    /// Does nothing when it was never changed.
    pub fn standard_addressing(&mut self) -> Result<()> {
        match self.restore_addressing() {
            Err(ObdError::UnknownCommand | ObdError::NoData) => {
                // Some clones reject a filter command even when a reset can
                // restore the factory addressing. Keep the pending state until
                // the reset has answered.
                self.reconfigure()
            }
            result => result,
        }
    }

    pub(super) fn restore_addressing(&mut self) -> Result<()> {
        self.restore_standard_headers()?;
        // Forgotten only once every command went through: a failed restore
        // is tried again before the next request.
        if self.addressing.is_none() && self.addressing_ready {
            return Ok(());
        }
        let extended = self.addressing.as_ref().map_or_else(
            || matches!(self.info.known_protocol(), Some("7" | "9")),
            |previous| previous.header.len() >= 6,
        );
        let flow_control = self
            .addressing
            .as_ref()
            .is_none_or(|previous| previous.flow_control);
        self.addressing_ready = false;
        let header = if extended { "DB33F1" } else { "7DF" };
        self.at_confirmed(&format!("ATSH{header}"))?;
        self.at_confirmed("ATCRA")?;
        if flow_control {
            self.at_confirmed("ATFCSM0")?;
        }
        self.addressing = None;
        self.addressing_ready = true;
        Ok(())
    }

    /// AT command the adapter must accept (`?` means it does not know it).
    /// Note: does not require an explicit `"OK"` line (some clones omit it).
    pub(super) fn at_required(&mut self, cmd: &str) -> Result<()> {
        let lines = self.command(cmd)?;
        if !lines.is_empty() {
            check_errors(&lines)?;
        }
        if lines.iter().any(|l| l.trim() == "?") {
            return Err(ObdError::UnknownCommand);
        }
        Ok(())
    }

    pub(super) fn at_confirmed(&mut self, cmd: &str) -> Result<()> {
        let lines = self.command(cmd)?;
        check_errors(&lines)?;
        if lines.iter().any(|line| line.eq_ignore_ascii_case("OK")) {
            Ok(())
        } else {
            Err(ObdError::NoData)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::scripted::ScriptedTransport;

    #[test]
    fn request_allows_read_services_and_blocks_writes_and_clears() {
        let transport = ScriptedTransport::new().expect("010C", "41 0C 0F A0\r>");
        let mut elm = Elm327::new(Box::new(transport), ElmConfig::default());
        assert_eq!(
            elm.request(0x01, &[0x0C]).unwrap(),
            vec![vec![0x41, 0x0C, 0x0F, 0xA0]]
        );

        for (mode, expected_code) in [
            (0x04, "blocked_clear_codes"),
            (0x14, "blocked_clear_codes"),
            (0x2E, "blocked_write"),
            (0x31, "blocked_write"),
            (0x11, "blocked_write"),
            (0x27, "blocked_write"),
            (0x08, "blocked_write"),
        ] {
            let err = elm.request(mode, &[0x01]).unwrap_err();
            assert!(
                matches!(err, ObdError::Refused(code) if code == expected_code),
                "mode {mode:02X}: {err:?}"
            );
            let err = elm.request_as_set(mode, &[0x01]).unwrap_err();
            assert!(
                matches!(err, ObdError::Refused(code) if code == expected_code),
                "request_as_set mode {mode:02X}: {err:?}"
            );
        }
    }

    #[test]
    fn select_address_validates_diagnostic_header_and_receive_filter() {
        let transport = ScriptedTransport::new()
            .expect("ATSH7E0", "OK\r>")
            .expect("ATCRA7E8", "OK\r>");
        let mut elm = Elm327::new(Box::new(transport), ElmConfig::default());

        // Positive case: valid 11-bit diagnostic header and 3-digit hex receive filter.
        let valid = Addressing {
            header: "7E0".into(),
            receive: "7E8".into(),
            flow_control: false,
        };
        assert!(elm.select_address(&valid).is_ok());
        assert!(
            validate_addressing(&Addressing {
                header: "DA11F1".into(),
                receive: "18DAF111".into(),
                flow_control: false,
            })
            .is_ok()
        );
        assert!(
            validate_addressing(&Addressing {
                header: "7E0".into(),
                receive: String::new(),
                flow_control: false,
            })
            .is_ok()
        );

        // Negative cases: non-diagnostic header, injection characters, invalid receive filter.
        for bad in [
            Addressing {
                header: "123".into(),
                receive: "7E8".into(),
                flow_control: false,
            },
            Addressing {
                header: "7E0\rATZ".into(),
                receive: "7E8".into(),
                flow_control: false,
            },
            Addressing {
                header: "7E0 ".into(),
                receive: "7E8".into(),
                flow_control: false,
            },
            Addressing {
                header: "00AAF1".into(),
                receive: "18DAF110".into(),
                flow_control: false,
            },
            Addressing {
                header: "7E0".into(),
                receive: "7E8\rATZ".into(),
                flow_control: false,
            },
            Addressing {
                header: "7E0".into(),
                receive: "7E".into(),
                flow_control: false,
            },
            Addressing {
                header: "7E0".into(),
                receive: "ZZZZ".into(),
                flow_control: false,
            },
        ] {
            assert!(
                matches!(
                    elm.select_address(&bad),
                    Err(ObdError::Refused("blocked_write"))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn flow_control_setup_aborts_on_reset_banner_and_reconfigures_fully_next_request() {
        use crate::transport::Transport;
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

        let target = Addressing {
            header: "6A8".into(),
            receive: "688".into(),
            flow_control: true,
        };
        let sent = Arc::new(Mutex::new(Vec::new()));
        let t = ScriptedTransport::new()
            // 1st attempt: adapter reboots during ATFCSH -> must abort before ATFCSD/ATFCSM/22D402.
            .expect("ATSH6A8", "OK\r>")
            .expect("ATCRA688", "OK\r>")
            .expect("ATFCSH6A8", "STN2120 v5.6.5\r>")
            // 2nd attempt: full reconfiguration from scratch, then read succeeds.
            .expect("ATSH6A8", "OK\r>")
            .expect("ATCRA688", "OK\r>")
            .expect("ATFCSH6A8", "OK\r>")
            .expect("ATFCSD300000", "OK\r>")
            .expect("ATFCSM1", "OK\r>")
            .expect("22D402", "62 D4 02 12 34\r>");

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
            elm.read_manufacturer(&target, 0x22, &[0xD4, 0x02]),
            Err(ObdError::AdapterReset)
        ));
        assert_eq!(
            sent.lock().unwrap().as_slice(),
            ["ATSH6A8", "ATCRA688", "ATFCSH6A8"],
            "reset during ATFCSH must stop before ATFCSD, ATFCSM and the read command"
        );

        let data = elm.read_manufacturer(&target, 0x22, &[0xD4, 0x02]).unwrap();
        assert_eq!(data, vec![0x12, 0x34]);
        assert_eq!(
            sent.lock().unwrap().as_slice(),
            [
                "ATSH6A8",
                "ATCRA688",
                "ATFCSH6A8",
                "ATSH6A8",
                "ATCRA688",
                "ATFCSH6A8",
                "ATFCSD300000",
                "ATFCSM1",
                "22D402",
            ],
            "next request after reset must send the complete addressing and flow-control setup"
        );
    }
}

//! Live values: grouped PIDs, connection profile digit, single PIDs and battery.

use super::*;

/// Answers of a live request, one per CAN message: (sender id, data bytes).
type CanMessages = Vec<(u32, Vec<u8>)>;

impl Elm327 {
    /// Leaves headers on between live requests. Any ordinary OBD request
    /// restores the adapter's usual format first.
    pub(super) fn live_can_messages(
        &mut self,
        cmd: &str,
        retry: bool,
    ) -> Result<Option<CanMessages>> {
        self.live_can_messages_via(cmd, false, retry, None)
    }

    /// [`Self::live_can_messages`] through `route` (the engine route) instead
    /// of the broadcast address.
    pub(super) fn live_can_messages_via(
        &mut self,
        base_cmd: &str,
        mut digit: bool,
        mut retry: bool,
        route: Option<Addressing>,
    ) -> Result<Option<CanMessages>> {
        if !self.info.is_can() || self.live_headers_unsupported {
            return Ok(None);
        }
        let placed = match &route {
            Some(r) => self.addressing_ready && self.addressing.as_ref() == Some(r),
            None => self.addressing.is_none(),
        };
        if let Some(r) = route.as_ref().filter(|_| !placed) {
            match self.select_address(r) {
                Ok(()) => {}
                Err(error @ (ObdError::UnknownCommand | ObdError::NoData)) => {
                    self.route_failed(&error);
                    self.standard_addressing()?;
                    // Falling back to broadcast: never send the single-response
                    // digit `'1'` when multiple ECUs may answer.
                    digit = false;
                    retry = true;
                }
                Err(error) => return Err(error),
            }
        }
        if (route.is_none() && !placed) || !self.restore_headers {
            if route.is_none() {
                self.standard_addressing()?;
            }
            self.restore_headers = true;
            match self.at_confirmed("ATH1") {
                Ok(()) => {}
                Err(ObdError::UnknownCommand | ObdError::NoData) => {
                    self.restore_headers = false;
                    self.live_headers_unsupported = true;
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
        let with_digit;
        let cmd = if digit {
            with_digit = format!("{base_cmd}1");
            with_digit.as_str()
        } else {
            base_cmd
        };
        let lines = if retry {
            self.command_with_retry(cmd)?
        } else {
            self.command_once_checked(cmd)?
        };
        let mut messages = assemble_can_with_senders(&lines);
        let service = u8::from_str_radix(&base_cmd[..2], 16).unwrap_or_default();
        if messages.is_empty()
            && assemble_messages(&lines)
                .iter()
                .any(|m| m.first() == Some(&(service + 0x40)) || m.starts_with(&[0x7F, service]))
        {
            // Some clones return OK for ATH1 but still omit the headers.
            self.restore_standard_headers()?;
            self.live_headers_unsupported = true;
            return Ok(None);
        }
        // Prefer the usual engine address. Otherwise keep a deterministic
        // sender ordering, regardless of which reply arrived first.
        messages
            .sort_by_key(|(id, _)| (Some(*id) != self.engine_sender, !is_engine_sender(*id), *id));
        Ok(Some(messages))
    }

    /// Reads live PIDs (up to 6). With a connection profile, a group whose
    /// answer fits one CAN frame gets the response-count digit once it was
    /// seen answered by one unit; a failed digit answer is asked again
    /// without it, and repeated failures turn the profile off.
    /// With the engine route (see [`Self::set_live_route`]), the group is
    /// compared with the broadcast when the engine address gives partial or
    /// no data and the group does not yet have a confirmed route.
    pub fn read_live_pids(&mut self, pids: &[u8]) -> Result<Vec<(String, f64, Option<u32>)>> {
        self.digit_retried = false;
        if pids.is_empty() {
            return Err(ObdError::NoData);
        }
        let pids = &pids[..pids.len().min(6)];
        let result = if self.info.is_can() && self.routes_group(pids) {
            let routed = self.read_live_pids_inner(pids, true);
            self.check_routed_group(pids, routed)
        } else {
            self.read_live_pids_inner(pids, false)
        };
        self.route_now = false;
        result
    }

    pub(super) fn read_live_pids_inner(
        &mut self,
        pids: &[u8],
        routed: bool,
    ) -> Result<Vec<(String, f64, Option<u32>)>> {
        self.route_now = routed;
        let digit_allowed = self.optimization.response_count
            && self.info.is_can()
            && optimize::fits_single_frame(pids);
        if !digit_allowed {
            let result = self.read_live_once(pids, false);
            if self.optimization.short_groups && !self.optimization.response_count && pids.len() > 1
            {
                if result
                    .as_ref()
                    .is_ok_and(|got| optimize::count_read(pids, got) == pids.len())
                {
                    self.forgive_optimization_failure();
                } else if !self.link_lost() && short_group_failed(pids, &result) {
                    self.digit_strikes += 1;
                    if self.digit_strikes >= DIGIT_STRIKES {
                        self.disable_live_optimization();
                    }
                }
            }
            return result;
        }
        let Some(sender) = self.digit_checked.get(pids).copied() else {
            let got = self.read_live_once(pids, false)?;
            if self.last_live_senders == 1
                && let Some(Some(sender)) = optimize::complete_from(pids, &got)
            {
                self.mark_digit_checked(pids, sender);
            }
            return Ok(got);
        };
        let with_digit = self.read_live_once(pids, true);
        let refused = match &with_digit {
            Ok(got)
                if self.last_live_senders == 1
                    && optimize::complete_from(pids, got) == Some(Some(sender)) =>
            {
                self.forgive_optimization_failure();
                return with_digit;
            }
            Ok(_) => false,
            Err(ObdError::UnknownCommand) => true,
            Err(
                ObdError::NoData
                | ObdError::Timeout
                | ObdError::Parse(_)
                | ObdError::Bus(_)
                | ObdError::NegativeResponse(_),
            ) => false,
            Err(_) => return with_digit,
        };
        self.digit_retried = true;
        let plain = self.read_live_once(pids, false);
        if self.last_live_senders > 1 {
            self.disable_live_optimization();
            return plain;
        }
        let plain = plain?;
        if optimize::count_read(pids, &plain) == pids.len() {
            self.digit_strikes += 1;
            self.log(
                LogDirection::Info,
                "answer with the response-count digit failed, plain request worked",
            );
            if refused || self.digit_strikes >= DIGIT_STRIKES {
                self.disable_live_optimization();
            }
        }
        Ok(plain)
    }

    pub(crate) fn digit_retried(&self) -> bool {
        self.digit_retried
    }

    pub(super) fn forgive_optimization_failure(&mut self) {
        self.digit_good += 1;
        if self.digit_good >= DIGIT_FORGIVE {
            self.digit_good = 0;
            self.digit_strikes = 0;
        }
    }

    pub(super) fn disable_live_optimization(&mut self) {
        self.set_optimization(LinkOptimization::STANDARD);
        self.optimization_event = Some(optimize::reason::FALLBACK);
        self.log(
            LogDirection::Info,
            "connection profile turned off: back to standard mode",
        );
    }

    /// One live request, with or without the response-count digit.
    pub(crate) fn read_live_once(
        &mut self,
        pids: &[u8],
        digit: bool,
    ) -> Result<Vec<(String, f64, Option<u32>)>> {
        let cmd = pids.iter().fold(String::from("01"), |mut cmd, pid| {
            use std::fmt::Write as _;
            let _ = write!(cmd, "{pid:02X}");
            cmd
        });
        self.last_live_senders = 0;
        let route = self.route_now.then(|| self.live_route.clone()).flatten();
        let Some(messages) = self.live_can_messages_via(&cmd, digit, !digit, route)? else {
            let readings = if let [pid] = pids {
                self.read_pid_values(*pid)?
            } else {
                self.read_pids_multi(pids)?
            };
            return Ok(readings
                .into_iter()
                .map(|(key, value)| (key, value, None))
                .collect());
        };
        let mut senders: Vec<u32> = messages.iter().map(|(id, _)| *id).collect();
        senders.sort_unstable();
        senders.dedup();
        self.last_live_senders = senders.len();
        let mut negative = None;
        let mut has_positive = false;
        let mut decode_error = None;
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for (sender, message) in messages {
            if message.len() >= 3 && message[0] == 0x7F && message[1] == 0x01 {
                negative = Some(message[2]);
                continue;
            }
            if message.first() == Some(&0x41) {
                has_positive = true;
            }
            match Self::decode_live_group(&message, pids, &mut seen) {
                Ok(Some(readings)) => out.extend(
                    readings
                        .into_iter()
                        .map(|(key, value)| (key, value, Some(sender))),
                ),
                Ok(None) => {}
                Err(err) => {
                    decode_error.get_or_insert(err);
                }
            }
        }
        if out.is_empty() {
            Err(match negative {
                Some(code) if !has_positive => ObdError::NegativeResponse(code),
                _ => decode_error.unwrap_or(ObdError::NoData),
            })
        } else {
            Ok(out)
        }
    }

    pub(super) fn decode_live_group(
        message: &[u8],
        pids: &[u8],
        seen: &mut Vec<String>,
    ) -> Result<Option<Vec<(String, f64)>>> {
        if message.first() != Some(&0x41) {
            return Ok(None);
        }
        let mut readings = Vec::new();
        let mut rest = &message[1..];
        while let Some((&pid, data)) = rest.split_first() {
            if pid == 0 && data.iter().all(|byte| *byte == 0) {
                break;
            }
            let Some(first) = PIDS.iter().find(|d| d.pid == pid && pids.contains(&pid)) else {
                return Ok(None);
            };
            let Some((data, tail)) = data.split_at_checked(first.bytes) else {
                return Ok(None);
            };
            Self::append_pid_values(pid, data, &mut readings)?;
            rest = tail;
        }
        readings.retain(|(key, _)| {
            if seen.contains(key) {
                return false;
            }
            seen.push(key.clone());
            true
        });
        Ok(Some(readings))
    }

    /// Reads several mode 01 PIDs in one request (CAN allows up to 6).
    /// Returns `(key, value)` for every key of every PID answered; PIDs
    /// missing from the answer are simply absent.
    pub fn read_pids_multi(&mut self, pids: &[u8]) -> Result<Vec<(String, f64)>> {
        self.standard_addressing()?;
        let pids = &pids[..pids.len().min(6)];
        let mut cmd = String::from("01");
        for p in pids {
            cmd.push_str(&format!("{p:02X}"));
        }
        let mut negative = None;
        let mut has_positive = false;
        let mut decode_error = None;
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for message in self.reply_messages(&cmd)? {
            if message.len() >= 3 && message[0] == 0x7F && message[1] == 0x01 {
                negative = Some(message[2]);
                continue;
            }
            if message.first() == Some(&0x41) {
                has_positive = true;
            }
            match Self::decode_live_group(&message, pids, &mut seen) {
                Ok(Some(readings)) => out.extend(readings),
                Ok(None) => {}
                Err(err) => {
                    decode_error.get_or_insert(err);
                }
            }
        }
        if out.is_empty() {
            return Err(match negative {
                Some(code) if !has_positive => ObdError::NegativeResponse(code),
                _ => decode_error.unwrap_or(ObdError::NoData),
            });
        }
        Ok(out)
    }

    /// Reads one PID and returns every key it carries.
    pub fn read_pid_values(&mut self, pid: u8) -> Result<Vec<(String, f64)>> {
        let def = crate::pid::find(pid)
            .ok_or_else(|| ObdError::Parse(format!("PID {pid:02X} not in catalog")))?;
        let msgs = self.request(0x01, &[pid])?;
        let mut out = Vec::new();
        if def.support_mask == 0 {
            // Without headers the sender is unknown: prefer the first answer
            // that holds the whole value (a short one from another unit
            // must not hide the engine's).
            let data = msgs
                .iter()
                .map(|m| &m[2..])
                .find(|data| data.len() >= def.bytes)
                .unwrap_or(&msgs[0][2..]);
            Self::append_pid_values(pid, data, &mut out)?;
        } else {
            let mut complete = false;
            for data in msgs
                .iter()
                .map(|m| &m[2..])
                .filter(|data| data.len() >= def.bytes)
            {
                complete = true;
                let mut readings = Vec::new();
                Self::append_pid_values(pid, data, &mut readings)?;
                for (key, value) in readings {
                    if !out.iter().any(|(seen, _)| *seen == key) {
                        out.push((key, value));
                    }
                }
            }
            if !complete {
                return Err(ObdError::Parse(format!(
                    "PID {pid:02X}: incomplete response"
                )));
            }
        }
        if out.is_empty() {
            return Err(ObdError::NoData);
        }
        Ok(out)
    }

    pub(super) fn append_pid_values(
        pid: u8,
        data: &[u8],
        out: &mut Vec<(String, f64)>,
    ) -> Result<()> {
        for def in crate::pid::defs_for(pid) {
            match def.decode_value(data) {
                Ok(reading) => out.push((def.key.to_owned(), reading.value)),
                Err(ObdError::NoData) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Reads one live PID (mode 01).
    pub fn read_pid(&mut self, pid: u8) -> Result<PidValue> {
        let def = PIDS
            .iter()
            .find(|d| d.pid == pid)
            .ok_or_else(|| ObdError::Parse(format!("PID {pid:02X} not in catalog")))?;
        let msgs = self.request(0x01, &[pid])?;
        // Several units may answer: the first answer that decodes wins.
        let mut last = Err(ObdError::NoData);
        for m in &msgs {
            last = def.decode_value(&m[2..]);
            if last.is_ok() {
                break;
            }
        }
        last
    }

    /// Battery voltage measured by the adapter itself (`ATRV`).
    ///
    /// Parses a finite, non-negative numerical voltage (leaving vehicle-level
    /// plausibility checks to callers) and distinguishes reset banners, missing
    /// data and unsupported commands from malformed replies.
    pub fn battery_voltage(&mut self) -> Result<f64> {
        let lines = self.command("ATRV")?;
        if lines.iter().any(|l| is_reset_banner(l)) {
            self.log(LogDirection::Info, "adapter restarted by itself");
            return Err(ObdError::AdapterReset);
        }
        let text = lines
            .iter()
            .map(|l| l.trim())
            .find(|l| !l.is_empty())
            .ok_or(ObdError::NoData)?;
        // A clone without ATRV answers "?" (or NO DATA): not a damaged answer.
        match text {
            "?" => return Err(ObdError::UnknownCommand),
            t if t.eq_ignore_ascii_case("NO DATA") => return Err(ObdError::NoData),
            _ => {}
        }
        let raw = text
            .strip_suffix(['V', 'v'])
            .unwrap_or(text)
            .trim()
            .replace(',', ".");
        let volts = raw
            .parse::<f64>()
            .map_err(|_| ObdError::Parse(format!("ATRV: {text}")))?;
        if !volts.is_finite() || volts.is_sign_negative() {
            return Err(ObdError::Parse(format!("ATRV: {text}")));
        }
        Ok(volts)
    }
}

/// Whether a short group really failed, rather than the car being silent.
/// No answer at all (`NO DATA`, `CAN ERROR`, timeout, nothing read) is what
/// an ignition turned off or a start looks like, and the plain path has the same: it
/// must not turn the connection profile off. A partial answer or a cut
/// one is the group itself not working.
fn short_group_failed(pids: &[u8], result: &Result<Vec<(String, f64, Option<u32>)>>) -> bool {
    match result {
        Ok(got) => optimize::count_read(pids, got) > 0,
        Err(ObdError::NoData | ObdError::Timeout | ObdError::Bus(_)) => false,
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::scripted::ScriptedTransport;

    #[test]
    fn read_pids_multi_preserves_negative_response_and_decodes_positive() {
        let t = ScriptedTransport::new()
            .expect("010C0D", "7F 01 12\r>")
            .expect("010C0D", "41 0C 0F A0 0D 14\r>");
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        assert!(matches!(
            elm.read_pids_multi(&[0x0C, 0x0D]),
            Err(ObdError::NegativeResponse(0x12))
        ));
        let got = elm.read_pids_multi(&[0x0C, 0x0D]).unwrap();
        assert_eq!(got, vec![("rpm".into(), 1000.0), ("speed".into(), 20.0)]);
    }

    #[test]
    fn route_fallback_to_broadcast_drops_single_response_digit() {
        // When select_address fails during a digit-enabled routed read, the
        // fallback broadcast command must NOT carry the trailing '1'.
        let t = ScriptedTransport::new()
            .expect("ATSH7E0", "OK\r>")
            .expect("ATCRA7E8", "?\r>")
            .expect("ATSH7DF", "OK\r>")
            .expect("ATCRA", "OK\r>")
            .expect("ATH1", "OK\r>")
            .expect("010C0D", "7E8 06 41 0C 0F A0 0D 14\r>");
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        elm.info.protocol_number = "6".into();
        elm.live_route = Some(Addressing {
            header: "7E0".into(),
            receive: "7E8".into(),
            flow_control: false,
        });
        elm.route_now = true;
        let got = elm.read_live_once(&[0x0C, 0x0D], true).unwrap();
        assert_eq!(
            got,
            vec![
                ("rpm".into(), 1000.0, Some(0x7E8)),
                ("speed".into(), 20.0, Some(0x7E8)),
            ]
        );
    }

    #[test]
    fn battery_voltage_accepts_valid_numbers_and_rejects_non_finite_negative_and_banners() {
        let t = ScriptedTransport::new()
            .expect("ATRV", "12.5V\r>")
            .expect("ATRV", "12,5V\r>")
            .expect("ATRV", "0.0V\r>")
            .expect("ATRV", "28.4 V\r>")
            .expect("ATRV", "NaNV\r>")
            .expect("ATRV", "inf\r>")
            .expect("ATRV", "-infV\r>")
            .expect("ATRV", "-12.5V\r>")
            .expect("ATRV", "-0.0V\r>")
            .expect("ATRV", "ELM327 v1.5\r>")
            .expect("ATRV", "LV RESET\r>")
            .expect("ATRV", "\r>")
            .expect("ATRV", "NO DATA\r>")
            .expect("ATRV", "?\r>")
            .expect("ATRV", "12.5VV\r>");
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());

        assert_eq!(elm.battery_voltage().unwrap(), 12.5);
        assert_eq!(elm.battery_voltage().unwrap(), 12.5);
        assert_eq!(elm.battery_voltage().unwrap(), 0.0);
        assert_eq!(elm.battery_voltage().unwrap(), 28.4);
        assert!(matches!(elm.battery_voltage(), Err(ObdError::Parse(_))));
        assert!(matches!(elm.battery_voltage(), Err(ObdError::Parse(_))));
        assert!(matches!(elm.battery_voltage(), Err(ObdError::Parse(_))));
        assert!(matches!(elm.battery_voltage(), Err(ObdError::Parse(_))));
        assert!(matches!(elm.battery_voltage(), Err(ObdError::Parse(_))));
        assert!(matches!(elm.battery_voltage(), Err(ObdError::AdapterReset)));
        assert!(matches!(elm.battery_voltage(), Err(ObdError::AdapterReset)));
        assert!(matches!(elm.battery_voltage(), Err(ObdError::NoData)));
        assert!(matches!(elm.battery_voltage(), Err(ObdError::NoData)));
        assert!(matches!(
            elm.battery_voltage(),
            Err(ObdError::UnknownCommand)
        ));
        assert!(matches!(elm.battery_voltage(), Err(ObdError::Parse(_))));
    }
}

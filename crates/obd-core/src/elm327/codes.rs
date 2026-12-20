//! Trouble codes, readiness, Mode 06, freeze frame and the engine state.

use super::*;

/// Quality belongs to one service. A valid code remains useful in a partial reply.
#[derive(Debug, Copy, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DtcQuality {
    Complete,
    Partial,
    Unavailable,
    Unsupported,
}
#[derive(Debug, Clone)]
pub struct DtcRead {
    pub codes: Vec<Dtc>,
    pub quality: DtcQuality,
}
impl DtcRead {
    pub fn complete(&self) -> bool {
        self.quality == DtcQuality::Complete
    }
}
impl Elm327 {
    pub fn read_dtc_service(&mut self, mode: u8) -> Result<DtcRead> {
        if !matches!(mode, 0x03 | 0x07 | 0x0A) {
            return Err(ObdError::Refused("dtc_mode"));
        }
        self.standard_addressing()?;
        let mut codes = Vec::new();
        let (messages, mut incomplete) = match self.checked_reply_messages(&format!("{mode:02X}")) {
            Ok(answer) => answer,
            Err(ObdError::NoData) => (vec![], false),
            Err(ObdError::UnknownCommand) if mode != 3 => (vec![], false),
            Err(e) => return Err(e),
        };
        let can = self.info.is_can();
        let (mut valid, mut unsupported, mut refused) = (false, false, false);
        for m in messages {
            if m.starts_with(&[0x7f, mode]) {
                refused = true;
                unsupported |= matches!(m.get(2), Some(0x11 | 0x12));
                continue;
            }
            if m.first() != Some(&(0x40 + mode)) {
                incomplete = true;
                continue;
            }
            let data = &m[1..];
            let full = if can {
                data.first().is_some_and(|&n| {
                    let end = 1 + usize::from(n) * 2;
                    end <= data.len() && data[end..].iter().all(|&b| b == 0)
                })
            } else {
                data.len() >= 2 && data.len().is_multiple_of(2)
            };
            if !full {
                incomplete = true;
                continue;
            }
            valid = true;
            let decoded = decode_dtc_response(data, can);
            if can && decoded.len() != usize::from(data[0]) {
                incomplete = true;
            }
            for d in decoded {
                if !codes.contains(&d) {
                    codes.push(d)
                }
            }
        }
        let quality = if incomplete || (valid && refused) {
            DtcQuality::Partial
        } else if valid {
            DtcQuality::Complete
        } else if unsupported {
            DtcQuality::Unsupported
        } else {
            DtcQuality::Unavailable
        };
        Ok(DtcRead { codes, quality })
    }

    fn read_dtc_mode_answered(&mut self, mode: u8) -> Result<Option<Vec<Dtc>>> {
        let read = self.read_dtc_service(mode)?;
        Ok(read.complete().then_some(read.codes))
    }

    /// Stored (confirmed) trouble codes, mode 03.
    pub fn read_stored_dtcs(&mut self) -> Result<Vec<Dtc>> {
        Ok(self.read_dtc_service(0x03)?.codes)
    }

    pub fn read_stored_dtcs_checked(&mut self) -> Result<Option<Vec<Dtc>>> {
        self.read_dtc_mode_answered(0x03)
    }

    /// Pending trouble codes, mode 07. A unit that refuses the service has
    /// none to show: that must not hide the stored codes read with it.
    pub fn read_pending_dtcs(&mut self) -> Result<Vec<Dtc>> {
        Ok(self.read_dtc_service(0x07)?.codes)
    }

    pub fn read_pending_dtcs_checked(&mut self) -> Result<Option<Vec<Dtc>>> {
        match self.read_dtc_mode_answered(0x07) {
            Err(ObdError::UnknownCommand | ObdError::NegativeResponse(_)) => Ok(None),
            r => r,
        }
    }

    /// Permanent trouble codes, mode 0A (not every car supports it).
    pub fn read_permanent_dtcs(&mut self) -> Result<Vec<Dtc>> {
        Ok(self.read_dtc_service(0x0A)?.codes)
    }

    /// Like [`Self::read_permanent_dtcs`], but `None` when the car does not
    /// support mode 0A. A unit that supports it answers even with no codes
    /// (`4A 00`), so silence or a refusal means "not supported", which is
    /// not the same as "no permanent codes".
    pub fn read_permanent_dtcs_checked(&mut self) -> Result<Option<Vec<Dtc>>> {
        match self.read_dtc_mode_answered(0x0A) {
            Err(ObdError::UnknownCommand | ObdError::NegativeResponse(_)) => Ok(None),
            r => r,
        }
    }

    /// Clears trouble codes (mode 04), only with the engine stopped and the
    /// car standing still: refused with [`ObdError::Refused`]`("engine_running")`
    /// otherwise, or when the car does not say (see [`Self::engine_running`]).
    pub fn clear_dtcs(&mut self) -> Result<()> {
        self.clear_dtcs_if(|| true)
    }

    /// Check the caller's connection token again after the two blocking reads.
    pub fn clear_dtcs_if(&mut self, current: impl FnOnce() -> bool) -> Result<()> {
        // Bound both checks together, without shortening the wait for the clear itself.
        let deadline = self.command_deadline(Duration::from_secs(2))?;
        let previous = self.deadline.replace(deadline);
        let running = self.engine_running();
        self.deadline = previous;
        match running {
            Ok(true) => return Err(ObdError::Refused("engine_running")),
            Ok(false) => {}
            Err(ObdError::Timeout) => return Err(ObdError::Refused("engine_unknown")),
            Err(error) => return Err(error),
        }
        self.remaining(deadline)?;
        // Some units take seconds to erase: a short wait would report a
        // failure for a clear that did happen (and invite a second one).
        let wait = Duration::from_millis(self.config.command_timeout_ms.max(CLEAR_TIMEOUT_MS));
        let lines = clean_lines(
            &self.raw_command_before("04", wait, Some(deadline), current)?,
            "04",
        );
        check_errors(&lines)?;
        let mut msgs = assemble_messages(&lines);
        // A pending response is followed by the ECU's own reply. Never resend 04.
        let pending = |batch: &[Vec<u8>]| {
            batch.iter().any(|m| m.starts_with(&[0x7F, 0x04, 0x78]))
                && !batch.iter().any(|m| m.first() == Some(&0x44))
        };
        if pending(&msgs) {
            let wait_deadline = self.command_deadline(wait)?;
            let mut remaining = 32;
            while remaining > 0 && pending(&msgs) {
                remaining -= 1;
                self.log(LogDirection::Info, "unit is still working, waiting");
                let raw = match self.read_reply(wait_deadline, None) {
                    Ok(raw) => raw,
                    Err(ObdError::Timeout) => break,
                    Err(err) => return Err(err),
                };
                let more = clean_lines(&raw, "04");
                check_errors(&more)?;
                msgs = assemble_messages(&more);
            }
        }
        // Done only when a unit confirms (0x44); a refusal or anything else
        // (a lone "OK", an echo) is not a confirmation.
        if msgs.iter().any(|m| m.first() == Some(&0x44)) {
            return Ok(());
        }
        match msgs.iter().rev().find(|m| m.len() >= 3 && m[0] == 0x7F) {
            Some(m) => Err(ObdError::NegativeResponse(m[2])),
            None => Err(ObdError::NoData),
        }
    }

    /// Checks RPM and speed on the spot. Any positive reading means the
    /// engine or vehicle is moving; confirming a stop requires both readings.
    pub fn engine_running(&mut self) -> Result<bool> {
        let rpm = match self.read_pid_max(0x0C) {
            Ok(v) => Some(v.value),
            Err(ObdError::NoData | ObdError::NegativeResponse(_)) => None,
            Err(e) => return Err(e),
        };
        if rpm.is_some_and(|r| r > 0.0) {
            return Ok(true);
        }
        let speed = match self.read_pid_max(0x0D) {
            Ok(v) if v.value > 0.0 => return Ok(true),
            Ok(v) => Some(v.value),
            Err(ObdError::NoData | ObdError::NegativeResponse(_)) => None,
            Err(e) => return Err(e),
        };
        if rpm == Some(0.0) && speed == Some(0.0) {
            Ok(false)
        } else {
            Err(ObdError::Refused("engine_unknown"))
        }
    }

    /// One PID as the highest value among all units that answer (the
    /// engine unit may not be the first to answer: a gearbox saying RPM 0
    /// must not hide an engine that turns).
    pub(super) fn read_pid_max(&mut self, pid: u8) -> Result<PidValue> {
        let def = PIDS
            .iter()
            .find(|d| d.pid == pid)
            .ok_or_else(|| ObdError::Parse(format!("PID {pid:02X} not in catalog")))?;
        self.standard_addressing()?;
        self.restore_standard_headers()?;
        let cmd = format!("01{pid:02X}");
        let raw =
            self.raw_unchecked(&cmd, Duration::from_millis(self.config.command_timeout_ms))?;
        let lines = clean_lines(&raw, &cmd);
        if lines.iter().any(|line| is_reset_banner(line)) {
            return Err(ObdError::AdapterReset);
        }
        // A bus error invalidates a zero even if another unit supplied data.
        // NO DATA can accompany a broadcast reply when one unit stays silent.
        check_errors(&lines)?;
        for line in &lines {
            match check_errors(std::slice::from_ref(line)) {
                Ok(()) | Err(ObdError::NoData) => {}
                Err(error) => return Err(error),
            }
        }
        let messages = assemble_messages(&lines);
        if messages
            .iter()
            .any(|message| message.starts_with(&[0x7F, 0x01]))
        {
            return Err(ObdError::Refused("engine_unknown"));
        }
        let missing_pid = messages.iter().any(|message| message == &[0x41]);
        let msgs = filter_responses(messages, 0x01, &[pid])?;
        let mut best: Option<PidValue> = None;
        // Automatic formatting and headers off: one exact reply per line.
        // A permissive decoder may use a prefix for display, never as proof of a stop.
        let required = if pid == 0x0c { 4 } else { 3 };
        let malformed_reply = raw
            .split(['\r', '\n'])
            .any(|line| line.trim_start_matches('\0').contains('\0'))
            || !raw.is_ascii()
            || lines.iter().any(|line| {
                if line.eq_ignore_ascii_case("NO DATA") {
                    return false;
                }
                !crate::response::parse_hex_line(line)
                    .is_some_and(|bytes| bytes.len() == required && bytes.starts_with(&[0x41, pid]))
            });
        let mut decode_error =
            (missing_pid || malformed_reply).then_some(ObdError::Refused("engine_unknown"));
        for m in &msgs {
            match def.decode_value(&m[2..]) {
                Ok(value) => {
                    if best.as_ref().is_none_or(|b| value.value > b.value) {
                        best = Some(value);
                    }
                }
                Err(error) => decode_error = Some(error),
            }
        }
        let incomplete = decode_error.is_some() || !raw.ends_with('>');
        match best {
            // A valid positive reading is enough to block a clear. A zero
            // needs the end of the entire reply, not just one ECU's line.
            Some(value) if value.value == 0.0 && incomplete => {
                Err(ObdError::Refused("engine_unknown"))
            }
            Some(value) => Ok(value),
            None => Err(decode_error.unwrap_or(ObdError::NoData)),
        }
    }

    /// Monitor status since DTCs cleared (mode 01 PID 01). With several
    /// units answering, each monitor keeps the least complete supported state.
    pub fn read_readiness(&mut self) -> Result<Readiness> {
        let msgs = self.request(0x01, &[0x01])?;
        let all: Vec<Readiness> = msgs
            .iter()
            .filter_map(|m| decode_readiness(&m[2..]).ok())
            .collect();
        let Some(first) = all.first() else {
            return decode_readiness(&msgs[0][2..]);
        };
        let mut out = first.clone();
        out.compression_ignition = all.iter().any(|r| r.compression_ignition);
        let rank = |s: MonitorState| match s {
            MonitorState::NotSupported => 0,
            MonitorState::Complete => 1,
            MonitorState::Incomplete => 2,
        };
        for r in all.iter().skip(1) {
            for m in &r.monitors {
                match out.monitors.iter_mut().find(|v| v.key == m.key) {
                    Some(v) if rank(m.state) > rank(v.state) => v.state = m.state,
                    Some(_) => {}
                    None => out.monitors.push(m.clone()),
                }
            }
        }
        if all.len() > 1 {
            out.monitors.sort_by(|a, b| a.key.cmp(&b.key));
            out.units = all.iter().map(|r| r.monitors.clone()).collect();
        }
        out.mil_on = all.iter().any(|r| r.mil_on);
        out.dtc_count = all
            .iter()
            .fold(0u8, |n, r| n.saturating_add(r.dtc_count))
            .min(127);
        Ok(out)
    }

    /// Mode 06: on-board test results (CAN vehicles only). Returns every
    /// record of every supported monitor; monitors that fail to answer are
    /// skipped.
    pub fn read_mode06(&mut self) -> Result<Vec<crate::mode06::TestResult>> {
        if !self.info.is_can() {
            return Err(ObdError::Parse(
                "mode 06 is only supported on CAN vehicles".into(),
            ));
        }
        let mut mids = Vec::new();
        let mut base = 0u8;
        loop {
            let msgs = match self.request(0x06, &[base]) {
                Ok(m) => m,
                // A clone that announced one more range than the car has:
                // keep the monitors already found.
                Err(ObdError::NoData | ObdError::NegativeResponse(_)) if !mids.is_empty() => break,
                Err(e) => return Err(e),
            };
            let mut more = false;
            for m in &msgs {
                if m.len() < 6 {
                    continue;
                }
                for mid in crate::pid::decode_supported(base, &m[2..6]) {
                    if mid.is_multiple_of(0x20) {
                        more |= mid == base.wrapping_add(0x20);
                    } else if !mids.contains(&mid) {
                        mids.push(mid);
                    }
                }
            }
            if !more || base >= 0xE0 {
                break;
            }
            base += 0x20;
        }
        mids.sort_unstable();
        let mut out = Vec::new();
        for mid in mids {
            match self.request(0x06, &[mid]) {
                Ok(msgs) => {
                    for m in msgs {
                        out.extend(crate::mode06::decode_records(&m[1..]));
                    }
                }
                Err(ObdError::NoData) | Err(ObdError::NegativeResponse(_)) => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// Mode 02 request for frame zero, answers tagged with the unit that sent
    /// them when the adapter can tell (CAN with headers). Other answers carry
    /// `None`. Only answers for frame zero and the asked PID are kept.
    pub(super) fn freeze_answers(&mut self, pid: u8) -> Result<Vec<(Option<u32>, Vec<u8>)>> {
        let cmd = format!("02{pid:02X}00");
        if let Some(messages) = self.live_can_messages(&cmd, true)? {
            let all: Vec<Vec<u8>> = messages.iter().map(|(_, m)| m.clone()).collect();
            let kept: Vec<_> = messages
                .into_iter()
                .filter(|(_, m)| m.first() == Some(&0x42) && m.get(1) == Some(&pid))
                .filter(|(_, m)| m.get(2) == Some(&0))
                .map(|(id, m)| (Some(id), m))
                .collect();
            if kept.is_empty() {
                // Reuse the usual error: negative response or no data.
                filter_responses(all, 0x02, &[pid])?;
                return Err(ObdError::NoData);
            }
            return Ok(kept);
        }
        Ok(self
            .request(0x02, &[pid, 0x00])?
            .into_iter()
            .filter(|m| m.get(2) == Some(&0))
            .map(|m| (None, m))
            .collect())
    }

    /// The DTC that caused the freeze frame (mode 02 PID 02). Remembers which
    /// unit reported it: the measurements read afterwards must come from the
    /// same unit and the same frame (frame zero).
    pub fn read_freeze_frame_dtc(&mut self) -> Result<Option<Dtc>> {
        self.freeze_sender = None;
        let msgs = self.freeze_answers(0x02)?;
        // 42 02 00 HH LL, one per unit: the first unit holding a code wins.
        for (sender, m) in &msgs {
            if m.len() >= 5
                && let Some(dtc) = decode_dtc_response(&m[3..5], false).into_iter().next()
            {
                self.freeze_sender = *sender;
                return Ok(Some(dtc));
            }
        }
        Ok(None)
    }

    /// Answers of the unit that reported the freeze-frame code (any unit when
    /// the adapter cannot say who answered).
    pub(super) fn freeze_data(&mut self, pid: u8) -> Result<Vec<Vec<u8>>> {
        let source = self.freeze_sender;
        let data: Vec<_> = self
            .freeze_answers(pid)?
            .into_iter()
            .filter(|(sender, _)| source.is_none() || *sender == source)
            .map(|(_, m)| m)
            .collect();
        if data.is_empty() {
            return Err(ObdError::NoData);
        }
        Ok(data)
    }

    /// Reads one PID from the freeze frame (mode 02, frame 0).
    pub fn read_freeze_frame_pid(&mut self, pid: u8) -> Result<PidValue> {
        let def = PIDS
            .iter()
            .find(|d| d.pid == pid)
            .ok_or_else(|| ObdError::Parse(format!("PID {pid:02X} not in catalog")))?;
        // 42 PID FRAME A B ..., from the unit of the code: the first that decodes.
        let mut last = Err(ObdError::NoData);
        for m in &self.freeze_data(pid)? {
            last = def.decode_value(m.get(3..).unwrap_or(&[]));
            if last.is_ok() {
                break;
            }
        }
        last
    }

    /// Supported identifiers announced by mode 02 (frame zero) or mode 09.
    /// A missing first bitmap is distinct from a valid, empty bitmap.
    pub(super) fn diagnostic_ids(
        &mut self,
        mode: u8,
        frame: Option<u8>,
    ) -> Result<Option<Vec<u8>>> {
        let mut found = None::<Vec<u8>>;
        for base in (0..=0xE0u8).step_by(0x20) {
            let args = [base, frame.unwrap_or_default()];
            let messages = match self.request(mode, &args[..1 + usize::from(frame.is_some())]) {
                Ok(messages) => messages,
                Err(
                    ObdError::NoData | ObdError::UnknownCommand | ObdError::NegativeResponse(_),
                ) => break,
                Err(err) => return Err(err),
            };
            let offset = 2 + usize::from(frame.is_some());
            let mut more = false;
            for message in messages {
                if frame.is_some_and(|index| message.get(2) != Some(&index)) {
                    continue;
                }
                if let Some(bitmap) = message.get(offset..offset + 4) {
                    let ids = found.get_or_insert_with(Vec::new);
                    for id in decode_supported(base, bitmap) {
                        if id.is_multiple_of(0x20) {
                            more = true;
                        } else if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                }
            }
            if !more {
                break;
            }
        }
        Ok(found)
    }

    /// All catalogued fields with a valid value in the stored frame.
    pub fn read_freeze_frame_values(&mut self, legacy_pids: &[u8]) -> Result<Vec<(String, f64)>> {
        let pids = self.diagnostic_ids(0x02, Some(0))?;
        let mut values = Vec::new();
        for &pid in pids.as_deref().unwrap_or(legacy_pids) {
            if pid == 0x02 || !PIDS.iter().any(|field| field.pid == pid) {
                continue;
            }
            let messages = match self.freeze_data(pid) {
                Ok(messages) => messages,
                Err(
                    ObdError::NoData | ObdError::NegativeResponse(_) | ObdError::UnknownCommand,
                ) => continue,
                Err(err) => return Err(err),
            };
            let data: Vec<_> = messages
                .iter()
                .filter_map(|message| message.get(3..))
                .collect();
            for field in PIDS.iter().filter(|field| field.pid == pid) {
                if let Some(value) = data.iter().find_map(|bytes| field.decode_value(bytes).ok()) {
                    values.push((field.key.to_owned(), value.value));
                }
            }
        }
        Ok(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Transport;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    enum ReadStep {
        Bytes(Vec<u8>),
        Err(ObdError),
    }

    struct ClearTestTransport {
        sent: Arc<Mutex<Vec<String>>>,
        reads: VecDeque<ReadStep>,
        current: Vec<u8>,
    }

    impl ClearTestTransport {
        fn new(sent: Arc<Mutex<Vec<String>>>, steps: Vec<ReadStep>) -> Self {
            Self {
                sent,
                reads: steps.into(),
                current: Vec::new(),
            }
        }
    }

    impl Transport for ClearTestTransport {
        fn write_all(&mut self, data: &[u8]) -> Result<()> {
            self.sent
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(data).trim().to_string());
            Ok(())
        }

        fn read(&mut self, buf: &mut [u8], _timeout: Duration) -> Result<usize> {
            if self.current.is_empty() {
                match self.reads.pop_front() {
                    Some(ReadStep::Bytes(b)) => self.current = b,
                    Some(ReadStep::Err(e)) => return Err(e),
                    None => return Err(ObdError::Timeout),
                }
            }
            let n = buf.len().min(self.current.len());
            buf[..n].copy_from_slice(&self.current[..n]);
            self.current.drain(..n);
            Ok(n)
        }

        fn describe(&self) -> String {
            "clear-test".into()
        }

        fn clear_input(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn clear_bounds_pending_replies_and_stops_on_refusal_or_cancellation() {
        for (count, last, expected) in [
            (50, ReadStep::Bytes(b"44\r>".to_vec()), 0x78),
            (2, ReadStep::Bytes(b"7F 04 22\r>".to_vec()), 0x22),
            (2, ReadStep::Err(ObdError::NotConnected), 0),
        ] {
            let sent = Arc::new(Mutex::new(Vec::new()));
            let mut steps = vec![
                ReadStep::Bytes(b"41 0C 00 00\r>".to_vec()),
                ReadStep::Bytes(b"41 0D 00\r>".to_vec()),
            ];
            steps.extend((0..count).map(|_| ReadStep::Bytes(b"7F 04 78\r>".to_vec())));
            steps.push(last);
            steps.push(ReadStep::Bytes(b"44\r>".to_vec()));
            let transport = ClearTestTransport::new(sent.clone(), steps);
            let mut elm = Elm327::new(Box::new(transport), ElmConfig::default());
            match elm.clear_dtcs().unwrap_err() {
                ObdError::NotConnected => assert_eq!(expected, 0),
                ObdError::NegativeResponse(nrc) => assert_eq!(nrc, expected),
                other => panic!("{other:?}"),
            }
            assert_eq!(
                sent.lock().unwrap().iter().filter(|c| *c == "04").count(),
                1
            );
        }
    }

    #[test]
    fn clear_dtcs_propagates_fatal_errors_after_response_pending_without_retrying() {
        let cfg = ElmConfig {
            command_timeout_ms: 100,
            ..Default::default()
        };

        // Case 1: Adapter reboot banner after 7F 04 78 -> AdapterReset, mode 04 sent once.
        let sent = Arc::new(Mutex::new(Vec::new()));
        let t = ClearTestTransport::new(
            sent.clone(),
            vec![
                ReadStep::Bytes(b"41 0C 00 00\r>".to_vec()),
                ReadStep::Bytes(b"41 0D 00\r>".to_vec()),
                ReadStep::Bytes(b"7F 04 78\r>".to_vec()),
                ReadStep::Bytes(b"STN2120 v5.6.5\r>".to_vec()),
            ],
        );
        let mut elm = Elm327::new(Box::new(t), cfg.clone());
        assert!(matches!(elm.clear_dtcs(), Err(ObdError::AdapterReset)));
        assert_eq!(
            sent.lock().unwrap().iter().filter(|c| *c == "04").count(),
            1,
            "mode 04 must never be retried automatically"
        );

        // Case 2: Transport drops after 7F 04 78 -> Connection error propagated, not masked as 0x78.
        let sent2 = Arc::new(Mutex::new(Vec::new()));
        let t2 = ClearTestTransport::new(
            sent2.clone(),
            vec![
                ReadStep::Bytes(b"41 0C 00 00\r>".to_vec()),
                ReadStep::Bytes(b"41 0D 00\r>".to_vec()),
                ReadStep::Bytes(b"7F 04 78\r>".to_vec()),
                ReadStep::Bytes(b"7F 04 78\r>".to_vec()),
                ReadStep::Err(ObdError::Connection("disconnected".into())),
            ],
        );
        let mut elm2 = Elm327::new(Box::new(t2), cfg.clone());
        assert!(matches!(elm2.clear_dtcs(), Err(ObdError::Connection(_))));
        assert_eq!(
            sent2.lock().unwrap().iter().filter(|c| *c == "04").count(),
            1
        );

        // Control: 7F 04 78 followed by 44 confirmation succeeds.
        let sent3 = Arc::new(Mutex::new(Vec::new()));
        let t3 = ClearTestTransport::new(
            sent3.clone(),
            vec![
                ReadStep::Bytes(b"41 0C 00 00\r>".to_vec()),
                ReadStep::Bytes(b"41 0D 00\r>".to_vec()),
                ReadStep::Bytes(b"7F 04 78\r>".to_vec()),
                ReadStep::Bytes(b"7F 04 78\r>".to_vec()),
                ReadStep::Bytes(b"44\r>".to_vec()),
            ],
        );
        let mut elm3 = Elm327::new(Box::new(t3), cfg);
        assert!(elm3.clear_dtcs().is_ok());
        assert_eq!(
            sent3.lock().unwrap().iter().filter(|c| *c == "04").count(),
            1
        );
    }
}

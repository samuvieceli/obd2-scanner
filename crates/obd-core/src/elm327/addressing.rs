//! OBD requests, manufacturer addressing and the header format.

use super::*;

impl Elm327 {
    /// Sends an OBD request (`mode` + `data`) and returns the positive answers,
    /// one per responding ECU.
    pub fn request(&mut self, mode: u8, data: &[u8]) -> Result<Vec<Vec<u8>>> {
        self.standard_addressing()?;
        self.request_as_set(mode, data)
    }

    /// [`Self::request`] with the addressing as it is now.
    pub(crate) fn request_as_set(&mut self, mode: u8, data: &[u8]) -> Result<Vec<Vec<u8>>> {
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
        if !(self.restore_headers || self.addressing.is_some()) || self.link_lost {
            return;
        }
        let cancellation = self.cancelled.take();
        let deadline = self
            .deadline
            .replace(Instant::now() + Duration::from_millis(250));
        // Header format first, then the address of a manufacturer request
        // (header, receive filter, flow control). Best effort within the
        // short deadline: a failure leaves the state marked for the next
        // request, which restores it before anything else.
        let _ = self.restore_addressing();
        self.deadline = deadline;
        self.cancelled = cancellation;
    }

    pub(super) fn reply_messages(&mut self, cmd: &str) -> Result<Vec<Vec<u8>>> {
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
            Ok(assemble_can_with_headers(&headed?))
        } else {
            Ok(assemble_messages(&lines))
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
        let Some(previous) = self.addressing.clone() else {
            return Ok(());
        };
        self.addressing_ready = false;
        let header = if previous.header.len() >= 6 {
            "DB33F1"
        } else {
            "7DF"
        };
        self.at_confirmed(&format!("ATSH{header}"))?;
        self.at_confirmed("ATCRA")?;
        if previous.flow_control {
            self.at_confirmed("ATFCSM0")?;
        }
        self.addressing = None;
        self.addressing_ready = true;
        Ok(())
    }

    /// AT command the adapter must accept (`?` means it does not know it).
    pub(super) fn at_required(&mut self, cmd: &str) -> Result<()> {
        if self.command(cmd)?.iter().any(|l| l.trim() == "?") {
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

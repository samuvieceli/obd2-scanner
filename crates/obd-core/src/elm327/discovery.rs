//! Adapter setup and the search for the car's protocol.

use super::*;

impl Elm327 {
    /// Full setup: [`Self::setup_adapter`] then [`Self::connect_vehicle`].
    pub fn initialize(&mut self) -> Result<&AdapterInfo> {
        self.setup_adapter()?;
        self.connect_vehicle()
    }

    /// Step 1: reset and configure the adapter. Does not need the car.
    pub fn setup_adapter(&mut self) -> Result<()> {
        self.config.validate()?;
        self.log(LogDirection::Info, "initializing adapter");
        // Wake-up: some adapters ignore the first command after opening the
        // port. `ATI` is harmless; a bare CR would repeat the last command
        // the adapter received (possibly from another program).
        let _ = self.raw_unchecked("ATI", Duration::from_millis(300));
        if self.needs_sync {
            // Protocol number has a distinct shape from the wake-up banner.
            // Voltage is optional and may be absent on a working clone.
            let deadline = self.command_deadline(Duration::from_millis(500))?;
            // A clone that does not know ATDPN never matches this probe. That
            // must not stop the setup: the ATZ below resets the adapter and
            // clears the input anyway.
            let synced = self
                .write_command("ATDPN", deadline)
                .and_then(|()| self.read_reply(deadline, Some("ATDPN")));
            match synced {
                Ok(_) | Err(ObdError::Timeout) => {}
                Err(error) => return Err(error),
            }
            self.needs_sync = false;
        }
        let reset = Duration::from_millis(self.config.reset_timeout_ms);
        let lines = clean_lines(&self.raw_unchecked("ATZ", reset)?, "ATZ");
        if !lines.is_empty() {
            crate::response::check_reset_errors(&lines)?;
        }
        if (self.addressing.is_some() || self.restore_headers)
            && !lines.iter().any(|line| {
                crate::response::is_adapter_banner(line) || line.eq_ignore_ascii_case("OK")
            })
        {
            return Err(ObdError::NoData);
        }
        // A reset also clears any manufacturer addressing.
        self.after_reset();
        if let Some(v) = lines.iter().find(|l| {
            crate::response::is_adapter_banner(l) || l.to_ascii_uppercase().contains("ELM")
        }) {
            self.info.version = v.trim().to_string();
        }
        // Echo off, linefeeds off, spaces on, headers off, adaptive timing.
        for cmd in ["ATE0", "ATL0", "ATS1", "ATH0", "ATAT1"] {
            self.at_optional(cmd)?;
        }
        if let Ok(lines) = self.command("ATI")
            && let Some(v) = lines
                .into_iter()
                .find(|l| !l.trim().is_empty() && l != "?" && !l.eq_ignore_ascii_case("OK"))
        {
            self.info.version = v;
        }
        self.info.likely_clone = looks_like_clone(&self.info.version);
        if !self.config.elm_timeout_hex.is_empty() {
            let st = format!("ATST{}", self.config.elm_timeout_hex);
            self.at_optional(&st)?;
        }
        // The adapter keeps the protocol set here; allowed by rule P2.
        let sp = format!("ATSP{}", self.config.protocol);
        self.at_optional(&sp)?;
        Ok(())
    }

    /// Step 2: talk to the vehicle (ignition must be on), detect the protocol
    /// and read the supported PIDs.
    ///
    /// Full search: the remembered protocol, the automatic search and, if the
    /// car still does not answer, each protocol one by one (plan B). Used by
    /// "Try again", when the person says the ignition is on.
    pub fn connect_vehicle(&mut self) -> Result<&AdapterInfo> {
        self.config.validate()?;
        self.discover_vehicle(self.config.search_timeout_ms, Search::Full)
    }

    /// Quick search: the remembered protocol and the automatic search only.
    /// When the car is silent this is almost always the ignition still off,
    /// and trying each protocol one by one would only waste seconds (7.7 s
    /// in a real session). Used at the first connection and by the automatic
    /// retries while the car does not answer; plan B is left to "Try again".
    pub fn find_vehicle(&mut self) -> Result<&AdapterInfo> {
        self.config.validate()?;
        self.discover_vehicle(self.config.search_timeout_ms, Search::Quick)
    }

    /// Checks the current protocol without a full search after an interruption.
    pub fn reconnect_vehicle(&mut self) -> Result<&AdapterInfo> {
        self.config.validate()?;
        // A freshly reopened K-line adapter can still need bus initialization.
        let timeout = self
            .config
            .command_timeout_ms
            .max(self.config.search_timeout_ms.min(5_000));
        self.discover_vehicle(timeout, Search::Known)
    }

    pub(super) fn discover_vehicle(
        &mut self,
        timeout_ms: u64,
        search: Search,
    ) -> Result<&AdapterInfo> {
        self.standard_addressing()?;
        let automatic = self.config.protocol == "0";
        let remembered = if search != Search::Known && automatic {
            self.try_remembered_protocol()?
        } else {
            None
        };
        let first = match remembered.map_or_else(|| self.first_contact(timeout_ms), Ok) {
            Ok(f) => f,
            Err(e) if search == Search::Full && automatic && Self::worth_retrying(&e) => {
                match self.try_protocols_one_by_one() {
                    Ok(first) => first,
                    Err(error @ ObdError::AdapterReset) => return Err(error),
                    Err(error) if self.link_lost() => return Err(error),
                    Err(_) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        };
        let mut supported = Vec::new();
        let mut unconfirmed_pid_from = None;
        for m in first {
            supported.extend(decode_supported(0x00, &m[2..]));
        }

        let mut protocol_number = String::new();
        let mut protocol = String::new();
        match self.command("ATDPN") {
            Ok(lines) => {
                if lines.iter().any(|line| is_reset_banner(line)) {
                    return Err(ObdError::AdapterReset);
                }
                protocol_number = lines.first().cloned().unwrap_or_default();
            }
            Err(error @ (ObdError::AdapterReset | ObdError::NotConnected)) => {
                return Err(error);
            }
            Err(error) if self.link_lost() => return Err(error),
            Err(_) => {}
        }
        match self.command("ATDP") {
            Ok(lines) => {
                if lines.iter().any(|line| is_reset_banner(line)) {
                    return Err(ObdError::AdapterReset);
                }
                // A "?" means the clone does not know ATDP: say nothing instead.
                protocol = lines
                    .first()
                    .filter(|l| l.as_str() != "?")
                    .cloned()
                    .unwrap_or_default();
            }
            Err(error @ (ObdError::AdapterReset | ObdError::NotConnected)) => {
                return Err(error);
            }
            Err(error) if self.link_lost() => return Err(error),
            Err(_) => {}
        }
        // Some clones answer "?" or a description to ATDPN: work the number
        // out from the ATDP text, or CAN cars would be treated as older ones.
        if !is_protocol_number(&protocol_number) {
            protocol_number = protocol_from_description(&protocol)
                .map(str::to_string)
                .unwrap_or_default();
        }

        // Ranges 0x20, 0x40... are only valid if the previous range says so.
        let mut base = 0x00u8;
        while base < 0xE0 && supported.contains(&(base + 0x20)) {
            base += 0x20;
            match self.request(0x01, &[base]) {
                Ok(msgs) if msgs.iter().any(|m| m.len() >= 6) => {
                    for m in msgs.iter().filter(|m| m.len() >= 6) {
                        supported.extend(decode_supported(base, &m[2..]));
                    }
                }
                Err(error)
                    if self.link_lost()
                        || matches!(error, ObdError::AdapterReset | ObdError::NotConnected) =>
                {
                    return Err(error);
                }
                _ => {
                    unconfirmed_pid_from = Some(base + 1);
                    break;
                }
            }
        }
        supported.sort_unstable();
        supported.dedup();
        let mut unsupported_pid_keys = Vec::new();
        let mut unconfirmed_pid_keys = Vec::new();
        for &pid in &supported {
            let Some(def) = crate::pid::find(pid) else {
                continue;
            };
            if def.support_mask == 0 {
                continue;
            }
            let data = match self.request(0x01, &[pid]) {
                Ok(messages) => messages
                    .into_iter()
                    .filter(|message| message.len() >= 2 + def.bytes)
                    .collect::<Vec<_>>(),
                Err(error)
                    if self.link_lost()
                        || matches!(error, ObdError::AdapterReset | ObdError::NotConnected) =>
                {
                    return Err(error);
                }
                Err(_) => Vec::new(),
            };
            for field in crate::pid::defs_for(pid) {
                if !data.is_empty() {
                    if !data
                        .iter()
                        .any(|message| field.supports_data(&message[2..]))
                    {
                        unsupported_pid_keys.push(field.key.to_owned());
                    }
                } else if field.support_mask != 0 {
                    unconfirmed_pid_keys.push(field.key.to_owned());
                }
            }
        }
        if let Some(limit) = self.deadline {
            self.remaining(limit)?;
        }
        if self
            .cancelled
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(ObdError::NotConnected);
        }
        self.info.protocol = protocol;
        self.info.protocol_number = protocol_number;
        self.info.unsupported_pid_keys = unsupported_pid_keys;
        self.info.unconfirmed_pid_from = unconfirmed_pid_from;
        self.info.unconfirmed_pid_keys = unconfirmed_pid_keys;
        self.info.supported_pids = supported;
        self.vehicle_contacts = self.vehicle_contacts.wrapping_add(1);
        self.log(
            LogDirection::Info,
            &format!(
                "protocol {}, {} PIDs supported",
                self.info.protocol,
                self.info.supported_pids.len()
            ),
        );
        Ok(&self.info)
    }

    /// Successful support discovery count, including explicit retry jobs.
    pub fn vehicle_contacts(&self) -> u64 {
        self.vehicle_contacts
    }

    /// Checks whether the adapter still answers even if the bus is silent.
    pub fn verify_adapter(&mut self) -> Result<()> {
        for wait_ms in [1_000, 2_000] {
            match self.raw_unchecked("ATI", Duration::from_millis(wait_ms)) {
                Ok(raw) if raw.contains('>') || raw.to_ascii_uppercase().contains("ELM") => {
                    return Ok(());
                }
                Err(error)
                    if self.link_lost()
                        || matches!(error, ObdError::AdapterReset | ObdError::NotConnected) =>
                {
                    return Err(error);
                }
                _ => {}
            }
        }
        Err(ObdError::Connection("the adapter stopped answering".into()))
    }

    /// Ends a tool session by restoring the adapter's temporary defaults.
    /// Always tries the reset, including when setting defaults fails.
    pub fn restore_tool_defaults(&mut self) -> Result<()> {
        let defaults = self.at_confirmed("ATD");
        let reset = Duration::from_millis(self.config.reset_timeout_ms.max(5_000));
        let synced = !self.needs_sync;
        // A reset is the recovery action after an unresponsive command. Do
        // not require a successful synchronization probe before sending it.
        let deadline = self.command_deadline(reset)?;
        let cleared = self.transport.clear_input();
        self.io(cleared)?;
        self.write_command("ATZ", deadline)?;
        let lines = clean_lines(
            &self.read_reply(deadline, (!synced).then_some("ATZ"))?,
            "ATZ",
        );
        crate::response::check_reset_errors(&lines)?;
        if !lines
            .iter()
            .any(|line| crate::response::is_adapter_banner(line) || line.eq_ignore_ascii_case("OK"))
        {
            return Err(ObdError::NoData);
        }
        self.after_reset();
        defaults
    }

    /// Restores adapter settings, using the already known protocol.
    pub fn reset_adapter(&mut self) -> Result<()> {
        let Some(mut protocol) = self.info.known_protocol().map(str::to_owned) else {
            return self.setup_adapter();
        };
        std::mem::swap(&mut protocol, &mut self.config.protocol);
        let result = self.setup_adapter();
        self.config.protocol = protocol;
        result
    }

    /// Brings a frozen or rebooted adapter back without closing the port.
    pub fn recover(&mut self) -> Result<()> {
        self.verify_adapter()?;
        self.reconfigure()
    }

    /// Restores settings after a tool changed them, then checks the known vehicle.
    pub fn reconfigure(&mut self) -> Result<()> {
        self.reset_adapter()?;
        if !self.info.protocol_number.is_empty() {
            self.reconnect_vehicle()?;
        }
        Ok(())
    }

    /// First OBD request (`0100`): the adapter searches the protocol, which can
    /// take seconds.
    pub(super) fn first_contact(&mut self, timeout_ms: u64) -> Result<Vec<Vec<u8>>> {
        let raw = self.raw_unchecked("0100", Duration::from_millis(timeout_ms))?;
        let lines = clean_lines(&raw, "0100");
        if lines.iter().any(|line| is_reset_banner(line)) {
            return Err(ObdError::AdapterReset);
        }
        check_errors(&lines)?;
        let mut messages = filter_responses(assemble_messages(&lines), 0x01, &[0x00])?;
        messages.retain(|message| message.len() >= 6);
        if messages.is_empty() {
            return Err(ObdError::Parse(
                "incomplete vehicle support response".into(),
            ));
        }
        Ok(messages)
    }

    /// Tries the protocol found on this car last time, without the automatic
    /// search. `ATTP` is not saved in the adapter (rule P2). If the car does
    /// not answer, the adapter goes back to automatic search (`ATSP0`, as in
    /// the setup) and `None` lets the normal search run.
    pub(super) fn try_remembered_protocol(&mut self) -> Result<Option<Vec<Vec<u8>>>> {
        self.info.remembered_protocol = None;
        let Some(protocol) = remembered_protocol(&self.config.remembered_protocol) else {
            return Ok(None);
        };
        self.log(
            LogDirection::Info,
            &format!("trying remembered protocol {protocol}"),
        );
        if !self.at_optional(&format!("ATTP{protocol}"))? {
            return Ok(None);
        }
        // K-line cars need a few seconds of bus initialization; CAN answers at once.
        let wait = self
            .config
            .search_timeout_ms
            .min(self.config.command_timeout_ms.saturating_mul(3).max(5_000));
        match self.first_contact(wait) {
            Ok(first) => {
                self.info.remembered_protocol = Some(true);
                return Ok(Some(first));
            }
            Err(error)
                if self.link_lost()
                    || matches!(error, ObdError::AdapterReset | ObdError::NotConnected) =>
            {
                return Err(error);
            }
            _ => {}
        }
        self.info.remembered_protocol = Some(false);
        self.log(
            LogDirection::Info,
            &format!("remembered protocol {protocol} did not answer, searching"),
        );
        let sp = format!("ATSP{}", self.config.protocol);
        self.at_optional(&sp)?;
        Ok(None)
    }

    pub(super) fn worth_retrying(e: &ObdError) -> bool {
        matches!(
            e,
            ObdError::UnableToConnect
                | ObdError::NoData
                | ObdError::Bus(_)
                | ObdError::Timeout
                | ObdError::Parse(_)
        )
    }

    /// Plan B when automatic search fails (some adapter/car combinations do not
    /// work in auto mode): try each protocol with `ATTP`, most common first.
    /// Idea from python-OBD / pyOBD (GPL-2.0-or-later).
    pub(super) fn try_protocols_one_by_one(&mut self) -> Result<Vec<Vec<u8>>> {
        const ORDER: [&str; 9] = ["6", "8", "1", "7", "9", "2", "3", "4", "5"];
        let per_try = (self.config.command_timeout_ms * 3).max(3_000);
        let mut last = ObdError::UnableToConnect;
        for p in ORDER {
            self.log(
                LogDirection::Info,
                &format!("automatic search failed, trying protocol {p}"),
            );
            if !self.at_optional(&format!("ATTP{p}"))? {
                continue;
            }
            match self.first_contact(per_try) {
                Ok(f) => return Ok(f),
                Err(e)
                    if self.link_lost()
                        || matches!(e, ObdError::AdapterReset | ObdError::NotConnected) =>
                {
                    return Err(e);
                }
                Err(e) => last = e,
            }
        }
        // Back to automatic search, so "Try again" (ignition now on) does not
        // start on the last protocol of the list.
        let _ = self.at_optional("ATSP0");
        Err(last)
    }
}

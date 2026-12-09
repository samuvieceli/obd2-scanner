//! Engine route: live readings and the engine's manufacturer requests
//! through the engine's own address.
//!
//! On a 2022 Onix (car test of 2026-12-09, `obd2-teste-velocidade --onix`)
//! the program switched between the broadcast address (`DB33F1`) and the
//! engine address (`DA11F1`) every polling cycle to read the manufacturer
//! readings, about 4.5 address commands (~45 ms) per cycle, and asked them
//! without the response-count digit (~50 ms each instead of ~15 ms). Asking
//! everything through the engine address with the digit went from 3.5 to
//! 8.4 cycles per second, with no failures and the same values.
//!
//! The route is only a preference, set by the car's data
//! ([`crate::maker::live_route`]):
//! * The address commands are the usual temporary ones (`ATSH`, `ATCRA`,
//!   as for any manufacturer request), restored when live reading stops.
//! * Each live group is checked once: when the engine address answers it
//!   worse than the broadcast (no answer, or fewer PIDs), that group goes
//!   back to the broadcast.
//! * An adapter that refuses the address commands turns the route off.
//! * With the receive filter only the engine answers, so a manufacturer
//!   request whose answer fits one CAN frame may get the digit of the
//!   connection profile; a failed digit answer is asked again without it.

use super::*;

impl Elm327 {
    /// Sets (or clears) the wanted engine route. Only for CAN with matching
    /// identifier size: a 29-bit header (`DA11F1`) on a 29-bit car, an
    /// 11-bit one (`7E0`) on an 11-bit car. It is used only after a
    /// manufacturer request to that address has answered, so a car that is
    /// not the one in the data (a key left on the dashboard) keeps the
    /// broadcast.
    pub fn set_live_route(&mut self, route: Option<Addressing>) {
        let route = route.filter(|r| !self.route_refused && self.route_fits(r));
        if self.route_wanted != route {
            self.route_wanted = route;
            if self.live_route.is_some() && self.live_route != self.route_wanted {
                self.live_route = None;
                self.clear_route_state();
            }
        }
    }

    /// A manufacturer request to `to` answered: the wanted route is real.
    pub(super) fn confirm_route(&mut self, to: &Addressing) {
        if self.live_route.is_none() && self.route_wanted.as_ref() == Some(to) {
            self.log(
                LogDirection::Info,
                &format!("engine route: live readings through {}", to.header),
            );
            self.live_route = Some(to.clone());
            self.clear_route_state();
        }
    }

    /// Group checks and digit approvals depend on who can answer, which the
    /// route changes: they start over.
    fn clear_route_state(&mut self) {
        self.route_checked.clear();
        self.maker_digit_checked.clear();
        self.digit_checked.clear();
    }

    /// Engine route in use now.
    pub fn live_route(&self) -> Option<&Addressing> {
        self.live_route.as_ref()
    }

    fn route_fits(&self, r: &Addressing) -> bool {
        match self.info.known_protocol() {
            Some("6" | "8") => r.header.len() == 3,
            Some("7" | "9") => r.header.len() == 6,
            _ => false,
        }
    }

    /// Whether this live group goes through the route.
    pub(super) fn routes_group(&self, pids: &[u8]) -> bool {
        self.live_route.is_some() && self.route_checked.get(pids) != Some(&false)
    }

    /// The route's address commands failed. A refusal (`?`) turns it off
    /// for good; a missing `OK` only after it happened three times.
    pub(super) fn route_failed(&mut self, error: &ObdError) {
        self.route_strikes += 1;
        if matches!(error, ObdError::UnknownCommand) || self.route_strikes >= DIGIT_STRIKES {
            self.route_refused = true;
            self.route_wanted = None;
            self.live_route = None;
            self.clear_route_state();
            self.log(
                LogDirection::Info,
                "engine route turned off: the adapter refused its address",
            );
        }
    }

    /// First reading of a group through the route: compares it with the
    /// broadcast when the route answered nothing or fewer PIDs.
    pub(super) fn check_routed_group(
        &mut self,
        pids: &[u8],
        routed: Result<Vec<(String, f64, Option<u32>)>>,
    ) -> Result<Vec<(String, f64, Option<u32>)>> {
        if self.route_checked.contains_key(pids) || self.link_lost {
            return routed;
        }
        let complete = |got: &Vec<(String, f64, Option<u32>)>| optimize::count_read(pids, got);
        match &routed {
            Ok(got) if complete(got) == pids.len() => {
                self.route_checked.insert(pids.to_vec(), true);
                return routed;
            }
            Ok(_) | Err(ObdError::NoData | ObdError::NegativeResponse(_)) => {}
            // Timeouts and adapter errors are not the route's verdict.
            Err(_) => return routed,
        }
        let routed_count = routed.as_ref().map_or(0, complete);
        let broadcast = self.read_live_pids_inner(pids, false);
        let better = broadcast
            .as_ref()
            .is_ok_and(|got| complete(got) > routed_count);
        self.route_checked.insert(pids.to_vec(), !better);
        if better {
            self.log(
                LogDirection::Info,
                &format!(
                    "engine route: PIDs {} answered better by broadcast, kept there",
                    pids.iter().map(|p| format!("{p:02X}")).collect::<String>()
                ),
            );
            broadcast
        } else {
            routed
        }
    }

    /// Manufacturer request through the route, with headers on (as the live
    /// requests leave them) and the response-count digit where it is safe.
    pub(super) fn read_routed_manufacturer(
        &mut self,
        to: &Addressing,
        service: u8,
        id: &[u8],
    ) -> Result<Vec<Vec<u8>>> {
        let key: Vec<u8> = std::iter::once(service).chain(id.iter().copied()).collect();
        let digit = self.optimization.response_count && self.maker_digit_checked.contains(&key);
        if digit {
            let with_digit = self.routed_request(to, service, id, true);
            let refused = match &with_digit {
                // 0x78 = "response pending": the digit stopped at it.
                Err(ObdError::NegativeResponse(0x78)) => false,
                Ok(_) | Err(ObdError::NegativeResponse(_)) => {
                    self.forgive_optimization_failure();
                    return with_digit;
                }
                Err(ObdError::UnknownCommand) => true,
                Err(
                    ObdError::NoData | ObdError::Timeout | ObdError::Parse(_) | ObdError::Bus(_),
                ) => false,
                Err(_) => return with_digit,
            };
            self.digit_retried = true;
            let plain = self.routed_request(to, service, id, false)?;
            self.maker_digit_checked.remove(&key);
            self.digit_strikes += 1;
            self.log(
                LogDirection::Info,
                "manufacturer answer with the response-count digit failed, plain request worked",
            );
            if refused || self.digit_strikes >= DIGIT_STRIKES {
                self.disable_live_optimization();
            }
            return Ok(plain);
        }
        let plain = self.routed_request(to, service, id, false)?;
        // One unit, one single-frame message (up to 7 bytes): the digit
        // cannot cut it nor leave a second answer for the next request.
        if self.optimization.response_count && plain.len() == 1 && plain[0].len() <= 7 {
            self.maker_digit_checked.insert(key);
        }
        Ok(plain)
    }

    fn routed_request(
        &mut self,
        to: &Addressing,
        service: u8,
        id: &[u8],
        digit: bool,
    ) -> Result<Vec<Vec<u8>>> {
        use std::fmt::Write as _;
        let mut cmd = format!("{service:02X}");
        for b in id {
            let _ = write!(cmd, "{b:02X}");
        }
        if digit {
            cmd.push('1');
        }
        let lines = if digit {
            self.command_once_checked(&cmd)?
        } else {
            self.command_with_retry(&cmd)?
        };
        // Headers on (as the live requests leave them): keep the engine's
        // answer. Headers off, or a clone that omits them: the receive
        // filter already kept the engine's answer alone.
        let headed = if self.restore_headers {
            assemble_can_with_senders(&lines)
        } else {
            Vec::new()
        };
        let messages = if headed.is_empty() {
            assemble_messages(&lines)
        } else {
            let receive = u32::from_str_radix(&to.receive, 16).ok();
            headed
                .into_iter()
                .filter(|(sender, _)| Some(*sender) == receive)
                .map(|(_, message)| message)
                .collect()
        };
        filter_responses(messages, service, id)
    }
}

//! Faster live readings for one adapter + car pair ("connection profile").
//!
//! Approved by the project owner on 2026-12-01, after real tests on a Vgate
//! iCar Pro 2S and a Chevrolet Onix (CAN 29 bit): asking few PIDs per request,
//! so that the answer fits one CAN frame (up to 7 bytes), and appending the
//! ELM327 "number of responses" digit `1` (`010C0D1`) took live readings from
//! 85.3 to 118.8 per second, with no failures. The digit tells the adapter to
//! stop waiting as soon as one answer arrived, instead of waiting ~50 ms for
//! other control units.
//!
//! Rules kept here:
//! * Without a profile ([`LinkOptimization::STANDARD`]) nothing changes.
//! * The digit is only added to mode 01 requests whose answer fits one CAN
//!   frame, never to requests several units answer (`0900`, unit scans) or
//!   to large groups: the adapter would cut the multi-frame answer.
//! * Before a group gets the digit, it is asked once without it; a group two
//!   units answer never gets it (their late answer would leak into the next
//!   request).
//! * [`apply`] checks the profile when connecting; any failure, cut or wrong
//!   answer turns it off and the program goes on as before. While reading,
//!   [`crate::elm327::Elm327::read_live_pids`] also falls back by itself.
//! * Only reads: no AT command is sent for this, nothing is stored in the
//!   adapter (rules P1 and P2). The vehicle identification number is not part
//!   of a profile.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::elm327::Elm327;
use crate::{ObdError, Result};

/// Largest answer, in bytes (service byte included), that fits one CAN frame.
pub const SINGLE_FRAME_BYTES: usize = 7;

/// Most PIDs a mode 01 request may carry.
const MAX_PIDS_PER_REQUEST: usize = 6;

/// How live readings are asked. Saved in a connection profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LinkOptimization {
    /// Groups whose answer fits one CAN frame, instead of up to 6 PIDs.
    pub short_groups: bool,
    /// Response-count digit `1` on those single-frame requests.
    pub response_count: bool,
}

impl LinkOptimization {
    /// What the program always did: no profile.
    pub const STANDARD: Self = Self {
        short_groups: false,
        response_count: false,
    };
    /// The combination measured as fastest.
    pub const OPTIMIZED: Self = Self {
        short_groups: true,
        response_count: true,
    };

    pub fn is_standard(&self) -> bool {
        *self == Self::STANDARD
    }
}

/// Answer size of a mode 01 request for `pids` (`0x41` + PID + data each).
/// `None` when a PID is unknown.
pub fn answer_bytes(pids: &[u8]) -> Option<usize> {
    pids.iter().try_fold(1, |total, pid| {
        crate::pid::find(*pid).map(|def| total + 1 + def.bytes)
    })
}

/// True when the answer to `pids` fits one CAN frame.
pub fn fits_single_frame(pids: &[u8]) -> bool {
    !pids.is_empty()
        && pids.len() <= MAX_PIDS_PER_REQUEST
        && answer_bytes(pids).is_some_and(|n| n <= SINGLE_FRAME_BYTES)
}

/// Splits `pids`, in order, into requests whose answer fits one CAN frame.
/// A PID too large for one frame gets a request of its own.
pub fn single_frame_groups(pids: &[u8]) -> Vec<Vec<u8>> {
    let mut groups: Vec<Vec<u8>> = Vec::new();
    for &pid in pids {
        match groups.last_mut() {
            Some(group) if fits_single_frame(&[group.as_slice(), &[pid]].concat()) => {
                group.push(pid)
            }
            _ => groups.push(vec![pid]),
        }
    }
    groups
}

/// Why a wanted profile is not (or no longer) active.
pub mod reason {
    /// The car does not use CAN: the digit was only measured on CAN.
    pub const NOT_CAN: &str = "not_can";
    /// The adapter hides the sender address, so a second unit cannot be seen.
    pub const NO_HEADERS: &str = "no_headers";
    /// The car answered none of the parameters used for the check.
    pub const NO_PIDS: &str = "no_pids";
    /// Two control units answer the same request.
    pub const SEVERAL_UNITS: &str = "several_units";
    /// The adapter does not know the digit (`?`).
    pub const REFUSED: &str = "refused";
    /// A check reading failed, came cut or did not match.
    pub const CHECK_FAILED: &str = "check_failed";
    /// Turned off while reading, after repeated failures with the digit.
    pub const FALLBACK: &str = "fallback";
}

/// Result of [`apply`]: what is in use now and, if less than wanted, why.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OptimizationStatus {
    pub wanted: LinkOptimization,
    pub active: LinkOptimization,
    /// One of the [`reason`] codes.
    pub reason: Option<&'static str>,
}

/// PIDs used to check and measure: frequent, small, read by every screen.
const CHECK_PIDS: &[u8] = &[0x0C, 0x0D, 0x05, 0x04, 0x11, 0x0B, 0x0F];

fn check_pids(elm: &Elm327) -> Vec<u8> {
    let supported = &elm.info.supported_pids;
    CHECK_PIDS
        .iter()
        .copied()
        .filter(|pid| supported.is_empty() || supported.contains(pid))
        .collect()
}

/// Readings that came back for every PID asked, all from one sender.
pub(crate) fn complete_from(
    pids: &[u8],
    got: &[(String, f64, Option<u32>)],
) -> Option<Option<u32>> {
    let all = pids.iter().all(|pid| {
        got.iter().any(|(key, value, _)| {
            value.is_finite() && crate::pid::find_by_key(key).is_some_and(|d| d.pid == *pid)
        })
    });
    let mut senders: Vec<_> = got.iter().map(|(_, _, s)| *s).collect();
    senders.dedup();
    (all && senders.len() == 1).then(|| senders[0])
}

/// Checks `wanted` on this adapter and car and turns on what passed.
/// Never fails: anything wrong leaves the standard behaviour, with a reason.
pub fn apply(elm: &mut Elm327, wanted: LinkOptimization) -> OptimizationStatus {
    elm.set_optimization(LinkOptimization::STANDARD);
    elm.set_wanted_optimization(wanted);
    let status = |active, reason| OptimizationStatus {
        wanted,
        active,
        reason,
    };
    let result = if wanted.is_standard() {
        status(wanted, None)
    } else if !elm.info.is_can() {
        status(LinkOptimization::STANDARD, Some(reason::NOT_CAN))
    } else if !wanted.response_count {
        status(wanted, None)
    } else {
        elm.set_optimization(wanted);
        match check_digit(elm) {
            Ok(()) => status(wanted, None),
            Err(why) => status(LinkOptimization::STANDARD, Some(why)),
        }
    };
    if elm.optimization() != result.active {
        elm.set_optimization(result.active);
    }
    let text = match result.reason {
        None if result.active.is_standard() => "connection profile: standard mode".to_string(),
        None => format!(
            "connection profile: optimized mode on ({:?})",
            result.active
        ),
        Some(why) => format!("connection profile: back to standard mode ({why})"),
    };
    elm.log_info(&text);
    result
}

/// Asks one single-frame group without and then with the digit; both must
/// give every PID, from the same single unit.
fn check_digit(elm: &mut Elm327) -> std::result::Result<(), &'static str> {
    let pids = check_pids(elm);
    let Some(group) = single_frame_groups(&pids).into_iter().find(|g| g.len() > 1) else {
        return Err(reason::NO_PIDS);
    };
    let mut sender = None;
    for _ in 0..2 {
        let got = elm
            .read_live_once(&group, false)
            .map_err(|_| reason::NO_PIDS)?;
        if elm.last_live_senders() > 1 {
            return Err(reason::SEVERAL_UNITS);
        }
        match complete_from(&group, &got) {
            None => return Err(reason::CHECK_FAILED),
            Some(None) => return Err(reason::NO_HEADERS),
            Some(Some(id)) if sender.is_some_and(|previous| previous != id) => {
                return Err(reason::CHECK_FAILED);
            }
            Some(Some(id)) => sender = Some(id),
        }
    }
    let sender = sender.ok_or(reason::NO_HEADERS)?;
    for _ in 0..5 {
        match elm.read_live_once(&group, true) {
            Ok(got)
                if elm.last_live_senders() == 1
                    && complete_from(&group, &got) == Some(Some(sender)) => {}
            Err(ObdError::UnknownCommand) => return Err(reason::REFUSED),
            _ => return Err(reason::CHECK_FAILED),
        }
    }
    elm.mark_digit_checked(&group, sender);
    Ok(())
}

/// One measured way of reading (standard or optimized).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkTestRound {
    /// Values read per second.
    pub readings_per_s: f64,
    /// Middle request time, in milliseconds.
    pub median_ms: f64,
    pub requests: u32,
    /// Requests that failed, missed a PID or needed a retry without the digit.
    pub failures: u32,
}

/// Result of "Test my connection": both ways measured on this adapter and car.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkTestReport {
    pub standard: LinkTestRound,
    /// `None` when the optimized way could not even start (see `reason`).
    pub optimized: Option<LinkTestRound>,
    /// What to save in the profile.
    pub recommended: LinkOptimization,
    /// Gain of the optimized way, in percent of the standard one.
    pub gain_percent: Option<f64>,
    pub reason: Option<&'static str>,
    /// PIDs measured.
    pub pids: Vec<u8>,
}

/// Smallest gain worth a profile, in percent.
const MIN_GAIN_PERCENT: f64 = 10.0;
/// Most failures accepted in the optimized rounds (one per thousand).
const MAX_FAILURE_RATIO: f64 = 0.001;

#[derive(Default)]
struct Tally {
    readings: u32,
    times: Vec<f64>,
    failures: u32,
    elapsed: Duration,
}

impl Tally {
    fn round(&self) -> LinkTestRound {
        let mut times = self.times.clone();
        times.sort_by(f64::total_cmp);
        let median_ms = times.get(times.len() / 2).copied().unwrap_or_default();
        let secs = self.elapsed.as_secs_f64();
        LinkTestRound {
            readings_per_s: if secs > 0.0 {
                (f64::from(self.readings) / secs * 10.0).round() / 10.0
            } else {
                0.0
            },
            median_ms: (median_ms * 10.0).round() / 10.0,
            requests: times.len() as u32,
            failures: self.failures,
        }
    }
}

/// Reads `pids` the way `mode` says for `budget`, adding to `tally`.
/// Returns false when the optimized way was turned off on the way.
fn measure(
    elm: &mut Elm327,
    pids: &[u8],
    mode: LinkOptimization,
    budget: Duration,
    tally: &mut Tally,
    cancel: &AtomicBool,
) -> Result<bool> {
    let groups: Vec<Vec<u8>> = if mode.short_groups {
        single_frame_groups(pids)
    } else {
        pids.chunks(MAX_PIDS_PER_REQUEST)
            .map(<[u8]>::to_vec)
            .collect()
    };
    let start = Instant::now();
    while start.elapsed() < budget {
        for group in &groups {
            if cancel.load(Ordering::Relaxed) {
                tally.elapsed += start.elapsed();
                return Err(ObdError::Refused(CANCELLED));
            }
            let asked = Instant::now();
            let result = elm.read_live_pids(group);
            tally.times.push(asked.elapsed().as_secs_f64() * 1000.0);
            match result {
                Ok(got) => {
                    let read = group
                        .iter()
                        .filter(|pid| {
                            got.iter().any(|(key, _, _)| {
                                crate::pid::find_by_key(key).is_some_and(|d| d.pid == **pid)
                            })
                        })
                        .count();
                    tally.readings += read as u32;
                    if read < group.len() || elm.digit_retried() {
                        tally.failures += 1;
                    }
                }
                Err(
                    e @ (ObdError::NotConnected | ObdError::Connection(_) | ObdError::AdapterReset),
                ) => return Err(e),
                Err(e) if elm.link_lost() => return Err(e),
                Err(_) => tally.failures += 1,
            }
            if elm.optimization() != mode {
                tally.elapsed += start.elapsed();
                return Ok(false);
            }
        }
    }
    tally.elapsed += start.elapsed();
    Ok(true)
}

/// Code of the refusal returned when the person cancels the test.
pub const CANCELLED: &str = "link_test_cancelled";

/// "Test my connection": rounds standard, optimized, standard, optimized
/// (to even out changes in the car), `budget` in all. Only reads. The
/// profile in use before the test is put back at the end.
pub fn run_link_test(elm: &mut Elm327, budget: Duration) -> Result<LinkTestReport> {
    run_link_test_cancellable(elm, budget, &AtomicBool::new(false))
}

/// Like [`run_link_test`], but stops at the next request when `cancel` is
/// set (error [`CANCELLED`]). Whatever way it ends, the profile asked for
/// before the test is put back.
pub fn run_link_test_cancellable(
    elm: &mut Elm327,
    budget: Duration,
    cancel: &AtomicBool,
) -> Result<LinkTestReport> {
    let before = elm.wanted_optimization();
    let result = measure_both_ways(elm, budget, cancel);
    if matches!(
        result,
        Err(ObdError::NotConnected
            | ObdError::Connection(_)
            | ObdError::Io(_)
            | ObdError::AdapterReset)
    ) {
        // The link is gone: only remember what was asked; the check runs
        // again when the program reconnects.
        elm.set_optimization(LinkOptimization::STANDARD);
        elm.set_wanted_optimization(before);
    } else {
        apply(elm, before);
    }
    let report = result?;
    elm.log_info(&format!(
        "connection test: standard {:.1}/s, optimized {}, recommended {:?}",
        report.standard.readings_per_s,
        report
            .optimized
            .as_ref()
            .map_or("-".into(), |o| format!("{:.1}/s", o.readings_per_s)),
        report.recommended
    ));
    Ok(report)
}

fn measure_both_ways(
    elm: &mut Elm327,
    budget: Duration,
    cancel: &AtomicBool,
) -> Result<LinkTestReport> {
    let pids = check_pids(elm);
    if pids.is_empty() {
        return Err(ObdError::NoData);
    }
    let round = budget / 4;
    let mut standard = Tally::default();
    let mut optimized = Tally::default();
    let mut reason = None;
    let mut tried = false;
    for step in 0..4 {
        if step % 2 == 0 {
            apply(elm, LinkOptimization::STANDARD);
            measure(
                elm,
                &pids,
                LinkOptimization::STANDARD,
                round,
                &mut standard,
                cancel,
            )?;
            continue;
        }
        let status = apply(elm, LinkOptimization::OPTIMIZED);
        if let Some(why) = status.reason {
            reason = Some(why);
            break;
        }
        tried = true;
        if !measure(
            elm,
            &pids,
            LinkOptimization::OPTIMIZED,
            round,
            &mut optimized,
            cancel,
        )? {
            reason = Some(reason::FALLBACK);
            break;
        }
    }
    let standard = standard.round();
    let optimized = tried.then(|| optimized.round());
    let gain_percent = optimized
        .as_ref()
        .filter(|_| standard.readings_per_s > 0.0)
        .map(|o| ((o.readings_per_s / standard.readings_per_s - 1.0) * 1000.0).round() / 10.0);
    let worth = reason.is_none()
        && gain_percent.is_some_and(|g| g >= MIN_GAIN_PERCENT)
        && optimized
            .as_ref()
            .is_some_and(|o| f64::from(o.failures) <= f64::from(o.requests) * MAX_FAILURE_RATIO);
    Ok(LinkTestReport {
        standard,
        optimized,
        recommended: if worth {
            LinkOptimization::OPTIMIZED
        } else {
            LinkOptimization::STANDARD
        },
        gain_percent,
        reason,
        pids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimized_read_retries_if_the_sender_changes() {
        use crate::elm327::ElmConfig;
        use crate::transport::scripted::ScriptedTransport;

        let transport = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("010D", "7E8 03 41 0D 50\r>")
            .expect("010D1", "7E9 03 41 0D 09\r>")
            .expect("010D", "7E8 03 41 0D 51\r>");
        let mut elm = Elm327::new(Box::new(transport), ElmConfig::default());
        elm.info.protocol_number = "A6".into();
        elm.set_optimization(LinkOptimization::OPTIMIZED);
        assert_eq!(elm.read_live_pids(&[0x0D]).unwrap()[0].1, 80.0);
        assert!(!elm.digit_retried());
        assert_eq!(
            elm.read_live_pids(&[0x0D]).unwrap(),
            [("speed".into(), 81.0, Some(0x7E8))]
        );
        assert!(elm.digit_retried());
    }

    #[test]
    fn answer_sizes_and_single_frame_groups() {
        // 41 0C a b 0D a 05 a = 8 bytes: does not fit.
        assert_eq!(answer_bytes(&[0x0C, 0x0D]), Some(6));
        assert!(fits_single_frame(&[0x0C, 0x0D]));
        assert!(!fits_single_frame(&[0x0C, 0x0D, 0x05]));
        assert!(fits_single_frame(&[0x0D, 0x05, 0x04]));
        assert!(!fits_single_frame(&[]));
        assert_eq!(answer_bytes(&[0xFE]), None);
        assert_eq!(
            single_frame_groups(&[0x0C, 0x0D, 0x05, 0x04, 0x11, 0x0B, 0x0F]),
            vec![vec![0x0C, 0x0D], vec![0x05, 0x04, 0x11], vec![0x0B, 0x0F]]
        );
    }

    #[test]
    fn a_large_pid_gets_a_request_of_its_own() {
        // PID 0x24 carries 4 data bytes: 41 24 a b c d = 6 bytes, alone.
        let groups = single_frame_groups(&[0x24, 0x0D, 0x05]);
        assert_eq!(groups, vec![vec![0x24], vec![0x0D, 0x05]]);
        assert!(groups.iter().all(|g| fits_single_frame(g)));
    }

    #[test]
    fn standard_profile_is_the_default() {
        assert!(LinkOptimization::default().is_standard());
        let saved: LinkOptimization = serde_json::from_str("{}").unwrap();
        assert!(saved.is_standard());
        let json = serde_json::to_string(&LinkOptimization::OPTIMIZED).unwrap();
        assert_eq!(json, r#"{"shortGroups":true,"responseCount":true}"#);
    }
}

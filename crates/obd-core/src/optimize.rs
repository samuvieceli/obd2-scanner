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
    pub const SHORT_GROUPS: Self = Self {
        short_groups: true,
        response_count: false,
    };
    pub const RESPONSE_COUNT: Self = Self {
        short_groups: false,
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

fn is_fatal_link_error(err: &ObdError, elm: &Elm327) -> bool {
    elm.link_lost()
        || matches!(
            err,
            ObdError::NotConnected
                | ObdError::Connection(_)
                | ObdError::Io(_)
                | ObdError::Port(..)
                | ObdError::AdapterReset
        )
}

enum CheckError {
    Incompat(&'static str),
    Fatal(ObdError),
}

/// Checks `wanted` on this adapter and car and turns on what passed.
/// Recoverable incompatibilities leave standard behaviour with a reason; fatal
/// link/transport/reset errors are propagated to the caller.
pub fn apply(elm: &mut Elm327, wanted: LinkOptimization) -> Result<OptimizationStatus> {
    apply_checked(elm, wanted, &AtomicBool::new(false))
}

fn apply_checked(
    elm: &mut Elm327,
    wanted: LinkOptimization,
    cancel: &AtomicBool,
) -> Result<OptimizationStatus> {
    elm.set_optimization(LinkOptimization::STANDARD);
    elm.set_wanted_optimization(wanted);
    let status = |active, reason| OptimizationStatus {
        wanted,
        active,
        reason,
    };
    let result = if elm.link_lost() {
        return Err(ObdError::NotConnected);
    } else if wanted.is_standard() {
        status(wanted, None)
    } else if !elm.info.is_can() {
        status(LinkOptimization::STANDARD, Some(reason::NOT_CAN))
    } else if wanted.short_groups && !elm.config.multi_pid {
        status(LinkOptimization::STANDARD, Some(reason::NO_PIDS))
    } else {
        elm.set_optimization(wanted);
        let check = if wanted.response_count {
            check_digit(elm, cancel)
        } else {
            check_short_groups(elm, cancel)
        };
        match check {
            Ok(()) => status(wanted, None),
            Err(CheckError::Incompat(why)) => status(LinkOptimization::STANDARD, Some(why)),
            Err(CheckError::Fatal(err)) => {
                elm.set_optimization(LinkOptimization::STANDARD);
                elm.set_wanted_optimization(wanted);
                return Err(err);
            }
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
    Ok(result)
}

pub(crate) fn count_read(pids: &[u8], got: &[(String, f64, Option<u32>)]) -> usize {
    pids.iter()
        .filter(|pid| {
            got.iter().any(|(key, value, _)| {
                value.is_finite() && crate::pid::find_by_key(key).is_some_and(|d| d.pid == **pid)
            })
        })
        .count()
}

fn check_short_groups(
    elm: &mut Elm327,
    cancel: &AtomicBool,
) -> std::result::Result<(), CheckError> {
    let pids = check_pids(elm);
    let group = single_frame_groups(&pids)
        .into_iter()
        .find(|g| g.len() > 1)
        .ok_or(CheckError::Incompat(reason::NO_PIDS))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(CheckError::Incompat(CANCELLED));
    }
    let got = match elm.read_live_once(&group, false) {
        Ok(got) => got,
        Err(err) if is_fatal_link_error(&err, elm) => return Err(CheckError::Fatal(err)),
        Err(_) => return Err(CheckError::Incompat(reason::CHECK_FAILED)),
    };
    if count_read(&group, &got) != group.len() {
        return Err(CheckError::Incompat(reason::CHECK_FAILED));
    }
    Ok(())
}

/// Asks one single-frame group without and then with the digit; both must
/// give every PID, from the same single unit.
fn check_digit(elm: &mut Elm327, cancel: &AtomicBool) -> std::result::Result<(), CheckError> {
    let pids = check_pids(elm);
    let group = if elm.config.multi_pid {
        single_frame_groups(&pids)
            .into_iter()
            .find(|group| group.len() > 1)
    } else {
        None
    }
    .or_else(|| {
        pids.iter()
            .chain(&elm.info.supported_pids)
            .copied()
            .find(|pid| fits_single_frame(&[*pid]))
            .map(|pid| vec![pid])
    })
    .ok_or(CheckError::Incompat(reason::NO_PIDS))?;
    let mut sender = None;
    for _ in 0..2 {
        if cancel.load(Ordering::Relaxed) {
            return Err(CheckError::Incompat(CANCELLED));
        }
        let got = match elm.read_live_once(&group, false) {
            Ok(got) => got,
            Err(err) if is_fatal_link_error(&err, elm) => return Err(CheckError::Fatal(err)),
            Err(_) => return Err(CheckError::Incompat(reason::NO_PIDS)),
        };
        if elm.last_live_senders() > 1 {
            return Err(CheckError::Incompat(reason::SEVERAL_UNITS));
        }
        match complete_from(&group, &got) {
            None => return Err(CheckError::Incompat(reason::CHECK_FAILED)),
            Some(None) => return Err(CheckError::Incompat(reason::NO_HEADERS)),
            Some(Some(id)) if sender.is_some_and(|previous| previous != id) => {
                return Err(CheckError::Incompat(reason::CHECK_FAILED));
            }
            Some(Some(id)) => sender = Some(id),
        }
    }
    let sender = sender.ok_or(CheckError::Incompat(reason::NO_HEADERS))?;
    for _ in 0..5 {
        if cancel.load(Ordering::Relaxed) {
            return Err(CheckError::Incompat(CANCELLED));
        }
        match elm.read_live_once(&group, true) {
            Ok(got)
                if elm.last_live_senders() == 1
                    && complete_from(&group, &got) == Some(Some(sender)) => {}
            Err(ObdError::UnknownCommand) => return Err(CheckError::Incompat(reason::REFUSED)),
            Err(err) if is_fatal_link_error(&err, elm) => return Err(CheckError::Fatal(err)),
            _ => return Err(CheckError::Incompat(reason::CHECK_FAILED)),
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
    /// Latency below which 95% of requests completed.
    pub p95_ms: f64,
    pub requests: u32,
    /// Requests that failed, missed a PID or needed a retry without the digit.
    pub failures: u32,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkTestMode {
    #[default]
    Basic,
    Complete,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkTestCandidate {
    pub rule: LinkOptimization,
    pub round: LinkTestRound,
    pub reason: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkTestScenario {
    pub name: &'static str,
    pub pids: Vec<u8>,
    pub candidates: Vec<LinkTestCandidate>,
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scenarios: Vec<LinkTestScenario>,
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
        let p95_ms = times
            .get((times.len() * 95).div_ceil(100).saturating_sub(1))
            .copied()
            .unwrap_or_default();
        let secs = self.elapsed.as_secs_f64();
        LinkTestRound {
            readings_per_s: if secs > 0.0 {
                (f64::from(self.readings) / secs * 10.0).round() / 10.0
            } else {
                0.0
            },
            median_ms: (median_ms * 10.0).round() / 10.0,
            p95_ms: (p95_ms * 10.0).round() / 10.0,
            requests: times.len() as u32,
            failures: self.failures,
        }
    }
}

pub type LinkTestReadings = Vec<(String, f64, Option<u32>)>;

/// The app supplies its live polling planner, with fresh state for every round.
pub trait LinkTestSchedule {
    fn reset(&mut self, pids: &[u8], mode: LinkOptimization, multi: bool);
    fn next_groups(&mut self, elm: &Elm327, now: Instant) -> Vec<Vec<u8>>;
    fn observe(&mut self, _: &[u8], _: &Result<LinkTestReadings>, _: Instant) {}
}

#[derive(Default)]
struct FixedSchedule(Vec<Vec<u8>>);

impl LinkTestSchedule for FixedSchedule {
    fn reset(&mut self, pids: &[u8], mode: LinkOptimization, multi: bool) {
        self.0 = if !multi {
            pids.iter().map(|pid| vec![*pid]).collect()
        } else if mode.short_groups {
            single_frame_groups(pids)
        } else {
            pids.chunks(MAX_PIDS_PER_REQUEST)
                .map(<[u8]>::to_vec)
                .collect()
        };
    }

    fn next_groups(&mut self, _: &Elm327, _: Instant) -> Vec<Vec<u8>> {
        self.0.clone()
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
    schedule: &mut impl LinkTestSchedule,
) -> Result<bool> {
    schedule.reset(pids, mode, elm.config.multi_pid && elm.info.is_can());
    let start = Instant::now();
    'cycles: while start.elapsed() < budget {
        check_cancel(cancel)?;
        let groups = schedule.next_groups(elm, Instant::now());
        if groups.is_empty() {
            std::thread::sleep(
                Duration::from_millis(10).min(budget.saturating_sub(start.elapsed())),
            );
            continue;
        }
        for group in &groups {
            if start.elapsed() >= budget {
                break 'cycles;
            }
            check_cancel(cancel)?;
            let asked = Instant::now();
            let result = elm.read_live_pids(group);
            tally.times.push(asked.elapsed().as_secs_f64() * 1000.0);
            schedule.observe(group, &result, asked);
            match result {
                Ok(got) => {
                    let read = count_read(group, &got);
                    tally.readings += read as u32;
                    if read < group.len() || elm.digit_retried() {
                        tally.failures += 1;
                    }
                }
                Err(e) if is_fatal_link_error(&e, elm) => return Err(e),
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
    run_link_test_mode(elm, LinkTestMode::Basic, budget, cancel)
}

pub fn run_link_test_mode(
    elm: &mut Elm327,
    mode: LinkTestMode,
    budget: Duration,
    cancel: &AtomicBool,
) -> Result<LinkTestReport> {
    run_link_test_with_schedule(elm, mode, budget, cancel, &mut FixedSchedule::default())
}

pub fn run_link_test_with_schedule(
    elm: &mut Elm327,
    mode: LinkTestMode,
    budget: Duration,
    cancel: &AtomicBool,
    schedule: &mut impl LinkTestSchedule,
) -> Result<LinkTestReport> {
    check_cancel(cancel)?;
    if elm.link_lost() {
        return Err(ObdError::NotConnected);
    }
    let before = elm.wanted_optimization();
    let active_before = elm.optimization();
    let result = match mode {
        LinkTestMode::Basic => measure_both_ways(elm, budget, cancel, schedule),
        LinkTestMode::Complete => measure_complete(elm, budget, cancel, schedule),
    };
    let _ = elm.take_optimization_event();
    if elm.link_lost() || matches!(&result, Err(e) if is_fatal_link_error(e, elm)) {
        // The link is gone: only remember what was asked; the check runs
        // again when the program reconnects.
        elm.set_optimization(LinkOptimization::STANDARD);
        elm.set_wanted_optimization(before);
    } else {
        let restore = apply_checked(elm, active_before, &AtomicBool::new(false));
        elm.set_wanted_optimization(before);
        if let Err(err) = restore {
            elm.set_optimization(LinkOptimization::STANDARD);
            if is_fatal_link_error(&err, elm) || result.is_ok() {
                return Err(err);
            }
        }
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
    schedule: &mut impl LinkTestSchedule,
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
        check_cancel(cancel)?;
        if step % 2 == 0 {
            apply(elm, LinkOptimization::STANDARD)?;
            measure(
                elm,
                &pids,
                LinkOptimization::STANDARD,
                round,
                &mut standard,
                cancel,
                schedule,
            )?;
            continue;
        }
        let status = apply_checked(elm, LinkOptimization::OPTIMIZED, cancel)?;
        check_cancel(cancel)?;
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
            schedule,
        )? {
            reason = Some(reason::FALLBACK);
            break;
        }
    }
    check_cancel(cancel)?;
    let standard = standard.round();
    let optimized = tried.then(|| optimized.round());
    let gain_percent = optimized
        .as_ref()
        .filter(|_| standard.readings_per_s > 0.0)
        .map(|o| ((o.readings_per_s / standard.readings_per_s - 1.0) * 1000.0).round() / 10.0);
    let worth = reason.is_none()
        && stable(&standard)
        && gain_percent.is_some_and(|g| g >= MIN_GAIN_PERCENT)
        && optimized.as_ref().is_some_and(stable);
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
        scenarios: Vec::new(),
    })
}

const COMPLETE_RULES: [LinkOptimization; 4] = [
    LinkOptimization::STANDARD,
    LinkOptimization::SHORT_GROUPS,
    LinkOptimization::RESPONSE_COUNT,
    LinkOptimization::OPTIMIZED,
];

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ObdError::Refused(CANCELLED));
    }
    Ok(())
}

fn complete_workloads(elm: &Elm327) -> Vec<(&'static str, Vec<u8>)> {
    const MIXED: &[u8] = &[0x0D, 0x05, 0x0C, 0x10, 0x11, 0x0F, 0x42];
    const WIDE: &[u8] = &[
        0x0C, 0x0D, 0x05, 0x04, 0x11, 0x10, 0x0B, 0x0F, 0x42, 0x33, 0x46, 0x5E,
    ];
    let supported = &elm.info.supported_pids;
    [
        ("fast", &[0x0C, 0x0D][..]),
        ("mixed", MIXED),
        ("wide", WIDE),
    ]
    .into_iter()
    .filter_map(|(name, pids)| {
        let pids: Vec<_> = pids
            .iter()
            .copied()
            .filter(|pid| supported.contains(pid))
            .collect();
        (!pids.is_empty()).then_some((name, pids))
    })
    .collect()
}

fn measure_complete(
    elm: &mut Elm327,
    budget: Duration,
    cancel: &AtomicBool,
    schedule: &mut impl LinkTestSchedule,
) -> Result<LinkTestReport> {
    check_cancel(cancel)?;
    let workloads = complete_workloads(elm);
    if workloads.is_empty() {
        return Err(ObdError::NoData);
    }
    let slice = budget / (2 * (workloads.len() * COMPLETE_RULES.len()) as u32);
    let mut totals: [Tally; 4] = std::array::from_fn(|_| Tally::default());
    let mut scenarios = Vec::new();
    for (name, pids) in workloads {
        let mut tallies: [Tally; 4] = std::array::from_fn(|_| Tally::default());
        let mut reasons = [None; 4];
        // Reverse the order on the second pass to reduce the effect of drift.
        for i in [0, 1, 2, 3, 3, 2, 1, 0] {
            check_cancel(cancel)?;
            if reasons[i].is_some() {
                continue;
            }
            let status = apply_checked(elm, COMPLETE_RULES[i], cancel)?;
            check_cancel(cancel)?;
            if let Some(reason) = status.reason {
                reasons[i] = Some(reason);
            } else if !measure(
                elm,
                &pids,
                COMPLETE_RULES[i],
                slice,
                &mut tallies[i],
                cancel,
                schedule,
            )? {
                reasons[i] = Some(reason::FALLBACK);
            }
        }
        let candidates = tallies
            .into_iter()
            .enumerate()
            .map(|(i, tally)| {
                let round = tally.round();
                totals[i].readings += tally.readings;
                totals[i].failures += tally.failures;
                totals[i].elapsed += tally.elapsed;
                totals[i].times.extend(tally.times);
                LinkTestCandidate {
                    rule: COMPLETE_RULES[i],
                    round,
                    reason: reasons[i],
                }
            })
            .collect();
        scenarios.push(LinkTestScenario {
            name,
            pids,
            candidates,
        });
    }
    check_cancel(cancel)?;
    let rounds = totals.map(|total| total.round());
    let (winner, gain_percent) = complete_winner(&scenarios);
    let mut pids: Vec<_> = scenarios
        .iter()
        .flat_map(|s| s.pids.iter().copied())
        .collect();
    pids.sort_unstable();
    pids.dedup();
    Ok(LinkTestReport {
        standard: rounds[0].clone(),
        optimized: (winner != 0).then(|| rounds[winner].clone()),
        recommended: COMPLETE_RULES[winner],
        gain_percent,
        reason: None,
        pids,
        scenarios,
    })
}

fn stable(round: &LinkTestRound) -> bool {
    round.requests >= 4
        && round.readings_per_s > 0.0
        && f64::from(round.failures) <= f64::from(round.requests) * MAX_FAILURE_RATIO
}

fn complete_winner(scenarios: &[LinkTestScenario]) -> (usize, Option<f64>) {
    let mut winner = 0;
    let mut best_gain = None;
    for i in 1..COMPLETE_RULES.len() {
        let mut sum = 0.0;
        let qualifies = scenarios.iter().all(|scenario| {
            let standard = &scenario.candidates[0].round;
            let candidate = &scenario.candidates[i];
            let round = &candidate.round;
            if candidate.reason.is_some() || !stable(standard) || !stable(round) {
                return false;
            }
            let ratio = round.readings_per_s / standard.readings_per_s;
            sum += (ratio - 1.0) * 100.0;
            ratio >= 0.9 && round.p95_ms <= (standard.p95_ms * 1.25).max(standard.p95_ms + 10.0)
        });
        let gain = sum / scenarios.len() as f64;
        if qualifies && gain >= MIN_GAIN_PERCENT && best_gain.is_none_or(|best| gain > best) {
            winner = i;
            best_gain = Some(gain);
        }
    }
    (winner, best_gain.map(|gain| (gain * 10.0).round() / 10.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_requires_good_speed_and_latency_in_every_workload() {
        let scenario = |rates: [f64; 4]| LinkTestScenario {
            name: "mixed",
            pids: vec![0x0C, 0x0D],
            candidates: COMPLETE_RULES
                .into_iter()
                .zip(rates)
                .map(|(rule, readings_per_s)| LinkTestCandidate {
                    rule,
                    reason: None,
                    round: LinkTestRound {
                        readings_per_s,
                        requests: 40,
                        median_ms: 12.0,
                        p95_ms: 20.0,
                        failures: 0,
                    },
                })
                .collect(),
        };
        let mut cases = [
            scenario([100.0, 115.0, 150.0, 180.0]),
            scenario([100.0, 115.0, 80.0, 180.0]),
        ];
        cases[1].candidates[3].round.p95_ms = 80.0;
        assert_eq!(complete_winner(&cases), (1, Some(15.0)));
        cases[0].candidates[0].round.requests = 3;
        assert_eq!(complete_winner(&cases), (0, None));
    }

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

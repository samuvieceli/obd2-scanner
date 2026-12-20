//! Live polling: which parameters to ask, in which groups and how often.

use super::*;

/// Shortest polling cycle when nothing answers (no busy loop on a quiet car).
pub(super) const EMPTY_CYCLE_MS: u64 = 200;
/// Quiet cycles in a row before the pause between them grows.
pub(super) const EMPTY_CYCLES_BEFORE_BACKOFF: u32 = 3;
/// Longest pause between cycles while nothing answers.
pub(super) const EMPTY_BACKOFF_MAX: Duration = Duration::from_secs(5);

/// Polling settings changed by UI messages.
pub(super) struct Ctx {
    pub(super) live: Vec<String>,
    pub(super) polling: bool,
    pub(super) live_revision: u64,
    pub(super) mode: PollingMode,
    pub(super) precise_until: Option<Instant>,
    pub(super) last_attempt: HashMap<String, Instant>,
    pub(super) failures: HashMap<String, ReadFailures>,
    pub(super) observed: HashSet<String>,
    pub(super) next_sample: HashMap<String, Instant>,
    pub(super) next_probe: Instant,
    pub(super) smaller_groups: HashSet<Vec<u8>>,
    /// Connection profile in use: requests that fit one CAN frame.
    pub(super) short_groups: bool,
    /// Polling cycles in a row where nothing answered.
    pub(super) empty_cycles: u32,
    pub(super) reset_fault_checks: bool,
}

#[derive(Default)]
pub(super) struct ReadFailures {
    pub(super) count: u32,
    pub(super) retry_at: Option<Instant>,
}

impl ReadFailures {
    pub(super) fn record(&mut self, confirmed: bool, now: Instant) -> bool {
        self.count = self.count.saturating_add(1);
        if self.count >= MAX_FAILURES {
            self.retry_at = confirmed.then_some(now + RETRY_INTERVAL);
        }
        self.count == MAX_FAILURES
    }
}

impl Ctx {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            live: Vec::new(),
            polling: false,
            live_revision: 0,
            mode: PollingMode::Normal,
            precise_until: None,
            last_attempt: HashMap::new(),
            failures: HashMap::new(),
            observed: HashSet::new(),
            next_sample: HashMap::new(),
            next_probe: now,
            smaller_groups: HashSet::new(),
            short_groups: false,
            empty_cycles: 0,
            reset_fault_checks: false,
        }
    }

    pub(super) fn set_live(&mut self, keys: Vec<String>) {
        if keys == self.live {
            return;
        }
        self.live_revision += 1;
        self.failures.retain(|key, _| keys.contains(key));
        self.next_sample.retain(|key, _| keys.contains(key));
        self.smaller_groups.clear();
        self.live = keys;
    }

    pub(super) fn set_polling(&mut self, on: bool) {
        if on != self.polling {
            self.live_revision += 1;
        }
        if on && !self.polling {
            self.failures.clear();
            self.next_sample.clear();
        }
        self.polling = on;
    }

    pub(super) fn configure(&mut self, mut keys: Vec<String>, on: bool, mode: Option<PollingMode>) {
        // A background refresh must not replace the guided test's selection
        // or drop speed from a performance test. Exiting sends Normal explicitly.
        self.set_polling(on);
        match mode {
            Some(mode) => self.set_mode(mode, Instant::now()),
            None if self.mode == PollingMode::Guided => return,
            None if matches!(self.mode, PollingMode::Performance | PollingMode::Precise)
                && !keys.iter().any(|key| key == "speed") =>
            {
                keys.insert(0, "speed".into());
            }
            None => {}
        }
        self.set_live(keys);
    }

    pub(super) fn set_mode(&mut self, mode: PollingMode, now: Instant) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        self.live_revision += 1;
        self.precise_until = (mode == PollingMode::Precise).then(|| now + Duration::from_secs(120));
        self.last_attempt.clear();
        self.next_sample.clear();
    }

    pub(super) fn expire_precision(&mut self, now: Instant) {
        if self.precise_until.is_some_and(|until| now >= until) {
            self.set_mode(PollingMode::Performance, now);
        }
    }

    pub(super) fn finish_group(
        &mut self,
        group: &Group,
        result: &Result<GroupReadings, ObdError>,
        now: Instant,
    ) -> bool {
        let split = should_split_group(group, result);
        if split {
            self.smaller_groups.insert(group.pids.clone());
        } else {
            self.schedule_next(group, now);
        }
        split
    }

    pub(super) fn record_missing(
        &mut self,
        info: &AdapterInfo,
        key: &str,
        answered: bool,
        now: Instant,
    ) -> bool {
        let support = key_support(info, key);
        let observed = self.observed.contains(key);
        let confirmed = support == Some(true) || observed;
        // If nothing answered, leave established OBD parameters to the
        // quiet-vehicle backoff. Already deferred probes still move their deadline.
        let failures = self.failures.entry(key.to_owned()).or_default();
        (answered || support.is_none() || observed || failures.count >= MAX_FAILURES)
            && failures.record(confirmed, now)
    }

    pub(super) fn schedule_next(&mut self, group: &Group, now: Instant) {
        for key in &group.keys {
            // Each guided test selects the signals it needs at full rate.
            // Ethanol content only needs occasional sampling.
            if self.mode == PollingMode::Guided && key != "ethanol_percent" {
                continue;
            }
            // The band of each parameter (owner's rule, `obd_core::rate`):
            // critical and fast-changing ones have no pause.
            let interval = if key == BATTERY_VOLTAGE_KEY {
                Duration::from_millis(250)
            } else {
                match obd_core::rate::of(key).interval() {
                    Some(interval) => interval,
                    None => continue,
                }
            };
            self.next_sample.insert(key.clone(), now + interval);
        }
    }
}

pub(super) fn key_support(info: &AdapterInfo, key: &str) -> Option<bool> {
    if key == BATTERY_VOLTAGE_KEY {
        None
    } else if maker::request_of(key).is_some() {
        if info.is_can() { None } else { Some(false) }
    } else {
        pid::find_by_key(key).map_or(Some(false), |def| info.pid_support(def.pid, key))
    }
}

/// One request of a polling cycle: the PIDs asked (empty = adapter battery
/// voltage), or a manufacturer request, and the live keys it answers.
pub(super) struct Group {
    pub(super) pids: Vec<u8>,
    pub(super) maker: Option<maker::RequestId>,
    pub(super) keys: Vec<String>,
    pub(super) is_probe: bool,
}

pub(super) type GroupReadings = optimize::LinkTestReadings;

pub(super) fn read_group(elm: &mut Elm327, group: &Group) -> Result<GroupReadings, ObdError> {
    match (group.maker, group.pids.as_slice()) {
        (Some(id), _) => maker::read(elm, id, &group.keys).map(|values| {
            let sender = maker::sender_of(id);
            values
                .into_iter()
                .map(|(key, value)| (key, value, sender))
                .collect()
        }),
        (None, []) => elm
            .battery_voltage()
            .map(|value| vec![(BATTERY_VOLTAGE_KEY.to_owned(), value, None)]),
        (None, pids) => elm.read_live_pids(pids),
    }
}

/// Splits the live keys into requests. Keys sharing a PID (or a
/// manufacturer request) are read together; unknown keys are skipped.
/// Manufacturer requests come last, so the adapter switches its addressing
/// to single control units once per cycle.
pub(super) fn request_groups(
    live: &[String],
    multi: bool,
    short: bool,
    smaller: &HashSet<Vec<u8>>,
) -> Vec<Group> {
    request_groups_sized(live, if multi { 6 } else { 1 }, short, smaller)
}

/// `short`: connection profile with groups whose answer fits one CAN frame
/// (see `obd_core::optimize`), instead of `capacity` PIDs per request.
pub(super) fn request_groups_sized(
    live: &[String],
    capacity: usize,
    short: bool,
    smaller: &HashSet<Vec<u8>>,
) -> Vec<Group> {
    let mut groups = Vec::new();
    let mut voltage = None;
    let mut per_pid: Vec<(u8, Vec<String>)> = Vec::new();
    let mut per_request: Vec<Group> = Vec::new();
    for key in live {
        if key == BATTERY_VOLTAGE_KEY {
            voltage = Some(Group {
                pids: vec![],
                maker: None,
                keys: vec![key.clone()],
                is_probe: false,
            });
        } else if let Some(id) = maker::request_of(key) {
            match per_request.iter_mut().find(|g| g.maker == Some(id)) {
                Some(g) => g.keys.push(key.clone()),
                None => per_request.push(Group {
                    pids: vec![],
                    maker: Some(id),
                    keys: vec![key.clone()],
                    is_probe: false,
                }),
            }
        } else if let Some(def) = pid::find_by_key(key) {
            match per_pid.iter_mut().find(|(p, _)| *p == def.pid) {
                Some((_, keys)) => keys.push(key.clone()),
                None => per_pid.push((def.pid, vec![key.clone()])),
            }
        }
    }
    per_pid.sort_by_key(
        |(pid, _)| !matches!(pid, 0x0C | 0x0D | 0x11 | 0x14..=0x1B | 0x24..=0x2B | 0x34..=0x3B),
    );
    if short && capacity > 1 {
        let pids: Vec<u8> = per_pid.iter().map(|(pid, _)| *pid).collect();
        let mut start = 0;
        for group in optimize::single_frame_groups(&pids) {
            push_pid_group(&per_pid[start..start + group.len()], smaller, &mut groups);
            start += group.len();
        }
    } else {
        for chunk in per_pid.chunks(capacity) {
            push_pid_group(chunk, smaller, &mut groups);
        }
    }
    groups.extend(voltage);
    groups.extend(per_request);
    groups
}

pub(super) fn push_pid_group(
    chunk: &[(u8, Vec<String>)],
    smaller: &HashSet<Vec<u8>>,
    groups: &mut Vec<Group>,
) {
    let pids: Vec<_> = chunk.iter().map(|(pid, _)| *pid).collect();
    if pids.len() > 1 && smaller.contains(&pids) {
        let (left, right) = chunk.split_at(chunk.len().div_ceil(2));
        push_pid_group(left, smaller, groups);
        push_pid_group(right, smaller, groups);
        return;
    }
    groups.push(Group {
        pids,
        maker: None,
        keys: chunk
            .iter()
            .flat_map(|(_, keys)| keys.iter().cloned())
            .collect(),
        is_probe: false,
    });
}

/// Ordinary reads stay grouped. An overdue probe runs separately, so a
/// missing PID in a grouped response gets another chance on its own.
pub(super) fn polling_groups(
    ctx: &mut Ctx,
    keys: &[String],
    multi: bool,
    now: Instant,
) -> Vec<Group> {
    let mut normal = Vec::new();
    let mut overdue = Vec::new();
    let mut waiting = Vec::new();
    for key in keys {
        match ctx.failures.get(key) {
            Some(f) if f.count >= MAX_FAILURES => {
                if let Some(at) = f.retry_at.filter(|at| *at <= now) {
                    overdue.push((at, key));
                }
            }
            _ if ctx.next_sample.get(key).is_none_or(|&at| at <= now) => normal.push(key.clone()),
            _ => waiting.push(key),
        }
    }
    let mut groups = if ctx.mode == PollingMode::Performance {
        performance_groups(ctx, normal, multi)
    } else {
        request_groups(&normal, multi, ctx.short_groups, &ctx.smaller_groups)
    };
    if now >= ctx.next_probe {
        overdue.sort_by_key(|(at, _)| *at);
        let keys: Vec<_> = overdue.into_iter().map(|(_, key)| key.clone()).collect();
        let mut probes = request_groups(&keys, false, false, &ctx.smaller_groups);
        // Use the request containing the oldest due key, regardless of order.
        if let Some(first) = keys.first()
            && let Some(i) = probes.iter().position(|g| g.keys.contains(first))
        {
            let mut probe = probes.swap_remove(i);
            probe.is_probe = true;
            groups.push(probe);
        }
    }
    // A physical request can already return another selected field whose
    // regular deadline has not arrived. Take it without sending a new request.
    for key in waiting {
        let maker_request = maker::request_of(key);
        let pid = pid::find_by_key(key).map(|def| def.pid);
        if let Some(group) = groups.iter_mut().find(|group| {
            maker_request.is_some_and(|request| group.maker == Some(request))
                || pid.is_some_and(|pid| group.pids.contains(&pid))
        }) {
            group.keys.push(key.clone());
        }
    }
    groups
}

/// Uses the same grouping, intervals and failure state as the dashboard, but
/// keeps benchmark rounds away from the live frame and recording state.
pub(crate) struct LiveLinkTestSchedule {
    pub(super) ctx: Ctx,
    pub(super) multi: bool,
    pub(super) groups: Vec<Group>,
    pub(super) missing: Vec<String>,
    pub(super) answered: bool,
}

impl Default for LiveLinkTestSchedule {
    fn default() -> Self {
        Self {
            ctx: Ctx::new(Instant::now()),
            multi: false,
            groups: Vec::new(),
            missing: Vec::new(),
            answered: false,
        }
    }
}

impl optimize::LinkTestSchedule for LiveLinkTestSchedule {
    fn reset(&mut self, pids: &[u8], mode: optimize::LinkOptimization, multi: bool) {
        *self = Self::default();
        self.multi = multi;
        self.ctx.short_groups = multi && mode.short_groups;
        self.ctx.set_live(
            pids.iter()
                .filter_map(|&pid| pid::find(pid).map(|def| def.key.to_owned()))
                .collect(),
        );
    }

    fn next_groups(&mut self, elm: &Elm327, now: Instant) -> Vec<Vec<u8>> {
        for key in self.missing.drain(..) {
            self.ctx.record_missing(&elm.info, &key, self.answered, now);
        }
        self.answered = false;
        let keys = self.ctx.live.clone();
        self.groups = polling_groups(&mut self.ctx, &keys, self.multi, now);
        self.groups.iter().map(|group| group.pids.clone()).collect()
    }

    fn observe(&mut self, pids: &[u8], result: &Result<GroupReadings, ObdError>, started: Instant) {
        let Some(group) = self.groups.iter().find(|group| group.pids == pids) else {
            return;
        };
        let split = self.ctx.finish_group(group, result, started);
        for key in &group.keys {
            if result.as_ref().is_ok_and(|got| {
                got.iter()
                    .any(|(k, value, _)| k == key && value.is_finite())
            }) {
                self.answered = true;
                self.ctx.observed.insert(key.clone());
                self.ctx.failures.remove(key);
            } else if !split
                && (result.is_ok()
                    || result.as_ref().is_err_and(|error| {
                        if matches!(error, ObdError::UnableToConnect) {
                            return false;
                        }
                        matches!(
                            Outcome::of_error(error),
                            Outcome::Answered | Outcome::Suspicious
                        )
                    }))
            {
                self.missing.push(key.clone());
            }
        }
    }
}

/// Critical parameters of performance mode, by priority: read in every
/// cycle (owner's rule, 09/12/2026), never left to the rotation.
const PERFORMANCE_ALWAYS: &[&str] = &[
    "speed",
    "rpm",
    "throttle",
    "relative_throttle",
    "accel_pedal_d",
    "relative_pedal",
    "intake_map",
    "intake_map_a",
    "boost_pressure_a",
    "engine_load",
    // Manufacturer turbo readings (owner, 09/12/2026, together with the
    // engine route of PR #261: one read costs ~15 ms instead of ~95 ms).
    "mfr_onix_boost",
    "mfr_onix_intake_pressure_desired",
];

/// Speed, rpm, throttle, manifold pressure and load in every cycle (in as
/// few requests as fit); the rest of this cycle goes to the least recently
/// attempted group of the other parameters. On CAN that group can share the
/// speed request, which leaves more bus time for the next cycle. Without
/// multi-PID requests (one PID per request, slow buses) only speed and rpm
/// are fixed, so speed keeps a fine resolution for the timed runs.
pub(super) fn performance_groups(ctx: &Ctx, keys: Vec<String>, multi: bool) -> Vec<Group> {
    let fixed_keys: &[&str] = if multi {
        PERFORMANCE_ALWAYS
    } else {
        &PERFORMANCE_ALWAYS[..2]
    };
    let (mut always, rest): (Vec<String>, Vec<String>) = keys
        .into_iter()
        .partition(|key| fixed_keys.contains(&key.as_str()));
    always.sort_by_key(|key| fixed_keys.iter().position(|k| k == key));
    let capacity = if multi { 6 } else { 1 };
    let mut fixed = critical_groups(ctx, &always, capacity);
    // Another selected field of a PID already asked every cycle (e.g. the
    // commanded boost next to the measured one) comes with that answer:
    // asking it again in the rotation would repeat the PID.
    let rest: Vec<String> = rest
        .into_iter()
        .filter(|key| {
            let pid = pid::find_by_key(key).map(|def| def.pid);
            let request = maker::request_of(key);
            let shared = fixed.iter_mut().find(|g| {
                pid.is_some_and(|pid| g.pids.contains(&pid))
                    || request.is_some_and(|id| g.maker == Some(id))
            });
            match shared {
                Some(group) => {
                    group.keys.push(key.clone());
                    false
                }
                None => true,
            }
        })
        .collect();
    let other = request_groups_sized(&rest, capacity, ctx.short_groups, &ctx.smaller_groups)
        .into_iter()
        .min_by_key(|group| {
            group
                .keys
                .iter()
                .map(|key| ctx.last_attempt.get(key).copied())
                .min()
        });
    let Some(other) = other else {
        return fixed;
    };
    if multi
        && !other.pids.is_empty()
        && let Some(first) = fixed.first_mut().filter(|g| !g.pids.is_empty())
    {
        let merged: Vec<_> = first.pids.iter().chain(&other.pids).copied().collect();
        if merged.len() <= capacity
            && !ctx.smaller_groups.contains(&merged)
            && (!ctx.short_groups || optimize::fits_single_frame(&merged))
        {
            first.pids = merged;
            first.keys.extend(other.keys);
            return fixed;
        }
    }
    fixed.push(other);
    fixed
}

/// Requests for the critical keys, in priority order: each key joins the
/// current request while the answer still fits it (`capacity` PIDs, one CAN
/// frame with the connection profile, not a group that failed before).
fn critical_groups(ctx: &Ctx, keys: &[String], capacity: usize) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut maker_groups: Vec<Group> = Vec::new();
    for key in keys {
        // A manufacturer request is one request per identifier, at the end
        // of the fixed requests (like the ordinary cycle).
        if let Some(id) = maker::request_of(key) {
            match maker_groups.iter_mut().find(|g| g.maker == Some(id)) {
                Some(group) => group.keys.push(key.clone()),
                None => maker_groups.push(Group {
                    pids: vec![],
                    maker: Some(id),
                    keys: vec![key.clone()],
                    is_probe: false,
                }),
            }
            continue;
        }
        let Some(pid) = pid::find_by_key(key).map(|def| def.pid) else {
            continue;
        };
        if let Some(group) = groups.iter_mut().find(|g| g.pids.contains(&pid)) {
            group.keys.push(key.clone());
            continue;
        }
        if let Some(group) = groups.last_mut() {
            let merged: Vec<u8> = group.pids.iter().copied().chain([pid]).collect();
            if merged.len() <= capacity
                && !ctx.smaller_groups.contains(&merged)
                && (!ctx.short_groups || optimize::fits_single_frame(&merged))
            {
                group.pids = merged;
                group.keys.push(key.clone());
                continue;
            }
        }
        groups.push(Group {
            pids: vec![pid],
            maker: None,
            keys: vec![key.clone()],
            is_probe: false,
        });
    }
    groups.extend(maker_groups);
    groups
}

/// Advances probe retry deadlines only when the probe request is actually
/// about to be dispatched to the adapter.
pub(super) fn mark_probe_dispatched(ctx: &mut Ctx, group: &Group, now: Instant) {
    for key in &group.keys {
        if let Some(failures) = ctx.failures.get_mut(key) {
            failures.retry_at = Some(now + RETRY_INTERVAL);
        }
    }
    ctx.next_probe = now + RETRY_SPACING;
}

pub(super) struct SampleRate {
    pub(super) start: Instant,
    pub(super) samples: usize,
    pub(super) latest: f64,
}

impl SampleRate {
    pub(super) fn new(start: Instant) -> Self {
        Self {
            start,
            samples: 0,
            latest: 0.0,
        }
    }

    pub(super) fn record(&mut self, now: Instant, count: usize) -> f64 {
        self.samples += count;
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= Duration::from_secs(1) {
            self.latest = (self.samples as f64 / elapsed.as_secs_f64() * 10.0).round() / 10.0;
            self.samples = 0;
            self.start = now;
        }
        self.latest
    }
}

pub(super) fn should_split_group(group: &Group, result: &Result<GroupReadings, ObdError>) -> bool {
    if group.pids.len() < 2 {
        return false;
    }
    match result {
        Ok(got) => group.pids.iter().any(|pid| {
            !got.iter().any(|(key, value, _)| {
                value.is_finite() && pid::find_by_key(key).is_some_and(|def| def.pid == *pid)
            })
        }),
        Err(
            ObdError::NoData
            | ObdError::UnknownCommand
            | ObdError::NegativeResponse(_)
            | ObdError::Timeout
            | ObdError::Parse(_)
            | ObdError::Bus(_),
        ) => true,
        Err(_) => false,
    }
}

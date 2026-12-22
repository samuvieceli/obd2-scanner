//! Session recording shared between the worker (writer) and commands (reader).
//!
//! Collection (frames and technical session events) lives exclusively in memory
//! while driving (zero disk I/O during acquisition) and is written atomically
//! when the recording stops.

use std::sync::Arc;
use std::time::Instant;

use obd_core::session::{
    DiagnosticMoment, Event, Frame, LinkStats, MAX_SESSION_FRAMES, MAX_SESSION_VALUES, Session,
    Snapshot,
};

use crate::history::{Capture, HistoryVehicle, now_ms};

/// Bounds on auxiliary session vectors so long recordings cannot grow RAM unboundedly.
pub(crate) const MAX_SESSION_MARKS: usize = 10_000;
pub(crate) const MAX_SESSION_EVENTS: usize = 10_000;
pub(crate) const MAX_SESSION_DIAGNOSTICS: usize = 2_000;

/// Merges a diagnostic snapshot into `diagnostics`.
///
/// A session has at most one `DiagnosticMoment::End` snapshot: `Recorder::stop`
/// records `link_stats` immediately on stop while final DTC/readiness reads may
/// arrive slightly later (and appear both in memory and in `diagnostics.json`).
/// Merging field-by-field prevents an empty `"end"` record and avoids
/// duplicating the final snapshot when overlaying `diagnostics.json`.
pub(crate) fn merge_diagnostic_snapshot(diagnostics: &mut Vec<Snapshot>, incoming: Snapshot) {
    if incoming.moment == Some(DiagnosticMoment::End)
        && let Some(existing) = diagnostics
            .iter_mut()
            .rev()
            .find(|snap| snap.moment == Some(DiagnosticMoment::End))
    {
        existing.t_ms = existing.t_ms.max(incoming.t_ms);
        if incoming.vehicle.is_some() {
            existing.vehicle = incoming.vehicle;
        }
        if incoming.dtcs.is_some() {
            existing.dtcs = incoming.dtcs;
        }
        if incoming.freeze.is_some() {
            existing.freeze = incoming.freeze;
        }
        if incoming.readiness.is_some() {
            existing.readiness = incoming.readiness;
        }
        if incoming.mode06.is_some() {
            existing.mode06 = incoming.mode06;
        }
        if incoming.link_stats.is_some() {
            existing.link_stats = incoming.link_stats;
        }
        return;
    }
    if diagnostics.len() < MAX_SESSION_DIAGNOSTICS {
        diagnostics.push(incoming);
    }
}

/// Adds the unit and range of the manufacturer parameters the recording
/// holds: they are not in the standard catalog copied at the start.
fn describe_maker_keys(s: &mut Session) {
    // A set, not a list of every frame's keys: hours of recording would
    // otherwise build and sort millions of entries while the recorder is
    // locked.
    let keys: std::collections::BTreeSet<&str> = s
        .frames
        .iter()
        .flat_map(|f| f.values.keys())
        .filter(|k| k.starts_with(obd_core::maker::KEY_PREFIX))
        .collect();
    let metas: Vec<_> = keys
        .into_iter()
        .filter(|k| !s.pids.iter().any(|p| p.key == *k))
        .filter_map(obd_core::maker::meta)
        .collect();
    s.pids.extend(metas);
}

#[derive(Default)]
pub struct Recorder {
    active: Option<(Instant, Session)>,
    /// Readings in the recording in progress, counted like a file reader does.
    samples: usize,
    /// The recording reached the size a file can be reopened with: it keeps
    /// running but adds no more frames.
    full: bool,
    /// Frame and reading limits (the file reader's, lowered only in tests).
    limits: Option<(usize, usize)>,
    active_capture: Option<Capture>,
    pub last_capture: Option<(Capture, u64, u64)>,
    /// Last finished recording, kept for export and background post-processing.
    /// Shared (`Arc`) so exporting or reporting a long recording hands out the
    /// same copy instead of duplicating hundreds of megabytes.
    pub last: Option<Arc<Session>>,
    pub(crate) pending_save: Option<PendingSave>,
    /// Live link statistics collected while this recording was active.
    link_stats: Option<LinkStats>,
}

pub(crate) struct PendingSave {
    pub debug: Option<Arc<obd_ai::debug::collector::SessionDebugCollector>>,
    pub error: Option<crate::CmdError>,
}

/// Marks made by the person. The time of every fault and alert noticed by the
/// program is also kept in `marks` (see [`Recorder::push_event`]), not counted here.
pub fn person_marks(s: &Session) -> usize {
    // One mark per event: a person may mark the very millisecond of an alert.
    let mut automatic = std::collections::HashMap::<u64, usize>::new();
    for ev in &s.events {
        if ev.performance.is_none() && ev.kind != "manual" {
            *automatic.entry(ev.t_ms).or_default() += 1;
        }
    }
    s.marks
        .iter()
        .filter(|t| match automatic.get_mut(t) {
            Some(left) if *left > 0 => {
                *left -= 1;
                false
            }
            _ => true,
        })
        .count()
}

impl Recorder {
    /// Starts a new recording and returns `true`, or returns `false` without
    /// altering the active recording when one is already in progress (double
    /// click, duplicate command).
    pub fn start(&mut self, template: Session, mut vehicle: HistoryVehicle) -> bool {
        if self.active.is_some() {
            return false;
        }
        let mut s = template;
        s.started_at_unix_ms = now_ms();
        // The window marks a car it does not save (profile not settled, "do
        // not save") like the demo; the virtual car itself is always caught.
        vehicle.demo |= s.is_demo();
        vehicle.demo |= !vehicle.accepts_observed_vin(s.vehicle.vin.as_deref());
        if !vehicle.demo {
            vehicle.observed_vin(s.vehicle.vin.as_deref());
        }
        let capture = Capture::new(vehicle, s.started_at_unix_ms);
        self.active_capture = Some(capture);
        self.samples = 0;
        self.full = false;
        self.link_stats = None;
        self.active = Some((Instant::now(), s));
        true
    }

    pub fn is_recording(&self) -> bool {
        self.active.is_some()
    }

    /// Use the instant that closed the frame to re-base its clock on the recording start.
    pub fn push(&mut self, mut frame: Frame, captured_at: Instant) {
        let Some((start, s)) = self.active.as_mut() else {
            return;
        };
        let Some(elapsed) = captured_at.checked_duration_since(*start) else {
            return;
        };
        frame.t_ms = elapsed.as_millis() as u64;
        let (max_frames, max_samples) = self
            .limits
            .unwrap_or((MAX_SESSION_FRAMES, MAX_SESSION_VALUES));
        let samples = frame.sample_count();
        if s.frames.len() >= max_frames || self.samples + samples > max_samples {
            self.full = true;
            return;
        }
        self.samples += samples;
        s.frames.push(frame);
    }

    /// Marks this moment of the recording; returns the number of marks.
    pub fn mark(&mut self) -> Option<usize> {
        let (start, s) = self.active.as_mut()?;
        if s.marks.len() < MAX_SESSION_MARKS {
            let t_ms = start.elapsed().as_millis() as u64;
            s.marks.push(t_ms);
        }
        Some(person_marks(s))
    }

    /// Marks a fault or alert noticed during the recording in progress. False when none.
    pub fn event(&mut self, kind: &str, code: &str) -> bool {
        self.event_at(Instant::now(), kind, code).is_some()
    }

    pub fn push_event(&mut self, event: Event) -> bool {
        self.push_event_at(Instant::now(), event).is_some()
    }

    /// Returns the recording and relative time to use for the fault reads.
    pub fn event_at(&mut self, detected: Instant, kind: &str, code: &str) -> Option<(String, u64)> {
        self.push_event_at(
            detected,
            Event {
                kind: kind.into(),
                code: code.into(),
                ..Event::default()
            },
        )
    }

    fn push_event_at(&mut self, detected: Instant, mut event: Event) -> Option<(String, u64)> {
        let capture = self.active_capture.as_ref()?;
        let (start, s) = self.active.as_mut()?;
        let t_ms = detected.checked_duration_since(*start)?.as_millis() as u64;
        event.t_ms = t_ms;
        if s.events.len() >= MAX_SESSION_EVENTS {
            return None;
        }
        if event.performance.is_none() && s.marks.len() < MAX_SESSION_MARKS {
            s.marks.push(t_ms);
        }
        s.events.push(event);
        Some((capture.id.clone(), t_ms))
    }

    /// Faults noticed in the recording in progress, or else in the last one.
    pub fn events(&self) -> &[Event] {
        self.active
            .as_ref()
            .map(|(_, s)| s)
            .or(self.last.as_deref())
            .map(|s| s.events.as_slice())
            .unwrap_or_default()
    }

    /// Saves diagnostic reads with the recording identified by
    /// `id`: the one in progress or, when the reads finished
    /// after it stopped, the last one. Returns false if that recording is
    /// gone (a newer one replaced it).
    pub fn attach(&mut self, id: &str, snap: &mut Snapshot) -> bool {
        self.attach_at(id, None, snap)
    }

    pub fn attach_at(&mut self, id: &str, t_ms: Option<u64>, snap: &mut Snapshot) -> bool {
        if let Some((start, s)) = self.active.as_mut()
            && let Some(capture) = self.active_capture.as_mut()
            && capture.id == id
        {
            if !capture.vehicle.accepts_observed_vin(snapshot_vin(snap)) {
                return false;
            }
            snap.t_ms = t_ms.unwrap_or_else(|| start.elapsed().as_millis() as u64);
            if let Some(vin) = snapshot_vin(snap) {
                capture.vehicle.observed_vin(Some(vin));
                s.vehicle.vin = capture.vehicle.vin.clone();
            }
            merge_diagnostic_snapshot(&mut s.diagnostics, snap.clone());
            return true;
        }
        match (self.last.as_mut(), self.last_capture.as_mut()) {
            (Some(s), Some((capture, _, duration))) if capture.id == id => {
                if !capture.vehicle.accepts_observed_vin(snapshot_vin(snap)) {
                    return false;
                }
                // Copied only if an export is reading it right now.
                let s = Arc::make_mut(s);
                snap.t_ms = t_ms.unwrap_or(*duration);
                if let Some(vin) = snapshot_vin(snap) {
                    capture.vehicle.observed_vin(Some(vin));
                    s.vehicle.vin = capture.vehicle.vin.clone();
                }
                merge_diagnostic_snapshot(&mut s.diagnostics, snap.clone());
                true
            }
            _ => false,
        }
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active_capture
            .as_ref()
            .map(|capture| capture.id.as_str())
    }

    pub fn active_is_demo(&self) -> bool {
        self.active_capture.as_ref().is_none_or(|c| c.vehicle.demo)
    }

    /// Start time of the recording in progress, or else of the last one.
    pub fn started_at(&self) -> Option<u64> {
        self.active
            .as_ref()
            .map(|(_, s)| s)
            .or(self.last.as_deref())
            .map(|s| s.started_at_unix_ms)
    }

    pub fn mark_count(&self) -> usize {
        self.active
            .as_ref()
            .map(|(_, s)| person_marks(s))
            .unwrap_or(0)
    }

    pub fn set_link_stats(&mut self, id: Option<&str>, stats: LinkStats) {
        if self
            .active_capture
            .as_ref()
            .is_some_and(|c| id.is_none_or(|wanted| wanted == c.id))
        {
            self.link_stats = Some(stats);
        }
    }

    pub fn stop(&mut self) -> Option<&Session> {
        if let Some((start, mut s)) = self.active.take() {
            let capture = self
                .active_capture
                .take()
                .expect("active recording has a capture");
            let duration = start.elapsed().as_millis() as u64;
            let end = now_ms();
            let link_stats = self.link_stats.take();
            if let Some(stats) = link_stats
                && !s.frames.is_empty()
            {
                if let Some(existing) = s
                    .diagnostics
                    .iter_mut()
                    .rev()
                    .find(|snap| snap.moment == Some(DiagnosticMoment::End))
                {
                    existing.link_stats.get_or_insert(stats);
                } else {
                    let snap = Snapshot {
                        t_ms: duration,
                        moment: Some(DiagnosticMoment::End),
                        link_stats: Some(stats),
                        ..Default::default()
                    };
                    s.diagnostics.push(snap);
                }
            }
            describe_maker_keys(&mut s);
            // An empty recording (stopped at once, link lost) must not
            // replace the previous one, which may not be exported yet.
            if !s.frames.is_empty() || self.last.is_none() {
                self.last = Some(Arc::new(s));
                self.last_capture = Some((capture, end, duration));
            }
        }
        self.last.as_deref()
    }

    /// The recording in progress is as big as a file can be reopened with and
    /// no longer adds frames.
    pub fn is_full(&self) -> bool {
        self.active.is_some() && self.full
    }

    pub fn frame_count(&self) -> usize {
        self.active
            .as_ref()
            .map(|(_, s)| s.frames.len())
            .unwrap_or(0)
    }

    pub(crate) fn check_profile_removal(&self, vehicle: &HistoryVehicle) -> crate::CmdResult<()> {
        if self.pending_save.is_some()
            && self
                .last_capture
                .as_ref()
                .is_none_or(|(capture, _, _)| capture.vehicle.belongs_to(vehicle))
        {
            return Err(crate::CmdError::other(
                "history_io",
                "recording pending save",
            ));
        }
        if self
            .active_capture
            .as_ref()
            .is_some_and(|capture| capture.vehicle.belongs_to(vehicle))
        {
            return Err(crate::CmdError::other(
                "file",
                "recording still in progress",
            ));
        }
        Ok(())
    }

    pub(crate) fn remove_profile_data(&mut self, vehicle: &HistoryVehicle) -> crate::CmdResult<()> {
        self.check_profile_removal(vehicle)?;
        if self
            .last_capture
            .as_ref()
            .is_some_and(|(capture, _, _)| capture.vehicle.belongs_to(vehicle))
        {
            self.last_capture = None;
            self.last = None;
        }
        Ok(())
    }

    pub(crate) fn rename_profile(&mut self, profile: &HistoryVehicle) {
        for capture in self
            .active_capture
            .iter_mut()
            .chain(self.last_capture.as_mut().map(|(capture, _, _)| capture))
        {
            capture.vehicle.rename_if_owned(profile);
        }
    }
}

pub(crate) fn snapshot_vin(snapshot: &Snapshot) -> Option<&str> {
    snapshot
        .vehicle
        .as_ref()?
        .get("identity")?
        .get("vin")?
        .as_str()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn frame(v: f64) -> Frame {
        Frame {
            t_ms: 0,
            values: [("rpm", v)].into(),
            ..Frame::default()
        }
    }

    #[test]
    fn recording_rebases_the_frame_at_its_capture_time_and_keeps_reply_ages() {
        let mut recorder = Recorder::default();
        let before_start = Instant::now();
        recorder.start(Session::default(), HistoryVehicle::default());
        let started = recorder.active.as_ref().unwrap().0;
        recorder.push(frame(600.0), before_start - Duration::from_millis(1));
        let mut sample = frame(800.0);
        sample.sample_ages_ms = [35].into();
        recorder.push(sample, started + Duration::from_millis(250));
        let saved = recorder.stop().unwrap();
        assert_eq!(saved.frames.len(), 1);
        assert_eq!(saved.frames[0].t_ms, 250);
        assert_eq!(saved.frames[0].sample_ages_ms.as_ref(), [35]);
    }

    #[test]
    fn fault_snapshot_uses_the_detection_time_even_after_stop() {
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        r.push(frame(800.0), Instant::now());
        let start = r.active.as_ref().unwrap().0;
        assert!(
            r.event_at(start - Duration::from_millis(1), "mil", "")
                .is_none()
        );
        let (id, at) = r
            .event_at(start + Duration::from_millis(17), "dtc_stored", "P0301")
            .unwrap();
        assert_eq!(at, 17);
        r.stop();

        assert!(r.attach_at(&id, Some(at), &mut Snapshot::default()));
        let last = r.last.as_ref().unwrap();
        assert_eq!(last.events[0].t_ms, 17);
        assert_eq!(last.diagnostics[0].t_ms, 17);
    }

    #[test]
    fn automatic_alerts_do_not_count_as_marks_of_the_person() {
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        let start = r.active.as_ref().unwrap().0;
        r.event_at(start + Duration::from_secs(5), "alert", "coolant_temp");
        assert_eq!(r.mark_count(), 0);
        assert_eq!(r.mark(), Some(1));
        assert_eq!(r.mark_count(), 1);
        // The moment of the alert stays marked in the file.
        assert_eq!(r.active.as_ref().unwrap().1.marks.len(), 2);
    }

    #[test]
    fn empty_recording_keeps_the_previous_one() {
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        r.push(frame(800.0), Instant::now());
        r.push(frame(900.0), Instant::now());
        r.stop();
        // Started again and stopped at once (or the link dropped).
        r.start(Session::default(), HistoryVehicle::default());
        r.start(Session::default(), HistoryVehicle::default()); // a second start keeps the first
        r.push(frame(1000.0), Instant::now());
        r.start(Session::default(), HistoryVehicle::default());
        assert_eq!(r.frame_count(), 1);
        r.stop();
        assert_eq!(r.last.as_ref().unwrap().frames.len(), 1);
        r.start(Session::default(), HistoryVehicle::default());
        r.stop();
        assert_eq!(r.last.as_ref().unwrap().frames.len(), 1);
    }

    #[test]
    fn finished_recording_accepts_late_diagnostics_for_its_id_only() {
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        r.push(frame(800.0), Instant::now());
        assert!(r.event("mil", ""));
        let started = r.active_id().unwrap().to_owned();
        r.stop();
        assert_eq!(r.events().len(), 1);
        assert!(!r.event("mil", ""));
        // Reads that finish after the stop still join that recording...
        assert!(r.attach(&started, &mut Snapshot::default()));
        assert_eq!(r.last.as_ref().unwrap().diagnostics.len(), 1);
        // ...but never another one.
        assert!(!r.attach("another recording", &mut Snapshot::default()));
    }

    #[test]
    fn a_recording_stops_adding_frames_where_a_file_can_still_be_reopened() {
        let mut r = Recorder {
            limits: Some((3, 100)),
            ..Default::default()
        };
        r.start(Session::default(), HistoryVehicle::default());
        for value in [800.0, 850.0, 900.0] {
            r.push(frame(value), Instant::now());
        }
        assert!(!r.is_full());
        r.push(frame(950.0), Instant::now());
        assert!(r.is_full());
        assert_eq!(r.frame_count(), 3);
        let saved = r.stop().unwrap().clone();
        let back = Session::from_json(&saved.try_to_json().unwrap()).unwrap();
        assert_eq!(back.frames.len(), 3);
        assert!(!r.is_full());
    }

    #[test]
    fn profile_removal_clears_matching_last_recording_only() {
        let mut recorder = Recorder::default();
        let other = HistoryVehicle {
            profile_id: Some("other".into()),
            ..Default::default()
        };
        let removed = HistoryVehicle {
            profile_id: Some("removed".into()),
            ..Default::default()
        };
        recorder.start(Session::default(), other.clone());
        recorder.push(frame(800.0), Instant::now());
        recorder.stop();
        recorder.remove_profile_data(&removed).unwrap();
        assert!(recorder.last.is_some());

        recorder.start(Session::default(), removed.clone());
        recorder.push(frame(900.0), Instant::now());
        recorder.stop();
        recorder.remove_profile_data(&removed).unwrap();
        assert!(recorder.last.is_none() && recorder.last_capture.is_none());
    }

    #[test]
    fn late_end_diagnostics_merge_into_stop_link_stats_snapshot() {
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        let id = r.active_id().unwrap().to_owned();
        r.attach(
            &id,
            &mut Snapshot {
                moment: Some(DiagnosticMoment::Start),
                dtcs: Some(serde_json::json!({"stored": []})),
                ..Default::default()
            },
        );
        r.push(frame(850.0), Instant::now());
        r.set_link_stats(
            Some(&id),
            LinkStats {
                ok_cycles: 42,
                rate_hz: 6.0,
                ..Default::default()
            },
        );
        r.stop();

        let mut end_diag = Snapshot {
            moment: Some(DiagnosticMoment::End),
            dtcs: Some(serde_json::json!({"stored": [], "pending": []})),
            readiness: Some(serde_json::json!({"mil_on": false})),
            ..Default::default()
        };
        assert!(r.attach(&id, &mut end_diag));

        let last = r.last.as_ref().unwrap();
        assert_eq!(last.diagnostics.len(), 2);
        assert_eq!(last.diagnostics[0].moment, Some(DiagnosticMoment::Start));
        let end = &last.diagnostics[1];
        assert_eq!(end.moment, Some(DiagnosticMoment::End));
        assert_eq!(end.link_stats.as_ref().map(|s| s.ok_cycles), Some(42));
        assert!(end.dtcs.is_some());
        assert!(end.readiness.is_some());
    }

    #[test]
    fn marks_events_and_diagnostics_enforce_memory_caps() {
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        let id = r.active_id().unwrap().to_owned();
        r.push(frame(850.0), Instant::now());

        for _ in 0..(MAX_SESSION_MARKS + 25) {
            r.mark().unwrap();
        }
        for i in 0..(MAX_SESSION_EVENTS + 25) {
            assert_eq!(r.event("alert", "coolant_temp"), i < MAX_SESSION_EVENTS);
        }
        for i in 0..(MAX_SESSION_DIAGNOSTICS + 25) {
            let mut snap = Snapshot {
                t_ms: i as u64,
                ..Default::default()
            };
            assert!(r.attach(&id, &mut snap));
        }

        let saved = r.stop().unwrap();
        assert_eq!(saved.marks.len(), MAX_SESSION_MARKS);
        assert_eq!(saved.events.len(), MAX_SESSION_EVENTS);
        assert_eq!(saved.diagnostics.len(), MAX_SESSION_DIAGNOSTICS);
    }

    #[test]
    fn event_does_not_add_orphan_mark_when_events_cap_is_full() {
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        r.push(frame(850.0), Instant::now());
        r.active
            .as_mut()
            .unwrap()
            .1
            .events
            .resize(MAX_SESSION_EVENTS, Event::default());
        assert!(!r.event("alert", "coolant_temp"));
        let saved = r.stop().unwrap();
        assert_eq!(saved.events.len(), MAX_SESSION_EVENTS);
        assert!(saved.marks.is_empty());
    }
}

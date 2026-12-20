//! Tells new faults from the ones the car already had while recording.
//!
//! Nothing here talks to the adapter: the caller feeds PID 01 status and code
//! lists (modes 03 and 07) in, and receives newly appeared faults (`dtc_stored`,
//! `dtc_pending` or `mil`). All reads behind it are read-only (rule P1).

use std::collections::BTreeSet;

/// A fault [`FaultWatch`] noticed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// `dtc_stored`, `dtc_pending` or `mil`.
    pub kind: &'static str,
    pub code: String,
}

/// Tells new faults from the ones the car already had.
///
/// The car does not announce a fault: the program asks. A quick question
/// (mode 01 PID 01: check-engine light on? how many confirmed codes?) is
/// cheap and asked often; when its answer changes, the code lists (modes 03
/// and 07) say which code it is. Pending codes (mode 07) are read every now
/// and then too, because they often appear before the light turns on.
///
/// Codes the car had when the reading started are not faults: only codes
/// that appear afterwards are. Each code is reported once per connection,
/// so a pending code that comes and goes does not fill the recording.
#[derive(Debug, Default)]
pub struct FaultWatch {
    /// Last valid lists, tracked independently of transient failures.
    stored: Option<BTreeSet<String>>,
    pending: Option<BTreeSet<String>>,
    /// Codes already reported.
    reported: BTreeSet<String>,
    mil: Option<bool>,
    count: Option<u8>,
    /// The light turned on and no code explained it yet.
    mil_turned_on: bool,
    /// MIL or count changed, waiting for a valid Mode 03 response.
    stored_sync_pending: bool,
}

impl FaultWatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Answer of mode 01 PID 01. Returns true when the code lists must be
    /// read: the first time, when the light or the count changed, or while
    /// a previous change is still waiting for stored codes.
    pub fn status(&mut self, mil_on: bool, dtc_count: u8) -> bool {
        let changed = self.mil != Some(mil_on) || self.count != Some(dtc_count);
        if !self.needs_baseline() && self.mil == Some(false) && mil_on {
            self.mil_turned_on = true;
        }
        if changed {
            self.stored_sync_pending = true;
        }
        self.mil = Some(mil_on);
        self.count = Some(dtc_count);
        changed || self.stored_sync_pending || self.needs_baseline()
    }

    /// True until the codes the car already had are known.
    pub fn needs_baseline(&self) -> bool {
        self.stored.is_none()
    }

    /// Pending codes alone (mode 07). Returns true when one is new and the
    /// full lists must be read (the stored ones may have changed too).
    pub fn pending_changed(&self, pending: &[String]) -> bool {
        match &self.pending {
            None => true,
            Some(known) => pending.iter().any(|c| !known.contains(c)),
        }
    }

    /// Both code lists (modes 03 and 07). Returns the new faults; the first
    /// call only learns the codes the car already had.
    pub fn codes(&mut self, stored: &[String], pending: &[String]) -> Vec<Fault> {
        self.update_codes(Some(stored), Some(pending))
    }

    /// A missing service leaves its previous baseline intact.
    pub fn update_codes(
        &mut self,
        stored: Option<&[String]>,
        pending: Option<&[String]>,
    ) -> Vec<Fault> {
        let mut faults: Vec<Fault> = Vec::new();
        for (list, previous, kind) in [
            (stored, self.stored.as_ref(), "dtc_stored"),
            (pending, self.pending.as_ref(), "dtc_pending"),
        ] {
            if let (Some(list), Some(_)) = (list, previous) {
                for code in list {
                    let known = self.stored.as_ref().is_some_and(|old| old.contains(code))
                        || self.pending.as_ref().is_some_and(|old| old.contains(code));
                    let promoted = kind == "dtc_stored"
                        && self.pending.as_ref().is_some_and(|p| p.contains(code))
                        && self.stored.as_ref().is_some_and(|p| !p.contains(code));
                    if (promoted && !faults.iter().any(|f| f.code == *code))
                        || (!known && self.reported.insert(code.clone()))
                    {
                        faults.push(Fault {
                            kind,
                            code: code.clone(),
                        });
                    }
                }
            }
        }
        if stored.is_some() {
            self.stored_sync_pending = false;
            if std::mem::take(&mut self.mil_turned_on) {
                // A transition of the lamp does not identify its cause.
                faults.push(Fault {
                    kind: "mil",
                    code: String::new(),
                });
            }
        }
        if let Some(stored) = stored {
            self.stored = Some(stored.iter().cloned().collect());
        }
        if let Some(pending) = pending {
            self.pending = Some(pending.iter().cloned().collect());
        }
        faults
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(codes: &[&str]) -> Vec<String> {
        codes.iter().map(|c| c.to_string()).collect()
    }

    #[test]
    fn missing_code_service_preserves_its_baseline() {
        let mut watch = FaultWatch::new();
        let old = ["P0300".to_owned()];
        let new = ["P0301".to_owned()];
        assert!(watch.update_codes(Some(&old), None).is_empty());
        assert!(watch.update_codes(None, Some(&old)).is_empty());
        assert!(watch.update_codes(Some(&old), Some(&[])).is_empty());
        assert!(watch.update_codes(None, Some(&old)).is_empty());
        assert_eq!(watch.update_codes(Some(&new), None)[0].code, "P0301");
    }

    #[test]
    fn light_before_the_first_valid_list_is_part_of_the_baseline() {
        let mut w = FaultWatch::new();
        w.status(false, 0);
        w.update_codes(None, Some(&[]));
        w.status(true, 1);
        assert!(w.codes(&s(&["P0420"]), &[]).is_empty());
        w.status(false, 0);
        w.codes(&[], &[]);
        w.status(true, 0);
        assert_eq!(w.codes(&[], &[])[0].kind, "mil");
    }

    #[test]
    fn old_codes_are_not_faults() {
        let mut w = FaultWatch::new();
        assert!(w.needs_baseline());
        assert!(w.status(true, 1));
        assert!(w.codes(&s(&["P0420"]), &s(&["P0171"])).is_empty());
        assert!(!w.needs_baseline());
        // Same answer: nothing to read.
        assert!(!w.status(true, 1));
        assert!(!w.pending_changed(&s(&["P0171"])));
    }

    #[test]
    fn new_codes_are_reported_once() {
        let mut w = FaultWatch::new();
        w.status(false, 0);
        w.codes(&[], &[]);
        assert!(w.pending_changed(&s(&["P0301"])));
        let f = w.codes(&[], &s(&["P0301"]));
        assert_eq!(
            f,
            vec![Fault {
                kind: "dtc_pending",
                code: "P0301".into()
            }]
        );
        // It goes away and comes back: not reported again.
        w.codes(&[], &[]);
        assert!(w.codes(&[], &s(&["P0301"])).is_empty());
        // Confirmation and lamp transition are separate observations.
        assert!(w.status(true, 1));
        let f = w.codes(&s(&["P0301"]), &[]);
        assert_eq!(
            f,
            vec![
                Fault {
                    kind: "dtc_stored",
                    code: "P0301".into()
                },
                Fault {
                    kind: "mil",
                    code: String::new()
                }
            ]
        );
        // A different stored code is.
        let f = w.codes(&s(&["P0301", "P0302"]), &[]);
        assert_eq!(
            f,
            vec![Fault {
                kind: "dtc_stored",
                code: "P0302".into()
            }]
        );
    }

    #[test]
    fn light_turning_on_without_a_new_code() {
        let mut w = FaultWatch::new();
        w.status(false, 1);
        w.codes(&s(&["P0420"]), &[]);
        w.status(true, 1);
        assert_eq!(w.codes(&s(&["P0420"]), &[])[0].kind, "mil");
        // A transient Mode 03 miss keeps waiting until a valid stored list arrives.
        w.status(false, 0);
        assert!(w.status(true, 1));
        assert!(w.update_codes(None, None).is_empty());
        assert!(w.status(true, 1));
        assert_eq!(w.update_codes(Some(&[]), None)[0].kind, "mil");
        assert!(!w.status(true, 1));
        // Already on when the reading started: not a fault.
        let mut w = FaultWatch::new();
        w.status(true, 1);
        assert!(w.codes(&s(&["P0420"]), &[]).is_empty());
    }

    #[test]
    fn mil_transition_with_transient_none_stored_recovers_on_next_read() {
        let mut w = FaultWatch::new();
        assert!(w.status(false, 0));
        assert!(w.codes(&[], &[]).is_empty());
        assert!(!w.status(false, 0));

        assert!(w.status(true, 1));
        assert!(w.update_codes(None, None).is_empty());
        assert!(w.status(true, 1));

        let faults = w.update_codes(Some(&s(&["P0301"])), None);
        assert_eq!(
            faults,
            vec![
                Fault {
                    kind: "dtc_stored",
                    code: "P0301".into(),
                },
                Fault {
                    kind: "mil",
                    code: String::new()
                }
            ]
        );
        assert!(!w.status(true, 1));
    }
}

#[test]
fn lamp_never_borrows_a_code_from_the_first_reply() {
    for pair in [["P0420", "P0301"], ["P0301", "P0420"]] {
        let mut watch = FaultWatch::new();
        watch.status(false, 1);
        watch.codes(&["P0420".into()], &["P0301".into()]);
        watch.status(true, 2);
        let events = watch.codes(&pair.map(String::from), &[]);
        assert_eq!(
            events,
            vec![
                Fault {
                    kind: "dtc_stored",
                    code: "P0301".into()
                },
                Fault {
                    kind: "mil",
                    code: String::new()
                }
            ]
        );
    }
}

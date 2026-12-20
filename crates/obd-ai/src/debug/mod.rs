//! Debug mode: a diary of everything the program does, for an AI (or a
//! developer) to find out why something failed.
//!
//! Off by default. When the user turns it on (Settings → Debug mode), every
//! start of the program opens a **session** folder and writes one line of
//! JSON per event: each command sent to the ELM327 adapter and its answer
//! (with how long it took), changes of the connection, errors, crashes,
//! screens opened, settings and versions. Nothing extra is asked of the car
//! or the adapter: the diary only notes what already happens (rule P1).
//!
//! ```text
//! depuracao/
//!   config.json                       on/off and since when
//!   2026-12-01_17-03-12/              one session (UTC time it started)
//!     sessao.json                     versions, system, settings
//!     eventos-001.jsonl               events, one per line
//!     eventos-002.jsonl ...           next files, 5 MB each
//! ```
//!
//! Pieces:
//! - [`redact`]: the privacy filter of the diary (Private hides the VIN,
//!   also when it comes as hex bytes in the adapter's answer, the profile
//!   name, the Windows user name in folders and the end of Bluetooth addresses).
//! - [`writer`]: the background thread that writes, rotates and limits the
//!   files (5 MB a file, 50 MB a session, 200 MB in all).
//! - [`read`]: list of sessions, their events and a summary.

pub mod collector;
pub mod read;
pub mod redact;
pub mod writer;

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Result, civil_from_ms, write_atomic};

/// Name of the debug folder inside the program's data folder.
pub const DIR: &str = "depuracao";
const CONFIG_FILE: &str = "config.json";
/// Session details written when it starts.
pub const INFO_FILE: &str = "sessao.json";
/// Debug mode turns itself off after this many days, so it is not
/// forgotten on.
pub const AUTO_OFF_DAYS: u64 = 7;
const DAY_MS: u64 = 86_400_000;

/// The switch, kept beside the sessions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DebugConfig {
    pub enabled: bool,
    /// When it was turned on (ms since 1970, UTC).
    pub since_unix_ms: u64,
}

impl DebugConfig {
    /// The switch in folder `root`; off when missing or damaged.
    pub fn load(root: &Path) -> Self {
        std::fs::read(root.join(CONFIG_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        std::fs::create_dir_all(root)?;
        write_atomic(&root.join(CONFIG_FILE), &serde_json::to_vec_pretty(self)?)
    }

    /// When it turns itself off (saturated against extreme timestamps).
    pub fn auto_off_at(&self) -> u64 {
        self.since_unix_ms
            .saturating_add(AUTO_OFF_DAYS.saturating_mul(DAY_MS))
    }

    /// On, and not yet past [`AUTO_OFF_DAYS`].
    pub fn active(&self, now_ms: u64) -> bool {
        self.enabled && now_ms < self.auto_off_at()
    }
}

/// What an event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cat {
    /// Conversation with the ELM327 adapter.
    Elm,
    /// Opening the adapter and the state of the link.
    Link,
    /// Errors and crashes.
    Error,
    /// Screens opened and buttons pressed.
    Ui,
    /// Settings and their changes.
    Config,
    /// The program itself (start, end, files of the diary).
    System,
    /// Speed of the readings.
    Perf,
}

/// Direction of an [`Cat::Elm`] line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    /// Sent to the adapter.
    Tx,
    /// Answer of the adapter.
    Rx,
    /// Note of the driver (timeouts, retries...).
    Info,
}

/// One line of the diary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Date and time, UTC, with milliseconds.
    #[serde(default)]
    pub t: String,
    /// Milliseconds since the session started (not changed by the clock).
    pub ms: u64,
    pub cat: Cat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<Dir>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Answers: milliseconds since the command was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dur_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Date and time with milliseconds, UTC: `2026-12-01T17:03:12.345Z`.
pub fn iso_ms(unix_ms: u64) -> String {
    let (y, m, d, s) = civil_from_ms(unix_ms);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        s / 3600,
        s / 60 % 60,
        s % 60,
        unix_ms % 1000
    )
}

/// Name of a session folder started at `unix_ms`: `2026-12-01_17-03-12`.
pub fn session_name(unix_ms: u64) -> String {
    let (y, m, d, s) = civil_from_ms(unix_ms);
    format!(
        "{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// Whether `id` is a session name (also `..._2` when two start in the same
/// second): the only names read or deleted, so a crafted id cannot leave
/// the folder.
pub fn valid_session(id: &str) -> bool {
    let b = id.as_bytes();
    let base = b.len() >= 19
        && b[..19].iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'_',
            13 | 16 => *c == b'-',
            _ => c.is_ascii_digit(),
        });
    base && (b.len() == 19
        || (b.len() <= 24
            && b[19] == b'_'
            && b[20..].iter().all(u8::is_ascii_digit)
            && b.len() > 20))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_times() {
        // 2026-12-01 17:03:12.345 UTC
        let ms = 1_796_144_592_345;
        assert_eq!(iso_ms(ms), "2026-12-01T17:03:12.345Z");
        assert_eq!(session_name(ms), "2026-12-01_17-03-12");
        assert!(valid_session("2026-12-01_17-03-12"));
        assert!(valid_session("2026-12-01_17-03-12_2"));
        assert!(valid_session("2026-12-01_17-03-12_1000"));
        for bad in [
            "",
            "..",
            "2026-12-01_17-03-1",
            "2026-12-01_17-03-12_",
            "../2026-12-01_17-03-12",
            "2026-12-01_17-03-12/..",
            "2026-12-01_17-03-12_99999",
        ] {
            assert!(!valid_session(bad), "{bad}");
        }
    }

    #[test]
    fn turns_itself_off() {
        let c = DebugConfig {
            enabled: true,
            since_unix_ms: 1000,
        };
        assert!(c.active(1000 + DAY_MS));
        assert!(!c.active(1000 + AUTO_OFF_DAYS * DAY_MS));
        assert!(!DebugConfig::default().active(0));

        // B3: extreme timestamps saturate cleanly without overflow or wraparound.
        let extreme = DebugConfig {
            enabled: true,
            since_unix_ms: u64::MAX - 1_000,
        };
        assert_eq!(extreme.auto_off_at(), u64::MAX);
        assert!(extreme.active(u64::MAX - 1));
        assert!(!extreme.active(u64::MAX));
        assert_eq!(
            DebugConfig {
                enabled: true,
                since_unix_ms: u64::MAX,
            }
            .auto_off_at(),
            u64::MAX
        );
    }
}

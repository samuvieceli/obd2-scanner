//! Privacy filter, debug-mode diary, and pure time/file utilities for OBD2 Scanner.
//!
//! Everything that leaves the program (Markdown exports, reports, debug exports)
//! goes through the **privacy filter** ([`privacy`]): in the default *Private*
//! mode the chassis number (VIN), profile name, Windows user name, BLE device
//! identifiers and location readings are removed; exact dates stay.

pub mod debug;
pub mod markdown;
pub mod privacy;

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub use privacy::Privacy;

/// Errors of this crate. The messages are for the log and for developers;
/// the screens show their own translated text for each kind.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("bad data: {0}")]
    Json(#[from] serde_json::Error),
    #[error("no recording with this id")]
    NotFound,
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Writes a whole file or nothing: a temporary file, forced to the disk
/// (a power cut cannot leave an empty file), then renamed over the old one.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write as _;
    // A unique temporary name: two saves of the same file never collide, and
    // the `.tmp` ending lets the start-up sweep remove what a crash left.
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    name.push(format!(".{}-{nanos}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(data)?;
        f.sync_all()
    });
    if let Err(e) = written.and_then(|_| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// (year, month, day, seconds of the day) of a UTC time.
pub fn civil_from_ms(ms: u64) -> (i64, u32, u32, u64) {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    // Howard Hinnant's days-to-civil algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, secs % 86_400)
}

/// `2026-11-29T10:21:13Z`.
pub fn iso_utc(ms: u64) -> String {
    let (y, m, d, s) = civil_from_ms(ms);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_iso_utc() {
        assert_eq!(iso_utc(1_764_411_673_000), "2025-11-29T10:21:13Z");
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temporary() {
        let dir = std::env::temp_dir().join(format!("obd-ai-atomic-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        write_atomic(&file, b"old").unwrap();
        write_atomic(&file, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

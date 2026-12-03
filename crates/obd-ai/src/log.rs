//! The list of what the AI asked for, shown to the user in Settings → AI.
//!
//! One line of JSON per question in `acessos.jsonl`: when, which tool,
//! which recording (its random id, never the car or the name) and whether
//! it was answered. Past [`MAX_BYTES`] the file becomes `acessos.1.jsonl`
//! (the previous one is dropped), so the log never grows without end.

use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Result;

pub(crate) const FILE: &str = "acessos.jsonl";
const OLD_FILE: &str = "acessos.1.jsonl";
/// Size at which the log starts a new file (about 2,000 lines).
pub const MAX_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Access {
    /// Milliseconds since 1970 (UTC).
    pub t_unix_ms: u64,
    /// Tool the AI used (`list_recordings`...).
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<String>,
    /// False when the question was refused (access off, unknown id...).
    pub ok: bool,
}

/// Adds one line to the log in folder `dir`.
pub fn append(dir: &Path, access: &Access) -> Result<()> {
    let path = dir.join(FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() >= MAX_BYTES) {
        // Another process may have just rotated it, or the old file may be
        // locked (antivirus): the line is still written, never dropped.
        if std::fs::rename(&path, dir.join(OLD_FILE)).is_err()
            && std::fs::metadata(&path).is_ok_and(|m| m.len() >= 2 * MAX_BYTES)
        {
            // Cannot rotate and the file keeps growing: start it over.
            let _ = std::fs::write(&path, b"");
        }
    }
    let mut line = serde_json::to_string(access)?;
    line.push('\n');
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(line.as_bytes())?;
    Ok(())
}

/// The newest `max` lines, newest first. Damaged lines are skipped.
pub fn read(dir: &Path, max: usize) -> Vec<Access> {
    let mut all = Vec::new();
    for name in [OLD_FILE, FILE] {
        if let Ok(text) = std::fs::read_to_string(dir.join(name)) {
            all.extend(
                text.lines()
                    .filter_map(|l| serde_json::from_str::<Access>(l).ok()),
            );
        }
    }
    all.reverse();
    all.truncate(max);
    all
}

/// Erases the log.
pub fn clear(dir: &Path) -> Result<()> {
    let current = crate::store::remove_if_present(&dir.join(FILE));
    let previous = crate::store::remove_if_present(&dir.join(OLD_FILE));
    current.and(previous)
}

pub(crate) fn has_entries(dir: &Path) -> bool {
    [FILE, OLD_FILE]
        .iter()
        .any(|name| crate::store::present(&dir.join(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("obd-ai-log-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn access(i: u64) -> Access {
        Access {
            t_unix_ms: i,
            tool: "list_recordings".into(),
            recording: None,
            ok: true,
        }
    }

    #[test]
    fn newest_first_and_cleared() {
        let d = folder("order");
        for i in 0..3 {
            append(&d, &access(i)).unwrap();
        }
        std::fs::OpenOptions::new()
            .append(true)
            .open(d.join(FILE))
            .unwrap()
            .write_all(b"damaged\n")
            .unwrap();
        let got = read(&d, 2);
        assert_eq!(got.iter().map(|a| a.t_unix_ms).collect::<Vec<_>>(), [2, 1]);
        clear(&d).unwrap();
        assert!(read(&d, 10).is_empty());
        clear(&d).unwrap();
    }

    #[test]
    fn log_size_is_bounded() {
        let d = folder("size");
        let mut big = access(0);
        big.tool = "x".repeat(10_000);
        for _ in 0..100 {
            append(&d, &big).unwrap();
        }
        let total: u64 = [FILE, OLD_FILE]
            .iter()
            .filter_map(|n| std::fs::metadata(d.join(n)).ok())
            .map(|m| m.len())
            .sum();
        assert!(total <= 2 * MAX_BYTES + 20_000, "{total}");
    }
}

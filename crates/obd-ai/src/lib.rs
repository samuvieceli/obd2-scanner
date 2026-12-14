//! Privacy filter, debug-mode diary, and pure time/file utilities for OBD2 Scanner.
//!
//! Everything that leaves the program (Markdown exports, reports, debug exports)
//! goes through the **privacy filter** ([`privacy`]): in the default *Private*
//! mode the chassis number (VIN), profile name, Windows user name, BLE device
//! identifiers and location readings are removed; exact dates stay.

pub mod debug;
pub mod markdown;
pub mod privacy;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

const MAX_TEMP_ATTEMPTS: usize = 32;
const RENAME_RETRY_BUDGET: Duration = Duration::from_millis(250);
const RENAME_INITIAL_BACKOFF: Duration = Duration::from_millis(5);
const RENAME_MAX_BACKOFF: Duration = Duration::from_millis(40);

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn next_temp_path(path: &Path, salt: u64) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    name.push(format!(".{}-{salt}-{nanos}.tmp", std::process::id()));
    path.with_file_name(name)
}

fn create_unique_temp_with(
    mut candidate: impl FnMut(usize) -> PathBuf,
) -> std::io::Result<(PathBuf, std::fs::File)> {
    for attempt in 0..MAX_TEMP_ATTEMPTS {
        let tmp = candidate(attempt);
        match std::fs::File::create_new(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate a unique temporary file",
    ))
}

fn is_transient_rename_error(err: &std::io::Error, dest: &Path) -> bool {
    #[cfg(windows)]
    {
        const ERROR_ACCESS_DENIED: i32 = 5;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        const ERROR_LOCK_VIOLATION: i32 = 33;
        match err.raw_os_error() {
            Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION) => true,
            Some(ERROR_ACCESS_DENIED) => {
                // Permanent when destination is a directory or marked read-only.
                std::fs::symlink_metadata(dest)
                    .is_ok_and(|meta| meta.is_file() && !meta.permissions().readonly())
            }
            _ => false,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (err, dest);
        false
    }
}

fn rename_replacing_with_budget(
    from: &Path,
    to: &Path,
    budget: Duration,
    mut on_retry: impl FnMut(usize),
) -> std::io::Result<()> {
    let start = Instant::now();
    let mut backoff = RENAME_INITIAL_BACKOFF;
    let mut retries = 0usize;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) if is_transient_rename_error(&err, to) => {
                let elapsed = start.elapsed();
                if elapsed >= budget {
                    return Err(err);
                }
                retries += 1;
                on_retry(retries);
                let remaining = budget.saturating_sub(elapsed);
                std::thread::sleep(backoff.min(remaining));
                backoff = (backoff * 2).min(RENAME_MAX_BACKOFF);
            }
            Err(err) => return Err(err),
        }
    }
}

/// Creates an exclusive temporary file in the same directory as `path`, passes
/// it to `fill` (which must flush/sync before returning), closes the handle,
/// and atomically replaces `path` with bounded retries only for transient OS
/// sharing/lock errors. Always removes the temporary file on any failure,
/// leaving the original `path` intact.
pub fn replace_file_with(
    path: &Path,
    fill: impl FnOnce(std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let (tmp, file) = create_unique_temp_with(|_| {
        let salt = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        next_temp_path(path, salt)
    })?;
    let result = fill(file).and_then(|()| {
        rename_replacing_with_budget(&tmp, path, RENAME_RETRY_BUDGET, |_| {})
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Writes a whole file or nothing: an exclusive temporary file in the same
/// directory, forced to the disk (a power cut cannot leave an empty file),
/// then renamed over the old one with bounded transient retry.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write as _;
    replace_file_with(path, |mut f| {
        f.write_all(data)?;
        f.sync_all()
    })
    .map_err(Into::into)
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
        let dir = std::env::temp_dir().join(format!(
            "obd-ai-atomic-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        write_atomic(&file, b"old").unwrap();
        write_atomic(&file, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unique_temp_skips_collision_without_clobbering_existing_file() {
        let dir = std::env::temp_dir().join(format!(
            "obd-ai-collide-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let taken = dir.join("target.0.tmp");
        std::fs::write(&taken, b"keep-me").unwrap();

        let (chosen, file) = create_unique_temp_with(|attempt| {
            if attempt == 0 {
                taken.clone()
            } else {
                dir.join(format!("target.{attempt}.tmp"))
            }
        })
        .unwrap();
        drop(file);
        assert_ne!(chosen, taken);
        assert_eq!(chosen.parent(), Some(dir.as_path()));
        assert_eq!(std::fs::read(&taken).unwrap(), b"keep-me");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_failure_preserves_original_and_removes_temporary() {
        let dir = std::env::temp_dir().join(format!(
            "obd-ai-write-err-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        write_atomic(&file, b"original-data").unwrap();

        let err = replace_file_with(&file, |mut f| {
            use std::io::Write as _;
            f.write_all(b"partial")?;
            Err(std::io::Error::other("simulated write failure"))
        })
        .unwrap_err();
        assert!(err.to_string().contains("simulated write failure"));
        assert_eq!(std::fs::read(&file).unwrap(), b"original-data");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn permanent_rename_failure_does_not_retry_and_preserves_original() {
        let dir = std::env::temp_dir().join(format!(
            "obd-ai-perm-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Existing directory at destination -> permanent error, zero retries.
        let subdir = dir.join("existing-dir");
        std::fs::create_dir(&subdir).unwrap();
        let tmp = dir.join("cand.tmp");
        std::fs::write(&tmp, b"payload").unwrap();
        let mut retries = 0;
        let err = rename_replacing_with_budget(&tmp, &subdir, RENAME_RETRY_BUDGET, |r| retries = r)
            .unwrap_err();
        assert_eq!(retries, 0, "permanent directory error must not retry: {err}");
        let _ = std::fs::remove_file(&tmp);

        // 2. Read-only destination on Windows -> permanent error, zero retries, original intact.
        #[cfg(windows)]
        {
            let ro = dir.join("readonly.json");
            std::fs::write(&ro, b"original-ro").unwrap();
            let mut perms = std::fs::metadata(&ro).unwrap().permissions();
            perms.set_readonly(true);
            std::fs::set_permissions(&ro, perms.clone()).unwrap();

            let tmp_ro = dir.join("cand-ro.tmp");
            std::fs::write(&tmp_ro, b"overwrite").unwrap();
            let mut ro_retries = 0;
            let res = rename_replacing_with_budget(
                &tmp_ro,
                &ro,
                RENAME_RETRY_BUDGET,
                |r| ro_retries = r,
            );
            assert!(res.is_err());
            assert_eq!(ro_retries, 0, "read-only destination must not retry");
            assert_eq!(std::fs::read(&ro).unwrap(), b"original-ro");
            let _ = std::fs::remove_file(&tmp_ro);

            #[allow(clippy::permissions_set_readonly_false)]
            {
                perms.set_readonly(false);
                std::fs::set_permissions(&ro, perms).unwrap();
            }
        }

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn transient_lock_retries_until_released_and_times_out_preserving_original() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::{Arc, Barrier};

        let dir = std::env::temp_dir().join(format!(
            "obd-ai-lock-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("meta.json");
        write_atomic(&file, b"v1").unwrap();

        // 1. Transient lock released before budget -> retries and succeeds.
        let locked = Arc::new(Barrier::new(2));
        let locked_bg = Arc::clone(&locked);
        let file_bg = file.clone();
        let holder = std::thread::spawn(move || {
            let guard = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&file_bg)
                .unwrap();
            locked_bg.wait();
            std::thread::sleep(Duration::from_millis(30));
            drop(guard);
        });
        locked.wait();
        let tmp = dir.join("v2.tmp");
        std::fs::write(&tmp, b"v2").unwrap();
        let mut retries = 0;
        rename_replacing_with_budget(&tmp, &file, Duration::from_millis(400), |r| retries = r)
            .unwrap();
        holder.join().unwrap();
        assert!(retries >= 1, "expected at least one transient retry");
        assert_eq!(std::fs::read(&file).unwrap(), b"v2");

        // 2. Lock held past budget -> fails cleanly, removes temp, original remains readable.
        let permanent_guard = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        let tmp_fail = dir.join("v3.tmp");
        std::fs::write(&tmp_fail, b"v3").unwrap();
        let mut fail_retries = 0;
        let err = rename_replacing_with_budget(
            &tmp_fail,
            &file,
            Duration::from_millis(35),
            |r| fail_retries = r,
        )
        .unwrap_err();
        let _ = std::fs::remove_file(&tmp_fail);
        drop(permanent_guard);
        assert!(fail_retries >= 1, "expected bounded retries before timeout: {err}");
        assert_eq!(std::fs::read(&file).unwrap(), b"v2");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! Access for an AI assistant (Claude Desktop), on the program side.
//!
//! Claude Desktop starts this same program as
//! `"OBD2 Scanner.exe" --mcp --dir "<AI folder>"`: then no window opens and
//! the program only answers the AI's questions through its input and output
//! (see `obd_ai::mcp`), reading the encrypted copy of the recordings. No
//! network port, no connection to the car.

use std::ffi::OsString;
use std::path::PathBuf;

use obd_ai::crypto::SystemProtector;
use obd_ai::mcp::Server;

/// When the program was started by the AI (`--mcp --dir <folder>`), answers
/// it until it closes and returns the exit code; `None` for a normal start.
pub fn server_mode() -> Option<i32> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_none_or(|a| a != "--mcp") {
        return None;
    }
    let Some(dir) = folder_arg(&args[1..]) else {
        eprintln!("usage: --mcp --dir <AI folder>");
        return Some(2);
    };
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    Some(match Server::new(&dir, &SystemProtector).serve(stdin, stdout) {
        Ok(()) => 0,
        Err(_) => 1,
    })
}

/// The folder after `--dir`: only a full local path (no `\\server\share`).
fn folder_arg(rest: &[OsString]) -> Option<PathBuf> {
    match rest {
        [flag, dir] if flag == "--dir" => {
            let p = PathBuf::from(dir);
            let text = p.to_string_lossy();
            let network = text.starts_with("\\\\") || text.starts_with("//");
            (p.is_absolute() && !network).then_some(p)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn folder_must_be_a_full_local_path() {
        let full = std::env::temp_dir().join("ia");
        let full = full.to_str().unwrap();
        assert_eq!(folder_arg(&args(&["--dir", full])), Some(PathBuf::from(full)));
        assert_eq!(folder_arg(&args(&["--dir", "ia"])), None);
        assert_eq!(folder_arg(&args(&["--dir", r"\\servidor\ia"])), None);
        assert_eq!(folder_arg(&args(&["--dir"])), None);
        assert_eq!(folder_arg(&args(&["--dir", full, "--extra"])), None);
    }
}

// Hide the extra console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Started by Claude Desktop to answer questions about the recordings:
    // no window, only the read-only query server (see ai.rs).
    if let Some(code) = obd2_scanner_lib::ai::server_mode() {
        std::process::exit(code);
    }
    obd2_scanner_lib::run()
}

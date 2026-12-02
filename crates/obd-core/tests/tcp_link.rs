//! The ELM327 driver over a real Wi-Fi style socket (a local `TcpListener`),
//! with the adapter misbehaving the ways a Wi-Fi link does: answers cut in
//! pieces, the adapter going away mid-answer, an answer that never ends and
//! nobody listening. Nothing here needs hardware.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use obd_core::ObdError;
use obd_core::elm327::{Elm327, ElmConfig};
use obd_core::simulator::{Simulator, SimulatorOptions};
use obd_core::transport::Transport;
use obd_core::transport::tcp::TcpTransport;

fn fast_config() -> ElmConfig {
    ElmConfig {
        command_timeout_ms: 400,
        reset_timeout_ms: 800,
        search_timeout_ms: 800,
        ..Default::default()
    }
}

/// A fake Wi-Fi adapter: `serve` gets the accepted socket.
fn adapter(serve: impl FnOnce(TcpStream) + Send + 'static) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        serve(socket);
    });
    (port, handle)
}

fn connect(port: u16) -> Elm327 {
    let t = TcpTransport::connect("127.0.0.1", port, Duration::from_secs(2)).unwrap();
    Elm327::new(Box::new(t), fast_config())
}

/// Reads one command (up to `\r`) from the socket; `None` when it closed.
fn next_command(socket: &mut TcpStream) -> Option<String> {
    let mut cmd = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match socket.read(&mut byte) {
            Ok(0) | Err(_) => return None,
            Ok(_) if byte[0] == b'\r' => return Some(String::from_utf8_lossy(&cmd).into()),
            Ok(_) => cmd.push(byte[0]),
        }
    }
}

#[test]
fn full_setup_works_with_answers_cut_in_small_pieces() {
    // The virtual car behind a socket that sends its answers 3 bytes at a
    // time, as a slow Wi-Fi link does.
    let (port, server) = adapter(|mut socket| {
        let mut sim = Simulator::new(SimulatorOptions {
            latency_ms: 0,
            ..Default::default()
        });
        socket
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let mut buf = [0u8; 256];
        loop {
            match socket.read(&mut buf) {
                Ok(0) => return,
                Ok(n) => sim.write_all(&buf[..n]).unwrap(),
                Err(_) => {}
            }
            let n = sim.read(&mut buf, Duration::from_millis(1)).unwrap();
            for piece in buf[..n].chunks(3) {
                if socket.write_all(piece).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    });
    let mut elm = connect(port);
    elm.initialize().expect("initialize over Wi-Fi");
    assert!(elm.info.version.contains("ELM327"));
    assert!(elm.read_pid(0x0C).unwrap().value > 0.0);
    assert!(!elm.link_lost());
    drop(elm);
    server.join().unwrap();
}

#[test]
fn the_adapter_closing_mid_answer_is_a_lost_link() {
    let (port, server) = adapter(|mut socket| {
        next_command(&mut socket);
        // Half an answer, then the adapter goes away (car turned off,
        // Wi-Fi out of range).
        socket.write_all(b"41 0C 1A").unwrap();
    });
    let mut elm = connect(port);
    let r = elm.raw_command("010C", Duration::from_secs(2));
    assert!(
        matches!(r, Err(ObdError::Connection(_) | ObdError::Io(_))),
        "{r:?}"
    );
    assert!(elm.link_lost(), "the worker must reopen the link");
    server.join().unwrap();
}

#[test]
fn an_answer_that_never_ends_is_cut_short() {
    let (port, server) = adapter(|mut socket| {
        next_command(&mut socket);
        // A broken adapter streaming text without the `>` prompt.
        let line = [b'A'; 1024];
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && socket.write_all(&line).is_ok() {}
    });
    let mut elm = connect(port);
    let started = Instant::now();
    let r = elm.raw_command("ATI", Duration::from_millis(500));
    assert!(r.is_err(), "an endless answer was accepted");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "took {:?}",
        started.elapsed()
    );
    drop(elm);
    server.join().unwrap();
}

#[test]
fn an_adapter_that_never_answers_times_out_without_losing_the_link() {
    let (port, server) = adapter(|mut socket| {
        next_command(&mut socket);
        std::thread::sleep(Duration::from_millis(800));
    });
    let mut elm = connect(port);
    let started = Instant::now();
    let r = elm.raw_command("ATI", Duration::from_millis(300));
    assert!(matches!(r, Err(ObdError::Timeout)), "{r:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
    // Silence is suspicious, not a lost socket.
    assert!(!elm.link_lost());
    drop(elm);
    server.join().unwrap();
}

#[test]
fn a_refused_connection_says_wifi_unreachable() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let started = Instant::now();
    let Err(error) = TcpTransport::connect("127.0.0.1", port, Duration::from_secs(2)) else {
        panic!("connected to nothing");
    };
    assert_eq!(error.code(), "wifi_unreachable");
    // No Windows, uma recusa pode levar perto do tempo limite (2 s); só não pode travar.
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn cancelling_stops_a_command_waiting_for_a_silent_adapter() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (port, server) = adapter(|mut socket| {
        next_command(&mut socket);
        std::thread::sleep(Duration::from_secs(2));
    });
    let mut elm = connect(port);
    let cancelled = Arc::new(AtomicBool::new(false));
    elm.set_cancellation(cancelled.clone());
    let flag = cancelled.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        flag.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    let r = elm.raw_command("ATI", Duration::from_secs(10));
    assert!(matches!(r, Err(ObdError::NotConnected)), "{r:?}");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "took {:?}",
        started.elapsed()
    );
    drop(elm);
    server.join().unwrap();
}

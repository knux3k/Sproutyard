//! `sproutyard-relay`: the relay program (decision 0570). Listens on UDP, runs [`Relay`],
//! prints one status line as JSON every `--status-every-s` seconds and a last one when it
//! stops (Ctrl-C, SIGTERM, or `--for-s`).
//!
//! Bounds: memory as [`Relay::memory_bytes`] says plus a fixed 64 KiB receive buffer; no log
//! file; output is one short line per status period.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use clap::Parser;
use engine_net::{Datagram, UdpDatagram};
use engine_relay::{Relay, RelayConfig};
use std::io::Write;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Set by the signal handler (like a `volatile sig_atomic_t` in C), read once per loop.
static STOP: AtomicBool = AtomicBool::new(false);

#[derive(Parser, Debug)]
#[command(
    name = "sproutyard-relay",
    about = "Relay and meeting point for players who connect by join code"
)]
struct Args {
    /// Address to listen on (UDP).
    #[arg(long, default_value = "0.0.0.0:3478")]
    bind: SocketAddr,
    /// Rooms held at most.
    #[arg(long, default_value_t = 10_000)]
    max_rooms: usize,
    /// Seconds of silence before a member is dropped.
    #[arg(long, default_value_t = 30)]
    idle_s: u64,
    /// Kilobytes per second each member may have forwarded.
    #[arg(long, default_value_t = 256)]
    kib_per_s: u32,
    /// New rooms and joins per second, all players together.
    #[arg(long, default_value_t = 200)]
    joins_per_s: u32,
    /// Seconds between status lines (0: only the last one).
    #[arg(long, default_value_t = 60)]
    status_every_s: u64,
    /// Stop by itself after this many seconds (tests).
    #[arg(long)]
    for_s: Option<u64>,
}

fn status(relay: &Relay, start: Instant, last: bool) {
    let s = relay.stats();
    let line = serde_json::json!({
        "relay": if last { "stopped" } else { "running" },
        "t_s": start.elapsed().as_secs(),
        "rooms": s.rooms,
        "members": s.members,
        "opened": s.opened,
        "joined": s.joined,
        "forwarded": s.forwarded,
        "forwarded_bytes": s.forwarded_bytes,
        "rate_dropped": s.rate_dropped,
        "refused": s.refused,
        "malformed": s.malformed,
        "expired": s.expired,
        "memory_bytes": relay.memory_bytes(),
    });
    // A closed pipe must not stop the relay: the status is only a courtesy.
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn run(args: &Args) -> Result<(), String> {
    ctrlc::set_handler(|| STOP.store(true, Ordering::Relaxed)).map_err(|e| format!("signal handler: {e}"))?;
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| format!("no OS random source: {e}"))?;
    let mut socket = UdpDatagram::bind(args.bind).map_err(|e| e.to_string())?;
    if let Some(addr) = socket.local_addr() {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(
            out,
            "{}",
            serde_json::json!({ "relay": "listening", "addr": addr.to_string() })
        );
        let _ = out.flush();
    }
    let config = RelayConfig {
        max_rooms: args.max_rooms,
        idle_timeout: args.idle_s.max(1) * 1_000_000,
        bytes_per_s: args.kib_per_s.saturating_mul(1024),
        burst_bytes: args.kib_per_s.saturating_mul(1024).max(64 * 1024),
        joins_per_s: args.joins_per_s.max(1),
    };
    let mut relay = Relay::new(config, seed);
    let start = Instant::now();
    let every = Duration::from_secs(args.status_every_s);
    let mut next_status = start + every;
    while !STOP.load(Ordering::Relaxed) {
        if args
            .for_s
            .is_some_and(|s| start.elapsed() >= Duration::from_secs(s))
        {
            break;
        }
        let now = start.elapsed().as_micros() as u64;
        let handled = relay.poll(now, &mut socket as &mut dyn Datagram, 256);
        if handled == 0 {
            // Nothing waiting: a millisecond's nap costs at most that much latency.
            std::thread::sleep(Duration::from_millis(1));
        }
        if !every.is_zero() && Instant::now() >= next_status {
            status(&relay, start, false);
            next_status += every;
        }
    }
    status(&relay, start, true);
    Ok(())
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sproutyard-relay: {e}");
            ExitCode::FAILURE
        }
    }
}

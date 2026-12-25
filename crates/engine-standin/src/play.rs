//! Playing a script into the driver in real time, and the marker file that switches the
//! driver on (decision 0910).
//!
//! The driver does nothing unless the marker exists and was written in the last
//! [`MARKER_FRESH_SECONDS`]: SteamVR then loads it as a headset; otherwise it tells SteamVR it
//! found no headset and SteamVR goes on with the real one. The player writes the marker before
//! it starts, rewrites it every second and removes it when it ends, so a player that is killed
//! leaves a marker that goes stale on its own.

use crate::script::Script;
use crate::wire::{self, FromDriver, Haptic, Status};
use engine_core::{Diagnostic, Errors};
use serde_json::{Value, json};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub mod codes {
    /// The marker or the socket could not be made.
    pub const SETUP: &str = "standin.setup";
    /// No driver answered in time (SteamVR not running, or the driver not registered).
    pub const NO_DRIVER: &str = "standin.no_driver";
}

/// The driver ignores a marker older than this.
pub const MARKER_FRESH_SECONDS: u64 = 10;
pub const DEFAULT_PORT: u16 = 47610;
pub const MARKER_FORMAT: &str = "sproutyard-standin 1";

/// Haptic events kept in the report; later ones are only counted.
const HAPTICS_KEPT: usize = 1024;
/// Frame lateness samples kept for the percentiles (about 18 minutes at 90 Hz).
const LATENESS_KEPT: usize = 100_000;

/// Where the marker lives: `SPROUTYARD_STANDIN_MARKER` if set, else
/// `%LOCALAPPDATA%\Sproutyard\standin.txt` on Windows and
/// `$XDG_STATE_HOME/sproutyard/standin.txt` (or `~/.local/state/...`) elsewhere. The driver
/// looks in the same place.
pub fn marker_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SPROUTYARD_STANDIN_MARKER") {
        return Some(PathBuf::from(p));
    }
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Sproutyard")
    } else if let Some(s) = std::env::var_os("XDG_STATE_HOME") {
        PathBuf::from(s).join("sproutyard")
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".local/state/sproutyard")
    };
    Some(base.join("standin.txt"))
}

/// The marker while the player runs; removed when dropped (also on an early error return).
struct Marker {
    path: PathBuf,
    text: String,
}

impl Marker {
    fn write(path: &Path, port: u16) -> Result<Marker, Errors> {
        let text = format!("{MARKER_FORMAT}\nport {port}\npid {}\n", std::process::id());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| setup(format!("cannot make {}: {e}", dir.display())))?;
        }
        let m = Marker {
            path: path.to_path_buf(),
            text,
        };
        m.refresh()?;
        Ok(m)
    }
    /// Rewrites the same text, so its modified time is now.
    fn refresh(&self) -> Result<(), Errors> {
        engine_host::write_replacing(&self.path, self.text.as_bytes(), None)
            .map(|_| ())
            .map_err(|e| setup(format!("cannot write {}: {e}", self.path.display())))
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn setup(msg: String) -> Errors {
    Errors::from(Diagnostic::error(codes::SETUP, msg))
}

#[derive(Debug, Clone)]
pub struct PlayOptions {
    /// The driver's port on 127.0.0.1 (written into the marker).
    pub port: u16,
    /// Frames sent per second.
    pub hz: f64,
    /// Seconds to keep sending the last state after the script ends.
    pub hold_seconds: f64,
    /// Seconds to wait for the driver's first status before giving up; the script clock
    /// starts at that status. `None` starts at once and does not need a driver.
    pub wait_for_driver: Option<f64>,
    pub marker: PathBuf,
}

/// What a run saw; [`Played::to_json`] is the command's report.
#[derive(Debug, Default)]
pub struct Played {
    pub frames_sent: u32,
    pub seconds: f64,
    pub waited_seconds: f64,
    pub status: Option<Status>,
    pub statuses: u32,
    pub haptics: Vec<(f64, Haptic)>,
    pub haptics_total: u32,
    /// Microseconds each frame was sent after its due time.
    lateness_us: Vec<u32>,
}

impl Played {
    fn note(&mut self, msg: FromDriver, at: f64) {
        match msg {
            FromDriver::Status(s) => {
                self.status = Some(s);
                self.statuses += 1;
            }
            FromDriver::Haptic(h) => {
                self.haptics_total += 1;
                if self.haptics.len() < HAPTICS_KEPT {
                    self.haptics.push((at, h));
                }
            }
        }
    }

    pub fn lateness_ms(&self, q: f64) -> f64 {
        if self.lateness_us.is_empty() {
            return 0.0;
        }
        let mut v = self.lateness_us.clone(); // sorted copy; the samples stay in send order
        v.sort_unstable();
        let i = ((v.len() - 1) as f64 * q).round() as usize;
        f64::from(v[i]) / 1000.0
    }

    pub fn to_json(&self, script: &Script) -> Value {
        let s = self.status.unwrap_or_default();
        json!({
            "frames_sent": self.frames_sent,
            "seconds": self.seconds,
            "waited_for_driver_seconds": self.waited_seconds,
            "script": {
                "end_tick": script.end_tick,
                "events_used": script.used,
                "ignored": script.ignored,
                "ignored_other": script.ignored_other,
            },
            "send_lateness_ms": { "p50": self.lateness_ms(0.5), "p99": self.lateness_ms(0.99), "max": self.lateness_ms(1.0) },
            "driver": self.status.map(|_| json!({
                "statuses": self.statuses,
                "frames_received": s.frames,
                "last_seq": s.last_seq,
                "vsyncs": s.vsyncs,
                "presents": s.presents,
                "headset_added": s.devices & 1 != 0,
                "left_added": s.devices & 2 != 0,
                "right_added": s.devices & 4 != 0,
                "dropped": s.dropped,
            })),
            "haptics_total": self.haptics_total,
            "haptics": self.haptics.iter().map(|(t, h)| json!({
                "at": t, "hand": if h.hand == 0 { "left" } else { "right" },
                "seconds": h.seconds, "frequency": h.frequency, "amplitude": h.amplitude,
            })).collect::<Vec<_>>(),
        })
    }
}

fn drain(sock: &UdpSocket, played: &mut Played, at: f64) {
    let mut buf = [0u8; 64];
    // Non-blocking: stops at the first WouldBlock; a datagram of another size is dropped.
    while let Ok(n) = sock.recv(&mut buf) {
        if let Some(m) = wire::decode_from_driver(&buf[..n]) {
            played.note(m, at);
        }
    }
}

fn sleep_until(due: Instant) {
    let now = Instant::now();
    if due > now {
        std::thread::sleep(due - now);
    }
}

/// Plays `script` into the driver and returns what it saw.
pub fn play(script: &Script, o: &PlayOptions) -> Result<Played, Errors> {
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| setup(format!("cannot open a local socket: {e}")))?;
    sock.connect(SocketAddr::from((Ipv4Addr::LOCALHOST, o.port)))
        .and_then(|()| sock.set_nonblocking(true))
        .map_err(|e| setup(format!("cannot use the local socket: {e}")))?;
    let marker = Marker::write(&o.marker, o.port)?;
    let period = Duration::from_secs_f64(1.0 / o.hz.max(1.0));
    let mut played = Played::default();
    let mut seq: u32 = 0;
    let mut refreshed = Instant::now();
    let mut send = |played: &mut Played, f: &mut wire::Frame| {
        seq = seq.wrapping_add(1);
        f.seq = seq;
        // A refused send (no driver bound yet) is normal before SteamVR starts.
        let _ = sock.send(&wire::encode_frame(f));
        played.frames_sent += 1;
    };

    // Waiting: the first state, until the driver says it is there.
    let begin = Instant::now();
    if let Some(limit) = o.wait_for_driver {
        let mut due = begin;
        while played.status.is_none() {
            if begin.elapsed().as_secs_f64() > limit {
                return Err(Errors::from(
                    Diagnostic::error(codes::NO_DRIVER, format!("no stand-in driver answered within {limit} s"))
                        .fix("start SteamVR after `sproutyard standin`, and check the driver is registered (`vrpathreg show`)"),
                ));
            }
            send(&mut played, &mut script.frame_at(0.0));
            drain(&sock, &mut played, 0.0);
            if refreshed.elapsed() >= Duration::from_secs(1) {
                marker.refresh()?;
                refreshed = Instant::now();
            }
            due += period;
            sleep_until(due);
        }
    }
    played.waited_seconds = begin.elapsed().as_secs_f64();

    let start = Instant::now();
    let total = script.seconds() + o.hold_seconds.max(0.0);
    let mut n: u32 = 0;
    loop {
        let due = start + period * n;
        let t = (due - start).as_secs_f64();
        if t > total {
            break;
        }
        sleep_until(due);
        let late = Instant::now().saturating_duration_since(due);
        if played.lateness_us.len() < LATENESS_KEPT {
            played
                .lateness_us
                .push(u32::try_from(late.as_micros()).unwrap_or(u32::MAX));
        }
        send(&mut played, &mut script.frame_at(t));
        drain(&sock, &mut played, t);
        if refreshed.elapsed() >= Duration::from_secs(1) {
            marker.refresh()?;
            refreshed = Instant::now();
        }
        n += 1;
    }
    played.seconds = start.elapsed().as_secs_f64();
    drop(marker);
    Ok(played)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{Frame, decode_frame, encode_haptic, encode_status};
    use engine_input::InputEvent;

    /// A stand-in for the driver: answers every frame with a status, and sends one haptic
    /// when the right trigger is first pulled.
    fn fake_driver() -> (u16, std::thread::JoinHandle<Vec<Frame>>) {
        let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let port = sock.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let mut got = Vec::new();
            let mut buf = [0u8; 256];
            let mut buzzed = false;
            while let Ok((n, from)) = sock.recv_from(&mut buf) {
                let Some(f) = decode_frame(&buf[..n]) else {
                    continue;
                };
                got.push(f);
                let s = Status {
                    frames: got.len() as u32,
                    last_seq: f.seq,
                    vsyncs: got.len() as u64,
                    presents: 0,
                    devices: 0b111,
                    dropped: 0,
                };
                sock.send_to(&encode_status(&s), from).unwrap();
                if f.hands[1].1.trigger > 0.5 && !buzzed {
                    buzzed = true;
                    let h = Haptic {
                        hand: 1,
                        seconds: 0.1,
                        frequency: 160.0,
                        amplitude: 1.0,
                    };
                    sock.send_to(&encode_haptic(&h), from).unwrap();
                }
            }
            got
        });
        (port, h)
    }

    #[test]
    fn a_script_plays_into_a_driver_and_the_marker_comes_and_goes() {
        let dir = engine_host::temp_dir("standin-test").unwrap();
        let marker = dir.path().join("standin.txt");
        let (port, driver) = fake_driver();
        let ev = vec![InputEvent {
            tick: 6,
            input: Some("xr:right/trigger".into()),
            value: 1.0,
            ..InputEvent::default()
        }];
        let script = Script::from_events(&ev);
        let o = PlayOptions {
            port,
            hz: 90.0,
            hold_seconds: 0.2,
            wait_for_driver: Some(5.0),
            marker: marker.clone(),
        };
        let m = marker.clone();
        let seen = std::thread::spawn(move || {
            for _ in 0..200 {
                if let Ok(t) = std::fs::read_to_string(&m) {
                    return Some(t);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            None
        });
        let played = play(&script, &o).unwrap();
        let text = seen.join().unwrap().expect("marker written while playing");
        assert!(
            text.starts_with(MARKER_FORMAT) && text.contains(&format!("port {port}")),
            "{text}"
        );
        assert!(!marker.exists(), "marker removed at the end");
        let frames = driver.join().unwrap();
        assert!(frames.len() >= 20, "{} frames", frames.len());
        assert!(frames.windows(2).all(|w| w[1].seq == w[0].seq + 1));
        assert!(frames.last().unwrap().hands[1].1.trigger == 1.0);
        let s = played.status.unwrap();
        assert_eq!(s.devices, 0b111);
        assert_eq!(played.haptics_total, 1);
        let j = played.to_json(&script);
        assert_eq!(j["driver"]["right_added"], true);
        assert_eq!(j["haptics"][0]["hand"], "right");
    }

    #[test]
    fn no_driver_is_a_clear_error_and_leaves_no_marker() {
        let dir = engine_host::temp_dir("standin-test").unwrap();
        let marker = dir.path().join("standin.txt");
        // A bound socket that never answers.
        let quiet = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let o = PlayOptions {
            port: quiet.local_addr().unwrap().port(),
            hz: 90.0,
            hold_seconds: 0.0,
            wait_for_driver: Some(0.2),
            marker: marker.clone(),
        };
        let e = play(&Script::default(), &o).unwrap_err();
        assert_eq!(e.0[0].code, codes::NO_DRIVER);
        assert!(!marker.exists());
    }
}

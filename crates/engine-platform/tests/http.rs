//! The HTTP backend against the reference server, in process (no sockets).
use engine_platform::reference::{Direct, ReferenceServer};
use engine_platform::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-http-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn fast() -> HttpConfig {
    HttpConfig {
        base_delay: Duration::from_millis(2),
        max_delay: Duration::from_millis(8),
        ..HttpConfig::default()
    }
}

fn open(name: &str, server: &Arc<ReferenceServer>, player: u64) -> HttpPlatform {
    let mut p = HttpPlatform::new(
        tmp(name),
        Direct {
            server: Arc::clone(server),
            player,
        },
        fast(),
    )
    .unwrap();
    p.set_player(player, &format!("P{player}"));
    p
}

#[test]
fn achievements_and_stats_reach_another_machine() {
    let server = ReferenceServer::new();
    let mut a = open("ach-a", &server, 7);
    a.unlock("FIRST").unwrap();
    a.set_stat("built", StatValue::Int(12)).unwrap();
    a.store().unwrap();
    assert!(a.wait_idle(WAIT));
    let mut b = open("ach-b", &server, 7);
    assert!(!b.is_unlocked("FIRST").unwrap());
    b.pull();
    assert!(b.wait_idle(WAIT));
    b.pump();
    assert!(b.is_unlocked("FIRST").unwrap());
    assert_eq!(b.stat("built").unwrap(), Some(StatValue::Int(12)));
    // Another player sees none of it.
    let mut c = open("ach-c", &server, 8);
    c.pull();
    assert!(c.wait_idle(WAIT));
    c.pump();
    assert!(!c.is_unlocked("FIRST").unwrap());
}

#[test]
fn cloud_files_round_trip_and_newer_local_copy_stays() {
    let server = ReferenceServer::new();
    server.set_clock(1_000);
    let mut a = open("files-a", &server, 1);
    a.write("slot1.sav", b"one").unwrap();
    a.write("odd name #1.sav", b"two").unwrap();
    assert!(a.wait_idle(WAIT));
    assert_eq!(a.write("../x", b"no").unwrap_err().code, codes::NAME);
    let mut b = open("files-b", &server, 1);
    // A file written here after the server's copy (real clock is far past 1000) stays.
    b.write("slot1.sav", b"newer here").unwrap();
    assert!(b.wait_idle(WAIT));
    server.set_clock(1_000);
    b.pull();
    assert!(b.wait_idle(WAIT));
    b.pump();
    assert_eq!(b.read("odd name #1.sav").unwrap().as_deref(), Some(&b"two"[..]));
    assert_eq!(b.read("slot1.sav").unwrap().as_deref(), Some(&b"newer here"[..]));
    b.delete("odd name #1.sav").unwrap();
    assert!(b.wait_idle(WAIT));
    let mut c = open("files-c", &server, 1);
    c.pull();
    assert!(c.wait_idle(WAIT));
    c.pump();
    assert!(
        c.read("odd name #1.sav").unwrap().is_none(),
        "deleted on the server too"
    );
}

#[test]
fn files_over_the_limit_are_refused() {
    let server = ReferenceServer::new();
    let cfg = HttpConfig {
        max_file: 4,
        ..fast()
    };
    let mut p = HttpPlatform::new(tmp("big"), Direct { server, player: 1 }, cfg).unwrap();
    assert_eq!(p.write("a", b"12345").unwrap_err().code, codes::TOO_BIG);
    p.write("a", b"1234").unwrap();
}

fn answers(p: &mut HttpPlatform, n: usize) -> Vec<BoardEvent> {
    let end = Instant::now() + WAIT;
    let mut out = Vec::new();
    while out.len() < n && Instant::now() < end {
        out.extend(p.poll());
        std::thread::sleep(Duration::from_millis(2));
    }
    out
}

#[test]
fn boards_rank_players_and_answer_every_request_once() {
    let server = ReferenceServer::new();
    let mut a = open("board-a", &server, 1);
    let mut b = open("board-b", &server, 2);
    let mk = Some((SortOrder::Descending, ScoreDisplay::Numeric));
    a.find("daily", mk);
    assert!(matches!(
        answers(&mut a, 1)[0],
        BoardEvent::Found { found: true, .. }
    ));
    b.find("daily", None);
    assert!(matches!(
        answers(&mut b, 1)[0],
        BoardEvent::Found { found: true, .. }
    ));
    b.find("nope", None);
    assert!(matches!(
        answers(&mut b, 1)[0],
        BoardEvent::Found { found: false, .. }
    ));

    a.upload("daily", 50, true, &[1, 2]);
    b.upload("daily", 90, true, &[]);
    let up = answers(&mut b, 1);
    assert!(
        matches!(
            up[0],
            BoardEvent::Uploaded {
                ok: true,
                changed: true,
                rank: 1,
                ..
            }
        ),
        "{up:?}"
    );
    answers(&mut a, 1);
    b.upload("daily", 10, true, &[]);
    assert!(matches!(
        answers(&mut b, 1)[0],
        BoardEvent::Uploaded {
            ok: true,
            changed: false,
            rank: 1,
            ..
        }
    ));

    b.download("daily", RowRange::Global { from: 1, to: 10 });
    let BoardEvent::Rows { rows, .. } = &answers(&mut b, 1)[0] else {
        panic!("rows")
    };
    assert_eq!(
        rows.iter().map(|r| (r.user, r.score)).collect::<Vec<_>>(),
        [(2, 90), (1, 50)]
    );
    assert_eq!(rows[0].name, "P2");
    a.download("daily", RowRange::AroundPlayer { before: 1, after: 0 });
    let BoardEvent::Rows { rows, .. } = &answers(&mut a, 1)[0] else {
        panic!("rows")
    };
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].details, vec![1, 2]);
    assert!(a.poll().is_empty(), "each request is answered once");
}

#[test]
fn a_bad_board_name_is_answered_as_failed_without_a_request() {
    let server = ReferenceServer::new();
    let mut p = open("badname", &server, 1);
    p.upload("", 1, false, &[]);
    p.download(&"x".repeat(200), RowRange::Friends);
    let got = p.poll();
    assert_eq!(got.len(), 2);
    assert!(matches!(got[0], BoardEvent::Uploaded { ok: false, .. }));
    assert!(matches!(&got[1], BoardEvent::Rows { rows, .. } if rows.is_empty()));
    assert_eq!(server.requests(), 0);
}

#[test]
fn failures_are_retried_with_backoff_then_given_up() {
    let server = ReferenceServer::new();
    let mut p = open("retry", &server, 1);
    server.fail_next(2);
    p.unlock("A").unwrap();
    p.store().unwrap();
    assert!(p.wait_idle(WAIT));
    assert_eq!(server.requests(), 3, "two refusals and the retry that worked");
    assert_eq!(
        p.stats(),
        HttpStats {
            done: 1,
            failed: 0,
            dropped: 0
        }
    );

    // Every attempt fails: 1 first try + 4 retries, then the job is dropped, not repeated.
    let before = server.requests();
    server.fail_next(100);
    p.store().unwrap();
    assert!(p.wait_idle(WAIT));
    assert_eq!(server.requests() - before, 5);
    assert_eq!(p.stats().failed, 1);
    // A request that gets no answer still gets its one (failed) event.
    p.upload("daily", 1, true, &[]);
    let ev = answers(&mut p, 1);
    assert!(matches!(
        ev[0],
        BoardEvent::Uploaded {
            ok: false,
            rank: 0,
            ..
        }
    ));
}

#[test]
fn a_dead_server_never_blocks_the_game_thread() {
    let server = ReferenceServer::new();
    // The worker is stuck on a slow request while the game keeps going.
    server.stall_next(1, 1500);
    let mut p = open("stall", &server, 1);
    let start = Instant::now();
    for i in 0..200 {
        p.write(&format!("f{}", i % 5), b"data").unwrap();
        p.unlock("A").unwrap();
        p.store().unwrap();
        p.upload("b", i, true, &[]);
        p.poll();
    }
    assert!(
        start.elapsed() < Duration::from_millis(1200),
        "calls returned while the worker waited"
    );
    assert!(
        p.stats().dropped > 0,
        "a full queue drops jobs instead of waiting"
    );
    // Dropping the platform stops the worker without draining the queue.
    drop(p);
}

/// The reference server behind a cable that can be pulled.
struct Cable {
    server: Direct,
    cut: Arc<std::sync::atomic::AtomicBool>,
}

impl Transport for Cable {
    fn send(&mut self, r: &HttpRequest) -> std::result::Result<HttpResponse, String> {
        if self.cut.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("no network".into());
        }
        self.server.send(r)
    }
}

/// Decision 0775: what was played without a network reaches the server from a later run, and
/// no clock decides which copy is the right one.
#[test]
fn offline_changes_go_up_in_the_next_run_and_others_come_down() {
    let server = ReferenceServer::new();
    // The server's clock is far ahead of this machine's.
    server.set_clock(4_000_000_000);
    let mut other = open("late-b", &server, 1);
    other.write("a.sav", b"old a").unwrap();
    other.write("b.sav", b"old b").unwrap();
    other.write("gone.sav", b"x").unwrap();
    other.set_stat("built", StatValue::Int(1)).unwrap();
    other.store().unwrap();
    assert!(other.wait_idle(WAIT));

    let dir = tmp("late-a");
    let cut = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let start = || {
        let cable = Cable {
            server: Direct {
                server: Arc::clone(&server),
                player: 1,
            },
            cut: Arc::clone(&cut),
        };
        HttpPlatform::new(&dir, cable, fast()).unwrap()
    };
    let settle = |p: &mut HttpPlatform| {
        p.pull();
        assert!(p.wait_idle(WAIT));
        p.pump();
    };
    let mut a = start();
    settle(&mut a);
    cut.store(true, std::sync::atomic::Ordering::SeqCst);
    a.write("a.sav", b"played offline").unwrap();
    a.delete("gone.sav").unwrap();
    a.set_stat("built", StatValue::Int(5)).unwrap();
    a.store().unwrap();
    assert!(a.wait_idle(WAIT));
    drop(a);
    // Meanwhile the other machine plays on.
    other.write("b.sav", b"new b").unwrap();
    assert!(other.wait_idle(WAIT));

    cut.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut a = start();
    settle(&mut a);
    assert_eq!(a.read("a.sav").unwrap().as_deref(), Some(&b"played offline"[..]));
    assert_eq!(a.read("b.sav").unwrap().as_deref(), Some(&b"new b"[..]));
    assert!(a.read("gone.sav").unwrap().is_none());
    settle(&mut other);
    assert_eq!(
        other.read("a.sav").unwrap().as_deref(),
        Some(&b"played offline"[..])
    );
    assert_eq!(other.stat("built").unwrap(), Some(StatValue::Int(5)));
    // Nothing is left to send, on disk either.
    let sent = server.requests();
    drop(a);
    let mut a = start();
    settle(&mut a);
    assert_eq!(
        server.requests() - sent,
        4,
        "two lists and two files are read, nothing is sent"
    );
}

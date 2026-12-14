//! The HTTP backend over real sockets (feature `net`): local server only, no outside calls.
#![cfg(feature = "net")]
use engine_platform::reference::ReferenceServer;
use engine_platform::*;
use std::time::{Duration, Instant};

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-httpnet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn client(name: &str, url: &str, player: u64, timeout: Duration) -> HttpPlatform {
    let cfg = HttpConfig {
        base_delay: Duration::from_millis(5),
        max_delay: Duration::from_millis(20),
        ..HttpConfig::default()
    };
    let net = Network::new(url, Some("token"), player, timeout, 1 << 20);
    HttpPlatform::new(dir(name), net, cfg).unwrap()
}

#[test]
fn everything_works_over_sockets() {
    let server = ReferenceServer::new();
    let serving = server.serve().unwrap();
    let mut a = client("a", &serving.url(), 3, Duration::from_secs(2));
    a.unlock("X").unwrap();
    a.store().unwrap();
    a.write("save.dat", &[1, 2, 3]).unwrap();
    a.find("b", Some((SortOrder::Ascending, ScoreDisplay::TimeSeconds)));
    a.upload("b", 30, true, &[]);
    assert!(a.wait_idle(Duration::from_secs(10)));
    let ev = a.poll();
    assert_eq!(ev.len(), 2);
    assert!(
        matches!(
            ev[1],
            BoardEvent::Uploaded {
                ok: true,
                rank: 1,
                ..
            }
        ),
        "{ev:?}"
    );

    let mut b = client("b", &serving.url(), 3, Duration::from_secs(2));
    b.pull();
    assert!(b.wait_idle(Duration::from_secs(10)));
    b.pump();
    assert!(b.is_unlocked("X").unwrap());
    assert_eq!(b.read("save.dat").unwrap(), Some(vec![1, 2, 3]));
}

#[test]
fn a_stalled_server_times_out_and_the_job_is_retried() {
    let server = ReferenceServer::new();
    let serving = server.serve().unwrap();
    server.stall_next(1, 600);
    let mut p = client("t", &serving.url(), 1, Duration::from_millis(200));
    let start = Instant::now();
    p.unlock("A").unwrap();
    p.store().unwrap();
    assert!(
        start.elapsed() < Duration::from_millis(100),
        "store returned at once"
    );
    assert!(p.wait_idle(Duration::from_secs(10)));
    assert_eq!(p.stats().done, 1, "the retry after the time-out worked");
    assert!(server.requests() >= 2);
}

#[test]
fn no_server_at_all_fails_the_job_and_nothing_else() {
    let mut p = client("dead", "http://127.0.0.1:1", 1, Duration::from_millis(200));
    p.unlock("A").unwrap();
    p.store().unwrap();
    p.find("b", None);
    assert!(p.wait_idle(Duration::from_secs(20)));
    assert_eq!(p.stats().failed, 2);
    assert!(matches!(p.poll()[0], BoardEvent::Found { found: false, .. }));
    assert!(p.is_unlocked("A").unwrap(), "the local copy is untouched");
}

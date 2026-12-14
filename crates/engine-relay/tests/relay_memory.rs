//! NET-4 proof: the relay holds 1,000 idle rooms within a stated memory bound, admits them
//! at its join rate, keeps them while their hosts keep alive, and gives them back when the
//! hosts go silent. One test in its own binary, so the process's memory is only its own.

use engine_net::code_link::{CodeLink, KeySource, LinkState};
use engine_net::nat::{NatNet, NatSocket, v4};
use engine_net::{Datagram, Micros};
use engine_relay::{Relay, RelayConfig};

/// The stated bound: 1,000 idle rooms in at most 320 KiB of relay tables (about 330 bytes a
/// room: a hash slot, a tag slot and room for two members).
const BOUND_1000: usize = 320 * 1024;
const STEP: Micros = 50_000;

/// Resident memory of this process in KiB (Linux only).
fn rss_kib() -> Option<usize> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

#[test]
fn a_thousand_idle_rooms_stay_inside_the_bound() {
    let net = NatNet::new();
    let relay_addr = v4(198, 51, 100, 7, 3478);
    let mut relay_sock = net.public(relay_addr);
    let mut relay = Relay::new(RelayConfig::default(), [3; 32]);
    let empty = relay.memory_bytes();
    let rss_before = rss_kib();

    let mut hosts: Vec<CodeLink<NatSocket>> = (0..1000u32)
        .map(|i| {
            let sock = net.public(v4(100, 64, (i / 250) as u8, (i % 250) as u8 + 1, 5000));
            let mut seed = [0u8; 32];
            seed[..4].copy_from_slice(&i.to_le_bytes());
            CodeLink::host(sock, relay_addr, 4, KeySource::new(seed))
        })
        .collect();
    let mut now: Micros = 0;
    let mut tick = |hosts: &mut Vec<CodeLink<NatSocket>>, relay: &mut Relay, now: Micros| {
        for h in hosts.iter_mut() {
            h.tick(now);
        }
        relay.poll(now, &mut relay_sock, usize::MAX);
    };
    // All 1,000 ask at once; the join rate (200 a second) lets them in over about 5 s, and
    // the busy ones keep asking.
    while now < 9_000_000 && hosts.iter().any(|h| h.state() != LinkState::Ready) {
        now += STEP;
        tick(&mut hosts, &mut relay, now);
    }
    assert!(hosts.iter().all(|h| h.state() == LinkState::Ready));
    let admitted_in = now;
    assert!(admitted_in >= 4_000_000, "the join rate held: {admitted_in} us");
    assert!(relay.stats().refused > 0, "busy refusals were sent");

    // A minute of idling: hosts keep alive every 5 s, nothing expires.
    let until = now + 60_000_000;
    while now < until {
        now += STEP;
        tick(&mut hosts, &mut relay, now);
    }
    let s = relay.stats();
    assert_eq!((s.rooms, s.members, s.expired), (1000, 1000, 0));
    let held = relay.memory_bytes();
    let rss_after = rss_kib();
    eprintln!(
        "1,000 idle rooms: {held} bytes of tables ({} a room; empty relay {empty}); admitted in {} ms; RSS {:?} -> {:?} KiB",
        held / 1000,
        admitted_in / 1000,
        rss_before,
        rss_after
    );
    assert!(held <= BOUND_1000, "{held} bytes over the bound of {BOUND_1000}");
    // The count is real memory: the process did not grow by much more than it (the hosts,
    // the simulated network and the test's own tables are in the same process).
    if let (Some(a), Some(b)) = (rss_before, rss_after) {
        assert!(b.saturating_sub(a) < 8 * 1024, "process grew {} KiB", b - a);
    }

    // The hosts go quiet: after the idle time-out every room is gone and the tables shrink.
    drop(hosts);
    let until = now + 32_000_000;
    while now < until {
        now += STEP;
        relay.poll(now, &mut relay_sock, usize::MAX);
    }
    let s = relay.stats();
    assert_eq!((s.rooms, s.members, s.expired), (0, 0, 1000));
    assert!(
        relay.memory_bytes() < held / 4,
        "{} bytes after all rooms closed",
        relay.memory_bytes()
    );
}

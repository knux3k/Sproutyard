//! NET-4 extra proof over real sockets: the `sproutyard-relay` program on 127.0.0.1, two
//! players connecting by code through it with UDP, a direct path found, data both ways, and
//! the program stopping on a signal with a last status line. Deadlines are generous: slow CI
//! machines only make it take longer.

use engine_net::code_link::{CodeLink, KeySource, LinkState, Path};
use engine_net::udp::peer_of;
use engine_net::{Datagram, PeerId, UdpDatagram};
use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn players_meet_through_the_relay_program() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sproutyard-relay"));
    cmd.args(["--bind", "127.0.0.1:0", "--for-s", "60", "--status-every-s", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = engine_host::spawn(cmd).expect("start the relay");
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let first = lines.next().expect("a first line").expect("utf-8");
    let v: serde_json::Value = serde_json::from_str(&first).expect("json");
    let addr: SocketAddr = v["addr"].as_str().expect("addr").parse().expect("an address");
    let relay = peer_of(addr);

    let any: SocketAddr = "127.0.0.1:0".parse().expect("addr");
    let mut host = CodeLink::host(
        UdpDatagram::bind(any).expect("bind"),
        relay,
        2,
        KeySource::from_os().expect("seed"),
    );
    let start = Instant::now();
    let now = || start.elapsed().as_micros() as u64;
    let deadline = Duration::from_secs(15);
    while host.state() == LinkState::Opening && start.elapsed() < deadline {
        host.tick(now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(host.state(), LinkState::Ready);
    let code = host.code().expect("a code");
    let mut guest = CodeLink::join(
        UdpDatagram::bind(any).expect("bind"),
        relay,
        code,
        KeySource::from_os().expect("seed"),
    );
    let mut got = Vec::new();
    let mut sent = false;
    while start.elapsed() < deadline {
        host.tick(now());
        guest.tick(now());
        let direct =
            host.path(PeerId(2)) == Some(Path::Direct) && guest.path(PeerId(1)) == Some(Path::Direct);
        if direct && !sent {
            host.send_to(PeerId(2), b"over udp").expect("send");
            guest.send_to(PeerId(1), b"and back").expect("send");
            sent = true;
        }
        while let Some(p) = guest.recv_from() {
            got.push(p);
        }
        while let Some(p) = host.recv_from() {
            got.push(p);
        }
        if got.len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    got.sort();
    assert_eq!(
        got,
        vec![
            (PeerId(1), b"over udp".to_vec()),
            (PeerId(2), b"and back".to_vec())
        ]
    );
    guest.leave();
    host.leave();

    // Let the relay read the two `Leave`s, then stop it the way a service manager would
    // (SIGTERM; elsewhere it stops by itself after `--for-s`). It says what it did.
    std::thread::sleep(Duration::from_millis(300));
    #[cfg(unix)]
    {
        let mut kill = Command::new("kill");
        kill.args(["-TERM", &child.id().to_string()]);
        assert!(engine_host::output(kill).expect("kill").status.success());
    }
    let status = child.wait().expect("wait");
    assert!(status.success());
    let last = lines.map_while(Result::ok).last().expect("a last line");
    let v: serde_json::Value = serde_json::from_str(&last).expect("json");
    assert_eq!(v["relay"], "stopped");
    assert_eq!((v["opened"].as_u64(), v["joined"].as_u64()), (Some(1), Some(1)));
    assert_eq!(v["rooms"], 0, "both left, so the room closed");
}

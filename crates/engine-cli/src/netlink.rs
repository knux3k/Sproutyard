//! How one peer of `netplay` or `serve` opens its link ([`engine_net::link`], decisions 0570
//! and 0818), for a program that has nothing to do until it is open.

use engine_core::{Diagnostic, Errors};
use engine_net::link::{self, Open, Wire};
use engine_net::{Datagram, Micros};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// Opens the socket, and the room when there is a relay; waits for the room (ten seconds at
/// most, then the link gives up). The link's clock starts at 0 after it.
pub fn open(o: &Open) -> Result<(Wire, SocketAddr), Errors> {
    // The command's own code: what its callers and tests know a refusal by.
    let ours = |e: Errors| -> Errors {
        let named = e.0.into_iter().map(|d| Diagnostic {
            code: crate::netplay::CODE,
            ..d
        });
        Errors(named.collect())
    };
    let (mut wire, local) = link::open(o).map_err(ours)?;
    let clock = Instant::now();
    while !wire.ready().map_err(ours)? {
        wire.tick(clock.elapsed().as_micros() as Micros);
        std::thread::sleep(Duration::from_millis(1));
    }
    wire.new_clock();
    Ok((wire, local))
}

/// Says goodbye to the relay, and waits for a simulated bad network to let it go (a second at
/// most). `now` is the session's clock.
pub fn leave(wire: &mut Wire, now: Micros) {
    wire.leave();
    let clock = Instant::now();
    while wire.held() > 0 && clock.elapsed() < Duration::from_secs(1) {
        wire.tick(now + clock.elapsed().as_micros() as Micros);
        std::thread::sleep(Duration::from_millis(1));
    }
}

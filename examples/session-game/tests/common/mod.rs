//! The relay the players of a test meet at.

use engine_net::UdpDatagram;
use engine_relay::{Relay, RelayConfig};
use std::sync::mpsc::{Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

/// The relay on a thread, until `stop` goes.
pub fn relay() -> (String, Sender<()>) {
    let mut socket = UdpDatagram::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = socket.local_addr().unwrap().to_string();
    let (stop, stopped) = channel();
    std::thread::spawn(move || {
        let clock = Instant::now();
        let mut relay = Relay::new(RelayConfig::default(), [1; 32]);
        while stopped.try_recv() == Err(TryRecvError::Empty) {
            if relay.poll(clock.elapsed().as_micros() as u64, &mut socket, 256) == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    });
    (addr, stop)
}

//! Streamed values and poses (decision 0812): eight players each stream two hand poses and
//! two grips beside a host that does not play, over a bad network, and every copy of the
//! sim reads the same bits.

use engine_core::Sim;
use engine_core::actions::ActionState;
use engine_core::module::Module;
use engine_input::InputModule;
use engine_net::lockstep::OTHER_VERSION;
use engine_net::sim::apply_frame;
use engine_net::stream::{StreamKind, StreamSpec, StreamValue};
use engine_net::wire::Writer;
use engine_net::{
    Delivery, Endpoint, Frame, Host, LinkConditions, LockstepConfig, LoopbackNet, NetModule, RosterEvent,
    SessionEvent, SimulateOptions, Transport, simulate,
};
use std::path::PathBuf;
use std::sync::Arc;

fn make(seed: u64) -> Result<Sim, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("drift.scene.json")).map_err(|e| e.to_string())?;
    let modules: Vec<Box<dyn Module>> = vec![Box::new(InputModule), Box::new(NetModule)];
    Sim::with_modules(&text, Some("drift.scene.json"), seed, Arc::new(modules), root)
        .map_err(|e| e.to_string())
}

/// 75 to 95 ms one way: a round trip of 150 to 190 ms, with 5% loss.
fn bad_link() -> LinkConditions {
    LinkConditions {
        latency_ms: 75.0,
        jitter_ms: 20.0,
        loss: 0.05,
        duplicate: 0.01,
    }
}

fn eight_streaming(ticks: u64) -> SimulateOptions {
    SimulateOptions {
        players: 8,
        host_plays: false,
        ticks,
        seed: 5,
        link: bad_link(),
        hash_interval: 60,
        input_change: 0.05,
        streams: true,
        ..SimulateOptions::default()
    }
}

/// The session settings of [`SimulateOptions::streams`].
fn hands() -> Vec<StreamSpec> {
    let pose = |name: &str| StreamSpec {
        name: name.into(),
        kind: StreamKind::Pose { range_m: 2.0 },
    };
    vec![
        pose("hand_l"),
        pose("hand_r"),
        StreamSpec {
            name: "grip_l".into(),
            kind: StreamKind::Amount,
        },
    ]
}

#[test]
fn eight_players_stream_two_poses_and_two_grips() {
    // One minute at 60 ticks a second.
    let r = simulate(&eight_streaming(3_600), &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert_eq!(r.peers.len(), 8);
    // Every datagram fits: the 1,150-byte limit plus the transport's 2-byte header.
    assert!(r.largest_datagram <= 1_152, "{}", r.largest_datagram);
    // From a sample to the frame it is stamped in: one way plus a tick, never a round trip
    // plus two ticks (190 ms + 33 ms).
    let age = r.stream_age_ms.unwrap();
    assert!(age <= 223, "a stream value was {age} ms old when stamped");
    for p in &r.peers {
        let up = p.bytes_sent as f64 * 8.0 / r.seconds / 1000.0;
        let down = p.bytes_received as f64 * 8.0 / r.seconds / 1000.0;
        println!(
            "slot {}: up {up:.1} kbit/s, down {down:.1} kbit/s, behind at most {}",
            p.slot, p.max_behind
        );
        assert!(
            up <= 64.0 && down <= 512.0,
            "slot {} sends {up:.1} and gets {down:.1} kbit/s",
            p.slot
        );
        // Never more than a lost frame's resend behind (one round trip and a bit).
        assert!(
            p.max_behind <= 40,
            "slot {} fell {} ticks behind",
            p.slot,
            p.max_behind
        );
    }
    println!(
        "largest datagram {} B, oldest stamped stream {age} ms, host {:.0} B/tick",
        r.largest_datagram, r.host_bytes_per_tick
    );
}

#[test]
fn a_stamped_pose_reads_the_same_bits_in_the_sim() {
    let cfg = LockstepConfig {
        streams: hands(),
        ..LockstepConfig::default()
    };
    let mut sim = make(1).unwrap();
    let pose = StreamValue::Pose {
        pos: [2048, -12, 16_000],
        rot: [100, -23_000, 7],
        largest: 3,
    };
    let frame = Frame {
        tick: sim.tick(),
        roster: vec![RosterEvent::Join {
            slot: 3,
            peer: engine_net::PeerId(9),
        }],
        streams: vec![(3, 1, pose), (3, 2, StreamValue::Amount(51))],
        ..Frame::default()
    };
    apply_frame(&mut sim, &cfg, &frame).unwrap();
    sim.step();
    let want = pose.decoded();
    let state = sim.world.resource::<ActionState>();
    for (name, v) in hands()[1].actions().iter().zip(&want) {
        let got = state.value(&format!("p3.{name}"));
        assert_eq!(got.to_bits(), v.to_bits(), "{name}");
    }
    assert_eq!(want[0].to_bits(), 0x3e80_0000, "2048 steps are a quarter metre");
    assert_eq!(state.value("p3.grip_l").to_bits(), (51.0f32 / 255.0).to_bits());
    assert_eq!(
        state.value("p3.hand_l.qw"),
        0.0,
        "a stream not stamped keeps its value"
    );
    // A player who leaves lets go of its streams too.
    let leave = Frame {
        tick: sim.tick(),
        roster: vec![RosterEvent::Leave { slot: 3 }],
        ..Frame::default()
    };
    apply_frame(&mut sim, &cfg, &leave).unwrap();
    sim.step();
    let state = sim.world.resource::<ActionState>();
    assert_eq!(state.value("p3.hand_r.qw"), 0.0);
    assert_eq!(state.value("p3.grip_l"), 0.0);
}

#[test]
fn a_peer_of_an_older_protocol_is_refused() {
    let net = LoopbackNet::new(2, LinkConditions::default());
    let mut ht = Endpoint::new(net.endpoint());
    let mut host = Host::new(LockstepConfig::default(), ht.local(), 0, &[]);
    let mut old = Endpoint::new(net.endpoint());
    // A hello as builds before streams wrote it: kind, join, build tag, content, no version.
    let mut hello = Writer::with(3);
    hello.u8(0).bytes(b"").bytes(b"");
    old.send(ht.local(), Delivery::Reliable, 1, &hello.buf).unwrap();
    let mut refused = None;
    for _ in 0..30 {
        net.advance(16_667);
        let now = net.now();
        host.poll(&mut ht, now);
        let _ = host.next_frame();
        host.flush(&mut ht);
        old.poll(now);
        while let Some(e) = host.event() {
            if let SessionEvent::Refused { reason, .. } = e {
                refused = Some(reason);
            }
        }
    }
    assert_eq!(refused.as_deref(), Some(OTHER_VERSION));
    assert_eq!(host.slots().len(), 1, "only the host");
}

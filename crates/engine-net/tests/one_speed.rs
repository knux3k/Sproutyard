//! One speed for everyone, slow machines and going back together (decision 0819).

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::actions::ActionState;
use engine_core::builtin::SimClock;
use engine_core::module::{Module, Stage};
use engine_core::time::TimeControl;
use engine_core::{Registry, Sim};
use engine_input::InputModule;
use engine_net::lockstep::TOO_FAR_BEHIND;
use engine_net::{
    Client, Endpoint, Host, LinkConditions, LockstepConfig, LoopbackNet, NetModule, SessionEvent,
    SessionRecording, SimulateOptions, Transport, apply_frame, simulate,
};
use std::path::PathBuf;
use std::sync::Arc;

/// The ticks at which the game's speed changed, part of the state hash.
#[derive(Resource, Reflect, Debug, Clone, Default, PartialEq)]
struct SpeedChanges {
    ticks: Vec<u64>,
}

/// A game whose players change its speed: fast forward at the first jump after tick 100,
/// stopped from tick 900, half speed from tick 1,000.
struct SpeedGame;

fn change_speed(
    clock: Res<SimClock>,
    actions: Option<Res<ActionState>>,
    mut time: ResMut<TimeControl>,
    mut changes: ResMut<SpeedChanges>,
) {
    let jump = actions.is_some_and(|a| a.values.iter().any(|(k, v)| k.ends_with(".jump") && *v > 0.0));
    let (scale, paused) = match clock.tick {
        0..=100 => (1.0, false),
        101..900 if jump => (8.0, false),
        101..900 => (time.scale, false),
        900..1000 => (8.0, true),
        _ => (0.5, false),
    };
    if time.scale != scale || time.paused != paused {
        time.scale = scale;
        time.paused = paused;
        changes.ticks.push(clock.tick);
    }
}

impl Module for SpeedGame {
    fn name(&self) -> &'static str {
        "speed_game"
    }
    fn register(&self, r: &mut Registry) {
        r.register_resource::<SpeedChanges>();
    }
    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.init_resource::<SpeedChanges>();
        world.init_resource::<TimeControl>();
        Ok(())
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        // In the last stage, which a paused tick runs too.
        schedule.add_systems(change_speed.in_set(Stage::End));
    }
}

fn load(seed: u64, extra: Option<Box<dyn Module>>) -> Result<Sim, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("drift.scene.json")).map_err(|e| e.to_string())?;
    let mut modules: Vec<Box<dyn Module>> = vec![Box::new(InputModule), Box::new(NetModule)];
    modules.extend(extra);
    Sim::with_modules(&text, Some("drift.scene.json"), seed, Arc::new(modules), root)
        .map_err(|e| e.to_string())
}

fn make(seed: u64) -> Result<Sim, String> {
    load(seed, None)
}

fn bad_link() -> LinkConditions {
    LinkConditions {
        latency_ms: 80.0,
        jitter_ms: 20.0,
        loss: 0.05,
        duplicate: 0.01,
    }
}

#[test]
fn fast_forward_and_pause_keep_every_peer_in_step() {
    let opts = SimulateOptions {
        players: 4,
        ticks: 1_200,
        seed: 3,
        link: bad_link(),
        hash_interval: 1, // the speed and the tick it changed at are in every hash
        late_join_at: Some(500),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &|seed| load(seed, Some(Box::new(SpeedGame)))).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert!(r.hash_checks > 4_000, "{}", r.hash_checks);
    // 1,200 ticks: about 100 at speed 1, 900 at 8 and 200 at a half, so 1.7 + 1.9 + 6.7 s.
    assert!((9.0..13.5).contains(&r.seconds), "{} s", r.seconds);
    // Eight times as many frames on their way is not a slow machine.
    assert!(
        r.behind.iter().all(|(s, _)| *s == 4),
        "only the joiner: {:?}",
        r.behind
    );
    assert!(r.lost.is_empty());
}

#[test]
fn a_slow_machine_is_reported_then_let_go_and_the_others_play_on() {
    let opts = SimulateOptions {
        players: 4,
        ticks: 1_200,
        seed: 9,
        link: bad_link(),
        slow_slot: Some(2),
        slow_speed: 0.5,
        max_lag_ticks: 300,
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert_eq!(r.behind.len(), 1, "{:?}", r.behind);
    let (slot, at) = r.behind[0];
    assert_eq!(slot, 2);
    assert!(at <= 120, "reported within two seconds, was tick {at}");
    assert_eq!(r.lost.len(), 1);
    let (slot, at) = r.lost[0];
    assert_eq!(slot, 2);
    assert!((600..700).contains(&at), "half a tick a tick, 300 at most: {at}");
    assert_eq!(r.peers.iter().filter(|p| p.final_hash.is_some()).count(), 2);
}

#[test]
fn a_session_goes_back_together_and_every_recording_runs_again() {
    let opts = SimulateOptions {
        players: 4,
        ticks: 900,
        seed: 5,
        link: bad_link(),
        hash_interval: 20,
        input_change: 0.2,
        streams: true,
        watchers: 1,
        // Players come and go between the two ticks: the state gone back to has another roster.
        late_join_at: Some(300),
        drop_slot: Some(1),
        drop_at: Some(250),
        go_back_at: Some(600),
        go_back_to: 200,
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert_eq!(r.recordings_equal, Some(true));
    assert_eq!(r.lost.len(), 1, "{:?}", r.lost);
    // 900 ticks and 400 of them twice.
    assert!(r.seconds > 21.0, "{}", r.seconds);
    assert_eq!(simulate(&opts, &make).unwrap(), r, "same run, byte for byte");
}

#[test]
fn a_few_ticks_back_while_old_frames_are_still_on_their_way() {
    for seed in 0..12 {
        let opts = SimulateOptions {
            players: 3,
            ticks: 260,
            seed,
            link: LinkConditions {
                latency_ms: 100.0,
                jitter_ms: 80.0,
                loss: 0.1,
                duplicate: 0.1,
            },
            hash_interval: 1,
            input_change: 0.3,
            go_back_at: Some(120),
            go_back_to: 117,
            ..SimulateOptions::default()
        };
        let r = simulate(&opts, &make).unwrap();
        assert!(r.all_equal, "seed {seed}: {r:#?}");
        assert_eq!(r.recordings_equal, Some(true), "seed {seed}");
    }
}

#[test]
fn ten_minutes_back() {
    let opts = SimulateOptions {
        players: 2,
        ticks: 36_600,
        seed: 7,
        hash_interval: 600,
        go_back_at: Some(36_300),
        go_back_to: 300,
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    // Each recording restores the state of tick 300 and runs on from it: a straight run.
    assert_eq!(r.recordings_equal, Some(true));
}

fn config() -> LockstepConfig {
    LockstepConfig {
        actions: vec!["jump".into()],
        hash_interval: 0,
        max_lag_ticks: 200,
        ..LockstepConfig::default()
    }
}

/// A host and one client over a clean 20 ms link, without sims.
struct Pair {
    net: LoopbackNet,
    ht: Endpoint<engine_net::LoopbackSocket>,
    ct: Endpoint<engine_net::LoopbackSocket>,
    host: Host,
    client: Client,
    seen: Vec<(&'static str, SessionEvent)>,
}

impl Pair {
    fn new() -> Self {
        let net = LoopbackNet::new(
            1,
            LinkConditions {
                latency_ms: 20.0,
                ..LinkConditions::default()
            },
        );
        let (ht, ct) = (Endpoint::new(net.endpoint()), Endpoint::new(net.endpoint()));
        let host = Host::new(config(), ht.local(), 0, &[ct.local()]);
        let client = Client::new(config(), ht.local());
        Self {
            net,
            ht,
            ct,
            host,
            client,
            seen: Vec::new(),
        }
    }

    /// `steps` ticks of the host; the client runs what is due when `plays`.
    fn run(&mut self, steps: u64, plays: bool) {
        for _ in 0..steps {
            self.net.advance(16_667);
            let now = self.net.now();
            self.host.poll(&mut self.ht, now);
            self.host.next_frame();
            self.host.flush(&mut self.ht);
            self.client.poll(&mut self.ct, now);
            for _ in 0..if plays { self.client.frames_due() } else { 0 } {
                self.client.next_frame();
                self.client.note_tick(3_000);
            }
            self.client.flush(&mut self.ct);
            while let Some(e) = self.host.event() {
                self.seen.push(("host", e));
            }
            while let Some(e) = self.client.event() {
                self.seen.push(("client", e));
            }
        }
    }
}

#[test]
fn a_hitch_is_reported_on_both_sides_and_so_is_its_end() {
    let mut p = Pair::new();
    p.run(60, true);
    let lag = p.host.lag(1).unwrap();
    assert!(lag.ticks <= 6 && !lag.behind, "{lag:?}");
    assert_eq!(lag.tick_us, 3_000);
    assert_eq!(p.host.lag(0), None, "the host itself");
    p.seen.clear();
    p.run(100, false);
    let lag = p.host.lag(1).unwrap();
    assert!(lag.ticks >= 100 && lag.behind, "{lag:?}");
    p.run(60, true);
    assert!(!p.host.lag(1).unwrap().behind);
    let say = |who: &str| -> Vec<String> {
        p.seen
            .iter()
            .filter(|(w, _)| *w == who)
            .map(|(_, e)| match e {
                SessionEvent::Behind { slot, ticks } => {
                    assert!((45..=60).contains(ticks), "{ticks}");
                    format!("behind {slot}")
                }
                SessionEvent::Caught { slot } => format!("caught {slot}"),
                e => format!("{e:?}"),
            })
            .collect()
    };
    assert_eq!(say("host"), ["behind 1", "caught 1"]);
    assert_eq!(say("client"), ["behind 1", "caught 1"]);
}

#[test]
fn a_player_let_go_is_told_why() {
    let mut p = Pair::new();
    p.run(60, true);
    p.seen.clear();
    p.run(260, false);
    assert!(
        p.seen
            .iter()
            .any(|(w, e)| *w == "host" && matches!(e, SessionEvent::PeerLost { slot: 1, .. }))
    );
    assert!(
        p.seen.iter().any(|(w, e)| *w == "client"
            && matches!(e, SessionEvent::Refused { reason, .. } if reason == TOO_FAR_BEHIND)),
        "{:?}",
        p.seen
    );
}

#[test]
fn a_recording_stops_at_its_limit_and_says_so() {
    let mut sim = make(1).unwrap();
    let cfg = config();
    let mut host = Host::new(cfg.clone(), engine_net::PeerId(1), 0, &[]);
    let mut r = SessionRecording::new(1 << 20);
    assert!(!r.frame(&host.next_frame()), "nothing to lead on from");
    let mut host2 = Host::new(cfg.clone(), engine_net::PeerId(1), 0, &[]);
    r.start(&mut sim);
    let start = r.size();
    let mut small = SessionRecording::new(start + 100);
    small.start(&mut sim);
    for _ in 0..50 {
        let f = host2.next_frame();
        apply_frame(&mut sim, &cfg, &f).unwrap();
        assert!(r.frame(&f));
        small.frame(&f);
        sim.step();
    }
    assert!(small.is_full() && small.size() <= start + 100);
    assert_eq!(r.ticks(), Some((0, 50)));
    let mut again = make(1).unwrap();
    r.replay(&mut again, &cfg).unwrap();
    assert_eq!(again.state_hash(), sim.state_hash());
}

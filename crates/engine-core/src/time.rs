//! Time control (decision 0340): pause, slow motion and fast forward.
//!
//! [`TimeControl`] is an opt-in resource. Without it nothing here writes anything, so a scene
//! computes exactly what it did before this module existed.
//!
//! - `scale` never changes `FixedStep.dt`. It is how many ticks run per real second: the
//!   window loop and the XR loop multiply elapsed real time by it ([`accumulate`]). A headless
//!   `--ticks N` run still runs N ticks.
//! - While `paused`: `Stage::Input` runs, `Stage::Logic`, `Stage::Physics` and
//!   `Stage::Effects` do not, and in `Stage::Script` only entities with [`WhilePaused`] get a
//!   turn. The tick counter still advances; the engine adds 1 to `paused_ticks` per paused
//!   tick, so game time ([`game_tick`]) stands still.
//! - Whether a tick is paused is decided once, at its start ([`TickPause`]): a script that
//!   pauses at tick T lets the rest of T run, and pausing takes hold from T + 1. Resuming works
//!   the same way. So every tick is wholly paused or wholly running, and a run that pauses and
//!   resumes agrees with one that never paused after the same number of game ticks.

use crate::builtin::SimClock;
use crate::module::Stage;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// Slowest and fastest `scale`.
pub const SCALE_MIN: f32 = 0.05;
pub const SCALE_MAX: f32 = 8.0;

/// Pause, slow motion and fast forward for the whole game (decision 0340). Opt-in: add it to
/// the scene (`{"paused": false, "scale": 1.0, "paused_ticks": 0}`), then scripts pause with
/// `engine.setResource("TimeControl", {...engine.resource("TimeControl"), paused: true})`.
///
/// - `paused`: logic, physics and effects stop from the next tick; only scripts on
///   [`WhilePaused`] entities (a pause menu) run.
/// - `scale`: ticks per real second relative to normal (0.5 is half speed), 0.05 to 8.
///   Changes how often the window loop steps, never `dt`.
/// - `paused_ticks`: written by the engine (one per paused tick). Game time is
///   `tick - paused_ticks`; keep it as read when writing the resource.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct TimeControl {
    pub paused: bool,
    pub scale: f32,
    pub paused_ticks: u64,
}

impl Default for TimeControl {
    fn default() -> Self {
        Self {
            paused: false,
            scale: 1.0,
            paused_ticks: 0,
        }
    }
}

/// Put on an entity whose script keeps running while the game is paused (a pause menu). Its
/// `engine.tick` and timers count every tick (the tick counter), not game time. Animation and
/// particles on it stay frozen with the rest of the game.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct WhilePaused;

/// Derived at the start of every tick from [`TimeControl`]; never saved or hashed. Present
/// only once a world has had a `TimeControl`.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TickPause {
    /// This tick is paused.
    pub paused: bool,
    /// The last tick that ran unpaused, for readers that need "the previous game tick"
    /// (contacts reach scripts one game tick late). A runtime record like the event log.
    pub last_run: Option<u64>,
}

/// The value rule for `TimeControl` (see [`crate::registry::CheckFn`]): a scale that is not a
/// finite number is refused; others are clamped to [`SCALE_MIN`]..=[`SCALE_MAX`].
pub fn check(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(tc) = value.downcast_mut::<TimeControl>() else {
        return Err("a value of another type was given for `TimeControl`".to_string());
    };
    if !tc.scale.is_finite() {
        return Err(format!(
            "`scale` must be a number from {SCALE_MIN} to {SCALE_MAX}, got {}",
            tc.scale
        ));
    }
    tc.scale = tc.scale.clamp(SCALE_MIN, SCALE_MAX);
    Ok(())
}

/// Game time: ticks that ran unpaused. Equal to the tick counter without [`TimeControl`].
pub fn game_tick(world: &World) -> u64 {
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let paused = world.get_resource::<TimeControl>().map_or(0, |t| t.paused_ticks);
    tick.saturating_sub(paused)
}

/// The clock a script on `e` reads: the tick counter on a [`WhilePaused`] entity, game time
/// on any other.
pub fn script_tick(world: &World, e: Option<Entity>) -> u64 {
    match e {
        Some(e) if world.get::<WhilePaused>(e).is_some() => {
            world.get_resource::<SimClock>().map_or(0, |c| c.tick)
        }
        _ => game_tick(world),
    }
}

/// True when the current tick is paused (decided at the tick's start).
pub fn paused_now(world: &World) -> bool {
    world.get_resource::<TickPause>().is_some_and(|p| p.paused)
}

/// Run condition of `Stage::Logic`, `Stage::Physics` and `Stage::Effects`.
fn running(pause: Option<Res<TickPause>>) -> bool {
    pause.is_none_or(|p| !p.paused)
}

/// Ticks per real second relative to normal: `TimeControl.scale` clamped, 1 without it.
pub fn speed(world: &World) -> f64 {
    match world.get_resource::<TimeControl>() {
        Some(t) if t.scale.is_finite() => f64::from(t.scale.clamp(SCALE_MIN, SCALE_MAX)),
        _ => 1.0,
    }
}

/// A real-time loop's step: adds `elapsed` real seconds, times [`speed`], to `accumulator`
/// (seconds of simulation owed), capped at 8 ticks so a stall never makes a burst. The
/// window loop and the XR loop both use it; they then run one tick per `dt` owed.
pub fn accumulate(accumulator: f64, elapsed: f64, dt: f64, world: &World) -> f64 {
    (accumulator + elapsed * speed(world)).min(dt * 8.0)
}

/// Adds the time systems: the tick-start latch, the stage conditions and the paused-tick count
/// (before the clock advances).
pub(crate) fn add_systems(schedule: &mut Schedule) {
    schedule.add_systems(latch.before(Stage::Input));
    // One condition per stage, each read when its stage is reached; `TickPause` only changes
    // at the tick's start, so all three agree.
    schedule.configure_sets(Stage::Logic.run_if(running));
    schedule.configure_sets(Stage::Physics.run_if(running));
    schedule.configure_sets(Stage::Effects.run_if(running));
}

/// Decides whether this tick is paused. Writes nothing in a world that never had a
/// `TimeControl`. Exclusive, so the stage conditions see the result without a command flush.
fn latch(world: &mut World) {
    let control = world.get_resource::<TimeControl>().map(|c| c.paused);
    let paused = control.unwrap_or(false);
    match world.get_resource_mut::<TickPause>() {
        Some(mut p) => {
            if p.paused != paused {
                p.paused = paused;
            }
        }
        None if control.is_some() => world.insert_resource(TickPause {
            paused,
            last_run: None,
        }),
        None => {}
    }
}

/// End of tick, before the clock advances: a paused tick adds 1 to `paused_ticks`; a running
/// one is remembered as the last that ran.
pub(crate) fn count(
    clock: Res<SimClock>,
    pause: Option<ResMut<TickPause>>,
    control: Option<ResMut<TimeControl>>,
) {
    let Some(mut pause) = pause else {
        return;
    };
    if pause.paused {
        if let Some(mut c) = control {
            c.paused_ticks += 1;
        }
    } else {
        pause.last_run = Some(clock.tick);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Sim;
    use serde_json::json;

    fn scene(time: Option<serde_json::Value>) -> String {
        let mut resources = serde_json::Map::new();
        if let Some(t) = time {
            resources.insert("TimeControl".into(), t);
        }
        json!({
            "format": "marionette.scene",
            "version": 1,
            "resources": resources,
            "entities": [
                { "id": 1, "components": {
                    "Position": { "x": 0.0, "y": 0.0, "z": 0.0 },
                    "Velocity": { "x": 1.0, "y": 0.0, "z": 0.0 } } }
            ]
        })
        .to_string()
    }

    fn x(sim: &mut Sim) -> f32 {
        let mut q = sim.world.query::<&crate::builtin::Position>();
        q.iter(&sim.world).next().unwrap().x
    }

    #[test]
    fn a_paused_game_stands_still_and_counts_paused_ticks() {
        let t = json!({ "paused": true, "scale": 1.0, "paused_ticks": 0 });
        let mut sim = Sim::from_text(&scene(Some(t)), None, crate::default_registry(), 1).unwrap();
        sim.run(100);
        assert_eq!(x(&mut sim), 0.0);
        assert_eq!(sim.tick(), 100);
        assert_eq!(sim.world.resource::<TimeControl>().paused_ticks, 100);
        assert_eq!(game_tick(&sim.world), 0);
        // Resuming: the next tick runs.
        sim.world.resource_mut::<TimeControl>().paused = false;
        sim.run(60);
        assert_eq!(game_tick(&sim.world), 60);
        let mut plain = Sim::from_text(&scene(None), None, crate::default_registry(), 1).unwrap();
        plain.run(60);
        assert_eq!(x(&mut sim), x(&mut plain));
    }

    #[test]
    fn without_time_control_nothing_is_written() {
        let mut sim = Sim::from_text(&scene(None), None, crate::default_registry(), 1).unwrap();
        sim.run(3);
        assert!(sim.world.get_resource::<TickPause>().is_none());
        assert_eq!(game_tick(&sim.world), 3);
        assert_eq!(speed(&sim.world), 1.0);
    }

    #[test]
    fn scale_is_checked_and_clamped() {
        let r = crate::default_registry();
        let entry = r.get("TimeControl").unwrap();
        let v = r
            .from_json(
                entry,
                &json!({ "paused": false, "scale": 20.0, "paused_ticks": 0 }),
            )
            .unwrap();
        assert_eq!(v.downcast_ref::<TimeControl>().unwrap().scale, SCALE_MAX);
        let v = r
            .from_json(
                entry,
                &json!({ "paused": false, "scale": 0.0, "paused_ticks": 0 }),
            )
            .unwrap();
        assert_eq!(v.downcast_ref::<TimeControl>().unwrap().scale, SCALE_MIN);
    }

    /// The window loop's step: supplied frame times at scale 0.5 for 2 s run half the ticks.
    #[test]
    fn half_scale_runs_half_the_ticks_in_a_real_time_loop() {
        let ticks_in = |scale: f32| {
            let t = json!({ "paused": false, "scale": scale, "paused_ticks": 0 });
            let sim = Sim::from_text(&scene(Some(t)), None, crate::default_registry(), 1).unwrap();
            let dt = f64::from(crate::builtin::DEFAULT_DT);
            let (mut acc, mut ran) = (0.0, 0);
            // 2 s of 144 Hz frames.
            for _ in 0..288 {
                acc = accumulate(acc, 1.0 / 144.0, dt, &sim.world);
                while acc >= dt {
                    acc -= dt;
                    ran += 1;
                }
            }
            ran
        };
        let full = ticks_in(1.0);
        let half = ticks_in(0.5);
        assert!((119..=120).contains(&full), "{full}");
        assert!((59..=60).contains(&half), "{half}");
    }
}

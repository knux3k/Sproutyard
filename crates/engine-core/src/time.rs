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
//! - Live entities (decision 0357): in a paused tick the [`LivePass`] sets run after
//!   `Stage::Effects`. Modules put a second copy of their systems there that touches only
//!   [`WhilePaused`] entities ([`LiveOnly`]): animation, panels, hands and tracking keep going,
//!   and objects a live hand holds are moved by their `Transform` (forces wait for the world).
//! - Fast forward (decision 0357): [`TimeLimits`] lets `scale` reach 64. A real-time loop runs
//!   the ticks owed until its share of the frame is spent ([`FrameShare`]) and reports the
//!   speed it reached ([`TimeSpeed`]). Results per tick never depend on either.

use crate::builtin::SimClock;
use crate::module::Stage;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// Slowest `scale`, and the fastest without [`TimeLimits`].
pub const SCALE_MIN: f32 = 0.05;
pub const SCALE_MAX: f32 = 8.0;
/// Fastest `scale` that [`TimeLimits`] allows (decision 0357).
pub const SCALE_LIMIT: f32 = 64.0;

/// Pause, slow motion and fast forward for the whole game (decision 0340). Opt-in: add it to
/// the scene (`{"paused": false, "scale": 1.0, "paused_ticks": 0}`), then scripts pause with
/// `engine.setResource("TimeControl", {...engine.resource("TimeControl"), paused: true})`.
///
/// - `paused`: logic, physics and effects stop from the next tick; only scripts on
///   [`WhilePaused`] entities (a pause menu) run.
/// - `scale`: ticks per real second relative to normal (0.5 is half speed), 0.05 to 8, or
///   to [`TimeLimits::max_scale`] (at most 64) with that resource. Changes how often the
///   window loop steps, never `dt`.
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

/// Put on an entity that stays alive while the game is paused (a pause menu, a player's
/// hands). Its script runs, and its `engine.tick` and timers count every tick (the tick
/// counter), not game time. Its animation, particles, world panel, `Hand` and headset tracking
/// keep going too (decision 0357). What it holds moves with it; forces it gives (a throw)
/// wait until the world runs again.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct WhilePaused;

/// How fast fast forward may go (decision 0357). Opt-in: without it `TimeControl.scale` stops
/// at [`SCALE_MAX`] (8). `max_scale` is 1 to [`SCALE_LIMIT`] (64). A machine that cannot run
/// that many ticks in real time runs as many as fit its share of each frame and reports the
/// speed it reached (`time_info`); the ticks themselves are the same either way.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct TimeLimits {
    pub max_scale: f32,
}

impl Default for TimeLimits {
    fn default() -> Self {
        Self {
            max_scale: SCALE_LIMIT,
        }
    }
}

/// The speed a real-time loop reached (decision 0357), written by the window, editor and
/// headset loops about twice a second. A runtime record: never saved, hashed or read by a
/// tick, because it differs between machines. Absent where ticks are stepped whole (headless
/// runs, live sessions, lockstep frames). For showing on screen only: a system that changes
/// the world must not read it, or machines would drift apart.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct TimeSpeed {
    /// Simulated seconds per real second over the last window (1 is normal speed).
    pub reached: f64,
}

/// The systems that run in a paused tick for [`WhilePaused`] entities (decision 0357), after
/// `Stage::Effects` and before `Stage::End`, in this order. They run only in paused ticks; the
/// same systems in their stages run in the others. Read [`LiveOnly`] in them.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LivePass {
    /// Tracking, hands, grabbing and carrying.
    Move,
    /// Bodies moved by live entities are placed where they are now, without a step.
    Bodies,
    /// Children placed, animation posed, panels turned.
    Effects,
}

/// Whether a system is running for live entities only (a paused tick). Read once per run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveOnly(pub bool);

impl LiveOnly {
    pub fn of(world: &World) -> Self {
        Self(paused_now(world))
    }

    /// True when this run must leave `e` alone: a paused tick and `e` is not [`WhilePaused`].
    pub fn skips(self, world: &World, e: Entity) -> bool {
        self.0 && world.get::<WhilePaused>(e).is_none()
    }
}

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
/// finite number is refused; others are clamped to [`SCALE_MIN`]..=[`SCALE_LIMIT`]. The
/// speed used is clamped again to the world's limit ([`speed`]): 8 without [`TimeLimits`].
pub fn check(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(tc) = value.downcast_mut::<TimeControl>() else {
        return Err("a value of another type was given for `TimeControl`".to_string());
    };
    if !tc.scale.is_finite() {
        return Err(format!(
            "`scale` must be a number from {SCALE_MIN} to {SCALE_LIMIT}, got {}",
            tc.scale
        ));
    }
    tc.scale = tc.scale.clamp(SCALE_MIN, SCALE_LIMIT);
    Ok(())
}

/// The value rule for `TimeLimits`: `max_scale` must be a number; it is clamped to
/// 1..=[`SCALE_LIMIT`].
pub fn check_limits(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(l) = value.downcast_mut::<TimeLimits>() else {
        return Err("a value of another type was given for `TimeLimits`".to_string());
    };
    if !l.max_scale.is_finite() {
        return Err(format!(
            "`max_scale` must be a number from 1 to {SCALE_LIMIT}, got {}",
            l.max_scale
        ));
    }
    l.max_scale = l.max_scale.clamp(1.0, SCALE_LIMIT);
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

/// Run condition of the [`LivePass`] sets: only in a paused tick.
fn paused_tick(pause: Option<Res<TickPause>>) -> bool {
    pause.is_some_and(|p| p.paused)
}

/// The fastest `scale` this world allows: [`TimeLimits::max_scale`], else [`SCALE_MAX`].
pub fn max_scale(world: &World) -> f32 {
    world
        .get_resource::<TimeLimits>()
        .filter(|l| l.max_scale.is_finite())
        .map_or(SCALE_MAX, |l| l.max_scale.clamp(1.0, SCALE_LIMIT))
}

/// Ticks per real second relative to normal (the speed asked): `TimeControl.scale` clamped to
/// [`max_scale`], 1 without it.
pub fn speed(world: &World) -> f64 {
    match world.get_resource::<TimeControl>() {
        Some(t) if t.scale.is_finite() => f64::from(t.scale.clamp(SCALE_MIN, max_scale(world))),
        _ => 1.0,
    }
}

/// A real-time loop's step: adds `elapsed` real seconds, times [`speed`], to `accumulator`
/// (seconds of simulation owed), capped at 8 frames' worth of ticks at that speed (8 ticks at
/// speed 1 or below) so a stall never makes a burst. The window, editor and XR loops use it;
/// they then run one tick per `dt` owed, within their [`FrameShare`].
pub fn accumulate(accumulator: f64, elapsed: f64, dt: f64, world: &World) -> f64 {
    let speed = speed(world);
    (accumulator + elapsed * speed).min(dt * 8.0 * speed.max(1.0))
}

/// Ticks one frame of a real-time loop may run before it stops (decision 0357): every tick
/// owed at speed 1 or below (as before), and while fast forward is asked only those that fit
/// the frame's share of real time. The loop keeps one per window (on its stack, never in the
/// world) and writes the speed reached to [`TimeSpeed`].
#[derive(Debug, Clone)]
pub struct FrameShare {
    /// Real seconds of each frame that ticks may use while fast forward is asked.
    pub share: f64,
    /// Real seconds measured in the current window, and simulated seconds run in it.
    real: f64,
    simulated: f64,
}

/// A frame's share on a screen (8 ms) and in a headset (4 ms).
pub const SHARE_SCREEN: f64 = 0.008;
pub const SHARE_HEADSET: f64 = 0.004;
/// The speed reached is measured over windows of this many real seconds.
const SPEED_WINDOW: f64 = 0.5;

impl FrameShare {
    pub fn new(share: f64) -> Self {
        Self {
            share,
            real: 0.0,
            simulated: 0.0,
        }
    }

    /// True when a frame that has spent `spent` real seconds on ticks may not run another.
    /// Never at speed 1 or below, so a normal game runs every tick it owes.
    pub fn spent(&self, spent: f64, world: &World) -> bool {
        speed(world) > 1.0 && spent >= self.share
    }

    /// Records a frame: `real` seconds passed since the last, `ticks` ran of `dt` each. Every
    /// `SPEED_WINDOW` writes [`TimeSpeed`] (simulated seconds per real second).
    pub fn note(&mut self, world: &mut World, real: f64, ticks: u32, dt: f64) {
        self.real += real.max(0.0);
        self.simulated += f64::from(ticks) * dt;
        if self.real >= SPEED_WINDOW {
            let reached = self.simulated / self.real;
            world.insert_resource(TimeSpeed { reached });
            self.real = 0.0;
            self.simulated = 0.0;
        }
    }
}

/// The time a game sees (decision 0357): the `time_info` operation's answer and, without the
/// reached speed, the script value `engine.timeInfo()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeInfo {
    /// The tick counter.
    pub tick: u64,
    /// Ticks that ran unpaused ([`game_tick`]).
    pub game_tick: u64,
    /// Game time in seconds (`game_tick * dt`).
    pub game_seconds: f64,
    pub paused: bool,
    /// The speed asked: `TimeControl.scale` within the world's limit.
    pub asked: f64,
    /// The fastest speed allowed ([`max_scale`]).
    pub max_scale: f32,
    /// The speed a real-time loop reached ([`TimeSpeed`]); `None` where ticks are stepped
    /// whole. Never given to a script: it differs between machines.
    pub reached: Option<f64>,
}

/// What [`TimeInfo`] says of `world` now.
pub fn info(world: &World) -> TimeInfo {
    let dt = world
        .get_resource::<crate::builtin::FixedStep>()
        .map_or(crate::builtin::DEFAULT_DT, |s| s.dt);
    let game = game_tick(world);
    TimeInfo {
        tick: world.get_resource::<SimClock>().map_or(0, |c| c.tick),
        game_tick: game,
        game_seconds: game as f64 * f64::from(dt),
        paused: world.get_resource::<TimeControl>().is_some_and(|t| t.paused),
        asked: speed(world),
        max_scale: max_scale(world),
        reached: world.get_resource::<TimeSpeed>().map(|s| s.reached),
    }
}

/// Adds the time systems: the tick-start latch, the stage conditions and the paused-tick count
/// (before the clock advances).
pub(crate) fn add_systems(schedule: &mut Schedule) {
    // After the `Off` update of the tick's start, as it always ran (decision 0889).
    schedule.add_systems(
        latch
            .after(crate::active::OffUpdate::TickStart)
            .before(Stage::Input),
    );
    // One condition per stage, each read when its stage is reached; `TickPause` only changes
    // at the tick's start, so all three agree.
    schedule.configure_sets(Stage::Logic.run_if(running));
    schedule.configure_sets(Stage::Physics.run_if(running));
    schedule.configure_sets(Stage::Effects.run_if(running));
    // The live pass (decision 0357): after the stages it stands in for, before the count.
    schedule.configure_sets(
        (LivePass::Move, LivePass::Bodies, LivePass::Effects)
            .chain()
            .after(Stage::Effects)
            .before(Stage::End),
    );
    schedule.configure_sets(LivePass::Move.run_if(paused_tick));
    schedule.configure_sets(LivePass::Bodies.run_if(paused_tick));
    schedule.configure_sets(LivePass::Effects.run_if(paused_tick));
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
                &json!({ "paused": false, "scale": 200.0, "paused_ticks": 0 }),
            )
            .unwrap();
        assert_eq!(v.downcast_ref::<TimeControl>().unwrap().scale, SCALE_LIMIT);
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

    /// Decision 0357: `TimeLimits` raises the cap from 8 to its `max_scale`; a frame's share
    /// stops fast forward only; the speed reached is written per window.
    #[test]
    fn limits_raise_the_cap_and_the_share_stops_only_fast_forward() {
        let t = json!({ "paused": false, "scale": 64.0, "paused_ticks": 0 });
        let mut sim = Sim::from_text(&scene(Some(t)), None, crate::default_registry(), 1).unwrap();
        assert_eq!(speed(&sim.world), 8.0);
        sim.world.insert_resource(TimeLimits { max_scale: 64.0 });
        assert_eq!(speed(&sim.world), 64.0);
        let share = FrameShare::new(SHARE_SCREEN);
        assert!(share.spent(0.009, &sim.world));
        assert!(!share.spent(0.007, &sim.world));
        // At speed 1 a frame always runs what it owes.
        sim.world.resource_mut::<TimeControl>().scale = 1.0;
        assert!(!share.spent(1.0, &sim.world));
        let mut share = share;
        share.note(&mut sim.world, 0.25, 15, 1.0 / 60.0);
        assert!(sim.world.get_resource::<TimeSpeed>().is_none());
        share.note(&mut sim.world, 0.25, 15, 1.0 / 60.0);
        let reached = sim.world.resource::<TimeSpeed>().reached;
        assert!((reached - 1.0).abs() < 1e-9, "{reached}");
        assert_eq!(info(&sim.world).reached, Some(reached));
        // The accumulator's cap grows with the speed: 8 frames' worth.
        sim.world.resource_mut::<TimeControl>().scale = 64.0;
        let dt = 1.0 / 60.0;
        assert!((accumulate(0.0, 10.0, dt, &sim.world) - dt * 8.0 * 64.0).abs() < 1e-9);
    }

    #[test]
    fn time_limits_are_checked() {
        let r = crate::default_registry();
        let entry = r.get("TimeLimits").unwrap();
        let v = r.from_json(entry, &json!({ "max_scale": 500.0 })).unwrap();
        assert_eq!(v.downcast_ref::<TimeLimits>().unwrap().max_scale, SCALE_LIMIT);
        let v = r.from_json(entry, &json!({ "max_scale": 0.1 })).unwrap();
        assert_eq!(v.downcast_ref::<TimeLimits>().unwrap().max_scale, 1.0);
    }
}

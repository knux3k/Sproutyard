//! When a session's host makes its next tick (decision 0819).
//!
//! The host's clock is the session's clock: clients run the frames that arrive. So the host
//! alone follows `TimeControl` (decisions 0340 and 0357), the way the window's loop does, and
//! nothing about speed travels: the world every peer runs already says it. A paused world
//! still ticks at the speed asked, and its ticks are paused ones on every peer.
//!
//! [`HostPace`] owns two numbers and reads no clock: the caller passes `now` in microseconds.

use crate::transport::Micros;
use bevy_ecs::world::World;
use engine_core::builtin::DEFAULT_DT;
use engine_core::time::{self, SHARE_SCREEN};

/// Most ticks in one turn of the host's loop at speed 1 or below, when it fell behind.
pub const MAX_TURN: u32 = 64;

/// The due time of the host's next tick.
#[derive(Debug, Clone)]
pub struct HostPace {
    /// Microseconds between ticks at speed 1.
    tick_us: Micros,
    /// When the next tick is due; the fraction of a microsecond is kept, so a fast session
    /// does not drift.
    due: f64,
    /// When this turn of the loop began, and the ticks it ran.
    turn: Micros,
    ran: u32,
}

impl HostPace {
    /// The first tick is due at `now`. `tick_us` is the time between ticks at speed 1 (see
    /// [`HostPace::normal`]).
    pub fn new(tick_us: Micros, now: Micros) -> Self {
        Self {
            tick_us: tick_us.max(1),
            due: now as f64,
            turn: now,
            ran: 0,
        }
    }

    /// Microseconds between ticks at the engine's normal 60 a second.
    pub fn normal() -> Micros {
        (f64::from(DEFAULT_DT) * 1e6).round() as Micros
    }

    /// Starts a turn of the loop: call once before asking [`HostPace::due`].
    pub fn turn(&mut self, now: Micros) {
        self.turn = now;
        self.ran = 0;
    }

    /// Whether another tick is due now. `now` is read again for each tick, so a turn that has
    /// spent its share of time on a fast session ends and the network gets its turn.
    pub fn due(&mut self, now: Micros, world: &World) -> bool {
        if (now as f64) < self.due {
            return false;
        }
        let share = (SHARE_SCREEN * 1e6) as Micros;
        let spent = time::speed(world) > 1.0 && self.ran > 0 && now.saturating_sub(self.turn) >= share;
        if spent || self.ran >= MAX_TURN {
            // A machine that cannot keep up runs slower than asked; it never bursts later.
            self.due = now as f64;
            return false;
        }
        true
    }

    /// A tick ran: the next is due one tick later at the speed `world` asks now.
    pub fn stepped(&mut self, world: &World) {
        self.due += self.tick_us as f64 / time::speed(world);
        self.ran += 1;
    }

    /// Nothing can run now (no frame has come, a world is being built): the time that passes
    /// is not owed later.
    pub fn hold(&mut self, now: Micros) {
        self.due = self.due.max(now as f64);
    }

    /// Whether this turn ended because the machine could not keep up at the tick limit.
    pub fn cut_short(&self) -> bool {
        self.ran >= MAX_TURN
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::time::TimeControl;

    fn world(scale: f32) -> World {
        let mut w = World::new();
        w.insert_resource(TimeControl {
            scale,
            ..TimeControl::default()
        });
        w
    }

    /// Ticks run over `seconds`, in turns 1 ms apart, when a tick costs `cost` microseconds.
    fn run(pace: &mut HostPace, w: &World, seconds: u64, cost: Micros) -> u64 {
        let (mut now, mut ticks) = (0, 0);
        while now < seconds * 1_000_000 {
            pace.turn(now);
            while pace.due(now, w) {
                now += cost;
                pace.stepped(w);
                ticks += 1;
            }
            now += 1_000;
        }
        ticks
    }

    #[test]
    fn follows_the_speed_asked() {
        for (scale, ticks) in [(0.5, 300), (1.0, 600), (8.0, 4800)] {
            let w = world(scale);
            let n = run(&mut HostPace::new(HostPace::normal(), 0), &w, 10, 10);
            assert!(n.abs_diff(ticks) <= 2, "at {scale}: {n} ticks, want {ticks}");
        }
    }

    #[test]
    fn a_machine_too_slow_for_the_speed_runs_slower_and_keeps_its_turns_short() {
        let w = world(8.0);
        let mut pace = HostPace::new(HostPace::normal(), 0);
        // 4 ms a tick: 250 a second at the very most, 480 asked.
        let n = run(&mut pace, &w, 10, 4_000);
        assert!((1_900..2_500).contains(&n), "{n}");
        // What it did not run is not owed: back at speed 1 it runs 60 a second at once.
        let w = world(1.0);
        let mut pace2 = HostPace { due: 0.0, ..pace };
        assert!(run(&mut pace2, &w, 10, 10).abs_diff(600) <= 2);
    }

    #[test]
    fn a_stall_is_caught_up_in_bounded_turns() {
        let w = world(1.0);
        let mut pace = HostPace::new(HostPace::normal(), 0);
        pace.turn(5_000_000);
        let mut ran = 0;
        while pace.due(5_000_000, &w) {
            pace.stepped(&w);
            ran += 1;
        }
        assert_eq!(ran, MAX_TURN);
        assert!(pace.cut_short());
    }
}

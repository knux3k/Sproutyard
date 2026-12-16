//! Touch as recorded input (decision 0591, PLT-3): fingers on a phone, tablet or touch screen
//! arrive as directly set actions, recorded and hashed like the pointer (decision 0512), so a
//! replay gives the same hash on a desktop or headless. Positions are fractions of the game
//! view, so a recording made on one screen size replays on any other.
//!
//! The host turns contacts into actions with [`Gestures`], which also recognises a tap, a
//! one-finger drag and a two-finger pinch. It counts time in ticks, not wall time, so the same
//! contacts at the same ticks give the same actions. A script reads them with
//! `engine.action("touch.tap")` and the like; nothing else is needed.
//!
//! Ownership: [`Gestures`] owns the few contacts it tracks (a fixed array, no heap) and the
//! values it last sent (a small map of `&'static str` names). The host keeps one per view.

use crate::actions::ActionState;
use std::collections::BTreeMap;

/// Fingers down on the view now (every finger, not only the tracked ones).
pub const TOUCH_COUNT: &str = "touch.count";
/// The oldest finger down: across the view (0 left, 1 right) and down it (0 top, 1 bottom).
pub const TOUCH_0_X: &str = "touch.0.x";
pub const TOUCH_0_Y: &str = "touch.0.y";
/// The second oldest finger down.
pub const TOUCH_1_X: &str = "touch.1.x";
pub const TOUCH_1_Y: &str = "touch.1.y";
/// 1 on the tick a tap ends (a short touch that barely moved, with no other finger), 0 after.
pub const TOUCH_TAP: &str = "touch.tap";
/// Where the last tap was.
pub const TOUCH_TAP_X: &str = "touch.tap.x";
pub const TOUCH_TAP_Y: &str = "touch.tap.y";
/// 1 while exactly one finger is down and has moved past the tap distance, else 0.
pub const TOUCH_DRAG: &str = "touch.drag";
/// While two or more fingers are down: the distance between the two oldest over their
/// distance when the second one landed (above 1 spreads, below 1 pinches). 0 otherwise.
pub const TOUCH_PINCH: &str = "touch.pinch";

/// Fingers whose positions are sent; more are counted only.
pub const TRACKED: usize = 2;
/// The longest touch that is still a tap, in ticks (0.3 s at 60 ticks a second).
pub const TAP_TICKS: u64 = 18;
/// How far a finger may move and still tap, as a fraction of the view's shorter side.
pub const TAP_SLOP: f32 = 0.03;

const POSITION: [[&str; 2]; TRACKED] = [[TOUCH_0_X, TOUCH_0_Y], [TOUCH_1_X, TOUCH_1_Y]];

/// Actions to set at one tick: name and value.
pub type Actions = Vec<(&'static str, f32)>;

/// The touch of this tick, read from the recorded actions.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Touch {
    pub count: u32,
    /// Positions of the two oldest fingers (meaningful for `count` of them).
    pub fingers: [[f32; 2]; TRACKED],
    /// Where a tap ended this tick.
    pub tap: Option<[f32; 2]>,
    pub drag: bool,
    /// 0 without two fingers down.
    pub pinch: f32,
}

/// The touch from the actions; nothing down where no action was ever set.
pub fn read(actions: Option<&ActionState>) -> Touch {
    let v = |name: &str| actions.and_then(|a| a.values.get(name).copied()).unwrap_or(0.0);
    let count = v(TOUCH_COUNT);
    Touch {
        count: if count.is_finite() && count >= 1.0 {
            count as u32
        } else {
            0
        },
        fingers: POSITION.map(|[x, y]| [v(x), v(y)]),
        tap: (v(TOUCH_TAP) > 0.5).then(|| [v(TOUCH_TAP_X), v(TOUCH_TAP_Y)]),
        drag: v(TOUCH_DRAG) > 0.5,
        pinch: v(TOUCH_PINCH),
    }
}

/// What a finger did, as the host's touch events say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
    /// The system took the touch away (a call, a gesture of its own): no tap.
    Cancel,
}

/// One finger the host reported, in view pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Contact {
    id: u64,
    at: [f32; 2],
    start: [f32; 2],
    start_tick: u64,
    /// Moved past [`TAP_SLOP`] since it landed.
    moved: bool,
    /// Another finger was down at some point while this one was.
    shared: bool,
}

/// Turns the host's contacts into touch actions, sending only values that changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Gestures {
    /// Fingers down, oldest first. Fixed size: a phone reports up to ten.
    contacts: [Option<Contact>; 10],
    /// Distance between the two oldest when the second landed, in pixels.
    pinch_from: Option<f32>,
    sent: BTreeMap<&'static str, f32>,
}

impl Default for Gestures {
    /// Starts from what [`read`] gives before any action is set, so a recording holds only
    /// changes (a directly set action whose first value equals its default is not recorded).
    fn default() -> Self {
        let mut sent = BTreeMap::new();
        for name in [
            TOUCH_COUNT,
            TOUCH_TAP,
            TOUCH_TAP_X,
            TOUCH_TAP_Y,
            TOUCH_DRAG,
            TOUCH_PINCH,
        ] {
            sent.insert(name, 0.0);
        }
        for [x, y] in POSITION {
            sent.insert(x, 0.0);
            sent.insert(y, 0.0);
        }
        Self {
            contacts: [None; 10],
            pinch_from: None,
            sent,
        }
    }
}

impl Gestures {
    /// Finger `id` did `phase` at pixel (`x`, `y`) of a `w` x `h` view at `tick`. Returns the
    /// actions to set at `tick` and those to set at `tick + 1` (a tap's end).
    #[allow(clippy::too_many_arguments)] // the host's event as it comes, all plain values
    pub fn event(
        &mut self,
        tick: u64,
        id: u64,
        phase: Phase,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) -> (Actions, Actions) {
        let mut later = Vec::new();
        let mut tap = None;
        let short = w.min(h).max(1.0);
        let found = self.contacts.iter().position(|c| c.is_some_and(|c| c.id == id));
        match (phase, found) {
            (Phase::Down, None) => {
                let shared = self.count() > 0;
                if let Some(slot) = self.contacts.iter_mut().find(|c| c.is_none()) {
                    *slot = Some(Contact {
                        id,
                        at: [x, y],
                        start: [x, y],
                        start_tick: tick,
                        moved: false,
                        shared,
                    });
                }
                if shared {
                    for c in self.contacts.iter_mut().flatten() {
                        c.shared = true;
                    }
                }
            }
            (Phase::Move | Phase::Down, Some(i)) => {
                if let Some(c) = self.contacts[i].as_mut() {
                    c.at = [x, y];
                    let (dx, dy) = (x - c.start[0], y - c.start[1]);
                    if (dx * dx + dy * dy).sqrt() > TAP_SLOP * short {
                        c.moved = true;
                    }
                }
            }
            (Phase::Up | Phase::Cancel, Some(i)) => {
                if let Some(c) = self.contacts[i].take() {
                    let quick = tick.saturating_sub(c.start_tick) <= TAP_TICKS;
                    if phase == Phase::Up && quick && !c.moved && !c.shared && w > 0.0 && h > 0.0 {
                        tap = Some([(c.at[0] / w).clamp(0.0, 1.0), (c.at[1] / h).clamp(0.0, 1.0)]);
                        later.push((TOUCH_TAP, 0.0));
                    }
                }
                // The pair a pinch measures may change: it starts again from the new pair.
                self.pinch_from = None;
                // Keep the oldest first: the remaining fingers move up a slot.
                let mut kept = self.contacts.iter().flatten().copied();
                let mut packed = [None; 10];
                for slot in packed.iter_mut() {
                    *slot = kept.next();
                }
                self.contacts = packed;
            }
            // A move or lift of a finger never seen down (it landed before the view had
            // focus): nothing to do.
            (Phase::Move | Phase::Up | Phase::Cancel, None) => {}
        }
        let mut now = self.state(w, h);
        if let Some([tx, ty]) = tap {
            now.extend([(TOUCH_TAP, 1.0), (TOUCH_TAP_X, tx), (TOUCH_TAP_Y, ty)]);
        }
        let out: Actions = now
            .into_iter()
            .filter(|(name, value)| self.sent.get(name) != Some(value))
            .collect();
        for (name, value) in &out {
            self.sent.insert(name, *value);
        }
        for (name, value) in &later {
            self.sent.insert(name, *value);
        }
        (out, later)
    }

    /// Every finger is cancelled at `tick` (the view went away, decision 0592): the actions
    /// to set then. Positions keep their last values; the count, drag and pinch go to 0.
    pub fn cancel_all(&mut self, tick: u64) -> Actions {
        let down: Vec<(u64, [f32; 2])> = self.contacts.iter().flatten().map(|c| (c.id, c.at)).collect();
        let mut out = Actions::new();
        for (id, [x, y]) in down {
            // A cancel never taps, so nothing is set at the next tick.
            let (now, _) = self.event(tick, id, Phase::Cancel, x, y, 0.0, 0.0);
            out.retain(|(name, _)| !now.iter().any(|(n, _)| n == name));
            out.extend(now);
        }
        out
    }

    fn count(&self) -> usize {
        self.contacts.iter().flatten().count()
    }

    /// Every touch action's value for the fingers down now.
    fn state(&mut self, w: f32, h: f32) -> Actions {
        let down: Vec<Contact> = self.contacts.iter().flatten().copied().collect();
        let mut out = vec![(TOUCH_COUNT, down.len() as f32)];
        if w > 0.0 && h > 0.0 {
            for (c, [nx, ny]) in down.iter().zip(POSITION) {
                out.push((nx, (c.at[0] / w).clamp(0.0, 1.0)));
                out.push((ny, (c.at[1] / h).clamp(0.0, 1.0)));
            }
        }
        let drag = down.len() == 1 && down[0].moved;
        out.push((TOUCH_DRAG, if drag { 1.0 } else { 0.0 }));
        let pinch = match (down.first(), down.get(1)) {
            (Some(a), Some(b)) => {
                let d = dist(a.at, b.at);
                let from = *self.pinch_from.get_or_insert(d.max(1.0));
                d / from
            }
            _ => {
                self.pinch_from = None;
                0.0
            }
        };
        out.push((TOUCH_PINCH, pinch));
        out
    }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    (dx * dx + dy * dy).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 1000.0;
    const H: f32 = 500.0;

    fn get(actions: &Actions, name: &str) -> Option<f32> {
        actions.iter().rev().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    #[test]
    fn a_short_still_touch_is_a_tap_for_one_tick() {
        let mut g = Gestures::default();
        let (down, _) = g.event(10, 7, Phase::Down, 500.0, 250.0, W, H);
        assert_eq!(get(&down, TOUCH_COUNT), Some(1.0));
        assert_eq!(get(&down, TOUCH_0_X), Some(0.5));
        let (up, next) = g.event(15, 7, Phase::Up, 505.0, 250.0, W, H);
        assert_eq!(get(&up, TOUCH_TAP), Some(1.0));
        assert_eq!(get(&up, TOUCH_TAP_X), Some(0.5));
        assert_eq!(get(&up, TOUCH_COUNT), Some(0.0));
        assert_eq!(next, vec![(TOUCH_TAP, 0.0)]);
        // A second tap at the same place sends the tap again, its place unchanged.
        g.event(30, 8, Phase::Down, 500.0, 250.0, W, H);
        let (up, _) = g.event(31, 8, Phase::Up, 500.0, 250.0, W, H);
        assert_eq!(get(&up, TOUCH_TAP), Some(1.0));
        assert_eq!(get(&up, TOUCH_TAP_X), None);
    }

    #[test]
    fn long_moved_cancelled_or_shared_touches_do_not_tap() {
        for (lift, phase, at) in [
            (10 + TAP_TICKS + 1, Phase::Up, 500.0),
            (12, Phase::Up, 600.0),
            (12, Phase::Cancel, 500.0),
        ] {
            let mut g = Gestures::default();
            g.event(10, 1, Phase::Down, 500.0, 250.0, W, H);
            g.event(11, 1, Phase::Move, at, 250.0, W, H);
            let (up, next) = g.event(lift, 1, phase, at, 250.0, W, H);
            assert_eq!(get(&up, TOUCH_TAP), None, "{phase:?} at {lift}");
            assert!(next.is_empty());
        }
        let mut g = Gestures::default();
        g.event(10, 1, Phase::Down, 100.0, 100.0, W, H);
        g.event(11, 2, Phase::Down, 300.0, 100.0, W, H);
        g.event(12, 2, Phase::Up, 300.0, 100.0, W, H);
        let (up, _) = g.event(13, 1, Phase::Up, 100.0, 100.0, W, H);
        assert_eq!(get(&up, TOUCH_TAP), None);
    }

    #[test]
    fn one_finger_drags_and_two_pinch() {
        let mut g = Gestures::default();
        g.event(1, 1, Phase::Down, 100.0, 100.0, W, H);
        let (small, _) = g.event(2, 1, Phase::Move, 105.0, 100.0, W, H);
        assert_eq!(get(&small, TOUCH_DRAG), None, "inside the tap distance");
        let (far, _) = g.event(3, 1, Phase::Move, 200.0, 100.0, W, H);
        assert_eq!(get(&far, TOUCH_DRAG), Some(1.0));
        assert_eq!(get(&far, TOUCH_0_X), Some(0.2));
        let (two, _) = g.event(4, 2, Phase::Down, 400.0, 100.0, W, H);
        assert_eq!(get(&two, TOUCH_DRAG), Some(0.0));
        assert_eq!(get(&two, TOUCH_PINCH), Some(1.0));
        assert_eq!(get(&two, TOUCH_1_X), Some(0.4));
        let (spread, _) = g.event(5, 2, Phase::Move, 600.0, 100.0, W, H);
        assert_eq!(get(&spread, TOUCH_PINCH), Some(2.0));
        // The oldest lifts: the other becomes finger 0 and the pinch ends.
        let (one, _) = g.event(6, 1, Phase::Up, 200.0, 100.0, W, H);
        assert_eq!(get(&one, TOUCH_PINCH), Some(0.0));
        assert_eq!(get(&one, TOUCH_0_X), Some(0.6));
        assert_eq!(get(&one, TOUCH_COUNT), Some(1.0));
    }

    #[test]
    fn cancel_all_lifts_every_finger_without_a_tap() {
        let mut g = Gestures::default();
        g.event(1, 1, Phase::Down, 100.0, 100.0, W, H);
        g.event(1, 2, Phase::Down, 300.0, 100.0, W, H);
        let out = g.cancel_all(2);
        assert_eq!(get(&out, TOUCH_COUNT), Some(0.0));
        assert_eq!(get(&out, TOUCH_TAP), None);
        assert_eq!(out.iter().filter(|(n, _)| *n == TOUCH_COUNT).count(), 1);
        assert!(g.cancel_all(3).is_empty(), "nothing left to lift");
    }

    #[test]
    fn read_gives_what_was_sent() {
        let mut state = ActionState::default();
        assert_eq!(read(Some(&state)), Touch::default());
        let mut g = Gestures::default();
        g.event(1, 1, Phase::Down, 250.0, 125.0, W, H);
        let (up, _) = g.event(2, 1, Phase::Up, 250.0, 125.0, W, H);
        for (name, value) in up {
            state.values.insert(name.to_string(), value);
        }
        let t = read(Some(&state));
        assert_eq!(t.tap, Some([0.25, 0.25]));
        assert_eq!(t.count, 0);
    }
}

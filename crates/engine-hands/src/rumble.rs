//! Pad rumble from hand feedback (decision 0758, roadmap INP-6 and INP-4).
//!
//! A [`crate::Hand`] with a pad source feels what it touches, grabs, strains against and hits:
//! this system turns the step's [`HandFeedback`] of such hands into one `rumble` event per
//! player in the event log, the same event a game's `RumbleRequest` makes (decision 0515). The
//! window host already hands those to the pads' motors, so a headless run and a replay show
//! the same shaking and nothing here touches a device.
//!
//! Ownership: nothing is kept between steps. The feedback is read from the engine-written
//! [`HandFeedback`] resource (replaced every step) and the events go to the shared `EventLog`.
//! Mouse hands and tracked hands are left out: a tracked hand's pulses are the headset
//! module's, and a mouse has nothing to shake.

use crate::{Feedback, FeedbackKind, Hand, HandFeedback, HandSource};
use bevy_ecs::prelude::*;
use engine_core::builtin::SimClock;
use engine_core::module::EventLog;
use engine_core::scene::SceneId;
use serde_json::json;
use std::collections::BTreeMap;

/// Motor strengths (heavy `low`, light `high`, both 0 to 1) and seconds one piece of feedback
/// asks of a pad. Small and short: a touch is a tick, an impact scales with how hard it was.
pub fn rumble_for(f: &Feedback) -> (f32, f32, f32) {
    let s = f.strength.clamp(0.0, 1.0);
    match f.kind {
        FeedbackKind::Touch => (0.0, 0.15, 0.03),
        FeedbackKind::Grab => (0.3, 0.2, 0.06),
        FeedbackKind::Release => (0.0, 0.1, 0.03),
        FeedbackKind::Strain => (0.2 + 0.6 * s, 0.1, 0.1),
        FeedbackKind::Impact => (0.3 + 0.7 * s, 0.2 + 0.5 * s, 0.08),
        FeedbackKind::Gesture => (0.1 * s, 0.2 + 0.3 * s, 0.04),
    }
}

/// The local player a pad hand belongs to: the `<slot>` of the first of its action names that
/// starts `p<slot>.` (decision 0211); player 0 without one.
pub fn player_of(source: &HandSource) -> u32 {
    let HandSource::Pad {
        aim_x,
        aim_y,
        grip,
        trigger,
        depth,
        ..
    } = source
    else {
        return 0;
    };
    [grip, trigger, aim_x, aim_y, depth]
        .into_iter()
        .find_map(|name| {
            let rest = name.strip_prefix('p')?;
            let (digits, _) = rest.split_once('.')?;
            (!digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()))
                .then(|| digits.parse().ok())
                .flatten()
        })
        .unwrap_or(0)
}

pub(crate) fn pad_rumble(world: &mut World) {
    let events: Vec<Feedback> = match world.get_resource::<HandFeedback>() {
        Some(f) if !f.events.is_empty() => f.events.clone(),
        _ => return,
    };
    let mut players: BTreeMap<u64, u32> = BTreeMap::new();
    let mut hands = world.query::<(&SceneId, &Hand)>();
    for (id, hand) in hands.iter(world) {
        if matches!(hand.source, HandSource::Pad { .. }) {
            players.insert(id.0, player_of(&hand.source));
        }
    }
    // The strongest of each motor and the longest time among a player's feedback this step.
    let mut asks: BTreeMap<u32, (f32, f32, f32)> = BTreeMap::new();
    for f in &events {
        let Some(&player) = players.get(&f.hand) else {
            continue;
        };
        let (low, high, seconds) = rumble_for(f);
        let a = asks.entry(player).or_insert((0.0, 0.0, 0.0));
        *a = (a.0.max(low), a.1.max(high), a.2.max(seconds));
    }
    if asks.is_empty() {
        return;
    }
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        for (player, (low, high, seconds)) in asks {
            log.push(
                tick,
                engine_input::RUMBLE_EVENT,
                None,
                None,
                json!({ "player": player, "low": low, "high": high, "seconds": seconds, "from": "hand" }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(grip: &str) -> HandSource {
        HandSource::Pad {
            camera: 0,
            aim_x: String::new(),
            aim_y: String::new(),
            grip: grip.into(),
            trigger: String::new(),
            depth: String::new(),
        }
    }

    #[test]
    fn the_player_comes_from_the_action_prefix() {
        assert_eq!(player_of(&pad("p2.grab")), 2);
        assert_eq!(player_of(&pad("grab")), 0);
        assert_eq!(player_of(&pad("pa.grab")), 0);
        assert_eq!(player_of(&pad("p.grab")), 0);
    }

    #[test]
    fn harder_impacts_shake_harder_and_nothing_is_over_one() {
        let at = |s| {
            rumble_for(&Feedback {
                hand: 1,
                kind: FeedbackKind::Impact,
                strength: s,
            })
        };
        assert!(at(1.0).0 > at(0.2).0);
        let big = rumble_for(&Feedback {
            hand: 1,
            kind: FeedbackKind::Impact,
            strength: 50.0,
        });
        assert!(big.0 <= 1.0 && big.1 <= 1.0);
    }
}

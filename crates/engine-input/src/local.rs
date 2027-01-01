//! One machine's own input beside a world it shares (decision 0817).
//!
//! In a lockstep session a key pressed here must not enter this machine's world: it would
//! differ from the others'. [`LocalInput`] works the player's actions out next to the world,
//! with the same bindings, options and action sets, and the session sends the values; they
//! come back in a frame as `p<slot>.<action>` on every machine.
//!
//! It owns a small ECS world with the input resources and nothing else, so [`apply_input`]
//! runs unchanged. That world has a clock of its own that only counts the calls of
//! [`LocalInput::tick`]: the shared world may go back in time under it.

use crate::options::{InputOptions, ToggleLatch};
use crate::{ActionMap, ActionSets, DeviceState, InputEvent, InputQueue, apply_input, check_events};
use bevy_ecs::prelude::*;
use engine_core::Result;
use engine_core::actions::ActionState;
use engine_core::builtin::SimClock;

pub struct LocalInput {
    world: World,
}

impl LocalInput {
    /// Takes this machine's input out of `shared`, which a session is about to share: what is
    /// held down stays held for the player here and is let go in the world.
    pub fn take(shared: &mut World) -> Self {
        let mut world = World::new();
        world.insert_resource(ActionState::default());
        world.insert_resource(SimClock { tick: 0 });
        let now = shared.get_resource::<SimClock>().map_or(0, |c| c.tick);
        let mut local = Self { world };
        local.move_held(shared, now);
        local
    }

    /// Clears the input state a restored world brought along (a loaded save holds the keys
    /// that were down when it was made).
    pub fn clear(shared: &mut World) {
        shared.remove_resource::<DeviceState>();
        shared.remove_resource::<InputQueue>();
        shared.remove_resource::<ToggleLatch>();
    }

    fn move_held(&mut self, shared: &mut World, now: u64) {
        if let Some(d) = shared.remove_resource::<DeviceState>() {
            self.world.insert_resource(DeviceState {
                devices: d.devices,
                direct: d.direct,
                // Press times are in the other clock: a hold starts again.
                ..DeviceState::default()
            });
        }
        if let Some(q) = shared.remove_resource::<InputQueue>() {
            for (_, events) in q.events {
                self.queue(events, now);
            }
        }
        if let Some(t) = shared.remove_resource::<ToggleLatch>() {
            self.world.insert_resource(t);
        }
    }

    /// Gives the input back to `shared` when the session is over: what is held here is held
    /// there again.
    pub fn give_back(mut self, shared: &mut World) {
        Self::clear(shared);
        if let Some(d) = self.world.remove_resource::<DeviceState>() {
            shared.insert_resource(DeviceState {
                devices: d.devices,
                direct: d.direct,
                ..DeviceState::default()
            });
        }
        if let Some(t) = self.world.remove_resource::<ToggleLatch>() {
            shared.insert_resource(t);
        }
    }

    /// Queues events stamped with ticks of the shared world, which is at tick `now`: one for
    /// `now` or before counts at the next [`LocalInput::tick`], one for `now + 1` at the one
    /// after.
    pub fn feed(&mut self, events: &[InputEvent], now: u64) -> Result<()> {
        check_events(events)?;
        self.queue(events.iter().cloned(), now); // the queue owns its events
        Ok(())
    }

    fn queue(&mut self, events: impl IntoIterator<Item = InputEvent>, now: u64) {
        let clock = self.world.resource::<SimClock>().tick;
        let mut q = self.world.get_resource_or_insert_with(InputQueue::default);
        for mut e in events {
            // A minute ahead at most: nothing waits here for a tick that never comes.
            e.tick = clock + e.tick.saturating_sub(now).min(3_600);
            q.events.entry(e.tick).or_default().push(e);
        }
    }

    /// Works out the actions of one tick from what was fed since the last, with the bindings,
    /// options and action sets `shared` has now.
    pub fn tick(&mut self, shared: &World) {
        follow::<ActionMap>(&mut self.world, shared);
        follow::<InputOptions>(&mut self.world, shared);
        follow::<ActionSets>(&mut self.world, shared);
        apply_input(&mut self.world);
        self.world.resource_mut::<SimClock>().tick += 1;
    }

    /// This player's actions, by the names the action map gives them.
    pub fn actions(&self) -> &ActionState {
        self.world.resource::<ActionState>()
    }
}

/// Copies a resource of `shared` when it is not the one `world` holds: small tables that
/// change when a player rebinds a key or a menu opens, compared on every tick.
fn follow<R: Resource + Clone + PartialEq>(world: &mut World, shared: &World) {
    let theirs = shared.get_resource::<R>();
    if world.get_resource::<R>() == theirs {
        return;
    }
    match theirs {
        Some(r) => world.insert_resource(r.clone()),
        None => {
            world.remove_resource::<R>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_map;

    fn shared() -> World {
        let map = r#"{"format": "marionette.input-map", "version": 1, "actions": {
            "jump": {"bindings": [{"input": "key:Space"}]},
            "walk": {"bindings": [{"input": "key:KeyW"}]}}}"#;
        let mut w = World::new();
        w.insert_resource(SimClock { tick: 500 });
        w.insert_resource(parse_map(map, "map").unwrap());
        w.insert_resource(ActionState::default());
        w
    }

    fn key(tick: u64, name: &str, value: f32) -> InputEvent {
        InputEvent {
            tick,
            input: Some(name.into()),
            value,
            ..InputEvent::default()
        }
    }

    #[test]
    fn a_key_moves_this_players_action_and_not_the_world() {
        let mut w = shared();
        let mut held = DeviceState::default();
        held.devices.insert("key:KeyW".into(), 1.0);
        w.insert_resource(held);
        let mut local = LocalInput::take(&mut w);
        assert!(!w.contains_resource::<DeviceState>(), "let go in the world");

        local
            .feed(&[key(500, "key:Space", 1.0), key(501, "key:Space", 0.0)], 500)
            .unwrap();
        local.tick(&w);
        assert!(local.actions().just_pressed("jump") && local.actions().pressed("walk"));
        // The world went back in time; the release still comes on the next tick.
        w.resource_mut::<SimClock>().tick = 20;
        local.tick(&w);
        assert!(!local.actions().pressed("jump") && local.actions().pressed("walk"));
        assert!(w.resource::<ActionState>().values.is_empty());

        local.give_back(&mut w);
        assert_eq!(w.resource::<DeviceState>().devices["key:KeyW"], 1.0);
    }
}

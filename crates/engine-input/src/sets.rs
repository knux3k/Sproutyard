//! Action sets (decision 0516): which named sets of the action map are listening.
//!
//! An action's optional `set` in the action map (`"set": "menu"`) names its set; the empty
//! name is the default set. The resource [`ActionSets`] lists the sets that are active. While
//! it is present, an action of a named set that is not listed reads 0, its local-player
//! copies `p<slot>.<action>` too, and so does a directly set action the map names. The default
//! set is always active (pause, pointer and other actions that work everywhere). Without the
//! resource every set is active, so a scene without it runs, hashes and records as before.
//!
//! The gate runs after the values are computed, so a held key keeps its device value: an
//! action whose set is switched off reads 0 on that tick (a release in `ActionState` and in
//! the recording), and an action of the set switched on reads the held key at once.

use crate::ActionMap;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::actions::ActionState;
use std::collections::BTreeMap;

/// The action sets that are active (decision 0516). Simulation state: a script or a scene
/// sets it (`engine.setResource("ActionSets", {active: ["menu"]})`) and it enters the state
/// hash. Names that no action uses are ignored. Absent: every set is active.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct ActionSets {
    /// The named sets that listen. The default set (actions without a `set`) always does.
    pub active: Vec<String>,
}

impl ActionSets {
    /// Whether actions of `set` listen: the default set always does.
    pub fn is_active(&self, set: &str) -> bool {
        set.is_empty() || self.active.iter().any(|s| s == set)
    }
}

/// Sets to 0 every value of an action whose set is not active: map actions, their
/// `p<slot>.<action>` copies and directly set actions the map names. A player's copy that
/// did not exist last tick is left out instead of appearing at 0: a replay, which has only
/// the recorded changes, could not make it appear. Does nothing without an [`ActionSets`]
/// resource or an action map, and allocates nothing.
pub(crate) fn gate(world: &World, values: &mut BTreeMap<String, f32>) {
    let (Some(sets), Some(map)) = (
        world.get_resource::<ActionSets>(),
        world.get_resource::<ActionMap>(),
    ) else {
        return;
    };
    let old = world.get_resource::<ActionState>().map(|a| &a.values);
    values.retain(|name, value| {
        if let Some(def) = map.actions.get(name) {
            if !sets.is_active(&def.set) {
                *value = 0.0;
            }
            return true;
        }
        match player_action(name).and_then(|base| map.actions.get(base)) {
            Some(def) if !sets.is_active(&def.set) => {
                *value = 0.0;
                old.is_some_and(|o| o.contains_key(name))
            }
            _ => true,
        }
    });
}

/// The action of a local player's copy: `jump` for `p1.jump`; `None` for any other name.
pub(crate) fn player_action(name: &str) -> Option<&str> {
    let (head, base) = name.split_once('.')?;
    let digits = head.strip_prefix('p')?;
    (!digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit())).then_some(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InputEvent, apply_input, feed, parse_map, recording};
    use engine_core::builtin::SimClock;

    /// Space means `jump` while playing and `confirm` in a menu; Escape pauses everywhere.
    const MAP: &str = r#"{"format":"marionette.input-map","version":1,"actions":{
        "jump":{"set":"gameplay","bindings":[{"input":"key:Space"},{"input":"pad:South"}]},
        "confirm":{"set":"menu","bindings":[{"input":"key:Space"},{"input":"pad:South"}]},
        "pause":{"bindings":[{"input":"key:Escape"}]}}}"#;

    fn key(tick: u64, input: &str, value: f32) -> InputEvent {
        InputEvent {
            tick,
            input: Some(input.into()),
            action: None,
            value,
            ..InputEvent::default()
        }
    }

    fn direct(tick: u64, action: &str, value: f32) -> InputEvent {
        InputEvent {
            tick,
            input: None,
            action: Some(action.into()),
            value,
            ..InputEvent::default()
        }
    }

    fn world(map: &str) -> World {
        let mut w = World::new();
        w.insert_resource(parse_map(map, "t").unwrap());
        w.insert_resource(ActionState::default());
        w.insert_resource(SimClock { tick: 0 });
        w
    }

    fn sets(active: &[&str]) -> ActionSets {
        ActionSets {
            active: active.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    /// One tick's action values: this tick's and the previous tick's.
    type Tick = (BTreeMap<String, f32>, BTreeMap<String, f32>);
    /// A switch of the active sets before a tick; `None` removes the resource.
    type Switch<'a> = (u64, Option<&'a [&'a str]>);

    /// Runs `ticks` ticks; before tick `t` the active sets become `switches[t]` when listed.
    /// Returns every action's value per tick (values and previous).
    fn run(w: &mut World, ticks: u64, switches: &[Switch]) -> Vec<Tick> {
        (0..ticks)
            .map(|t| {
                for (at, s) in switches {
                    if *at == t {
                        match s {
                            Some(active) => w.insert_resource(sets(active)),
                            None => {
                                w.remove_resource::<ActionSets>();
                            }
                        }
                    }
                }
                w.resource_mut::<SimClock>().tick = t;
                apply_input(w);
                let a = w.resource::<ActionState>();
                (a.values.clone(), a.previous.clone())
            })
            .collect()
    }

    fn column(seen: &[Tick], action: &str) -> Vec<f32> {
        seen.iter()
            .map(|(v, _)| v.get(action).copied().unwrap_or(0.0))
            .collect()
    }

    #[test]
    fn one_key_drives_two_actions_in_two_sets_one_at_a_time() {
        let mut w = world(MAP);
        feed(
            &mut w,
            &[
                key(1, "key:Space", 1.0),
                key(2, "key:Space", 0.0),
                key(4, "key:Space", 1.0),
                key(5, "key:Space", 0.0),
            ],
        )
        .unwrap();
        let seen = run(&mut w, 6, &[(0, Some(&["gameplay"])), (3, Some(&["menu"]))]);
        assert_eq!(column(&seen, "jump"), [0.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(column(&seen, "confirm"), [0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn switching_sets_mid_press_releases_the_old_action_and_the_new_one_reads_the_key() {
        let mut w = world(MAP);
        feed(&mut w, &[key(1, "key:Space", 1.0), key(6, "key:Space", 0.0)]).unwrap();
        // The menu opens at tick 3 while Space is held, and closes at tick 5.
        let seen = run(
            &mut w,
            7,
            &[
                (0, Some(&["gameplay"])),
                (3, Some(&["menu"])),
                (5, Some(&["gameplay"])),
            ],
        );
        assert_eq!(column(&seen, "jump"), [0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0]);
        assert_eq!(column(&seen, "confirm"), [0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
        // Tick 3 shows a release of `jump` in `ActionState`.
        let (values, previous) = &seen[3];
        assert_eq!((previous["jump"], values["jump"]), (1.0, 0.0));
        let a = ActionState {
            values: values.clone(),
            previous: previous.clone(),
        };
        assert!(a.just_pressed("confirm") && !a.pressed("jump"));
        // And the recording holds the release and the new press on that tick.
        let rec = recording(&w).events;
        assert!(rec.contains(&direct(3, "jump", 0.0)), "{rec:?}");
        assert!(rec.contains(&direct(3, "confirm", 1.0)), "{rec:?}");
    }

    #[test]
    fn without_the_resource_every_set_listens_as_before() {
        let presses = [key(1, "key:Space", 1.0), key(3, "key:Space", 0.0)];
        let mut plain = world(MAP);
        feed(&mut plain, &presses).unwrap();
        let before = run(&mut plain, 4, &[]);
        assert_eq!(column(&before, "jump"), [0.0, 1.0, 1.0, 0.0]);
        assert_eq!(column(&before, "confirm"), [0.0, 1.0, 1.0, 0.0]);
        // Every set listed reads and records the same as no resource at all.
        let mut all = world(MAP);
        feed(&mut all, &presses).unwrap();
        assert_eq!(run(&mut all, 4, &[(0, Some(&["menu", "gameplay"]))]), before);
        assert_eq!(recording(&all), recording(&plain));
        // A map without sets: an empty list changes nothing (the default set always listens).
        let unset = r#"{"format":"marionette.input-map","version":1,"actions":{
            "jump":{"bindings":[{"input":"key:Space"}]}}}"#;
        let mut a = world(unset);
        let mut b = world(unset);
        feed(&mut a, &presses).unwrap();
        feed(&mut b, &presses).unwrap();
        assert_eq!(run(&mut a, 4, &[]), run(&mut b, 4, &[(0, Some(&[]))]));
        assert_eq!(recording(&a), recording(&b));
    }

    #[test]
    fn the_default_set_always_listens_and_unknown_names_are_ignored() {
        let mut w = world(MAP);
        feed(&mut w, &[key(1, "key:Escape", 1.0), key(1, "key:Space", 1.0)]).unwrap();
        let seen = run(&mut w, 2, &[(0, Some(&["vehicle", ""]))]);
        assert_eq!(seen[1].0["pause"], 1.0);
        assert_eq!((seen[1].0["jump"], seen[1].0["confirm"]), (0.0, 0.0));
        // Inactive actions still exist in `ActionState`, at 0.
        assert!(seen[1].0.contains_key("jump") && seen[1].0.contains_key("confirm"));
        assert!(sets(&[]).is_active("") && !sets(&[]).is_active("menu"));
    }

    #[test]
    fn player_copies_and_directly_set_actions_follow_their_action_set() {
        let mut w = world(MAP);
        feed(
            &mut w,
            &[
                key(1, "p1:pad:South", 1.0),
                direct(1, "jump", 1.0),
                direct(1, "pointer.x", 0.5),
            ],
        )
        .unwrap();
        let seen = run(&mut w, 3, &[(0, Some(&["menu"])), (2, Some(&["gameplay"]))]);
        let at = |t: usize, a: &str| seen[t].0.get(a).copied().unwrap_or(0.0);
        // Menu: the player's copy of `confirm` reads the pad; `p1.jump` and the directly set
        // `jump` are swallowed; `pointer.x` is not in the map and always passes.
        assert_eq!(
            [
                at(1, "p1.confirm"),
                at(1, "p1.jump"),
                at(1, "jump"),
                at(1, "pointer.x")
            ],
            [1.0, 0.0, 0.0, 0.5]
        );
        assert_eq!(
            [
                at(2, "p1.confirm"),
                at(2, "p1.jump"),
                at(2, "jump"),
                at(2, "pointer.x")
            ],
            [0.0, 1.0, 1.0, 0.5]
        );
        assert_eq!(player_action("p12.jump"), Some("jump"));
        assert_eq!(player_action("pointer.x"), None);
        assert_eq!(player_action("p.jump"), None);
    }

    #[test]
    fn a_recording_with_set_switches_replays_tick_for_tick() {
        let switches: &[Switch] = &[
            (0, Some(&["gameplay"])),
            (3, Some(&["menu"])),
            (5, Some(&["gameplay"])),
            (7, None),
            (8, Some(&["menu"])),
        ];
        let mut original = world(MAP);
        feed(
            &mut original,
            &[
                key(1, "key:Space", 1.0),
                key(1, "p0:pad:South", 1.0),
                key(2, "key:Escape", 1.0),
                key(4, "key:Escape", 0.0),
                key(6, "p0:pad:South", 0.0),
                key(9, "key:Space", 0.0),
                direct(4, "jump", 1.0),
            ],
        )
        .unwrap();
        let first = run(&mut original, 11, switches);
        // A fresh world gets only the recorded action changes; the sets switch at the same
        // ticks, as the scene's scripts would switch them again.
        let mut replay = world(MAP);
        feed(&mut replay, &recording(&original).events).unwrap();
        let again = run(&mut replay, 11, switches);
        assert_eq!(again, first);
        assert_eq!(column(&first, "jump")[3], 0.0, "released by the switch");
    }
}

//! Inactive entities (decision 0342): switch an entity and everything under it off without
//! deleting it.
//!
//! [`Inactive`] is the authored switch: a scene component, saved and hashed. An entity is
//! *off* when it or any ancestor through [`ChildOf`](crate::hierarchy::ChildOf) has it. The
//! engine keeps the derived marker [`Off`] on exactly the off entities. `Off` is not a scene
//! type: it is never registered, so never saved, hashed or listed in the reference docs, and
//! [`refresh`] rebuilds it on load, reload and restore. Every module leaves `Off` entities out
//! (no drawing, physics, script turn, sound, navigation or UI).
//!
//! `Off` is updated twice per tick, in hierarchy order: before `Stage::Input` (for edits made
//! between ticks) and right after `Stage::Script` (for scripts that switched something). Each
//! update writes the entities that changed into [`OffChanges`], which the script module turns
//! into `onEnable` and `onDisable` calls right after.
//!
//! A world where no entity has `Inactive` or `Off` costs two empty queries per update and
//! nothing is written, so it computes exactly what it did before this module existed.

use crate::hierarchy::ChildOf;
use crate::module::Stage;
use crate::scene::SceneId;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use std::collections::{BTreeMap, BTreeSet};

/// Put on an entity to switch it and every entity under it (through `ChildOf`) off without
/// removing them: no drawing, no physics body or collider, no script turn, no sound, no
/// navigation, no UI (decision 0342). Its components keep their values; taking `Inactive` off
/// brings the entity back. A child that has its own `Inactive` stays off when its parent comes
/// back on. Scripts use `entity.setActive(false)` and `entity.active`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Inactive;

/// Derived: present on every entity that is off (it or an ancestor has [`Inactive`]). Kept by
/// the engine; never authored, saved or hashed. Modules filter with `Without<Off>`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Off;

/// Scene ids (ascending) that went off and came back on in the last [`refresh`]. Not
/// simulation state: emptied at the start of every update, so it is empty between ticks. Only
/// inserted once something changes, so a world without `Inactive` never gets it.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct OffChanges {
    pub off: Vec<u64>,
    pub on: Vec<u64>,
}

/// True when `e` is off. Cheap enough to call per entity.
pub fn is_off(world: &World, e: Entity) -> bool {
    world.get::<Off>(e).is_some()
}

/// The `Off` updates as systems, for module code that must run after them.
#[derive(bevy_ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum OffUpdate {
    /// Before `Stage::Input`.
    TickStart,
    /// After `Stage::Script`, before `Stage::Logic`.
    AfterScripts,
}

/// Adds the two updates to the schedule (called by the built-in systems).
pub fn add_systems(schedule: &mut Schedule) {
    schedule.add_systems(update.in_set(OffUpdate::TickStart).before(Stage::Input));
    schedule.add_systems(
        update
            .in_set(OffUpdate::AfterScripts)
            .after(Stage::Script)
            .before(Stage::Logic),
    );
}

fn update(world: &mut World) {
    refresh(world);
}

/// Brings `Off` up to date with `Inactive` and `ChildOf`, records what changed in
/// [`OffChanges`] and returns whether anything did. Called by the tick, on load, and by
/// operations that edit `Inactive` or `ChildOf` between ticks.
pub fn refresh(world: &mut World) -> bool {
    if let Some(mut c) = world.get_resource_mut::<OffChanges>()
        && (!c.off.is_empty() || !c.on.is_empty())
    {
        c.off.clear();
        c.on.clear();
    }
    let mut roots = world.query_filtered::<Entity, With<Inactive>>();
    let mut marked = world.query_filtered::<Entity, With<Off>>();
    let now: BTreeSet<Entity> = marked.iter(world).collect();
    let mut want: BTreeSet<Entity> = roots.iter(world).collect();
    if want.is_empty() && now.is_empty() {
        return false;
    }
    if !want.is_empty() {
        // Children by parent id, then everything under each inactive entity. The walk stops at
        // entities already reached, so a cycle (refused at load, possible after an edit) ends.
        let mut kids = world.query::<(Entity, &ChildOf)>();
        let mut children: BTreeMap<u64, Vec<Entity>> = BTreeMap::new();
        for (e, c) in kids.iter(world) {
            children.entry(c.parent.0).or_default().push(e);
        }
        if !children.is_empty() {
            let mut stack: Vec<Entity> = want.iter().copied().collect();
            while let Some(e) = stack.pop() {
                let Some(id) = world.get::<SceneId>(e) else {
                    continue;
                };
                for &c in children.get(&id.0).map_or(&[][..], Vec::as_slice) {
                    if want.insert(c) {
                        stack.push(c);
                    }
                }
            }
        }
    }
    let id_of = |w: &World, e: Entity| w.get::<SceneId>(e).map(|i| i.0);
    let mut went_off: Vec<u64> = Vec::new();
    let mut came_on: Vec<u64> = Vec::new();
    for &e in want.difference(&now) {
        world.entity_mut(e).insert(Off);
        went_off.extend(id_of(world, e));
    }
    for &e in now.difference(&want) {
        // An entity despawned this tick is not in `now` (its `Off` went with it).
        world.entity_mut(e).remove::<Off>();
        came_on.extend(id_of(world, e));
    }
    if went_off.is_empty() && came_on.is_empty() {
        return false;
    }
    went_off.sort_unstable();
    came_on.sort_unstable();
    match world.get_resource_mut::<OffChanges>() {
        Some(mut c) => {
            c.off = went_off;
            c.on = came_on;
        }
        None => world.insert_resource(OffChanges {
            off: went_off,
            on: came_on,
        }),
    }
    true
}

/// Builds `Off` for a world just loaded or restored. Entities that start off are not
/// "switched": nothing is recorded in [`OffChanges`].
pub fn refresh_loaded(world: &mut World) {
    if refresh(world)
        && let Some(mut c) = world.get_resource_mut::<OffChanges>()
    {
        c.off.clear();
        c.on.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin::SceneRef;
    use crate::spatial::{Quat, Vec3};

    fn child(parent: u64) -> ChildOf {
        ChildOf {
            parent: SceneRef(parent),
            translation: Vec3::default(),
            rotation: Quat::default(),
            scale: Vec3::new(1.0, 1.0, 1.0),
        }
    }

    fn off_ids(world: &mut World) -> Vec<u64> {
        let mut q = world.query_filtered::<&SceneId, With<Off>>();
        let mut v: Vec<u64> = q.iter(world).map(|i| i.0).collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn a_parent_switches_its_children_and_brings_back_only_those_not_inactive_themselves() {
        let mut w = World::new();
        let root = w.spawn(SceneId(1)).id();
        w.spawn((SceneId(2), child(1)));
        let own = w.spawn((SceneId(3), child(1), Inactive)).id();
        w.spawn((SceneId(4), child(3)));
        w.spawn((SceneId(5), child(2)));
        w.spawn(SceneId(6));
        refresh_loaded(&mut w);
        assert_eq!(off_ids(&mut w), [3, 4]);
        assert_eq!(w.resource::<OffChanges>(), &OffChanges::default());

        w.entity_mut(root).insert(Inactive);
        assert!(refresh(&mut w));
        assert_eq!(off_ids(&mut w), [1, 2, 3, 4, 5]);
        assert_eq!(w.resource::<OffChanges>().off, [1, 2, 5]);

        w.entity_mut(root).remove::<Inactive>();
        assert!(refresh(&mut w));
        assert_eq!(off_ids(&mut w), [3, 4]);
        assert_eq!(w.resource::<OffChanges>().on, [1, 2, 5]);

        w.entity_mut(own).remove::<Inactive>();
        assert!(refresh(&mut w));
        assert_eq!(off_ids(&mut w), Vec::<u64>::new());
        assert!(!refresh(&mut w));
        assert_eq!(w.resource::<OffChanges>(), &OffChanges::default());
    }

    #[test]
    fn a_world_without_inactive_gets_nothing() {
        let mut w = World::new();
        w.spawn(SceneId(1));
        assert!(!refresh(&mut w));
        assert!(w.get_resource::<OffChanges>().is_none());
    }

    #[test]
    fn a_cycle_made_by_an_edit_ends() {
        let mut w = World::new();
        w.spawn((SceneId(1), child(2), Inactive));
        w.spawn((SceneId(2), child(1)));
        refresh(&mut w);
        assert_eq!(off_ids(&mut w), [1, 2]);
    }
}

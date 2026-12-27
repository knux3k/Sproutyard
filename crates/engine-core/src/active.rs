//! Inactive entities (decision 0342): switch an entity and everything under it off without
//! deleting it.
//!
//! [`Inactive`] is the authored switch: a scene component, saved and hashed. An entity is
//! *off* when it or any ancestor through [`ChildOf`] has it. The
//! engine keeps the derived marker [`Off`] on exactly the off entities. `Off` is not a scene
//! type: it is never registered, so never saved, hashed or listed in the reference docs, and
//! [`refresh`] rebuilds it on load, reload and restore. Every module leaves `Off` entities out
//! (no drawing, physics, script turn, sound, navigation or UI).
//!
//! `Off` is updated twice per tick: before `Stage::Input` (for edits made between ticks) and
//! right after `Stage::Script` (for scripts that switched something). Each update appends the
//! entities that switched to [`OffChanges`], which the script module turns into `onEnable` and
//! `onDisable` calls right after, and which is emptied at the end of the tick.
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

/// Entities switched this tick, in order: (scene id, `true` when it came on, `false` when it
/// went off). Each update appends its switches in id order; the list is emptied at the end of
/// the tick (`Stage::End`), so it is empty between ticks except for edits made by operations.
/// Not simulation state: never saved or hashed. Only inserted once something switches, so a
/// world without `Inactive` never gets it. Readers: the script module (`onEnable` and
/// `onDisable`, keeping its place in `hooked`) and sounds that play when their entity starts.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct OffChanges {
    pub switched: Vec<(u64, bool)>,
    /// How many entries of `switched` the script hooks have handled.
    pub hooked: usize,
}

impl OffChanges {
    /// True when the entity with scene id `id` came on this tick.
    pub fn came_on(&self, id: u64) -> bool {
        self.switched.iter().any(|&(i, on)| on && i == id)
    }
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
    schedule.add_systems(forget.in_set(crate::sets::EndSet::Active));
}

/// Empties [`OffChanges`] at the end of the tick.
fn forget(changes: Option<ResMut<OffChanges>>) {
    if let Some(mut c) = changes
        && !c.switched.is_empty()
    {
        c.switched.clear();
        c.hooked = 0;
    }
}

/// The queries [`refresh`] reads, kept between ticks in `update`'s `Local`: building a query
/// walks every archetype and allocates, which cost more than the rest of an idle tick. The
/// schedule is rebuilt whenever the sim swaps its world, so these belong to the world they read.
struct RefreshQueries {
    roots: QueryState<Entity, With<Inactive>>,
    marked: QueryState<Entity, With<Off>>,
    kids: QueryState<(Entity, &'static ChildOf)>,
}

impl FromWorld for RefreshQueries {
    fn from_world(world: &mut World) -> Self {
        Self {
            roots: world.query_filtered(),
            marked: world.query_filtered(),
            kids: world.query(),
        }
    }
}

fn update(world: &mut World, mut q: Local<RefreshQueries>) {
    refresh_with(world, &mut q);
}

/// Brings `Off` up to date with `Inactive` and `ChildOf`, appends what switched to
/// [`OffChanges`] and returns whether anything did. Called by the tick, on load, and by
/// operations that edit `Inactive` or `ChildOf` between ticks.
pub fn refresh(world: &mut World) -> bool {
    let mut q = RefreshQueries::from_world(world);
    refresh_with(world, &mut q)
}

/// [`refresh`] with queries kept by the caller.
fn refresh_with(world: &mut World, q: &mut RefreshQueries) -> bool {
    let now: BTreeSet<Entity> = q.marked.iter(world).collect();
    let mut want: BTreeSet<Entity> = q.roots.iter(world).collect();
    if want.is_empty() && now.is_empty() {
        return false;
    }
    if !want.is_empty() {
        // Children by parent id, then everything under each inactive entity. The walk stops at
        // entities already reached, so a cycle (refused at load, possible after an edit) ends.
        let mut children: BTreeMap<u64, Vec<Entity>> = BTreeMap::new();
        for (e, c) in q.kids.iter(world) {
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
    let mut switched: Vec<(u64, bool)> = Vec::new();
    let mut any = false;
    for &e in want.difference(&now) {
        world.entity_mut(e).insert(Off);
        switched.extend(id_of(world, e).map(|id| (id, false)));
        any = true;
    }
    for &e in now.difference(&want) {
        // An entity despawned this tick is not in `now` (its `Off` went with it).
        world.entity_mut(e).remove::<Off>();
        switched.extend(id_of(world, e).map(|id| (id, true)));
        any = true;
    }
    if switched.is_empty() {
        return any;
    }
    switched.sort_unstable();
    match world.get_resource_mut::<OffChanges>() {
        Some(mut c) => c.switched.extend(switched),
        None => world.insert_resource(OffChanges { switched, hooked: 0 }),
    }
    true
}

/// Builds `Off` for a world just loaded or restored. Entities that start off are not
/// "switched": nothing is recorded in [`OffChanges`].
pub fn refresh_loaded(world: &mut World) {
    if refresh(world) {
        world.remove_resource::<OffChanges>();
    }
}

/// Every scene entity and whether it is off now.
pub fn off_states(world: &mut World) -> BTreeMap<u64, bool> {
    let mut q = world.query::<(&SceneId, Has<Off>)>();
    q.iter(world).map(|(id, off)| (id.0, off)).collect()
}

/// After a reload (a live edit replaces the world), records in [`OffChanges`] the entities
/// whose off state differs from `before` (the old world's [`off_states`]), so their scripts
/// hear it as if the switch happened between ticks. New entities are not switches.
pub fn record_reload(world: &mut World, before: &BTreeMap<u64, bool>) {
    let mut q = world.query::<(&SceneId, Has<Off>)>();
    let mut switched: Vec<(u64, bool)> = q
        .iter(world)
        .filter(|&(id, off)| before.get(&id.0).is_some_and(|&was| was != off))
        .map(|(id, off)| (id.0, !off))
        .collect();
    if switched.is_empty() {
        return;
    }
    switched.sort_unstable();
    world.insert_resource(OffChanges { switched, hooked: 0 });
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
        assert!(w.get_resource::<OffChanges>().is_none());

        w.entity_mut(root).insert(Inactive);
        assert!(refresh(&mut w));
        assert_eq!(off_ids(&mut w), [1, 2, 3, 4, 5]);
        assert_eq!(
            w.resource::<OffChanges>().switched,
            [(1, false), (2, false), (5, false)]
        );

        w.entity_mut(root).remove::<Inactive>();
        assert!(refresh(&mut w));
        assert_eq!(off_ids(&mut w), [3, 4]);
        let c = w.resource::<OffChanges>();
        assert_eq!(c.switched[3..], [(1, true), (2, true), (5, true)]);
        assert!(c.came_on(2) && !c.came_on(3));

        w.entity_mut(own).remove::<Inactive>();
        assert!(refresh(&mut w));
        assert_eq!(off_ids(&mut w), Vec::<u64>::new());
        assert!(!refresh(&mut w));
        assert_eq!(w.resource::<OffChanges>().switched.len(), 8);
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

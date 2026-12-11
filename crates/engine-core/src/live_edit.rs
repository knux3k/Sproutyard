//! Live edits (decision 0350): an edit of a running world changes only what it names.
//!
//! An edit of a live session used to build the whole world again from the edited scene
//! ([`Sim::reload_scene`]), so one value cost a full load and every module's state was made
//! again. [`LiveWorld`] puts the same edit straight into the world instead: it inserts,
//! replaces or removes the named components, spawns or despawns the named entity, then
//! brings derived state up to date (`Off`, children's places) and lets each module follow
//! the entities it touched ([`Module::edited`](crate::Module::edited)), as it follows
//! entities a script spawns.
//!
//! Its methods match [`SceneIndex`](crate::scene_index::SceneIndex) one for one, and work
//! the same way: each returns `None` when it does not take the edit, and the world is then
//! exactly as it was. That covers an edit that is not plainly valid (the reload path then
//! refuses it with the full message) and an edit of a type some module can only follow by a
//! reload ([`Module::reload_on_edit`](crate::Module::reload_on_edit), plus
//! [`RELOAD_ON_EDIT`] here). Checks look at the changed entity and the ids it refers to,
//! never at the whole scene, except that a delete looks for entities that refer to it.
//!
//! What a taken edit leaves is what a reload of the edited scene leaves, in every saved and
//! hashed value (`tests/live_edits.rs` in the agent holds the two against each other). Runtime
//! state that is not saved differs on purpose: entities the edit did not touch keep theirs
//! (a body's contacts, a script's variables), where a reload would start them afresh.

use crate::active::{self, OffChanges};
use crate::hierarchy::{self, ChildOf};
use crate::registry::Kind;
use crate::scene::{Scene, SceneEntity, SceneId, SceneName, collect_refs, parent_of, typed};
use crate::scene_index::Changed;
use crate::sim::Sim;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use serde_json::Value;
use std::collections::BTreeMap;

/// Core types whose edit needs a reload: the prefab files a scene may spawn are read when
/// the world is built.
pub const RELOAD_ON_EDIT: &[&str] = &["PrefabSet"];

/// Every scene entity of a world by scene id. Kept by the caller between live edits so each
/// edit finds its entity without a walk over the world; valid only while nothing but
/// [`LiveWorld`] changes the world, so drop it when the world steps, reloads or is restored.
pub struct LiveIds {
    map: BTreeMap<u64, Entity>,
}

impl LiveIds {
    pub fn of(world: &mut World) -> Self {
        let mut q = world.query::<(Entity, &SceneId)>();
        Self {
            map: q.iter(world).map(|(e, id)| (id.0, e)).collect(),
        }
    }
}

/// A running world taking edits in place. Borrows the simulation and its [`LiveIds`] for
/// as long as the edit runs.
pub struct LiveWorld<'a> {
    sim: &'a mut Sim,
    ids: &'a mut LiveIds,
}

/// A component value checked and made concrete, ready to insert.
type Ready = (&'static str, Box<dyn Reflect>);

impl<'a> LiveWorld<'a> {
    pub fn new(sim: &'a mut Sim, ids: &'a mut LiveIds) -> Self {
        Self { sim, ids }
    }

    /// True when a live edit of type `name` needs the whole world built again.
    fn needs_reload(&self, name: &str) -> bool {
        RELOAD_ON_EDIT.contains(&name)
            || self
                .sim
                .modules
                .iter()
                .any(|m| m.reload_on_edit().contains(&name))
    }

    /// The entity with scene id `id` as scene data (canonical), or `None`.
    pub fn entity(&self, id: u64) -> Option<SceneEntity> {
        let e = *self.ids.map.get(&id)?;
        Some(read(&self.sim.world, &self.sim.registry, id, e))
    }

    /// One more than the largest scene id in use.
    pub fn next_id(&self) -> u64 {
        self.ids.map.keys().next_back().copied().unwrap_or(0) + 1
    }

    /// Checks and makes concrete the components of `e` named in `names`. `None` when one is
    /// not valid, refers to a missing entity, or makes `e` its own ancestor.
    fn ready<'n>(&self, e: &SceneEntity, names: impl Iterator<Item = &'n String>) -> Option<Vec<Ready>> {
        let registry = &self.sim.registry;
        let mut errs = Vec::new();
        let mut out = Vec::new();
        for name in names {
            let value = e.components.get(name)?;
            let (entry, concrete) = typed(
                registry,
                Kind::Component,
                name,
                value,
                Some(e.id),
                None,
                "",
                &mut errs,
            )?;
            let mut refs = Vec::new();
            collect_refs(concrete.as_partial_reflect(), &mut refs);
            if refs.iter().any(|r| *r != e.id && !self.ids.map.contains_key(r)) {
                return None;
            }
            out.push((entry.name, concrete));
        }
        if !errs.is_empty() || self.closes_cycle(e) {
            return None;
        }
        Some(out)
    }

    /// True when the parent `e`'s `ChildOf` names is `e` itself or one of its descendants.
    /// The world has no cycle, so the walk up ends.
    fn closes_cycle(&self, e: &SceneEntity) -> bool {
        let world = &self.sim.world;
        let mut at = parent_of(e);
        let mut steps = 0;
        while let Some(id) = at {
            if id == e.id || steps > self.ids.map.len() {
                return true;
            }
            steps += 1;
            at = self
                .ids
                .map
                .get(&id)
                .and_then(|x| world.get::<ChildOf>(*x))
                .map(|c| c.parent.0);
        }
        false
    }

    /// Adds an entity. `None` (nothing changed) when its id is taken, it is not valid, or it
    /// has a type that needs a reload.
    pub fn create(&mut self, entity: &SceneEntity) -> Option<Changed> {
        if entity.id == 0
            || self.ids.map.contains_key(&entity.id)
            || entity.components.keys().any(|n| self.needs_reload(n))
        {
            return None;
        }
        let ready = self.ready(entity, entity.components.keys())?;
        let world = &mut self.sim.world;
        let mut spawned = world.spawn(SceneId(entity.id));
        if let Some(name) = &entity.name {
            spawned.insert(SceneName(name.clone()));
        }
        let e = spawned.id();
        self.ids.map.insert(entity.id, e);
        if !self.insert_all(e, ready) || self.settle(&[entity.id], true).is_err() {
            // Undone: the entity goes, and modules see it gone as after a script's destroy.
            self.sim.world.despawn(e);
            self.ids.map.remove(&entity.id);
            let _ = self.settle(&[], false);
            return None;
        }
        Some(Changed {
            before: None,
            after: self.entity(entity.id),
        })
    }

    /// Replaces an entity (same id) with `entity`: components that differ are inserted,
    /// components it lacks are removed, and the name follows. `None` (nothing changed) when
    /// there is no such entity, a changed value is not valid, a changed type needs a reload,
    /// or a module refuses the result.
    pub fn replace(&mut self, entity: &SceneEntity) -> Option<Changed> {
        let id = entity.id;
        let e = *self.ids.map.get(&id)?;
        let before = self.entity(id)?;
        let set: Vec<&String> = entity
            .components
            .iter()
            .filter(|(k, v)| before.components.get(*k) != Some(*v))
            .map(|(k, _)| k)
            .collect();
        let gone: Vec<&String> = before
            .components
            .keys()
            .filter(|k| !entity.components.contains_key(*k))
            .collect();
        if set.iter().chain(&gone).any(|n| self.needs_reload(n)) {
            return None;
        }
        let ready = self.ready(entity, set.iter().copied())?;
        let gone: Vec<String> = gone.into_iter().cloned().collect();
        let applied = self.insert_all(e, ready) && self.remove_all(e, &gone);
        name_entity(&mut self.sim.world, e, entity.name.as_deref());
        if !applied || self.settle(&[id], false).is_err() {
            self.restore(e, &before, entity);
            return None;
        }
        Some(Changed {
            after: self.entity(id),
            before: Some(before),
        })
    }

    /// Puts `e` back to `before` after `replace` changed it towards `wanted`. What the entity
    /// gained is read from the world, not only from `wanted`: settling can add saved
    /// components of its own (a new child without a `Transform` gets one placed).
    fn restore(&mut self, e: Entity, before: &SceneEntity, wanted: &SceneEntity) {
        let now = self.entity(before.id);
        let added: Vec<String> = wanted
            .components
            .keys()
            .chain(now.iter().flat_map(|n| n.components.keys()))
            .filter(|k| !before.components.contains_key(*k))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .cloned()
            .collect();
        // One at a time: `remove_all` stops at the first name that is not there (an insert
        // that failed part way).
        for name in &added {
            self.remove_all(e, std::slice::from_ref(name));
        }
        // `before` was read from this world, so every value is valid and goes back in.
        if let Some(ready) = self.ready(before, before.components.keys()) {
            self.insert_all(e, ready);
        }
        name_entity(&mut self.sim.world, e, before.name.as_deref());
        let _ = self.settle(&[before.id], false);
    }

    /// Removes an entity. `None` when it does not exist, another entity refers to it (a child
    /// among them), or it has a type that needs a reload. The only check that reads the whole
    /// world: every other entity's references.
    pub fn delete(&mut self, id: u64) -> Option<Changed> {
        let e = *self.ids.map.get(&id)?;
        let before = self.entity(id)?;
        if before.components.keys().any(|n| self.needs_reload(n)) || self.referred_to(id) {
            return None;
        }
        self.sim.world.despawn(e);
        self.ids.map.remove(&id);
        // Nothing a module checks can fail for an entity that is gone.
        let _ = self.settle(&[], false);
        Some(Changed {
            before: Some(before),
            after: None,
        })
    }

    /// True when some other entity's components refer to `id`.
    fn referred_to(&self, id: u64) -> bool {
        let world = &self.sim.world;
        let entries: Vec<_> = self.sim.registry.of_kind(Kind::Component).collect();
        let mut refs = Vec::new();
        self.ids
            .map
            .iter()
            .filter(|(other, _)| **other != id)
            .any(|(_, e)| {
                entries.iter().any(|entry| {
                    refs.clear();
                    if let Some(v) = entry.get(world, Some(*e)) {
                        collect_refs(v.as_partial_reflect(), &mut refs);
                    }
                    refs.contains(&id)
                })
            })
    }

    /// Adds or replaces a resource; gives whether it was there before. `None` when it is not
    /// valid or needs a reload.
    pub fn set_resource(&mut self, name: &str, value: &Value) -> Option<bool> {
        if self.needs_reload(name) {
            return None;
        }
        let mut errs = Vec::new();
        let (entry, concrete) = typed(
            &self.sim.registry,
            Kind::Resource,
            name,
            value,
            None,
            None,
            "",
            &mut errs,
        )?;
        if !errs.is_empty() {
            return None;
        }
        let world = &mut self.sim.world;
        let replaced = entry.get(world, None).is_some();
        entry.insert(world, None, concrete).ok()?;
        Some(replaced)
    }

    /// Removes a resource. `None` when it is not there or needs a reload.
    pub fn remove_resource(&mut self, name: &str) -> Option<()> {
        let entry = self.sim.registry.get(name).filter(|e| e.kind == Kind::Resource)?;
        if self.needs_reload(name) {
            return None;
        }
        entry.remove(&mut self.sim.world, None).then_some(())
    }

    fn insert_all(&mut self, e: Entity, ready: Vec<Ready>) -> bool {
        let Sim { world, registry, .. } = &mut *self.sim;
        ready.into_iter().all(|(name, value)| {
            registry
                .get(name)
                .is_some_and(|entry| entry.insert(world, Some(e), value).is_ok())
        })
    }

    fn remove_all(&mut self, e: Entity, names: &[String]) -> bool {
        let Sim { world, registry, .. } = &mut *self.sim;
        names.iter().all(|name| {
            registry
                .get(name)
                .is_some_and(|entry| entry.remove(world, Some(e)))
        })
    }

    /// Derived state after an edit, as a reload would build it: `Off` markers, children's
    /// places, then each module for the entities `ids` (`created` when they are new).
    fn settle(&mut self, ids: &[u64], created: bool) -> crate::Result<()> {
        let Sim { world, modules, .. } = &mut *self.sim;
        settle_world(world, modules, ids, created)
    }
}

/// Derived state after entities were created, changed or deleted between ticks, as a reload
/// would build it: `Off` markers, children's places, then each module for the entities `ids`
/// (`created` when they are new). Shared by live edits and added scenes (decision 0349).
pub(crate) fn settle_world(
    world: &mut World,
    modules: &crate::Modules,
    ids: &[u64],
    created: bool,
) -> crate::Result<()> {
    let kept = world.get_resource::<OffChanges>().map_or(0, |c| c.switched.len());
    active::refresh(world);
    // A new entity is not a switch: it starts off, as after a reload.
    if created && let Some(mut c) = world.get_resource_mut::<OffChanges>() {
        let mut at = 0;
        c.switched.retain(|(id, _)| {
            at += 1;
            at <= kept || !ids.contains(id)
        });
    }
    hierarchy::place_loaded(world)?;
    for m in modules.iter() {
        m.edited(world, ids)?;
    }
    Ok(())
}

/// How a running world took a newer version of its scene (decision 0730).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Followed {
    /// Nothing differs.
    Same,
    /// This many entities and resources were changed in place; everything else kept its
    /// runtime state.
    InPlace(usize),
    /// Some change needed the whole world built again ([`Sim::reload_scene`]: tick, RNG and
    /// event log kept).
    Reloaded,
}

/// Brings a running world from scene `old` to scene `new`, for a scene file that someone else
/// (an agent, an editor) changes while the game runs. Each entity and resource that differs
/// between the two goes in through [`LiveWorld`], so entities nobody touched keep their
/// runtime state (a moved player, a body in flight). When any change cannot be made in place
/// the world is reloaded from `new` instead. `new` is checked whole first, so a scene that does
/// not load leaves the world exactly as it was and returns the error.
pub fn follow(sim: &mut Sim, old: &Scene, new: &Scene) -> crate::Result<Followed> {
    if old == new {
        return Ok(Followed::Same);
    }
    crate::scene::validate(new, &sim.registry, None)?;
    let mut ids = LiveIds::of(&mut sim.world);
    let taken = in_place(&mut LiveWorld::new(sim, &mut ids), old, new);
    match taken {
        Some(n) => Ok(Followed::InPlace(n)),
        None => {
            sim.reload_scene(new)?;
            Ok(Followed::Reloaded)
        }
    }
}

/// Every difference from `old` to `new` through `live`; the count, or `None` at the first one
/// it does not take (earlier ones stay; the caller reloads).
fn in_place(live: &mut LiveWorld, old: &Scene, new: &Scene) -> Option<usize> {
    let mut n = 0;
    for (name, value) in &new.resources {
        if old.resources.get(name) != Some(value) {
            live.set_resource(name, value)?;
            n += 1;
        }
    }
    for name in old.resources.keys().filter(|k| !new.resources.contains_key(*k)) {
        live.remove_resource(name)?;
        n += 1;
    }
    let before: BTreeMap<u64, &SceneEntity> = old.entities.iter().map(|e| (e.id, e)).collect();
    let after: BTreeMap<u64, &SceneEntity> = new.entities.iter().map(|e| (e.id, e)).collect();
    // Highest ids first: children are usually made after their parents, and a parent that
    // goes with its child is refused while the child still refers to it.
    for id in before.keys().rev().filter(|id| !after.contains_key(*id)) {
        live.delete(*id)?;
        n += 1;
    }
    for (id, e) in &after {
        match before.get(id) {
            None => {
                live.create(e)?;
            }
            Some(b) if b != e => {
                live.replace(e)?;
            }
            Some(_) => continue,
        }
        n += 1;
    }
    Some(n)
}

/// Sets or takes away an entity's name.
fn name_entity(world: &mut World, e: Entity, name: Option<&str>) {
    let mut ent = world.entity_mut(e);
    match name {
        Some(n) => {
            ent.insert(SceneName(n.to_string()));
        }
        None => {
            ent.remove::<SceneName>();
        }
    }
}

/// One entity as scene data, the way [`crate::scene::extract`] writes it.
fn read(world: &World, registry: &crate::Registry, id: u64, e: Entity) -> SceneEntity {
    let components = registry
        .of_kind(Kind::Component)
        .filter_map(|entry| {
            let v = entry.get(world, Some(e))?;
            Some((entry.name.to_string(), registry.to_json(v.as_partial_reflect())))
        })
        .collect();
    SceneEntity {
        id,
        name: world.get::<SceneName>(e).map(|n| n.0.clone()),
        components,
    }
}

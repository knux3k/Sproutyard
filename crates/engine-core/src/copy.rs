//! Copying entities with fresh scene ids (decision 0345): the one helper prefabs use, at edit
//! time on a `Scene` and at play time in a [`World`], and that scene composition (CORE-5)
//! reuses. Every [`SceneRef`] inside a copied value is found through reflection and moved to
//! the copy's id, so a copy never points back into the original.
//!
//! Ids handed out at play time come from [`SpawnIds`], a saved resource, so they are the same
//! on every run and after save and load, and an id is never used twice.

use crate::builtin::SceneRef;
use crate::error::{Diagnostic, Errors, Result, codes};
use crate::game_data::{GameData, GamePart, GameTypes, STORE, part_to_json};
use crate::registry::{Kind, Registry, TypeEntry};
use crate::scene::{SceneEntity, SceneId, SceneName};
use bevy_ecs::prelude::*;
use bevy_reflect::{PartialReflect, Reflect, ReflectMut};
use serde_json::Value;
use std::collections::BTreeMap;

/// The next scene id for entities spawned while the game runs (by scripts or by Rust code).
/// Added the first time something spawns or destroys an entity; ids are never reused, so an id
/// kept in game state can never point at a newer entity.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SpawnIds {
    /// The id the next spawned entity takes (at least one past the largest live id).
    pub next: u64,
}

/// Takes `count` unused ids and returns the first. `max_live` is the largest scene id in the
/// world (the caller often knows it; [`max_scene_id`] finds it).
pub fn take_ids(world: &mut World, count: u64, max_live: u64) -> u64 {
    let next = world.get_resource::<SpawnIds>().map_or(0, |s| s.next);
    let first = next.max(max_live + 1);
    world.insert_resource(SpawnIds { next: first + count });
    first
}

/// Spawns an empty scene entity for Rust game code (decision 0354): a fresh id from
/// [`SpawnIds`], the counter scripts and prefabs use too, so ids from both never meet, also in
/// a build without scripts. `name` becomes its [`SceneName`]. Insert components on the
/// returned entity; it is saved, hashed and found by scripts like any scene entity.
///
/// Visits every scene entity to find the largest id (an entity added by an edit may sit above
/// the counter). To spawn many in one tick, take a block with [`take_ids`] instead.
pub fn spawn_scene_entity(world: &mut World, name: Option<&str>) -> (Entity, SceneId) {
    let max_live = max_scene_id(world);
    let id = SceneId(take_ids(world, 1, max_live));
    let mut ent = world.spawn(id);
    if let Some(n) = name {
        ent.insert(SceneName(n.to_owned()));
    }
    (ent.id(), id)
}

/// The largest scene id in `world` (0 when there is none). Visits every scene entity.
pub fn max_scene_id(world: &mut World) -> u64 {
    let mut q = world.query::<&SceneId>();
    q.iter(world).map(|id| id.0).max().unwrap_or(0)
}

/// Moves every [`SceneRef`] in `value` through `map`. `Err(id)` names the first reference
/// with no entry; `value` may then be partly changed.
pub fn remap_reflect(
    value: &mut dyn PartialReflect,
    map: &BTreeMap<u64, u64>,
) -> std::result::Result<(), u64> {
    if let Some(r) = value.try_downcast_mut::<SceneRef>() {
        r.0 = *map.get(&r.0).ok_or(r.0)?;
        return Ok(());
    }
    match value.reflect_mut() {
        ReflectMut::Struct(s) => {
            for i in 0..s.field_len() {
                if let Some(f) = s.field_at_mut(i) {
                    remap_reflect(f, map)?;
                }
            }
        }
        ReflectMut::TupleStruct(s) => {
            for i in 0..s.field_len() {
                if let Some(f) = s.field_mut(i) {
                    remap_reflect(f, map)?;
                }
            }
        }
        ReflectMut::Tuple(t) => {
            for i in 0..t.field_len() {
                if let Some(f) = t.field_mut(i) {
                    remap_reflect(f, map)?;
                }
            }
        }
        ReflectMut::List(l) => {
            for i in 0..l.len() {
                if let Some(f) = l.get_mut(i) {
                    remap_reflect(f, map)?;
                }
            }
        }
        ReflectMut::Array(a) => {
            for i in 0..a.len() {
                if let Some(f) = a.get_mut(i) {
                    remap_reflect(f, map)?;
                }
            }
        }
        ReflectMut::Map(m) => {
            // `retain` is the trait's only way to reach every value mutably; it keeps them all.
            let mut bad = None;
            m.retain(&mut |_, f| {
                if bad.is_none()
                    && let Err(id) = remap_reflect(f, map)
                {
                    bad = Some(id);
                }
                true
            });
            if let Some(id) = bad {
                return Err(id);
            }
        }
        ReflectMut::Enum(e) => {
            for i in 0..e.field_len() {
                if let Some(f) = e.field_at_mut(i) {
                    remap_reflect(f, map)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// One component value checked against its type. A component the game declares in its
/// `components.json` (decision 0365) has no type of its own: its value is the [`GamePart`]
/// that goes into the entity's one [`GameData`] store.
enum Typed<'r> {
    Own(&'r TypeEntry, Box<dyn Reflect>),
    Declared(GamePart),
}

impl Typed<'_> {
    fn value(&self) -> &dyn PartialReflect {
        match self {
            Typed::Own(_, v) => v.as_partial_reflect(),
            Typed::Declared(p) => p,
        }
    }

    fn value_mut(&mut self) -> &mut dyn PartialReflect {
        match self {
            Typed::Own(_, v) => v.as_partial_reflect_mut(),
            Typed::Declared(p) => p,
        }
    }

    fn to_json(&self, registry: &Registry) -> Value {
        match self {
            Typed::Own(_, v) => registry.to_json(v.as_partial_reflect()),
            Typed::Declared(p) => part_to_json(p),
        }
    }
}

/// `game` holds the game's declared components; `owner` (the entity's old id) is only used in
/// errors.
fn typed<'r>(
    registry: &'r Registry,
    game: &GameTypes,
    name: &str,
    value: &Value,
    owner: u64,
) -> Result<Typed<'r>> {
    if let Some(decl) = game.get(name) {
        return decl.read(value).map(Typed::Declared).map_err(|problems| {
            Errors(
                problems
                    .into_iter()
                    .map(|p| {
                        let d = Diagnostic::error(p.code, p.message)
                            .entity(owner)
                            .component(name)
                            .fix(p.fix);
                        match p.field {
                            Some(f) => d.field(f),
                            None => d,
                        }
                    })
                    .collect(),
            )
        });
    }
    let Some(entry) = registry.get(name).filter(|e| e.kind == Kind::Component) else {
        return Err(Diagnostic::error(
            codes::SCENE_UNKNOWN_COMPONENT,
            format!("unknown component `{name}`"),
        )
        .entity(owner)
        .component(name)
        .into());
    };
    match registry.from_json(entry, value) {
        Ok(boxed) => Ok(Typed::Own(entry, boxed)),
        Err(e) => Err(Diagnostic::error(
            codes::SCENE_FIELD_TYPE,
            format!("`{name}` has a wrong value: {e}"),
        )
        .entity(owner)
        .component(name)
        .into()),
    }
}

/// [`typed`] with the value's references moved through `map`.
fn typed_copy<'r>(
    registry: &'r Registry,
    game: &GameTypes,
    name: &str,
    value: &Value,
    map: &BTreeMap<u64, u64>,
    owner: u64,
) -> Result<Typed<'r>> {
    let mut v = typed(registry, game, name, value, owner)?;
    remap_reflect(v.value_mut(), map).map_err(|id| outside(name, owner, id))?;
    Ok(v)
}

/// The components of `e`, each checked against its type and with its references moved through
/// `map`, ready for [`TypeEntry::insert`]. Those the game declares come as the entity's one
/// [`GameData`] store. The caller owns the values.
pub fn typed_components<'r>(
    registry: &'r Registry,
    game: &GameTypes,
    e: &SceneEntity,
    map: &BTreeMap<u64, u64>,
) -> Result<Vec<(&'r TypeEntry, Box<dyn Reflect>)>> {
    let mut out = Vec::with_capacity(e.components.len());
    let mut store = GameData::default();
    for (name, value) in &e.components {
        match typed_copy(registry, game, name, value, map, e.id)? {
            Typed::Own(entry, v) => out.push((entry, v)),
            Typed::Declared(part) => store.set(part),
        }
    }
    if !store.parts.is_empty()
        && let Some(entry) = registry.get(STORE)
    {
        out.push((entry, Box::new(store)));
    }
    Ok(out)
}

/// A component value in canonical form (through its type, so `1` for an `f32` becomes `1.0`),
/// references unchanged.
pub fn canonical_value(registry: &Registry, name: &str, value: &Value, owner: u64) -> Result<Value> {
    Ok(typed(registry, registry.game(), name, value, owner)?.to_json(registry))
}

/// [`canonical_value`] with its references moved through `map`.
pub fn remap_value(
    registry: &Registry,
    name: &str,
    value: &Value,
    map: &BTreeMap<u64, u64>,
    owner: u64,
) -> Result<Value> {
    Ok(typed_copy(registry, registry.game(), name, value, map, owner)?.to_json(registry))
}

fn outside(name: &str, owner: u64, id: u64) -> Errors {
    Diagnostic::error(
        codes::PREFAB_OUTSIDE_REF,
        format!("`{name}` of entity {owner} refers to entity {id}, which is not among the entities copied"),
    )
    .entity(owner)
    .component(name)
    .fix("copy the entity it refers to as well, or remove the reference first")
    .into()
}

/// Every entity id that a component value refers to, in field order (through its type, so
/// only [`SceneRef`] fields count). Used to keep entities that refer to each other together.
pub fn refs_of(registry: &Registry, name: &str, value: &Value, owner: u64) -> Result<Vec<u64>> {
    let v = typed(registry, registry.game(), name, value, owner)?;
    let mut out = Vec::new();
    crate::scene::collect_refs(v.value(), &mut out);
    Ok(out)
}

/// `value`, a component or resource named `name`, with every reference that `moved` names
/// moved to its new id; other references stay as they are (decision 0659: a scene merge
/// renumbers one side's new entities). `Ok(None)` when no reference moves, so the value is
/// kept byte for byte, or when `name` is not a type the registry knows (its references cannot
/// be found; the caller says so). A moved value comes back in canonical form.
pub fn renumber_value(
    registry: &Registry,
    name: &str,
    value: &Value,
    moved: &BTreeMap<u64, u64>,
) -> Result<Option<Value>> {
    let mut v = if registry.game().get(name).is_some() {
        typed(registry, registry.game(), name, value, 0)?
    } else {
        // Resources too, so not through [`typed`].
        let Some(entry) = registry.get(name) else {
            return Ok(None);
        };
        let boxed = registry.from_json(entry, value).map_err(|e| {
            Errors::from(
                Diagnostic::error(
                    codes::SCENE_FIELD_TYPE,
                    format!("`{name}` has a wrong value: {e}"),
                )
                .component(name),
            )
        })?;
        Typed::Own(entry, boxed)
    };
    let mut refs = Vec::new();
    crate::scene::collect_refs(v.value(), &mut refs);
    if !refs.iter().any(|r| moved.contains_key(r)) {
        return Ok(None);
    }
    // `remap_reflect` wants an entry for every reference: the ones that stay map to themselves.
    let full: BTreeMap<u64, u64> = refs
        .iter()
        .map(|r| (*r, moved.get(r).copied().unwrap_or(*r)))
        .collect();
    // Every reference found is in `full`, so the walk cannot stop early.
    remap_reflect(v.value_mut(), &full).map_err(|id| outside(name, 0, id))?;
    Ok(Some(v.to_json(registry)))
}

/// The ids `first_id`, `first_id + 1`, ... given to `entities` in order.
pub fn id_map(entities: &[SceneEntity], first_id: u64) -> BTreeMap<u64, u64> {
    entities
        .iter()
        .zip(first_id..)
        .map(|(e, id)| (e.id, id))
        .collect()
}

/// Copies `entities` (as data) to the ids `first_id`, `first_id + 1`, ... in order, with every
/// reference moved to the copies. A reference to an entity that is not copied is refused
/// (`prefab.outside_ref`), as is a value of the wrong type.
pub fn copy_entities(
    entities: &[SceneEntity],
    first_id: u64,
    registry: &Registry,
) -> Result<Vec<SceneEntity>> {
    let map = id_map(entities, first_id);
    let mut out = Vec::with_capacity(entities.len());
    for (e, id) in entities.iter().zip(first_id..) {
        let mut components = BTreeMap::new();
        for (name, value) in &e.components {
            components.insert(name.clone(), remap_value(registry, name, value, &map, e.id)?);
        }
        out.push(SceneEntity {
            id,
            name: e.name.clone(),
            components,
        });
    }
    Ok(out)
}

/// Spawns `entities` into `world` with ids from [`SpawnIds`] (`max_live` as in [`take_ids`]),
/// references moved to the copies. Every value is checked before anything is spawned, so a
/// refused copy leaves the world as it was. Returns each new id with its entity, in order.
pub fn spawn_entities(
    world: &mut World,
    registry: &Registry,
    entities: &[SceneEntity],
    max_live: u64,
) -> Result<Vec<(u64, Entity)>> {
    // The world's own list: a script host's registry does not hold the game's. A clone of one
    // shared pointer, so that the world can be changed below.
    let game = match world.get_resource::<GameTypes>() {
        Some(g) => g.clone(),
        None => registry.game().clone(),
    };
    // Ids are only taken once every value is known to be good.
    let next = world.get_resource::<SpawnIds>().map_or(0, |s| s.next);
    let first = next.max(max_live + 1);
    let map = id_map(entities, first);
    let mut typed = Vec::with_capacity(entities.len());
    for e in entities {
        typed.push(typed_components(registry, &game, e, &map)?);
    }
    take_ids(world, entities.len() as u64, max_live);
    let mut out = Vec::with_capacity(entities.len());
    for ((e, values), id) in entities.iter().zip(typed).zip(first..) {
        let mut ent = world.spawn(SceneId(id));
        if let Some(n) = &e.name {
            ent.insert(SceneName(n.clone()));
        }
        let entity = ent.id();
        for (entry, value) in values {
            entry.insert(world, Some(entity), value).map_err(|err| {
                Errors::from(Diagnostic::error(
                    codes::SCENE_INSERT,
                    format!("cannot insert `{}`: {err}", entry.name),
                ))
            })?;
        }
        out.push((id, entity));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ent(id: u64, comps: Value) -> SceneEntity {
        SceneEntity {
            id,
            name: Some(format!("e{id}")),
            components: comps
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }
    }

    #[test]
    fn copies_move_every_reference_and_refuse_outside_ones() {
        let r = crate::default_registry();
        let a = ent(4, json!({"Position": {"x": 1, "y": 2, "z": 3}}));
        let b = ent(9, json!({"Follow": {"target": 4, "gain": 2.0}}));
        let out = copy_entities(&[a.clone(), b.clone()], 100, &r).unwrap();
        assert_eq!(out[0].id, 100);
        assert_eq!(out[1].id, 101);
        assert_eq!(out[1].components["Follow"]["target"], json!(100));
        let err = copy_entities(&[b], 100, &r).unwrap_err();
        assert_eq!(err.0[0].code, codes::PREFAB_OUTSIDE_REF);
    }

    #[test]
    fn spawned_copies_take_ids_from_spawn_ids_and_never_reuse_them() {
        let r = crate::default_registry();
        let mut w = World::new();
        r.init_world(&mut w);
        let a = ent(1, json!({"Position": {"x": 0, "y": 0, "z": 0}}));
        let b = ent(2, json!({"Follow": {"target": 1, "gain": 1.0}}));
        let first = spawn_entities(&mut w, &r, &[a.clone(), b.clone()], 7).unwrap();
        assert_eq!(first.iter().map(|x| x.0).collect::<Vec<_>>(), [8, 9]);
        let f = w.get::<crate::builtin::Follow>(first[1].1).unwrap();
        assert_eq!(f.target, SceneRef(8));
        let again = spawn_entities(&mut w, &r, &[a], 0).unwrap();
        assert_eq!(again[0].0, 10);
        // A refused copy spawns nothing and takes no ids.
        let before = w.entities().len();
        assert!(spawn_entities(&mut w, &r, &[b], 0).is_err());
        assert_eq!(w.entities().len(), before);
        assert_eq!(w.resource::<SpawnIds>().next, 11);
    }

    #[test]
    fn spawn_scene_entity_shares_the_counter_and_never_reuses_an_id() {
        let r = crate::default_registry();
        let mut w = World::new();
        r.init_world(&mut w);
        w.spawn(SceneId(5));
        let (e, id) = spawn_scene_entity(&mut w, Some("crate"));
        assert_eq!(id, SceneId(6));
        assert_eq!(w.get::<SceneName>(e).map(|n| n.0.as_str()), Some("crate"));
        // Prefab copies take the next id after it, then the helper after them.
        let a = ent(1, json!({"Position": {"x": 0, "y": 0, "z": 0}}));
        let copied = spawn_entities(&mut w, &r, &[a], 0).unwrap();
        assert_eq!(copied[0].0, 7);
        w.despawn(e);
        assert_eq!(spawn_scene_entity(&mut w, None).1, SceneId(8));
        assert_eq!(w.resource::<SpawnIds>().next, 9);
    }
}

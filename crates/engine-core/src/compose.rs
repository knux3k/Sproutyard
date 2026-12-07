//! Scene composition (decisions 0348 and 0349): state that survives a scene change, and
//! scenes added to and removed from the running one.
//!
//! [`GameState`] is a resource holding one JSON object. [`Sim`](crate::Sim) carries it from
//! the old world into the new one when a [`SceneChange`](crate::module::SceneChange) loads,
//! so a score or the level reached outlives the level.
//!
//! [`SceneAdd`] and [`SceneRemove`] are requests, honoured right after the tick that leaves
//! them, like a scene change. An added scene's entities get fresh ids from
//! [`SpawnIds`](crate::copy::SpawnIds) (the counter scripts and prefabs use), references moved
//! to the copies, and a [`FromScene`] marker naming the request's tag; modules follow them as
//! they follow a live edit's new entities, so nothing that already runs is built again. A
//! removal deletes every entity with that tag, and their children.
//!
//! All four types are opt-in: a world without them computes what it computed before.

use crate::builtin::SimClock;
use crate::copy;
use crate::error::Errors;
use crate::hierarchy::ChildOf;
use crate::module::{EventLog, Modules};
use crate::registry::Registry;
use crate::scene::{self, SceneId, SceneName};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The largest `GameState` text the value rule accepts. Game state is a few hundred values
/// (a score, flags, the level reached); bulk data belongs in components.
pub const GAME_STATE_MAX_BYTES: usize = 1 << 20;

/// Values a game keeps across scene changes (decision 0348): `data` is the text of one JSON
/// object, e.g. `{"level":2,"score":120}`. Kept in one canonical form (keys sorted, no
/// spaces) by its value rule, so equal values hash the same. Scripts use
/// `engine.game.get(key)` and `engine.game.set(key, value)`; Rust code [`GameState::get`]
/// and [`GameState::set`]. A scene change keeps the running world's value; a new file's own
/// value is used only when the world had none.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Eq)]
pub struct GameState {
    pub data: String,
}

impl Default for GameState {
    fn default() -> Self {
        Self { data: "{}".into() }
    }
}

impl GameState {
    /// The value under `key`, or `None` (also when `data` is not an object, which the value
    /// rule never lets in).
    pub fn get(&self, key: &str) -> Option<Value> {
        match serde_json::from_str::<Value>(&self.data) {
            Ok(Value::Object(mut map)) => map.remove(key),
            _ => None,
        }
    }

    /// Writes `value` under `key`; `Value::Null` deletes the key. The text stays canonical.
    /// Refused (state unchanged) when the result would pass [`GAME_STATE_MAX_BYTES`].
    pub fn set(&mut self, key: &str, value: Value) -> std::result::Result<(), String> {
        let mut map = object_of(&self.data)?;
        if value.is_null() {
            map.remove(key);
        } else {
            map.insert(key.to_owned(), value);
        }
        self.data = canonical(map)?;
        Ok(())
    }
}

/// The object in `text`; empty text is an empty object.
fn object_of(text: &str) -> std::result::Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err("`data` must be the text of a JSON object, e.g. {\"score\":0}".into()),
        Err(e) => Err(format!("`data` is not JSON: {e}")),
    }
}

/// `map` as compact text. serde_json's map is ordered by key (the workspace does not turn on
/// `preserve_order`), so this is the canonical form.
fn canonical(map: Map<String, Value>) -> std::result::Result<String, String> {
    let text = Value::Object(map).to_string();
    if text.len() > GAME_STATE_MAX_BYTES {
        return Err(format!(
            "game state is {} bytes, over the {GAME_STATE_MAX_BYTES} byte limit; keep bulk data in components",
            text.len()
        ));
    }
    Ok(text)
}

/// The value rule for `GameState` (see [`crate::registry::CheckFn`]).
pub fn check(value: &mut dyn Reflect) -> std::result::Result<(), String> {
    let Some(state) = value.downcast_mut::<GameState>() else {
        return Err("a value of another type was given for `GameState`".to_string());
    };
    let map = object_of(&state.data)?;
    state.data = canonical(map)?;
    Ok(())
}

/// One scene to add: a scene file (absolute, or relative to the running scene's folder) and
/// the tag its entities get in [`FromScene`]. An empty tag means the path.
#[derive(Reflect, Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneAddRequest {
    pub path: String,
    pub tag: String,
}

/// A game's request to add scenes to the running one (decision 0349), honoured in order right
/// after the tick that leaves it, then emptied. Resources in an added file are ignored (one
/// `scene_add_resources_ignored` event names them). Scripts: `engine.addScene(path, tag)`.
#[derive(Resource, Reflect, Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneAdd {
    pub list: Vec<SceneAddRequest>,
}

/// A game's request to delete every entity an added scene brought (by [`FromScene`] tag),
/// with their children, right after the tick that leaves it; then emptied. Scripts:
/// `engine.removeScene(tag)`.
#[derive(Resource, Reflect, Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneRemove {
    pub tags: Vec<String>,
}

/// Marks an entity that an added scene brought: the tag of its [`SceneAdd`] request. Saved
/// and hashed, so a removal after a load finds the same entities.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq, Eq)]
pub struct FromScene {
    pub tag: String,
}

/// What the end of a tick hands from the old world to the new one at a scene change.
pub(crate) struct Carried {
    game: Option<GameState>,
    adds: Vec<SceneAddRequest>,
}

/// Takes what a scene change carries out of `world`: its game state and the add requests of
/// this tick (removals go with the old scene's entities). [`put_back`] undoes it.
pub(crate) fn take_carried(world: &mut World) -> Carried {
    Carried {
        game: world.remove_resource::<GameState>(),
        adds: world
            .get_resource_mut::<SceneAdd>()
            .map(|mut a| std::mem::take(&mut a.list))
            .unwrap_or_default(),
    }
}

/// Puts [`take_carried`]'s values back into the world they came from (the change failed).
pub(crate) fn put_back(world: &mut World, carried: Carried) {
    if let Some(g) = carried.game {
        world.insert_resource(g);
    }
    if !carried.adds.is_empty() {
        world.get_resource_or_insert_with(SceneAdd::default).list = carried.adds;
    }
}

/// Puts carried values into the new world: the game state replaces the file's own, and the
/// carried add requests run after the file's own.
pub(crate) fn carry_into(world: &mut World, carried: Carried) {
    if let Some(g) = carried.game {
        world.insert_resource(g);
    }
    if !carried.adds.is_empty() {
        world
            .get_resource_or_insert_with(SceneAdd::default)
            .list
            .extend(carried.adds);
    }
}

/// Honours the removal, then the add requests left in `world`. `dir` is the running scene's
/// folder. Each request logs one event: `scene_removed`, `scene_added` or `scene_add_failed`.
pub(crate) fn apply_requests(world: &mut World, registry: &Registry, modules: &Modules, dir: &Path) {
    let tags = world
        .get_resource_mut::<SceneRemove>()
        .map(|mut r| std::mem::take(&mut r.tags))
        .unwrap_or_default();
    if !tags.is_empty() {
        remove_tagged(world, modules, &tags);
    }
    let adds = world
        .get_resource_mut::<SceneAdd>()
        .map(|mut a| std::mem::take(&mut a.list))
        .unwrap_or_default();
    for req in adds {
        let tag = if req.tag.is_empty() {
            req.path.clone()
        } else {
            req.tag
        };
        match add_scene(world, registry, modules, dir, &req.path, &tag) {
            Ok((first, count)) => log(
                world,
                "scene_added",
                serde_json::json!({ "path": req.path, "tag": tag, "first": first, "count": count }),
            ),
            Err(error) => log(
                world,
                "scene_add_failed",
                serde_json::json!({ "path": req.path, "tag": tag, "error": error }),
            ),
        }
    }
}

fn log(world: &mut World, kind: &str, detail: Value) {
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if let Some(mut events) = world.get_resource_mut::<EventLog>() {
        events.push(tick, kind, None, None, detail);
    }
}

/// Adds the scene file `path` with tag `tag`; gives the first new id and the entity count.
/// On any error the world is as it was (ids not taken), and the error is the message.
fn add_scene(
    world: &mut World,
    registry: &Registry,
    modules: &Modules,
    dir: &Path,
    path: &str,
    tag: &str,
) -> std::result::Result<(u64, usize), String> {
    let file = if Path::new(path).is_absolute() {
        Path::new(path).to_path_buf()
    } else {
        dir.join(path)
    };
    let text = engine_host::files::read_to_string(&file).map_err(|e| format!("cannot read `{path}`: {e}"))?;
    let parsed = scene::parse(&text).map_err(|e| first_problem(&e.with_file(path)))?;
    // Checked once, then copied from the checked values: typing every value is the costly
    // part of an add (reflection), so it is not done a second time for the copy.
    let valid =
        scene::validate(&parsed, registry, Some(&text)).map_err(|e| first_problem(&e.with_file(path)))?;
    if !parsed.resources.is_empty() {
        let names: Vec<&String> = parsed.resources.keys().collect();
        log(
            world,
            "scene_add_resources_ignored",
            serde_json::json!({ "path": path, "tag": tag, "resources": names }),
        );
    }
    let mut entities = valid.into_entities();
    let ids_before = world.get_resource::<copy::SpawnIds>().copied();
    let max_live = copy::max_scene_id(world);
    // The ids are taken only once the copy is known to be good (as `copy::spawn_entities`).
    let first = ids_before.map_or(0, |s| s.next).max(max_live + 1);
    let map: BTreeMap<u64, u64> = entities.iter().zip(first..).map(|(e, id)| (e.0, id)).collect();
    // A file that passed validation refers only to its own entities, so every reference has
    // an entry; a miss would be an engine fault, refused like a bad file.
    for (old, _, comps) in &mut entities {
        for (entry, value) in comps.iter_mut() {
            copy::remap_reflect(value.as_partial_reflect_mut(), &map).map_err(|id| {
                format!(
                    "`{}` of entity {old} refers to entity {id}, outside the file",
                    entry.name
                )
            })?;
        }
    }
    copy::take_ids(world, entities.len() as u64, max_live);
    let marker = FromScene { tag: tag.to_owned() };
    let mut spawned: Vec<Entity> = Vec::with_capacity(entities.len());
    let mut failed = None;
    for ((_, name, comps), id) in entities.into_iter().zip(first..) {
        let mut ent = world.spawn((SceneId(id), marker.clone()));
        if let Some(n) = name {
            ent.insert(SceneName(n));
        }
        let entity = ent.id();
        spawned.push(entity);
        for (entry, value) in comps {
            if let Err(e) = entry.insert(world, Some(entity), value) {
                failed = Some(format!("cannot insert `{}`: {e}", entry.name));
                break;
            }
        }
        if failed.is_some() {
            break;
        }
    }
    let ids: Vec<u64> = (first..first + spawned.len() as u64).collect();
    let settled = match failed {
        Some(e) => Err(e),
        None => crate::live_edit::settle_world(world, modules, &ids, true)
            .map_err(|e| first_problem(&e.with_file(path))),
    };
    if let Err(e) = settled {
        // Undone: the copies go, modules see them gone as after a script's destroy, and the
        // ids are handed out again.
        for entity in spawned {
            world.despawn(entity);
        }
        match ids_before {
            Some(s) => world.insert_resource(s),
            None => {
                world.remove_resource::<copy::SpawnIds>();
            }
        }
        let _ = crate::live_edit::settle_world(world, modules, &[], false);
        return Err(e);
    }
    Ok((ids.first().copied().unwrap_or(0), ids.len()))
}

fn first_problem(e: &Errors) -> String {
    e.0.first()
        .map_or_else(String::new, |d| format!("{}: {}", d.code, d.message))
}

/// Deletes every entity whose [`FromScene`] tag is in `tags`, and their descendants through
/// [`ChildOf`]; logs `scene_removed` with the count per tag.
fn remove_tagged(world: &mut World, modules: &Modules, tags: &[String]) {
    let wanted: BTreeSet<&str> = tags.iter().map(String::as_str).collect();
    let mut q = world.query::<(Entity, &SceneId, Option<&FromScene>, Option<&ChildOf>)>();
    let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut entity_of: BTreeMap<u64, Entity> = BTreeMap::new();
    // Per tag, the ids it marks; an entity under two tags' parents counts once, for its own.
    let mut marked: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    for (e, id, from, child) in q.iter(world) {
        entity_of.insert(id.0, e);
        if let Some(c) = child {
            children.entry(c.parent.0).or_default().push(id.0);
        }
        if let Some(t) = from.and_then(|f| wanted.get(f.tag.as_str())) {
            marked.entry(t).or_default().push(id.0);
        }
    }
    let mut gone: BTreeSet<u64> = BTreeSet::new();
    let mut counts: Vec<(String, usize)> = Vec::with_capacity(tags.len());
    for tag in tags {
        let mut stack: Vec<u64> = marked.get(tag.as_str()).cloned().unwrap_or_default();
        let before = gone.len();
        while let Some(id) = stack.pop() {
            if gone.insert(id)
                && let Some(kids) = children.get(&id)
            {
                stack.extend(kids);
            }
        }
        counts.push((tag.clone(), gone.len() - before));
    }
    for id in &gone {
        if let Some(e) = entity_of.get(id) {
            world.despawn(*e);
        }
    }
    if !gone.is_empty() {
        let _ = crate::live_edit::settle_world(world, modules, &[], false);
    }
    for (tag, count) in counts {
        log(
            world,
            "scene_removed",
            serde_json::json!({ "tag": tag, "count": count }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_state_text_is_canonical_and_an_object() {
        let r = crate::default_registry();
        let v = r
            .value_from_json::<GameState>(
                "GameState",
                &serde_json::json!({ "data": "{ \"b\": 1, \"a\": [2] }" }),
            )
            .unwrap();
        assert_eq!(v.data, r#"{"a":[2],"b":1}"#);
        let empty = r
            .value_from_json::<GameState>("GameState", &serde_json::json!({ "data": "" }))
            .unwrap();
        assert_eq!(empty.data, "{}");
        for bad in ["[1]", "3", "{nope"] {
            assert!(
                r.value_from_json::<GameState>("GameState", &serde_json::json!({ "data": bad }))
                    .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn get_and_set_keep_the_text_canonical() {
        let mut g = GameState::default();
        g.set("score", serde_json::json!(5)).unwrap();
        g.set("level", serde_json::json!("two")).unwrap();
        assert_eq!(g.data, r#"{"level":"two","score":5}"#);
        assert_eq!(g.get("score"), Some(serde_json::json!(5)));
        g.set("score", Value::Null).unwrap();
        assert_eq!(g.data, r#"{"level":"two"}"#);
        assert_eq!(g.get("score"), None);
        let big = "x".repeat(GAME_STATE_MAX_BYTES);
        assert!(g.set("big", Value::String(big)).is_err());
        assert_eq!(g.data, r#"{"level":"two"}"#, "a refused set changes nothing");
    }
}

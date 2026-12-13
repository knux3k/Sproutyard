//! Prefabs (decisions 0345 to 0347): a shared template of entities kept in its own file, and
//! the markers that tie placed copies to it.
//!
//! Scenes stay flat. A copy is ordinary scene entities, each with a [`PrefabLink`] naming the
//! file, its entity in the file (`key`) and the copy's root; nothing is expanded at load, so
//! saves, snapshots, hashes and reload treat copies like any other entity. Operations in the
//! agent crate keep copies and files in step (`prefab_sync`, `prefab_apply`).
//!
//! A file, `*.prefab.json`:
//!
//! ```json
//! { "format": "marionette.prefab", "version": 1,
//!   "entities": [ { "id": 1, "name": "crate", "components": { ... } }, ... ] }
//! ```
//!
//! Entities have the scene entity shape with ids local to the file; the first is the root and
//! references point at local ids. An entity of a file may itself carry a `PrefabLink` to
//! another file (nesting): its components then follow that file, except those it owns.
//!
//! While a game runs, [`PrefabSet`] names the files it may spawn; they are read when the scene
//! loads into [`PrefabCache`], and [`spawn`] makes copies with ids from
//! [`crate::copy::SpawnIds`].

use crate::builtin::SceneRef;
use crate::copy;
use crate::error::{Diagnostic, Errors, Result, codes};
use crate::module::SceneDir;
use crate::registry::Registry;
use crate::scene::{self, Scene, SceneEntity};
use crate::spatial::Transform;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Component as PathPart, Path, PathBuf};

pub const FORMAT: &str = "marionette.prefab";
pub const VERSION: u64 = 1;
/// File name ending of prefab files.
pub const EXT: &str = ".prefab.json";
/// Components a copy's root always owns: where the copy is and what it hangs from.
pub const ROOT_OWNED: [&str; 2] = ["Transform", "ChildOf"];
/// Most nested files in one chain (a guard against very deep, not cyclic, nesting).
const MAX_DEPTH: usize = 16;

/// Marks a scene entity as part of a prefab copy. `prefab` is the file (relative to the scene's
/// folder, or to the folder of the prefab file that holds this marker), `key` the entity's id in
/// that file, `root` the scene id of the copy's root, and `overrides` the components this copy
/// owns: `prefab_sync` leaves those alone and edit operations add to the list. The root's
/// `Transform`, `ChildOf` and name always belong to the copy. The marker changes nothing while
/// the game runs.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct PrefabLink {
    pub prefab: String,
    pub key: u64,
    pub root: SceneRef,
    pub overrides: Vec<String>,
}

/// The prefab files a scene may spawn while it runs (`engine.spawnPrefab`, [`spawn`]), relative
/// to the scene's folder. They are read and checked when the scene loads; packaging ships them.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct PrefabSet {
    pub files: Vec<String>,
}

/// The files of [`PrefabSet`], read and resolved at load. Runtime only: rebuilt from the set on
/// every load, never saved or hashed.
#[derive(Resource, Debug, Default)]
pub struct PrefabCache {
    files: BTreeMap<String, Resolved>,
}

/// A prefab file as written: entities in file order, root first.
#[derive(Debug, Clone, PartialEq)]
pub struct PrefabFile {
    pub entities: Vec<SceneEntity>,
}

/// A prefab file with nested copies filled in from their own files: every entity's whole
/// components, canonical, with no `PrefabLink`. Root first.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub entities: Vec<SceneEntity>,
}

impl PrefabCache {
    /// The resolved file `file` of the scene's [`PrefabSet`], as the set names it.
    pub fn get(&self, file: &str) -> Option<&Resolved> {
        self.files.get(file)
    }
}

impl Resolved {
    pub fn root(&self) -> Option<&SceneEntity> {
        self.entities.first()
    }
    pub fn get(&self, key: u64) -> Option<&SceneEntity> {
        self.entities.iter().find(|e| e.id == key)
    }
}

/// The `PrefabLink` of an untyped scene entity, read without the registry. `None` when it
/// has none or the value is not a link.
pub fn link_of(e: &SceneEntity) -> Option<PrefabLink> {
    let v = e.components.get("PrefabLink")?;
    Some(PrefabLink {
        prefab: v.get("prefab")?.as_str()?.to_string(),
        key: v.get("key")?.as_u64()?,
        root: SceneRef(v.get("root")?.as_u64()?),
        overrides: v
            .get("overrides")?
            .as_array()?
            .iter()
            .filter_map(|o| o.as_str().map(str::to_string))
            .collect(),
    })
}

/// A link as the untyped value scenes hold.
pub fn link_value(link: &PrefabLink) -> Value {
    json!({
        "prefab": link.prefab,
        "key": link.key,
        "root": link.root.0,
        "overrides": link.overrides,
    })
}

impl PrefabLink {
    /// Whether the copy owns `component` on the entity with scene id `id`.
    pub fn owns(&self, component: &str, id: u64) -> bool {
        component == "PrefabLink"
            || (id == self.root.0 && ROOT_OWNED.contains(&component))
            || self.overrides.iter().any(|o| o == component)
    }
}

/// Records that the copy owns `names` on `e`, when `e` is part of a copy (edit operations call
/// this). Returns whether the marker changed.
pub fn mark_owned<'a>(e: &mut SceneEntity, names: impl IntoIterator<Item = &'a str>) -> bool {
    let Some(mut link) = link_of(e) else {
        return false;
    };
    let mut changed = false;
    for n in names {
        if !link.owns(n, e.id) {
            link.overrides.push(n.to_string());
            changed = true;
        }
    }
    if changed {
        link.overrides.sort();
        e.components.insert("PrefabLink".into(), link_value(&link));
    }
    changed
}

fn shape(msg: impl Into<String>) -> Diagnostic {
    Diagnostic::error(codes::PREFAB_SHAPE, msg)
}

/// Reads prefab text (shape only; [`check`] tests the values).
pub fn parse(text: &str) -> Result<PrefabFile> {
    parse_value(parse_json(text)?)
}

/// [`parse`] after the registry's migration steps (decision 0696), with what they changed.
pub fn parse_migrated(text: &str, registry: &Registry) -> Result<(PrefabFile, crate::migrate::Applied)> {
    let mut doc = parse_json(text)?;
    let applied = crate::migrate::apply(
        crate::migrate::FileKind::Prefab,
        &mut doc,
        &registry.migrations(),
        false,
    );
    Ok((parse_value(doc)?, applied))
}

fn parse_json(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|e| {
        Diagnostic::error(codes::PREFAB_PARSE, format!("invalid JSON: {e}"))
            .at(Some(e.line()), Some(e.column()))
            .fix("fix the JSON syntax at this position")
            .into()
    })
}

fn parse_value(doc: Value) -> Result<PrefabFile> {
    let Value::Object(root) = doc else {
        return Err(shape("a prefab file must be a JSON object").into());
    };
    let mut errs = Vec::new();
    if root.get("format").and_then(Value::as_str) != Some(FORMAT) {
        errs.push(shape("missing or wrong `format`").fix(format!("add \"format\": \"{FORMAT}\"")));
    }
    if root.get("version").and_then(Value::as_u64) != Some(VERSION) {
        errs.push(shape("unsupported prefab version").fix(format!("set \"version\": {VERSION}")));
    }
    for key in root.keys() {
        if !matches!(key.as_str(), "format" | "version" | "entities") {
            errs.push(
                shape(format!("unknown top-level key `{key}`"))
                    .fix("remove it; allowed keys are format, version, entities"),
            );
        }
    }
    let mut entities = Vec::new();
    match root.get("entities") {
        Some(Value::Array(list)) if !list.is_empty() => {
            for (i, item) in list.iter().enumerate() {
                match scene::parse_entity(item) {
                    Ok(e) => entities.push(e),
                    Err(msg) => errs.push(shape(format!("entities[{i}]: {msg}"))),
                }
            }
        }
        _ => errs
            .push(shape("missing or empty `entities` array").fix("list the entities; the first is the root")),
    }
    if errs.is_empty() {
        Ok(PrefabFile { entities })
    } else {
        Err(Errors(errs))
    }
}

/// Checks a file's values against the registry, as a scene's are (types, local references,
/// parent cycles). `text` gives line numbers.
pub fn check(file: &PrefabFile, registry: &Registry, text: Option<&str>) -> Result<()> {
    let s = Scene {
        resources: BTreeMap::new(),
        entities: file.entities.clone(),
    };
    // Line numbers point into the scene shape, whose entity list sits at the same pointer.
    scene::validate(&s, registry, text).map(|_| ())
}

/// Canonical prefab text: keys sorted, entities in file order (root first), trailing newline.
pub fn to_text(file: &PrefabFile) -> String {
    let entities: Vec<Value> = file
        .entities
        .iter()
        .map(|e| {
            let mut obj = Map::new();
            obj.insert("id".into(), json!(e.id));
            if let Some(name) = &e.name {
                obj.insert("name".into(), json!(name));
            }
            obj.insert("components".into(), json!(e.components));
            Value::Object(obj)
        })
        .collect();
    let doc = json!({ "format": FORMAT, "version": VERSION, "entities": entities });
    // A `Value` always serializes; the fallback is unused.
    let mut text = serde_json::to_string_pretty(&doc).unwrap_or_default();
    text.push('\n');
    text
}

/// `rel` joined to `base` with `.` and `..` folded away, so one file has one name in the cycle
/// check.
pub fn join(base: &Path, rel: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for part in base.join(rel).components() {
        match part {
            PathPart::CurDir => {}
            PathPart::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Reads, checks and resolves the prefab file at `path` (nested files relative to its folder).
/// `shown` names it in errors.
pub fn resolve(path: &Path, shown: &str, registry: &Registry) -> Result<Resolved> {
    let mut chain = Vec::new();
    resolve_in(path, shown, registry, &mut chain)
}

fn resolve_in(path: &Path, shown: &str, registry: &Registry, chain: &mut Vec<PathBuf>) -> Result<Resolved> {
    if chain.iter().any(|p| p == path) || chain.len() >= MAX_DEPTH {
        let names: Vec<String> = chain.iter().map(|p| p.display().to_string()).collect();
        return Err(Diagnostic::error(
            codes::PREFAB_CYCLE,
            format!(
                "prefab `{shown}` contains itself (through {})",
                names.join(" -> ")
            ),
        )
        .file(shown)
        .fix("remove the nested copy that leads back to this file")
        .into());
    }
    let text = engine_host::files::read_to_string(path).map_err(|e| {
        Errors::from(
            Diagnostic::error(
                codes::PREFAB_MISSING_FILE,
                format!("cannot read prefab `{shown}`: {e}"),
            )
            .file(shown)
            .fix("create it with prefab_create, or correct the path"),
        )
    })?;
    // Old names load through the migration steps; `project_validate` and
    // `project_upgrade` report them per file (the scene's load does not repeat them).
    let (file, _) = parse_migrated(&text, registry).map_err(|e| e.with_file(shown))?;
    check(&file, registry, Some(&text)).map_err(|e| e.with_file(shown))?;
    chain.push(path.to_path_buf());
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let out = expand(file, &dir, shown, registry, chain);
    chain.pop();
    out
}

/// Fills nested copies of `file` from their own files and makes every value canonical.
fn expand(
    file: PrefabFile,
    dir: &Path,
    shown: &str,
    registry: &Registry,
    chain: &mut Vec<PathBuf>,
) -> Result<Resolved> {
    // Nested copies, by their root's local id: the file and each member's key.
    let mut groups: BTreeMap<u64, (String, BTreeMap<u64, u64>)> = BTreeMap::new();
    for e in &file.entities {
        if let Some(l) = link_of(e) {
            let g = groups
                .entry(l.root.0)
                .or_insert_with(|| (l.prefab.clone(), BTreeMap::new()));
            if g.0 != l.prefab {
                return Err(shape(format!(
                    "entities of the nested copy rooted at {} name two files (`{}`, `{}`)",
                    l.root.0, g.0, l.prefab
                ))
                .file(shown)
                .entity(e.id)
                .into());
            }
            g.1.insert(l.key, e.id);
        }
    }
    let mut inner: BTreeMap<u64, Resolved> = BTreeMap::new();
    for (root, (rel, _)) in &groups {
        let p = join(dir, rel);
        inner.insert(*root, resolve_in(&p, rel, registry, chain)?);
    }
    let mut entities = Vec::with_capacity(file.entities.len());
    for e in file.entities {
        let mut out = SceneEntity {
            id: e.id,
            name: e.name.clone(),
            components: BTreeMap::new(),
        };
        match link_of(&e) {
            Some(l) => {
                let missing = || {
                    Errors::from(
                        Diagnostic::error(
                            codes::PREFAB_MISSING_KEY,
                            format!("`{}` has no entity {} for entity {}", l.prefab, l.key, e.id),
                        )
                        .file(shown)
                        .entity(e.id)
                        .fix("remove the entity from the outer file, or its PrefabLink"),
                    )
                };
                let from = inner
                    .get(&l.root.0)
                    .and_then(|r| r.get(l.key))
                    .ok_or_else(missing)?;
                let keys = groups.get(&l.root.0).map(|g| &g.1).ok_or_else(missing)?;
                for (name, v) in &from.components {
                    if l.owns(name, e.id) {
                        continue;
                    }
                    // A reference to an entity the outer file left out keeps the outer value.
                    if let Ok(v) = copy::remap_value(registry, name, v, keys, from.id) {
                        out.components.insert(name.clone(), v);
                    } else if let Some(own) = e.components.get(name) {
                        out.components
                            .insert(name.clone(), canonical(registry, name, own, e.id)?);
                    }
                }
                for (name, v) in &e.components {
                    if name != "PrefabLink" && l.owns(name, e.id) {
                        out.components
                            .insert(name.clone(), canonical(registry, name, v, e.id)?);
                    }
                }
            }
            None => {
                for (name, v) in &e.components {
                    out.components
                        .insert(name.clone(), canonical(registry, name, v, e.id)?);
                }
            }
        }
        entities.push(out);
    }
    Ok(Resolved { entities })
}

fn canonical(registry: &Registry, name: &str, v: &Value, owner: u64) -> Result<Value> {
    copy::canonical_value(registry, name, v, owner)
}

/// Reads the files of the world's [`PrefabSet`] into [`PrefabCache`] (relative to
/// [`SceneDir`]). Called by every load; a world without the set gets no cache.
pub fn load_set(world: &mut World, registry: &Registry) -> Result<()> {
    let Some(set) = world.get_resource::<PrefabSet>() else {
        world.remove_resource::<PrefabCache>();
        return Ok(());
    };
    let dir = world
        .get_resource::<SceneDir>()
        .map(|d| d.0.clone())
        .unwrap_or_default();
    let mut cache = PrefabCache::default();
    let mut errs = Vec::new();
    for f in &set.files {
        match resolve(&join(&dir, f), f, registry) {
            Ok(r) => {
                cache.files.insert(f.clone(), r);
            }
            Err(e) => errs.extend(e.0),
        }
    }
    if !errs.is_empty() {
        return Err(Errors(errs));
    }
    world.insert_resource(cache);
    Ok(())
}

/// What [`spawn`] places.
#[derive(Debug, Clone, Copy)]
pub struct SpawnRequest<'a> {
    /// A file named in [`PrefabSet`], exactly as written there.
    pub file: &'a str,
    /// Where the root goes; `None` keeps the file root's `Transform`.
    pub at: Option<Transform>,
    /// Components set on the root, which the copy then owns.
    pub overrides: Option<&'a Map<String, Value>>,
    /// The root's name; `None` keeps the file root's name.
    pub name: Option<&'a str>,
}

/// Spawns a copy of a prefab named in [`PrefabSet`] while the game runs: one entity per file
/// entity, ids from [`crate::copy::SpawnIds`] (`max_live` as in [`copy::take_ids`]), each with
/// a [`PrefabLink`]. Returns the new ids and entities, root first. Nothing is spawned when a
/// value is refused.
pub fn spawn(
    world: &mut World,
    registry: &Registry,
    req: &SpawnRequest<'_>,
    max_live: u64,
) -> Result<Vec<(u64, Entity)>> {
    let Some(cache) = world.get_resource::<PrefabCache>() else {
        return Err(not_in_set(req.file, &[]));
    };
    let Some(resolved) = cache.files.get(req.file) else {
        let known: Vec<String> = cache.files.keys().cloned().collect();
        return Err(not_in_set(req.file, &known));
    };
    let Some(root) = resolved.root() else {
        return Err(shape(format!("prefab `{}` has no entities", req.file)).into());
    };
    let root_key = root.id;
    let mut owned: Vec<String> = Vec::new();
    // The cached file stays untouched for the next spawn, so this copy works on its own
    // entities (a few small JSON maps per spawn).
    let mut entities = resolved.entities.clone();
    if let Some(first) = entities.first_mut() {
        if let Some(t) = req.at {
            first.components.insert("Transform".into(), registry.to_json(&t));
        }
        if let Some(n) = req.name {
            first.name = Some(n.to_string());
        }
        for (k, v) in req.overrides.into_iter().flatten() {
            first.components.insert(k.clone(), v.clone());
            if !ROOT_OWNED.contains(&k.as_str()) && k != "PrefabLink" {
                owned.push(k.clone());
            }
        }
    }
    owned.sort();
    for e in &mut entities {
        let link = PrefabLink {
            prefab: req.file.to_string(),
            key: e.id,
            // Local here; the copy moves it to the new root's id with every other reference.
            root: SceneRef(root_key),
            overrides: if e.id == root_key {
                owned.clone()
            } else {
                Vec::new()
            },
        };
        e.components.insert("PrefabLink".into(), link_value(&link));
    }
    copy::spawn_entities(world, registry, &entities, max_live)
}

fn not_in_set(file: &str, known: &[String]) -> Errors {
    Diagnostic::error(
        codes::PREFAB_NOT_IN_SET,
        format!("prefab `{file}` is not in this scene's PrefabSet"),
    )
    .component("PrefabSet")
    .fix(if known.is_empty() {
        format!("add it: resource_set PrefabSet {{\"files\": [\"{file}\"]}}")
    } else {
        format!(
            "add it to PrefabSet.files (now: {}), or use one of those",
            known.join(", ")
        )
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_folds_dots() {
        assert_eq!(
            join(Path::new("a/b"), "../c/./d.prefab.json"),
            PathBuf::from("a/c/d.prefab.json")
        );
        assert_eq!(join(Path::new(""), "../x"), PathBuf::from("../x"));
    }

    #[test]
    fn parse_refuses_wrong_shapes() {
        assert!(parse("{").is_err());
        let e = parse(r#"{"format":"marionette.scene","version":1,"entities":[]}"#).unwrap_err();
        assert!(e.0.iter().all(|d| d.code == codes::PREFAB_SHAPE));
        assert_eq!(e.0.len(), 2);
        let ok = parse(r#"{"format":"marionette.prefab","version":1,"entities":[{"id":3,"components":{}}]}"#)
            .unwrap();
        assert_eq!(ok.entities[0].id, 3);
    }

    #[test]
    fn ownership_follows_root_and_overrides() {
        let l = PrefabLink {
            prefab: "a.prefab.json".into(),
            key: 1,
            root: SceneRef(10),
            overrides: vec!["Material".into()],
        };
        assert!(l.owns("Transform", 10));
        assert!(!l.owns("Transform", 11));
        assert!(l.owns("Material", 11));
        assert!(l.owns("PrefabLink", 11));
    }
}

//! The text scene format: JSON with stable entity ids and canonical output.
//!
//! ```json
//! {
//!   "entities": [
//!     { "components": { "Position": { "x": 0.0, "y": 1.0, "z": 0.0 } }, "id": 1, "name": "ball" }
//!   ],
//!   "format": "marionette.scene",
//!   "resources": { "FixedStep": { "dt": 0.016666668 } },
//!   "version": 1
//! }
//! ```
//!
//! Canonical form (what [`Scene::to_text`] writes): object keys sorted, entities sorted by
//! id, two-space indent, floats in shortest round-trip form, trailing newline. Loading a
//! canonical file and saving it gives back the same bytes.

use crate::builtin::SceneRef;
use crate::error::{Diagnostic, Errors, Result, codes};
use crate::json_span::{self, Spans, pointer};
use crate::registry::{Kind, Registry, TypeEntry};
use bevy_ecs::archetype::ArchetypeId;
use bevy_ecs::prelude::*;
use bevy_reflect::{PartialReflect, Reflect, ReflectRef, TypeInfo};
use serde_json::Value;
use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet};

/// The `format` string every scene file carries.
pub const FORMAT: &str = "marionette.scene";
/// The newest scene format version this engine writes and reads.
pub const VERSION: u64 = 1;

/// Stable scene id of an entity. Internal component; written as the entity's `id`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SceneId(pub u64);

/// Optional entity name from the scene file. Internal component.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct SceneName(pub String);

/// A scene as plain data (untyped component values).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    /// Resource values by type name.
    pub resources: BTreeMap<String, Value>,
    /// The entities, in file order.
    pub entities: Vec<SceneEntity>,
}

/// The scene file's top level as [`Scene::to_text`] writes it, borrowing the scene.
/// Fields are in sorted key order (see there).
#[derive(serde::Serialize)]
struct TextDoc<'a> {
    entities: Vec<TextEntity<'a>>,
    format: &'static str,
    resources: &'a BTreeMap<String, Value>,
    version: u64,
}

/// One entity as [`Scene::to_text`] writes it.
#[derive(serde::Serialize)]
struct TextEntity<'a> {
    components: &'a BTreeMap<String, Value>,
    id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
}

/// One entity of a [`Scene`], as plain data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SceneEntity {
    /// Stable scene id, unique in the scene.
    pub id: u64,
    /// Optional name.
    pub name: Option<String>,
    /// Component values by type name.
    pub components: BTreeMap<String, Value>,
}

impl Scene {
    /// Canonical text. Deterministic: same scene, same bytes.
    pub fn to_text(&self) -> String {
        let mut entities: Vec<&SceneEntity> = self.entities.iter().collect();
        entities.sort_by_key(|e| e.id);
        // Serialized straight from borrowed fields: building a `json!` document first copied
        // every component value into a second tree (and freed it again), which was most of the
        // cost of a state hash on a large scene. Fields are declared in sorted order, as
        // serde_json's BTreeMap-backed `Map` wrote them, so the text is byte for byte the same.
        let doc = TextDoc {
            entities: entities
                .into_iter()
                .map(|e| TextEntity {
                    components: &e.components,
                    id: e.id,
                    name: e.name.as_deref(),
                })
                .collect(),
            format: FORMAT,
            resources: &self.resources,
            version: VERSION,
        };
        // Only maps with string keys and `Value`s are written, which always serialize, so
        // the fallback is unused.
        let mut text = serde_json::to_string_pretty(&doc).unwrap_or_default();
        text.push('\n');
        text
    }
}

/// Reads scene text into a [`Scene`], checking only the file's shape (not component types).
pub fn parse(text: &str) -> Result<Scene> {
    parse_value(parse_json(text)?, text)
}

/// [`parse`] after the registry's migration steps (decision 0696): old names and older
/// versions are read as today's. Returns what the steps changed, for one warning per file.
pub fn parse_migrated(text: &str, registry: &Registry) -> Result<(Scene, crate::migrate::Applied)> {
    let mut doc = parse_json(text)?;
    let applied = crate::migrate::apply(
        crate::migrate::FileKind::Scene,
        &mut doc,
        &registry.migrations(),
        false,
    );
    Ok((parse_value(doc, text)?, applied))
}

fn parse_json(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|e| {
        Diagnostic::error(codes::SCENE_PARSE, format!("invalid JSON: {e}"))
            .at(Some(e.line()), Some(e.column()))
            .fix("fix the JSON syntax at this position")
            .into()
    })
}

/// Reads a parsed document; `text` is where it came from (for line numbers).
fn parse_value(doc: Value, text: &str) -> Result<Scene> {
    let spans = json_span::spans(text);
    let mut errs = Vec::new();
    let Value::Object(root) = doc else {
        return Err(
            Diagnostic::error(codes::SCENE_SHAPE, "scene must be a JSON object")
                .at(Some(1), Some(1))
                .into(),
        );
    };
    match root.get("format") {
        Some(Value::String(f)) if f == FORMAT => {}
        _ => errs.push(
            Diagnostic::error(codes::SCENE_FORMAT, "missing or wrong `format`")
                .at_pos(spans.get("/format"))
                .fix(format!("add \"format\": \"{FORMAT}\" at the top level")),
        ),
    }
    match root.get("version") {
        Some(v) if v.as_u64() == Some(VERSION) => {}
        other => errs.push(
            Diagnostic::error(
                codes::SCENE_VERSION,
                format!(
                    "unsupported scene version {}",
                    other.map_or("(missing)".into(), |v| v.to_string())
                ),
            )
            .at_pos(spans.get("/version"))
            .fix(format!("set \"version\": {VERSION}")),
        ),
    }
    for key in root.keys() {
        if !matches!(key.as_str(), "format" | "version" | "resources" | "entities") {
            errs.push(
                Diagnostic::error(codes::SCENE_SHAPE, format!("unknown top-level key `{key}`"))
                    .at_pos(spans.get(&pointer([key])))
                    .fix("remove it; allowed keys are format, version, resources, entities"),
            );
        }
    }

    let mut scene = Scene::default();
    match root.get("resources") {
        None => {}
        Some(Value::Object(res)) => {
            scene.resources = res.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        }
        Some(_) => errs.push(
            Diagnostic::error(codes::SCENE_SHAPE, "`resources` must be an object")
                .at_pos(spans.get("/resources")),
        ),
    }
    match root.get("entities") {
        Some(Value::Array(list)) => {
            for (index, item) in list.iter().enumerate() {
                match parse_entity(item) {
                    Ok(e) => scene.entities.push(e),
                    Err(msg) => errs.push(
                        Diagnostic::error(codes::SCENE_SHAPE, format!("entities[{index}]: {msg}"))
                            .at_pos(spans.get(&format!("/entities/{index}")))
                            .fix("each entity is {\"id\": <non-zero integer>, \"name\"?: <string>, \"components\": {...}}"),
                    ),
                }
            }
        }
        _ => errs.push(
            Diagnostic::error(codes::SCENE_SHAPE, "missing `entities` array")
                .fix("add \"entities\": [] at the top level"),
        ),
    }
    if errs.is_empty() {
        Ok(scene)
    } else {
        Err(Errors(errs))
    }
}

pub(crate) fn parse_entity(item: &Value) -> std::result::Result<SceneEntity, String> {
    let Value::Object(obj) = item else {
        return Err("entity must be an object".into());
    };
    for key in obj.keys() {
        if !matches!(key.as_str(), "id" | "name" | "components") {
            return Err(format!("unknown key `{key}`"));
        }
    }
    let id = obj
        .get("id")
        .and_then(Value::as_u64)
        .ok_or("`id` must be a non-negative integer")?;
    let name = match obj.get("name") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err("`name` must be a string".into()),
    };
    let components = match obj.get("components") {
        Some(Value::Object(c)) => c.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        _ => return Err(format!("entity {id}: `components` must be an object")),
    };
    Ok(SceneEntity { id, name, components })
}

/// One typed value ready to insert.
pub(crate) type Typed<'r> = (&'r TypeEntry, Box<dyn Reflect>);

/// A scene whose values have all been checked against the registry.
pub struct ValidScene<'r> {
    resources: Vec<Typed<'r>>,
    entities: Vec<(u64, Option<String>, Vec<Typed<'r>>)>,
}

/// Checks a parsed scene against the registry. `text` (if given, the text `scene` was
/// parsed from) is used for exact line and column numbers. Returns every problem found, not just the first.
pub fn validate<'r>(scene: &Scene, registry: &'r Registry, text: Option<&str>) -> Result<ValidScene<'r>> {
    let mut errs = Vec::new();
    let spans = text.map(json_span::spans);
    let spans = spans.as_ref();
    let pos = |p: &str| spans.and_then(|s| s.get(p));

    let mut ids = BTreeSet::new();
    for (i, e) in scene.entities.iter().enumerate() {
        // Looked up only for a problem: the first lookup scans the whole text.
        let id_pos = || pos(&format!("/entities/{i}/id"));
        if e.id == 0 {
            errs.push(
                Diagnostic::error(codes::SCENE_INVALID_ID, "entity id 0 is reserved")
                    .at_pos(id_pos())
                    .fix("use a positive integer id"),
            );
        } else if !ids.insert(e.id) {
            errs.push(
                Diagnostic::error(
                    codes::SCENE_DUPLICATE_ID,
                    format!("entity id {} is used more than once", e.id),
                )
                .at_pos(id_pos())
                .entity(e.id)
                .fix(format!(
                    "give one of them an unused id, e.g. {}",
                    scene.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1
                )),
            );
        }
    }

    let mut resources = Vec::new();
    for (name, value) in &scene.resources {
        match typed(
            registry,
            Kind::Resource,
            name,
            value,
            None,
            spans,
            &pointer(["resources", name]),
            &mut errs,
        ) {
            Some(v) => resources.push(v),
            None => continue,
        }
    }

    let mut entities = Vec::new();
    for (i, e) in scene.entities.iter().enumerate() {
        let mut comps = Vec::new();
        // The entity's declared components, gathered into one store (decision 0365).
        let mut game = crate::game_data::GameData::default();
        for (name, value) in &e.components {
            let ptr = pointer(["entities", &i.to_string(), "components", name]);
            if let Some(decl) = registry.game().get(name) {
                game_part(decl, value, e.id, &ids, &ptr, pos(&ptr), &mut game, &mut errs);
                continue;
            }
            let Some((entry, concrete)) = typed(
                registry,
                Kind::Component,
                name,
                value,
                Some(e.id),
                spans,
                &ptr,
                &mut errs,
            ) else {
                continue;
            };
            let mut refs = Vec::new();
            collect_refs(concrete.as_partial_reflect(), &mut refs);
            for target in refs {
                if !ids.contains(&target) {
                    errs.push(
                        Diagnostic::error(
                            codes::SCENE_DANGLING_REF,
                            format!("`{name}` refers to entity {target}, which does not exist"),
                        )
                        .at_pos(pos(&ptr))
                        .entity(e.id)
                        .component(name.clone())
                        .fix(format!(
                            "point it at an existing id ({}) or add entity {target}",
                            ids_hint(&ids)
                        )),
                    );
                }
            }
            comps.push((entry, concrete));
        }
        if !game.parts.is_empty()
            && let Some(entry) = registry.get(crate::game_data::STORE)
        {
            comps.push((entry, Box::new(game)));
        }
        entities.push((e.id, e.name.clone(), comps));
    }
    entities.sort_by_key(|(id, _, _)| *id);

    let parents: BTreeMap<u64, u64> = scene
        .entities
        .iter()
        .filter_map(|e| Some((e.id, parent_of(e)?)))
        .collect();
    let cycles = parent_cycles(&parents);
    for (i, e) in scene.entities.iter().enumerate() {
        if cycles.contains(&e.id) {
            let ptr = pointer(["entities", &i.to_string(), "components", "ChildOf"]);
            errs.push(
                Diagnostic::error(
                    codes::SCENE_PARENT_CYCLE,
                    format!("entity {} is its own ancestor through `ChildOf`", e.id),
                )
                .at_pos(pos(&ptr))
                .pointer(ptr)
                .entity(e.id)
                .component("ChildOf")
                .fix("change `ChildOf.parent` on one entity of the cycle, or remove its `ChildOf`"),
            );
        }
    }

    if errs.is_empty() {
        Ok(ValidScene { resources, entities })
    } else {
        Err(Errors(errs))
    }
}

/// Checks one declared component's value and adds it to `store` (decision 0365). Problems
/// carry the same codes as a built-in type's.
#[allow(clippy::too_many_arguments)]
fn game_part(
    decl: &crate::game_data::ComponentDecl,
    value: &Value,
    entity: u64,
    ids: &BTreeSet<u64>,
    ptr: &str,
    at: Option<(usize, usize)>,
    store: &mut crate::game_data::GameData,
    errs: &mut Vec<Diagnostic>,
) {
    let base = |code, msg: String| {
        Diagnostic::error(code, msg)
            .at_pos(at)
            .pointer(ptr)
            .entity(entity)
            .component(decl.name.clone())
    };
    match decl.read(value) {
        Ok(part) => {
            let mut refs = Vec::new();
            crate::game_data::part_refs(&part, &mut refs);
            for target in refs.into_iter().filter(|t| !ids.contains(t)) {
                errs.push(
                    base(
                        codes::SCENE_DANGLING_REF,
                        format!("`{}` refers to entity {target}, which does not exist", decl.name),
                    )
                    .fix(format!(
                        "point it at an existing id ({}) or add entity {target}",
                        ids_hint(ids)
                    )),
                );
            }
            store.set(part);
        }
        Err(problems) => {
            for p in problems {
                let mut d = base(p.code, p.message).fix(p.fix);
                if let Some(f) = p.field {
                    d = d.field(f);
                }
                errs.push(d);
            }
        }
    }
}

/// Writes a component's JSON into an entity's map. The store of declared components is
/// written as its parts, each under its own name (decision 0365).
fn put_component(
    components: &mut BTreeMap<String, Value>,
    name: &str,
    value: &dyn PartialReflect,
    registry: &Registry,
) {
    match value.try_downcast_ref::<crate::game_data::GameData>() {
        Some(store) => {
            for part in &store.parts {
                components.insert(part.name.clone(), crate::game_data::part_to_json(part));
            }
        }
        None => {
            components.insert(name.to_string(), registry.to_json(value));
        }
    }
}

/// The parent an entity's `ChildOf` names (decision 0272), read from its untyped value.
pub(crate) fn parent_of(e: &SceneEntity) -> Option<u64> {
    e.components.get("ChildOf")?.get("parent")?.as_u64()
}

/// The ids that are their own ancestor, given each child's parent. Linear in the entities.
pub(crate) fn parent_cycles(parents: &BTreeMap<u64, u64>) -> BTreeSet<u64> {
    let (mut done, mut on) = (BTreeSet::new(), BTreeSet::new());
    for &start in parents.keys() {
        let (mut path, mut in_path, mut at) = (Vec::new(), BTreeSet::new(), start);
        while let Some(&parent) = parents.get(&at) {
            if done.contains(&at) {
                break;
            }
            if !in_path.insert(at) {
                // `at` was inserted into `in_path` when pushed onto `path`, so it is there.
                let from = path.iter().position(|id| *id == at).unwrap_or(0);
                on.extend(path[from..].iter().copied());
                break;
            }
            path.push(at);
            at = parent;
        }
        done.extend(path);
    }
    on
}

fn ids_hint(ids: &BTreeSet<u64>) -> String {
    let shown: Vec<String> = ids.iter().take(8).map(u64::to_string).collect();
    if ids.len() > 8 {
        format!("{}, ...", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn typed<'r>(
    registry: &'r Registry,
    kind: Kind,
    name: &str,
    value: &Value,
    entity: Option<u64>,
    spans: Option<&Spans>,
    ptr: &str,
    errs: &mut Vec<Diagnostic>,
) -> Option<Typed<'r>> {
    let pos = |p: &str| spans.and_then(|s| s.get(p));
    let base = |code, msg: String| {
        let mut d = Diagnostic::error(code, msg)
            .at_pos(pos(ptr))
            .pointer(ptr)
            .component(name);
        if let Some(id) = entity {
            d = d.entity(id);
        }
        d
    };
    if name == crate::game_data::STORE {
        errs.push(
            base(
                codes::SCENE_UNKNOWN_COMPONENT,
                format!("`{name}` is not written in scene files"),
            )
            .fix("write each declared component under its own name (components.json)"),
        );
        return None;
    }
    let entry = match registry.get(name) {
        Some(entry) if entry.kind == kind => entry,
        other => {
            let (code, what) = match kind {
                Kind::Component => (codes::SCENE_UNKNOWN_COMPONENT, "component"),
                Kind::Resource => (codes::SCENE_UNKNOWN_RESOURCE, "resource"),
            };
            let mut candidates: Vec<&str> = registry
                .of_kind(kind)
                .map(|e| e.name)
                .filter(|n| *n != crate::game_data::STORE)
                .collect();
            if kind == Kind::Component {
                candidates.extend(registry.game().iter().map(|d| d.name.as_str()));
            }
            let fix = if other.is_some() {
                format!("`{name}` is not a {what}; move it to the right section")
            } else if let Some(best) = closest(name, &candidates) {
                format!("did you mean `{best}`?")
            } else {
                format!("known {what}s: {}", candidates.join(", "))
            };
            errs.push(base(code, format!("unknown {what} `{name}`")).fix(fix));
            return None;
        }
    };

    // Field-level checks first, for precise messages.
    if let (TypeInfo::Struct(info), Value::Object(obj)) = (entry.info, value) {
        let mut ok = true;
        for key in obj.keys() {
            if info.field(key).is_none() {
                let names: Vec<&str> = info.field_names().to_vec();
                let fix = closest(key, &names).map_or_else(
                    || format!("fields of `{name}`: {}", names.join(", ")),
                    |b| format!("did you mean `{b}`?"),
                );
                errs.push(
                    base(
                        codes::SCENE_UNKNOWN_FIELD,
                        format!("`{name}` has no field `{key}`"),
                    )
                    .at_pos(pos(&format!("{ptr}{}", pointer([key]))))
                    .pointer(format!("{ptr}{}", pointer([key])))
                    .field(key.clone())
                    .fix(fix),
                );
                ok = false;
            }
        }
        for field in info.field_names() {
            if !obj.contains_key(*field) {
                errs.push(
                    base(
                        codes::SCENE_MISSING_FIELD,
                        format!("`{name}` is missing field `{field}`"),
                    )
                    .field(*field)
                    .fix(format!("add \"{field}\": <value>")),
                );
                ok = false;
            }
        }
        if !ok {
            return None;
        }
    }

    match registry.from_json(entry, value) {
        Ok(concrete) => Some((entry, concrete)),
        Err(msg) => {
            errs.push(
                base(
                    codes::SCENE_FIELD_TYPE,
                    format!("`{name}` has a wrong value: {msg}"),
                )
                .fix(format!("see the `{name}` definition in `sproutyard schema`")),
            );
            None
        }
    }
}

/// Finds every [`SceneRef`] inside a reflected value.
pub(crate) fn collect_refs(value: &dyn PartialReflect, out: &mut Vec<u64>) {
    if let Some(r) = value.try_downcast_ref::<SceneRef>() {
        out.push(r.0);
        return;
    }
    match value.reflect_ref() {
        ReflectRef::Struct(s) => (0..s.field_len())
            .filter_map(|i| s.field_at(i))
            .for_each(|f| collect_refs(f, out)),
        ReflectRef::TupleStruct(s) => (0..s.field_len())
            .filter_map(|i| s.field(i))
            .for_each(|f| collect_refs(f, out)),
        ReflectRef::Tuple(t) => (0..t.field_len())
            .filter_map(|i| t.field(i))
            .for_each(|f| collect_refs(f, out)),
        ReflectRef::List(l) => l.iter().for_each(|f| collect_refs(f, out)),
        ReflectRef::Array(a) => a.iter().for_each(|f| collect_refs(f, out)),
        ReflectRef::Map(m) => m.iter().for_each(|(_, v)| collect_refs(v, out)),
        ReflectRef::Enum(e) => e.iter_fields().for_each(|f| collect_refs(f.value(), out)),
        _ => {}
    }
}

/// Edit distance suggestion ("did you mean").
pub fn closest<'a>(name: &str, candidates: &[&'a str]) -> Option<&'a str> {
    fn lev(a: &str, b: &str) -> usize {
        let b: Vec<char> = b.to_lowercase().chars().collect();
        let mut prev: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.to_lowercase().chars().enumerate() {
            let mut cur = vec![i + 1];
            for (j, cb) in b.iter().enumerate() {
                cur.push(
                    (prev[j] + usize::from(ca != *cb))
                        .min(prev[j + 1] + 1)
                        .min(cur[j] + 1),
                );
            }
            prev = cur;
        }
        prev[b.len()]
    }
    candidates
        .iter()
        .map(|c| (lev(name, c), *c))
        .filter(|(d, _)| *d <= 3)
        .min()
        .map(|(_, c)| c)
}

/// Spawns a validated scene into `world`.
pub fn instantiate(scene: ValidScene<'_>, world: &mut World) -> Result<()> {
    let failed = |name: &str, e: String| -> Errors {
        Diagnostic::error(codes::SCENE_INSERT, format!("cannot insert `{name}`: {e}")).into()
    };
    for (entry, value) in scene.resources {
        entry
            .insert(world, None, value)
            .map_err(|e| failed(entry.name, e))?;
    }
    for (id, name, comps) in scene.entities {
        let mut e = world.spawn(SceneId(id));
        if let Some(name) = name {
            e.insert(SceneName(name));
        }
        let entity = e.id();
        for (entry, value) in comps {
            entry
                .insert(world, Some(entity), value)
                .map_err(|e| failed(entry.name, e))?;
        }
    }
    Ok(())
}

impl<'r> ValidScene<'r> {
    /// The checked entities as `(id, name, components)`, resources dropped: for copying a
    /// scene into a running world under new ids (decision 0349).
    pub(crate) fn into_entities(self) -> Vec<(u64, Option<String>, Vec<Typed<'r>>)> {
        self.entities
    }
}

/// [`load`] for a scene already parsed, as a save's load has one (decision 1004): the same
/// world as loading its text. The text is written only for a registry with scene migration
/// steps (decision 0696), which read the document, and for a scene that fails its check, so
/// the error names a line and column.
pub(crate) fn load_parsed(mut scene: Scene, registry: &Registry, world: &mut World) -> Result<()> {
    if registry
        .migrations()
        .iter()
        .any(|s| s.touches(crate::migrate::FileKind::Scene))
    {
        return load(&scene.to_text(), None, registry, world);
    }
    // The order the text would have: entities spawn in id order.
    scene.entities.sort_by_key(|e| e.id);
    match validate(&scene, registry, None) {
        Ok(valid) => instantiate(valid, world),
        // Nothing has been spawned. The same check on the text gives the positions.
        Err(_) => load(&scene.to_text(), None, registry, world),
    }
}

/// Parses, validates and spawns scene text into `world`. `file` is used in errors.
pub fn load(text: &str, file: Option<&str>, registry: &Registry, world: &mut World) -> Result<()> {
    load_warning(text, file, registry, world).map(drop)
}

/// [`load`], returning the migration warnings (decision 0696): at most one per kind for
/// the file, never one per entity or per tick.
pub fn load_warning(
    text: &str,
    file: Option<&str>,
    registry: &Registry,
    world: &mut World,
) -> Result<Vec<Diagnostic>> {
    let result = parse_migrated(text, registry)
        .and_then(|(scene, applied)| Ok((validate(&scene, registry, Some(text))?, applied)));
    let with_file = |e: Errors| match file {
        Some(f) => e.with_file(f),
        None => e,
    };
    match result {
        Ok((valid, applied)) => {
            instantiate(valid, world).map_err(with_file)?;
            Ok(applied.warnings(file))
        }
        Err(e) => Err(with_file(e)),
    }
}

/// Reads the scene entities (those with a [`SceneId`]) and registered resources back
/// out of `world`.
pub fn extract(world: &mut World, registry: &Registry) -> Scene {
    crate::module::BeforeExtract::run(world);
    let mut scene = Scene::default();
    for entry in registry.of_kind(Kind::Resource) {
        if let Some(value) = entry.get(world, None) {
            scene.resources.insert(
                entry.name.to_string(),
                registry.to_json(value.as_partial_reflect()),
            );
        }
    }
    let mut query = world.query::<(Entity, &SceneId, Option<&SceneName>)>();
    let mut found: Vec<(u64, Entity, Option<String>)> = query
        .iter(world)
        .map(|(e, id, name)| (id.0, e, name.map(|n| n.0.clone())))
        .collect();
    found.sort_by_key(|(id, _, _)| *id);
    // Each entity probes only the registered types its archetype holds, as `capture` does:
    // probing all of them cost more with every type the engine adds.
    let mut types = ArchetypeTypes::new(registry);
    scene.entities.reserve(found.len());
    for (id, entity, name) in found {
        let mut components = BTreeMap::new();
        for entry in types.of(world, entity) {
            if let Some(value) = entry.get(world, Some(entity)) {
                put_component(&mut components, entry.name, value.as_partial_reflect(), registry);
            }
        }
        scene.entities.push(SceneEntity { id, name, components });
    }
    scene
}

/// The registered component types each archetype holds, worked out once per archetype
/// (in registry order, so values are read in the order a probe of every type read them).
struct ArchetypeTypes<'r> {
    by_type: BTreeMap<TypeId, &'r TypeEntry>,
    order: BTreeMap<TypeId, usize>,
    per_archetype: BTreeMap<ArchetypeId, Vec<&'r TypeEntry>>,
}

impl<'r> ArchetypeTypes<'r> {
    fn new(registry: &'r Registry) -> Self {
        let mut by_type = BTreeMap::new();
        let mut order = BTreeMap::new();
        for (i, e) in registry.of_kind(Kind::Component).enumerate() {
            by_type.insert(e.type_id, e);
            order.insert(e.type_id, i);
        }
        Self {
            by_type,
            order,
            per_archetype: BTreeMap::new(),
        }
    }

    /// The registered types `entity`'s archetype holds. `entity` must be alive.
    fn of(&mut self, world: &World, entity: Entity) -> &[&'r TypeEntry] {
        let holder = world.entity(entity);
        let archetype = holder.archetype();
        let (by_type, order) = (&self.by_type, &self.order);
        self.per_archetype.entry(archetype.id()).or_insert_with(|| {
            let mut list: Vec<&'r TypeEntry> = archetype
                .iter_components()
                .filter_map(|c| world.components().get_info(c)?.type_id())
                .filter_map(|t| by_type.get(&t).copied())
                .collect();
            list.sort_by_key(|e| order.get(&e.type_id).copied().unwrap_or(usize::MAX));
            list
        })
    }
}

/// A copy of a world's saved state, taken on the main thread so the slow part of saving
/// (turning it into scene text) can run on another thread while the simulation goes on.
/// [`Capture::into_scene`] gives exactly what [`extract`] gives for the same world.
pub struct Capture {
    resources: Vec<Copied>,
    entities: Vec<(u64, Option<String>, Vec<Copied>)>,
}

/// A copied value and its registered type name.
type Copied = (&'static str, Box<dyn Reflect>);

/// Copies every saved resource and component of `world` (see [`Capture`]).
pub fn capture(world: &mut World, registry: &Registry) -> Capture {
    crate::module::BeforeExtract::run(world);
    let mut resources = Vec::new();
    for entry in registry.of_kind(Kind::Resource) {
        if let Some(value) = entry.copy(world, None) {
            resources.push((entry.name, value));
        }
    }
    let mut query = world.query::<(Entity, &SceneId, Option<&SceneName>)>();
    let mut found: Vec<(u64, Entity, Option<String>)> = query
        .iter(world)
        .map(|(e, id, name)| (id.0, e, name.map(|n| n.0.clone())))
        .collect();
    found.sort_by_key(|(id, _, _)| *id);
    // The cost of probing every registered component type on every entity grows with each
    // type the engine adds (a 4x factory took 1.5 ms of this at 400 types and over 4 ms
    // later). An entity can only hold what its archetype holds, so the types to copy are
    // worked out once per archetype and each entity probes only those.
    let mut per_archetype = ArchetypeTypes::new(registry);
    let mut entities = Vec::with_capacity(found.len());
    for (id, entity, name) in found {
        let types = per_archetype.of(world, entity);
        let mut list = Vec::with_capacity(types.len());
        for entry in types.iter() {
            if let Some(value) = entry.copy(world, Some(entity)) {
                list.push((entry.name, value));
            }
        }
        entities.push((id, name, list));
    }
    Capture { resources, entities }
}

impl Capture {
    /// The captured state as a scene. Needs only the registry, so it can run on any thread.
    pub fn into_scene(self, registry: &Registry) -> Scene {
        self.to_scene(registry)
    }

    /// [`Capture::into_scene`] keeping the capture, so it can still be restored
    /// ([`Capture::insert_into`]) or hashed later (decision 0567).
    pub fn to_scene(&self, registry: &Registry) -> Scene {
        let mut scene = Scene::default();
        for (name, value) in &self.resources {
            scene
                .resources
                .insert(name.to_string(), registry.to_json(value.as_partial_reflect()));
        }
        for (id, name, list) in &self.entities {
            let mut components = BTreeMap::new();
            for (n, v) in list {
                put_component(&mut components, n, v.as_partial_reflect(), registry);
            }
            scene.entities.push(SceneEntity {
                id: *id,
                name: name.clone(),
                components,
            });
        }
        scene
    }

    /// Entities in the capture.
    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    /// Puts copies of the captured values into `world`, as [`instantiate`] puts the values of
    /// the same state read from scene text, without writing or reading any text (decision
    /// 0567). The order is the one `instantiate` uses: resources by name, entities by id,
    /// each entity's components by name with the game's store last, so the world is laid out
    /// as a load from text lays it out. Values are exact copies: nothing is made canonical
    /// again, so a restored world is the world that was captured. The capture is kept and can
    /// be inserted again.
    pub fn insert_into(&self, world: &mut World, registry: &Registry) -> Result<()> {
        let failed = |name: &str, e: String| -> Errors {
            Diagnostic::error(codes::SCENE_INSERT, format!("cannot insert `{name}`: {e}")).into()
        };
        let dup = |name: &'static str, value: &dyn Reflect| -> Result<(&TypeEntry, Box<dyn Reflect>)> {
            let entry = registry
                .get(name)
                .ok_or_else(|| failed(name, "the type is not registered".into()))?;
            let copy = entry
                .dup(value)
                .ok_or_else(|| failed(name, "the value is another type's".into()))?;
            Ok((entry, copy))
        };
        let mut resources: Vec<&Copied> = self.resources.iter().collect();
        resources.sort_by_key(|(n, _)| *n);
        for (name, value) in resources {
            let (entry, copy) = dup(name, value.as_ref())?;
            entry.insert(world, None, copy).map_err(|e| failed(name, e))?;
        }
        // One index buffer for every entity: sorting indices allocates nothing per entity.
        let mut order: Vec<usize> = Vec::new();
        for (id, name, list) in &self.entities {
            let mut e = world.spawn(SceneId(*id));
            if let Some(name) = name {
                e.insert(SceneName(name.clone()));
            }
            let entity = e.id();
            order.clear();
            order.extend(0..list.len());
            order.sort_by_key(|i| {
                let n = list[*i].0;
                (n == crate::game_data::STORE, n)
            });
            for i in order.iter().copied() {
                let (n, v) = &list[i];
                let (entry, copy) = dup(n, v.as_ref())?;
                entry
                    .insert(world, Some(entity), copy)
                    .map_err(|e| failed(n, e))?;
            }
        }
        Ok(())
    }
}

/// Rewrites scene text in canonical form. Values go through the typed path, so this also
/// normalizes numbers (e.g. `1` for an `f32` field becomes `1.0`).
pub fn format_text(text: &str, registry: &Registry) -> Result<String> {
    let mut world = World::new();
    load(text, None, registry, &mut world)?;
    Ok(extract(&mut world, registry).to_text())
}

#[cfg(test)]
mod load_parsed_tests {
    use crate::migrate::{Action, Step};

    /// A parsed scene (decision 1004) still goes through the registry's scene migration steps,
    /// which read the document, and entities spawn in id order as from text.
    #[test]
    fn migration_steps_apply_to_a_parsed_scene() {
        let mut registry = crate::default_registry();
        registry.add_migration(Step {
            action: Action::RenameResource {
                from: "OldFixedStep",
                to: "FixedStep",
            },
            since: "0.0.1",
            removed_in: "999.0.0",
        });
        let scene = super::parse(
            r#"{"format":"marionette.scene","version":1,
                "resources":{"OldFixedStep":{"dt":0.5}},"entities":[]}"#,
        )
        .unwrap();
        let mut world = bevy_ecs::world::World::new();
        registry.init_world(&mut world);
        super::load_parsed(scene, &registry, &mut world).unwrap();
        assert_eq!(world.resource::<crate::builtin::FixedStep>().dt, 0.5);
    }

    /// A broken parsed scene reports what loading its text would, line and column included.
    #[test]
    fn a_broken_parsed_scene_says_where() {
        let registry = crate::default_registry();
        let scene = super::parse(
            r#"{"format":"marionette.scene","version":1,"resources":{},
                "entities":[{"id":1,"components":{"NoSuchThing":{}}}]}"#,
        )
        .unwrap();
        let text = scene.to_text();
        let mut world = bevy_ecs::world::World::new();
        registry.init_world(&mut world);
        let parsed = super::load_parsed(scene, &registry, &mut world).unwrap_err();
        let from_text = super::load(&text, None, &registry, &mut world).unwrap_err();
        assert_eq!(parsed.to_string(), from_text.to_string());
        assert!(parsed.0[0].line.is_some() && parsed.0[0].column.is_some());
    }
}

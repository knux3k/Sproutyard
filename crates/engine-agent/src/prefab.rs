//! Prefab operations: place an imported prefab (owned library, kind `prefab`, decision 0040)
//! into a scene file. The library files a prefab refers to are copied beside the scene, so the
//! scene stays self-contained and portable.

use crate::bad_input as bad;
use crate::edit::{Diff, EditTarget, apply};
#[cfg(feature = "import")]
use crate::library::library;
use crate::{Agent, Op, codes, op, page, write_atomic};
use engine_core::Registry;
use engine_core::builtin::SceneRef;
use engine_core::copy;
use engine_core::error::codes as core_codes;
use engine_core::prefab::{self as pf, PrefabFile, PrefabLink, Resolved};
use engine_core::scene::SceneEntity;
use engine_core::scene::{self as core_scene, Scene};
use engine_core::{Diagnostic, Errors};
#[cfg(feature = "import")]
use engine_import::library::AssetKind;
#[cfg(feature = "import")]
use engine_import::prefab::{PREFAB_FORMAT, Trs};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(feature = "import")]
use serde_json::{Map, json};
use std::collections::BTreeMap;
#[cfg(feature = "import")]
use std::collections::BTreeSet;
#[cfg(feature = "import")]
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "prefab_create",
            "Turns an entity and its `ChildOf` descendants in a scene file into a prefab file \
             (`*.prefab.json`, path relative to the scene's folder) and links them to it as the \
             first copy. References must stay inside the entities taken.",
            true,
            create,
        ),
        op(
            "prefab_instantiate",
            "Places a prefab into a scene file. `file`: a project prefab (`*.prefab.json`, relative \
             to the scene's folder): linked copies with fresh ids, root at `at`. `prefab`: an \
             imported owned-library prefab (from a Unity .prefab), placed as plain entities; its \
             library files and their license records (record.json) are copied beside the scene \
             (default folder `library/`) and inactive \
             objects are left out unless `include_inactive` is set; with `linked`, as linked \
             copies that keep the hierarchy.",
            true,
            instantiate,
        ),
        op(
            "prefab_status",
            "Prefab copies in a scene file, paged: file, root, entity count, owned components and \
             state (current, stale, missing_file, bad_file).",
            false,
            status,
        ),
        op(
            "prefab_sync",
            "Brings copies in a scene file up to date with their prefab files: rewrites every \
             component a copy does not own, adds entities the file gained and removes those it lost. \
             All copies, or only `root`, or only copies of `file`.",
            true,
            sync,
        ),
        op(
            "prefab_apply",
            "Writes one copy (by `root`) back to its prefab file, so the file matches the copy, and \
             clears that copy's overrides. Other copies of the file become stale until prefab_sync.",
            true,
            apply_copy,
        ),
    ]
}

// The library fields stay in the schema without the `import` feature, so the operation has
// one shape in every build; they are read only by the library path.
#[cfg_attr(not(feature = "import"), allow(dead_code))]
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct InstantiateInput {
    /// Library id of an imported prefab (see `library_list` with kind `prefab`). Exactly one of
    /// `prefab` and `file` (an empty `prefab` counts as not given; the field stays a string so
    /// older calls keep their shape).
    #[serde(default)]
    prefab: String,
    /// A project prefab file, relative to the scene's folder (as in `PrefabLink.prefab`).
    #[serde(default)]
    file: Option<String>,
    /// Scene file to add the entities to.
    scene: String,
    /// Where the prefab root goes: a `Transform` value (translation, rotation, scale). Default:
    /// the origin.
    #[serde(default)]
    at: Option<Value>,
    /// Name for the root entity; child names keep their paths under it (library prefabs).
    #[serde(default)]
    name: Option<String>,
    /// Also place objects that were inactive in Unity.
    #[serde(default)]
    include_inactive: bool,
    /// Library prefab as linked copies of its native file, hierarchy kept (`ChildOf`); the
    /// file is written under `assets_dir`. Inactive objects get `Inactive`.
    #[serde(default)]
    linked: bool,
    /// Folder, relative to the scene file, that receives copied library files. Default `library`.
    #[serde(default)]
    assets_dir: Option<String>,
    /// Absolute path of the owned library; defaults to SPROUTYARD_LIBRARY, then the user config file.
    #[serde(default)]
    library: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct PlacedEntity {
    id: u64,
    name: String,
    /// The entity's key inside prefab.json.
    key: u64,
}

#[derive(Serialize, JsonSchema)]
struct InstantiateOutput {
    scene: String,
    entities: Vec<PlacedEntity>,
    /// Files copied beside the scene (relative to the scene file); files already there with the
    /// same content are not listed.
    copied: Vec<String>,
    /// Objects left out because they were inactive in Unity.
    inactive_left_out: usize,
    diff: Diff,
    /// The prefab's own notes (what did not map, and why).
    notes: Vec<String>,
}

#[cfg(feature = "import")]
pub(crate) fn safe_dir(dir: &str) -> bool {
    let p = Path::new(dir);
    !dir.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Rewrites every `library:<id>/<file>` string to `<dir>/<id>/<file>` and collects the ids.
#[cfg(feature = "import")]
pub(crate) fn rewrite(v: &mut Value, dir: &str, ids: &mut BTreeSet<String>) -> Result<(), Errors> {
    match v {
        Value::String(s) => {
            if let Some(rest) = s.strip_prefix("library:") {
                let (id, file) = rest.split_once('/').unwrap_or((rest, ""));
                if id.is_empty() || !safe_dir(id) || !safe_dir(file) {
                    return Err(bad(
                        format!("prefab refers to `{s}`, which is not a library file"),
                        "re-import the prefab",
                    ));
                }
                ids.insert(id.to_string());
                *s = format!("{dir}/{id}/{file}");
            }
        }
        Value::Array(a) => {
            for x in a {
                rewrite(x, dir, ids)?;
            }
        }
        Value::Object(o) => {
            for x in o.values_mut() {
                rewrite(x, dir, ids)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn instantiate(agent: &mut Agent, input: InstantiateInput) -> Result<InstantiateOutput, Errors> {
    let prefab = match (input.prefab.is_empty(), &input.file) {
        (false, None) => input.prefab.clone(),
        (true, Some(_)) => return instantiate_file(agent, input),
        _ => {
            return Err(bad(
                "prefab_instantiate needs exactly one of `prefab` and `file`",
                "`file` for a project *.prefab.json, `prefab` for an imported library prefab",
            ));
        }
    };
    instantiate_library(agent, input, prefab)
}

/// Without the `import` feature there is no owned library to place from.
#[cfg(not(feature = "import"))]
fn instantiate_library(
    _: &mut Agent,
    _: InstantiateInput,
    prefab: String,
) -> Result<InstantiateOutput, Errors> {
    Err(bad(
        format!("library prefab `{prefab}` needs the engine's `import` feature"),
        "use `file` with a project *.prefab.json, or build with the `import` feature",
    ))
}

#[cfg(feature = "import")]
fn instantiate_library(
    agent: &mut Agent,
    input: InstantiateInput,
    prefab: String,
) -> Result<InstantiateOutput, Errors> {
    let lib = library(agent, input.library.as_deref())?;
    let rec = lib.get(&prefab)?;
    if rec.kind != AssetKind::Prefab {
        return Err(bad(
            format!("`{}` is a {:?}, not a prefab", rec.id, rec.kind),
            "pick an asset of kind prefab (library_list with kind `prefab`)",
        ));
    }
    let main = rec.main.clone().unwrap_or_else(|| "prefab.json".into());
    let text = crate::read_text(&lib.asset_dir(&rec.id).join(&main), &format!("{}/{main}", rec.id))?;
    let doc: Value = serde_json::from_str(&text).map_err(|e| {
        bad(
            format!("prefab `{}` is unreadable: {e}", rec.id),
            "re-import the prefab",
        )
    })?;
    if doc["format"] != PREFAB_FORMAT {
        return Err(bad(
            format!("prefab `{}` is not in format {PREFAB_FORMAT}", rec.id),
            "re-import the prefab",
        ));
    }
    let dir = input.assets_dir.clone().unwrap_or_else(|| "library".into());
    if !safe_dir(&dir) {
        return Err(bad(
            format!("assets_dir `{dir}` must be a relative folder below the scene"),
            "use a plain relative folder such as `library` or `assets/owned`",
        ));
    }
    if input.linked {
        return instantiate_linked(agent, input, &lib, &rec, &dir);
    }
    let at = input.at.as_ref().map(Trs::from_json).unwrap_or(Trs::IDENTITY);

    // Entities to place, with library references rewritten.
    let mut ids = BTreeSet::new();
    let mut placed: Vec<(u64, String, Map<String, Value>)> = Vec::new();
    let mut inactive = 0;
    for e in doc["entities"].as_array().into_iter().flatten() {
        if e["active"] == json!(false) && !input.include_inactive {
            inactive += 1;
            continue;
        }
        let key = e["key"].as_u64().unwrap_or(0);
        let mut name = e["name"].as_str().unwrap_or("").to_string();
        if let Some(n) = &input.name {
            name = match name.split_once('/') {
                Some((_, rest)) => format!("{n}/{rest}"),
                None => n.clone(),
            };
        }
        let mut comps = e["components"].as_object().cloned().unwrap_or_default();
        for v in comps.values_mut() {
            rewrite(v, &dir, &mut ids)?;
        }
        let local = comps
            .get("Transform")
            .map(Trs::from_json)
            .unwrap_or(Trs::IDENTITY);
        let (world, _) = at.then(&local);
        comps.insert("Transform".into(), world.to_json());
        placed.push((key, name, comps));
    }

    // Copy the library files the entities use (never the originals kept as `source.*`).
    let scene_path = agent.resolve(&input.scene)?;
    let scene_dir = scene_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let copied = copy_library_files(&lib, &ids, &scene_dir, &dir)?;

    // Add the entities in one validated edit.
    let target = EditTarget {
        scene: Some(input.scene),
        session: None,
    };
    let mut out_entities = Vec::new();
    let (scene, diff) = apply(agent, &target, |s, _| {
        let first = s.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        for (next, (key, name, comps)) in (first..).zip(&placed) {
            s.entities.push(SceneEntity {
                id: next,
                name: Some(name.clone()),
                components: comps.clone().into_iter().collect(),
            });
            out_entities.push(PlacedEntity {
                id: next,
                name: name.clone(),
                key: *key,
            });
        }
        Ok(())
    })?;
    let notes = doc["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str().map(str::to_string))
        .collect();
    Ok(InstantiateOutput {
        scene,
        entities: out_entities,
        copied,
        inactive_left_out: inactive,
        diff,
        notes,
    })
}

/// Copies the files of library assets `ids` to `<dir>/<id>/` beside the scene, with their
/// license records; files already there with the same content are not listed.
#[cfg(feature = "import")]
pub(crate) fn copy_library_files(
    lib: &engine_import::Library,
    ids: &BTreeSet<String>,
    scene_dir: &Path,
    dir: &str,
) -> Result<Vec<String>, Errors> {
    let mut copied = Vec::new();
    for id in ids {
        let r = lib.get(id)?;
        // `record.json` goes too: a package credits the asset from its license record and
        // refuses an asset without one (decision 0621).
        let record = "record.json";
        for path in r.files.iter().map(|f| f.path.as_str()).chain([record]) {
            if path.starts_with("source.") || !safe_dir(path) {
                continue;
            }
            let rel = format!("{dir}/{id}/{path}");
            let dest = scene_dir.join(&rel);
            let bytes = std::fs::read(lib.asset_dir(id).join(path)).map_err(|e| {
                Errors::from(Diagnostic::error(
                    engine_core::error::codes::IO_READ,
                    format!("cannot read library file {id}/{path}: {e}"),
                ))
            })?;
            if std::fs::read(&dest).is_ok_and(|b| b == bytes) {
                continue;
            }
            write_atomic(&dest, &rel, &bytes)?;
            copied.push(rel);
        }
    }
    Ok(copied)
}

/// Places a library prefab's native file (decision 0543) as linked copies: the file, with its
/// library references rewritten to the copied files, is written to `<dir>/<id>/`, then placed
/// like any project prefab file.
#[cfg(feature = "import")]
fn instantiate_linked(
    agent: &mut Agent,
    mut input: InstantiateInput,
    lib: &engine_import::Library,
    rec: &engine_import::library::AssetRecord,
    dir: &str,
) -> Result<InstantiateOutput, Errors> {
    use engine_import::prefab::NATIVE_FILE;
    if !rec.files.iter().any(|f| f.path == NATIVE_FILE) {
        return Err(bad(
            format!(
                "prefab `{}` has no `{NATIVE_FILE}`: it was imported before hierarchies were kept",
                rec.id
            ),
            "import its source again (library_import), or place it without `linked`",
        ));
    }
    let shown = format!("{}/{NATIVE_FILE}", rec.id);
    let text = crate::read_text(&lib.asset_dir(&rec.id).join(NATIVE_FILE), &shown)?;
    let mut doc: Value = serde_json::from_str(&text)
        .map_err(|e| bad(format!("`{shown}` is unreadable: {e}"), "re-import the prefab"))?;
    let mut ids = BTreeSet::new();
    rewrite(&mut doc, dir, &mut ids)?;
    let scene_dir = scene_dir(agent, &input.scene)?;
    let mut copied = copy_library_files(lib, &ids, &scene_dir, dir)?;
    let file = format!("{dir}/{}/{NATIVE_FILE}", rec.id);
    let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| bad(e.to_string(), "re-import the prefab"))?;
    if std::fs::read(scene_dir.join(&file)).ok().as_deref() != Some(bytes.as_slice()) {
        write_atomic(&scene_dir.join(&file), &file, &bytes)?;
        copied.push(file.clone());
    }
    input.file = Some(file);
    let mut out = instantiate_file(agent, input)?;
    out.copied = copied;
    out.notes = rec.notes.clone(); // the record keeps them; the output shows them once
    Ok(out)
}

// Project prefab files and linked copies (decisions 0345 to 0347). Prefab paths are relative to
// the scene's folder, as `PrefabLink.prefab` and `PrefabSet.files` hold them.

/// The folder of a scene file.
fn scene_dir(agent: &Agent, scene: &str) -> Result<PathBuf, Errors> {
    let p = agent.resolve(scene)?;
    Ok(p.parent().map(Path::to_path_buf).unwrap_or_default())
}

/// A prefab path relative to `base`, checked to be a prefab file inside the project.
fn prefab_path(agent: &Agent, base: &Path, rel: &str) -> Result<PathBuf, Errors> {
    if !rel.ends_with(pf::EXT) {
        return Err(bad(
            format!("`{rel}` is not a prefab file"),
            "prefab files end in .prefab.json",
        ));
    }
    let p = pf::join(base, rel);
    let root = pf::join(agent.root(), ".");
    if !p.starts_with(&root) {
        return Err(
            Diagnostic::error(codes::PATH, format!("prefab `{rel}` is outside the project"))
                .fix("keep prefab files inside the project folder")
                .into(),
        );
    }
    Ok(p)
}

/// `to` relative to the folder `from`, with `/` separators. Both are normalized paths.
fn relative(from: &Path, to: &Path) -> String {
    let a: Vec<_> = from.components().collect();
    let b: Vec<_> = to.components().collect();
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".into(); a.len() - same];
    parts.extend(
        b[same..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

fn load_scene(agent: &Agent, scene: &str) -> Result<Scene, Errors> {
    let path = agent.resolve(scene)?;
    let text = crate::read_text(&path, scene)?;
    core_scene::parse(&text).map_err(|e| e.with_file(scene))
}

/// One placed copy: its root's scene id, its file and its entities' ids.
struct CopyRef {
    root: u64,
    file: String,
    members: Vec<u64>,
}

/// Every copy in `scene`, by root id.
fn copies(scene: &Scene) -> Vec<CopyRef> {
    let mut by_root: BTreeMap<u64, CopyRef> = BTreeMap::new();
    for e in &scene.entities {
        let Some(l) = pf::link_of(e) else { continue };
        let c = by_root.entry(l.root.0).or_insert_with(|| CopyRef {
            root: l.root.0,
            file: l.prefab.clone(),
            members: Vec::new(),
        });
        if e.id == l.root.0 {
            c.file = l.prefab;
        }
        c.members.push(e.id);
    }
    by_root.into_values().collect()
}

/// Prefab files read once per operation, by their path as the scene writes it.
struct Files<'a> {
    agent: &'a Agent,
    dir: PathBuf,
    /// The types of the scene's game: the engine's plus its `components.json` (decision 0366).
    registry: &'a Registry,
    cache: BTreeMap<String, Result<Resolved, Errors>>,
}

impl<'a> Files<'a> {
    fn new(agent: &'a Agent, dir: PathBuf, registry: &'a Registry) -> Self {
        Self {
            agent,
            dir,
            registry,
            cache: BTreeMap::new(),
        }
    }
    fn get(&mut self, rel: &str) -> &Result<Resolved, Errors> {
        let (agent, dir, registry) = (self.agent, &self.dir, self.registry);
        self.cache.entry(rel.to_string()).or_insert_with(|| {
            let p = prefab_path(agent, dir, rel)?;
            pf::resolve(&p, rel, registry)
        })
    }
}

/// What one copy should be: its entities as the file makes them (owned components kept),
/// entities to add, and members the file no longer has.
struct Plan {
    entities: Vec<SceneEntity>,
    added: usize,
    removed: Vec<u64>,
}

fn plan(
    by_id: &BTreeMap<u64, &SceneEntity>,
    c: &CopyRef,
    r: &Resolved,
    registry: &Registry,
    next_id: &mut u64,
) -> Result<Plan, Errors> {
    let mut map = BTreeMap::new();
    let mut removed = Vec::new();
    for m in &c.members {
        let Some(l) = by_id.get(m).and_then(|e| pf::link_of(e)) else {
            continue;
        };
        if r.get(l.key).is_some() {
            map.insert(l.key, *m);
        } else {
            removed.push(*m);
        }
    }
    let mut added = 0;
    for e in &r.entities {
        map.entry(e.id).or_insert_with(|| {
            added += 1;
            *next_id += 1;
            *next_id - 1
        });
    }
    let mut entities = Vec::with_capacity(r.entities.len());
    for re in &r.entities {
        let Some(&id) = map.get(&re.id) else { continue };
        let cur = by_id.get(&id).copied();
        let link = cur.and_then(pf::link_of).unwrap_or_else(|| PrefabLink {
            prefab: c.file.clone(),
            key: re.id,
            root: SceneRef(c.root),
            overrides: Vec::new(),
        });
        let mut components = BTreeMap::new();
        for (n, v) in &re.components {
            if !link.owns(n, id) {
                components.insert(n.clone(), copy::remap_value(registry, n, v, &map, re.id)?);
            }
        }
        if let Some(cur) = cur {
            for (n, v) in &cur.components {
                if n != "PrefabLink" && link.owns(n, id) {
                    components.insert(n.clone(), v.clone());
                }
            }
        }
        components.insert("PrefabLink".into(), pf::link_value(&link));
        let name = if id == c.root {
            cur.and_then(|e| e.name.clone()).or_else(|| re.name.clone())
        } else {
            re.name.clone()
        };
        entities.push(SceneEntity { id, name, components });
    }
    Ok(Plan {
        entities,
        added,
        removed,
    })
}

impl Plan {
    /// Entities whose value would change.
    fn changed(&self, by_id: &BTreeMap<u64, &SceneEntity>) -> usize {
        self.entities
            .iter()
            .filter(|e| by_id.get(&e.id).is_some_and(|cur| *cur != *e))
            .count()
    }
    fn stale(&self, by_id: &BTreeMap<u64, &SceneEntity>) -> bool {
        self.added > 0 || !self.removed.is_empty() || self.changed(by_id) > 0
    }
}

fn index(scene: &Scene) -> BTreeMap<u64, &SceneEntity> {
    scene.entities.iter().map(|e| (e.id, e)).collect()
}

fn next_free(scene: &Scene) -> u64 {
    scene.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1
}

/// Problems with the prefabs a scene uses, for `project_validate`: unreadable or invalid files
/// (errors), stale copies (warnings) and the files of its `PrefabSet`.
pub(crate) fn scene_problems(agent: &Agent, scene_file: &str, scene: &Scene) -> Vec<Diagnostic> {
    let Ok(dir) = scene_dir(agent, scene_file) else {
        return Vec::new();
    };
    let registry = match agent.registry_for(&dir) {
        Ok(r) => r,
        Err(e) => return e.0,
    };
    let mut files = Files::new(agent, dir, &registry);
    let by_id = index(scene);
    let mut next = next_free(scene);
    let mut out = Vec::new();
    for c in copies(scene) {
        match files.get(&c.file) {
            Err(e) => out.extend(e.0.iter().cloned().map(|d| d.entity(c.root).file(scene_file))),
            Ok(r) => match plan(&by_id, &c, r, &registry, &mut next) {
                Ok(p) if p.stale(&by_id) => out.push(
                    Diagnostic::warning(
                        core_codes::PREFAB_STALE,
                        format!(
                            "the copy of `{}` rooted at {} differs from its file",
                            c.file, c.root
                        ),
                    )
                    .file(scene_file)
                    .entity(c.root)
                    .fix("prefab_sync to follow the file, or prefab_apply to write the copy into it"),
                ),
                Ok(_) => {}
                Err(e) => out.extend(e.0.into_iter().map(|d| d.file(scene_file))),
            },
        }
    }
    let set: Vec<String> = scene
        .resources
        .get("PrefabSet")
        .and_then(|v| v.get("files"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str().map(str::to_string))
        .collect();
    for f in set {
        if let Err(e) = files.get(&f) {
            out.extend(
                e.0.iter()
                    .cloned()
                    .map(|d| d.component("PrefabSet").file(scene_file)),
            );
        }
    }
    out
}

/// Every `*.prefab.json` under the project, checked and resolved (nesting included).
pub(crate) fn file_problems(agent: &Agent, path: &Path, shown: &str) -> Errors {
    let registry = match agent.registry_for(path.parent().unwrap_or(Path::new(""))) {
        Ok(r) => r,
        Err(e) => return e,
    };
    match pf::resolve(path, shown, &registry) {
        // Old names the migration steps read (decision 0696): one warning for the file.
        Ok(_) => Errors(
            crate::read_text(path, shown)
                .ok()
                .and_then(|t| pf::parse_migrated(&t, &registry).ok())
                .map(|(_, applied)| applied.warnings(Some(shown)))
                .unwrap_or_default(),
        ),
        Err(e) => e,
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateInput {
    /// Scene file holding the entities.
    scene: String,
    /// The entity that becomes the prefab root; its `ChildOf` descendants come with it.
    root: u64,
    /// New prefab file, relative to the scene's folder, ending in `.prefab.json`.
    file: String,
}

#[derive(Serialize, JsonSchema)]
struct CreateOutput {
    scene: String,
    file: String,
    root: u64,
    /// Entities in the file (the root and its descendants).
    entities: usize,
    diff: Diff,
}

/// `root` and every entity below it through `ChildOf`: root first, then by id.
fn subtree(scene: &Scene, root: u64) -> Vec<u64> {
    let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for e in &scene.entities {
        if let Some(p) = e
            .components
            .get("ChildOf")
            .and_then(|c| c.get("parent"))
            .and_then(Value::as_u64)
        {
            children.entry(p).or_default().push(e.id);
        }
    }
    let mut out = vec![root];
    let mut at = 0;
    while at < out.len() {
        if let Some(kids) = children.get(&out[at]) {
            for k in kids {
                // A cycle cannot pass validation; the check keeps this loop finite anyway.
                if !out.contains(k) {
                    out.push(*k);
                }
            }
        }
        at += 1;
    }
    out[1..].sort_unstable();
    out
}

fn create(agent: &mut Agent, input: CreateInput) -> Result<CreateOutput, Errors> {
    let scene = load_scene(agent, &input.scene)?;
    let dir = scene_dir(agent, &input.scene)?;
    let path = prefab_path(agent, &dir, &input.file)?;
    if path.exists() {
        return Err(
            Diagnostic::error(codes::EXISTS, format!("`{}` already exists", input.file))
                .fix("prefab_apply writes a copy into an existing file; or choose another name")
                .into(),
        );
    }
    let by_id = index(&scene);
    if !by_id.contains_key(&input.root) {
        return Err(Diagnostic::error(
            codes::NO_ENTITY,
            format!("{} has no entity {}", input.scene, input.root),
        )
        .entity(input.root)
        .into());
    }
    let ids = subtree(&scene, input.root);
    let file_dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut taken = Vec::with_capacity(ids.len());
    for id in &ids {
        let Some(e) = by_id.get(id) else { continue };
        // Kept as data for the file: owned by this function, moved into `taken`.
        let mut e = (*e).clone();
        if *id == input.root {
            e.components.remove("ChildOf");
        }
        // A nested copy stays nested when its whole root is taken; its path is made relative
        // to the new file's folder.
        if let Some(mut l) = pf::link_of(&e) {
            e.components.remove("PrefabLink");
            if ids.contains(&l.root.0) {
                l.prefab = relative(&file_dir, &pf::join(&dir, &l.prefab));
                l.overrides.retain(|o| o != "PrefabLink");
                e.components.insert("PrefabLink".into(), pf::link_value(&l));
            }
        }
        taken.push(e);
    }
    {
        let registry = agent.registry_for(&file_dir)?;
        let entities = copy::copy_entities(&taken, 1, &registry).map_err(|e| e.with_file(&input.scene))?;
        let file = PrefabFile { entities };
        pf::check(&file, &registry, None).map_err(|e| e.with_file(&input.file))?;
        write_atomic(&path, &input.file, pf::to_text(&file).as_bytes())?;
        if let Err(e) = pf::resolve(&path, &input.file, &registry) {
            // The file was written by this call a moment ago; take it back.
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
    }
    let keys: BTreeMap<u64, u64> = ids.iter().zip(1u64..).map(|(id, k)| (*id, k)).collect();
    let target = EditTarget {
        scene: Some(input.scene.clone()),
        session: None,
    };
    let linked = apply(agent, &target, |s, _| {
        for e in &mut s.entities {
            if let Some(k) = keys.get(&e.id) {
                let link = PrefabLink {
                    prefab: input.file.clone(),
                    key: *k,
                    root: SceneRef(input.root),
                    overrides: Vec::new(),
                };
                e.components.insert("PrefabLink".into(), pf::link_value(&link));
            }
        }
        Ok(())
    });
    let (shown, diff) = match linked {
        Ok(done) => done,
        Err(e) => {
            // Written by this call; without the scene's links it is a file nobody asked for,
            // and it would refuse the same call once the scene is fixed.
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
    };
    Ok(CreateOutput {
        scene: shown,
        file: input.file,
        root: input.root,
        entities: ids.len(),
        diff,
    })
}

fn instantiate_file(agent: &mut Agent, input: InstantiateInput) -> Result<InstantiateOutput, Errors> {
    let rel = input.file.clone().unwrap_or_default();
    let dir = scene_dir(agent, &input.scene)?;
    let path = prefab_path(agent, &dir, &rel)?;
    let registry = agent.registry_for(&dir)?;
    let r = pf::resolve(&path, &rel, &registry)?;
    let scene = load_scene(agent, &input.scene)?;
    let first = next_free(&scene);
    let mut placed = copy::copy_entities(&r.entities, first, &registry).map_err(|e| e.with_file(&rel))?;
    drop(registry);
    for (e, src) in placed.iter_mut().zip(&r.entities) {
        if e.id == first {
            if let Some(at) = &input.at {
                e.components.insert("Transform".into(), at.clone());
            }
            if let Some(n) = &input.name {
                e.name = Some(n.clone());
            }
        }
        let link = PrefabLink {
            prefab: rel.clone(),
            key: src.id,
            root: SceneRef(first),
            overrides: Vec::new(),
        };
        e.components.insert("PrefabLink".into(), pf::link_value(&link));
    }
    let out_entities = placed
        .iter()
        .zip(&r.entities)
        .map(|(e, src)| PlacedEntity {
            id: e.id,
            name: e.name.clone().unwrap_or_default(),
            key: src.id,
        })
        .collect();
    let target = EditTarget {
        scene: Some(input.scene),
        session: None,
    };
    let (scene, diff) = apply(agent, &target, |s, _| {
        s.entities.extend(placed);
        Ok(())
    })?;
    Ok(InstantiateOutput {
        scene,
        entities: out_entities,
        copied: Vec::new(),
        inactive_left_out: 0,
        diff,
        notes: Vec::new(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StatusInput {
    scene: String,
    #[serde(default)]
    offset: usize,
    /// Page size (default 20, max 500).
    limit: Option<usize>,
}

#[derive(Serialize, JsonSchema, Clone)]
struct CopyStatus {
    root: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    file: String,
    entities: usize,
    /// Components this copy owns, over all its entities.
    owned: usize,
    /// `current`, `stale` (differs from the file), `missing_file` or `bad_file`.
    state: String,
}

#[derive(Serialize, JsonSchema)]
struct StatusOutput {
    scene: String,
    total: usize,
    stale: usize,
    missing: usize,
    copies: Vec<CopyStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_offset: Option<usize>,
}

fn status(agent: &mut Agent, input: StatusInput) -> Result<StatusOutput, Errors> {
    let scene = load_scene(agent, &input.scene)?;
    let dir = scene_dir(agent, &input.scene)?;
    let registry = agent.registry_for(&dir)?;
    let mut files = Files::new(agent, dir, &registry);
    let by_id = index(&scene);
    let mut next = next_free(&scene);
    let mut all = Vec::new();
    for c in copies(&scene) {
        let owned = c
            .members
            .iter()
            .filter_map(|m| by_id.get(m).and_then(|e| pf::link_of(e)))
            .map(|l| l.overrides.len())
            .sum();
        let state = match files.get(&c.file) {
            Err(e) if e.0.iter().any(|d| d.code == core_codes::PREFAB_MISSING_FILE) => "missing_file",
            Err(_) => "bad_file",
            Ok(r) => match plan(&by_id, &c, r, &registry, &mut next) {
                Ok(p) if p.stale(&by_id) => "stale",
                Ok(_) => "current",
                Err(_) => "bad_file",
            },
        };
        all.push(CopyStatus {
            root: c.root,
            name: by_id.get(&c.root).and_then(|e| e.name.clone()),
            file: c.file,
            entities: c.members.len(),
            owned,
            state: state.into(),
        });
    }
    let stale = all.iter().filter(|c| c.state == "stale").count();
    let missing = all.iter().filter(|c| c.state == "missing_file").count();
    let (copies, next_offset) = page(&all, input.offset, Some(input.limit.unwrap_or(20)));
    Ok(StatusOutput {
        scene: input.scene,
        total: all.len(),
        stale,
        missing,
        copies,
        next_offset,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SyncInput {
    scene: String,
    /// Only the copy with this root.
    #[serde(default)]
    root: Option<u64>,
    /// Only copies of this file (as the copies name it).
    #[serde(default)]
    file: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct SyncOutput {
    scene: String,
    /// Copies looked at.
    copies: usize,
    /// Copies that changed.
    synced: usize,
    /// Entities rewritten, added and removed.
    changed: usize,
    added: usize,
    removed: usize,
}

fn sync(agent: &mut Agent, input: SyncInput) -> Result<SyncOutput, Errors> {
    let scene = load_scene(agent, &input.scene)?;
    let dir = scene_dir(agent, &input.scene)?;
    let registry = agent.registry_for(&dir)?;
    let mut files = Files::new(agent, dir, &registry);
    let by_id = index(&scene);
    let mut next = next_free(&scene);
    let mut replace: BTreeMap<u64, SceneEntity> = BTreeMap::new();
    let mut new = Vec::new();
    let mut gone = Vec::new();
    let (mut looked, mut synced, mut changed) = (0, 0, 0);
    for c in copies(&scene) {
        if input.root.is_some_and(|r| r != c.root) || input.file.as_ref().is_some_and(|f| *f != c.file) {
            continue;
        }
        looked += 1;
        let r = match files.get(&c.file) {
            Ok(r) => r,
            Err(e) => return Err(e.clone().with_file(&input.scene)),
        };
        let p = plan(&by_id, &c, r, &registry, &mut next)?;
        if !p.stale(&by_id) {
            continue;
        }
        synced += 1;
        changed += p.changed(&by_id);
        gone.extend(p.removed);
        for e in p.entities {
            if by_id.contains_key(&e.id) {
                replace.insert(e.id, e);
            } else {
                new.push(e);
            }
        }
    }
    if input.root.is_some() && looked == 0 {
        return Err(Diagnostic::error(
            codes::NOT_FOUND,
            format!("{} has no prefab copy rooted at {:?}", input.scene, input.root),
        )
        .fix("prefab_status lists the copies and their roots")
        .into());
    }
    let (added, removed) = (new.len(), gone.len());
    if synced > 0 {
        let target = EditTarget {
            scene: Some(input.scene.clone()),
            session: None,
        };
        apply(agent, &target, |s, _| {
            s.entities.retain(|e| !gone.contains(&e.id));
            for e in &mut s.entities {
                if let Some(n) = replace.remove(&e.id) {
                    *e = n;
                }
            }
            s.entities.extend(new);
            Ok(())
        })?;
    }
    Ok(SyncOutput {
        scene: input.scene,
        copies: looked,
        synced,
        changed,
        added,
        removed,
    })
}

/// Places one linked copy of the project prefab `file` (relative to the scene's folder) and
/// returns its root id and entity count (`gltf_instantiate`, decision 0549).
pub(crate) fn place_copy(
    agent: &mut Agent,
    scene: &str,
    file: &str,
    at: Option<Value>,
    name: Option<String>,
) -> Result<(u64, usize, Diff), Errors> {
    let out = instantiate_file(
        agent,
        InstantiateInput {
            prefab: String::new(),
            file: Some(file.to_string()),
            scene: scene.to_string(),
            at,
            name,
            include_inactive: false,
            linked: false,
            assets_dir: None,
            library: None,
        },
    )?;
    let root = out.entities.first().map_or(0, |e| e.id);
    Ok((root, out.entities.len(), out.diff))
}

/// Roots of the copies of `file` in a scene file, as the copies name it.
pub(crate) fn copy_roots(agent: &Agent, scene: &str, file: &str) -> Result<Vec<u64>, Errors> {
    let scene = load_scene(agent, scene)?;
    Ok(copies(&scene)
        .into_iter()
        .filter(|c| c.file == file)
        .map(|c| c.root)
        .collect())
}

/// What `prefab_sync` limited to one file did: copies synced, entities changed, added and
/// removed.
pub(crate) fn sync_copies(agent: &mut Agent, scene: &str, file: &str) -> Result<[usize; 4], Errors> {
    let out = sync(
        agent,
        SyncInput {
            scene: scene.to_string(),
            root: None,
            file: Some(file.to_string()),
        },
    )?;
    Ok([out.synced, out.changed, out.added, out.removed])
}

/// The path of prefab `rel` from a scene file's folder, checked to stay in the project.
pub(crate) fn prefab_file_path(agent: &Agent, scene: &str, rel: &str) -> Result<PathBuf, Errors> {
    let dir = scene_dir(agent, scene)?;
    prefab_path(agent, &dir, rel)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ApplyInput {
    scene: String,
    /// Root of the copy to write back.
    root: u64,
}

#[derive(Serialize, JsonSchema)]
struct ApplyOutput {
    scene: String,
    file: String,
    /// Entities now in the file.
    entities: usize,
    /// Other copies of the file in this scene that now differ from it.
    other_copies_stale: usize,
}

fn apply_copy(agent: &mut Agent, input: ApplyInput) -> Result<ApplyOutput, Errors> {
    let scene = load_scene(agent, &input.scene)?;
    let dir = scene_dir(agent, &input.scene)?;
    let by_id = index(&scene);
    let Some(c) = copies(&scene).into_iter().find(|c| c.root == input.root) else {
        return Err(Diagnostic::error(
            codes::NOT_FOUND,
            format!("entity {} is not the root of a prefab copy", input.root),
        )
        .entity(input.root)
        .fix("prefab_status lists the copies and their roots")
        .into());
    };
    let path = prefab_path(agent, &dir, &c.file)?;
    let text = crate::read_text(&path, &c.file)?;
    let old = pf::parse(&text).map_err(|e| e.with_file(&c.file))?;
    let registry = agent.registry_for(&dir)?;
    let old_resolved = pf::resolve(&path, &c.file, &registry)?;
    // Members by key, the root first.
    let mut members: Vec<(u64, u64)> = c
        .members
        .iter()
        .filter_map(|m| by_id.get(m).and_then(|e| pf::link_of(e)).map(|l| (l.key, *m)))
        .collect();
    members.sort_unstable_by_key(|(k, m)| (*m != c.root, *k));
    let map: BTreeMap<u64, u64> = members.iter().map(|(k, m)| (*m, *k)).collect();
    let mut entities = Vec::with_capacity(members.len());
    for (key, id) in &members {
        let Some(cur) = by_id.get(id) else { continue };
        let before = old.entities.iter().find(|e| e.id == *key);
        let mut components = BTreeMap::new();
        for (n, v) in &cur.components {
            if n == "PrefabLink" || (*id == c.root && pf::ROOT_OWNED.contains(&n.as_str())) {
                continue;
            }
            components.insert(n.clone(), copy::remap_value(&registry, n, v, &map, *id)?);
        }
        // The root's place belongs to each copy: the file keeps its own.
        if *id == c.root
            && let Some(t) = before.and_then(|b| b.components.get("Transform"))
        {
            components.insert("Transform".into(), t.clone());
        }
        // A nested copy inside the file stays nested; what now differs from its own file
        // becomes owned by it.
        if let Some(mut l) = before.and_then(pf::link_of) {
            let was = old_resolved.get(*key);
            let differs = |n: &String| was.and_then(|w| w.components.get(n)) != components.get(n);
            let mut names: Vec<String> = components.keys().filter(|n| differs(n)).cloned().collect();
            if let Some(w) = was {
                names.extend(
                    w.components
                        .keys()
                        .filter(|n| !components.contains_key(*n))
                        .cloned(),
                );
            }
            for n in names {
                if !l.owns(&n, *key) {
                    l.overrides.push(n);
                }
            }
            l.overrides.sort();
            components.insert("PrefabLink".into(), pf::link_value(&l));
        }
        entities.push(SceneEntity {
            id: *key,
            name: cur.name.clone(),
            components,
        });
    }
    let file = PrefabFile { entities };
    pf::check(&file, &registry, None).map_err(|e| e.with_file(&c.file))?;
    drop(registry);
    // The file as it was, put back if the scene edit below is refused.
    let old = std::fs::read(&path).ok();
    write_atomic(&path, &c.file, pf::to_text(&file).as_bytes())?;
    let count = file.entities.len();
    let ids: Vec<u64> = c.members.clone();
    let target = EditTarget {
        scene: Some(input.scene.clone()),
        session: None,
    };
    let cleared = apply(agent, &target, |s, _| {
        for e in &mut s.entities {
            if ids.contains(&e.id)
                && let Some(mut l) = pf::link_of(e)
            {
                l.overrides.clear();
                e.components.insert("PrefabLink".into(), pf::link_value(&l));
            }
        }
        Ok(())
    });
    if let Err(e) = cleared {
        match old {
            Some(bytes) => write_atomic(&path, &c.file, &bytes)?,
            None => {
                let _ = std::fs::remove_file(&path);
            }
        }
        return Err(e);
    }
    // Count the other copies the new file leaves behind.
    let scene = load_scene(agent, &input.scene)?;
    let by_id = index(&scene);
    let registry = agent.registry_for(&dir)?;
    let r = pf::resolve(&path, &c.file, &registry)?;
    let mut next = next_free(&scene);
    let mut other_copies_stale = 0;
    for o in copies(&scene) {
        if o.root != c.root
            && o.file == c.file
            && plan(&by_id, &o, &r, &registry, &mut next).is_ok_and(|p| p.stale(&by_id))
        {
            other_copies_stale += 1;
        }
    }
    Ok(ApplyOutput {
        scene: input.scene,
        file: c.file,
        entities: count,
        other_copies_stale,
    })
}

/// For `observe_tree`: the scene ids hidden behind a copy's root line, and per root its file
/// and entity count.
pub(crate) fn collapsed(scene: &Scene) -> (std::collections::BTreeSet<u64>, BTreeMap<u64, (String, usize)>) {
    let ids: std::collections::BTreeSet<u64> = scene.entities.iter().map(|e| e.id).collect();
    let mut hidden = std::collections::BTreeSet::new();
    let mut roots = BTreeMap::new();
    for c in copies(scene) {
        if !ids.contains(&c.root) {
            continue;
        }
        hidden.extend(c.members.iter().copied().filter(|m| *m != c.root));
        roots.insert(c.root, (c.file, c.members.len()));
    }
    (hidden, roots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_climb_and_descend() {
        assert_eq!(
            relative(Path::new("/p/a"), Path::new("/p/a/x.prefab.json")),
            "x.prefab.json"
        );
        assert_eq!(
            relative(Path::new("/p/a/b"), Path::new("/p/c/x.prefab.json")),
            "../../c/x.prefab.json"
        );
    }
}

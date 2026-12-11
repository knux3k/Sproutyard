//! `gltf_instantiate`: a glTF file's node tree becomes entities (decision 0549).
//!
//! The file is read once into an [`engine_assets::file_scene::FileScene`] (owned here for the
//! length of the call), turned into the entities of a prefab file with ids local to that
//! file, and then placed through the prefab operations, so a level laid out in a modelling
//! tool is a prefab like any other: `prefab_sync`, `prefab_apply` and `prefab_status` work
//! on it. Every node is one entity under one new root entity, placed with `ChildOf`; a node
//! with a mesh draws its own meshes as the piece `file#node#only` (decision 0548). Lights and
//! cameras come from the standard glTF parts, colliders from a naming rule or node extras
//! (the table is in decision 0549 and the build-scene skill page).
//!
//! Running it again after the file changed writes the prefab file again, keeping each
//! node's key by its path of names, and syncs the scene's copies: what a copy owns stays.

use crate::edit::{Diff, EditTarget, apply};
use crate::{Agent, Op, codes, op, prefab, write_atomic};
use engine_assets::file_scene::{FileCamera, FileLight, FileLightKind, FileNode, FileScene};
use engine_assets::piece;
use engine_core::copy;
use engine_core::prefab::{self as pf, PrefabFile};
use engine_core::scene::SceneEntity;
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "gltf_instantiate",
        "Turns a glTF file (`.glb`/`.gltf`, relative to the scene's folder) into entities: one \
         per node under a new root, placed with ChildOf; meshes drawn as pieces \
         (`file#node#only`), lights (KHR_lights_punctual) and cameras from the file, colliders \
         from node names or extras (`-col` mesh, `-colonly` hidden mesh, `-convcol`, `-boxcol`, \
         `-sensor`; extras `{\"collider\": \"box|convex|mesh|sensor|none\", \"draw\": bool}`). \
         Writes a prefab file (default beside the glTF) and places a linked copy at `at`; run \
         again after the file changed, it rewrites the prefab and syncs the scene's copies, \
         keeping what they own. `entities: true` places plain entities without a prefab.",
        true,
        instantiate,
    )]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Input {
    /// Scene file to place the entities in.
    scene: String,
    /// The glTF file, relative to the scene's folder (as `Model.asset` names it).
    file: String,
    /// Prefab file to write, relative to the scene's folder. Default: the glTF's path with
    /// `.prefab.json` in place of its extension.
    #[serde(default)]
    prefab: Option<String>,
    /// Place plain entities and write no prefab file.
    #[serde(default)]
    entities: bool,
    /// The root's `Transform` (translation, rotation, scale). Default: the origin.
    #[serde(default)]
    at: Option<Value>,
    /// Root entity name. Default: the file's name without extension.
    #[serde(default)]
    name: Option<String>,
    /// Multiplies every light's brightness after the unit rule (default 1).
    #[serde(default)]
    light_scale: Option<f32>,
}

#[derive(Serialize, JsonSchema, Default)]
struct Counts {
    nodes: usize,
    meshes: usize,
    lights: usize,
    cameras: usize,
    colliders: usize,
}

#[derive(Serialize, JsonSchema)]
struct Output {
    scene: String,
    /// The prefab file written (relative to the scene's folder), unless `entities` was set.
    #[serde(skip_serializing_if = "Option::is_none")]
    prefab: Option<String>,
    /// `placed` (a new copy or plain entities) or `synced` (existing copies brought up to date).
    action: String,
    /// Root of the new copy, when one was placed.
    #[serde(skip_serializing_if = "Option::is_none")]
    root: Option<u64>,
    /// Entities placed, or copies synced.
    count: usize,
    /// When synced: entities rewritten, added and removed over all copies.
    #[serde(skip_serializing_if = "Option::is_none")]
    synced: Option<[usize; 3]>,
    made: Counts,
    /// What was read but not used, at most 8 lines.
    notes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<Diff>,
}

/// Most notes one call returns.
const NOTES: usize = 8;

fn note(notes: &mut Vec<String>, more: &mut usize, line: String) {
    if notes.len() < NOTES {
        notes.push(line);
    } else {
        *more += 1;
    }
}

fn bad(msg: String, fix: &str) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, msg).fix(fix).into()
}

/// Collider kinds of the naming rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColKind {
    Box,
    Convex,
    Mesh,
    Sensor,
}

/// Name endings of the rule, longest first: (ending, collider, drawn). A `-` or `_` comes
/// before the ending; case does not matter.
const ENDINGS: &[(&str, ColKind, bool)] = &[
    ("convcolonly", ColKind::Convex, false),
    ("boxcolonly", ColKind::Box, false),
    ("colonly", ColKind::Mesh, false),
    ("convcol", ColKind::Convex, true),
    ("boxcol", ColKind::Box, true),
    ("sensor", ColKind::Sensor, false),
    ("col", ColKind::Mesh, true),
];

/// The collider a node asks for and whether its mesh is drawn: extras first, then the name
/// (decision 0549).
fn collider_rule(name: &str, extras: Option<&Value>) -> Result<(Option<ColKind>, bool), String> {
    let mut kind = None;
    let mut draw = true;
    let lower = name.to_ascii_lowercase();
    if let Some(rest) = ["ubx_", "ucx_"].iter().find(|p| lower.starts_with(**p)) {
        kind = Some(if *rest == "ubx_" {
            ColKind::Box
        } else {
            ColKind::Convex
        });
        draw = false;
    } else {
        for (end, k, d) in ENDINGS {
            if let Some(stem) = lower.strip_suffix(end)
                && (stem.ends_with('-') || stem.ends_with('_'))
                && stem.len() > 1
            {
                kind = Some(*k);
                draw = *d;
                break;
            }
        }
    }
    if let Some(e) = extras {
        if let Some(c) = e.get("collider") {
            kind = match c.as_str() {
                Some("box") => Some(ColKind::Box),
                Some("convex") => Some(ColKind::Convex),
                Some("mesh") => Some(ColKind::Mesh),
                Some("sensor") => Some(ColKind::Sensor),
                Some("none") => None,
                _ => {
                    return Err(format!(
                        "node `{name}`: extras collider {c} is not box, convex, mesh, sensor or none"
                    ));
                }
            };
            draw = kind != Some(ColKind::Sensor);
        }
        if let Some(d) = e.get("draw").and_then(Value::as_bool) {
            draw = d;
        }
    }
    Ok((kind, draw))
}

fn v3(a: [f32; 3]) -> Value {
    json!({ "x": a[0], "y": a[1], "z": a[2] })
}

fn quat(q: [f32; 4]) -> Value {
    json!({ "x": q[0], "y": q[1], "z": q[2], "w": q[3] })
}

fn color(c: [f32; 3]) -> Value {
    json!({ "r": c[0], "g": c[1], "b": c[2], "a": 1.0 })
}

fn identity() -> Value {
    json!({ "translation": v3([0.0; 3]), "rotation": quat([0.0, 0.0, 0.0, 1.0]), "scale": v3([1.0; 3]) })
}

/// Engine brightness from the file's photometric units (decision 0549): candela / 25 for
/// point and spot lights (a 60 W bulb, about 70 cd, gives the engine's lamp of 2.8), lux as
/// it is for directional lights (1.0 is the engine's bright sun, a modelling tool's default
/// sun strength).
fn light_value(l: &FileLight, forward: [f32; 3], scale: f32) -> (&'static str, Value) {
    let point = l.intensity / 25.0 * scale;
    // Without a range, where the light has fallen to 1/20 of its brightness at 1 m.
    let range = l.range.unwrap_or_else(|| (point.max(0.0) * 20.0).sqrt()).max(0.1);
    match l.kind {
        FileLightKind::Directional => (
            "DirectionalLight",
            json!({ "direction": v3(forward), "color": color(l.color), "illuminance": l.intensity * scale }),
        ),
        FileLightKind::Point => (
            "PointLight",
            json!({ "color": color(l.color), "intensity": point, "range": range }),
        ),
        FileLightKind::Spot { inner, outer } => (
            "SpotLight",
            json!({
                "direction": v3(forward),
                "color": color(l.color),
                "intensity": point,
                "range": range,
                "inner_angle_degrees": inner.to_degrees(),
                "outer_angle_degrees": outer.to_degrees(),
            }),
        ),
    }
}

fn camera_value(c: &FileCamera) -> Value {
    let projection = match *c {
        FileCamera::Perspective { yfov, znear, zfar } => json!({ "Perspective": {
            "fov_y_degrees": yfov.to_degrees(), "near": znear, "far": zfar.unwrap_or(1000.0) } }),
        FileCamera::Orthographic { ymag, znear, zfar } => json!({ "Orthographic": {
            "height": ymag * 2.0, "near": znear, "far": zfar } }),
    };
    json!({ "projection": projection, "clear_color": color([0.5, 0.6, 0.75]) })
}

fn fixed_body() -> Value {
    json!({ "kind": "Fixed", "linear_damping": 0.0, "angular_damping": 0.0, "gravity_scale": 1.0,
            "lock_rotations": false })
}

fn collider_value(kind: ColKind, model: &str, lo: [f32; 3], hi: [f32; 3]) -> (Value, Option<Value>) {
    let shape = match kind {
        ColKind::Mesh => json!({ "TriMesh": { "model": model } }),
        ColKind::Convex => json!({ "ConvexHull": { "model": model } }),
        ColKind::Box | ColKind::Sensor => {
            let half = [0, 1, 2].map(|i| ((hi[i] - lo[i]) * 0.5).max(0.0));
            json!({ "Cuboid": { "half_extents": v3(half) } })
        }
    };
    let collider = json!({
        "shape": shape,
        "friction": 0.7,
        "restitution": 0.0,
        "density": 1.0,
        "sensor": kind == ColKind::Sensor,
    });
    // A box sits on the mesh, which need not be centred on the node.
    let center = [0, 1, 2].map(|i| (hi[i] + lo[i]) * 0.5);
    let offset = (matches!(kind, ColKind::Box | ColKind::Sensor) && center.iter().any(|c| c.abs() > 1e-6))
        .then(|| json!({ "translation": v3(center), "rotation": quat([0.0, 0.0, 0.0, 1.0]) }));
    (collider, offset)
}

/// The path of names from the root to each node: what keeps a node's key from one run to
/// the next. A name used twice under one parent gets `~2`, `~3` in file order.
fn paths(names: &[(Option<usize>, String)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    let mut used = BTreeSet::new();
    for (parent, name) in names {
        let base = match parent {
            Some(p) => format!("{}/{name}", out.get(*p).map_or("", String::as_str)),
            None => name.clone(),
        };
        let mut path = base.clone();
        let mut n = 1;
        while !used.insert(path.clone()) {
            n += 1;
            path = format!("{base}~{n}");
        }
        out.push(path);
    }
    out
}

/// Keys of an existing prefab file by node path, so a node keeps its key when the file is
/// made again. `None` when there is no such file.
/// Keys an earlier run gave: the root's, and each node's by its path of names.
struct OldKeys {
    root: u64,
    by_path: BTreeMap<String, u64>,
}

fn old_keys(path: &Path, shown: &str, file: &str) -> Result<Option<OldKeys>, Errors> {
    if !path.exists() {
        return Ok(None);
    }
    let text = crate::read_text(path, shown)?;
    let old = pf::parse(&text).map_err(|e| e.with_file(shown))?;
    // Only a prefab this operation made from the same file is written over.
    let ours = old.entities.iter().any(|e| {
        e.components
            .get("Model")
            .and_then(|m| m.get("asset"))
            .and_then(Value::as_str)
            .is_some_and(|a| piece::file_of(a) == file && a.len() > file.len())
    });
    if !ours {
        return Err(Diagnostic::error(
            codes::EXISTS,
            format!("`{shown}` exists and was not made from `{file}`"),
        )
        .fix("choose another `prefab` path; this operation writes over only prefabs it made")
        .into());
    }
    let Some(root) = old.entities.first().map(|e| e.id) else {
        return Ok(None);
    };
    let index: BTreeMap<u64, usize> = old.entities.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    let list: Vec<(Option<usize>, String)> = old
        .entities
        .iter()
        .skip(1)
        .map(|e| {
            let parent = e
                .components
                .get("ChildOf")
                .and_then(|c| c.get("parent"))
                .and_then(Value::as_u64)
                .filter(|p| *p != root)
                .and_then(|p| index.get(&p).map(|i| i - 1));
            (parent, e.name.clone().unwrap_or_default())
        })
        .collect();
    let keys = paths(&list)
        .into_iter()
        .zip(old.entities.iter().skip(1).map(|e| e.id))
        .collect();
    Ok(Some(OldKeys { root, by_path: keys }))
}

/// Entities of the prefab file made from `scene`: root first, then one per node.
struct Built {
    entities: Vec<SceneEntity>,
    counts: Counts,
}

/// What `build` needs beside the file's nodes.
struct BuildWith<'a> {
    file: &'a str,
    root_name: String,
    light_scale: f32,
    with_colliders: bool,
}

fn build(
    fs: &FileScene,
    with: BuildWith,
    old: Option<OldKeys>,
    notes: &mut Vec<String>,
    more: &mut usize,
) -> Result<Built, Errors> {
    let BuildWith {
        file,
        root_name,
        light_scale,
        with_colliders,
    } = with;
    let OldKeys {
        root,
        by_path: old_keys,
    } = old.unwrap_or(OldKeys {
        root: 1,
        by_path: BTreeMap::new(),
    });
    let names: Vec<(Option<usize>, String)> = fs.nodes.iter().map(|n| (n.parent, entity_name(n))).collect();
    let node_paths = paths(&names);
    let mut next = old_keys.values().copied().chain([root]).max().unwrap_or(1) + 1;
    let mut keys = Vec::with_capacity(fs.nodes.len());
    let mut taken = BTreeSet::from([root]);
    for p in &node_paths {
        let key = match old_keys.get(p) {
            Some(k) if taken.insert(*k) => *k,
            _ => {
                while !taken.insert(next) {
                    next += 1;
                }
                next
            }
        };
        keys.push(key);
    }
    let all_names: Vec<&str> = fs.names.iter().map(String::as_str).collect();
    let mut counts = Counts {
        nodes: fs.nodes.len(),
        ..Counts::default()
    };
    let mut entities = Vec::with_capacity(fs.nodes.len() + 1);
    entities.push(SceneEntity {
        id: root,
        name: Some(root_name),
        components: BTreeMap::from([("Transform".to_string(), identity())]),
    });
    for (i, n) in fs.nodes.iter().enumerate() {
        let parent = n.parent.and_then(|p| keys.get(p)).copied().unwrap_or(root);
        let mut c = BTreeMap::new();
        c.insert("Transform".to_string(), identity());
        c.insert(
            "ChildOf".to_string(),
            json!({
                "parent": parent,
                "translation": v3(n.translation),
                "rotation": quat(n.rotation),
                "scale": v3(n.scale),
            }),
        );
        let (kind, draw) =
            collider_rule(&n.name, n.extras.as_ref()).map_err(|m| bad(m, "fix the node's extras"))?;
        let model = format!("{file}#{}", piece::fragment(&all_names, n.index, true));
        match n.mesh {
            Some((lo, hi)) => {
                if draw {
                    c.insert("Model".to_string(), json!({ "asset": model }));
                    counts.meshes += 1;
                }
                if let Some(k) = kind {
                    if with_colliders {
                        let (col, offset) = collider_value(k, &model, lo, hi);
                        c.insert("Collider".to_string(), col);
                        // A level stands still: a fixed body, not the kinematic body a bare
                        // collider on a child would get (decision 0549).
                        c.insert("RigidBody".to_string(), fixed_body());
                        if let Some(o) = offset {
                            c.insert("ColliderOffset".to_string(), o);
                        }
                        counts.colliders += 1;
                    } else {
                        note(
                            notes,
                            more,
                            format!("node `{}`: no physics in this build, collider left out", n.name),
                        );
                    }
                }
            }
            None => {
                if n.skinned {
                    note(
                        notes,
                        more,
                        format!(
                            "node `{}`: skinned mesh left out (place the whole file as a Model to animate it)",
                            n.name
                        ),
                    );
                }
                if kind.is_some() {
                    note(
                        notes,
                        more,
                        format!("node `{}`: a collider needs a mesh, left out", n.name),
                    );
                }
            }
        }
        if let Some(l) = &n.light {
            let (name, value) = light_value(l, n.forward, light_scale);
            c.insert(name.to_string(), value);
            counts.lights += 1;
        }
        if let Some(cam) = &n.camera {
            c.insert("Camera".to_string(), camera_value(cam));
            counts.cameras += 1;
        }
        entities.push(SceneEntity {
            id: keys[i],
            name: Some(names[i].1.clone()),
            components: c,
        });
    }
    Ok(Built { entities, counts })
}

fn entity_name(n: &FileNode) -> String {
    if n.name.is_empty() {
        format!("node {}", n.index)
    } else {
        n.name.clone()
    }
}

fn instantiate(agent: &mut Agent, input: Input) -> Result<Output, Errors> {
    let lower = input.file.to_ascii_lowercase();
    if !(lower.ends_with(".glb") || lower.ends_with(".gltf")) || input.file.contains('#') {
        return Err(bad(
            format!("`{}` is not a glTF file", input.file),
            "give a .glb or .gltf file, relative to the scene's folder, without a #piece",
        ));
    }
    let scale = input.light_scale.unwrap_or(1.0);
    if !scale.is_finite() || scale < 0.0 {
        return Err(bad(
            "light_scale must be a finite number of 0 or more".into(),
            "use 1 for the unit rule",
        ));
    }
    let scene_path = agent.resolve(&input.scene)?;
    let dir = scene_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let gltf = pf::join(&dir, &input.file);
    if !gltf.starts_with(pf::join(agent.root(), ".")) {
        return Err(
            Diagnostic::error(codes::PATH, format!("`{}` is outside the project", input.file))
                .fix("keep model files inside the project folder")
                .into(),
        );
    }
    let fs = FileScene::load(&gltf).map_err(|m| {
        Errors::from(
            Diagnostic::error(codes::BAD_INPUT, m)
                .file(&input.file)
                .fix("check the path (relative to the scene's folder) and that the file opens"),
        )
    })?;
    let stem = Path::new(&input.file)
        .file_stem()
        .map_or_else(|| "level".to_string(), |s| s.to_string_lossy().into_owned());
    let root_name = input.name.clone().unwrap_or(stem);
    let with = BuildWith {
        file: &input.file,
        root_name,
        light_scale: scale,
        with_colliders: agent.registry().get("Collider").is_some(),
    };
    let (mut notes, mut more) = (Vec::new(), 0);

    if input.entities {
        let built = build(&fs, with, None, &mut notes, &mut more)?;
        return place_plain(agent, input, built, notes, more);
    }

    let rel = match &input.prefab {
        Some(p) => p.clone(),
        None => {
            let base = input
                .file
                .rsplit_once('.')
                .map_or(input.file.as_str(), |(b, _)| b);
            format!("{base}{}", pf::EXT)
        }
    };
    let path = prefab::prefab_file_path(agent, &input.scene, &rel)?;
    let old = old_keys(&path, &rel, &input.file)?;
    let built = build(&fs, with, old, &mut notes, &mut more)?;
    let file = PrefabFile {
        entities: built.entities,
    };
    pf::check(&file, agent.registry(), None).map_err(|e| e.with_file(&rel))?;
    let text = pf::to_text(&file);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                Errors::from(Diagnostic::error(
                    engine_core::error::codes::IO_WRITE,
                    format!("cannot make the folder of {rel}: {e}"),
                ))
            })?;
        }
        write_atomic(&path, &rel, text.as_bytes())?;
    }
    if more > 0 {
        notes.push(format!("{more} more notes"));
    }
    let roots = prefab::copy_roots(agent, &input.scene, &rel)?;
    if roots.is_empty() {
        let (root, count, diff) = prefab::place_copy(agent, &input.scene, &rel, input.at, input.name)?;
        return Ok(Output {
            scene: input.scene,
            prefab: Some(rel),
            action: "placed".into(),
            root: Some(root),
            count,
            synced: None,
            made: built.counts,
            notes,
            diff: Some(diff),
        });
    }
    let [copies, changed, added, removed] = prefab::sync_copies(agent, &input.scene, &rel)?;
    Ok(Output {
        scene: input.scene,
        prefab: Some(rel),
        action: "synced".into(),
        root: None,
        count: copies,
        synced: Some([changed, added, removed]),
        made: built.counts,
        notes,
        diff: None,
    })
}

/// Plain entities with fresh ids, root at `at`, no link to a file.
fn place_plain(
    agent: &mut Agent,
    input: Input,
    built: Built,
    mut notes: Vec<String>,
    more: usize,
) -> Result<Output, Errors> {
    if more > 0 {
        notes.push(format!("{more} more notes"));
    }
    let target = EditTarget {
        scene: Some(input.scene.clone()),
        session: None,
    };
    let path = agent.resolve(&input.scene)?;
    let text = crate::read_text(&path, &input.scene)?;
    let current = engine_core::scene::parse(&text).map_err(|e| e.with_file(&input.scene))?;
    let first = current.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1;
    let mut placed = copy::copy_entities(&built.entities, first, agent.registry())?;
    if let (Some(r), Some(at)) = (placed.first_mut(), input.at) {
        r.components.insert("Transform".into(), at);
    }
    let root = placed.first().map(|e| e.id);
    let count = placed.len();
    let (scene, diff) = apply(agent, &target, |s, _| {
        s.entities.extend(placed);
        Ok(())
    })?;
    Ok(Output {
        scene,
        prefab: None,
        action: "placed".into(),
        root,
        count,
        synced: None,
        made: built.counts,
        notes,
        diff: Some(diff),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn naming_rule_reads_endings_prefixes_and_extras() {
        let r = |n: &str| collider_rule(n, None).unwrap();
        assert_eq!(r("Floor-col"), (Some(ColKind::Mesh), true));
        assert_eq!(r("Floor_COLONLY"), (Some(ColKind::Mesh), false));
        assert_eq!(r("Rock-convcol"), (Some(ColKind::Convex), true));
        assert_eq!(r("Rock-convcolonly"), (Some(ColKind::Convex), false));
        assert_eq!(r("Crate_boxcol"), (Some(ColKind::Box), true));
        assert_eq!(r("Goal-sensor"), (Some(ColKind::Sensor), false));
        assert_eq!(r("UBX_Wall"), (Some(ColKind::Box), false));
        assert_eq!(r("UCX_Wall_01"), (Some(ColKind::Convex), false));
        assert_eq!(r("Protocol"), (None, true));
        assert_eq!(r("-col"), (None, true));
        let e = json!({ "collider": "box" });
        assert_eq!(
            collider_rule("Floor-col", Some(&e)).unwrap(),
            (Some(ColKind::Box), true)
        );
        let e = json!({ "collider": "none", "draw": false });
        assert_eq!(collider_rule("Floor-col", Some(&e)).unwrap(), (None, false));
        assert!(collider_rule("x", Some(&json!({ "collider": "cone" }))).is_err());
    }

    #[test]
    fn paths_number_repeated_names() {
        let list = vec![
            (None, "Room".to_string()),
            (Some(0), "Lamp".to_string()),
            (Some(0), "Lamp".to_string()),
            (None, "Room".to_string()),
        ];
        assert_eq!(paths(&list), ["Room", "Room/Lamp", "Room/Lamp~2", "Room~2"]);
    }
}

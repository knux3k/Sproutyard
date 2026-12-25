//! Level blockout and placement operations (WLD-6, decision 0435): `blockout_add`,
//! `entity_array`, `entity_align` and `scene_measure`.
//!
//! They are compound edits built on `crate::edit::apply`: each reads the target (a scene
//! file or a live session) as scene data, changes it in one validated edit, and reports a
//! few numbers instead of a per-entity diff, so a 200-entity level costs a handful of short
//! answers. Nothing here needs physics or a GPU: sizes come from the `Collider` shape or the
//! built-in model, and the ground ray is tested against fixed colliders in the scene data.
//!
//! Ownership: every function borrows the `Scene` it is given; the only heap data kept is the
//! `Vec` of entities a call builds, which is moved into the scene.

use crate::bad_input as bad;
use crate::edit::{EditTarget, apply, load_pending, placement, vec3, world_placement};
use crate::{Agent, Op, codes, op, read_text};
use engine_core::scene::{self, Scene, SceneEntity};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "blockout_add",
            "Add a box, ramp, stairs, cylinder or wall to a scene with Transform, Model, Material and a \
             fixed Collider, in metres. `position` is the middle of the bottom face, `size` is \
             [width x, height y, depth z]. A ramp rises toward +Z (`yaw_degrees` turns it); stairs \
             are solid; a wall may end at `to` [x, z]. `dry_run` changes nothing.",
            true,
            blockout_add,
        ),
        op(
            "entity_array",
            "Copy an entity along a line (`Line`: offset, count), over a grid (`Grid`: counts, spacing; \
             the source is cell 0,0,0) or around a circle in the XZ plane (`Circle`: centre, radius, \
             count). Copies get the next free ids and the name `<name>_<n>`. `dry_run` reports only.",
            true,
            entity_array,
        ),
        op(
            "entity_align",
            "Place entities: `Ground` drops each straight down onto the highest fixed collider under its footprint \
             (centre and corners), resting its bottom on it, `Grid` snaps positions to a cell size (0 leaves an axis alone), `Spread` puts \
             them evenly on the line from one point to another, in the order given. `dry_run` reports only.",
            true,
            entity_align,
        ),
        op(
            "scene_measure",
            "Measure a scene without running it: `Entity` or `Scene` bounds, `Distance` between two \
             entities (centres and the gap), or `Near` a point (boxes in a radius, \
             nearest first, paged). Boxes are axis-aligned, from the Collider or the Model (glTF \
             at rest pose); others count as points.",
            false,
            scene_measure,
        ),
    ]
}

/// Most entities one call may create (memory rule: bounded).
const MAX_NEW: usize = 5000;
/// Most numbers or ids a report lists; the rest is a count.
const LIST: usize = 20;

type V3 = [f32; 3];

fn finite(v: &[f32], what: &str) -> Result<(), Errors> {
    if v.iter().all(|n| n.is_finite() && n.abs() <= 1.0e6) {
        Ok(())
    } else {
        Err(bad(
            format!("`{what}` must be finite numbers within 1000000"),
            "pass plain numbers in metres",
        ))
    }
}

fn positive(v: &[f32], what: &str) -> Result<(), Errors> {
    finite(v, what)?;
    if v.iter().all(|n| *n > 0.0) {
        Ok(())
    } else {
        Err(bad(
            format!("`{what}` must be above 0 on every axis"),
            "sizes are in metres",
        ))
    }
}

// --- small vector and quaternion helpers (x, y, z, w) ---

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn mul(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

fn len(a: V3) -> f32 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn qrot(q: [f32; 4], v: V3) -> V3 {
    let u = [q[0], q[1], q[2]];
    let cross = |a: V3, b: V3| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let t = cross(u, v).map(|n| 2.0 * n);
    let c = cross(u, t);
    [
        v[0] + q[3] * t[0] + c[0],
        v[1] + q[3] * t[1] + c[1],
        v[2] + q[3] * t[2] + c[2],
    ]
}

fn qconj(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

fn about_y(degrees: f32) -> [f32; 4] {
    let h = degrees.to_radians() * 0.5;
    [0.0, h.sin(), 0.0, h.cos()]
}

fn about_x(radians: f32) -> [f32; 4] {
    let h = radians * 0.5;
    [h.sin(), 0.0, 0.0, h.cos()]
}

/// Rounded for the scene text and for answers: 1e-5 m is far below anything a level needs.
fn round(v: f32) -> f64 {
    (f64::from(v) * 1.0e5).round() / 1.0e5
}

fn round3(v: V3) -> V3 {
    v.map(|n| (n * 1000.0).round() / 1000.0)
}

fn xyz(v: V3) -> Value {
    json!({ "x": round(v[0]), "y": round(v[1]), "z": round(v[2]) })
}

// --- placement and bounds of scene data ---

/// An entity's world placement: translation, rotation (x, y, z, w) and scale.
struct Place {
    t: V3,
    q: [f32; 4],
    s: V3,
}

fn place_of(scene: &Scene, e: &SceneEntity) -> Place {
    let t = if e.components.contains_key("ChildOf") {
        world_placement(scene, e.id, 0)
    } else {
        let mut t = placement(e.components.get("Transform"));
        if let Some(p) = e.components.get("Position") {
            t.translation = vec3(Some(p), 0.0);
        }
        t
    };
    Place {
        t: [t.translation.x, t.translation.y, t.translation.z],
        q: [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
        s: [t.scale.x, t.scale.y, t.scale.z],
    }
}

fn num(v: Option<&Value>, key: &str) -> f32 {
    v.and_then(|v| v.get(key))
        .and_then(Value::as_f64)
        .map_or(0.0, |n| n as f32)
}

/// Boxes of the glTF models a scene uses (WLD-8), read once per call from the files' vertex
/// data, never from pixels. Keyed by the `Model` asset string; `None` for a file that does
/// not load, which then counts as a point like any entity of unknown size.
#[derive(Default)]
struct Models(BTreeMap<String, Option<(V3, V3)>>);

impl Models {
    /// Reads each distinct model file of `entities` once, from `base` (the scene file's folder,
    /// where the engine looks for assets). Built-in shapes are answered by name in
    /// `local_box` and are not listed.
    fn of(entities: &[SceneEntity], base: &std::path::Path) -> Self {
        let mut boxes = BTreeMap::new();
        for e in entities {
            let Some(asset) = e
                .components
                .get("Model")
                .and_then(|m| m.get("asset"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if asset.starts_with("primitive:") || boxes.contains_key(asset) {
                continue;
            }
            let b = engine_assets::load_bounds(asset, base)
                .ok()
                .map(|(lo, hi)| (lo.to_array(), hi.to_array()));
            boxes.insert(asset.to_string(), b);
        }
        Self(boxes)
    }
}

/// The folder a target's assets are found in: the scene file's folder, for a live session
/// the folder of the scene it started from.
fn base_of(agent: &mut Agent, target: &EditTarget) -> PathBuf {
    let file = match (&target.scene, &target.session) {
        (Some(f), None) => Some(f.clone()),
        (None, Some(id)) => crate::session::get_mut(agent, id).ok().map(|s| s.scene.clone()),
        _ => None,
    };
    file.and_then(|f| agent.resolve(&f).ok())
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default()
}

/// The box (min, max) an entity fills before scale and rotation, from its `Collider` shape,
/// else its `Model`: a built-in shape by name, a glTF file from `models`. `None`: the entity
/// has no size the engine knows.
fn local_box(e: &SceneEntity, models: &Models) -> Option<(V3, V3)> {
    if let Some(shape) = e.components.get("Collider").and_then(|c| c.get("shape")) {
        let sym = |h: V3| (h.map(|n| -n), h);
        if let Some(c) = shape.get("Cuboid") {
            return Some(sym(vec3_arr(c.get("half_extents"))));
        }
        if let Some(c) = shape.get("RoundCuboid") {
            let b = num(Some(c), "border");
            return Some(sym(vec3_arr(c.get("half_extents")).map(|n| n + b)));
        }
        if let Some(c) = shape.get("Ball") {
            let r = num(Some(c), "radius");
            return Some(sym([r, r, r]));
        }
        if let Some(c) = shape.get("Capsule") {
            let (r, h) = (num(Some(c), "radius"), num(Some(c), "half_height"));
            return Some(sym([r, h + r, r]));
        }
        if let Some(c) = shape.get("Cylinder") {
            let (r, h) = (num(Some(c), "radius"), num(Some(c), "half_height"));
            return Some(sym([r, h, r]));
        }
    }
    let asset = e.components.get("Model")?.get("asset")?.as_str()?;
    let Some(name) = asset.strip_prefix("primitive:") else {
        return models.0.get(asset).copied().flatten();
    };
    let half = |x: f32, y: f32, z: f32| Some(([-x, -y, -z], [x, y, z]));
    match name {
        "cube" | "sphere" | "cylinder" | "cone" => half(0.5, 0.5, 0.5),
        "plane" | "grid" => half(0.5, 0.0, 0.5),
        "capsule" => half(0.5, 1.0, 0.5),
        _ => {
            let mut p = name.strip_prefix("capsule:")?.split(':');
            let r: f32 = p.next()?.parse().ok()?;
            let h: f32 = p.next()?.parse().ok()?;
            half(r, h + r, r)
        }
    }
}

fn vec3_arr(v: Option<&Value>) -> V3 {
    [num(v, "x"), num(v, "y"), num(v, "z")]
}

/// World axis-aligned box of an entity; a point (min = max) when it has no known size.
/// The second value is true for a real box.
fn world_box(scene: &Scene, e: &SceneEntity, models: &Models) -> (V3, V3, bool) {
    let p = place_of(scene, e);
    let Some((lo, hi)) = local_box(e, models) else {
        return (p.t, p.t, false);
    };
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for i in 0..8 {
        let c = [
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ];
        let w = add(qrot(p.q, mul(c, p.s)), p.t);
        for a in 0..3 {
            min[a] = min[a].min(w[a]);
            max[a] = max[a].max(w[a]);
        }
    }
    (min, max, true)
}

/// Distance from `p` to the box (0 inside).
fn box_distance(p: V3, min: V3, max: V3) -> f32 {
    let mut d = [0.0; 3];
    for a in 0..3 {
        d[a] = (min[a] - p[a]).max(p[a] - max[a]).max(0.0);
    }
    len(d)
}

// --- reading and editing a target ---

/// The target's scene as data: a file as written (pending edits flushed), or a session's
/// live world.
fn read_target(agent: &mut Agent, target: &EditTarget) -> Result<(String, Scene), Errors> {
    match (&target.scene, &target.session) {
        (Some(file), None) => {
            agent.scenes.flush()?;
            let path = agent.resolve(file)?;
            let text = read_text(&path, file)?;
            let scene = scene::parse(&text).map_err(|e| e.with_file(file))?;
            Ok((file.clone(), scene))
        }
        (None, Some(id)) => {
            load_pending(agent, id)?;
            let session = crate::session::get_mut(agent, id)?;
            Ok((format!("session {id}"), session.sim.snapshot()))
        }
        _ => Err(Diagnostic::error(
            codes::TARGET,
            "this operation needs exactly one of `scene` and `session`",
        )
        .fix("pass `scene` for a file, or `session` for a live world")
        .into()),
    }
}

/// Runs `change` as one validated edit, or, for `dry_run`, on a copy that is checked against
/// the schema and then dropped. Returns what the target is called.
fn edit_scene(
    agent: &mut Agent,
    target: &EditTarget,
    dry_run: bool,
    change: impl FnOnce(&mut Scene, &str) -> Result<(), Errors>,
) -> Result<String, Errors> {
    if !dry_run {
        return apply(agent, target, change).map(|(shown, _)| shown);
    }
    let (shown, mut scene) = read_target(agent, target)?;
    change(&mut scene, &shown)?;
    // A scene file's game may declare its own components (decision 0366), as a real edit reads.
    let dir = match &target.scene {
        Some(file) => agent
            .resolve(file)?
            .parent()
            .map(PathBuf::from)
            .unwrap_or_default(),
        None => PathBuf::new(),
    };
    let registry = agent.registry_for(&dir)?;
    scene::format_text(&scene.to_text(), &registry).map_err(|mut e| {
        for d in &mut e.0 {
            d.line = None;
            d.column = None;
        }
        e
    })?;
    Ok(shown)
}

fn next_id(scene: &Scene) -> u64 {
    scene.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1
}

fn no_entity(id: u64, target: &str) -> Errors {
    Diagnostic::error(codes::NO_ENTITY, format!("{target} has no entity {id}"))
        .entity(id)
        .fix("`observe_tree` lists the entities")
        .into()
}

/// Moves an entity to `t`: its `Transform` and its `Position`, whichever it has.
fn set_translation(e: &mut SceneEntity, t: V3) -> Result<(), Errors> {
    if e.components.contains_key("ChildOf") {
        return Err(Diagnostic::error(
            codes::BAD_INPUT,
            format!("entity {} follows a parent (`ChildOf`)", e.id),
        )
        .entity(e.id)
        .fix("move the parent, or set `ChildOf` with `component_set`")
        .into());
    }
    let mut set = false;
    if let Some(tr) = e
        .components
        .get_mut("Transform")
        .and_then(|c| c.get_mut("translation"))
    {
        *tr = xyz(t);
        set = true;
    }
    if let Some(p) = e.components.get_mut("Position") {
        *p = xyz(t);
        set = true;
    }
    if set {
        Ok(())
    } else {
        Err(Diagnostic::error(
            codes::BAD_INPUT,
            format!("entity {} has no `Transform` or `Position`", e.id),
        )
        .entity(e.id)
        .fix("add a `Transform` with `component_set` first")
        .into())
    }
}

fn translation_of(scene: &Scene, e: &SceneEntity) -> V3 {
    place_of(scene, e).t
}

// --- reports ---

#[derive(Serialize, JsonSchema)]
pub struct Bounds {
    pub min: V3,
    pub max: V3,
    pub size: V3,
}

fn bounds(min: V3, max: V3) -> Bounds {
    Bounds {
        min: round3(min),
        max: round3(max),
        size: round3(sub(max, min)),
    }
}

#[derive(Serialize, JsonSchema)]
pub struct PlacedOutput {
    /// The scene file or session, as in every edit.
    pub target: String,
    /// True when nothing was changed.
    pub dry_run: bool,
    /// Entities created.
    pub count: usize,
    pub first_id: u64,
    pub last_id: u64,
    /// The box around what was created.
    pub bounds: Bounds,
}

/// Report for entities `first..first + count` (ids are consecutive from `first`).
fn placed(
    target: String,
    dry_run: bool,
    scene: &Scene,
    models: &Models,
    first: u64,
    count: usize,
) -> Option<PlacedOutput> {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for e in scene
        .entities
        .iter()
        .filter(|e| e.id >= first && e.id < first + count as u64)
    {
        let (lo, hi, _) = world_box(scene, e, models);
        for a in 0..3 {
            min[a] = min[a].min(lo[a]);
            max[a] = max[a].max(hi[a]);
        }
    }
    (count > 0).then(|| PlacedOutput {
        target,
        dry_run,
        count,
        first_id: first,
        last_id: first + count as u64 - 1,
        bounds: bounds(min, max),
    })
}

fn nothing_made() -> Errors {
    bad("nothing to create", "give a count of 1 or more")
}

// --- blockout_add ---

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockKind {
    Box,
    Ramp,
    Stairs,
    Cylinder,
    Wall,
}

#[derive(Deserialize, JsonSchema)]
pub struct BlockoutAddInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub kind: BlockKind,
    /// Middle of the bottom face, metres.
    pub position: V3,
    /// Width (x), height (y) and depth (z) in metres. Ramp: depth is the run, height the rise.
    /// Cylinder: x is the diameter and z is ignored. Wall: x is the length (ignored with `to`),
    /// z the thickness.
    pub size: V3,
    /// Turn about +Y in degrees (counter-clockwise seen from above).
    #[serde(default)]
    pub yaw_degrees: f32,
    /// Name; the default is the kind. Stairs add `_<n>` to each step.
    pub name: Option<String>,
    /// Linear red, green, blue 0..1; default a mid grey.
    pub color: Option<V3>,
    /// Stairs: number of steps (1 to 64); default one per 0.2 m of height.
    pub steps: Option<u32>,
    /// Ramp: thickness of the slab in metres; default 0.2.
    pub thickness: Option<f32>,
    /// Wall: end point [x, z]; the wall runs from `position` to there.
    pub to: Option<[f32; 2]>,
    /// Check and report without changing anything.
    #[serde(default)]
    pub dry_run: bool,
}

/// One box or cylinder of a blockout, in the piece's own frame (origin: bottom centre).
struct Part {
    cylinder: bool,
    centre: V3,
    q: [f32; 4],
    scale: V3,
}

fn parts(input: &BlockoutAddInput, size: V3) -> Result<Vec<Part>, Errors> {
    let [w, h, d] = size;
    let upright = [0.0, 0.0, 0.0, 1.0];
    Ok(match input.kind {
        BlockKind::Box | BlockKind::Wall => vec![Part {
            cylinder: false,
            centre: [0.0, h / 2.0, 0.0],
            q: upright,
            scale: size,
        }],
        BlockKind::Cylinder => vec![Part {
            cylinder: true,
            centre: [0.0, h / 2.0, 0.0],
            q: upright,
            scale: [w, h, w],
        }],
        BlockKind::Ramp => {
            // The top face runs from the ground at the near edge to `h` at the far edge; the
            // slab hangs below it.
            let t = input.thickness.unwrap_or(0.2);
            positive(&[t], "thickness")?;
            let run = (h * h + d * d).sqrt();
            let slope = h.atan2(d);
            let normal = [0.0, d / run, -h / run];
            let mid = [0.0, h / 2.0, 0.0];
            vec![Part {
                cylinder: false,
                centre: sub(mid, normal.map(|n| n * t / 2.0)),
                q: about_x(-slope),
                scale: [w, t, run],
            }]
        }
        BlockKind::Stairs => {
            let n = input.steps.unwrap_or_else(|| (h / 0.2).ceil() as u32);
            if !(1..=64).contains(&n) {
                return Err(bad("`steps` must be 1 to 64", "use fewer, taller steps"));
            }
            (0..n)
                .map(|i| {
                    let top = h * (i + 1) as f32 / n as f32;
                    Part {
                        cylinder: false,
                        centre: [0.0, top / 2.0, -d / 2.0 + (i as f32 + 0.5) * d / n as f32],
                        q: upright,
                        scale: [w, top, d / n as f32],
                    }
                })
                .collect()
        }
    })
}

fn block_entity(id: u64, name: Option<String>, part: &Part, at: V3, yaw: [f32; 4], color: V3) -> SceneEntity {
    let t = add(at, qrot(yaw, part.centre));
    let q = qmul(yaw, part.q);
    let (asset, shape) = if part.cylinder {
        (
            "primitive:cylinder",
            json!({ "Cylinder": { "half_height": 0.5, "radius": 0.5 } }),
        )
    } else {
        (
            "primitive:cube",
            json!({ "Cuboid": { "half_extents": { "x": 0.5, "y": 0.5, "z": 0.5 } } }),
        )
    };
    let components = [
        (
            "Transform".to_string(),
            json!({
                "translation": xyz(t),
                "rotation": { "x": round(q[0]), "y": round(q[1]), "z": round(q[2]), "w": round(q[3]) },
                "scale": xyz(part.scale),
            }),
        ),
        ("Model".to_string(), json!({ "asset": asset })),
        (
            "Material".to_string(),
            json!({
                "base_color": { "r": color[0], "g": color[1], "b": color[2], "a": 1.0 },
                "metallic": 0.0,
                "roughness": 0.8,
            }),
        ),
        (
            "Collider".to_string(),
            json!({ "shape": shape, "friction": 0.7, "restitution": 0.0, "density": 1.0, "sensor": false }),
        ),
    ];
    SceneEntity {
        id,
        name,
        components: components.into_iter().collect(),
    }
}

fn blockout_add(agent: &mut Agent, input: BlockoutAddInput) -> Result<PlacedOutput, Errors> {
    finite(&input.position, "position")?;
    finite(&[input.yaw_degrees], "yaw_degrees")?;
    let color = input.color.unwrap_or([0.6, 0.6, 0.6]);
    if color.iter().any(|c| !(0.0..=1.0).contains(c)) {
        return Err(bad("`color` channels must be 0 to 1", "linear red, green, blue"));
    }
    let mut size = input.size;
    let mut at = input.position;
    let mut yaw = input.yaw_degrees;
    if let (BlockKind::Wall, Some(to)) = (input.kind, input.to) {
        finite(&to, "to")?;
        let (dx, dz) = (to[0] - at[0], to[1] - at[2]);
        size[0] = dx.hypot(dz);
        if size[0] <= 0.0 {
            return Err(bad(
                "`to` is where the wall starts",
                "give an end point away from `position`",
            ));
        }
        yaw = (-dz).atan2(dx).to_degrees();
        // `position` is the start; the box is centred on the wall.
        at = [at[0] + dx / 2.0, at[1], at[2] + dz / 2.0];
    } else if input.to.is_some() {
        return Err(bad("`to` is only for walls", "remove it, or use kind `Wall`"));
    }
    positive(&size, "size")?;
    let parts = parts(&input, size)?;
    let yaw_q = about_y(yaw);
    let base = input
        .name
        .clone()
        .unwrap_or_else(|| format!("{:?}", input.kind).to_lowercase());
    let many = parts.len() > 1;
    let mut first = 0;
    let mut made = 0;
    let mut result = None;
    let target = edit_scene(agent, &input.target, input.dry_run, |scene, shown| {
        first = next_id(scene);
        for (i, part) in parts.iter().enumerate() {
            let name = if many {
                format!("{base}_{}", i + 1)
            } else {
                base.clone()
            };
            scene
                .entities
                .push(block_entity(first + i as u64, Some(name), part, at, yaw_q, color));
        }
        made = parts.len();
        result = placed(
            shown.to_string(),
            input.dry_run,
            scene,
            &Models::default(),
            first,
            made,
        );
        Ok(())
    })?;
    result
        .map(|r| PlacedOutput { target, ..r })
        .ok_or_else(nothing_made)
}

// --- entity_array ---

#[derive(Deserialize, JsonSchema)]
pub enum ArrayPattern {
    /// `count` copies, the n-th at `n * offset` from the source.
    Line { offset: V3, count: u32 },
    /// `counts` cells along x, y and z; the source is cell (0, 0, 0). `spacing` is per axis.
    Grid { counts: [u32; 3], spacing: V3 },
    /// `count` copies evenly around `centre` at `radius` in the XZ plane, the first on +X
    /// turned by `start_degrees` (counter-clockwise from above).
    Circle {
        centre: V3,
        radius: f32,
        count: u32,
        #[serde(default)]
        start_degrees: f32,
    },
}

#[derive(Deserialize, JsonSchema)]
pub struct EntityArrayInput {
    #[serde(flatten)]
    pub target: EditTarget,
    /// The entity to copy. It stays where it is.
    pub id: u64,
    pub pattern: ArrayPattern,
    #[serde(default)]
    pub dry_run: bool,
}

fn array_points(pattern: &ArrayPattern, from: V3) -> Result<Vec<V3>, Errors> {
    let too_many = || {
        bad(
            format!("an array makes at most {MAX_NEW} copies"),
            "split it into several calls",
        )
    };
    Ok(match pattern {
        ArrayPattern::Line { offset, count } => {
            finite(offset, "offset")?;
            if *count as usize > MAX_NEW {
                return Err(too_many());
            }
            (1..=*count)
                .map(|i| add(from, offset.map(|n| n * i as f32)))
                .collect()
        }
        ArrayPattern::Grid { counts, spacing } => {
            finite(spacing, "spacing")?;
            let total = counts.iter().try_fold(1usize, |a, c| a.checked_mul(*c as usize));
            if total.is_none_or(|t| t > MAX_NEW + 1) {
                return Err(too_many());
            }
            let mut out = Vec::new();
            for z in 0..counts[2] {
                for y in 0..counts[1] {
                    for x in 0..counts[0] {
                        if (x, y, z) != (0, 0, 0) {
                            out.push(add(from, mul(*spacing, [x as f32, y as f32, z as f32])));
                        }
                    }
                }
            }
            out
        }
        ArrayPattern::Circle {
            centre,
            radius,
            count,
            start_degrees,
        } => {
            finite(centre, "centre")?;
            finite(&[*radius, *start_degrees], "radius")?;
            if *count as usize > MAX_NEW {
                return Err(too_many());
            }
            (0..*count)
                .map(|i| {
                    let a = start_degrees.to_radians() + std::f32::consts::TAU * i as f32 / *count as f32;
                    add(*centre, [radius * a.cos(), 0.0, -radius * a.sin()])
                })
                .collect()
        }
    })
}

fn entity_array(agent: &mut Agent, input: EntityArrayInput) -> Result<PlacedOutput, Errors> {
    let id = input.id;
    let mut result = None;
    let base = base_of(agent, &input.target);
    let target = edit_scene(agent, &input.target, input.dry_run, |scene, shown| {
        let source = scene
            .entities
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| no_entity(id, shown))?;
        let points = array_points(&input.pattern, translation_of(scene, source))?;
        let models = Models::of(std::slice::from_ref(source), &base);
        let first = next_id(scene);
        // One clone per copy is the point of the operation.
        let copies: Vec<SceneEntity> = points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut copy = source.clone();
                copy.id = first + i as u64;
                copy.name = source.name.as_ref().map(|n| format!("{n}_{}", i + 1));
                set_translation(&mut copy, *p).map(|()| copy)
            })
            .collect::<Result<_, _>>()?;
        let made = copies.len();
        scene.entities.extend(copies);
        result = placed(shown.to_string(), input.dry_run, scene, &models, first, made);
        Ok(())
    })?;
    result
        .map(|r| PlacedOutput { target, ..r })
        .ok_or_else(nothing_made)
}

// --- entity_align ---

#[derive(Deserialize, JsonSchema)]
pub enum AlignMode {
    /// Drop each entity straight down onto the nearest fixed `Collider` below its bottom
    /// centre (the entities listed are not ground for each other). `from_above` starts the
    /// ray that many metres above the bottom, to lift something sunk into the ground.
    Ground {
        #[serde(default)]
        from_above: f32,
    },
    /// Snap each position to a multiple of `cell` on every axis where `cell` is above 0.
    Grid { cell: V3 },
    /// Spread the entities evenly from `from` (first) to `to` (last), in the order of `ids`.
    Spread { from: V3, to: V3 },
}

#[derive(Deserialize, JsonSchema)]
pub struct EntityAlignInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub ids: Vec<u64>,
    pub mode: AlignMode,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct Moved {
    pub id: u64,
    pub to: V3,
}

#[derive(Serialize, JsonSchema)]
pub struct AlignOutput {
    pub target: String,
    pub dry_run: bool,
    /// Entities moved (or, in a dry run, that would move).
    pub moved: usize,
    /// The first few moves.
    pub first: Vec<Moved>,
    /// Entities `Ground` found nothing under (first 20); they did not move.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unplaced: Vec<u64>,
    pub unplaced_total: usize,
}

/// Distance along the ray (origin `o`, unit direction `d`) to the surface of the collider on
/// `e`, entering from outside; `None` for a miss, a start inside, or an unsupported shape
/// (mesh colliders).
fn hit_collider(scene: &Scene, e: &SceneEntity, o: V3, d: V3) -> Option<f32> {
    let c = e.components.get("Collider")?;
    if c.get("sensor").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let shape = c.get("shape")?;
    let p = place_of(scene, e);
    if p.s.contains(&0.0) {
        return None;
    }
    // Into the shape's own frame; the ray parameter is unchanged by an affine map.
    let qi = qconj(p.q);
    let lo = qrot(qi, sub(o, p.t));
    let lo = [lo[0] / p.s[0], lo[1] / p.s[1], lo[2] / p.s[2]];
    let ld = qrot(qi, d);
    let ld = [ld[0] / p.s[0], ld[1] / p.s[1], ld[2] / p.s[2]];
    if let Some(s) = shape.get("Cuboid") {
        return hit_box(lo, ld, vec3_arr(s.get("half_extents")));
    }
    if let Some(s) = shape.get("RoundCuboid") {
        let b = num(Some(s), "border");
        return hit_box(lo, ld, vec3_arr(s.get("half_extents")).map(|n| n + b));
    }
    if let Some(s) = shape.get("Ball") {
        return hit_ball(lo, ld, [0.0; 3], num(Some(s), "radius"));
    }
    let (r, h) = {
        let s = shape.get("Cylinder").or_else(|| shape.get("Capsule"))?;
        (num(Some(s), "radius"), num(Some(s), "half_height"))
    };
    let side = hit_cylinder(lo, ld, r, h);
    if shape.get("Capsule").is_none() {
        return side;
    }
    [
        side,
        hit_ball(lo, ld, [0.0, h, 0.0], r),
        hit_ball(lo, ld, [0.0, -h, 0.0], r),
    ]
    .into_iter()
    .flatten()
    .min_by(f32::total_cmp)
}

fn hit_box(o: V3, d: V3, half: V3) -> Option<f32> {
    let (mut t0, mut t1) = (0.0f32, f32::MAX);
    for a in 0..3 {
        if d[a].abs() < 1.0e-9 {
            if o[a].abs() > half[a] {
                return None;
            }
            continue;
        }
        let (a0, a1) = ((-half[a] - o[a]) / d[a], (half[a] - o[a]) / d[a]);
        let (near, far) = (a0.min(a1), a0.max(a1));
        if near > t0 {
            t0 = near;
        }
        t1 = t1.min(far);
        if t0 > t1 {
            return None;
        }
    }
    // A start inside the box (t0 stayed 0) is not a hit.
    (t0 > 0.0 || o.iter().zip(half).any(|(c, h)| c.abs() >= h)).then_some(t0)
}

fn hit_ball(o: V3, d: V3, c: V3, r: f32) -> Option<f32> {
    let m = sub(o, c);
    let a = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let b = m[0] * d[0] + m[1] * d[1] + m[2] * d[2];
    let k = m[0] * m[0] + m[1] * m[1] + m[2] * m[2] - r * r;
    let disc = b * b - a * k;
    if a == 0.0 || disc < 0.0 || k <= 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    (t >= 0.0).then_some(t)
}

/// A finite cylinder along Y (radius `r`, half height `h`), side and flat ends.
fn hit_cylinder(o: V3, d: V3, r: f32, h: f32) -> Option<f32> {
    let (mut t0, mut t1) = (0.0f32, f32::MAX);
    if d[1].abs() < 1.0e-9 {
        if o[1].abs() > h {
            return None;
        }
    } else {
        let (a0, a1) = ((-h - o[1]) / d[1], (h - o[1]) / d[1]);
        t0 = t0.max(a0.min(a1));
        t1 = t1.min(a0.max(a1));
    }
    let a = d[0] * d[0] + d[2] * d[2];
    let b = o[0] * d[0] + o[2] * d[2];
    let k = o[0] * o[0] + o[2] * o[2] - r * r;
    if a < 1.0e-12 {
        if k > 0.0 {
            return None;
        }
    } else {
        let disc = b * b - a * k;
        if disc < 0.0 {
            return None;
        }
        let s = disc.sqrt();
        t0 = t0.max((-b - s) / a);
        t1 = t1.min((-b + s) / a);
    }
    // t0 > 0 only when the ray enters from outside.
    (t0 > 0.0 && t0 <= t1).then_some(t0)
}

fn entity_align(agent: &mut Agent, input: EntityAlignInput) -> Result<AlignOutput, Errors> {
    if input.ids.is_empty() || input.ids.len() > MAX_NEW {
        return Err(bad(
            "`ids` must list 1 to 5000 entities",
            "split it into several calls",
        ));
    }
    match &input.mode {
        AlignMode::Ground { from_above } => finite(&[*from_above], "from_above")?,
        AlignMode::Grid { cell } => {
            finite(cell, "cell")?;
            if cell.iter().any(|c| *c < 0.0) {
                return Err(bad("`cell` cannot be negative", "use 0 to leave an axis alone"));
            }
        }
        AlignMode::Spread { from, to } => {
            finite(from, "from")?;
            finite(to, "to")?;
        }
    }
    let ids: BTreeSet<u64> = input.ids.iter().copied().collect();
    let mut out = AlignOutput {
        target: String::new(),
        dry_run: input.dry_run,
        moved: 0,
        first: Vec::new(),
        unplaced: Vec::new(),
        unplaced_total: 0,
    };
    let base = base_of(agent, &input.target);
    let target = edit_scene(agent, &input.target, input.dry_run, |scene, shown| {
        // Models only of the entities that move: only their size matters.
        let moving: Vec<SceneEntity> = scene
            .entities
            .iter()
            .filter(|e| ids.contains(&e.id) && e.components.contains_key("Model"))
            .cloned()
            .collect();
        let models = Models::of(&moving, &base);
        // New translations, worked out against the scene as it is before any move.
        let mut moves: Vec<(u64, V3)> = Vec::new();
        for (n, id) in input.ids.iter().enumerate() {
            let e = scene
                .entities
                .iter()
                .find(|e| e.id == *id)
                .ok_or_else(|| no_entity(*id, shown))?;
            let at = translation_of(scene, e);
            let to = match &input.mode {
                AlignMode::Ground { from_above } => {
                    let (lo, hi, _) = world_box(scene, e, &models);
                    // Rays from the centre and the four corners of the footprint: the shortest
                    // drop is where the highest ground under the box meets it, so a box on a
                    // slope rests on the slope instead of sinking its uphill edge in.
                    let (cx, cz) = ((lo[0] + hi[0]) / 2.0, (lo[2] + hi[2]) / 2.0);
                    let shared: &Scene = scene;
                    let drop = [
                        (cx, cz),
                        (lo[0], lo[2]),
                        (hi[0], lo[2]),
                        (lo[0], hi[2]),
                        (hi[0], hi[2]),
                    ]
                    .into_iter()
                    .flat_map(|(x, z)| {
                        let origin = [x, lo[1] + from_above, z];
                        let ids = &ids;
                        shared
                            .entities
                            .iter()
                            .filter(move |g| !ids.contains(&g.id))
                            .filter_map(move |g| hit_collider(shared, g, origin, [0.0, -1.0, 0.0]))
                    })
                    .min_by(f32::total_cmp);
                    match drop {
                        Some(t) => Some([at[0], at[1] - t + from_above, at[2]]),
                        None => {
                            out.unplaced_total += 1;
                            if out.unplaced.len() < LIST {
                                out.unplaced.push(*id);
                            }
                            None
                        }
                    }
                }
                AlignMode::Grid { cell } => {
                    let snap = |v: f32, c: f32| if c > 0.0 { (v / c).round() * c } else { v };
                    Some([snap(at[0], cell[0]), snap(at[1], cell[1]), snap(at[2], cell[2])])
                }
                AlignMode::Spread { from, to } => {
                    let k = if input.ids.len() > 1 {
                        n as f32 / (input.ids.len() - 1) as f32
                    } else {
                        0.0
                    };
                    Some(add(*from, sub(*to, *from).map(|v| v * k)))
                }
            };
            if let Some(to) = to {
                moves.push((*id, to));
            }
        }
        for (id, to) in &moves {
            if let Some(e) = scene.entities.iter_mut().find(|e| e.id == *id) {
                set_translation(e, *to)?;
            }
        }
        out.moved = moves.len();
        out.first = moves
            .iter()
            .take(5)
            .map(|(id, to)| Moved {
                id: *id,
                to: round3(*to),
            })
            .collect();
        Ok(())
    })?;
    out.target = target;
    Ok(out)
}

// --- scene_measure ---

#[derive(Deserialize, JsonSchema)]
pub enum Measure {
    /// The box around one entity.
    Entity { id: u64 },
    /// The box around every entity that has a known size, and how many there are.
    Scene,
    /// Distance between the centres of two entities and the gap between their boxes.
    Distance { a: u64, b: u64 },
    /// Entities whose box is within `radius` of `point`, nearest first.
    Near {
        point: V3,
        radius: f32,
        /// Rows to skip (default 0).
        offset: Option<usize>,
        /// Rows to return (default 20, at most 50).
        limit: Option<usize>,
    },
}

#[derive(Deserialize, JsonSchema)]
pub struct SceneMeasureInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub measure: Measure,
}

#[derive(Serialize, JsonSchema)]
pub struct NearRow {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub distance: f32,
}

#[derive(Serialize, JsonSchema, Default)]
pub struct MeasureOutput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    /// `Scene`: entities with a known size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sized: Option<usize>,
    /// `Entity`: false when the entity has no size the engine knows (the box is a point).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_size: Option<bool>,
    /// `Entity`: "rest" when the box is a glTF model's bounds; a skinned model is measured
    /// before any clip moves it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<&'static str>,
    /// `Distance`: between the two centres.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centre_distance: Option<f32>,
    /// `Distance`: shortest distance between the two boxes (0 when they touch or overlap).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<f32>,
    /// `Near`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub near: Vec<NearRow>,
    /// `Near`: matches in all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<usize>,
    /// `Near`: the `offset` for the next page, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

fn scene_measure(agent: &mut Agent, input: SceneMeasureInput) -> Result<MeasureOutput, Errors> {
    let (shown, scene) = read_target(agent, &input.target)?;
    let base = base_of(agent, &input.target);
    let models = Models::of(&scene.entities, &base);
    let find = |id: u64| {
        scene
            .entities
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| no_entity(id, &shown))
    };
    let mut out = MeasureOutput::default();
    match input.measure {
        Measure::Entity { id } => {
            let (lo, hi, sized) = world_box(&scene, find(id)?, &models);
            out.bounds = Some(bounds(lo, hi));
            out.has_size = Some(sized);
            let e = find(id)?;
            let gltf = !e.components.contains_key("Collider")
                && e.components
                    .get("Model")
                    .and_then(|m| m.get("asset"))
                    .and_then(Value::as_str)
                    .is_some_and(|a| models.0.get(a).is_some_and(Option::is_some));
            out.pose = (gltf && sized).then_some("rest");
        }
        Measure::Scene => {
            let mut min = [f32::MAX; 3];
            let mut max = [f32::MIN; 3];
            let mut sized = 0;
            for e in &scene.entities {
                let (lo, hi, real) = world_box(&scene, e, &models);
                if real {
                    sized += 1;
                    for a in 0..3 {
                        min[a] = min[a].min(lo[a]);
                        max[a] = max[a].max(hi[a]);
                    }
                }
            }
            out.sized = Some(sized);
            out.bounds = (sized > 0).then(|| bounds(min, max));
        }
        Measure::Distance { a, b } => {
            let (alo, ahi, _) = world_box(&scene, find(a)?, &models);
            let (blo, bhi, _) = world_box(&scene, find(b)?, &models);
            let centre = |lo: V3, hi: V3| std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
            out.centre_distance = Some(round3([len(sub(centre(alo, ahi), centre(blo, bhi))), 0.0, 0.0])[0]);
            let mut gap = [0.0; 3];
            for k in 0..3 {
                gap[k] = (alo[k] - bhi[k]).max(blo[k] - ahi[k]).max(0.0);
            }
            out.gap = Some(round3([len(gap), 0.0, 0.0])[0]);
        }
        Measure::Near {
            point,
            radius,
            offset,
            limit,
        } => {
            finite(&point, "point")?;
            finite(&[radius], "radius")?;
            let mut rows: Vec<NearRow> = scene
                .entities
                .iter()
                .filter_map(|e| {
                    let (lo, hi, _) = world_box(&scene, e, &models);
                    let distance = box_distance(point, lo, hi);
                    (distance <= radius).then(|| NearRow {
                        id: e.id,
                        name: e.name.clone(),
                        distance: round3([distance, 0.0, 0.0])[0],
                    })
                })
                .collect();
            rows.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.id.cmp(&b.id)));
            let (start, take) = (offset.unwrap_or(0), limit.unwrap_or(20).min(50));
            out.total = Some(rows.len());
            out.next_offset = (start + take < rows.len()).then_some(start + take);
            out.near = rows.into_iter().skip(start).take(take).collect();
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_hits_a_box_from_outside_only() {
        let half = [1.0, 0.5, 1.0];
        assert_eq!(hit_box([0.0, 3.0, 0.0], [0.0, -1.0, 0.0], half), Some(2.5));
        assert_eq!(hit_box([0.0, 0.0, 0.0], [0.0, -1.0, 0.0], half), None);
        assert_eq!(hit_box([5.0, 3.0, 0.0], [0.0, -1.0, 0.0], half), None);
    }

    #[test]
    fn ray_hits_round_shapes() {
        let down = [0.0, -1.0, 0.0];
        assert!((hit_ball([0.0, 3.0, 0.0], down, [0.0; 3], 0.5).unwrap_or(-1.0) - 2.5).abs() < 1e-5);
        assert!((hit_cylinder([0.2, 3.0, 0.0], down, 0.5, 1.0).unwrap_or(-1.0) - 2.0).abs() < 1e-5);
        assert_eq!(hit_cylinder([0.8, 3.0, 0.0], down, 0.5, 1.0), None);
    }
}

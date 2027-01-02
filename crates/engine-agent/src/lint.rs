//! Cross-component checks that return warnings, not errors: the scene is valid and runs, but
//! something in it will probably not do what its author meant. `scene_validate` and
//! `project_validate` report them next to the errors; a warning never fails validation
//! (decision 0635).
//!
//! Each check is one function over the parsed scene (`Scene`, owned by the caller; nothing
//! here keeps a reference past the call) and the scene's folder for the checks that read a
//! file. A check reports at most [`PER_CODE`] entities and counts the rest in the message of
//! the last one. Every check is linear in the entity count, except the two that compare
//! pairs, which stop after [`PAIR_LIMIT`] pairs; files read are capped in number and size.
//! Add a check as one function, one line in `lint` and one fixture in
//! `tests/fixtures/lints/`.
//!
//! `World` (below) is also what `observe_explain` reads, from a snapshot of a running world.

use engine_core::scene::Scene;
use engine_core::vmath::{basis, qconj, qmul, qrot, sub};
use engine_core::{Diagnostic, Severity};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Entities named per code at most; the last one's message counts the rest.
pub const PER_CODE: usize = 3;
/// Pairs (body and static collider, camera and drawing) compared at most per check.
pub const PAIR_LIMIT: usize = 200_000;
/// Files (scripts, models, action maps) read at most per scene, and bytes read per file.
const FILE_LIMIT: usize = 32;
const FILE_BYTES: u64 = 1 << 20;
/// A coordinate this far from the origin loses precision in `f32` (about 8 mm at 100 km).
pub const FAR: f32 = 100_000.0;
/// Screen sizes a screen node is tried on: off screen on both counts as off screen.
const SCREENS: [(f32, f32); 2] = [(1280.0, 720.0), (3840.0, 2160.0)];

/// The codes `lint` returns: stable names (promised in `surface.txt`), one fixture each in
/// `tests/fixtures/lints/`.
pub mod codes {
    pub const CAMERA_NONE: &str = "camera.none";
    pub const CROWD_GAIT_NO_LEGS: &str = "crowd.gait_no_legs";
    pub const CROWD_PARTS_UNUSABLE: &str = "crowd.parts_unusable";
    pub const CAMERA_SEES_NOTHING: &str = "camera.sees_nothing";
    pub const FILE_MISSING: &str = "file.missing";
    pub const INPUT_UNBOUND_ACTION: &str = "input.unbound_action";
    pub const LIGHT_NONE: &str = "light.none";
    pub const MODEL_NO_MESHES: &str = "model.no_meshes";
    pub const PHYSICS_BALL_SCALE: &str = "physics.ball_scale";
    pub const PHYSICS_BODY_NO_COLLIDER: &str = "physics.body_no_collider";
    pub const PHYSICS_CHARACTER_CUBOID: &str = "physics.character_cuboid";
    pub const PHYSICS_LAYERS_NEVER_MEET: &str = "physics.layers_never_meet";
    pub const PHYSICS_STARTS_INSIDE: &str = "physics.starts_inside";
    pub const SCENE_FAR_COORDINATES: &str = "scene.far_coordinates";
    pub const SCRIPT_FIND_SHARED_NAME: &str = "script.find_shared_name";
    pub const UI_OFF_SCREEN: &str = "ui.off_screen";
    pub const UI_ZERO_SIZE: &str = "ui.zero_size";
}

/// Every code `lint` can return, for the table test and the docs.
pub const CODES: &[&str] = &[
    codes::CAMERA_NONE,
    codes::CAMERA_SEES_NOTHING,
    codes::CROWD_GAIT_NO_LEGS,
    codes::CROWD_PARTS_UNUSABLE,
    codes::FILE_MISSING,
    codes::INPUT_UNBOUND_ACTION,
    codes::LIGHT_NONE,
    codes::MODEL_NO_MESHES,
    codes::PHYSICS_BALL_SCALE,
    codes::PHYSICS_BODY_NO_COLLIDER,
    codes::PHYSICS_CHARACTER_CUBOID,
    codes::PHYSICS_LAYERS_NEVER_MEET,
    codes::PHYSICS_STARTS_INSIDE,
    codes::SCENE_FAR_COORDINATES,
    codes::SCRIPT_FIND_SHARED_NAME,
    codes::UI_OFF_SCREEN,
    codes::UI_ZERO_SIZE,
];

/// All warnings for a scene, grouped by check. `dir` is the scene file's folder; without it
/// the checks that read files are skipped.
pub fn lint(scene: &Scene, dir: Option<&Path>) -> Vec<Diagnostic> {
    let w = World::new(scene, dir);
    let mut out = Out::default();
    character_cuboid(&w, &mut out);
    no_camera(&w, &mut out);
    camera_sees_nothing(&w, &mut out);
    no_light(&w, &mut out);
    body_no_collider(&w, &mut out);
    layers_never_meet(&w, &mut out);
    ball_scale(&w, &mut out);
    starts_inside(&w, &mut out);
    ui_nodes(&w, &mut out);
    far_coordinates(&w, &mut out);
    if dir.is_some() {
        let files = Files::read(&w);
        missing_files(&w, &files, &mut out);
        model_no_meshes(&w, &files, &mut out);
        crowd_parts(&w, &mut out);
        crowd_gait(&w, &mut out);
        unbound_actions(&w, &files, &mut out);
        find_shared_name(&w, &files, &mut out);
    }
    out.finish()
}

/// Collects warnings and keeps at most `PER_CODE` per code, counting the rest.
#[derive(Default)]
struct Out {
    list: Vec<Diagnostic>,
    extra: BTreeMap<&'static str, usize>,
}

impl Out {
    fn push(&mut self, d: Diagnostic) {
        let code = d.code;
        if self.list.iter().filter(|x| x.code == code).count() < PER_CODE {
            self.list.push(d);
        } else {
            *self.extra.entry(code).or_default() += 1;
        }
    }

    fn finish(mut self) -> Vec<Diagnostic> {
        for (code, n) in &self.extra {
            if let Some(last) = self.list.iter_mut().rev().find(|d| d.code == *code) {
                last.message.push_str(&format!(" ({n} more like it)"));
            }
        }
        self.list
    }
}

fn warn(
    code: &'static str,
    w: &World,
    index: usize,
    component: &str,
    pointer: &str,
    message: String,
    fix: &str,
) -> Diagnostic {
    let mut d = Diagnostic::warning(code, message)
        .fix(fix)
        .pointer(format!("/entities/{index}/{pointer}"));
    d.entity = Some(w.scene.entities[index].id);
    if !component.is_empty() {
        d.component = Some(component.into());
    }
    d
}

// ---------------------------------------------------------------------------------------
// The scene as plain facts: world poses, which entities are on, lookups by id.

/// World placement of an entity: translation, rotation (x, y, z, w) and scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub t: [f32; 3],
    pub r: [f32; 4],
    pub s: [f32; 3],
}

impl Pose {
    const ID: Pose = Pose {
        t: [0.0; 3],
        r: [0.0, 0.0, 0.0, 1.0],
        s: [1.0; 3],
    };

    /// A world point in this pose's local frame (scale undone).
    pub fn to_local(&self, p: [f32; 3]) -> [f32; 3] {
        let l = qrot(qconj(self.r), sub(p, self.t));
        [div(l[0], self.s[0]), div(l[1], self.s[1]), div(l[2], self.s[2])]
    }

    /// The largest absolute scale.
    pub fn max_scale(&self) -> f32 {
        self.s[0].abs().max(self.s[1].abs()).max(self.s[2].abs())
    }
}

fn div(a: f32, b: f32) -> f32 {
    if b == 0.0 { f32::INFINITY } else { a / b }
}

/// A scene read once for every check: poses, switched-off entities, ids. Borrows the scene.
pub struct World<'a> {
    pub scene: &'a Scene,
    pub dir: Option<&'a Path>,
    /// Scene id to index in `scene.entities`.
    pub index: BTreeMap<u64, usize>,
    /// World pose per entity, `None` for entities with neither `Transform` nor `Position`.
    pub pose: Vec<Option<Pose>>,
    /// Off: it or an ancestor has `Inactive` (decision 0342).
    pub off: Vec<bool>,
    /// Indices of entities with a `ChildOf` pointing at each parent index.
    pub children: Vec<Vec<usize>>,
}

/// Ancestors followed at most (a deeper or circular chain stops there).
const DEPTH: usize = 64;

impl<'a> World<'a> {
    pub fn new(scene: &'a Scene, dir: Option<&'a Path>) -> Self {
        let n = scene.entities.len();
        let index: BTreeMap<u64, usize> = scene
            .entities
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id, i))
            .collect();
        let mut children = vec![Vec::new(); n];
        let mut parent = vec![None; n];
        for (i, e) in scene.entities.iter().enumerate() {
            if let Some(p) = e
                .components
                .get("ChildOf")
                .and_then(|c| c.get("parent"))
                .and_then(Value::as_u64)
                && let Some(&pi) = index.get(&p)
                && pi != i
            {
                parent[i] = Some(pi);
                children[pi].push(i);
            }
        }
        let mut off = vec![false; n];
        let mut pose = vec![None; n];
        for i in 0..n {
            let mut chain = vec![i];
            let mut at = i;
            while let Some(p) = parent[at] {
                if chain.len() >= DEPTH || chain.contains(&p) {
                    break;
                }
                chain.push(p);
                at = p;
            }
            off[i] = chain.iter().any(|&j| has(scene, j, "Inactive"));
            // Root first: the root's own pose, then each child's `ChildOf` placement.
            let mut world: Option<Pose> = None;
            for &j in chain.iter().rev() {
                let c = &scene.entities[j].components;
                world = match (world, c.get("ChildOf")) {
                    (Some(p), Some(local)) if j != chain[chain.len() - 1] => Some(compose(&p, local)),
                    _ => own_pose(c),
                };
            }
            pose[i] = world;
        }
        Self {
            scene,
            dir,
            index,
            pose,
            off,
            children,
        }
    }

    pub fn has(&self, i: usize, component: &str) -> bool {
        has(self.scene, i, component)
    }

    pub fn get(&self, i: usize, component: &str) -> Option<&'a Value> {
        self.scene.entities[i].components.get(component)
    }

    pub fn resource(&self, name: &str) -> Option<&'a Value> {
        self.scene.resources.get(name)
    }

    /// Entities that are on, in scene order.
    pub fn on(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.scene.entities.len()).filter(|&i| !self.off[i])
    }

    /// Entities that are on and not `Hidden`.
    pub fn shown(&self) -> impl Iterator<Item = usize> + '_ {
        self.on().filter(|&i| !self.has(i, "Hidden"))
    }

    pub fn name(&self, i: usize) -> String {
        let e = &self.scene.entities[i];
        match &e.name {
            Some(n) => format!("{} `{n}`", e.id),
            None => e.id.to_string(),
        }
    }

    /// True when it or an ancestor carries one of `components` (something moves it at run time).
    pub fn moved_by(&self, i: usize, components: &[&str]) -> bool {
        let mut at = Some(i);
        let mut steps = 0;
        while let Some(j) = at {
            if components.iter().any(|c| self.has(j, c)) {
                return true;
            }
            steps += 1;
            if steps > DEPTH {
                return false;
            }
            at = self
                .get(j, "ChildOf")
                .and_then(|c| c.get("parent"))
                .and_then(Value::as_u64)
                .and_then(|p| self.index.get(&p).copied());
        }
        false
    }

    /// A path from the scene, relative to the scene's folder; `None` for names that are not
    /// files (`primitive:cube`, `mesh:x`, `builtin:y`) or without a folder.
    pub fn file(&self, path: &str) -> Option<PathBuf> {
        if path.is_empty() || path.contains(':') {
            return None;
        }
        self.dir.map(|d| d.join(path))
    }

    /// The cameras that are on, with their pose.
    pub fn cameras(&self) -> Vec<(usize, Pose)> {
        self.on()
            .filter(|&i| self.has(i, "Camera"))
            .map(|i| (i, self.view_pose(i)))
            .collect()
    }

    /// Pose an entity is drawn at, turned toward its `LookAt` target as the renderer does.
    pub fn view_pose(&self, i: usize) -> Pose {
        let mut p = self.pose[i].unwrap_or(Pose::ID);
        if let Some(l) = self.get(i, "LookAt")
            && let (Some(target), Some(up)) = (v3(l.get("target")), v3(l.get("up")))
            && let Some(r) = engine_core::vmath::norm(up).and_then(|up| basis(up, sub(target, p.t)))
        {
            p.r = r;
        }
        p
    }

    /// The bounding sphere (centre, radius) of what an entity draws in the world, if it draws.
    pub fn drawing(&self, i: usize) -> Option<([f32; 3], f32)> {
        let p = self.pose[i].unwrap_or(Pose::ID);
        let k = p.max_scale();
        if let Some(m) = self.get(i, "Model") {
            let asset = m.get("asset").and_then(Value::as_str).unwrap_or("");
            // Primitives are one unit across; a file model's size is unknown, so be generous.
            let r = if asset.starts_with("primitive:") { 0.9 } else { 5.0 };
            return Some((p.t, r * k));
        }
        if let Some(s) = self.get(i, "Sprite") {
            let size = v2(s.get("size")).unwrap_or([1.0, 1.0]);
            return Some((p.t, 0.5 * (size[0].hypot(size[1])) * k));
        }
        if let Some(t) = self.get(i, "TileMap") {
            let cell = v2(t.get("cell_size")).unwrap_or([1.0, 1.0]);
            let (mut rows, mut cols) = (0usize, 0usize);
            for layer in t.get("layers").and_then(Value::as_array).into_iter().flatten() {
                let r = layer.get("rows").and_then(Value::as_array);
                rows = rows.max(r.map_or(0, Vec::len));
                for row in r.into_iter().flatten() {
                    cols = cols.max(row.as_str().map_or(0, |s| s.chars().count()));
                }
            }
            let (w, h) = (cols as f32 * cell[0], rows as f32 * cell[1]);
            // Tiles grow right and down from the entity; the centre sits half way.
            return Some((
                [p.t[0] + w * 0.5, p.t[1] - h * 0.5, p.t[2]],
                0.5 * w.hypot(h) * k + 1.0,
            ));
        }
        if self.has(i, "ParticleEmitter") {
            return Some((p.t, 5.0 * k.max(1.0)));
        }
        None
    }

    /// Whether a camera at `cam` (entity `ci`) can see a sphere. Generous: any window shape up
    /// to 21:9, the sphere counted whole.
    pub fn sees(&self, ci: usize, cam: &Pose, centre: [f32; 3], radius: f32) -> bool {
        let Some(proj) = self.get(ci, "Camera").and_then(|c| c.get("projection")) else {
            return false;
        };
        let l = qrot(qconj(cam.r), sub(centre, cam.t));
        let depth = -l[2];
        let aspect = 21.0 / 9.0;
        if let Some(p) = proj.get("Perspective") {
            let near = num(p.get("near")).unwrap_or(0.1);
            let far = num(p.get("far")).unwrap_or(1000.0);
            let tv = (num(p.get("fov_y_degrees")).unwrap_or(60.0).to_radians() * 0.5).tan();
            let th = tv * aspect;
            if depth + radius < near || depth - radius > far {
                return false;
            }
            let d = depth.max(0.0);
            l[1].abs() - radius * (1.0 + tv * tv).sqrt() <= d * tv
                && l[0].abs() - radius * (1.0 + th * th).sqrt() <= d * th
        } else if let Some(o) = proj.get("Orthographic") {
            let near = num(o.get("near")).unwrap_or(-1000.0);
            let far = num(o.get("far")).unwrap_or(1000.0);
            let hh = num(o.get("height")).unwrap_or(10.0) * 0.5;
            depth + radius >= near
                && depth - radius <= far
                && l[1].abs() - radius <= hh
                && l[0].abs() - radius <= hh * aspect
        } else {
            false
        }
    }
}

fn has(scene: &Scene, i: usize, component: &str) -> bool {
    scene.entities[i].components.contains_key(component)
}

pub fn num(v: Option<&Value>) -> Option<f32> {
    v.and_then(Value::as_f64).map(|x| x as f32)
}

pub fn v3(v: Option<&Value>) -> Option<[f32; 3]> {
    let v = v?;
    Some([num(v.get("x"))?, num(v.get("y"))?, num(v.get("z"))?])
}

fn v2(v: Option<&Value>) -> Option<[f32; 2]> {
    let v = v?;
    Some([num(v.get("x"))?, num(v.get("y"))?])
}

fn quat(v: Option<&Value>) -> Option<[f32; 4]> {
    let v = v?;
    Some([
        num(v.get("x"))?,
        num(v.get("y"))?,
        num(v.get("z"))?,
        num(v.get("w"))?,
    ])
}

/// `Transform` (with `Position` over its translation, as the renderer draws it).
fn own_pose(c: &BTreeMap<String, Value>) -> Option<Pose> {
    let t = c.get("Transform");
    let p = v3(c.get("Position"));
    if t.is_none() && p.is_none() {
        return None;
    }
    let mut pose = Pose::ID;
    if let Some(t) = t {
        pose.t = v3(t.get("translation")).unwrap_or(pose.t);
        pose.r = quat(t.get("rotation")).unwrap_or(pose.r);
        pose.s = v3(t.get("scale")).unwrap_or(pose.s);
    }
    if let Some(p) = p {
        pose.t = p;
    }
    Some(pose)
}

/// `engine_core::hierarchy::compose` over JSON values.
fn compose(p: &Pose, local: &Value) -> Pose {
    let t = v3(local.get("translation")).unwrap_or([0.0; 3]);
    let r = quat(local.get("rotation")).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let s = v3(local.get("scale")).unwrap_or([1.0; 3]);
    let off = qrot(p.r, [p.s[0] * t[0], p.s[1] * t[1], p.s[2] * t[2]]);
    Pose {
        t: [p.t[0] + off[0], p.t[1] + off[1], p.t[2] + off[2]],
        r: qmul(p.r, r),
        s: [p.s[0] * s[0], p.s[1] * s[1], p.s[2] * s[2]],
    }
}

/// Components that move an entity at run time, so its pose at tick 0 says little.
pub const MOVERS: &[&str] = &[
    "Script",
    "Follow",
    "Tweens",
    "RigidBody",
    "CharacterController",
    "NavAgent",
    "XrRig",
    "XrTracked",
    "PlanetCharacter",
    "XrCharacter",
];

/// The collision layers of a collider: `CollisionLayers`, or layer 1 touching every layer.
pub fn layers(w: &World, i: usize) -> (u32, u32) {
    match w.get(i, "CollisionLayers") {
        Some(l) => (
            l.get("member").and_then(Value::as_u64).unwrap_or(1) as u32,
            l.get("collides_with")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(u32::MAX)) as u32,
        ),
        None => (1, u32::MAX),
    }
}

/// Two colliders on these layers can touch (Rapier's `And` test).
pub fn meet(a: (u32, u32), b: (u32, u32)) -> bool {
    a.0 & b.1 != 0 && b.0 & a.1 != 0
}

/// `RigidBody.kind`, if it has a body.
pub fn body_kind<'v>(w: &World<'v>, i: usize) -> Option<&'v str> {
    w.get(i, "RigidBody")
        .and_then(|b| b.get("kind"))
        .and_then(Value::as_str)
}

/// It has a collider of its own, a child collider that joins it, or is a tile map.
pub fn has_collider(w: &World, i: usize) -> bool {
    w.has(i, "Collider")
        || w.has(i, "TileMap")
        || w.children[i].iter().any(|&c| w.has(c, "Collider") && !w.off[c])
}

// ---------------------------------------------------------------------------------------
// Scene checks.

/// A `CharacterController` on a sharp `Cuboid` collider drags on flat ground: the controller
/// keeps hitting the ground face with a box edge (gap G14).
fn character_cuboid(w: &World, out: &mut Out) {
    for i in w.on() {
        if !w.has(i, "CharacterController") {
            continue;
        }
        let is_cuboid = w
            .get(i, "Collider")
            .and_then(|v| v.get("shape"))
            .is_some_and(|shape| shape.get("Cuboid").is_some());
        if is_cuboid {
            out.push(warn(
                codes::PHYSICS_CHARACTER_CUBOID,
                w,
                i,
                "Collider",
                "components/Collider/shape",
                "a character with a sharp Cuboid collider drags on flat ground".into(),
                "use RoundCuboid (same half_extents, plus a border) or Capsule",
            ));
        }
    }
}

fn first_drawing(w: &World) -> Option<usize> {
    w.shown().find(|&i| w.drawing(i).is_some())
}

/// Something is drawn in the world and no camera is on. A scene made to be added to another
/// (`SceneAdd`) has no camera of its own: the check stays quiet when no drawing is in it either.
fn no_camera(w: &World, out: &mut Out) {
    if !w.cameras().is_empty() {
        return;
    }
    if let Some(i) = first_drawing(w) {
        out.push(warn(
            codes::CAMERA_NONE,
            w,
            i,
            "",
            "components",
            format!(
                "entity {} is drawn but no camera is on, so nothing is shown",
                w.name(i)
            ),
            "add an entity with Camera and Transform (scene_create template `basic` has one), or \
             ignore this for a scene that is only added to another",
        ));
    }
}

/// A camera whose view at tick 0 holds none of the scene's drawings.
fn camera_sees_nothing(w: &World, out: &mut Out) {
    let drawings: Vec<(usize, [f32; 3], f32)> = w
        .shown()
        .filter_map(|i| w.drawing(i).map(|(c, r)| (i, c, r)))
        .collect();
    if drawings.is_empty() {
        return;
    }
    // A drawing that moves (or whose parent moves) may come into view later: count it seen.
    if drawings.iter().any(|&(i, _, _)| w.moved_by(i, MOVERS)) {
        return;
    }
    let mut pairs = 0usize;
    for (ci, pose) in w.cameras() {
        if w.moved_by(ci, MOVERS) {
            continue;
        }
        let mut seen = false;
        for &(_, c, r) in &drawings {
            pairs += 1;
            if pairs > PAIR_LIMIT || w.sees(ci, &pose, c, r) {
                seen = true;
                break;
            }
        }
        if !seen {
            out.push(warn(
                codes::CAMERA_SEES_NOTHING,
                w,
                ci,
                "Camera",
                "components/Transform",
                format!(
                    "camera {} sees none of the {} drawings at tick 0 (behind it, outside its view or past `far`)",
                    w.name(ci),
                    drawings.len()
                ),
                "turn it toward the scene (LookAt with a target), move it back, or raise `far`; \
                 observe_screenshot shows what it sees",
            ));
        }
    }
}

/// Drawn with light, and no light at all: models come out black.
fn no_light(w: &World, out: &mut Out) {
    let perspective = w.cameras().iter().any(|&(ci, _)| {
        w.get(ci, "Camera")
            .and_then(|c| c.get("projection"))
            .is_some_and(|p| p.get("Perspective").is_some())
    });
    if !perspective {
        return;
    }
    let lit = |name: &str| w.on().any(|i| w.has(i, name));
    if lit("DirectionalLight") || lit("PointLight") || lit("SpotLight") {
        return;
    }
    let ambient = w
        .resource("AmbientLight")
        .is_some_and(|a| num(a.get("intensity")).unwrap_or(0.0) > 0.0);
    if ambient
        || ["SkyLight", "Environment", "Sky"]
            .iter()
            .any(|r| w.resource(r).is_some())
    {
        return;
    }
    let model = w
        .shown()
        .find(|&i| w.has(i, "Model") && !w.has(i, "Emissive") && !w.has(i, "ShaderMaterial"));
    if let Some(i) = model {
        out.push(warn(
            codes::LIGHT_NONE,
            w,
            i,
            "Model",
            "components/Model",
            format!(
                "model {} is lit, and the scene has no light, ambient light, sky or environment: it draws black",
                w.name(i)
            ),
            "add a DirectionalLight entity or the AmbientLight resource (skill sproutyard-light-scene)",
        ));
    }
}

/// A dynamic body with nothing to collide with falls through everything.
fn body_no_collider(w: &World, out: &mut Out) {
    for i in w.on() {
        if body_kind(w, i) == Some("Dynamic") && !has_collider(w, i) {
            out.push(warn(
                codes::PHYSICS_BODY_NO_COLLIDER,
                w,
                i,
                "RigidBody",
                "components/RigidBody",
                format!(
                    "dynamic body {} has no Collider: it falls through everything",
                    w.name(i)
                ),
                "add a Collider to it (or to a child, which joins the body)",
            ));
        }
    }
}

/// Colliders whose layers meet no other collider in the scene.
fn layers_never_meet(w: &World, out: &mut Out) {
    let colliders: Vec<usize> = w
        .on()
        .filter(|&i| w.has(i, "Collider") || w.has(i, "TileMap"))
        .collect();
    if colliders.len() < 2 {
        return;
    }
    // Group by layers: a scene has a handful of distinct pairs, so this is small.
    let mut groups: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for &i in &colliders {
        groups.entry(layers(w, i)).or_default().push(i);
    }
    for (&g, members) in &groups {
        let alone = !groups
            .iter()
            .any(|(&h, others)| meet(g, h) && (h != g || others.len() > 1));
        if !alone {
            continue;
        }
        for &i in members.iter().filter(|&&i| w.has(i, "CollisionLayers")) {
            out.push(warn(
                codes::PHYSICS_LAYERS_NEVER_MEET,
                w,
                i,
                "CollisionLayers",
                "components/CollisionLayers",
                format!(
                    "collider {} (member {:#x}, collides_with {:#x}) can touch no other collider in the scene",
                    w.name(i),
                    g.0,
                    g.1
                ),
                "two colliders touch when each one's `member` shares a bit with the other's \
                 `collides_with`: add the missing bit on one side",
            ));
        }
    }
}

/// A ball collider cannot follow a non-uniform scale: physics uses one radius.
fn ball_scale(w: &World, out: &mut Out) {
    for i in w.on() {
        let ball = w
            .get(i, "Collider")
            .and_then(|c| c.get("shape"))
            .is_some_and(|s| s.get("Ball").is_some());
        let Some(p) = w.pose[i].filter(|_| ball) else {
            continue;
        };
        let s = p.s.map(f32::abs);
        let (lo, hi) = (s[0].min(s[1]).min(s[2]), s[0].max(s[1]).max(s[2]));
        if hi > lo * 1.001 {
            out.push(warn(
                codes::PHYSICS_BALL_SCALE,
                w,
                i,
                "Collider",
                "components/Transform/scale",
                format!(
                    "ball collider {} has scale {:?}: the ball keeps one radius and will not match the drawing",
                    w.name(i),
                    p.s
                ),
                "use the same scale on x, y and z, or a Capsule, Cylinder or ConvexHull shape",
            ));
        }
    }
}

/// Whether local point `l` (scale undone) is inside a collider shape, with a small margin.
fn inside_shape(shape: &Value, l: [f32; 3]) -> bool {
    const M: f32 = 1e-3;
    if let Some(c) = shape.get("Cuboid") {
        let he = v3(c.get("half_extents")).unwrap_or([0.0; 3]);
        return (0..3).all(|k| l[k].abs() < he[k] - M);
    }
    if let Some(c) = shape.get("RoundCuboid") {
        let he = v3(c.get("half_extents")).unwrap_or([0.0; 3]);
        let b = num(c.get("border")).unwrap_or(0.0);
        return (0..3).all(|k| l[k].abs() < he[k] + b - M);
    }
    if let Some(c) = shape.get("Ball") {
        let r = num(c.get("radius")).unwrap_or(0.0);
        return l[0] * l[0] + l[1] * l[1] + l[2] * l[2] < (r - M).max(0.0).powi(2);
    }
    if let Some(c) = shape.get("Capsule") {
        let hh = num(c.get("half_height")).unwrap_or(0.0);
        let r = num(c.get("radius")).unwrap_or(0.0);
        let y = l[1].abs() - hh;
        let y = y.max(0.0);
        return l[0] * l[0] + y * y + l[2] * l[2] < (r - M).max(0.0).powi(2);
    }
    if let Some(c) = shape.get("Cylinder") {
        let hh = num(c.get("half_height")).unwrap_or(0.0);
        let r = num(c.get("radius")).unwrap_or(0.0);
        return l[1].abs() < hh - M && l[0] * l[0] + l[2] * l[2] < (r - M).max(0.0).powi(2);
    }
    false
}

/// A static collider that is solid: on, not a sensor, no moving body, not part of one.
fn solid_static<'v>(w: &World<'v>, i: usize) -> Option<(Pose, &'v Value)> {
    let c = w.get(i, "Collider")?;
    if c.get("sensor").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    if !matches!(body_kind(w, i), None | Some("Fixed"))
        || w.has(i, "ChildOf")
        || w.has(i, "CharacterController")
    {
        return None;
    }
    let mut p = w.pose[i]?;
    if let Some(o) = w.get(i, "ColliderOffset") {
        let t = v3(o.get("translation")).unwrap_or([0.0; 3]);
        let r = quat(o.get("rotation")).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let off = qrot(p.r, [p.s[0] * t[0], p.s[1] * t[1], p.s[2] * t[2]]);
        p.t = [p.t[0] + off[0], p.t[1] + off[1], p.t[2] + off[2]];
        p.r = qmul(p.r, r);
    }
    Some((p, c.get("shape")?))
}

/// A dynamic body or character whose centre starts inside a solid static collider: physics
/// pushes it out on the first step, often far, or it stays stuck.
fn starts_inside(w: &World, out: &mut Out) {
    let statics: Vec<(usize, Pose, &Value)> = w
        .on()
        .filter_map(|i| solid_static(w, i).map(|(p, s)| (i, p, s)))
        .collect();
    let mut pairs = 0usize;
    for i in w.on() {
        let moving = matches!(body_kind(w, i), Some("Dynamic")) || w.has(i, "CharacterController");
        let Some(p) = w.pose[i].filter(|_| moving) else {
            continue;
        };
        let me = layers(w, i);
        for &(si, sp, shape) in &statics {
            pairs += 1;
            if pairs > PAIR_LIMIT {
                return;
            }
            if si == i || !meet(me, layers(w, si)) {
                continue;
            }
            if inside_shape(shape, sp.to_local(p.t)) {
                out.push(warn(
                    codes::PHYSICS_STARTS_INSIDE,
                    w,
                    i,
                    "Transform",
                    "components/Transform/translation",
                    format!("body {} starts inside static collider {}", w.name(i), w.name(si)),
                    "move it out (above the ground's top face), or shrink the static collider",
                ));
                break;
            }
        }
    }
}

/// Screen nodes of zero size, and nodes outside every screen size tried.
fn ui_nodes(w: &World, out: &mut Out) {
    for i in w.shown() {
        let Some(node) = w.get(i, "UiNode") else {
            continue;
        };
        let size = v2(node.get("size")).unwrap_or([0.0, 0.0]);
        let drawn = ["UiRect", "UiImage", "UiButton"].iter().any(|c| w.has(i, c));
        if drawn && (size[0] <= 0.0 || size[1] <= 0.0) {
            out.push(warn(
                codes::UI_ZERO_SIZE,
                w,
                i,
                "UiNode",
                "components/UiNode/size",
                format!(
                    "UI node {} has size {}x{}: it draws nothing and takes no clicks",
                    w.name(i),
                    size[0],
                    size[1]
                ),
                "give UiNode.size a width and height in pixels",
            ));
            continue;
        }
        if node_off_screen(w, i, node, size) {
            out.push(warn(
                codes::UI_OFF_SCREEN,
                w,
                i,
                "UiNode",
                "components/UiNode/offset",
                format!("UI node {} lies outside the screen", w.name(i)),
                "offset is in pixels from the anchor point (+x right, +y down): bring it back \
                 within the screen, or pick the anchor of the corner it belongs to",
            ));
        }
    }
}

/// The screen rectangle (x, y, width, height; y down) of node `i` on a `sw` x `sh` screen.
pub fn node_rect(w: &World, i: usize, sw: f32, sh: f32) -> Option<(f32, f32, f32, f32)> {
    let node = w.get(i, "UiNode")?;
    let offset = v2(node.get("offset")).unwrap_or([0.0, 0.0]);
    let size = v2(node.get("size")).unwrap_or([0.0, 0.0]);
    let (fx, fy) = anchor(node);
    let x = fx * sw + offset[0] - fx * size[0];
    let y = fy * sh + offset[1] - fy * size[1];
    Some((x, y, size[0], size[1]))
}

/// `engine_core::ui::Anchor::fraction` over the JSON name.
fn anchor(node: &Value) -> (f32, f32) {
    match node.get("anchor").and_then(Value::as_str).unwrap_or("TopLeft") {
        "Top" => (0.5, 0.0),
        "TopRight" => (1.0, 0.0),
        "Left" => (0.0, 0.5),
        "Center" => (0.5, 0.5),
        "Right" => (1.0, 0.5),
        "BottomLeft" => (0.0, 1.0),
        "Bottom" => (0.5, 1.0),
        "BottomRight" => (1.0, 1.0),
        _ => (0.0, 0.0),
    }
}

/// Node `i` lies outside the screen on every screen size tried (or outside its world
/// canvas's pixels).
pub fn node_off_screen(w: &World, i: usize, node: &Value, size: [f32; 2]) -> bool {
    let offset = v2(node.get("offset")).unwrap_or([0.0, 0.0]);
    let (fx, fy) = anchor(node);
    // A node on a world canvas is laid out on the canvas's own pixels.
    let canvas = w
        .get(i, "UiOnCanvas")
        .and_then(|c| c.get("canvas"))
        .and_then(Value::as_u64)
        .and_then(|id| w.index.get(&id))
        .and_then(|&ci| w.get(ci, "UiCanvas"))
        .and_then(|c| v2(c.get("pixels")));
    let screens: Vec<(f32, f32)> = match canvas {
        Some(p) => vec![(p[0], p[1])],
        None if w.has(i, "UiOnCanvas") => return false,
        None => SCREENS.to_vec(),
    };
    screens.iter().all(|&(sw, sh)| {
        let x = fx * sw + offset[0] - fx * size[0];
        let y = fy * sh + offset[1] - fy * size[1];
        x + size[0] <= 0.0 || y + size[1] <= 0.0 || x >= sw || y >= sh
    })
}

/// Coordinates past `FAR` lose precision: jitter in drawing and physics.
fn far_coordinates(w: &World, out: &mut Out) {
    for i in w.on() {
        let Some(p) = w.pose[i] else {
            continue;
        };
        if p.t.iter().any(|x| x.abs() > FAR) {
            out.push(warn(
                codes::SCENE_FAR_COORDINATES,
                w,
                i,
                "Transform",
                "components/Transform/translation",
                format!(
                    "entity {} is at {:?}, over {FAR} m from the origin: positions there jitter",
                    w.name(i),
                    p.t
                ),
                "keep play near the origin; move the world instead of the player for long distances",
            ));
        }
    }
}

// ---------------------------------------------------------------------------------------
// Checks that read files next to the scene.

/// The files a scene names, read once (bounded): scripts' text, action maps, models.
pub struct Files {
    /// Script path (as written) to its text, for scripts that exist.
    pub scripts: BTreeMap<String, String>,
    /// Actions the scene's action map binds; `None` without an `InputConfig` or a readable map.
    pub bound: Option<BTreeSet<String>>,
}

impl Files {
    pub fn read(w: &World) -> Self {
        let mut scripts = BTreeMap::new();
        for i in w.on() {
            let Some(path) = w
                .get(i, "Script")
                .and_then(|s| s.get("path"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if scripts.len() >= FILE_LIMIT || scripts.contains_key(path) {
                continue;
            }
            if let Some(text) = w.file(path).and_then(|p| read_capped(&p)) {
                scripts.insert(path.to_string(), String::from_utf8_lossy(&text).into_owned());
            }
        }
        let bound = w
            .resource("InputConfig")
            .and_then(|c| c.get("action_map"))
            .and_then(Value::as_str)
            .and_then(|m| w.file(m))
            .and_then(|p| read_capped(&p))
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map(|map| {
                map.get("actions")
                    .and_then(Value::as_object)
                    .map(|a| a.keys().cloned().collect())
                    .unwrap_or_default()
            });
        Self { scripts, bound }
    }
}

fn read_capped(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(FILE_BYTES).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// The string literals passed to `.name(` calls in a script, e.g. `engine.action("jump")`.
/// A plain scan, not a parse: template strings with `${` and computed names are skipped, and
/// only the entry file is read (imports are not followed).
pub fn literal_calls(text: &str, names: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for name in names {
        let needle = format!(".{name}(");
        let mut rest = text;
        while let Some(at) = rest.find(&needle) {
            rest = &rest[at + needle.len()..];
            let arg = rest.trim_start();
            let Some(q) = arg.chars().next().filter(|c| matches!(c, '"' | '\'' | '`')) else {
                continue;
            };
            let body = &arg[1..];
            if let Some(end) = body.find(q) {
                let lit = &body[..end];
                // The literal must be the whole argument: `"p" + i` is a computed name.
                let after = body[end + 1..].trim_start();
                let whole = after.starts_with(')') || after.starts_with(',');
                if whole && !lit.contains("${") && !lit.contains('\\') && !found.iter().any(|f| f == lit) {
                    found.push(lit.to_string());
                }
            }
        }
    }
    found
}

/// Sound, script, model and image files the scene names that do not exist.
fn missing_files(w: &World, _files: &Files, out: &mut Out) {
    let mut checked = 0usize;
    for i in w.on() {
        let c = &w.scene.entities[i].components;
        let mut named: Vec<(&str, String, &str)> = Vec::new();
        if let Some(s) = c
            .get("AudioSource")
            .and_then(|a| a.get("sound"))
            .and_then(Value::as_str)
        {
            named.push(("AudioSource", "components/AudioSource/sound".into(), s));
        }
        for (k, layer) in c
            .get("Music")
            .and_then(|m| m.get("layers"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(s) = layer.get("sound").and_then(Value::as_str) {
                named.push(("Music", format!("components/Music/layers/{k}/sound"), s));
            }
        }
        if let Some(s) = c
            .get("Script")
            .and_then(|a| a.get("path"))
            .and_then(Value::as_str)
        {
            named.push(("Script", "components/Script/path".into(), s));
        }
        if let Some(s) = c
            .get("Model")
            .and_then(|a| a.get("asset"))
            .and_then(Value::as_str)
        {
            // A piece of a file (`kit.glb#Wall`, decision 0548) names the file before `#`.
            named.push((
                "Model",
                "components/Model/asset".into(),
                engine_assets::piece::file_of(s),
            ));
        }
        for comp in ["Sprite", "UiImage"] {
            if let Some(s) = c.get(comp).and_then(|a| a.get("image")).and_then(Value::as_str) {
                named.push((comp, format!("components/{comp}/image"), s));
            }
        }
        for (comp, pointer, path) in named {
            let Some(full) = w.file(path) else {
                continue;
            };
            checked += 1;
            if checked > PAIR_LIMIT {
                return;
            }
            if !full.exists() {
                out.push(warn(
                    codes::FILE_MISSING,
                    w,
                    i,
                    comp,
                    &pointer,
                    format!("{comp} of {} names `{path}`, which does not exist", w.name(i)),
                    "paths are relative to the scene file; check the spelling, or find or make the \
                     file (skill sproutyard-find-assets)",
                ));
            }
        }
    }
}

/// The JSON part of a glTF file (`.gltf`, or the first chunk of a `.glb`), read capped.
pub fn gltf_json(path: &Path) -> Option<Value> {
    let bytes = read_capped(path)?;
    let json: &[u8] = if bytes.starts_with(b"glTF") {
        // Header (12 bytes), then the first chunk: length, type `JSON`, data.
        let len = u32::from_le_bytes(bytes.get(12..16)?.try_into().ok()?) as usize;
        bytes.get(20..20 + len)?
    } else {
        &bytes
    };
    serde_json::from_slice(json).ok()
}

/// Mesh count of a glTF file.
pub fn gltf_meshes(path: &Path) -> Option<usize> {
    let doc = gltf_json(path)?;
    Some(doc.get("meshes").and_then(Value::as_array).map_or(0, Vec::len))
}

/// A model file that holds no mesh draws nothing.
fn model_no_meshes(w: &World, _files: &Files, out: &mut Out) {
    let mut seen: BTreeMap<&str, Option<usize>> = BTreeMap::new();
    for i in w.on() {
        let Some(asset) = w
            .get(i, "Model")
            .and_then(|m| m.get("asset"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let lower = asset.to_ascii_lowercase();
        if !(lower.ends_with(".glb") || lower.ends_with(".gltf")) {
            continue;
        }
        if !seen.contains_key(asset) && seen.len() >= FILE_LIMIT {
            continue;
        }
        let meshes = *seen
            .entry(asset)
            .or_insert_with(|| w.file(asset).and_then(|p| gltf_meshes(&p)));
        if meshes == Some(0) {
            out.push(warn(
                codes::MODEL_NO_MESHES,
                w,
                i,
                "Model",
                "components/Model/asset",
                format!(
                    "model file `{asset}` of {} holds no mesh: nothing is drawn",
                    w.name(i)
                ),
                "export the file again with its meshes, or point Model.asset at the file that has them",
            ));
        }
    }
}

/// Largest part library read by the lint (a bounded read, as every lint file read is).
const PARTS_BYTES: u64 = 64 << 20;

/// A part library (`CrowdParts`, `CrowdMidParts`; decisions 0833, 0847, 0993) that cannot draw
/// on its crowd: missing, not a library, made for another bake, holding a part skinned past the
/// bake's joints (the bake was made again after the library, so the parts no longer meet the
/// surface), or a middle library whose places do not hold the full one's.
fn crowd_parts(w: &World, out: &mut Out) {
    for i in w.on().take(FILE_LIMIT) {
        let bake = w
            .get(i, "CrowdDraw")
            .and_then(|d| d.get("bake"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let full = part_library(w, i, "CrowdParts", bake);
        let mid = part_library(w, i, "CrowdMidParts", bake);
        let both = match (&full, &mid) {
            (Some(Ok((_, full))), Some(Ok((file, mid)))) => engine_assets::part_mid::homes(full, mid)
                .err()
                .map(|e| format!("`{file}` cannot stand for the full library at mid: {e}")),
            (None, Some(_)) if w.get(i, "CrowdParts").is_none() => {
                Some("CrowdMidParts draws nothing without CrowdParts beside it".to_string())
            }
            _ => None,
        };
        let problems = [
            ("CrowdParts", full.and_then(Result::err)),
            ("CrowdMidParts", mid.and_then(Result::err).or(both)),
        ];
        for (component, problem) in problems {
            let Some(message) = problem else { continue };
            out.push(warn(
                codes::CROWD_PARTS_UNUSABLE,
                w,
                i,
                component,
                &format!("components/{component}/library"),
                message,
                "make the library again with anim_bake_parts for the crowd's bake",
            ));
        }
    }
}

/// A `CrowdGait` (decision 0838) that makes nothing step: no `CrowdDraw` beside it, or a bake
/// made without `gait`.
fn crowd_gait(w: &World, out: &mut Out) {
    for i in w.on().take(FILE_LIMIT) {
        if w.get(i, "CrowdGait").is_none() {
            continue;
        }
        let bake = w
            .get(i, "CrowdDraw")
            .and_then(|d| d.get("bake"))
            .and_then(Value::as_str);
        let message = match (bake, w.dir) {
            (None, _) => "CrowdGait does nothing without CrowdDraw beside it".to_string(),
            // A missing file is another lint's to say.
            (Some(bake), Some(dir)) if w.file(bake).is_some() => {
                match engine_assets::crowd::load_crowd_bake(bake, dir) {
                    Ok(b) if b.body.as_ref().is_none_or(|b| b.gait.is_none()) => {
                        format!("`{bake}` lists no legs, so its copies play clips and do not step")
                    }
                    _ => continue,
                }
            }
            _ => continue,
        };
        out.push(warn(
            codes::CROWD_GAIT_NO_LEGS,
            w,
            i,
            "CrowdGait",
            "components/CrowdGait",
            message,
            "bake the crowd again with anim_bake_crowd's gait, or remove CrowdGait",
        ));
    }
}

/// The library `component` of entity `i` names, read and checked against `bake`; `None` when
/// there is no such component or its file is missing (another lint says so).
fn part_library<'a>(
    w: &'a World,
    i: usize,
    component: &str,
    bake: &str,
) -> Option<Result<(&'a str, engine_assets::parts::PartLibrary), String>> {
    use std::io::Read;
    let library = w.get(i, component)?.get("library")?.as_str()?;
    let path = w.file(library)?;
    let read = || {
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .and_then(|f| f.take(PARTS_BYTES).read_to_end(&mut bytes))
            .map_err(|e| format!("part library `{library}` cannot be read: {e}"))?;
        let lib = engine_assets::parts::PartLibrary::from_bytes(&bytes)
            .map_err(|e| format!("`{library}` is not a part library: {e}"))?;
        // The library names its bake from its own folder, the crowd from the scene's.
        let made_for = match library.rsplit_once('/') {
            Some((d, _)) if !d.is_empty() => format!("{d}/{}", lib.bake),
            _ => lib.bake.clone(),
        };
        if made_for != bake {
            return Err(format!(
                "part library `{library}` was made for `{made_for}`, but its crowd draws `{bake}`"
            ));
        }
        let Some(dir) = w.dir else {
            return Ok((library, lib));
        };
        let crowd = engine_assets::crowd::load_crowd_bake(bake, dir)?;
        if crowd.body.is_none() {
            return Err(format!(
                "`{bake}` has no body section, so `{library}` cannot draw on it"
            ));
        }
        for p in &lib.places {
            for v in p.variants.iter().chain(&p.worn[0]).chain(&p.worn[1]) {
                let mut joints = v.mesh.joints.iter().flatten();
                if let Some(j) = joints.find(|&&j| u32::from(j) >= crowd.joints) {
                    return Err(format!(
                        "part `{}/{}` of `{library}` is skinned to joint slot {j}, but `{bake}` has {}",
                        p.name, v.name, crowd.joints
                    ));
                }
            }
        }
        Ok((library, lib))
    };
    Some(read())
}

/// Actions set by the scene itself (buttons) rather than by the action map.
fn scene_actions(w: &World) -> BTreeSet<String> {
    fn walk(v: &Value, out: &mut BTreeSet<String>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    if k == "action"
                        && let Some(s) = x.as_str()
                    {
                        out.insert(s.to_string());
                    }
                    walk(x, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    for e in &w.scene.entities {
        for comp in ["UiButton", "UiContent"] {
            if let Some(v) = e.components.get(comp) {
                walk(v, &mut out);
            }
        }
    }
    out
}

/// An action a script reads that nothing sets: no binding in the action map, no button.
fn unbound_actions(w: &World, files: &Files, out: &mut Out) {
    let set_by_scene = scene_actions(w);
    for i in w.on() {
        let Some(path) = w
            .get(i, "Script")
            .and_then(|s| s.get("path"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some(text) = files.scripts.get(path) else {
            continue;
        };
        for action in literal_calls(text, &["action", "pressed", "justPressed"]) {
            // Dotted names (`pointer.x`, `save.load`, `ui.screen.down`) are set by the engine.
            if action.contains('.') || set_by_scene.contains(&action) {
                continue;
            }
            if files.bound.as_ref().is_some_and(|b| b.contains(&action)) {
                continue;
            }
            let why = if files.bound.is_some() {
                "the action map does not bind it"
            } else {
                "the scene has no InputConfig action map"
            };
            out.push(warn(
                codes::INPUT_UNBOUND_ACTION,
                w,
                i,
                "Script",
                "components/Script/path",
                format!("script `{path}` reads action `{action}`, and {why}: it stays 0"),
                "bind it in the action map (operation input_bind), or fix the name in the script",
            ));
        }
    }
}

/// A name a script looks up with `engine.find` that several entities share: it gets the
/// lowest id, which may not be the one meant.
fn find_shared_name(w: &World, files: &Files, out: &mut Out) {
    let mut wanted: BTreeMap<String, &str> = BTreeMap::new();
    for (path, text) in &files.scripts {
        for name in literal_calls(text, &["find"]) {
            wanted.entry(name).or_insert(path.as_str());
        }
    }
    if wanted.is_empty() {
        return;
    }
    let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, e) in w.scene.entities.iter().enumerate() {
        if let Some(n) = e.name.as_deref()
            && wanted.contains_key(n)
        {
            by_name.entry(n).or_default().push(i);
        }
    }
    for (name, list) in by_name {
        if list.len() < 2 {
            continue;
        }
        let path = wanted.get(name).copied().unwrap_or("");
        let i = list[1];
        out.push(warn(
            codes::SCRIPT_FIND_SHARED_NAME,
            w,
            i,
            "",
            "name",
            format!(
                "script `{path}` finds `{name}`, and {} entities have that name: find returns the lowest id",
                list.len()
            ),
            "give each entity its own name, or look them up with tags (engine.tagged)",
        ));
    }
}

/// The severity every lint has.
pub const SEVERITY: Severity = Severity::Warning;

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::scene;

    fn scene_with(shape: serde_json::Value, controller: bool) -> Scene {
        let mut components = serde_json::json!({
            "Collider": { "shape": shape, "friction": 0.7, "restitution": 0, "density": 1, "sensor": false }
        });
        if controller {
            components["CharacterController"] = serde_json::json!({});
        }
        let text = serde_json::json!({
            "format": "marionette.scene", "version": 1,
            "entities": [{ "id": 4, "components": components }]
        })
        .to_string();
        scene::parse(&text).expect("test scene parses")
    }

    #[test]
    fn a_character_on_a_sharp_box_is_warned() {
        let cuboid = serde_json::json!({ "Cuboid": { "half_extents": { "x": 1, "y": 1, "z": 1 } } });
        let w = lint(&scene_with(cuboid, true), None);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].code, "physics.character_cuboid");
        assert_eq!(w[0].severity, SEVERITY);
        assert_eq!(w[0].entity, Some(4));
        assert!(w[0].fix.as_deref().unwrap_or("").contains("RoundCuboid"));
    }

    #[test]
    fn rounded_shapes_and_boxes_without_a_character_are_quiet() {
        let round = serde_json::json!({ "RoundCuboid": { "half_extents": { "x": 1, "y": 1, "z": 1 }, "border": 0.1 } });
        let capsule = serde_json::json!({ "Capsule": { "half_height": 0.5, "radius": 0.3 } });
        let cuboid = serde_json::json!({ "Cuboid": { "half_extents": { "x": 1, "y": 1, "z": 1 } } });
        assert!(lint(&scene_with(round, true), None).is_empty());
        assert!(lint(&scene_with(capsule, true), None).is_empty());
        assert!(lint(&scene_with(cuboid, false), None).is_empty());
    }

    #[test]
    fn literal_calls_reads_string_arguments_only() {
        let text = "if (engine.pressed('jump') || engine.action(\"fire\") > 0) {}\n\
                    engine.justPressed(`dash`); engine.action(name); engine.action(`x${i}`);\n\
                    engine.pressed(\"p\" + i + \".pause\");\n\
                    const p = engine.find( 'player' ); [1].find(x => x);";
        assert_eq!(
            literal_calls(text, &["action", "pressed", "justPressed"]),
            ["fire", "jump", "dash"]
        );
        assert_eq!(literal_calls(text, &["find"]), ["player"]);
    }

    #[test]
    fn many_of_one_code_are_capped_and_counted() {
        let entities: Vec<serde_json::Value> = (1..=7)
            .map(|id| {
                serde_json::json!({ "id": id, "components": {
                "RigidBody": { "kind": "Dynamic", "gravity_scale": 1, "linear_damping": 0,
                               "angular_damping": 0, "lock_rotations": false } } })
            })
            .collect();
        let text = serde_json::json!({ "format": "marionette.scene", "version": 1, "entities": entities })
            .to_string();
        let w = lint(&scene::parse(&text).expect("parses"), None);
        assert_eq!(w.len(), PER_CODE);
        assert!(
            w[PER_CODE - 1].message.ends_with("(4 more like it)"),
            "{}",
            w[2].message
        );
    }

    #[test]
    fn a_child_pose_follows_its_parent() {
        let text = serde_json::json!({ "format": "marionette.scene", "version": 1, "entities": [
            { "id": 1, "components": { "Transform": {
                "translation": { "x": 10, "y": 0, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                "scale": { "x": 2, "y": 2, "z": 2 } } } },
            { "id": 2, "components": { "ChildOf": { "parent": 1,
                "translation": { "x": 1, "y": 0, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                "scale": { "x": 1, "y": 1, "z": 1 } } } }
        ]})
        .to_string();
        let s = scene::parse(&text).expect("parses");
        let w = World::new(&s, None);
        let p = w.pose[1].expect("child has a pose");
        assert_eq!(p.t, [12.0, 0.0, 0.0]);
        assert_eq!(p.s, [2.0, 2.0, 2.0]);
    }
}

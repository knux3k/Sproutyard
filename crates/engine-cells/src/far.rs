//! Far stand-ins (package WLD-13, decision 0448): one merged low-detail mesh per cell and per
//! group of 4 by 4 and 16 by 16 cells, so a world shows its far side while only the cells near
//! the anchors are loaded.
//!
//! A stand-in is presentation only: nothing in the simulation reads it, and it is not in the
//! scene, the save or the state hash. This file holds what makes one: the file format, the
//! shapes a model is reduced to, the mesh and the bake that writes every stand-in of a world
//! from its cell files. [`crate::far_draw`] picks and draws them.
//!
//! What a stand-in holds: every drawn model of its cells reduced to boxes (a built-in round
//! shape to an eight-sided one), coloured by its material, and the ground as a 16 by 16 grid
//! of heights with a colour per point and a skirt that hides cracks against nearer ground.
//! The colour is per vertex rather than in a texture: a far stand-in covers a few pixels per
//! building, and vertex colours keep it one mesh with no image to load (decision 0448).
//!
//! On a round world (decision 0756) the cells are squares of the six face grids side by side
//! in the face strip (decision 0605), so the same keys, files and levels serve: a group is
//! made only at the levels whose side divides a face's cells, so no group spans two faces.
//! A stand-in's ground is bent onto the sphere (heights above it, skirts toward its centre)
//! and its mesh sits at the point on the sphere under its low corner; the pieces are where
//! the models are, in the planet's one frame, so nothing about them changes.
//!
//! Ownership in C terms: a [`Piece`] is a plain value (a 3x4 matrix and a colour). [`bake`]
//! owns the pieces of one 16 by 16 group at a time (a heap array), writes its files and drops
//! them, so a bake of any world size holds one group. Shapes of model files are kept in a
//! bounded map ([`Shapes`]) owned by the caller.

use crate::round::Faces;
use engine_core::mesh::GameMesh;
use engine_core::scene::{Scene, SceneEntity};
use glam::{Mat3, Mat4, Quat, Vec3};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Levels of stand-in: a cell, 4 by 4 cells, 16 by 16 cells.
pub const LEVELS: usize = 3;
/// Cells along one side of a stand-in of each level.
pub const SPAN: [i32; LEVELS] = [1, 4, 16];
/// Ground quads along one side of every stand-in, whatever its level.
pub const GROUND: usize = 16;
/// Most pieces one stand-in keeps (the largest, in order); the rest are too small to see.
pub const MAX_PIECES: usize = 2048;
/// The folder of stand-ins inside the cells folder.
pub const FOLDER: &str = "far";
/// Most model files whose shapes [`Shapes`] keeps.
pub const SHAPES_KEPT: usize = 256;

const MAGIC: &[u8; 6] = b"SYFAR\0";
/// Version of the stand-in file format.
pub const FORMAT: u16 = 1;

/// A shape a model is reduced to: each is centred on the origin with a side (or diameter and
/// height) of 1, like the engine's built-in shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Box,
    /// An eight-sided prism (cylinders, capsules, spheres).
    Round,
    /// An eight-sided pyramid.
    Cone,
}

/// One shape of a stand-in: the unit shape under `m` (world metres), in a linear colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub shape: Shape,
    pub m: Mat4,
    pub colour: [f32; 4],
}

impl Piece {
    /// Largest side after the matrix: what decides whether a piece is worth drawing far out.
    pub fn size(&self) -> f32 {
        self.m
            .x_axis
            .truncate()
            .length()
            .max(self.m.y_axis.truncate().length())
            .max(self.m.z_axis.truncate().length())
    }
}

/// The ground of a stand-in: `(GROUND + 1)` squared points, rows along +Z of points along +X,
/// each a height in metres and a linear colour; `None` off the ground.
pub type Ground = Vec<Option<(f32, [f32; 4])>>;

/// What a stand-in is made of, before it is a mesh.
#[derive(Debug, Clone, Default)]
pub struct Parts {
    pub pieces: Vec<Piece>,
    pub ground: Option<Ground>,
}

/// Where a stand-in's mesh lies; its positions are relative to [`Place::origin`], so they
/// stay small far out. Plain data, copied by value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// Flat ground: the square whose low corner is at `(x, z)` metres, on the XZ plane.
    Flat { x: f32, z: f32 },
    /// A round world: the square of face `face` from face point `(s, t)` metres.
    Round {
        faces: Faces,
        face: usize,
        s: f64,
        t: f64,
    },
}

impl Place {
    /// The stand-in of `level` with key `key`, cells of `cell_m` metres. On a round world
    /// `None` when the level's groups would span two faces (its side does not divide a face).
    pub fn of(level: usize, key: (i32, i32), cell_m: f32, faces: Option<&Faces>) -> Option<Place> {
        let span = SPAN[level.min(LEVELS - 1)];
        let side = cell_m * span as f32;
        let Some(f) = faces else {
            return Some(Place::Flat {
                x: key.0 as f32 * side,
                z: key.1 as f32 * side,
            });
        };
        if !level_fits(level, f) {
            return None;
        }
        let (x, z) = (
            i64::from(key.0) * i64::from(span),
            i64::from(key.1) * i64::from(span),
        );
        let (face, i) = engine_core::round::strip_face(x, f.n)?;
        if z < 0 || z >= f.n {
            return None;
        }
        Some(Place::Round {
            faces: *f,
            face,
            s: i as f64 * f.cell_m,
            t: z as f64 * f.cell_m,
        })
    }

    /// The point the mesh's positions are relative to: the low corner, on the sphere for a
    /// round world.
    pub fn origin(&self) -> [f32; 3] {
        match *self {
            Place::Flat { x, z } => [x, 0.0, z],
            Place::Round { faces, face, s, t } => faces.sphere.point_at(face, s, t, 0.0).map(|v| v as f32),
        }
    }
}

/// Whether a round world has stand-ins of `level`: its side divides a face's cells.
pub fn level_fits(level: usize, faces: &Faces) -> bool {
    level < LEVELS && faces.n % i64::from(SPAN[level]) == 0
}

/// The name a stand-in goes under in [`engine_core::mesh::GameMeshes`].
pub fn mesh_name(level: usize, key: (i32, i32)) -> String {
    format!("far/{level}/{}_{}", key.0, key.1)
}

/// The file of a stand-in inside the stand-in folder.
pub fn file_name(level: usize, key: (i32, i32)) -> String {
    format!("{level}_{}_{}.far", key.0, key.1)
}

/// The stand-in folder of a world whose cells folder is `cells_dir`.
pub fn folder(cells_dir: &Path) -> PathBuf {
    cells_dir.join(FOLDER)
}

/// The key of the stand-in of `level` that holds cell `c`.
pub fn key_of(c: (i32, i32), level: usize) -> (i32, i32) {
    let s = SPAN[level.min(LEVELS - 1)];
    (c.0.div_euclid(s), c.1.div_euclid(s))
}

/// Shapes of model files by asset, each a list of (shape, matrix in the model's space,
/// colour). Bounded: the oldest asset is dropped past [`SHAPES_KEPT`].
#[derive(Default)]
pub struct Shapes {
    kept: BTreeMap<String, Vec<(Shape, Mat4, [f32; 4])>>,
    order: std::collections::VecDeque<String>,
}

impl Shapes {
    /// The shapes of `asset`, read once. A model that cannot be read has none (a stand-in
    /// is never worth failing a bake or a frame over).
    pub fn of(&mut self, asset: &str, dir: &Path) -> &[(Shape, Mat4, [f32; 4])] {
        if !self.kept.contains_key(asset) {
            let made = model_shapes(asset, dir);
            if self.order.len() >= SHAPES_KEPT
                && let Some(old) = self.order.pop_front()
            {
                self.kept.remove(&old);
            }
            self.order.push_back(asset.to_owned());
            self.kept.insert(asset.to_owned(), made);
        }
        self.kept.get(asset).map_or(&[], Vec::as_slice)
    }
}

/// A model reduced to shapes: a built-in shape to its own, a model file to one box per part
/// (the part's box in the model's space) in the part's colour.
fn model_shapes(asset: &str, dir: &Path) -> Vec<(Shape, Mat4, [f32; 4])> {
    if let Some(shape) = asset.strip_prefix("primitive:") {
        let unit = |s: Shape, size: Vec3| vec![(s, Mat4::from_scale(size), [1.0; 4])];
        return match shape {
            "cube" => unit(Shape::Box, Vec3::ONE),
            // Flat shapes get a thin box, so they have a top and a bottom.
            "plane" | "grid" => unit(Shape::Box, Vec3::new(1.0, 0.01, 1.0)),
            "sphere" | "cylinder" => unit(Shape::Round, Vec3::ONE),
            "cone" => unit(Shape::Cone, Vec3::ONE),
            "capsule" => unit(Shape::Round, Vec3::new(1.0, 2.0, 1.0)),
            _ => {
                let mut it = shape
                    .strip_prefix("capsule:")
                    .into_iter()
                    .flat_map(|s| s.split(':'));
                let r: f32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.5);
                let h: f32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.5);
                unit(Shape::Round, Vec3::new(2.0 * r, 2.0 * (r + h), 2.0 * r))
            }
        };
    }
    if asset.starts_with(engine_core::mesh::MESH_PREFIX) {
        // A game's own mesh lives in its code, not in a file: it has no stand-in.
        return Vec::new();
    }
    let Ok(model) = engine_assets::load_model(asset, dir) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(model.parts.len());
    for part in &model.parts {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for p in &part.mesh.positions {
            let v = part.transform.transform_point3(Vec3::from(*p));
            lo = lo.min(v);
            hi = hi.max(v);
        }
        if lo.x > hi.x {
            continue;
        }
        let material = model.materials.get(part.material);
        let mut c = material.map_or([1.0; 4], |m| m.base_color);
        if let Some(img) = material
            .and_then(|m| m.base_color_texture)
            .and_then(|i| model.images.get(i))
        {
            let mean = mean_colour(img);
            for k in 0..3 {
                c[k] *= mean[k];
            }
        }
        let size = (hi - lo).max(Vec3::splat(0.01));
        out.push((
            Shape::Box,
            Mat4::from_scale_rotation_translation(size, Quat::IDENTITY, (lo + hi) * 0.5),
            c,
        ));
    }
    out
}

/// The mean linear colour of an image (sRGB bytes are decoded first), from at most 4,096
/// evenly spaced pixels.
fn mean_colour(img: &engine_assets::Image) -> [f32; 3] {
    let n = (img.width as usize) * (img.height as usize);
    if n == 0 || img.rgba.len() < n * 4 {
        return [1.0; 3];
    }
    let step = (n / 4096).max(1);
    let mut sum = [0.0f64; 3];
    let mut count = 0.0f64;
    let mut i = 0;
    while i < n {
        for (k, total) in sum.iter_mut().enumerate() {
            let v = f64::from(img.rgba[i * 4 + k]) / 255.0;
            *total += if img.srgb { srgb_to_linear(v) } else { v };
        }
        count += 1.0;
        i += step;
    }
    sum.map(|s| (s / count) as f32)
}

fn srgb_to_linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn vec3(v: Option<&Value>, default: f32) -> Vec3 {
    let f = |k: &str| {
        v.and_then(|v| v.get(k))
            .and_then(Value::as_f64)
            .map_or(default, |x| x as f32)
    };
    Vec3::new(f("x"), f("y"), f("z"))
}

fn quat(v: Option<&Value>) -> Quat {
    let f = |k: &str, d: f32| {
        v.and_then(|v| v.get(k))
            .and_then(Value::as_f64)
            .map_or(d, |x| x as f32)
    };
    let q = Quat::from_xyzw(f("x", 0.0), f("y", 0.0), f("z", 0.0), f("w", 1.0));
    if q.length_squared() > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn colour(v: Option<&Value>) -> [f32; 4] {
    let f = |k: &str| {
        v.and_then(|v| v.get(k))
            .and_then(Value::as_f64)
            .map_or(1.0, |x| x as f32)
    };
    [f("r"), f("g"), f("b"), f("a")]
}

/// Pieces of a list of scene entities (a cell file's, or a kept cell's), in world metres:
/// every entity with a `Model` and a place, not `Hidden`. A child is placed through its
/// `ChildOf` under its parent; a `CellPosition` adds its whole cells of `cell_m`.
pub fn pieces_of(
    entities: &[SceneEntity],
    cell_m: f32,
    dir: &Path,
    shapes: &mut Shapes,
    out: &mut Vec<Piece>,
) {
    let by_id: BTreeMap<u64, &SceneEntity> = entities.iter().map(|e| (e.id, e)).collect();
    let mut placed: BTreeMap<u64, Option<Mat4>> = BTreeMap::new();
    for e in entities {
        let Some(model) = e
            .components
            .get("Model")
            .and_then(|m| m.get("asset"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        if e.components.contains_key("Hidden") {
            continue;
        }
        let Some(world) = world_matrix(e.id, &by_id, &mut placed, cell_m, 0) else {
            continue;
        };
        // `ModelPlacement` moves, turns and sizes the drawing (its scale replaces the
        // entity's own).
        let world = match e.components.get("ModelPlacement") {
            Some(p) => {
                let (_, rot, pos) = world.to_scale_rotation_translation();
                let off = vec3(p.get("offset"), 0.0);
                Mat4::from_rotation_translation(rot, pos)
                    * Mat4::from_scale_rotation_translation(
                        vec3(p.get("scale"), 1.0),
                        quat(p.get("rotation")),
                        off,
                    )
            }
            None => world,
        };
        let mut tint = e.components.get("Material").map(|m| colour(m.get("base_color")));
        if let Some(t) = e.components.get("Tint") {
            let t = colour(t.get("color"));
            let base = tint.unwrap_or([1.0; 4]);
            tint = Some([base[0] * t[0], base[1] * t[1], base[2] * t[2], base[3] * t[3]]);
        }
        let has_material = e.components.contains_key("Material");
        for (shape, local, own) in shapes.of(model, dir) {
            let c = match (has_material, tint) {
                // `Material` replaces the model's look; `Tint` multiplies it.
                (true, Some(t)) => t,
                (false, Some(t)) => [own[0] * t[0], own[1] * t[1], own[2] * t[2], own[3] * t[3]],
                (_, None) => *own,
            };
            out.push(Piece {
                shape: *shape,
                m: world * *local,
                colour: c,
            });
        }
    }
}

/// The world matrix of entity `id`: `Transform` (with `Position` as its translation), or its
/// parent's matrix times its `ChildOf` place. `None` without either, or past 64 parents.
fn world_matrix(
    id: u64,
    by_id: &BTreeMap<u64, &SceneEntity>,
    placed: &mut BTreeMap<u64, Option<Mat4>>,
    cell_m: f32,
    depth: u32,
) -> Option<Mat4> {
    if let Some(m) = placed.get(&id) {
        return *m;
    }
    let e = by_id.get(&id)?;
    let c = &e.components;
    let m = if let Some(child) = c.get("ChildOf")
        && depth < 64
        && let Some(parent) = child.get("parent").and_then(Value::as_u64)
    {
        let p = world_matrix(parent, by_id, placed, cell_m, depth + 1);
        p.map(|p| {
            p * Mat4::from_scale_rotation_translation(
                vec3(child.get("scale"), 1.0),
                quat(child.get("rotation")),
                vec3(child.get("translation"), 0.0),
            )
        })
    } else {
        let t = c.get("Transform");
        let pos = c.get("Position").or_else(|| t.and_then(|t| t.get("translation")));
        match pos {
            None => None,
            Some(pos) => {
                let mut at = vec3(Some(pos), 0.0);
                if let Some(cp) = c.get("CellPosition") {
                    // Whole cells (decision 0379): far stand-ins stay within f32's reach.
                    let n = |k: &str| cp.get(k).and_then(Value::as_i64).unwrap_or(0) as f64;
                    let cm = f64::from(cell_m);
                    at += Vec3::new((n("x") * cm) as f32, (n("y") * cm) as f32, (n("z") * cm) as f32);
                }
                Some(Mat4::from_scale_rotation_translation(
                    vec3(t.and_then(|t| t.get("scale")), 1.0),
                    quat(t.and_then(|t| t.get("rotation"))),
                    at,
                ))
            }
        }
    };
    placed.insert(id, m);
    m
}

/// The pieces worth drawing in a stand-in of `side` metres: none smaller than a 256th of the
/// side (a cell keeps everything), at most [`MAX_PIECES`], largest first, ties in list order.
pub fn keep_for(pieces: &[Piece], level: usize, side: f32) -> Vec<Piece> {
    let least = if level == 0 { 0.0 } else { side / 256.0 };
    let mut kept: Vec<(usize, &Piece)> = pieces
        .iter()
        .enumerate()
        .filter(|(_, p)| p.size() >= least)
        .collect();
    if kept.len() > MAX_PIECES {
        kept.sort_by(|a, b| b.1.size().total_cmp(&a.1.size()).then(a.0.cmp(&b.0)));
        kept.truncate(MAX_PIECES);
        kept.sort_by_key(|k| k.0);
    }
    kept.into_iter().map(|(_, p)| *p).collect()
}

/// The mesh of a stand-in at `place` (positions are relative to its origin, so they stay
/// small far out) whose side is `side` metres. `None` when it has nothing.
pub fn build_mesh(parts: &Parts, place: &Place, side: f32) -> Option<GameMesh> {
    let mut m = GameMesh::default();
    let o = Vec3::from(place.origin());
    if let Some(g) = &parts.ground {
        match place {
            Place::Flat { .. } => add_ground(&mut m, g, side),
            Place::Round { faces, face, s, t } => {
                add_round_ground(&mut m, g, faces, *face, [*s, *t], side, o)
            }
        }
    }
    for p in &parts.pieces {
        add_piece(&mut m, p, o);
    }
    (!m.indices.is_empty()).then_some(m)
}

fn push(m: &mut GameMesh, p: Vec3, n: Vec3, c: [f32; 4]) -> u32 {
    let i = m.positions.len() as u32;
    m.positions.push(p.to_array());
    m.normals.push(n.normalize_or(Vec3::Y).to_array());
    m.colors.push(c.map(|v| v.clamp(0.0, 1.0)));
    i
}

fn add_ground(m: &mut GameMesh, g: &Ground, side: f32) {
    let n = GROUND + 1;
    if g.len() != n * n {
        return;
    }
    let step = side / GROUND as f32;
    // Normals from neighbouring heights, so far hills catch the light.
    let h = |i: usize, j: usize| g[j * n + i].map(|s| s.0);
    let base = m.positions.len() as u32;
    for j in 0..n {
        for i in 0..n {
            let (y, c) = g[j * n + i].unwrap_or((0.0, [0.0; 4]));
            // Rise per metre from the neighbours that have ground: both of them inside, one
            // at an edge, and the distance is what lies between the two read.
            let rise = |k: usize, read: &dyn Fn(usize) -> Option<f32>| {
                let low = k.checked_sub(1).and_then(|a| Some((a, read(a)?)));
                let high = (k + 1 < n).then(|| k + 1).and_then(|a| Some((a, read(a)?)));
                let (a, low) = low.unwrap_or((k, y));
                let (b, high) = high.unwrap_or((k, y));
                if a == b {
                    0.0
                } else {
                    (high - low) / ((b - a) as f32 * step)
                }
            };
            let dx = rise(i, &|a| h(a, j));
            let dz = rise(j, &|b| h(i, b));
            push(
                m,
                Vec3::new(i as f32 * step, y, j as f32 * step),
                Vec3::new(-dx, 1.0, -dz),
                c,
            );
        }
    }
    for j in 0..GROUND {
        for i in 0..GROUND {
            let a = j * n + i;
            let (b, c, d) = (a + 1, a + n, a + n + 1);
            if [a, b, c, d].iter().any(|&k| g[k].is_none()) {
                continue;
            }
            let (a, b, c, d) = (base + a as u32, base + b as u32, base + c as u32, base + d as u32);
            // Counter-clockwise seen from +Y.
            m.indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    // A skirt hangs from the edge, so a crack against nearer, finer ground shows ground.
    let drop = step * 0.5;
    let edge: Vec<usize> = (0..GROUND)
        .chain((0..GROUND).map(|j| j * n + GROUND))
        .chain((0..GROUND).map(|i| GROUND * n + GROUND - i))
        .chain((0..GROUND).map(|j| (GROUND - j) * n))
        .collect();
    for (k, &a) in edge.iter().enumerate() {
        let b = edge[(k + 1) % edge.len()];
        let (Some((ya, ca)), Some((yb, cb))) = (g[a], g[b]) else {
            continue;
        };
        let pa = m.positions[base as usize + a];
        let pb = m.positions[base as usize + b];
        let out = Vec3::new(pb[2] - pa[2], 0.0, pa[0] - pb[0]);
        let ta = push(m, Vec3::new(pa[0], ya, pa[2]), out, ca);
        let tb = push(m, Vec3::new(pb[0], yb, pb[2]), out, cb);
        let la = push(m, Vec3::new(pa[0], ya - drop, pa[2]), out, ca);
        let lb = push(m, Vec3::new(pb[0], yb - drop, pb[2]), out, cb);
        // Edge points run clockwise seen from +Y (along +X on the low Z side first), so
        // this order is counter-clockwise seen from outside.
        m.indices.extend_from_slice(&[ta, tb, la, tb, lb, la]);
    }
}

/// [`add_ground`] on a round world: point `(i, j)` is face point `(s + i * step, t + j *
/// step)` at its height above the sphere, relative to `origin`. Normals come from the
/// neighbouring points (the face frame `(s, up, t)` turns like `(X, Y, Z)`, so the winding of
/// flat ground faces outward here too), and the skirt hangs toward the centre.
fn add_round_ground(
    m: &mut GameMesh,
    g: &Ground,
    faces: &Faces,
    face: usize,
    corner: [f64; 2],
    side: f32,
    origin: Vec3,
) {
    let n = GROUND + 1;
    if g.len() != n * n {
        return;
    }
    let step = f64::from(side) / GROUND as f64;
    let o = origin.as_dvec3();
    // Positions and up directions in f64 first, then made relative to the origin: the planet's
    // radius would eat an f32's bits before the subtraction.
    let mut at: Vec<(glam::DVec3, glam::DVec3)> = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            let h = g[j * n + i].map_or(0.0, |p| f64::from(p.0));
            let up = glam::DVec3::from(faces.sphere.dir_at(
                face,
                corner[0] + i as f64 * step,
                corner[1] + j as f64 * step,
            ));
            at.push((up * (faces.sphere.radius + h) - o, up));
        }
    }
    let base = m.positions.len() as u32;
    for j in 0..n {
        for i in 0..n {
            let p = |a: usize, b: usize| at[b * n + a].0;
            let ds = p((i + 1).min(n - 1), j) - p(i.saturating_sub(1), j);
            let dt = p(i, (j + 1).min(n - 1)) - p(i, j.saturating_sub(1));
            let (pos, up) = at[j * n + i];
            let c = g[j * n + i].map_or([0.0; 4], |q| q.1);
            let nrm = dt.cross(ds);
            let nrm = if nrm.length_squared() > 0.0 { nrm } else { up };
            push(m, pos.as_vec3(), nrm.as_vec3(), c);
        }
    }
    for j in 0..GROUND {
        for i in 0..GROUND {
            let a = j * n + i;
            let (b, c, d) = (a + 1, a + n, a + n + 1);
            if [a, b, c, d].iter().any(|&k| g[k].is_none()) {
                continue;
            }
            let (a, b, c, d) = (base + a as u32, base + b as u32, base + c as u32, base + d as u32);
            // Counter-clockwise seen from outside, as flat ground seen from +Y.
            m.indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    let drop = step * 0.5;
    let edge: Vec<usize> = (0..GROUND)
        .chain((0..GROUND).map(|j| j * n + GROUND))
        .chain((0..GROUND).map(|i| GROUND * n + GROUND - i))
        .chain((0..GROUND).map(|j| (GROUND - j) * n))
        .collect();
    for (k, &a) in edge.iter().enumerate() {
        let b = edge[(k + 1) % edge.len()];
        let (Some((_, ca)), Some((_, cb))) = (g[a], g[b]) else {
            continue;
        };
        let ((pa, ua), (pb, ub)) = (at[a], at[b]);
        let out = ua.cross(pb - pa).as_vec3();
        let ta = push(m, pa.as_vec3(), out, ca);
        let tb = push(m, pb.as_vec3(), out, cb);
        let la = push(m, (pa - ua * drop).as_vec3(), out, ca);
        let lb = push(m, (pb - ub * drop).as_vec3(), out, cb);
        // As on flat ground: counter-clockwise seen from outside the square.
        m.indices.extend_from_slice(&[ta, tb, la, tb, lb, la]);
    }
}

/// Unit shape faces as (corner positions, outward normal); every face is a fan.
fn add_piece(m: &mut GameMesh, p: &Piece, origin: Vec3) {
    let world = Mat4::from_translation(-origin) * p.m;
    let nm = Mat3::from_mat4(world);
    if nm.determinant().abs() < 1e-12 {
        return;
    }
    // Normals turn with the inverse transpose, so a stretched box keeps square edges lit.
    let nm = nm.inverse().transpose();
    let face = |m: &mut GameMesh, corners: &[Vec3], normal: Vec3| {
        let n = nm * normal;
        let first = m.positions.len() as u32;
        for c in corners {
            push(m, world.transform_point3(*c), n, p.colour);
        }
        let flip = world.determinant() < 0.0;
        for k in 1..corners.len() as u32 - 1 {
            if flip {
                m.indices.extend_from_slice(&[first, first + k + 1, first + k]);
            } else {
                m.indices.extend_from_slice(&[first, first + k, first + k + 1]);
            }
        }
    };
    let h = 0.5f32;
    match p.shape {
        Shape::Box => {
            let v = |x: f32, y: f32, z: f32| Vec3::new(x * h, y * h, z * h);
            face(
                m,
                &[v(1., -1., -1.), v(1., 1., -1.), v(1., 1., 1.), v(1., -1., 1.)],
                Vec3::X,
            );
            face(
                m,
                &[v(-1., -1., 1.), v(-1., 1., 1.), v(-1., 1., -1.), v(-1., -1., -1.)],
                Vec3::NEG_X,
            );
            face(
                m,
                &[v(-1., 1., -1.), v(-1., 1., 1.), v(1., 1., 1.), v(1., 1., -1.)],
                Vec3::Y,
            );
            face(
                m,
                &[v(-1., -1., 1.), v(-1., -1., -1.), v(1., -1., -1.), v(1., -1., 1.)],
                Vec3::NEG_Y,
            );
            face(
                m,
                &[v(-1., -1., 1.), v(1., -1., 1.), v(1., 1., 1.), v(-1., 1., 1.)],
                Vec3::Z,
            );
            face(
                m,
                &[v(1., -1., -1.), v(-1., -1., -1.), v(-1., 1., -1.), v(1., 1., -1.)],
                Vec3::NEG_Z,
            );
        }
        Shape::Round | Shape::Cone => {
            let ring: Vec<Vec3> = (0..8)
                .map(|k| {
                    let a = k as f32 * std::f32::consts::FRAC_PI_4;
                    Vec3::new(a.cos() * h, 0.0, -a.sin() * h)
                })
                .collect();
            let low = |v: Vec3| v - Vec3::Y * h;
            let high = |v: Vec3| v + Vec3::Y * h;
            for k in 0..8 {
                let (a, b) = (ring[k], ring[(k + 1) % 8]);
                let out = (a + b).normalize_or(Vec3::X);
                if p.shape == Shape::Round {
                    face(m, &[low(a), low(b), high(b), high(a)], out);
                } else {
                    let tip = Vec3::Y * h;
                    face(
                        m,
                        &[low(a), low(b), tip],
                        (out + Vec3::Y * 0.5).normalize_or(Vec3::Y),
                    );
                }
            }
            let bottom: Vec<Vec3> = ring.iter().rev().map(|v| low(*v)).collect();
            face(m, &bottom, Vec3::NEG_Y);
            if p.shape == Shape::Round {
                let top: Vec<Vec3> = ring.iter().map(|v| high(*v)).collect();
                face(m, &top, Vec3::Y);
            }
        }
    }
}

/// A stand-in file: [`MAGIC`], [`FORMAT`] (u16), points along a ground side (u16: 0 without
/// ground, else `GROUND + 1`), the ground points (a byte that says whether a point is on
/// ground, its height as f32 and its colour as four bytes), then the mesh: vertex count (u32),
/// index count (u32), positions (3 f32), normals (3 f32), colours (4 bytes), indices (u32).
/// Little-endian. The ground points let a stand-in be rebuilt after an edit without the tile.
pub fn encode(ground: Option<&Ground>, mesh: &GameMesh) -> Vec<u8> {
    let nv = mesh.positions.len();
    let mut out = Vec::with_capacity(32 + nv * 28 + mesh.indices.len() * 4);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT.to_le_bytes());
    let side = ground.map_or(0u16, |_| (GROUND + 1) as u16);
    out.extend_from_slice(&side.to_le_bytes());
    if let Some(g) = ground {
        for s in g {
            let (on, h, c) = match s {
                Some((h, c)) => (1u8, *h, *c),
                None => (0, 0.0, [0.0; 4]),
            };
            out.push(on);
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&to_bytes(c));
        }
    }
    out.extend_from_slice(&(nv as u32).to_le_bytes());
    out.extend_from_slice(&(mesh.indices.len() as u32).to_le_bytes());
    for p in &mesh.positions {
        p.iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
    }
    for i in 0..nv {
        let n = mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
        n.iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
    }
    for i in 0..nv {
        out.extend_from_slice(&to_bytes(mesh.colors.get(i).copied().unwrap_or([1.0; 4])));
    }
    for i in &mesh.indices {
        out.extend_from_slice(&i.to_le_bytes());
    }
    out
}

fn to_bytes(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Reads [`encode`]'s bytes back: the ground points (if any) and the mesh.
pub fn decode(bytes: &[u8]) -> Result<(Option<Ground>, GameMesh), String> {
    let mut r = Reader { b: bytes, at: 0 };
    if r.take(6)? != MAGIC {
        return Err("not a stand-in file (it must start with SYFAR)".into());
    }
    let version = r.u16()?;
    if version != FORMAT {
        return Err(format!("stand-in format {version}; this engine reads {FORMAT}"));
    }
    let side = r.u16()? as usize;
    let ground = match side {
        0 => None,
        s if s == GROUND + 1 => {
            let mut g = Vec::with_capacity(s * s);
            for _ in 0..s * s {
                let on = r.take(1)?[0];
                let h = r.f32()?;
                let c = r.colour()?;
                g.push((on == 1).then_some((h, c)));
            }
            Some(g)
        }
        s => return Err(format!("{s} ground points a side; stand-ins have {}", GROUND + 1)),
    };
    let nv = r.u32()? as usize;
    let ni = r.u32()? as usize;
    if nv.saturating_mul(28).saturating_add(ni.saturating_mul(4)) > bytes.len() {
        return Err("the stand-in file is shorter than its counts".into());
    }
    let mut m = GameMesh::default();
    for _ in 0..nv {
        m.positions.push([r.f32()?, r.f32()?, r.f32()?]);
    }
    for _ in 0..nv {
        m.normals.push([r.f32()?, r.f32()?, r.f32()?]);
    }
    for _ in 0..nv {
        m.colors.push(r.colour()?);
    }
    for _ in 0..ni {
        m.indices.push(r.u32()?);
    }
    if r.at != bytes.len() {
        return Err("the stand-in file has bytes after its mesh".into());
    }
    m.validate()?;
    Ok((ground, m))
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len());
        let end = end.ok_or("the stand-in file ends early")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn u16(&mut self) -> Result<u16, String> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }

    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn colour(&mut self) -> Result<[f32; 4], String> {
        let s = self.take(4)?;
        Ok([s[0], s[1], s[2], s[3]].map(|v| f32::from(v) / 255.0))
    }
}

/// The index of a world's stand-ins: which exist at each level. Written by [`bake`] as
/// `index.json` in the stand-in folder, read once by the drawing side.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Index {
    pub format: u16,
    pub cell_m: f32,
    /// Keys per level (cells, 4 by 4 groups, 16 by 16 groups), sorted.
    pub levels: Vec<Vec<(i32, i32)>>,
    /// The round world the stand-ins were baked for; absent on flat ground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<RoundOf>,
}

/// The sizes of the round world a bake was made for: a world whose sizes differ draws none
/// of its stand-ins.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RoundOf {
    pub radius_m: f64,
    pub face_cells: i64,
}

impl RoundOf {
    pub fn of(f: &Faces) -> RoundOf {
        RoundOf {
            radius_m: f.sphere.radius,
            face_cells: f.n,
        }
    }
}

/// What a bake made.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct FarBaked {
    /// Stand-ins written per level (cells, 4 by 4, 16 by 16).
    pub written: [usize; LEVELS],
    pub triangles: usize,
    pub bytes: usize,
    /// Cells that had ground.
    pub ground_cells: usize,
    /// Older `.far` files left in the folder (not written by this bake).
    pub stale_files: usize,
}

/// Ground for a bake: height and colour at a world point (x, z) in metres, and the extent
/// (min x, min z, max x, max z) that has ground. On a round world [`GroundSource::on_face`]
/// is asked instead of `sample`.
pub trait GroundSource {
    fn sample(&mut self, x: f64, z: f64) -> Option<(f32, [f32; 4])>;
    fn extent(&self) -> [f64; 4];
    /// Round world: height above the sphere and colour at face `face`, at `(u, v)` as
    /// fractions of the face's side (0 to 1 on both axes, so edges are exact whatever the
    /// ground's own grid). `None` by default: no round ground.
    fn on_face(&mut self, face: usize, u: f64, v: f64) -> Option<(f32, [f32; 4])> {
        let _ = (face, u, v);
        None
    }
}

/// How a bake writes a file: path and bytes.
pub type WriteFn<'a> = dyn FnMut(&Path, &[u8]) -> Result<(), String> + 'a;

/// Writes every stand-in of a world: reads each cell file in `cells_dir` (the scene's cells
/// folder; `scene_dir` resolves model paths), samples `ground` per cell, and writes the cells'
/// stand-ins, their 4 by 4 and 16 by 16 groups and `index.json` into `cells_dir/far`. One 16
/// by 16 group is in memory at a time. `faces`: the world is round (cells of the face strip).
pub fn bake(
    cells_dir: &Path,
    scene_dir: &Path,
    cell_m: f32,
    faces: Option<&Faces>,
    mut ground: Option<&mut dyn GroundSource>,
    write: &mut WriteFn<'_>,
) -> Result<FarBaked, String> {
    let mut cells: Vec<(i32, i32)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(cells_dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(c) = parse_cell_name(&name) {
                cells.push(c);
            }
        }
    }
    let mut all: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
    for c in &cells {
        all.entry(key_of(*c, 2)).or_default().push(*c);
    }
    let cm = f64::from(cell_m);
    if let (Some(f), Some(_)) = (faces, ground.as_deref()) {
        // Every cell of the six faces may have ground.
        let n = f.n.saturating_mul(f.n).saturating_mul(6);
        if n > 4_000_000 {
            return Err(format!(
                "the round world has {n} cells; at most 4,000,000 have far stand-ins (make cells larger)"
            ));
        }
        for x in 0..6 * f.n {
            for z in 0..f.n {
                let c = (x as i32, z as i32);
                all.entry(key_of(c, 2)).or_default().push(c);
            }
        }
    } else if let Some(g) = ground.as_deref() {
        let e = g.extent();
        let (x0, z0) = ((e[0] / cm).floor() as i64, (e[1] / cm).floor() as i64);
        let (x1, z1) = ((e[2] / cm).ceil() as i64, (e[3] / cm).ceil() as i64);
        let n = (x1 - x0).max(0).saturating_mul((z1 - z0).max(0));
        if n > 4_000_000 {
            return Err(format!(
                "the ground covers {n} cells; at most 4,000,000 have far stand-ins (make cells larger)"
            ));
        }
        for x in x0..x1 {
            for z in z0..z1 {
                let c = (x as i32, z as i32);
                all.entry(key_of(c, 2)).or_default().push(c);
            }
        }
    }
    let far_dir = folder(cells_dir);
    let mut out = FarBaked::default();
    let mut index = Index {
        format: FORMAT,
        cell_m,
        levels: vec![Vec::new(); LEVELS],
        round: faces.map(RoundOf::of),
    };
    let mut written: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut shapes = Shapes::default();
    for (big, list) in &mut all {
        list.sort_unstable();
        list.dedup();
        // Pieces and ground of every cell of this 16 by 16 group.
        let mut per_cell: BTreeMap<(i32, i32), (Vec<Piece>, Option<Ground>)> = BTreeMap::new();
        for c in list.iter() {
            let mut pieces = Vec::new();
            let path = cells_dir.join(crate::bake::file_name(*c));
            if let Ok(text) = std::fs::read_to_string(&path) {
                let scene: Scene = engine_core::scene::parse(&text).map_err(|e| {
                    format!(
                        "{}: {}",
                        path.display(),
                        e.0.first().map_or(String::new(), |d| d.message.clone())
                    )
                })?;
                pieces_of(&scene.entities, cell_m, scene_dir, &mut shapes, &mut pieces);
            }
            let g = ground.as_deref_mut().and_then(|g| match faces {
                Some(f) => sample_round_ground(g, f, *c),
                None => sample_ground(g, *c, cell_m),
            });
            if g.is_some() {
                out.ground_cells += 1;
            }
            if !pieces.is_empty() || g.is_some() {
                per_cell.insert(*c, (pieces, g));
            }
        }
        for (level, &span) in SPAN.iter().enumerate() {
            if faces.is_some_and(|f| !level_fits(level, f)) {
                continue;
            }
            let mut keys: Vec<(i32, i32)> = per_cell.keys().map(|c| key_of(*c, level)).collect();
            keys.dedup();
            keys.sort_unstable();
            keys.dedup();
            for k in keys {
                let side = cell_m * span as f32;
                let mut pieces = Vec::new();
                let mut grounds: BTreeMap<(i32, i32), &Ground> = BTreeMap::new();
                for dz in 0..span {
                    for dx in 0..span {
                        let c = (k.0 * span + dx, k.1 * span + dz);
                        if let Some((p, g)) = per_cell.get(&c) {
                            pieces.extend_from_slice(p);
                            if let Some(g) = g {
                                grounds.insert((dx, dz), g);
                            }
                        }
                    }
                }
                let parts = Parts {
                    pieces: keep_for(&pieces, level, side),
                    ground: (!grounds.is_empty()).then(|| coarse_ground(&grounds, span)),
                };
                let Some(place) = Place::of(level, k, cell_m, faces) else {
                    continue;
                };
                let Some(mesh) = build_mesh(&parts, &place, side) else {
                    continue;
                };
                let bytes = encode(parts.ground.as_ref(), &mesh);
                let name = file_name(level, k);
                write(&far_dir.join(&name), &bytes)?;
                written.insert(name);
                out.written[level] += 1;
                out.triangles += mesh.triangles();
                out.bytes += bytes.len();
                index.levels[level].push(k);
            }
        }
        let _ = big;
    }
    for l in &mut index.levels {
        l.sort_unstable();
    }
    let text = serde_json::to_string(&index).map_err(|e| e.to_string())?;
    write(&far_dir.join("index.json"), text.as_bytes())?;
    out.stale_files = std::fs::read_dir(&far_dir).map_or(0, |rd| {
        rd.flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.ends_with(".far") && !written.contains(&n)
            })
            .count()
    });
    Ok(out)
}

/// `x_z` of a `<x>_<z>.cell.json` name.
pub fn parse_cell_name(name: &str) -> Option<(i32, i32)> {
    let stem = name.strip_suffix(".cell.json")?;
    let (x, z) = stem.split_once('_')?;
    Some((x.parse().ok()?, z.parse().ok()?))
}

/// The ground points of cell `c`, or `None` when none of them is on ground.
pub fn sample_ground(g: &mut dyn GroundSource, c: (i32, i32), cell_m: f32) -> Option<Ground> {
    let n = GROUND + 1;
    let step = f64::from(cell_m) / GROUND as f64;
    let (x0, z0) = (
        f64::from(c.0) * f64::from(cell_m),
        f64::from(c.1) * f64::from(cell_m),
    );
    let mut out = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            out.push(g.sample(x0 + i as f64 * step, z0 + j as f64 * step));
        }
    }
    out.iter().any(Option::is_some).then_some(out)
}

/// [`sample_ground`] on a round world: the points of strip cell `c` on its face, asked as
/// fractions of the face so the last point of a face's last cell is on that face's edge.
pub fn sample_round_ground(g: &mut dyn GroundSource, f: &Faces, c: (i32, i32)) -> Option<Ground> {
    let (face, i) = engine_core::round::strip_face(i64::from(c.0), f.n)?;
    let n = GROUND + 1;
    let total = (f.n * GROUND as i64) as f64;
    let (u0, v0) = (i * GROUND as i64, i64::from(c.1) * GROUND as i64);
    let mut out = Vec::with_capacity(n * n);
    for j in 0..n {
        for k in 0..n {
            let u = (u0 + k as i64) as f64 / total;
            let v = (v0 + j as i64) as f64 / total;
            out.push(g.on_face(face, u, v));
        }
    }
    out.iter().any(Option::is_some).then_some(out)
}

/// The ground of a group of `span` by `span` cells from its cells' grounds (keyed by the
/// cell's place in the group): every `span`th point, so a group needs no new samples.
fn coarse_ground(cells: &BTreeMap<(i32, i32), &Ground>, span: i32) -> Ground {
    let n = GROUND + 1;
    let span = span as usize;
    let mut out = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            // Point (i, j) of the group is fine point (i * span, j * span) across its cells.
            let (u, v) = (i * span, j * span);
            let (mut cx, mut lx) = (u / GROUND, u % GROUND);
            let (mut cz, mut lz) = (v / GROUND, v % GROUND);
            if cx == span {
                cx -= 1;
                lx = GROUND;
            }
            if cz == span {
                cz -= 1;
                lz = GROUND;
            }
            let s = cells
                .get(&(cx as i32, cz as i32))
                .and_then(|g| g.get(lz * n + lx).copied().flatten());
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ground rising one metre per metre along +X and +Z, 16 m a side.
    fn slope() -> Ground {
        (0..=GROUND)
            .flat_map(|j| (0..=GROUND).map(move |i| Some(((i + j) as f32, [0.5; 4]))))
            .collect()
    }

    #[test]
    fn a_slope_has_one_normal_up_to_its_edges() {
        let mut m = GameMesh::default();
        add_ground(&mut m, &slope(), 16.0);
        let want = Vec3::new(-1.0, 1.0, -1.0).normalize();
        for (k, n) in m.normals.iter().take((GROUND + 1) * (GROUND + 1)).enumerate() {
            assert!(Vec3::from(*n).distance(want) < 1e-5, "point {k}: {n:?}");
        }
    }

    #[test]
    fn skirts_face_the_way_their_normals_point() {
        let mut m = GameMesh::default();
        add_ground(&mut m, &slope(), 16.0);
        // Ground comes first: two triangles a square. The rest is the skirt.
        let skirt = &m.indices[GROUND * GROUND * 6..];
        assert!(!skirt.is_empty());
        for t in skirt.as_chunks::<3>().0 {
            let p = |k: usize| Vec3::from(m.positions[t[k] as usize]);
            let front = (p(1) - p(0)).cross(p(2) - p(0));
            let out = Vec3::from(m.normals[t[0] as usize]);
            // Away from the middle of the square, as the normal says.
            assert!(out.dot(p(0) - Vec3::new(8.0, p(0).y, 8.0)) > 0.0, "{out}");
            assert!(front.dot(out) > 0.0, "a skirt triangle faces inward");
        }
    }

    #[test]
    fn a_box_round_trips_through_a_file() {
        let p = Piece {
            shape: Shape::Box,
            m: Mat4::from_scale_rotation_translation(
                Vec3::new(2.0, 4.0, 2.0),
                Quat::IDENTITY,
                Vec3::new(5.0, 2.0, 5.0),
            ),
            colour: [0.5, 0.25, 0.125, 1.0],
        };
        let parts = Parts {
            pieces: vec![p],
            ground: Some(vec![
                Some((1.0, [0.2, 0.4, 0.1, 1.0]));
                (GROUND + 1) * (GROUND + 1)
            ]),
        };
        let m = build_mesh(&parts, &Place::Flat { x: 0.0, z: 0.0 }, 16.0).unwrap();
        // 16 by 16 quads of ground, four skirt sides of 16 quads, six faces of a box.
        assert_eq!(m.triangles(), 512 + 128 + 12);
        let bytes = encode(parts.ground.as_ref(), &m);
        let (g, back) = decode(&bytes).unwrap();
        assert_eq!(back.positions, m.positions);
        assert_eq!(back.indices, m.indices);
        assert_eq!(
            g.unwrap()[0],
            Some((1.0, [51.0 / 255.0, 102.0 / 255.0, 26.0 / 255.0, 1.0]))
        );
        let (lo, hi) = back.bounds().unwrap();
        assert_eq!(lo[1], 0.0); // the box's foot
        // The skirt hangs half a ground step (0.5 m) below the ground at 1 m.
        assert!(back.positions.iter().any(|p| p[1] == 0.5));
        assert_eq!(hi[1], 4.0);
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn groups_take_every_span_th_ground_point() {
        let n = GROUND + 1;
        let cell = |v: f32| -> Ground { (0..n * n).map(|k| Some((v + k as f32, [1.0; 4]))).collect() };
        let (a, b) = (cell(0.0), cell(1000.0));
        let mut m = BTreeMap::new();
        m.insert((0, 0), &a);
        m.insert((1, 0), &b);
        let g = coarse_ground(&m, 4);
        assert_eq!(g[0].unwrap().0, 0.0);
        assert_eq!(g[1].unwrap().0, 4.0);
        assert_eq!(g[4].unwrap().0, 1000.0);
        assert!(g[8].is_none()); // the third cell along has no ground
    }

    /// A 1,000 m planet whose faces are 16 cells of 98 m.
    fn planet() -> Faces {
        Faces {
            sphere: engine_core::round::Sphere::new(1000.0, 16.0 * 98.0),
            n: 16,
            cell_m: 98.0,
        }
    }

    /// Flat ground 5 m above the sphere, coloured by face.
    struct Shell;

    impl GroundSource for Shell {
        fn sample(&mut self, _: f64, _: f64) -> Option<(f32, [f32; 4])> {
            None
        }

        fn extent(&self) -> [f64; 4] {
            [0.0; 4]
        }

        fn on_face(&mut self, face: usize, _: f64, _: f64) -> Option<(f32, [f32; 4])> {
            Some((5.0, [face as f32 / 6.0, 0.5, 0.5, 1.0]))
        }
    }

    #[test]
    fn round_ground_is_bent_onto_the_sphere_and_faces_out() {
        let f = planet();
        // A 4 by 4 group on face 4 (+Z) touching its corner with faces 0 and 2.
        let key = (4 * 4 + 3, 3);
        let place = Place::of(1, key, 98.0, Some(&f)).unwrap();
        let mut ground = Shell;
        let c = (key.0 * 4, key.1 * 4);
        let g = sample_round_ground(&mut ground, &f, c).unwrap();
        let parts = Parts {
            pieces: Vec::new(),
            ground: Some(g),
        };
        let m = build_mesh(&parts, &place, 98.0).unwrap();
        let o = glam::DVec3::from(place.origin().map(f64::from));
        // The surface points (before the skirt) are 1,005 m from the centre, to f32 rounding.
        let n = (GROUND + 1) * (GROUND + 1);
        for p in &m.positions[..n] {
            let r = (glam::DVec3::from(p.map(f64::from)) + o).length();
            assert!((r - 1005.0).abs() < 0.01, "{r}");
        }
        // Every ground triangle faces away from the centre, and so does its normal.
        for tri in m.indices[..GROUND * GROUND * 6].chunks(3) {
            let [a, b, c] =
                [0, 1, 2].map(|k| Vec3::from(m.positions[tri[k] as usize]) + Vec3::from(place.origin()));
            let out = (b - a).cross(c - a);
            assert!(out.dot(a) > 0.0, "a triangle faces inward");
            assert!(Vec3::from(m.normals[tri[0] as usize]).dot(a.normalize()) > 0.9);
        }
        // The skirt hangs toward the centre: its low points are half a step nearer.
        let low = m.positions[n..]
            .iter()
            .map(|p| (glam::DVec3::from(p.map(f64::from)) + o).length())
            .fold(f64::MAX, f64::min);
        assert!((low - (1005.0 - 98.0 / 16.0 * 0.5)).abs() < 0.01, "{low}");
    }

    #[test]
    fn round_levels_fit_a_face() {
        let f = planet();
        assert!(level_fits(2, &f));
        let five = Faces { n: 20, ..f };
        assert!(level_fits(1, &five) && !level_fits(2, &five));
        assert!(Place::of(2, (0, 0), 98.0, Some(&five)).is_none());
        // Strip column 16 is face 1's first: its corner is face 1's (0, 0).
        match Place::of(0, (16, 3), 98.0, Some(&f)) {
            Some(Place::Round { face, s, t, .. }) => assert_eq!((face, s, t), (1, 0.0, 3.0 * 98.0)),
            p => panic!("{p:?}"),
        }
        assert!(Place::of(0, (96, 0), 98.0, Some(&f)).is_none()); // past the sixth face
        assert!(Place::of(0, (0, 16), 98.0, Some(&f)).is_none());
    }

    #[test]
    fn a_round_bake_covers_six_faces() {
        // A face of 4 cells (the sizes need not make a quarter circle here).
        let f = Faces {
            sphere: engine_core::round::Sphere::new(1000.0, 4.0 * 98.0),
            n: 4,
            cell_m: 98.0,
        };
        let dir = engine_host::temp_dir("far-round-bake").unwrap();
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut write = |p: &Path, b: &[u8]| -> Result<(), String> {
            files.insert(p.file_name().unwrap().to_string_lossy().into_owned(), b.to_vec());
            Ok(())
        };
        let mut ground = Shell;
        let out = bake(
            dir.path(),
            dir.path(),
            98.0,
            Some(&f),
            Some(&mut ground),
            &mut write,
        )
        .unwrap();
        // 6 x 4 x 4 cells, 6 groups of 4 by 4, none of 16 by 16 (it would span faces).
        assert_eq!(out.written, [96, 6, 0]);
        assert_eq!(out.ground_cells, 96);
        let index: Index = serde_json::from_slice(&files["index.json"]).unwrap();
        assert_eq!(
            index.round,
            Some(RoundOf {
                radius_m: 1000.0,
                face_cells: 4
            })
        );
        // The edge points of neighbouring faces' cells meet: the last point of face 2's last
        // column and the first of face 0's are the same place on the sphere (2 is +Y, 0 is +X).
        let at = |name: &str, k: usize, key: (i32, i32)| {
            let (_, m) = decode(&files[name]).unwrap();
            let o = Vec3::from(Place::of(0, key, 98.0, Some(&f)).unwrap().origin());
            Vec3::from(m.positions[k]) + o
        };
        // Face 2's point (side, 0) is face 0's point (0, side): strip cells (11, 0) and (0, 3).
        let n = GROUND + 1;
        let a = at("0_11_0.far", GROUND, (11, 0));
        let b = at("0_0_3.far", GROUND * n, (0, 3));
        assert!(a.distance(b) < 0.01, "{a} {b}");
        assert!((a.length() - 1005.0).abs() < 0.01);
    }

    #[test]
    fn small_pieces_drop_out_of_groups_only() {
        let at = |s: f32| Piece {
            shape: Shape::Box,
            m: Mat4::from_scale(Vec3::splat(s)),
            colour: [1.0; 4],
        };
        let list = vec![at(1.0), at(50.0)];
        assert_eq!(keep_for(&list, 0, 1000.0).len(), 2);
        assert_eq!(keep_for(&list, 1, 4000.0).len(), 1);
        assert_eq!(key_of((-1, 17), 1), (-1, 4));
        assert_eq!(key_of((-1, 17), 2), (-1, 1));
        assert_eq!(parse_cell_name("-3_12.cell.json"), Some((-3, 12)));
    }
}

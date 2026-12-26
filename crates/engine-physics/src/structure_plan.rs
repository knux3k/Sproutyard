//! Structure files (PHY-16, decision 0626): which named parts of a model are a structure's
//! pieces, with each piece's stage, material, mass, strength and the pieces it rests on.
//!
//! A file `house.structure.json` beside its model:
//!
//! ```json
//! { "model": "house.gltf", "stages": ["foundation", "frame", "walls", "roof"],
//!   "pieces": [ { "name": "Floor", "stage": 0, "material": "stone", "mass": 4000 },
//!               { "name": "Post1", "stage": 1, "material": "wood", "mass": 60,
//!                 "rests_on": ["Floor"], "strength": 2 } ] }
//! ```
//!
//! Ownership: a [`Plan`] owns its pieces' points and names; [`StructurePlans`] owns every
//! plan the scene uses (one per file) and the hulls built from them per scale. Readers borrow
//! a plan for the length of one call; nothing is shared by reference count except Rapier's
//! own `SharedShape` (a hull used by several standing structures of one size).

use bevy_ecs::prelude::Resource;
use engine_assets::glam::{Mat4, Vec3 as GVec3};
use rapier3d::prelude::{SharedShape, Vector};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// The most pieces one structure file may list: every list per structure stays small, and
/// `structure_info` stays under its output budget.
pub const MAX_PIECES: usize = 256;

/// Error codes of structure files (stable, decision 0626).
pub mod codes {
    /// The file cannot be read or parsed, or its model cannot be loaded.
    pub const FILE: &str = "structure.file";
    /// A piece is wrong: unknown node, no volume, bad number, unknown support, a name used twice.
    pub const PIECE: &str = "structure.piece";
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFile {
    model: String,
    stages: Vec<String>,
    pieces: Vec<PieceFile>,
}

fn one() -> f32 {
    1.0
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PieceFile {
    name: String,
    stage: u32,
    material: String,
    mass: f32,
    #[serde(default)]
    rests_on: Vec<String>,
    #[serde(default = "one")]
    strength: f32,
}

/// One piece as the simulation uses it. Points and boxes are in the structure's own space
/// before its `Transform.scale`: the node's place in the model is applied.
pub(crate) struct Piece {
    pub name: String,
    pub material: String,
    /// Kilograms; a freed piece's density is this over its hull's volume.
    pub mass: f32,
    /// What a blow must reach at the piece to break it.
    pub strength: f32,
    pub stage: u32,
    /// Indices of the pieces it rests on; empty rests on the ground.
    pub rests_on: Vec<u32>,
    /// The piece as a model asset relative to the scene file: `<model>#<name>`.
    pub asset: String,
    /// The node's matrix in the model (column major): where the piece is drawn.
    pub rest: [f32; 16],
    /// The node's place, split: translation, rotation (x, y, z, w) and scale.
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    pub points: Vec<[f32; 3]>,
    /// For a STEP model (decision 0794), the run of `points` of each solid: the standing
    /// collider is one hull per solid. Empty: one hull of every point (glTF pieces).
    pub solids: Vec<std::ops::Range<usize>>,
    /// The piece in its node's own space (before the node's scale), and its triangles: the
    /// game mesh a freed piece's hull is built from.
    pub local: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    /// The hull's volume in m3 at scale 1 (the sum of the solids' hulls for a STEP model).
    pub volume: f32,
}

/// A loaded structure file.
pub(crate) struct Plan {
    pub stages: Vec<String>,
    pub pieces: Vec<Piece>,
}

impl Plan {
    /// The pieces that stand at `stage`, in index order: every piece of that stage or before.
    pub fn at_stage(&self, stage: u32) -> Vec<u32> {
        (0..self.pieces.len() as u32)
            .filter(|&i| self.pieces[i as usize].stage <= stage)
            .collect()
    }

    pub fn index(&self, name: &str) -> Option<u32> {
        self.pieces.iter().position(|p| p.name == name).map(|i| i as u32)
    }
}

/// The hulls of one plan at one scale (scale bits), per piece, in structure space.
type HullKey = (String, [u32; 3]);

/// The most plan-and-scale hull sets kept; the oldest goes first. A village of one house
/// at a few sizes needs a handful.
const HULLS_LIMIT: usize = 64;

/// Every structure file the scene uses, loaded once, and the hulls built from them. Not
/// simulation state: rebuilt from the files on load and on restore, so nothing here is saved.
#[derive(Resource, Default)]
pub(crate) struct StructurePlans {
    pub plans: BTreeMap<String, Plan>,
    /// Files that failed, with the message, so a bad file is reported once.
    pub failed: BTreeMap<String, String>,
    /// Bodies in the physics world when the structure pass last ran (`None`: no 3D physics).
    pub bodies_seen: Option<usize>,
    hulls: Vec<(HullKey, Vec<Vec<SharedShape>>)>,
}

impl StructurePlans {
    /// Loads `file` (relative to `dir`) the first time it is asked for.
    pub fn load(&mut self, file: &str, dir: &Path) -> Result<(), String> {
        if self.plans.contains_key(file) {
            return Ok(());
        }
        if let Some(m) = self.failed.get(file) {
            return Err(m.clone()); // a short message, once per bad file and call
        }
        match load_plan(file, dir) {
            Ok(p) => {
                self.plans.insert(file.to_string(), p);
                Ok(())
            }
            Err(m) => {
                self.failed.insert(file.to_string(), m.clone()); // kept to report it once
                Err(m)
            }
        }
    }

    /// The hulls of `file`'s pieces at `scale`, built the first time: one per piece, or one
    /// per solid of a STEP piece. None for a piece or solid the scale flattens.
    pub fn hulls(&mut self, file: &str, scale: [f32; 3]) -> Option<&[Vec<SharedShape>]> {
        let key: HullKey = (file.to_string(), scale.map(f32::to_bits));
        if let Some(i) = self.hulls.iter().position(|(k, _)| *k == key) {
            return self.hulls.get(i).map(|(_, h)| h.as_slice());
        }
        let plan = self.plans.get(file)?;
        let hull = |pts: &[[f32; 3]]| {
            let pts: Vec<Vector> = pts
                .iter()
                .map(|q| Vector::new(q[0] * scale[0], q[1] * scale[1], q[2] * scale[2]))
                .collect();
            SharedShape::convex_hull(&pts)
        };
        let made: Vec<Vec<SharedShape>> = plan
            .pieces
            .iter()
            .map(|p| {
                if p.solids.is_empty() {
                    hull(&p.points).into_iter().collect()
                } else {
                    p.solids
                        .iter()
                        .filter_map(|r| p.points.get(r.clone()).and_then(hull))
                        .collect()
                }
            })
            .collect();
        if self.hulls.len() >= HULLS_LIMIT {
            self.hulls.remove(0);
        }
        self.hulls.push((key, made));
        self.hulls.last().map(|(_, h)| h.as_slice())
    }
}

/// The model asset `model` names, relative to the scene: the structure file's folder joined.
fn beside(file: &str, model: &str) -> String {
    match file.rfind('/') {
        Some(i) => format!("{}/{model}", &file[..i]),
        None => model.to_string(),
    }
}

/// Reads and checks a structure file. Errors are one line that names the file.
pub(crate) fn load_plan(file: &str, dir: &Path) -> Result<Plan, String> {
    let text = engine_host::files::read_to_string(&dir.join(file))
        .map_err(|e| format!("cannot read structure file {file}: {e}"))?;
    let f: PlanFile = serde_json::from_str(&text).map_err(|e| format!("structure file {file}: {e}"))?;
    let piece_err = |m: String| format!("structure file {file}: {m}");
    if f.pieces.is_empty() || f.pieces.len() > MAX_PIECES {
        return Err(piece_err(format!(
            "it lists {} pieces; it needs 1 to {MAX_PIECES}",
            f.pieces.len()
        )));
    }
    if f.stages.is_empty() {
        return Err(piece_err("it names no stage".into()));
    }
    let model = beside(file, &f.model);
    let rig = engine_assets::load_rig(&model, dir).map_err(|e| format!("structure file {file}: {e}"))?;
    let rest = rig.rest_pose();
    let mut nodes = Vec::with_capacity(f.pieces.len());
    for (i, p) in f.pieces.iter().enumerate() {
        if p.name.is_empty() || p.name.contains('#') || p.name.starts_with('@') {
            return Err(piece_err(format!(
                "piece {i} has the name `{}`; use the node's plain name",
                p.name
            )));
        }
        if f.pieces[..i].iter().any(|q| q.name == p.name) {
            return Err(piece_err(format!("piece `{}` is listed twice", p.name)));
        }
        if p.stage as usize >= f.stages.len() {
            return Err(piece_err(format!(
                "piece `{}` has stage {}; the file has {} stages",
                p.name,
                p.stage,
                f.stages.len()
            )));
        }
        if !(p.mass.is_finite() && p.mass > 0.0) || !(p.strength.is_finite() && p.strength >= 0.0) {
            return Err(piece_err(format!(
                "piece `{}` needs a mass above 0 and a strength of 0 or more",
                p.name
            )));
        }
        let node = rig
            .node(&p.name)
            .ok_or_else(|| piece_err(format!("{model} has no node `{}`", p.name)))?;
        nodes.push(node);
    }
    // A piece below another piece would be drawn twice: the other's asset holds it too.
    for (i, &n) in nodes.iter().enumerate() {
        let mut up = rig.nodes.get(n).and_then(|x| x.parent);
        let mut depth = 0;
        while let Some(u) = up {
            if let Some(j) = nodes.iter().position(|&m| m == u) {
                return Err(piece_err(format!(
                    "piece `{}` hangs below piece `{}` in the model; pieces must not nest",
                    f.pieces[i].name, f.pieces[j].name
                )));
            }
            depth += 1;
            if depth > rig.nodes.len() {
                break;
            }
            up = rig.nodes.get(u).and_then(|x| x.parent);
        }
    }
    let mut pieces = Vec::with_capacity(f.pieces.len());
    for (p, &node) in f.pieces.iter().zip(&nodes) {
        let mut rests_on = Vec::with_capacity(p.rests_on.len());
        for r in &p.rests_on {
            let j = f.pieces.iter().position(|q| q.name == *r).ok_or_else(|| {
                piece_err(format!("piece `{}` rests on `{r}`, which is not listed", p.name))
            })?;
            if f.pieces[j].name == p.name {
                return Err(piece_err(format!("piece `{}` rests on itself", p.name)));
            }
            rests_on.push(j as u32);
        }
        let asset = format!("{model}#{}", p.name);
        let m = rest.get(node).copied().unwrap_or(Mat4::IDENTITY.to_cols_array());
        let mat = Mat4::from_cols_array(&m);
        let (s, r, t) = mat.to_scale_rotation_translation();
        if !(s.is_finite() && s.min_element() > 0.0) {
            return Err(piece_err(format!(
                "node `{}` has a scale that is not above 0 (mirrored or flat)",
                p.name
            )));
        }
        // The piece in its node's own space, then placed where the node sits.
        let model_data = engine_assets::load_model(&asset, dir).map_err(piece_err)?;
        let step = engine_assets::step_cache::is_step(Path::new(&model));
        let mut solids = Vec::new();
        let mut points = Vec::new();
        let (mut local, mut indices) = (Vec::new(), Vec::new());
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for part in &model_data.parts {
            if step {
                solids.push(points.len()..points.len() + part.mesh.positions.len());
            }
            let base = local.len() as u32;
            indices.extend(part.mesh.indices.iter().map(|i| base + i));
            for v in &part.mesh.positions {
                let n = part.transform.transform_point3(GVec3::from(*v));
                local.push([n.x, n.y, n.z]);
                let q = mat.transform_point3(n);
                let q = [q.x, q.y, q.z];
                for k in 0..3 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
                points.push(q);
            }
        }
        let hull_volume = |pts: &[[f32; 3]]| {
            let pts: Vec<Vector> = pts.iter().map(|q| Vector::new(q[0], q[1], q[2])).collect();
            SharedShape::convex_hull(&pts).map_or(0.0, |h| h.mass_properties(1.0).mass())
        };
        let volume = if solids.is_empty() {
            hull_volume(&points)
        } else {
            solids
                .iter()
                .map(|r| points.get(r.clone()).map_or(0.0, hull_volume))
                .sum()
        };
        if !(volume.is_finite() && volume > 1e-9) {
            return Err(piece_err(format!(
                "piece `{}` has no volume; a piece needs a solid shape",
                p.name
            )));
        }
        pieces.push(Piece {
            name: p.name.clone(), // the file's strings move into the plan once, at load
            material: p.material.clone(),
            mass: p.mass,
            strength: p.strength,
            stage: p.stage,
            rests_on,
            asset,
            rest: m,
            translation: t.to_array(),
            rotation: r.to_array(),
            scale: s.to_array(),
            points,
            solids,
            local,
            indices,
            lo,
            hi,
            volume,
        });
    }
    Ok(Plan {
        stages: f.stages,
        pieces,
    })
}

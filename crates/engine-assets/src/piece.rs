//! One piece of a glTF file: `file.glb#Name` (decision 0548).
//!
//! A `Model.asset` may name a node after `#`. The piece is that node and every node below
//! it, drawn in the node's own space: the node's place in the file is taken off, so the
//! piece sits at the entity's origin the way a single-object file would. `#Name#only` keeps
//! the node's own meshes and leaves its children out (what `gltf_instantiate` writes, where
//! every child is an entity of its own). `#@3` names node 3 of the file, for nodes without
//! a name or with a name another node also has.
//!
//! Skinned meshes are left out of a piece: their joints place the vertices, and a piece has
//! no rig to move them. A piece never animates; the whole file does.
//!
//! `#stage.material`, where `stage` is a node and no node has the whole name, is the parts
//! below `stage` whose node names begin with `material.` (after their last `/`), as STEP
//! models name them (`4_roof.felt_blue`; decision 0794). They are merged into one part, so
//! the piece is one draw.

use crate::{MeshData, ModelData, Part, rig::Rig};
use glam::{Mat3, Mat4, Vec3};
use std::path::Path;

/// Which node a piece names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRef<'a> {
    Name(&'a str),
    Index(usize),
}

/// What follows `#` in a model asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece<'a> {
    pub node: NodeRef<'a>,
    /// The node's own meshes only, without the nodes below it.
    pub only: bool,
}

/// Suffix that keeps a node's own meshes only.
pub const ONLY: &str = "#only";

/// Splits a model asset into its file and the piece after `#`, if any. Built-in shapes and
/// game meshes never have a piece.
pub fn split(asset: &str) -> (&str, Option<Piece<'_>>) {
    // A material map after the piece changes how it draws, not what it is.
    let asset = crate::material_map::strip(asset);
    if asset.starts_with("primitive:") || asset.starts_with("mesh:") {
        return (asset, None);
    }
    let Some((file, frag)) = asset.split_once('#') else {
        return (asset, None);
    };
    let (frag, only) = match frag.strip_suffix(ONLY) {
        Some(f) => (f, true),
        None => (frag, false),
    };
    let node = match frag.strip_prefix('@').and_then(|i| i.parse::<usize>().ok()) {
        Some(i) => NodeRef::Index(i),
        None => NodeRef::Name(frag),
    };
    (file, Some(Piece { node, only }))
}

/// The file part of a model asset (the whole string when it names no piece).
pub fn file_of(asset: &str) -> &str {
    split(asset).0
}

/// The fragment that names node `index` called `name` of a file whose node names are
/// `names`: the name when no other node has it, else `@index`.
pub fn fragment(names: &[&str], index: usize, only: bool) -> String {
    let name = names.get(index).copied().unwrap_or("");
    let unique = !name.is_empty()
        && !name.starts_with('@')
        && !name.contains('#')
        && names.iter().filter(|n| **n == name).count() == 1;
    let base = if unique {
        name.to_string()
    } else {
        format!("@{index}")
    };
    if only { format!("{base}{ONLY}") } else { base }
}

/// The node a piece names in `rig`, or an error that lists some names to choose from.
fn find(rig: &Rig, node: NodeRef, file: &str) -> Result<usize, String> {
    let found = match node {
        NodeRef::Index(i) => (i < rig.nodes.len()).then_some(i),
        NodeRef::Name(n) => rig.node(n),
    };
    found.ok_or_else(|| {
        let mut names: Vec<&str> = rig.nodes.iter().take(8).map(|n| n.name.as_str()).collect();
        if rig.nodes.len() > 8 {
            names.push("...");
        }
        let asked = match node {
            NodeRef::Index(i) => format!("@{i}"),
            NodeRef::Name(n) => n.to_string(),
        };
        format!(
            "{file} has no node `{asked}` ({} nodes: {})",
            rig.nodes.len(),
            names.join(", ")
        )
    })
}

/// `node` and the nodes below it (just `node` when `only`).
fn members(rig: &Rig, node: usize, only: bool) -> Vec<bool> {
    let mut keep = vec![false; rig.nodes.len()];
    if let Some(k) = keep.get_mut(node) {
        *k = true;
    }
    if only {
        return keep;
    }
    // Parents come before children in this order, so one pass marks every descendant.
    for i in rig.order() {
        if let Some(p) = rig.nodes[i].parent
            && keep[p]
        {
            keep[i] = true;
        }
    }
    keep
}

/// Cuts a loaded model down to one piece.
pub(crate) fn pick(mut model: ModelData, piece: Piece, file: &str) -> Result<ModelData, String> {
    if let NodeRef::Name(name) = piece.node
        && !piece.only
        && model.rig.node(name).is_none()
        && let Some((stage, material)) = name.rsplit_once('.')
        && let Some(node) = model.rig.node(stage)
    {
        return pick_material(model, node, material, file);
    }
    let node = find(&model.rig, piece.node, file)?;
    let keep = members(&model.rig, node, piece.only);
    let rest = model.rig.rest_pose();
    let inverse = rest
        .get(node)
        .map_or(Mat4::IDENTITY, |m| Mat4::from_cols_array(m).inverse());
    let before = model.parts.len();
    model
        .parts
        .retain(|p| p.node.is_some_and(|n| keep.get(n).copied().unwrap_or(false)));
    let skinned = model.parts.iter().filter(|p| p.skin.is_some()).count();
    model.parts.retain(|p| p.skin.is_none());
    if model.parts.is_empty() {
        let why = if skinned > 0 {
            "only skinned meshes (place the whole file to animate them)"
        } else if before == 0 {
            "no meshes"
        } else {
            "no mesh of its own"
        };
        let name = &model.rig.nodes[node].name;
        return Err(format!("node `{name}` of {file} has {why}"));
    }
    for part in &mut model.parts {
        part.transform = inverse * part.transform;
        // No rig comes with a piece, so no pose may replace this transform.
        part.node = None;
    }
    if skinned > 0 {
        model
            .notes
            .push(format!("{skinned} skinned meshes left out of the piece"));
    }
    model.rig = Rig::default();
    Ok(model)
}

/// Whether a node named `name` holds a part of `material`: its last path segment is
/// `material` or begins with `material.`.
fn of_material(name: &str, material: &str) -> bool {
    let leaf = name.rsplit('/').next().unwrap_or(name);
    leaf.split('.').next() == Some(material)
}

/// Cuts a loaded model down to the parts of one material below `stage`, merged into one part
/// in the stage's own space.
/// Parts placed in one mesh: each part with its placement and, for every part or for none,
/// the colour its vertices are multiplied by (see [`merge`]).
pub(crate) type Placing<'a> = (&'a Part, Mat4, Option<[f32; 4]>);

/// Parts smaller than this share of the merged mesh's size are left out of each coarser
/// level (decision 0798): level 1 draws below a fifth of the view, where such a part covers
/// about a pixel, and level 2 below a twentieth.
pub(crate) const DROP_BELOW: [f32; 2] = [0.01, 0.04];

/// One mesh of every part of `list`, and its coarser levels where every part has them: a
/// level holds each part's own level of that rank, without the parts too small to see there
/// ([`DROP_BELOW`]). Parts without levels give a mesh without levels, which the renderer
/// reduces itself.
pub(crate) fn merge(list: &[Placing]) -> MeshData {
    let mut mesh = MeshData::default();
    for &(p, m, colour) in list {
        append(&mut mesh, &p.mesh, m, colour);
    }
    let ranks = list
        .iter()
        .map(|(p, _, _)| p.mesh.levels.len())
        .min()
        .unwrap_or(0);
    if ranks == 0 {
        return mesh;
    }
    let size = |positions: &[[f32; 3]], m: Mat4| {
        let (lo, hi) = positions.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), v| {
            let v = m.transform_point3(Vec3::from(*v));
            (lo.min(v), hi.max(v))
        });
        if positions.is_empty() {
            0.0
        } else {
            (hi - lo).length()
        }
    };
    let whole = size(&mesh.positions, Mat4::IDENTITY);
    for rank in 0..ranks {
        let share = DROP_BELOW.get(rank).or(DROP_BELOW.last()).copied().unwrap_or(0.0);
        let mut level = MeshData::default();
        for &(p, m, colour) in list {
            if size(&p.mesh.positions, m) >= share * whole
                && let Some(l) = p.mesh.levels.get(rank)
            {
                append(&mut level, l, m, colour);
            }
        }
        mesh.levels.push(level);
    }
    mesh
}

/// Adds `p` to `mesh`, its vertices placed by `m`. With `colour`, every vertex gets a
/// colour: the part's own (white where it has none) times `colour`. A caller passes `Some`
/// for every part of a mesh or for none, so colours stay one per vertex.
fn append(mesh: &mut MeshData, p: &MeshData, m: Mat4, colour: Option<[f32; 4]>) {
    // Normals take the inverse transpose, so a scaled part keeps them square to its faces.
    let n = Mat3::from_mat4(m).inverse().transpose();
    let base = mesh.positions.len() as u32;
    mesh.positions.extend(
        p.positions
            .iter()
            .map(|v| m.transform_point3(Vec3::from(*v)).to_array()),
    );
    mesh.normals.extend(
        p.normals
            .iter()
            .map(|v| (n * Vec3::from(*v)).normalize_or_zero().to_array()),
    );
    let count = p.positions.len();
    // Every vertex keeps one normal and one texture coordinate, whatever a part lacked.
    mesh.normals.resize(base as usize + count, [0.0, 1.0, 0.0]);
    if p.uvs.len() == count {
        mesh.uvs.extend_from_slice(&p.uvs);
    } else {
        mesh.uvs.resize(mesh.uvs.len() + count, [0.0; 2]);
    }
    if let Some(c) = colour {
        if p.colors.len() == count {
            mesh.colors
                .extend(p.colors.iter().map(|v| [0, 1, 2, 3].map(|k| v[k] * c[k])));
        } else {
            mesh.colors.resize(mesh.colors.len() + count, c);
        }
    }
    mesh.indices.extend(p.indices.iter().map(|i| base + i));
}

fn pick_material(
    mut model: ModelData,
    stage: usize,
    material: &str,
    file: &str,
) -> Result<ModelData, String> {
    let keep = members(&model.rig, stage, false);
    let inverse = model
        .rig
        .rest_pose()
        .get(stage)
        .map_or(Mat4::IDENTITY, |m| Mat4::from_cols_array(m).inverse());
    let rig = std::mem::take(&mut model.rig);
    let wanted = |p: &Part| {
        p.skin.is_none()
            && p.node.is_some_and(|n| {
                keep.get(n).copied().unwrap_or(false)
                    && rig.nodes.get(n).is_some_and(|x| of_material(&x.name, material))
            })
    };
    let parts: Vec<Part> = std::mem::take(&mut model.parts)
        .into_iter()
        .filter(wanted)
        .collect();
    let stage_name = rig.nodes.get(stage).map_or("", |n| n.name.as_str());
    let Some(first) = parts.first() else {
        return Err(format!(
            "node `{stage_name}` of {file} has no part of material `{material}` (parts named `{material}.<n>`)"
        ));
    };
    let index = first.material;
    let coloured = parts.iter().any(|p| !p.mesh.colors.is_empty());
    let placing: Vec<Placing> = parts
        .iter()
        .filter(|p| p.material == index)
        .map(|p| (p, inverse * p.transform, coloured.then_some([1.0; 4])))
        .collect();
    let left = parts.len() - placing.len();
    let mesh = merge(&placing);
    if left > 0 {
        model.notes.push(format!(
            "{left} parts of `{material}` with another material left out"
        ));
    }
    model.parts = vec![Part {
        mesh,
        material: index,
        transform: Mat4::IDENTITY,
        node: None,
        skin: None,
    }];
    Ok(model)
}

/// The box around one piece of a file at rest, in the node's own space (see
/// [`crate::load_bounds`]).
pub(crate) fn bounds(path: &Path, piece: Piece, file: &str) -> Result<(Vec3, Vec3), String> {
    crate::gltf_file::guarded(path, || bounds_checked(path, piece, file))
}

fn bounds_checked(path: &Path, piece: Piece, file: &str) -> Result<(Vec3, Vec3), String> {
    let (document, buffers) = crate::gltf_file::open(path)?;
    let mut rig = crate::rig::rig_from(&document, &buffers)?;
    let root = crate::import_root(path)?.unwrap_or(Mat4::IDENTITY);
    rig.settle(root);
    let node = find(&rig, piece.node, file)?;
    let keep = members(&rig, node, piece.only);
    let rest = rig.rest_pose();
    let inverse = rest
        .get(node)
        .map_or(Mat4::IDENTITY, |m| Mat4::from_cols_array(m).inverse());
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for n in document.nodes() {
        if !keep.get(n.index()).copied().unwrap_or(false) || n.skin().is_some() {
            continue;
        }
        let Some(world) = rest.get(n.index()) else {
            continue;
        };
        let m = inverse * Mat4::from_cols_array(world) * root;
        for prim in n.mesh().into_iter().flat_map(|m| m.primitives()) {
            if prim.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            for p in crate::quant::positions(&prim, &buffers)? {
                let v = m.transform_point3(Vec3::from(p));
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
    }
    if lo.x > hi.x {
        return Err(format!(
            "node `{}` of {file} has no triangle meshes",
            rig.nodes[node].name
        ));
    }
    Ok((lo, hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box from `lo` to `hi`, as a mesh with one coarser level like itself.
    fn cube(lo: f32, hi: f32) -> Part {
        let positions = vec![[lo, lo, lo], [hi, lo, lo], [hi, hi, lo], [lo, hi, hi]];
        let mesh = MeshData {
            normals: vec![[0.0, 1.0, 0.0]; 4],
            uvs: vec![[0.0; 2]; 4],
            indices: vec![0, 1, 2, 0, 2, 3],
            positions,
            ..MeshData::default()
        };
        Part {
            mesh: MeshData {
                levels: vec![mesh.clone(), mesh.clone()],
                ..mesh
            },
            material: 0,
            transform: Mat4::IDENTITY,
            node: None,
            skin: None,
        }
    }

    /// Decision 0798: merged parts keep their levels, less the parts too small for each.
    #[test]
    fn merged_levels_leave_out_small_parts() {
        let (big, small, tiny) = (cube(0.0, 1.0), cube(0.0, 0.02), cube(0.0, 0.005));
        let list: Vec<Placing> = [&big, &small, &tiny].map(|p| (p, Mat4::IDENTITY, None)).to_vec();
        let m = merge(&list);
        assert_eq!(m.indices.len(), 18);
        // Level 1 drops parts under 1 % of the size, level 2 under 4 %.
        assert_eq!(m.levels.len(), 2);
        assert_eq!(m.levels[0].indices.len(), 12);
        assert_eq!(m.levels[1].indices.len(), 6);
        // One part without levels: the whole merge has none.
        let mut bare = cube(0.0, 1.0);
        bare.mesh.levels.clear();
        let list: Vec<Placing> = [&big, &bare].map(|p| (p, Mat4::IDENTITY, None)).to_vec();
        assert!(merge(&list).levels.is_empty());
    }

    #[test]
    fn split_reads_names_indices_and_only() {
        assert_eq!(split("kit.glb"), ("kit.glb", None));
        assert_eq!(split("primitive:cube"), ("primitive:cube", None));
        assert_eq!(
            split("a/kit.glb#Wall"),
            (
                "a/kit.glb",
                Some(Piece {
                    node: NodeRef::Name("Wall"),
                    only: false
                })
            )
        );
        assert_eq!(
            split("kit.gltf#@3#only"),
            (
                "kit.gltf",
                Some(Piece {
                    node: NodeRef::Index(3),
                    only: true
                })
            )
        );
        assert_eq!(file_of("kit.glb#Door#only"), "kit.glb");
    }

    fn kit() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
    }

    /// The sample level is also a kit: a piece draws alone, at the origin, and `#only`
    /// leaves the children out.
    #[test]
    fn pieces_of_the_sample_level_load_alone() {
        let whole = crate::load_model("assets/level-kit.gltf", &kit()).unwrap();
        let pillar = crate::load_model("assets/level-kit.gltf#Pillar", &kit()).unwrap();
        let only = crate::load_model("assets/level-kit.gltf#Pillar#only", &kit()).unwrap();
        assert_eq!(whole.parts.len(), 10);
        assert_eq!(pillar.parts.len(), 2, "the pillar and its cap");
        assert_eq!(only.parts.len(), 1);
        // The pillar sits at (-2.5, 1, -3) in the file; the piece is centred on its node.
        assert!(only.parts[0].transform.abs_diff_eq(Mat4::IDENTITY, 1e-6));
        let cap = pillar
            .parts
            .iter()
            .map(|p| p.transform.w_axis.y)
            .fold(0.0f32, f32::max);
        assert!(
            (cap - 1.1).abs() < 1e-5,
            "the cap keeps its place on the pillar: {cap}"
        );
        assert!(pillar.rig.nodes.is_empty() && pillar.parts.iter().all(|p| p.node.is_none()));

        let walls = crate::load_model("assets/level-kit.gltf#Walls", &kit()).unwrap();
        assert_eq!(
            walls.parts.len(),
            3,
            "a node without a mesh draws what is below it"
        );
        let by_index = crate::load_model("assets/level-kit.gltf#@9#only", &kit()).unwrap();
        assert_eq!(by_index.parts, only.parts);

        let (lo, hi) = crate::load_bounds("assets/level-kit.gltf#Pillar", &kit()).unwrap();
        assert!((lo - Vec3::new(-0.7, -0.5, -0.7)).length() < 1e-5, "{lo}");
        assert!((hi - Vec3::new(0.7, 1.2, 0.7)).length() < 1e-5, "{hi}");

        let e = crate::load_model("assets/level-kit.gltf#Pilar", &kit()).unwrap_err();
        assert!(e.contains("no node `Pilar`") && e.contains("Floor-col"), "{e}");
        let e = crate::load_model("assets/level-kit.gltf#Lamp", &kit()).unwrap_err();
        assert!(e.contains("no mesh"), "{e}");
    }

    #[test]
    fn fragment_falls_back_to_the_index() {
        let names = ["Wall", "Door", "Door", "", "@x"];
        assert_eq!(fragment(&names, 0, false), "Wall");
        assert_eq!(fragment(&names, 1, true), "@1#only");
        assert_eq!(fragment(&names, 3, false), "@3");
        assert_eq!(fragment(&names, 4, false), "@4");
    }
}

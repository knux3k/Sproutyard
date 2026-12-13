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

use crate::{ModelData, rig::Rig};
use glam::{Mat4, Vec3};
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

/// The box around one piece of a file at rest, in the node's own space (see
/// [`crate::load_bounds`]).
pub(crate) fn bounds(path: &Path, piece: Piece, file: &str) -> Result<(Vec3, Vec3), String> {
    crate::gltf_file::guarded(path, || bounds_checked(path, piece, file))
}

fn bounds_checked(path: &Path, piece: Piece, file: &str) -> Result<(Vec3, Vec3), String> {
    let (document, buffers) = crate::gltf_file::open(path)?;
    let rig = crate::rig::rig_from(&document, &buffers)?;
    let node = find(&rig, piece.node, file)?;
    let keep = members(&rig, node, piece.only);
    let rest = rig.rest_pose();
    let inverse = rest
        .get(node)
        .map_or(Mat4::IDENTITY, |m| Mat4::from_cols_array(m).inverse());
    let root = crate::import_root(path)?.unwrap_or(Mat4::IDENTITY);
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
            let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
            for p in reader.read_positions().ok_or("primitive has no positions")? {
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

//! The node tree of a glTF file as plain data, for turning a file into entities (decision
//! 0549, operation `gltf_instantiate`).
//!
//! Read once per call, nothing cached: one [`FileScene`] owns every node's name, local
//! placement, own-mesh box, light, camera and extras. Lights come from the standard
//! `KHR_lights_punctual` extension and extras from each node's `extras` object; both are read
//! from the file's JSON beside the `gltf` crate's document, so the crate needs no extra
//! features for them.

use glam::{Mat4, Vec3};
use serde_json::Value;
use std::path::Path;

/// A light of the `KHR_lights_punctual` extension, in the file's own units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileLightKind {
    Directional,
    Point,
    /// Cone half angles in radians.
    Spot {
        inner: f32,
        outer: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FileLight {
    pub kind: FileLightKind,
    pub color: [f32; 3],
    /// Candela for point and spot lights, lux for directional ones.
    pub intensity: f32,
    /// Where the light ends; `None` means no limit.
    pub range: Option<f32>,
}

/// A glTF camera. Angles in radians; `ymag` is half the view height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileCamera {
    Perspective {
        yfov: f32,
        znear: f32,
        zfar: Option<f32>,
    },
    Orthographic {
        ymag: f32,
        znear: f32,
        zfar: f32,
    },
}

/// A box as (min, max) corners.
pub type Box3 = ([f32; 3], [f32; 3]);

/// One node of the file's default scene.
#[derive(Debug, Clone, PartialEq)]
pub struct FileNode {
    /// Index in the file's node list (what `#@n` names).
    pub index: usize,
    /// Empty when the node has no name.
    pub name: String,
    /// Position of the parent in [`FileScene::nodes`]; `None` for the scene's top nodes.
    pub parent: Option<usize>,
    /// Local placement under the parent; the import settings' turn and scale are already
    /// folded in (see [`FileScene::load`]).
    pub translation: [f32; 3],
    /// Unit quaternion (x, y, z, w).
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    /// Box (min, max) around the node's own unskinned triangle meshes, in the space its
    /// piece is drawn in (`file#name#only`); `None` when it has none.
    pub mesh: Option<Box3>,
    /// The node's mesh is skinned (a piece leaves it out).
    pub skinned: bool,
    pub light: Option<FileLight>,
    pub camera: Option<FileCamera>,
    /// Direction the node faces (its -Z) in the file's space, unit length.
    pub forward: [f32; 3],
    /// The node's `extras` object, when it has one.
    pub extras: Option<Value>,
}

/// Every node of a file's default scene, parents before children.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileScene {
    pub nodes: Vec<FileNode>,
    /// Name of each node of the whole file by index ("" when unnamed), for fragments.
    pub names: Vec<String>,
}

/// Most nodes one file may give; a level with more is split into files.
pub const MAX_NODES: usize = 4096;

impl FileScene {
    /// Reads the node tree of `path`. When the file's import settings turn or scale it
    /// (decision 0551), each node's local placement `L` becomes `C L C^-1` for that matrix
    /// `C`: pieces draw their vertices through `C` already, so the entities then land where
    /// the turned and scaled file puts them.
    pub fn load(path: &Path) -> Result<Self, String> {
        crate::gltf_file::guarded(path, || Self::load_checked(path))
    }

    fn load_checked(path: &Path) -> Result<Self, String> {
        let (document, buffers) = crate::gltf_file::open(path)?;
        let json = raw_json(path)?;
        let lights = json
            .pointer("/extensions/KHR_lights_punctual/lights")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let root = crate::import_root(path)?;
        let scene = document
            .default_scene()
            .or_else(|| document.scenes().next())
            .ok_or("glTF file has no scene")?;
        let names: Vec<String> = document
            .nodes()
            .map(|n| n.name().unwrap_or("").to_string())
            .collect();
        let mut out = FileScene {
            nodes: Vec::new(),
            names,
        };
        let mut seen = vec![false; document.nodes().len()];
        let mut stack: Vec<(gltf::Node, Option<usize>, Mat4)> =
            scene.nodes().map(|n| (n, None, Mat4::IDENTITY)).collect();
        stack.reverse();
        while let Some((node, parent, parent_world)) = stack.pop() {
            // A file whose node graph is not a tree is broken; each node is taken once.
            if std::mem::replace(&mut seen[node.index()], true) {
                continue;
            }
            if out.nodes.len() >= MAX_NODES {
                return Err(format!(
                    "{} has more than {MAX_NODES} nodes; split the level into several files",
                    path.display()
                ));
            }
            let local = Mat4::from_cols_array_2d(&node.transform().matrix());
            let world = parent_world * local;
            let placed = match root {
                Some(c) => c * local * c.inverse(),
                None => local,
            };
            let (translation, rotation, scale) = match root {
                Some(_) => {
                    let (s, r, t) = placed.to_scale_rotation_translation();
                    (t.to_array(), r.to_array(), s.to_array())
                }
                None => node.transform().decomposed(),
            };
            let turn = root.unwrap_or(Mat4::IDENTITY) * world;
            let forward = turn
                .transform_vector3(Vec3::NEG_Z)
                .normalize_or(Vec3::NEG_Z)
                .to_array();
            let skinned = node.skin().is_some();
            let mesh = if skinned {
                None
            } else {
                own_box(&node, &buffers, root.unwrap_or(Mat4::IDENTITY))?
            };
            let light = node_json(&json, node.index())
                .and_then(|n| n.pointer("/extensions/KHR_lights_punctual/light"))
                .and_then(Value::as_u64)
                .and_then(|i| lights.get(i as usize))
                .and_then(light_of);
            let camera = node.camera().map(|c| match c.projection() {
                gltf::camera::Projection::Perspective(p) => FileCamera::Perspective {
                    yfov: p.yfov(),
                    znear: p.znear(),
                    zfar: p.zfar(),
                },
                gltf::camera::Projection::Orthographic(o) => FileCamera::Orthographic {
                    ymag: o.ymag(),
                    znear: o.znear(),
                    zfar: o.zfar(),
                },
            });
            let extras = node_json(&json, node.index())
                .and_then(|n| n.get("extras"))
                .filter(|e| e.is_object())
                .cloned();
            let at = out.nodes.len();
            out.nodes.push(FileNode {
                index: node.index(),
                name: node.name().unwrap_or("").to_string(),
                parent,
                translation,
                rotation,
                scale,
                mesh,
                skinned,
                light,
                camera,
                forward,
                extras,
            });
            let children: Vec<_> = node.children().collect();
            for child in children.into_iter().rev() {
                stack.push((child, Some(at), world));
            }
        }
        Ok(out)
    }
}

/// The JSON object of node `index` in the file's JSON.
fn node_json(json: &Value, index: usize) -> Option<&Value> {
    json.get("nodes")?.as_array()?.get(index)
}

/// The box around a node's own triangle meshes, vertices through `root` (as a piece draws
/// them).
fn own_box(node: &gltf::Node, buffers: &[gltf::buffer::Data], root: Mat4) -> Result<Option<Box3>, String> {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for prim in node.mesh().into_iter().flat_map(|m| m.primitives()) {
        if prim.mode() != gltf::mesh::Mode::Triangles {
            continue;
        }
        let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
        for p in reader.read_positions().ok_or("primitive has no positions")? {
            let v = root.transform_point3(Vec3::from(p));
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    Ok((lo.x <= hi.x).then(|| (lo.to_array(), hi.to_array())))
}

fn num(v: &Value, key: &str) -> Option<f32> {
    v.get(key).and_then(Value::as_f64).map(|f| f as f32)
}

/// One light of the extension's list; an unknown type is left out.
fn light_of(l: &Value) -> Option<FileLight> {
    let kind = match l.get("type")?.as_str()? {
        "directional" => FileLightKind::Directional,
        "point" => FileLightKind::Point,
        "spot" => {
            let spot = l.get("spot");
            FileLightKind::Spot {
                inner: spot.and_then(|s| num(s, "innerConeAngle")).unwrap_or(0.0),
                outer: spot
                    .and_then(|s| num(s, "outerConeAngle"))
                    .unwrap_or(std::f32::consts::FRAC_PI_4),
            }
        }
        _ => return None,
    };
    let color = l
        .get("color")
        .and_then(Value::as_array)
        .filter(|c| c.len() == 3)
        .map_or([1.0; 3], |c| {
            let f = |i: usize| c[i].as_f64().unwrap_or(1.0) as f32;
            [f(0), f(1), f(2)]
        });
    Some(FileLight {
        kind,
        color,
        intensity: num(l, "intensity").unwrap_or(1.0),
        range: num(l, "range").filter(|r| *r > 0.0),
    })
}

/// The JSON part of a `.gltf` file or of a `.glb` file's first chunk.
fn raw_json(path: &Path) -> Result<Value, String> {
    let bytes =
        engine_host::files::read(path).map_err(|e| format!("cannot load glTF {}: {e}", path.display()))?;
    let json: &[u8] = if bytes.starts_with(b"glTF") {
        // Header (12 bytes), then the first chunk: length, type `JSON`, data.
        let len = bytes
            .get(12..16)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_le_bytes)
            .ok_or_else(|| format!("{}: glb header cut short", path.display()))? as usize;
        bytes
            .get(20..20usize.saturating_add(len))
            .ok_or_else(|| format!("{}: glb JSON chunk cut short", path.display()))?
    } else {
        &bytes
    };
    serde_json::from_slice(json).map_err(|e| format!("cannot load glTF {}: {e}", path.display()))
}

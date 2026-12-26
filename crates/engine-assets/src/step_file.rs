//! STEP files (`.step`, `.stp`) as models (decision 0790, roadmap AST-17).
//!
//! Each solid of the file is one [`Part`]. Its vertices stay in the solid's own frame, in
//! metres, and its transform is that frame's placement in the model, so the frame (along the
//! grain for a plank) is kept for whatever reads it later. The model is turned from the CAD
//! layout (Z up, front facing -Y) to the engine's (Y up, front facing +Z) unless the import
//! settings say `"up_axis": "y"`.
//!
//! Rig nodes name the assembly: one node per assembly level and one per part (named by its
//! path, `stage/part`), parents first, so `file.step#stage` is the stage as a piece. Every node
//! rests at its part's placement and stage nodes at the model's origin, so a stage lifted out
//! as a piece keeps its place in the building.
//!
//! Materials: one per material name, the part name before its first `.` (`wood_oak.014` is
//! `wood_oak`), coloured by the first part of that name. A part that is not read is skipped
//! and named in a note with the reason; the others load.
//!
//! Ownership: [`load`] reads the file's bytes through the game file layer, hands them to
//! `engine_step::read` by reference and turns its owned parts into the model's owned meshes.

use crate::import_settings::{self, UpAxis};
use crate::rig::{Rig, RigNode};
use crate::{MaterialData, MeshData, ModelData, NOTES_LIMIT, Part};
use glam::{Mat3, Mat4, Quat, Vec3};
use std::collections::BTreeMap;
use std::path::Path;

/// Millimetres to metres.
const MM: f32 = 0.001;

/// The mesher's settings from the file's import settings.
fn settings(path: &Path) -> Result<engine_step::Settings, String> {
    let s = import_settings::load_for(path)?;
    let mut out = engine_step::Settings::default();
    if let Some(c) = s.chord_mm {
        out.chord_mm = c;
    }
    if let Some(a) = s.angle_deg {
        out.angle_rad = a.to_radians();
    }
    if let Some(a) = s.smooth_deg {
        out.smooth_angle_rad = a.to_radians();
    }
    Ok(out)
}

/// The turn and scale the import settings put on the whole model.
fn root(path: &Path) -> Result<Mat4, String> {
    let s = import_settings::load_for(path)?;
    let scale = Mat4::from_scale(Vec3::splat(s.scale.unwrap_or(1.0)));
    // CAD files are Z up with their front facing -Y: a quarter turn about X takes
    // (x, y, z) to (x, z, -y), so up becomes +Y and the front +Z.
    let up = match s.up_axis.unwrap_or(UpAxis::Z) {
        UpAxis::Z => Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        UpAxis::Y => Mat4::IDENTITY,
    };
    Ok(up * scale)
}

/// Reads a STEP file as a model; [`crate::step_cache::load`] calls it only when no converted
/// blob is found.
pub(crate) fn load(path: &Path) -> Result<ModelData, String> {
    let bytes =
        engine_host::files::read(path).map_err(|e| format!("cannot load STEP {}: {e}", path.display()))?;
    let cad = engine_step::read(&bytes, &settings(path)?)
        .map_err(|e| format!("cannot load STEP {}: {e} ({})", path.display(), e.code()))?;
    if cad.parts.is_empty() {
        let why = cad.failed.first().map_or_else(
            || "no solids".to_string(),
            |f| format!("{}: {}", f.path, f.reason),
        );
        return Err(format!(
            "cannot load STEP {}: no part could be read ({} failed; first {why})",
            path.display(),
            cad.failed.len()
        ));
    }
    let root = root(path)?;
    let mut model = ModelData::default();
    let mut materials: BTreeMap<String, usize> = BTreeMap::new();
    let mut nodes: BTreeMap<String, usize> = BTreeMap::new();
    for p in cad.parts {
        let frame = frame_matrix(&p.frame);
        let transform = root * frame;
        let name = material_name(&p.name);
        let material = *materials.entry(name.to_string()).or_insert_with(|| {
            let c = p.colour.unwrap_or([0.8, 0.8, 0.8]);
            model.materials.push(MaterialData {
                base_color: [c[0], c[1], c[2], 1.0],
                roughness: 0.8,
                name: name.to_string(),
                ..MaterialData::default()
            });
            model.materials.len() - 1
        });
        let node = node_for(&mut model.rig, &mut nodes, &p.path, transform);
        // Every mesh has one texture coordinate per vertex (the renderer reads them); a STEP
        // part has none of its own until grain coordinates are made for it.
        let uvs = vec![[0.0; 2]; p.positions.len()];
        model.parts.push(Part {
            mesh: MeshData {
                positions: p.positions.iter().map(|v| v.map(|c| c * MM)).collect(),
                uvs,
                normals: p.normals,
                indices: p.indices,
                ..MeshData::default()
            },
            material,
            transform,
            node: Some(node),
            skin: None,
        });
    }
    let failed = cad.failed.len();
    for f in cad.failed.iter().take(NOTES_LIMIT.saturating_sub(1)) {
        model
            .notes
            .push(format!("part {} not read: {} ({})", f.path, f.reason, f.code));
    }
    if failed >= NOTES_LIMIT {
        model
            .notes
            .push(format!("{} more parts not read", failed - (NOTES_LIMIT - 1)));
    }
    Ok(model)
}

/// The material name of a part: its name before the first `.`.
pub fn material_name(part: &str) -> &str {
    part.split('.').next().unwrap_or(part)
}

/// A part's frame (rows of a 3x4 matrix, millimetres) as a matrix in metres.
fn frame_matrix(m: &[[f64; 4]; 3]) -> Mat4 {
    let c = |j: usize| Vec3::new(m[0][j] as f32, m[1][j] as f32, m[2][j] as f32);
    let mut out = Mat4::from_mat3(Mat3::from_cols(c(0), c(1), c(2)));
    out.w_axis = (c(3) * MM).extend(1.0);
    out
}

/// The node of `path` (made with its parents when new), resting at `transform`; parents rest
/// at the model's origin.
fn node_for(rig: &mut Rig, nodes: &mut BTreeMap<String, usize>, path: &str, transform: Mat4) -> usize {
    let mut parent = None;
    let mut prefix = String::new();
    let levels: Vec<&str> = path.split('/').collect();
    for (i, level) in levels.iter().enumerate() {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(level);
        let last = i + 1 == levels.len();
        let index = match nodes.get(&prefix) {
            Some(&n) if !last => n,
            _ => {
                let pose = if last { transform } else { Mat4::IDENTITY };
                let (scale, rotation, translation) = pose.to_scale_rotation_translation();
                let rotation = if rotation.is_finite() {
                    rotation
                } else {
                    Quat::IDENTITY
                };
                rig.nodes.push(RigNode {
                    // A stage is reached by its own name; a part by its whole path, since a
                    // part's name may repeat in another stage.
                    name: if last { prefix.clone() } else { level.to_string() },
                    parent,
                    translation: translation.to_array(),
                    rotation: rotation.to_array(),
                    scale: scale.to_array(),
                });
                let n = rig.nodes.len() - 1;
                if !last {
                    nodes.insert(prefix.clone(), n);
                }
                n
            }
        };
        parent = Some(index);
    }
    parent.unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use crate::load_model;
    use glam::Vec3;
    use std::path::{Path, PathBuf};

    fn dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine-step/tests/fixtures")
    }

    fn bounds(m: &crate::ModelData) -> (Vec3, Vec3) {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for part in &m.parts {
            for p in &part.mesh.positions {
                let v = part.transform.transform_point3(Vec3::from(*p));
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        (lo, hi)
    }

    #[test]
    fn a_step_file_loads_in_metres_with_y_up() {
        let m = load_model("shed.step", &dir()).unwrap();
        assert_eq!(m.parts.len(), 12);
        assert!(m.notes.is_empty(), "{:?}", m.notes);
        // Five materials by name, coloured from their parts.
        assert_eq!(m.materials.len(), 5);
        assert_eq!(
            m.materials[m.parts[2].material].base_color,
            [0.55, 0.38, 0.2, 1.0]
        );
        let (lo, hi) = bounds(&m);
        // The shed stands on the ground, about 0.17 m tall.
        assert!(lo.y.abs() < 1e-4, "{lo}");
        assert!((0.12..0.2).contains(&hi.y), "{hi}");
        // The vase stands 20 mm in front of the middle (CAD -Y): engine +Z.
        let vase = m.parts[11].transform.w_axis;
        assert!((vase.z - 0.02).abs() < 1e-6 && vase.y.abs() < 1e-6, "{vase}");
        // One normal and one texture coordinate per position: the renderer reads both.
        for p in &m.parts {
            assert_eq!(p.mesh.normals.len(), p.mesh.positions.len());
            assert_eq!(p.mesh.uvs.len(), p.mesh.positions.len());
        }
    }

    #[test]
    fn a_stage_and_a_part_are_pieces() {
        let roof = load_model("shed.step#4_roof", &dir()).unwrap();
        assert_eq!(roof.parts.len(), 2);
        let one = load_model("shed.step#4_roof/felt_blue.002", &dir()).unwrap();
        assert_eq!(one.parts.len(), 1);
        // The roof keeps its place: it sits on top of the whole shed.
        let (_, whole) = bounds(&load_model("shed.step", &dir()).unwrap());
        let (lo, hi) = bounds(&roof);
        assert!(lo.y > 0.06 && (hi.y - whole.y).abs() < 1e-4, "{lo} {hi} {whole}");
    }

    /// `stage.material` is one draw; a part name used in two stages is reached by its path
    /// (decision 0794).
    #[test]
    fn a_stage_material_is_one_part_and_repeated_names_go_by_path() {
        let whole = load_model("stages.step", &dir()).unwrap();
        let felt = load_model("stages.step#2_roof.felt_blue", &dir()).unwrap();
        assert_eq!(felt.parts.len(), 1, "one draw");
        let both: usize = whole
            .parts
            .iter()
            .filter(|p| {
                whole.materials[p.material].base_color == felt.materials[felt.parts[0].material].base_color
            })
            .map(|p| p.mesh.indices.len())
            .sum();
        assert_eq!(felt.parts[0].mesh.indices.len(), both, "both felt sheets");
        let m = &felt.parts[0].mesh;
        assert_eq!(m.uvs.len(), m.positions.len());
        assert_eq!(m.normals.len(), m.positions.len());
        // The sheets stay where they were: 14 to 17 mm up, 64 mm wide.
        let (lo, hi) = bounds(&felt);
        assert!(
            (lo.y - 0.014).abs() < 1e-5 && (hi.y - 0.017).abs() < 1e-5,
            "{lo} {hi}"
        );
        assert!((hi.x - lo.x - 0.064).abs() < 1e-5, "{lo} {hi}");
        // `wood_oak.001` is in both stages: each path reaches its own, the 60 mm plank and
        // the 64 mm ridge (a part piece sits at its own frame's origin, as a glTF node does).
        let width = |a: &str| {
            let (lo, hi) = bounds(&load_model(a, &dir()).unwrap());
            hi.x - lo.x
        };
        assert!((width("stages.step#1_base/wood_oak.001") - 0.060).abs() < 1e-5);
        assert!((width("stages.step#2_roof/wood_oak.001") - 0.064).abs() < 1e-5);
        let e = load_model("stages.step#2_roof.iron_dark", &dir()).err().unwrap();
        assert!(e.contains("no part of material `iron_dark`"), "{e}");
    }

    #[test]
    fn a_broken_file_is_an_error() {
        let tmp = engine_host::temp_dir("step-file-test").unwrap();
        let path = tmp.path().join("cut.step");
        let whole = std::fs::read(dir().join("shed.step")).unwrap();
        std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();
        let e = load_model("cut.step", tmp.path()).err().unwrap();
        assert!(e.contains("step.syntax"), "{e}");
    }
}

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
//! `wood_oak`), coloured by the first part of that name. Texture coordinates run along each
//! part's grain; with `wear` in the import settings, vertex colours hold the baked wear as
//! data for game shaders (decision 0797). A part that is not read is skipped
//! and named in a note with the reason; the others load.
//!
//! Ownership: [`load`] reads the file's bytes through the game file layer, hands them to
//! `engine_step::read` by reference and turns its owned parts into the model's owned meshes.

use crate::import_settings::{self, Levels, UpAxis};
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
    if s.levels.unwrap_or(Levels::Surface) == Levels::Surface {
        out.levels = LEVELS
            .iter()
            .map(|&(share, angle)| engine_step::Level {
                chord_mm: out.chord_mm,
                chord_share: share,
                angle_rad: (out.angle_rad * angle).min(MAX_LEVEL_ANGLE),
            })
            .collect();
    }
    Ok(out)
}

/// The coarser levels from the surfaces (decision 0798): the chord as a share of each solid's
/// size, and the curve angle as a factor of the finest level's. The renderer draws level 1
/// below a fifth of the view's height and level 2 below about a twentieth; a solid that
/// spans 216 and 65 pixels there (on a 1080-line view) has about half a pixel of error at
/// these shares.
const LEVELS: [(f64, f64); 2] = [(1.0 / 150.0, 1.5), (1.0 / 40.0, 3.0)];

/// The largest curve angle a level is meshed at, radians (about 70 degrees): a coarser round
/// part would turn into a flat plate.
const MAX_LEVEL_ANGLE: f64 = 1.2;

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
    let sidecar = import_settings::load_for(path)?;
    // One repeat of a texture covers this many millimetres of the file's real size.
    let grain_mm = sidecar.grain_metres.unwrap_or(1.0) / MM;
    let wear = sidecar.wear.as_ref().map(|w| {
        let back = root.inverse();
        let up = match sidecar.up_axis.unwrap_or(UpAxis::Z) {
            UpAxis::Z => [0.0, 0.0, 1.0],
            UpAxis::Y => [0.0, 1.0, 0.0],
        };
        // Lengths given in the model as loaded are lengths in the file times `scale`.
        let scale = f64::from(sidecar.scale.unwrap_or(1.0)) * f64::from(MM);
        let settings = engine_step::wear::WearSettings {
            sources: w
                .sources
                .iter()
                .map(|s| engine_step::wear::Source {
                    at_mm: (back.transform_point3(Vec3::from(s.at)) / MM)
                        .to_array()
                        .map(f64::from),
                    reach_mm: f64::from(s.reach) / scale,
                })
                .collect(),
            up,
            ground_reach_mm: w.ground.map_or(0.0, |g| f64::from(g) / scale),
        };
        engine_step::wear::wear(&cad.parts, &settings)
    });
    let mut wear = wear.map(Vec::into_iter);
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
                vertex_data: wear.is_some(),
                ..MaterialData::default()
            });
            model.materials.len() - 1
        });
        let node = node_for(&mut model.rig, &mut nodes, &p.path, transform);
        // Grain coordinates (decision 0797): V along the frame's Z, offset by the part's path.
        let uvs = engine_step::grain::grain_uvs(&p, grain_mm);
        let mut colours = wear
            .as_mut()
            .and_then(Iterator::next)
            .unwrap_or_default()
            .into_iter();
        let colors = colours.next().unwrap_or_default();
        // Each level has its own vertices, grain and wear, like the finest.
        let levels = p
            .levels
            .into_iter()
            .map(|l| MeshData {
                uvs: engine_step::grain::grain_uvs_of(&p.path, &l.positions, &l.normals, grain_mm),
                positions: l.positions.iter().map(|v| v.map(|c| c * MM)).collect(),
                colors: colours.next().unwrap_or_default(),
                normals: l.normals,
                indices: l.indices,
                ..MeshData::default()
            })
            .collect();
        model.parts.push(Part {
            mesh: MeshData {
                positions: p.positions.iter().map(|v| v.map(|c| c * MM)).collect(),
                uvs,
                colors,
                normals: p.normals,
                indices: p.indices,
                levels,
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

    fn part<'a>(m: &'a crate::ModelData, rig_name: &str) -> &'a crate::Part {
        m.parts
            .iter()
            .find(|p| p.node.is_some_and(|n| m.rig.nodes[n].name == rig_name))
            .unwrap()
    }

    /// `wear.step` with an import sidecar of `json` beside it, in its own folder.
    fn with_sidecar(json: &str) -> (engine_host::TempDir, crate::ModelData) {
        let tmp = engine_host::temp_dir("step-wear-test").unwrap();
        std::fs::copy(dir().join("wear.step"), tmp.path().join("wear.step")).unwrap();
        std::fs::write(tmp.path().join("wear.step.import.json"), json).unwrap();
        let m = load_model("wear.step", tmp.path()).unwrap();
        (tmp, m)
    }

    /// AST-21: V runs along a plank's grain within a degree, and two equal planks get their
    /// own offsets, the same on a second import.
    #[test]
    fn grain_runs_along_the_plank_and_each_plank_has_its_own_offset() {
        let m = load_model("wear.step", &dir()).unwrap();
        let plank = part(&m, "1_parts/wood_oak.001");
        // The long side in the model, from the plank's placed corners.
        let placed: Vec<Vec3> = plank
            .mesh
            .positions
            .iter()
            .map(|p| plank.transform.transform_point3(Vec3::from(*p)))
            .collect();
        let (lo, hi) = placed
            .iter()
            .fold((Vec3::MAX, Vec3::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        let size = hi - lo;
        let long = Vec3::from(
            size.abs()
                .to_array()
                .map(|v| if v == size.abs().max_element() { 1.0 } else { 0.0 }),
        );
        let mut sides = 0;
        for t in plank.mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| i as usize);
            let (pa, pb, pc) = (placed[a], placed[b], placed[c]);
            let n = (pb - pa).cross(pc - pa).normalize();
            if n.dot(long).abs() > 0.5 {
                continue; // an end of the plank
            }
            // The direction in which V grows inside the triangle.
            let (va, vb, vc) = (plank.mesh.uvs[a][1], plank.mesh.uvs[b][1], plank.mesh.uvs[c][1]);
            let (e1, e2) = (pb - pa, pc - pa);
            let (d1, d2) = (vb - va, vc - va);
            let g = (e2.cross(n) * d1 + n.cross(e1) * d2) / e1.cross(e2).dot(n);
            if g.length() < 1e-6 {
                continue;
            }
            let angle = g.normalize().dot(long).abs().clamp(0.0, 1.0).acos().to_degrees();
            assert!(angle < 1.0, "V turns {angle} degrees off the grain");
            sides += 1;
        }
        assert!(sides >= 8, "{sides} side triangles");
        let other = part(&m, "1_parts/wood_oak.002");
        let offset = |p: &crate::Part| {
            let i = (0..p.mesh.positions.len())
                .find(|&i| p.mesh.positions[i] == plank.mesh.positions[0])
                .unwrap();
            p.mesh.uvs[i]
        };
        assert_eq!(plank.mesh.positions, other.mesh.positions, "equal planks");
        assert_ne!(offset(plank), offset(other));
        let again = load_model("wear.step", &dir()).unwrap();
        assert_eq!(part(&again, "1_parts/wood_oak.002").mesh.uvs, other.mesh.uvs);
        // No wear asked for: no vertex colour.
        assert!(m.parts.iter().all(|p| p.mesh.colors.is_empty()));
        assert!(m.materials.iter().all(|x| !x.vertex_data));
    }

    /// AST-21: red is open air (a box shut in a hollow block is darker than one outside), green
    /// one tone per part, blue a source's reach and the ground's, alpha worn outer edges.
    #[test]
    fn baked_wear_reads_air_tone_sources_and_edges() {
        // The source sits on top of the hollow block: CAD (0, 0, 40) mm is engine (0, 0.04, 0).
        let (_tmp, m) =
            with_sidecar(r#"{"wear": {"sources": [{"at": [0, 0.04, 0], "reach": 0.025}], "ground": 0.01}}"#);
        assert!(m.materials.iter().all(|x| x.vertex_data));
        let mean = |p: &crate::Part, k: usize| {
            p.mesh.colors.iter().map(|c| c[k]).sum::<f32>() / p.mesh.colors.len() as f32
        };
        let inner = part(&m, "1_parts/iron_dark.001");
        let outer = part(&m, "1_parts/iron_dark.002");
        for p in &m.parts {
            assert_eq!(p.mesh.colors.len(), p.mesh.positions.len());
        }
        assert!(mean(inner, 0) < 0.01, "shut in: {}", mean(inner, 0));
        assert!(mean(outer, 0) > 0.4, "outside: {}", mean(outer, 0));
        // Green: one tone per part, equal planks unlike.
        let tone = |p: &crate::Part| p.mesh.colors[0][1];
        let planks = [part(&m, "1_parts/wood_oak.001"), part(&m, "1_parts/wood_oak.002")];
        for p in &planks {
            assert!(p.mesh.colors.iter().all(|c| c[1] == tone(p)));
        }
        assert_ne!(tone(planks[0]), tone(planks[1]));
        // Blue: on the block, above the ground's reach, it is the source's falloff alone.
        let block = part(&m, "1_parts/stone_grey.001");
        let (mut near, mut far) = (0, 0);
        for (p, c) in block.mesh.positions.iter().zip(&block.mesh.colors) {
            let at = block.transform.transform_point3(Vec3::from(*p));
            let want = if at.y > 0.0101 {
                (1.0 - at.distance(Vec3::new(0.0, 0.04, 0.0)) / 0.025).max(0.0)
            } else if at.y < 1e-6 {
                1.0
            } else {
                continue;
            };
            assert!((c[2] - want).abs() < 2e-3, "blue {} at {at}, want {want}", c[2]);
            if want > 0.0 && at.y > 0.0101 {
                near += 1;
            } else if at.y > 0.0101 {
                far += 1;
            }
        }
        assert!(
            near > 0 && far > 0,
            "{near} near the source, {far} beyond its reach"
        );
        // Alpha: the outer box's corners are worn, the shut box's are not (no open air).
        assert!(outer.mesh.colors.iter().any(|c| c[3] > 0.3));
        assert!(inner.mesh.colors.iter().all(|c| c[3] < 0.01));
    }

    /// AST-21: the bake is the same bits on every machine (Linux and Windows CI run this).
    #[test]
    fn the_wear_bake_is_pinned() {
        use sha2::{Digest, Sha256};
        let (_tmp, m) = with_sidecar(
            r#"{"wear": {"sources": [{"at": [0.045, 0.003, 0], "reach": 0.02}], "ground": 0.01}}"#,
        );
        let mut h = Sha256::new();
        for p in &m.parts {
            for c in p.mesh.colors.iter().chain(std::iter::once(&[0.0; 4])) {
                for v in c {
                    h.update(v.to_bits().to_le_bytes());
                }
            }
            for uv in &p.mesh.uvs {
                h.update(uv[0].to_bits().to_le_bytes());
                h.update(uv[1].to_bits().to_le_bytes());
            }
        }
        let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "57bac94e3b7c60a1a3dabf784d9e26029e85790bd2c9f77121b06bdfa70651e9"
        );
    }

    /// AST-22: the levels from the surfaces are closed, coarser, in the same place; a
    /// sidecar's `simplify` leaves them to the renderer; merged parts drop the small ones.
    #[test]
    fn levels_from_the_surfaces_are_closed_and_coarser() {
        let m = load_model("shed.step", &dir()).unwrap();
        let tris = |mesh: &crate::MeshData| mesh.indices.len() / 3;
        let mut fewer = 0;
        for p in &m.parts {
            assert_eq!(p.mesh.levels.len(), 2, "two levels by default");
            let mut last = tris(&p.mesh);
            for l in &p.mesh.levels {
                assert!(tris(l) <= last);
                fewer += usize::from(tris(l) < last);
                last = tris(l);
                assert_eq!(l.normals.len(), l.positions.len());
                assert_eq!(l.uvs.len(), l.positions.len());
                // Closed: every edge used once each way, by position.
                let key = |i: u32| l.positions[i as usize].map(f32::to_bits);
                let mut edges = std::collections::HashMap::new();
                for t in l.indices.as_chunks::<3>().0 {
                    for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                        *edges.entry((key(a), key(b))).or_insert(0i32) += 1;
                        *edges.entry((key(b), key(a))).or_insert(0i32) -= 1;
                    }
                }
                assert!(edges.values().all(|&v| v == 0), "a level is open");
            }
        }
        assert!(fewer >= 10, "levels save triangles ({fewer})");
        let (lo, hi) = bounds(&m);
        let coarse = crate::ModelData {
            parts: m
                .parts
                .iter()
                .map(|p| crate::Part {
                    mesh: p.mesh.levels[1].clone(),
                    material: p.material,
                    transform: p.transform,
                    node: None,
                    skin: None,
                })
                .collect(),
            ..crate::ModelData::default()
        };
        let (clo, chi) = bounds(&coarse);
        assert!((clo - lo).abs().max_element() < 1e-3 && (chi - hi).abs().max_element() < 1e-3);
        // `simplify`: no levels from the loader.
        let tmp = engine_host::temp_dir("step-levels-test").unwrap();
        std::fs::copy(dir().join("shed.step"), tmp.path().join("shed.step")).unwrap();
        std::fs::write(
            tmp.path().join("shed.step.import.json"),
            r#"{"levels": "simplify"}"#,
        )
        .unwrap();
        let plain = load_model("shed.step", tmp.path()).unwrap();
        assert!(plain.parts.iter().all(|p| p.mesh.levels.is_empty()));
        assert_eq!(plain.parts[0].mesh.indices, m.parts[0].mesh.indices);
        // A stage's material merged: one mesh with both levels.
        let all = load_model("shed.step#2_frame.wood_oak", &dir()).unwrap();
        let mesh = &all.parts[0].mesh;
        assert_eq!(mesh.levels.len(), 2);
        assert!(mesh.levels[1].indices.len() < mesh.indices.len());
    }
}

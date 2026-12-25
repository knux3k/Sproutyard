//! The asset bench's numbers (package AST-16, decision 0564): `asset_stats` measures one model
//! the way the renderer will hold it, and `asset_compare` lists what changed between two
//! models under stable codes, with a difference image per shot (`asset_view` draws them).
//!
//! Ownership, for readers from C: each call reads the file once into an owned
//! `engine_assets::model_detail::ModelDetail` (vertex copies included), measures it into a
//! small owned [`Stats`] and drops the detail before answering. Nothing is cached between
//! calls; answers stay under 2 KB by listing at most a few parts, materials and clips, with
//! totals beside them.

use crate::asset_verdict::{self, VerdictRow};
use crate::asset_view::{self, Mode, Shot};
use crate::{Agent, Op, op};
use engine_assets::model_detail::{ModelDetail, model_detail};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Finding codes of `asset_stats`: stable names, one fixture each in `tests/asset_bench.rs`.
pub mod codes {
    /// Triangles wound against their normals (at least 1 in 200, or any in a small mesh).
    pub const NORMALS_FLIPPED: &str = "asset.normals_flipped";
    /// A texture file the model names is not there.
    pub const TEXTURE_MISSING: &str = "asset.texture_missing";
    /// An authored detail level has as many triangles as the level before it, or more.
    pub const LOD_HEAVIER: &str = "asset.lod_heavier";
    /// The model is larger than 100 m or smaller than 1 cm on its longest side.
    pub const SIZE_UNUSUAL: &str = "asset.size_unusual";
    /// The path is not a glTF model.
    pub const NOT_MODEL: &str = "asset.not_model";
}

/// Change codes of `asset_compare`.
pub mod change {
    pub const BOUNDS: &str = "compare.bounds";
    pub const TRIANGLES: &str = "compare.triangles";
    pub const VERTICES: &str = "compare.vertices";
    pub const PARTS: &str = "compare.parts";
    pub const MATERIALS: &str = "compare.materials";
    pub const TEXTURES: &str = "compare.textures";
    pub const VERTEX_COLOURS: &str = "compare.vertex_colours";
    pub const LEVELS: &str = "compare.levels";
    pub const BONES: &str = "compare.bones";
    pub const CLIPS: &str = "compare.clips";
    pub const FINDINGS: &str = "compare.findings";
}

/// Every finding code, for the docs and the table test.
pub const CODES: &[&str] = &[
    codes::NORMALS_FLIPPED,
    codes::TEXTURE_MISSING,
    codes::LOD_HEAVIER,
    codes::SIZE_UNUSUAL,
];

/// Every change code.
pub const CHANGES: &[&str] = &[
    change::BOUNDS,
    change::TRIANGLES,
    change::VERTICES,
    change::PARTS,
    change::MATERIALS,
    change::TEXTURES,
    change::VERTEX_COLOURS,
    change::LEVELS,
    change::BONES,
    change::CLIPS,
    change::FINDINGS,
];

/// Rows of parts, materials and clips listed at most (totals are always given).
const LIST: usize = 5;
/// Longest side above which a model is unusual, in metres.
const LARGEST_M: f32 = 100.0;
/// Longest side below which a model is unusual, in metres.
const SMALLEST_M: f32 = 0.01;
/// Relative size change below which bounds count as equal.
const BOUNDS_EPS: f32 = 1e-4;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "asset_stats",
            "Measure one glTF model as the renderer holds it: triangles and vertices per part and per detail level, materials with texture sizes, bounds in metres, vertex colours, bones and clips, draws, a GPU memory estimate, its verdict, and faults under stable `asset.*` codes. Read-only.",
            false,
            stats_op,
        ),
        op(
            "asset_compare",
            "Compare two glTF models (or two versions of one): statistics side by side, what changed under stable `compare.*` codes, and a difference image per shot (folder `.sproutyard/asset-compare`; `images: false` skips drawing).",
            false,
            compare_op,
        ),
    ]
}

// One listed part.
#[derive(Serialize, JsonSchema, Clone, PartialEq)]
pub struct PartRow {
    pub name: String,
    pub triangles: u32,
    pub vertices: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u32>,
}

// One detail level: 0 is full detail.
#[derive(Serialize, JsonSchema, Clone, PartialEq)]
pub struct LevelRow {
    pub level: u32,
    pub triangles: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub authored: bool,
}

// One listed material: its texture slots as `slot WxH` (`slot missing` for a file that is
// not there).
#[derive(Serialize, JsonSchema, Clone, PartialEq)]
pub struct MaterialRow {
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub textures: Vec<String>,
}

// A box in metres, in the model's own space after its import settings.
#[derive(Serialize, JsonSchema, Clone, Copy, PartialEq, Default)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub size: [f32; 3],
}

impl Bounds {
    fn from(lo: [f32; 3], hi: [f32; 3]) -> Self {
        let r = |v: [f32; 3]| v.map(|x| (x * 1000.0).round() / 1000.0);
        Self {
            min: r(lo),
            max: r(hi),
            size: r([hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]),
        }
    }
    pub fn longest(&self) -> f32 {
        self.size[0].max(self.size[1]).max(self.size[2])
    }
}

// One fault.
#[derive(Serialize, JsonSchema, Clone, PartialEq)]
pub struct Finding {
    pub code: &'static str,
    pub message: String,
}

// What `asset_stats` answers.
#[derive(Serialize, JsonSchema, Clone)]
pub struct Stats {
    pub path: String,
    pub version: String,
    pub bytes: u64,
    pub triangles: u64,
    pub vertices: u64,
    pub parts: usize,
    pub largest: Vec<PartRow>,
    pub levels: Vec<LevelRow>,
    pub materials: usize,
    pub material_list: Vec<MaterialRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    pub vertex_colours: bool,
    pub bones: u32,
    pub clips: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clip_names: Vec<String>,
    pub draws: usize,
    pub memory_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<VerdictRow>,
    pub findings: Vec<Finding>,
    /// Every material and every clip name, for `asset_compare`: the lists above stop at
    /// `LIST` rows, and a change past them must still count.
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) all_materials: Vec<MaterialRow>,
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) all_clips: Vec<String>,
}

/// The model file a project-relative path names, refused when it is not a glTF.
pub(crate) fn model_path(agent: &Agent, rel: &str) -> Result<PathBuf, Errors> {
    let path = agent.resolve(rel)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    if !matches!(ext.as_deref(), Some("glb" | "gltf")) {
        return Err(
            Diagnostic::error(codes::NOT_MODEL, format!("`{rel}` is not a .glb or .gltf model"))
                .fix("`asset_list` with kind model shows the models")
                .into(),
        );
    }
    if !path.is_file() {
        return Err(Diagnostic::error(
            crate::codes::NOT_FOUND,
            format!("no model `{rel}` in the project"),
        )
        .fix("`asset_list` with kind model shows the models")
        .into());
    }
    Ok(path)
}

/// Triangle totals per level the renderer makes from the full-detail parts (meshoptimizer,
/// `LevelOfDetail`): a part too small to reduce keeps its full count at every level.
fn engine_levels(d: &ModelDetail) -> Vec<LevelRow> {
    let full: u64 = d.parts.iter().map(|p| u64::from(p.triangles)).sum();
    let mut levels = vec![LevelRow {
        level: 0,
        triangles: full,
        authored: false,
    }];
    let reduced: Vec<Vec<u64>> = d
        .parts
        .iter()
        .map(|p| {
            engine_render::cull::reduced_levels(&p.indices, &p.positions)
                .iter()
                .map(|l| (l.len() / 3) as u64)
                .collect()
        })
        .collect();
    let deepest = reduced.iter().map(Vec::len).max().unwrap_or(0);
    for level in 0..deepest {
        let triangles = d
            .parts
            .iter()
            .zip(&reduced)
            .map(|(p, r)| {
                r.get(level)
                    .or(r.last())
                    .copied()
                    .unwrap_or(u64::from(p.triangles))
            })
            .sum();
        levels.push(LevelRow {
            level: level as u32 + 1,
            triangles,
            authored: false,
        });
    }
    levels
}

/// Measures the model at `path` (`rel` as the project names it).
pub(crate) fn measure(agent: &Agent, rel: &str, path: &Path) -> Result<Stats, Errors> {
    let d = model_detail(path).map_err(|m| Errors::from(Diagnostic::error(codes::NOT_MODEL, m).file(rel)))?;
    let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
    let sha = asset_verdict::file_sha256(path).unwrap_or_default();
    let bounds = engine_assets::load_bounds(rel, agent.root())
        .ok()
        .map(|(lo, hi)| Bounds::from(lo.to_array(), hi.to_array()));
    let mut findings = Vec::new();

    let authored: BTreeSet<u32> = d.parts.iter().filter_map(|p| p.level).collect();
    let levels = if authored.is_empty() {
        engine_levels(&d)
    } else {
        let rows: Vec<LevelRow> = authored
            .iter()
            .map(|&level| LevelRow {
                level,
                triangles: d
                    .parts
                    .iter()
                    .filter(|p| p.level.is_none_or(|l| l == level))
                    .map(|p| u64::from(p.triangles))
                    .sum(),
                authored: true,
            })
            .collect();
        for pair in rows.windows(2) {
            if pair[1].triangles >= pair[0].triangles {
                findings.push(Finding {
                    code: codes::LOD_HEAVIER,
                    message: format!(
                        "level {} has {} triangles, level {} has {}",
                        pair[1].level, pair[1].triangles, pair[0].level, pair[0].triangles
                    ),
                });
            }
        }
        rows
    };

    let triangles: u64 = d.parts.iter().map(|p| u64::from(p.triangles)).sum();
    let vertices: u64 = d.parts.iter().map(|p| u64::from(p.vertices)).sum();
    let flipped: u64 = d.parts.iter().map(|p| u64::from(p.flipped)).sum();
    if flipped > 0 && flipped * 200 >= triangles {
        let worst = d
            .parts
            .iter()
            .max_by_key(|p| p.flipped)
            .map_or(String::new(), |p| p.name.clone());
        findings.push(Finding {
            code: codes::NORMALS_FLIPPED,
            message: format!(
                "{flipped} of {triangles} triangles face against their normals (most in `{worst}`)"
            ),
        });
    }
    let missing: Vec<&str> = d
        .images
        .iter()
        .filter(|i| i.missing)
        .map(|i| i.name.as_str())
        .collect();
    if !missing.is_empty() {
        findings.push(Finding {
            code: codes::TEXTURE_MISSING,
            message: format!(
                "{} texture file(s) not found: {}",
                missing.len(),
                missing.join(", ")
            ),
        });
    }
    if let Some(b) = bounds
        && (b.longest() > LARGEST_M || b.longest() < SMALLEST_M)
    {
        findings.push(Finding {
            code: codes::SIZE_UNUSUAL,
            message: format!(
                "longest side is {} m; check the export units or its import scale",
                b.longest()
            ),
        });
    }

    let mut largest: Vec<PartRow> = d
        .parts
        .iter()
        .map(|p| PartRow {
            name: p.name.clone(),
            triangles: p.triangles,
            vertices: p.vertices,
            level: p.level,
        })
        .collect();
    largest.sort_by(|a, b| b.triangles.cmp(&a.triangles).then_with(|| a.name.cmp(&b.name)));
    largest.truncate(LIST);

    let all_materials: Vec<MaterialRow> = d
        .materials
        .iter()
        .map(|m| MaterialRow {
            name: m.name.clone(),
            textures: m
                .textures
                .iter()
                .map(|&(slot, image)| match d.images.get(image) {
                    Some(i) if i.missing => format!("{slot} missing"),
                    Some(i) => match i.size {
                        Some((w, h)) => format!("{slot} {w}x{h}"),
                        None => format!("{slot} ?"),
                    },
                    None => format!("{slot} ?"),
                })
                .collect(),
        })
        .collect();
    // The shown rows are copies of the first few (at most `LIST` small rows).
    let material_list = all_materials.iter().take(LIST).cloned().collect();

    // GPU bytes as the renderer would upload them.
    let level_indices: u64 = levels
        .iter()
        .skip(1)
        .filter(|l| !l.authored)
        .map(|l| l.triangles * 3)
        .sum();
    let buffers = vertices * engine_render::cull::MODEL_VERTEX_BYTES + (triangles * 3 + level_indices) * 4;
    let textures: u64 = d
        .images
        .iter()
        .filter_map(|i| i.size)
        .map(|(w, h)| u64::from(w) * u64::from(h) * 4 * 4 / 3)
        .sum();

    Ok(Stats {
        path: rel.to_string(),
        version: sha.chars().take(16).collect(),
        bytes,
        triangles,
        vertices,
        parts: d.parts.len(),
        largest,
        levels,
        materials: d.materials.len(),
        material_list,
        bounds,
        vertex_colours: d.parts.iter().any(|p| p.colours),
        bones: d.joints,
        clips: d.clips.len(),
        clip_names: d.clips.iter().take(LIST).cloned().collect(),
        draws: d.parts.iter().filter(|p| p.triangles > 0).count(),
        memory_bytes: buffers + textures,
        verdict: asset_verdict::current(path),
        findings,
        all_materials,
        all_clips: d.clips,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatsInput {
    pub path: String,
}

fn stats_op(agent: &mut Agent, input: StatsInput) -> Result<Stats, Errors> {
    let path = model_path(agent, &input.path)?;
    measure(agent, &input.path, &path)
}

// ------------------------------------------------------------------------------ compare

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareInput {
    /// Older model.
    pub a: String,
    pub b: String,
    /// Difference images (default true).
    pub images: Option<bool>,
    #[serde(default)]
    pub mode: Mode,
    /// Per shot (default 320x320).
    pub size: Option<String>,
}

// One change between the two.
#[derive(Serialize, JsonSchema, Clone, PartialEq)]
pub struct Change {
    pub code: &'static str,
    pub a: String,
    pub b: String,
}

// Numbers of one side.
#[derive(Serialize, JsonSchema, Clone, PartialEq)]
pub struct Side {
    pub path: String,
    pub version: String,
    pub triangles: u64,
    pub vertices: u64,
    pub parts: usize,
    pub materials: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 3]>,
    pub memory_bytes: u64,
}

// The difference image of one shot.
#[derive(Serialize, JsonSchema, Clone)]
pub struct ShotDiff {
    pub shot: Shot,
    pub path: String,
    pub changed: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct CompareOutput {
    pub a: Side,
    pub b: Side,
    pub same: bool,
    pub changes: Vec<Change>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shots: Vec<ShotDiff>,
}

fn side(s: &Stats) -> Side {
    Side {
        path: s.path.clone(),
        version: s.version.clone(),
        triangles: s.triangles,
        vertices: s.vertices,
        parts: s.parts,
        materials: s.materials,
        size: s.bounds.map(|b| b.size),
        memory_bytes: s.memory_bytes,
    }
}

fn fmt_bounds(b: Option<Bounds>) -> String {
    b.map_or("none".into(), |b| format!("{:?}..{:?}", b.min, b.max))
}

fn bounds_differ(a: Option<Bounds>, b: Option<Bounds>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            let scale = a.longest().max(b.longest()).max(1e-6);
            a.min
                .iter()
                .chain(&a.max)
                .zip(b.min.iter().chain(&b.max))
                .any(|(x, y)| (x - y).abs() > BOUNDS_EPS * scale.max(1.0))
        }
        (None, None) => false,
        _ => true,
    }
}

/// What changed from `a` to `b`, in [`CHANGES`] order.
pub(crate) fn changes(a: &Stats, b: &Stats) -> Vec<Change> {
    let mut out = Vec::new();
    // Bounds are compared with a tolerance, the rest as text.
    if bounds_differ(a.bounds, b.bounds) {
        out.push(Change {
            code: change::BOUNDS,
            a: fmt_bounds(a.bounds),
            b: fmt_bounds(b.bounds),
        });
    }
    let mut push = |code, x: String, y: String| {
        if x != y {
            out.push(Change { code, a: x, b: y });
        }
    };
    push(
        change::TRIANGLES,
        a.triangles.to_string(),
        b.triangles.to_string(),
    );
    push(change::VERTICES, a.vertices.to_string(), b.vertices.to_string());
    push(change::PARTS, a.parts.to_string(), b.parts.to_string());
    let names = |s: &Stats| {
        let mut v: Vec<&str> = s.all_materials.iter().map(|m| m.name.as_str()).collect();
        v.sort_unstable();
        format!("{} [{}]", s.materials, v.join(", "))
    };
    push(change::MATERIALS, names(a), names(b));
    let textures = |s: &Stats| {
        let mut v: Vec<String> = s
            .all_materials
            .iter()
            .flat_map(|m| m.textures.iter().cloned())
            .collect();
        v.sort_unstable();
        v.join(", ")
    };
    push(change::TEXTURES, textures(a), textures(b));
    push(
        change::VERTEX_COLOURS,
        a.vertex_colours.to_string(),
        b.vertex_colours.to_string(),
    );
    let levels = |s: &Stats| {
        // Level 0 of made levels is the triangle count, compared above.
        s.levels
            .iter()
            .filter(|l| l.authored || l.level > 0)
            .map(|l| format!("{}{}", l.triangles, if l.authored { "a" } else { "" }))
            .collect::<Vec<_>>()
            .join("/")
    };
    push(change::LEVELS, levels(a), levels(b));
    push(change::BONES, a.bones.to_string(), b.bones.to_string());
    push(change::CLIPS, a.all_clips.join(", "), b.all_clips.join(", "));
    let found = |s: &Stats| {
        let mut v: Vec<&str> = s.findings.iter().map(|f| f.code).collect();
        v.sort_unstable();
        v.join(", ")
    };
    push(change::FINDINGS, found(a), found(b));
    out
}

fn compare_op(agent: &mut Agent, input: CompareInput) -> Result<CompareOutput, Errors> {
    let pa = model_path(agent, &input.a)?;
    let pb = model_path(agent, &input.b)?;
    let sa = measure(agent, &input.a, &pa)?;
    let sb = measure(agent, &input.b, &pb)?;
    let list = changes(&sa, &sb);
    let mut shots = Vec::new();
    if input.images.unwrap_or(true) {
        let size = asset_view::parse_tile(input.size.as_deref().unwrap_or("320x320"))?;
        shots = asset_view::compare_shots(
            agent,
            (&input.a, &input.b),
            (sa.bounds, sb.bounds),
            input.mode,
            size,
        )?;
    }
    let same = list.is_empty() && shots.iter().all(|s| s.changed == 0.0);
    Ok(CompareOutput {
        a: side(&sa),
        b: side(&sb),
        same,
        changes: list,
        shots,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(materials: &[&str], clips: &[&str]) -> Stats {
        let rows: Vec<MaterialRow> = materials
            .iter()
            .map(|m| MaterialRow {
                name: m.to_string(),
                textures: Vec::new(),
            })
            .collect();
        let clips: Vec<String> = clips.iter().map(|c| c.to_string()).collect();
        Stats {
            path: String::new(),
            version: String::new(),
            bytes: 0,
            triangles: 0,
            vertices: 0,
            parts: 0,
            largest: Vec::new(),
            levels: Vec::new(),
            materials: rows.len(),
            material_list: rows.iter().take(LIST).cloned().collect(),
            bounds: None,
            vertex_colours: false,
            bones: 0,
            clips: clips.len(),
            clip_names: clips.iter().take(LIST).cloned().collect(),
            draws: 0,
            memory_bytes: 0,
            verdict: None,
            findings: Vec::new(),
            all_materials: rows,
            all_clips: clips,
        }
    }

    #[test]
    fn a_change_past_the_listed_rows_still_counts() {
        let six = ["a", "b", "c", "d", "e", "f"];
        let changed = ["a", "b", "c", "d", "e", "g"];
        let codes = |a: &Stats, b: &Stats| changes(a, b).iter().map(|c| c.code).collect::<Vec<_>>();
        assert_eq!(
            codes(&stats(&six, &[]), &stats(&changed, &[])),
            [change::MATERIALS]
        );
        assert_eq!(codes(&stats(&[], &six), &stats(&[], &changed)), [change::CLIPS]);
        assert!(changes(&stats(&six, &six), &stats(&six, &six)).is_empty());
    }
}

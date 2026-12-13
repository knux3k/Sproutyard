//! Orientation (AI-3, decision 0658): know a project in four small calls.
//!
//! `project_overview` (the folder), `scene_summary` (one scene in counts), `scene_find`
//! (entities by name, component, script or region) and `observe_describe` (what a camera
//! shows). Each answer is bounded by default (under 2 KB) and the same on every run: lists
//! are sorted and cut at a stated length, and the cut is reported as a count, never silently.
//!
//! Ownership: every function reads a scene snapshot (`Scene`, owned by the `Sim` the target
//! loaded) or the project folder and returns plain owned structs; nothing here keeps a
//! reference past the call (in C terms: no pointers escape the function).

use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use engine_core::scene::{Scene, SceneEntity};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "project_overview",
            "The project in one answer: scenes with entity counts, scripts, assets by kind and size, \
             input actions, tests, settings and open problems. Read-only; call it first.",
            false,
            overview,
        ),
        op(
            "scene_summary",
            "One scene in counts: entities by set of components, named entities, cameras, lights, \
             position bounds, scripts in use and resources. Bounded; use scene_find for details.",
            false,
            summary,
        ),
        op(
            "scene_find",
            "Find entities by `name` pattern (`*` matches any text, case ignored), `component`, \
             `script` path or `region` box; one line each, paged. Needs at least one filter.",
            false,
            find,
        ),
        #[cfg(feature = "editor")]
        op(
            "observe_describe",
            "What a camera shows now: visible entities with screen rectangle, distance and share \
             hidden by others, screen texts, and what lies just outside. Numbers, no picture.",
            false,
            describe::describe,
        ),
    ]
}

/// Rounds to `places` decimals so output is short and stable.
fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

/// Cuts a list at `max` and returns how many were left out.
fn cut<T>(mut v: Vec<T>, max: usize) -> (Vec<T>, usize) {
    let more = v.len().saturating_sub(max);
    v.truncate(max);
    (v, more)
}

fn skip_zero(n: &usize) -> bool {
    *n == 0
}

// ---------------------------------------------------------------- project_overview

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct OverviewInput {}

#[derive(Serialize, JsonSchema)]
pub struct SceneLine {
    pub path: String,
    pub entities: usize,
}

/// A count and the bytes it takes.
#[derive(Serialize, JsonSchema, Default, Clone, Copy)]
pub struct Kind {
    pub count: usize,
    pub bytes: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct Overview {
    pub name: String,
    pub scenes: Vec<SceneLine>,
    #[serde(skip_serializing_if = "skip_zero")]
    pub more_scenes: usize,
    pub scripts: Vec<String>,
    #[serde(skip_serializing_if = "skip_zero")]
    pub more_scripts: usize,
    /// By kind: models, images, audio, shaders.
    pub assets: BTreeMap<String, Kind>,
    pub input_actions: Vec<String>,
    pub tests: usize,
    /// First test files (`*.test.json`).
    pub test_files: Vec<String>,
    /// Scalar entries of `marionette.json` besides format, version and name.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub settings: Map<String, Value>,
    /// `path: code` for each file that fails validation, and scripts a scene names that are missing.
    pub problems: Vec<String>,
    #[serde(skip_serializing_if = "skip_zero")]
    pub more_problems: usize,
    /// The folder had more files than were looked at.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

const WALK_LIMIT: usize = 50_000;
const LIST: usize = 6;

/// Files under `root` as (path relative to root with `/`, bytes), sorted. Hidden folders,
/// `target` and `node_modules` are skipped; stops after `WALK_LIMIT` files.
fn walk(root: &Path) -> (Vec<(String, u64)>, bool) {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut truncated = false;
    'outer: while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                if !name.starts_with('.') && name != "target" && name != "node_modules" {
                    stack.push(e.path());
                }
            } else if kind.is_file() {
                if out.len() >= WALK_LIMIT {
                    truncated = true;
                    break 'outer;
                }
                let rel = e
                    .path()
                    .strip_prefix(root)
                    .unwrap_or(&e.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, e.metadata().map_or(0, |m| m.len())));
            }
        }
    }
    out.sort();
    (out, truncated)
}

fn asset_kind(path: &str) -> Option<&'static str> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "glb" | "gltf" => Some("models"),
        "png" | "jpg" | "jpeg" | "hdr" => Some("images"),
        "wav" | "ogg" | "mp3" | "flac" => Some("audio"),
        "wgsl" => Some("shaders"),
        _ => None,
    }
}

fn overview(agent: &mut Agent, _: OverviewInput) -> Result<Overview, Errors> {
    let root = agent.root().to_path_buf();
    let (files, truncated) = walk(&root);
    let mut scene_files = Vec::new();
    let mut scripts = Vec::new();
    let mut tests = Vec::new();
    let mut actions = Vec::new();
    let mut assets: BTreeMap<String, Kind> = BTreeMap::new();
    for (path, bytes) in &files {
        if path.ends_with(".scene.json") {
            scene_files.push(path.clone());
        } else if path.ends_with(".test.json") {
            tests.push(path.clone());
        } else if path.ends_with(".actions.json") {
            actions.push(path.clone());
        } else if path.ends_with(".ts") && !path.ends_with(".d.ts") {
            scripts.push(path.clone());
        } else if let Some(kind) = asset_kind(path) {
            let k = assets.entry(kind.to_string()).or_default();
            k.count += 1;
            k.bytes += bytes;
        }
    }

    let mut problems = Vec::new();
    let mut scenes = Vec::new();
    for path in &scene_files {
        let entities = std::fs::read_to_string(root.join(path))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let list = entities
            .as_ref()
            .and_then(|v| v["entities"].as_array())
            .map_or(&[][..], Vec::as_slice);
        scenes.push(SceneLine {
            path: path.clone(),
            entities: list.len(),
        });
        // Scripts are relative to the scene file.
        let dir = Path::new(path).parent().unwrap_or(Path::new(""));
        let mut missing = std::collections::BTreeSet::new();
        for e in list {
            if let Some(p) = e["components"]["Script"]["path"].as_str()
                && !root.join(dir).join(p).is_file()
            {
                missing.insert(p.to_string());
            }
        }
        for p in missing {
            problems.push(format!("{path}: missing script {p}"));
        }
    }
    for f in crate::project::validate_all(agent, crate::project::Empty {})?.files {
        if !f.ok
            && let Some(d) = f.diagnostics.0.first()
        {
            problems.push(format!("{}: {}", f.path, d.code));
        }
    }
    if !root.join("marionette.json").is_file() {
        problems.push("no marionette.json: this folder is not a project root".to_string());
    }
    problems.sort();

    let manifest: Value = std::fs::read_to_string(root.join("marionette.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let name = manifest["name"]
        .as_str()
        .map(str::to_string)
        .or_else(|| root.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let settings: Map<String, Value> = manifest
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| {
            !matches!(k.as_str(), "format" | "version" | "name") && !v.is_object() && !v.is_array()
        })
        .take(LIST)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let (scenes, more_scenes) = cut(scenes, LIST);
    let (scripts, more_scripts) = cut(scripts, LIST);
    let (problems, more_problems) = cut(problems, LIST);
    let tests_total = tests.len();
    let (test_files, _) = cut(tests, 4);
    let (input_actions, _) = cut(actions, 4);
    Ok(Overview {
        name,
        scenes,
        more_scenes,
        scripts,
        more_scripts,
        assets,
        input_actions,
        tests: tests_total,
        test_files,
        settings,
        problems,
        more_problems,
        truncated,
    })
}

// ---------------------------------------------------------------- scene_summary

#[derive(Deserialize, JsonSchema)]
pub struct SummaryInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Most lines in each list (default 8, at most 50).
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct Group {
    /// Component names, joined with `+`.
    pub components: String,
    pub count: usize,
    /// Lowest id with this set.
    pub first: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct Named {
    pub id: u64,
    pub name: String,
}

#[derive(Serialize, JsonSchema)]
pub struct CameraLine {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `perspective` or `orthographic`.
    pub kind: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Summary {
    pub tick: u64,
    pub entities: usize,
    pub groups: Vec<Group>,
    #[serde(skip_serializing_if = "skip_zero")]
    pub more_groups: usize,
    /// How many entities have a name, and the first of them.
    pub named_total: usize,
    pub named: Vec<Named>,
    pub cameras: Vec<CameraLine>,
    #[serde(skip_serializing_if = "skip_zero")]
    pub more_cameras: usize,
    /// Counts by light kind (`directional`, `point`, `spot`).
    pub lights: BTreeMap<String, usize>,
    /// Box around the positions of everything placed (`Transform` translation or `Position`):
    /// `[[min x, y, z], [max x, y, z]]`. Positions are as stored (a child's is local).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[[f64; 3]; 2]>,
    /// Script path to the number of entities running it.
    pub scripts: BTreeMap<String, usize>,
    #[serde(skip_serializing_if = "skip_zero")]
    pub more_scripts: usize,
    /// Resource names.
    pub resources: Vec<String>,
}

fn limit_of(limit: Option<usize>) -> usize {
    limit.unwrap_or(8).clamp(1, 50)
}

fn vec3(v: &Value) -> Option<[f64; 3]> {
    Some([v["x"].as_f64()?, v["y"].as_f64()?, v["z"].as_f64()?])
}

/// Where an entity is as stored: `Transform` translation, else `Position`.
fn place(e: &SceneEntity) -> Option<[f64; 3]> {
    e.components
        .get("Transform")
        .and_then(|t| vec3(&t["translation"]))
        .or_else(|| e.components.get("Position").and_then(vec3))
}

fn short_set(e: &SceneEntity) -> String {
    let mut s = e
        .components
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("+");
    if s.len() > 60 {
        s.truncate(s.floor_char_boundary(57));
        s.push_str("...");
    }
    s
}

fn summarize(scene: &Scene, tick: u64, limit: usize) -> Summary {
    let mut sets: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut named = Vec::new();
    let mut named_total = 0;
    let mut cameras = Vec::new();
    let mut lights: BTreeMap<String, usize> = BTreeMap::new();
    let mut scripts: BTreeMap<String, usize> = BTreeMap::new();
    let mut bounds: Option<[[f64; 3]; 2]> = None;
    let mut ordered: Vec<&SceneEntity> = scene.entities.iter().collect();
    ordered.sort_by_key(|e| e.id);
    for e in ordered {
        let s = sets.entry(short_set(e)).or_insert((0, e.id));
        s.0 += 1;
        if let Some(n) = &e.name {
            named_total += 1;
            if named.len() < limit {
                named.push(Named {
                    id: e.id,
                    name: n.clone(),
                });
            }
        }
        if let Some(c) = e.components.get("Camera") {
            let kind = if c["projection"].get("Orthographic").is_some() {
                "orthographic"
            } else {
                "perspective"
            };
            cameras.push(CameraLine {
                id: e.id,
                name: e.name.clone(),
                kind: kind.into(),
            });
        }
        for (comp, kind) in [
            ("DirectionalLight", "directional"),
            ("PointLight", "point"),
            ("SpotLight", "spot"),
        ] {
            if e.components.contains_key(comp) {
                *lights.entry(kind.into()).or_default() += 1;
            }
        }
        if let Some(p) = e.components.get("Script").and_then(|s| s["path"].as_str()) {
            *scripts.entry(p.to_string()).or_default() += 1;
        }
        if let Some(p) = place(e) {
            bounds = Some(match bounds {
                None => [p, p],
                Some([lo, hi]) => [
                    [lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])],
                    [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])],
                ],
            });
        }
    }
    let mut groups: Vec<Group> = sets
        .into_iter()
        .map(|(components, (count, first))| Group {
            components,
            count,
            first,
        })
        .collect();
    // Biggest sets first; ties by name keep the order the same on every run.
    groups.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.components.cmp(&b.components))
    });
    let (groups, more_groups) = cut(groups, limit);
    let (cameras, more_cameras) = cut(cameras, limit.min(4));
    // Keep the most used scripts when there are many.
    let mut by_use: Vec<(String, usize)> = scripts.into_iter().collect();
    by_use.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let (by_use, more_scripts) = cut(by_use, limit);
    let (resources, _) = cut(scene.resources.keys().cloned().collect(), limit.max(10));
    Summary {
        tick,
        entities: scene.entities.len(),
        groups,
        more_groups,
        named_total,
        named,
        cameras,
        more_cameras,
        lights,
        bounds: bounds.map(|[lo, hi]| [lo.map(|v| round(v, 2)), hi.map(|v| round(v, 2))]),
        scripts: by_use.into_iter().collect(),
        more_scripts,
        resources,
    }
}

fn summary(agent: &mut Agent, input: SummaryInput) -> Result<Summary, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        Ok(summarize(&sim.snapshot(), sim.tick(), limit_of(input.limit)))
    })
}

// ---------------------------------------------------------------- scene_find

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Region {
    /// Lowest corner `[x, y, z]`.
    pub min: [f64; 3],
    /// Highest corner `[x, y, z]`.
    pub max: [f64; 3],
}

#[derive(Deserialize, JsonSchema)]
pub struct FindInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Name pattern: `*` matches any text, case is ignored (`door*`, `*_lamp`, `*key*`).
    pub name: Option<String>,
    /// The entity has this component.
    pub component: Option<String>,
    /// The entity runs exactly this script path (as written in the scene).
    pub script: Option<String>,
    /// The entity's position (as stored) lies inside this box.
    pub region: Option<Region>,
    #[serde(default)]
    pub offset: usize,
    /// Page size (default 15, at most 100).
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct FoundLine {
    pub id: u64,
    /// `name, components, position` in one line.
    pub line: String,
}

#[derive(Serialize, JsonSchema)]
pub struct FindOutput {
    pub tick: u64,
    pub total: usize,
    pub items: Vec<FoundLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

/// Whether `text` matches `pattern` where `*` stands for any run of characters; case ignored.
pub(crate) fn glob(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.to_lowercase(), text.to_lowercase());
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return p == t;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !t.starts_with(first) || t.len() < first.len() + last.len() || !t.ends_with(last) {
        return false;
    }
    let mut at = first.len();
    let end = t.len() - last.len();
    for mid in &parts[1..parts.len() - 1] {
        match t[at..end].find(mid) {
            Some(i) => at += i + mid.len(),
            None => return false,
        }
    }
    true
}

fn line_of(e: &SceneEntity) -> String {
    let mut names: Vec<&str> = e.components.keys().map(String::as_str).take(5).collect();
    if e.components.len() > 5 {
        names.push("...");
    }
    let mut line = format!("{} [{}]", e.name.as_deref().unwrap_or("-"), names.join(" "));
    if let Some(p) = place(e) {
        line.push_str(&format!(
            " @ {} {} {}",
            round(p[0], 2),
            round(p[1], 2),
            round(p[2], 2)
        ));
    }
    line
}

fn find(agent: &mut Agent, input: FindInput) -> Result<FindOutput, Errors> {
    if input.name.is_none() && input.component.is_none() && input.script.is_none() && input.region.is_none() {
        return Err(
            Diagnostic::error(codes::BAD_INPUT, "scene_find needs at least one filter")
                .fix("pass `name`, `component`, `script` or `region`; to list everything use observe_tree")
                .into(),
        );
    }
    if let Some(c) = &input.component
        && agent.registry().get(c).is_none()
    {
        return Err(
            Diagnostic::error(codes::NOT_FOUND, format!("unknown component `{c}`"))
                .component(c.clone())
                .fix("list component names with project_schema")
                .into(),
        );
    }
    with_world(agent, &input.target, |_, sim, _| {
        let scene = sim.snapshot();
        let mut hits: Vec<&SceneEntity> = scene
            .entities
            .iter()
            .filter(|e| {
                input
                    .name
                    .as_ref()
                    .is_none_or(|p| e.name.as_deref().is_some_and(|n| glob(p, n)))
                    && input
                        .component
                        .as_ref()
                        .is_none_or(|c| e.components.contains_key(c))
                    && input.script.as_ref().is_none_or(|s| {
                        e.components.get("Script").and_then(|c| c["path"].as_str()) == Some(s.as_str())
                    })
                    && input.region.as_ref().is_none_or(|r| {
                        place(e).is_some_and(|p| (0..3).all(|i| p[i] >= r.min[i] && p[i] <= r.max[i]))
                    })
            })
            .collect();
        hits.sort_by_key(|e| e.id);
        let total = hits.len();
        let limit = input.limit.unwrap_or(15).clamp(1, 100);
        let end = input.offset.saturating_add(limit).min(total);
        let start = input.offset.min(total);
        Ok(FindOutput {
            tick: sim.tick(),
            total,
            items: hits[start..end]
                .iter()
                .map(|e| FoundLine {
                    id: e.id,
                    line: line_of(e),
                })
                .collect(),
            next_offset: (end < total).then_some(end),
        })
    })
}

// ---------------------------------------------------------------- observe_describe

#[cfg(feature = "editor")]
mod describe {
    use super::*;
    use engine_editor::pick::{Pickable, Shape, corners, pickables, ray_box, screen_ray};
    use engine_render::extract::{UiLook, extract};
    use glam::{Vec2, Vec3, Vec4};

    #[derive(Deserialize, JsonSchema)]
    pub struct DescribeInput {
        #[serde(flatten)]
        pub target: WorldTarget,
        /// Camera entity id (default: lowest id).
        pub camera: Option<u64>,
        /// Image size `WIDTHxHEIGHT` of the rectangles (default 1280x720).
        pub size: Option<String>,
        /// Most visible entities listed (default 10, at most 30), nearest first.
        pub limit: Option<usize>,
        // Shows the sound captions (decision 0687) as a player with them on would see them
        // now: drawn into `texts` and listed in the answer's `captions`. Not `///`: the
        // tool listing is held to a ceiling (decision 0725).
        #[serde(default)]
        pub captions: bool,
    }

    #[derive(Serialize, JsonSchema)]
    pub struct Seen {
        pub id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub name: Option<String>,
        /// Screen rectangle `[left, top, right, bottom]` in pixels, cut to the image.
        pub rect: [i32; 4],
        /// Meters from the camera to the middle of its box.
        pub dist: f64,
        /// Share (0 to 1) of its box that others cover; absent when not measurable.
        #[serde(skip_serializing_if = "Option::is_none")]
        pub hidden: Option<f64>,
        /// The entity that covers it most, when something does.
        #[serde(skip_serializing_if = "Option::is_none")]
        pub behind: Option<u64>,
    }

    #[derive(Serialize, JsonSchema)]
    pub struct Outside {
        pub id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub name: Option<String>,
        /// Which way to turn: `left`, `right`, `above`, `below`, or two joined (`above-left`).
        pub side: String,
        pub dist: f64,
    }

    #[derive(Serialize, JsonSchema)]
    pub struct ScreenText {
        pub id: u64,
        pub text: String,
        /// Top-left corner in pixels.
        pub at: [i32; 2],
    }

    #[derive(Serialize, JsonSchema)]
    pub struct Description {
        pub tick: u64,
        pub camera: u64,
        pub size: [u32; 2],
        /// Entities that have a box on screen, including fully covered ones.
        pub in_view: usize,
        pub visible: Vec<Seen>,
        #[serde(skip_serializing_if = "skip_zero")]
        pub more: usize,
        /// Entities within one image size beyond the edge, nearest first.
        pub outside: Vec<Outside>,
        /// Entities with a box that are neither on screen nor within that margin.
        pub far_outside: usize,
        pub texts: Vec<ScreenText>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pub captions: Vec<String>,
    }

    /// Model-space box of a model asset (rest pose), `None` when it cannot be loaded.
    fn model_box(asset: &str, base: &Path) -> Option<(Vec3, Vec3)> {
        let model = engine_assets::load_model(asset, base).ok()?;
        let mut b: Option<(Vec3, Vec3)> = None;
        for part in &model.parts {
            for p in &part.mesh.positions {
                let v = part.transform.transform_point3(Vec3::from_array(*p));
                b = Some(b.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))));
            }
        }
        b
    }

    /// Samples per side inside a rectangle when measuring how much is covered.
    const GRID: usize = 8;
    const MARGIN: f32 = 1.0;

    struct Item {
        id: u64,
        shape: Shape,
        /// Rectangle cut to the image (left, top, right, bottom); `None` when off screen.
        on: Option<[f32; 4]>,
        dist: f32,
        world_rect: Option<(Vec2, Vec2)>,
    }

    pub(super) fn describe(agent: &mut Agent, input: DescribeInput) -> Result<Description, Errors> {
        let (w, h) = crate::observe::parse_size(input.size.as_deref().unwrap_or("1280x720"))?;
        let limit = input.limit.unwrap_or(10).clamp(1, 30);
        with_world(agent, &input.target, |agent, sim, scene| {
            let base = agent
                .resolve(scene)?
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            let captions = if input.captions {
                let tick = sim.tick();
                let opts = engine_core::captions::CaptionOptions {
                    on: true,
                    ..Default::default()
                };
                engine_core::captions::update(&mut sim.world, tick, &opts);
                let labels = engine_core::tokens::TextLabels::of(&sim.world);
                sim.world
                    .get_resource::<engine_core::captions::CaptionBoard>()
                    .map(|b| {
                        b.lines
                            .iter()
                            .map(|l| labels.resolve(&l.template).chars().take(60).collect::<String>())
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let frame = extract(&sim.world);
            let cam = match input.camera {
                Some(id) => frame.cameras.iter().find(|c| c.entity == id),
                None => frame.cameras.first(),
            }
            .ok_or_else(|| -> Errors {
                Diagnostic::error(codes::NO_ENTITY, "the scene has no such camera")
                    .fix("add a Camera entity, or pass the id of one (see scene_summary `cameras`)")
                    .into()
            })?;
            let view = cam.view(w as f32 / h as f32);
            let (wf, hf) = (w as f32, h as f32);
            let mut boxes: BTreeMap<String, Option<(Vec3, Vec3)>> = BTreeMap::new();
            let mut lookup = |asset: &str| {
                *boxes
                    .entry(asset.to_string())
                    .or_insert_with(|| model_box(asset, &base))
            };
            let known: Vec<Option<(Vec3, Vec3)>> = frame.meshes.iter().map(|m| lookup(&m.asset)).collect();
            let items_all = pickables(&frame, &sim.world, &|a| {
                frame
                    .meshes
                    .iter()
                    .zip(&known)
                    .find(|(m, _)| &*m.asset == a)
                    .and_then(|(_, b)| *b)
            });
            let items: Vec<Item> = items_all
                .iter()
                .filter(|p| p.entity != cam.entity)
                .filter_map(|p: &Pickable| {
                    let Shape::Box { world, min, max } = p.shape else {
                        return None;
                    };
                    let rect = rect_of(&p.shape, &view, wf, hf);
                    let on = rect.and_then(|(a, b)| {
                        let r = [a.x.max(0.0), a.y.max(0.0), b.x.min(wf), b.y.min(hf)];
                        (r[0] < r[2] && r[1] < r[3]).then_some(r)
                    });
                    let centre = world.transform_point3((min + max) * 0.5);
                    Some(Item {
                        id: p.entity,
                        shape: p.shape,
                        on,
                        dist: (centre - view.eye).length(),
                        world_rect: rect,
                    })
                })
                .collect();

            let mut seen: Vec<&Item> = items.iter().filter(|i| i.on.is_some()).collect();
            seen.sort_by(|a, b| a.dist.total_cmp(&b.dist).then(a.id.cmp(&b.id)));
            let in_view = seen.len();
            let names: BTreeMap<u64, String> = sim
                .snapshot()
                .entities
                .into_iter()
                .filter_map(|e| e.name.map(|n| (e.id, n)))
                .collect();

            let visible: Vec<Seen> = seen
                .iter()
                .take(limit)
                .filter_map(|item| {
                    let r = item.on?;
                    let (hidden, behind) = covered(item, r, &seen, &view, (wf, hf));
                    Some(Seen {
                        id: item.id,
                        name: names.get(&item.id).cloned(),
                        rect: [r[0], r[1], r[2], r[3]].map(|v| v.round() as i32),
                        dist: round(item.dist as f64, 1),
                        hidden,
                        behind,
                    })
                })
                .collect();

            let mut outside: Vec<Outside> = Vec::new();
            let mut far = 0;
            let mut near_edge: Vec<&Item> = Vec::new();
            for item in items.iter().filter(|i| i.on.is_none()) {
                // `world_rect` is `None` when the whole box is behind the camera.
                let Some((a, b)) = item.world_rect else { continue };
                let c = (a + b) * 0.5;
                if c.x.abs() > wf * (0.5 + MARGIN) + wf * 0.5 || c.y.abs() > hf * (0.5 + MARGIN) + hf * 0.5 {
                    far += 1;
                } else {
                    near_edge.push(item);
                }
            }
            near_edge.sort_by(|a, b| a.dist.total_cmp(&b.dist).then(a.id.cmp(&b.id)));
            for item in near_edge.iter().take(4) {
                let Some((a, b)) = item.world_rect else { continue };
                outside.push(Outside {
                    id: item.id,
                    name: names.get(&item.id).cloned(),
                    side: side_of(a, b, wf, hf),
                    dist: round(item.dist as f64, 1),
                });
            }
            far += near_edge.len().saturating_sub(4);

            let mut texts: Vec<ScreenText> = frame
                .ui
                .iter()
                .filter_map(|u| match &u.look {
                    UiLook::Text { text, .. } => {
                        let (fx, fy) = u.node.anchor.fraction();
                        let mut t: String = text.chars().take(40).collect();
                        if text.chars().count() > 40 {
                            t.push_str("...");
                        }
                        Some(ScreenText {
                            id: u.entity,
                            text: t,
                            at: [
                                (fx * wf + u.node.offset.x).round() as i32,
                                (fy * hf + u.node.offset.y).round() as i32,
                            ],
                        })
                    }
                    _ => None,
                })
                .collect();
            texts.truncate(4);

            Ok(Description {
                tick: sim.tick(),
                camera: cam.entity,
                size: [w, h],
                in_view,
                more: in_view.saturating_sub(visible.len()),
                visible,
                outside,
                far_outside: far,
                texts,
                captions,
            })
        })
    }

    /// Screen rectangle (min, max pixels) of a shape. Edges that cross the camera's near plane
    /// are cut there, so a floor under the camera still gets the rectangle it fills; `None`
    /// when the whole shape is behind the near plane.
    fn rect_of(shape: &Shape, view: &engine_render::View, w: f32, h: f32) -> Option<(Vec2, Vec2)> {
        let m = view.proj * view.view;
        let pts = corners(shape);
        let clip: Vec<Vec4> = pts.iter().map(|p| m * Vec4::new(p.x, p.y, p.z, 1.0)).collect();
        let mut r: Option<(Vec2, Vec2)> = None;
        let mut add = |c: Vec4| {
            let p = Vec2::new((c.x / c.w + 1.0) * 0.5 * w, (1.0 - c.y / c.w) * 0.5 * h);
            r = Some(r.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))));
        };
        let inside = |c: Vec4| c.w > 1e-6 && c.z >= 0.0;
        for c in clip.iter().filter(|c| inside(**c)) {
            add(*c);
        }
        if clip.len() == 8 {
            for i in 0..8usize {
                for bit in [1usize, 2, 4] {
                    let j = i ^ bit;
                    if i < j && inside(clip[i]) != inside(clip[j]) {
                        let (a, b) = if inside(clip[i]) {
                            (clip[i], clip[j])
                        } else {
                            (clip[j], clip[i])
                        };
                        // Where the edge meets the near plane (z = 0).
                        let t = a.z / (a.z - b.z);
                        let c = a + (b - a) * t;
                        if c.w > 1e-6 {
                            add(c);
                        }
                    }
                }
            }
        }
        r
    }

    fn side_of(a: Vec2, b: Vec2, w: f32, h: f32) -> String {
        let mut parts = Vec::new();
        if b.y < 0.0 {
            parts.push("above");
        } else if a.y > h {
            parts.push("below");
        }
        if b.x < 0.0 {
            parts.push("left");
        } else if a.x > w {
            parts.push("right");
        }
        if parts.is_empty() {
            "edge".to_string()
        } else {
            parts.join("-")
        }
    }

    /// Share of `item`'s box that nearer boxes cover, and the entity covering most of it.
    /// Samples a grid inside the rectangle; only samples where the item's own box lies under
    /// the pixel count, so the empty corners of its rectangle do not read as covered.
    fn covered(
        item: &Item,
        r: [f32; 4],
        seen: &[&Item],
        view: &engine_render::View,
        (w, h): (f32, f32),
    ) -> (Option<f64>, Option<u64>) {
        let (mut own, mut hidden) = (0usize, 0usize);
        let mut by: BTreeMap<u64, usize> = BTreeMap::new();
        let Shape::Box { world, min, max } = item.shape else {
            return (None, None);
        };
        for iy in 0..GRID {
            for ix in 0..GRID {
                let x = r[0] + (r[2] - r[0]) * (ix as f32 + 0.5) / GRID as f32;
                let y = r[1] + (r[3] - r[1]) * (iy as f32 + 0.5) / GRID as f32;
                let ray = screen_ray(view, x, y, w, h);
                let Some(mine) = ray_box(&ray, &world, min, max) else {
                    continue;
                };
                own += 1;
                let mut best: Option<(f32, u64)> = None;
                for other in seen {
                    let Some(o) = other.on else { continue };
                    if other.id == item.id || x < o[0] || x > o[2] || y < o[1] || y > o[3] {
                        continue;
                    }
                    let Shape::Box { world, min, max } = other.shape else {
                        continue;
                    };
                    if let Some(d) = ray_box(&ray, &world, min, max)
                        && d < mine - 1e-3
                        && best.is_none_or(|(bd, bid)| d < bd || (d == bd && other.id < bid))
                    {
                        best = Some((d, other.id));
                    }
                }
                if let Some((_, id)) = best {
                    hidden += 1;
                    *by.entry(id).or_default() += 1;
                }
            }
        }
        if own == 0 {
            return (None, None);
        }
        let behind = by
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(id, _)| *id);
        (Some(round(hidden as f64 / own as f64, 2)), behind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matches_stars_and_ignores_case() {
        assert!(glob("door*", "Door_1"));
        assert!(glob("*_lamp", "street_LAMP"));
        assert!(glob("*key*", "red_key_2"));
        assert!(glob("a*b*c", "aXbYc"));
        assert!(glob("exact", "EXACT"));
        assert!(!glob("door*", "a_door"));
        assert!(!glob("a*b*c", "acb"));
        assert!(!glob("ab*ba", "aba"));
    }
}

//! Project operations: init from a template, validate every file, schema, plus single-scene
//! validate / format / headless run.

use crate::{Agent, Op, codes, op, read_text, write_atomic};
use engine_core::{Diagnostic, Errors, Sim, scene};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "project_init",
            "Create a new project from the template: PROTOCOL.md (the owner's rules; read it first), \
             AGENTS.md, marionette.json, a scene, a test, the handoff files (docs/ai, \
             docs/decisions) and the game skills (`.claude/skills`, `.agents/skills`).",
            true,
            init,
        ),
        op(
            "project_validate",
            "Validate every *.<kind>.json of the project (scene, prefab, animgraph, animevents, humanoid, timeline, test), prefab copies and scripts",
            false,
            validate,
        ),
        op(
            "project_ci",
            "Write a game repository's checks: `.github/workflows/sproutyard.yml` (on Linux and Windows, with the engine at `engine_rev` or the game's own binary: project_validate, test_run, fast stability; package on a `v*` tag) and a missing `stability/suite.json`. Rerun to move the pin.",
            true,
            crate::project_ci::project_ci,
        ),
        op(
            "project_schema",
            "Component and resource types: counts per group, then a page of names; `types` for \
             their schemas.",
            false,
            crate::listing::schema_op,
        ),
        op(
            "scene_create",
            "Create a new scene file (empty, or `basic` with camera, light and ground).",
            true,
            create,
        ),
        op(
            "scene_validate",
            "Validate one scene file. Also reports whether it is in canonical form.",
            false,
            validate_one,
        ),
        op(
            "scene_format",
            "Rewrite one scene file in canonical form.",
            true,
            format,
        ),
        op(
            "scene_run",
            "Run a scene `ticks` ticks headless with `seed`; return the state hash. Writes only \
             `record`, and a `bindings` or `settings` file the scene changes.",
            false,
            run,
        ),
    ]
}

pub(crate) const MANIFEST: &str = "marionette.json";
const AGENTS_TEMPLATE: &str = include_str!("../templates/AGENTS.md");
const PROTOCOL_TEMPLATE: &str = include_str!("../../../docs/PROTOCOL.md");

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InitInput {
    /// Directory to create (relative to the current project root). Must not exist or be empty.
    pub path: String,
    /// Project name (default: the directory name).
    pub name: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct InitOutput {
    pub path: String,
    pub files: Vec<String>,
    /// Run once per clone.
    pub merge_driver: String,
}

/// The git attribute that sends scene files to the scene merge driver (decision 0659).
pub(crate) fn merge_attribute() -> String {
    format!("*.scene.json merge={}-scene", engine_core::brand::SLUG)
}

/// The one command that switches the driver on in a clone (git keeps drivers in its own
/// configuration, which is never committed).
pub(crate) fn merge_driver_command() -> String {
    let slug = engine_core::brand::SLUG;
    format!("git config merge.{slug}-scene.driver \"{slug} scene merge %O %A %B\"")
}

fn transform(x: f32, y: f32, z: f32, s: f32) -> Value {
    json!({
        "translation": { "x": x, "y": y, "z": z },
        "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
        "scale": { "x": s, "y": s, "z": s }
    })
}

/// The `basic` scene: camera (1), sun (2), ground (3).
pub(crate) fn basic_scene() -> Value {
    json!({
        "format": scene::FORMAT,
        "version": scene::VERSION,
        "resources": {
            "FixedStep": { "dt": 1.0 / 60.0 },
            "AmbientLight": { "color": { "r": 0.6, "g": 0.7, "b": 1.0, "a": 1 }, "intensity": 0.35 }
        },
        "entities": [
            { "id": 1, "name": "camera", "components": {
                "Transform": transform(0.0, 3.0, 8.0, 1.0),
                "LookAt": { "target": { "x": 0, "y": 0.5, "z": 0 }, "up": { "x": 0, "y": 1, "z": 0 } },
                "Camera": {
                    "projection": { "Perspective": { "fov_y_degrees": 50, "near": 0.1, "far": 200 } },
                    "clear_color": { "r": 0.35, "g": 0.5, "b": 0.75, "a": 1 }
                }
            }},
            { "id": 2, "name": "sun", "components": {
                "DirectionalLight": {
                    "direction": { "x": -0.4, "y": -1, "z": -0.5 },
                    "color": { "r": 1, "g": 0.95, "b": 0.85, "a": 1 },
                    "illuminance": 1.1
                }
            }},
            { "id": 3, "name": "ground", "components": {
                "Transform": { "translation": { "x": 0, "y": 0, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                               "scale": { "x": 20, "y": 1, "z": 20 } },
                "Model": { "asset": "primitive:plane" },
                "Material": { "base_color": { "r": 0.35, "g": 0.36, "b": 0.38, "a": 1 }, "metallic": 0, "roughness": 0.9 }
            }}
        ]
    })
}

fn canonical(agent: &Agent, doc: &Value) -> Result<String, Errors> {
    scene::format_text(&doc.to_string(), agent.registry())
}

fn init(agent: &mut Agent, input: InitInput) -> Result<InitOutput, Errors> {
    let dir = agent.resolve(&input.path)?;
    if dir.exists()
        && std::fs::read_dir(&dir)
            .map(|mut d| d.next().is_some())
            .unwrap_or(true)
    {
        return Err(
            Diagnostic::error(codes::EXISTS, format!("`{}` exists and is not empty", input.path))
                .fix("choose a new directory name")
                .into(),
        );
    }
    let name = input.name.unwrap_or_else(|| {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "game".into())
    });
    let mut main = basic_scene();
    let ball = json!({
        "id": 4, "name": "ball", "components": {
            "Transform": transform(0.0, 0.5, 0.0, 1.0),
            "Model": { "asset": "primitive:sphere" },
            "Material": { "base_color": { "r": 0.9, "g": 0.3, "b": 0.2, "a": 1 }, "metallic": 0, "roughness": 0.4 },
            "Position": { "x": -2.0, "y": 0.5, "z": 0.0 },
            "Velocity": { "x": 1.0, "y": 0.0, "z": 0.0 }
        }
    });
    if let Some(list) = main["entities"].as_array_mut() {
        list.push(ball);
    }
    let test = json!({
        "scene": "scenes/main.scene.json",
        "seed": 1,
        "ticks": 60,
        "assertions": [
            { "count": { "with": ["Camera"], "equals": 1 } },
            { "field": { "entity": 4, "path": "Position.x", "op": "gt", "value": -1.5 } }
        ]
    });
    // `engine`: the version that made the project (decision 0697), read by `engine_changes`.
    let manifest = json!({
        "format": "marionette.project",
        "version": 1,
        "name": name,
        "engine": engine_core::migrate::ENGINE_VERSION,
    });
    let files: Vec<(&str, String)> = vec![
        (MANIFEST, crate::json_text(&manifest)?),
        ("PROTOCOL.md", PROTOCOL_TEMPLATE.to_string()),
        ("AGENTS.md", AGENTS_TEMPLATE.to_string()),
        ("CLAUDE.md", AGENTS_TEMPLATE.to_string()),
        ("scenes/main.scene.json", canonical(agent, &main)?),
        ("tests/main.test.json", crate::json_text(&test)?),
        (".gitattributes", format!("{}\n", merge_attribute())),
    ];
    for (rel, text) in &files {
        let shown = format!("{}/{rel}", input.path);
        write_atomic(&dir.join(rel), &shown, text.as_bytes())?;
    }
    let mut files: Vec<String> = files.iter().map(|(f, _)| f.to_string()).collect();
    files.extend(crate::handoff::write_templates(agent, &input.path)?);
    for (_, folder) in crate::skills::TARGETS {
        crate::skills::install_into(agent, &[format!("{}/{folder}", input.path)])?;
        files.push(format!("{folder}/"));
    }
    Ok(InitOutput {
        path: input.path,
        files,
        merge_driver: merge_driver_command(),
    })
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

// Clone: a page of the reports is copied out of the whole list.
#[derive(Clone, Serialize, JsonSchema)]
pub struct FileReport {
    pub path: String,
    pub ok: bool,
    #[schemars(with = "Vec<Value>")]
    pub diagnostics: Errors,
}

#[derive(Serialize, JsonSchema)]
pub struct ValidateAllOutput {
    pub ok: bool,
    pub total: usize,
    pub failed: usize,
    pub files: Vec<FileReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

/// All files under `dir` with the given suffix, sorted, skipping hidden and build directories.
pub(crate) fn find_files(dir: &Path, suffix: &str) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                if !name.starts_with('.') && name != "target" {
                    stack.push(p);
                }
            } else if name.ends_with(suffix) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

pub(crate) fn rel(agent: &Agent, p: &Path) -> String {
    p.strip_prefix(agent.root())
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidateAllInput {
    #[serde(default)]
    pub offset: usize,
}

/// Files with errors come first, then those with warnings, so the first page has what matters.
fn validate(agent: &mut Agent, input: ValidateAllInput) -> Result<ValidateAllOutput, Errors> {
    let mut all = check_all(agent);
    all.sort_by_key(|f| (f.ok, f.diagnostics.0.is_empty()));
    let failed = all.iter().filter(|f| !f.ok).count();
    let (files, next_offset) = crate::page(&all, input.offset, None);
    Ok(ValidateAllOutput {
        ok: failed == 0,
        total: all.len(),
        failed,
        files,
        next_offset,
    })
}

/// Checks every file of the project the engine can check; one report per file.
pub(crate) fn check_all(agent: &mut Agent) -> Vec<FileReport> {
    let root = agent.root().to_path_buf();
    let mut files = Vec::new();
    for p in find_files(&root, ".scene.json") {
        let shown = rel(agent, &p);
        let mut diagnostics = match check_scene(agent, &p, &shown) {
            Ok((_, _, warnings)) => Errors(warnings),
            Err(e) => e,
        };
        // Prefab copies and the prefab set (decision 0345): missing files, stale copies.
        if let Ok(scene) = read_text(&p, &shown).and_then(|t| scene::parse(&t)) {
            diagnostics
                .0
                .extend(crate::prefab::scene_problems(agent, &shown, &scene));
        }
        files.push(FileReport {
            ok: !diagnostics.has_errors(),
            path: shown,
            diagnostics,
        });
    }
    for p in find_files(&root, engine_core::prefab::EXT) {
        let shown = rel(agent, &p);
        let diagnostics = crate::prefab::file_problems(agent, &p, &shown);
        files.push(FileReport {
            ok: !diagnostics.has_errors(),
            path: shown,
            diagnostics,
        });
    }
    // Animation graphs (decision 0451): each file on its own; clips are checked when a scene
    // that uses it loads, or by `anim_graph_check` with a model.
    #[cfg(feature = "anim")]
    for p in find_files(&root, engine_anim::graph::EXT) {
        let shown = rel(agent, &p);
        let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let diagnostics = match engine_anim::graph::load(&name, &dir) {
            Ok(g) => Errors(g.lint().into_iter().map(|d| d.file(shown.as_str())).collect()),
            Err(e) => Errors(e.into_iter().map(|d| d.file(shown.as_str())).collect()),
        };
        files.push(FileReport {
            ok: !diagnostics.has_errors(),
            path: shown,
            diagnostics,
        });
    }
    // Clip events files (decision 0454): each against the model beside it.
    #[cfg(feature = "anim")]
    for p in find_files(&root, engine_anim::events::EXT) {
        let shown = rel(agent, &p);
        let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let found = engine_anim::events::check_file(&name, &dir);
        let diagnostics = Errors(found.into_iter().map(|d| d.file(shown.as_str())).collect());
        files.push(FileReport {
            ok: !diagnostics.has_errors(),
            path: shown,
            diagnostics,
        });
    }
    // Humanoid files (decision 0458): each against the model beside it.
    #[cfg(feature = "anim")]
    for p in find_files(&root, engine_anim::humanoid::EXT) {
        let shown = rel(agent, &p);
        let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let found = engine_anim::humanoid::check_file(&name, &dir);
        let diagnostics = Errors(found.into_iter().map(|d| d.file(shown.as_str())).collect());
        files.push(FileReport {
            ok: !diagnostics.has_errors(),
            path: shown,
            diagnostics,
        });
    }
    // Timelines (decision 0463): each file's shape on its own; names are bound when a scene
    // that plays it loads, or by `timeline_check` with the scene.
    #[cfg(feature = "timeline")]
    for p in find_files(&root, engine_timeline::file::EXT) {
        let shown = rel(agent, &p);
        let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let diagnostics = match engine_timeline::file::load(&name, &dir) {
            Ok(_) => Errors(Vec::new()),
            Err(e) => Errors(e.into_iter().map(|d| d.file(shown.as_str())).collect()),
        };
        files.push(FileReport {
            ok: !diagnostics.has_errors(),
            path: shown,
            diagnostics,
        });
    }
    // The cheap asset checks (decision 0551): large textures, sizes that cannot be block
    // compressed, broken `.import.json` files. A warning never fails validation.
    {
        let mut by_file: std::collections::BTreeMap<String, Vec<Diagnostic>> = Default::default();
        for d in crate::asset_list::cheap_findings(agent) {
            by_file
                .entry(d.file.clone().unwrap_or_default())
                .or_default()
                .push(d);
        }
        for (path, found) in by_file {
            let diagnostics = Errors(found);
            files.push(FileReport {
                ok: !diagnostics.has_errors(),
                path,
                diagnostics,
            });
        }
    }
    // The cheap script checks (decision 0368): one report per script file with something to say.
    #[cfg(feature = "script")]
    {
        let mut by_file: std::collections::BTreeMap<String, Vec<Diagnostic>> = Default::default();
        for d in crate::script::check_project(agent).diagnostics {
            by_file
                .entry(d.file.clone().unwrap_or_default())
                .or_default()
                .push(d);
        }
        for (path, found) in by_file {
            let diagnostics = Errors(found);
            files.push(FileReport {
                ok: !diagnostics.has_errors(),
                path,
                diagnostics,
            });
        }
    }
    for p in find_files(&root, ".test.json") {
        let shown = rel(agent, &p);
        let diagnostics = match crate::scenario::load_migrated(agent, &p, &shown) {
            Ok((_, applied)) => Errors(applied.warnings(Some(&shown))),
            Err(e) => e,
        };
        files.push(FileReport {
            ok: !diagnostics.has_errors(),
            path: shown,
            diagnostics,
        });
    }
    files
}

/// Validates a scene file; returns (entity count, canonical?).
/// Warnings (`lint.rs`) come back beside the result; they never make it an error.
pub(crate) fn check_scene(
    agent: &Agent,
    path: &Path,
    shown: &str,
) -> Result<(usize, bool, Vec<Diagnostic>), Errors> {
    let text = read_text(path, shown)?;
    let registry = agent.registry_for(path.parent().unwrap_or(Path::new("")))?;
    let formatted = scene::format_text(&text, &registry).map_err(|e| e.with_file(shown))?;
    let parsed = scene::parse(&formatted).ok();
    let entities = parsed.as_ref().map_or(0, |s| s.entities.len());
    let mut warnings: Vec<Diagnostic> = parsed
        .map(|s| {
            crate::lint::lint(&s, path.parent())
                .into_iter()
                .map(|d| d.file(shown))
                .collect()
        })
        .unwrap_or_default();
    // Old names or an older version that the migration steps read (decision 0696).
    if let Ok((_, applied)) = scene::parse_migrated(&text, agent.registry()) {
        warnings.extend(applied.warnings(Some(shown)));
    }
    Ok((entities, formatted == text, warnings))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateInput {
    /// Scene file to create, e.g. `scenes/level1.scene.json`.
    pub scene: String,
    /// `empty` (default) or `basic` (camera, light, ground).
    #[serde(default)]
    pub template: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CreateOutput {
    pub scene: String,
    pub entities: usize,
}

fn create(agent: &mut Agent, input: CreateInput) -> Result<CreateOutput, Errors> {
    let path = agent.resolve(&input.scene)?;
    if !input.scene.ends_with(".scene.json") {
        return Err(
            Diagnostic::error(codes::PATH, "scene files must end in `.scene.json`")
                .fix(format!(
                    "use `{}.scene.json`",
                    input.scene.trim_end_matches(".json")
                ))
                .into(),
        );
    }
    if path.exists() {
        return Err(
            Diagnostic::error(codes::EXISTS, format!("`{}` already exists", input.scene))
                .file(&input.scene)
                .fix("edit it with entity_* / component_* operations, or pick another name")
                .into(),
        );
    }
    let doc = match input.template.as_deref().unwrap_or("empty") {
        "empty" => json!({ "format": scene::FORMAT, "version": scene::VERSION, "entities": [] }),
        "basic" => basic_scene(),
        other => {
            return Err(
                Diagnostic::error(codes::BAD_INPUT, format!("unknown template `{other}`"))
                    .fix("use `empty` or `basic`")
                    .into(),
            );
        }
    };
    let text = canonical(agent, &doc)?;
    let entities = doc["entities"].as_array().map_or(0, Vec::len);
    write_atomic(&path, &input.scene, text.as_bytes())?;
    Ok(CreateOutput {
        scene: input.scene,
        entities,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SceneInput {
    pub scene: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ValidateOneOutput {
    pub scene: String,
    pub entities: usize,
    /// True when the file is byte-identical to its canonical form.
    pub canonical: bool,
    /// Things that are valid but probably not what was meant (`lint.rs`). Absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<Value>")]
    pub warnings: Vec<Diagnostic>,
}

fn validate_one(agent: &mut Agent, input: SceneInput) -> Result<ValidateOneOutput, Errors> {
    let path = agent.resolve(&input.scene)?;
    let (entities, canonical, warnings) = check_scene(agent, &path, &input.scene)?;
    Ok(ValidateOneOutput {
        scene: input.scene,
        entities,
        canonical,
        warnings,
    })
}

#[derive(Serialize, JsonSchema)]
pub struct FormatOutput {
    pub scene: String,
    pub changed: bool,
}

fn format(agent: &mut Agent, input: SceneInput) -> Result<FormatOutput, Errors> {
    let path = agent.resolve(&input.scene)?;
    let text = read_text(&path, &input.scene)?;
    let registry = agent.registry_for(path.parent().unwrap_or(Path::new("")))?;
    let formatted = scene::format_text(&text, &registry).map_err(|e| e.with_file(&input.scene))?;
    let changed = formatted != text;
    if changed {
        write_atomic(&path, &input.scene, formatted.as_bytes())?;
    }
    Ok(FormatOutput {
        scene: input.scene,
        changed,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunInput {
    pub scene: String,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub ticks: u64,
    /// Scripted input or a recording to replay (`*.inputs.json`, relative to the project root).
    pub input: Option<String>,
    /// Extra input events (absolute ticks).
    #[serde(default)]
    pub events: Vec<engine_input::InputEvent>,
    /// Write the recording of every action change to this file.
    pub record: Option<String>,
    /// Player bindings file (decision 0510): device events pass the rebind capture, as in a
    /// window.
    pub bindings: Option<String>,
    /// Player settings file (decision 0611), answered and written as in a window.
    pub settings: Option<String>,
    /// Save folder for save and load requests (decision 0370).
    pub saves: Option<String>,
    /// Trace file of the run's last 3,600 ticks (decision 0634).
    pub trace: Option<String>,
    /// Asks answered by `fallback` or `provider`.
    pub ask: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct RunOutput {
    pub scene: String,
    pub seed: u64,
    pub ticks: u64,
    pub state_hash: String,
    /// `state_hash` without the tick counter: equal for worlds reached in different numbers
    /// of ticks (decision 0354).
    pub content_hash: String,
    /// Number of action changes recorded (only with `record`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recorded_events: Option<usize>,
    /// The last rebind or reset (only with `bindings`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rebind: Option<crate::input_bind::RebindOutput>,
    /// The last settings change the scene asked for (only with `settings`): key, value and
    /// answer (1 applied, -1 unknown key, -2 bad value, -3 not saved).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Value>")]
    pub setting: Option<serde_json::Value>,
    /// Problems with the bindings or settings file (only with `bindings` or `settings`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    // Migration warnings of the scene file (decision 0696), once per run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<Value>")]
    pub warnings: Vec<Diagnostic>,
    // Saves written, the last load and its answer (only with `saves`); no schema text, as
    // the tool listing has a pinned size.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Value>")]
    pub saves: Option<serde_json::Value>,
    // Asks answered, by the model and by fallback (only with `ask`); no schema, as the tool
    // listing has a pinned size.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub ask: Option<serde_json::Value>,
}

pub(crate) fn load_sim(agent: &Agent, scene: &str, seed: u64) -> Result<Sim, Errors> {
    agent.load_sim(scene, seed)
}

fn run(agent: &mut Agent, input: RunInput) -> Result<RunOutput, Errors> {
    if agent.read_only() && (input.saves.is_some() || input.bindings.is_some() || input.settings.is_some()) {
        return Err(Diagnostic::error(
            crate::codes::READ_ONLY,
            "`saves`, `bindings` and `settings` name files the run may write, and this server is read-only",
        )
        .fix("leave them out, or restart without --read-only")
        .into());
    }
    // The mods the settings file enables are laid for this run only (decision 0619).
    let mut mods = match &input.settings {
        Some(f) => Some(crate::mods::lay_for_scene(
            agent,
            &input.scene,
            &agent.resolve(f)?,
        )?),
        None => None,
    };
    let mut asks = match &input.ask {
        Some(m) => Some(crate::ask_host::Asks::open(
            agent.root(),
            crate::ask_host::mode(m)?,
        )?),
        None => None,
    };
    let mut sim = load_sim(agent, &input.scene, input.seed)?;
    let mut rebind = None;
    let mut problems = Vec::new();
    let mut setting = None;
    let mut saves = None;
    if input.trace.is_some() {
        sim.profile_start(engine_core::profile::ProfileSettings {
            ring: engine_core::profile::RING_MAX,
            ..Default::default()
        });
    }
    let mut ask = None;
    if input.bindings.is_none() && input.settings.is_none() && input.saves.is_none() && asks.is_none() {
        crate::engine::feed(agent, &mut sim, input.input.as_deref(), &input.events)?;
        sim.run(input.ticks);
    } else {
        let bindings = input.bindings.as_deref().map(|b| agent.resolve(b)).transpose()?;
        let mut settings = match &input.settings {
            Some(f) => Some(engine_settings::HostSettings::for_project(
                Some(agent.resolve(f)?),
                agent.root(),
            )),
            None => None,
        };
        let mut save_host = match &input.saves {
            Some(dir) => Some(crate::save_host::Saves::open(
                agent,
                dir,
                &mut sim,
                input.input.is_none(),
            )?),
            None => None,
        };
        let host = crate::input_bind::run_with_bindings(
            agent,
            &mut sim,
            &input,
            bindings.as_deref(),
            settings.as_mut(),
            save_host.as_mut(),
            asks.as_mut(),
        )?;
        saves = save_host.map(crate::save_host::Saves::finish);
        ask = asks.take().map(crate::ask_host::Asks::finish);
        if input.bindings.is_some() {
            rebind = host.last.as_ref().map(crate::input_bind::RebindOutput::from);
            problems = host.problems;
        }
        if let Some(s) = settings {
            setting = s
                .last
                .map(|c| serde_json::json!({ "key": c.key, "value": c.value, "answer": c.answer }));
            problems.extend(s.problems);
        }
    }
    let recorded_events = match &input.record {
        Some(out) => Some(crate::engine::write_recording(agent, &sim, out)?),
        None => None,
    };
    if let (Some(out), Some(p)) = (&input.trace, sim.profile()) {
        crate::profile::write_trace(agent, out, p)?;
    }
    if let Some(m) = mods.as_mut() {
        problems.append(&mut m.problems);
    }
    let (state_hash, content_hash) = sim.hashes();
    let warnings = sim.load_warnings().to_vec();
    Ok(RunOutput {
        warnings,
        scene: input.scene,
        seed: input.seed,
        ticks: input.ticks,
        state_hash,
        content_hash,
        recorded_events,
        rebind,
        setting,
        problems,
        saves,
        ask,
    })
}

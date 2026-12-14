//! Owned library operations: import (Unity projects, `.unitypackage`, Unreal projects, plain
//! owned files),
//! list and read records, check pasted license text, and the pool admission gate.
//! Rules: `docs/ai/ASSETS-AND-LICENSES.md`; design: decision 0018.

use crate::{Agent, Op, op};
use engine_core::Errors;
use engine_import::library::{AssetKind, AssetRecord, ConfiguredFrom};
use engine_import::license::{EngineLimit, engine_limits};
use engine_import::pool::PoolVerdict;
use engine_import::{ImportOptions, ImportReport, Library};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "library_info",
            "Where the user's owned library is (operation input, SPROUTYARD_LIBRARY, or the user config file) and how many assets it holds.",
            false,
            info,
        ),
        op(
            "library_import",
            "Imports owned assets from a .unitypackage, a Unity project folder (models, images, materials, prefabs, scenes, clips, controllers, sounds), an Unreal project/plugin/content folder (exported FBX, glTF, images and T3D materials; .uasset packages are diagnosed, not read) or a plain file/folder into the owned library. Every asset needs a person-written declaration (*.license.json); engine content and undeclared or engine-locked licenses are refused, each listed in the report with its reason.",
            true,
            import,
        ),
        op(
            "library_scene",
            "Writes an imported Unity scene (kind `scene`) as a project scene file: hierarchy as `ChildOf`, library files and license records copied under `assets_dir` beside it, and `unity.json` listing scripts (for port_scan) and what did not map.",
            true,
            scene,
        ),
        op(
            "library_list",
            "Lists owned library assets (id, kind, name, license, engine readiness), sorted by id, paged.",
            false,
            list,
        ),
        op(
            "library_get",
            "Reads one owned asset's full record (license, source, files, notes).",
            false,
            get,
        ),
        op(
            "license_check_text",
            "Checks license text a person pasted in for phrases that limit use to one engine. Finding none never grants permission; a declaration is still required.",
            false,
            check_text,
        ),
        op(
            "pool_admission_check",
            "The owned-asset gate the CC0 pool must pass: refuses anything inside the owned library, carrying an owned record or declaration, or with the same content as an owned file.",
            false,
            pool_check,
        ),
    ]
}

pub(crate) fn library(agent: &Agent, explicit: Option<&str>) -> Result<Library, Errors> {
    let path = explicit.map(|p| agent.resolve(p)).transpose()?;
    Library::locate(path.as_deref(), agent.root())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct InfoInput {
    /// Absolute path of the owned library; defaults to SPROUTYARD_LIBRARY, then the user config file.
    #[serde(default)]
    library: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct InfoOutput {
    path: String,
    configured_from: ConfiguredFrom,
    exists: bool,
    assets: usize,
}

fn info(agent: &mut Agent, input: InfoInput) -> Result<InfoOutput, Errors> {
    let lib = library(agent, input.library.as_deref())?;
    Ok(InfoOutput {
        path: lib.root().to_string_lossy().into_owned(),
        configured_from: lib.configured_from,
        exists: lib.exists(),
        assets: lib.records().len(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImportInput {
    /// A .unitypackage file, a Unity project folder, an Unreal project, plugin or content folder, or an owned file or folder.
    source: String,
    /// Declaration files (written by a person) to use besides `<source>.license.json`.
    #[serde(default)]
    declarations: Vec<String>,
    /// Report what would be imported and refused without writing anything.
    #[serde(default)]
    dry_run: bool,
    /// Absolute path of the owned library; defaults to SPROUTYARD_LIBRARY, then the user config file.
    #[serde(default)]
    library: Option<String>,
}

fn import(agent: &mut Agent, input: ImportInput) -> Result<ImportReport, Errors> {
    let lib = library(agent, input.library.as_deref())?;
    let mut opts = ImportOptions::new(agent.resolve(&input.source)?);
    opts.dry_run = input.dry_run;
    for d in &input.declarations {
        opts.declarations.push(agent.resolve(d)?);
    }
    engine_import::import(&lib, &opts)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListInput {
    /// Only this kind.
    #[serde(default)]
    kind: Option<AssetKind>,
    #[serde(default)]
    offset: usize,
    /// Default 50, at most 500.
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    library: Option<String>,
}

#[derive(Clone, Serialize, JsonSchema)]
struct AssetSummary {
    id: String,
    kind: AssetKind,
    name: String,
    product: String,
    license_type: String,
    engine_ready: bool,
    main: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct ListOutput {
    total: usize,
    assets: Vec<AssetSummary>,
    /// Offset of the next page, if any.
    next: Option<usize>,
}

fn list(agent: &mut Agent, input: ListInput) -> Result<ListOutput, Errors> {
    let lib = library(agent, input.library.as_deref())?;
    let all: Vec<AssetSummary> = lib
        .records()
        .into_iter()
        .filter(|r| input.kind.is_none_or(|k| r.kind == k))
        .map(|r| AssetSummary {
            id: r.id,
            kind: r.kind,
            name: r.name,
            product: r.license.product,
            license_type: r.license.license_type,
            engine_ready: r.engine_ready,
            main: r.main,
        })
        .collect();
    let (assets, next) = crate::page(&all, input.offset, input.limit);
    Ok(ListOutput {
        total: all.len(),
        assets,
        next,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetInput {
    id: String,
    #[serde(default)]
    library: Option<String>,
}

fn get(agent: &mut Agent, input: GetInput) -> Result<AssetRecord, Errors> {
    library(agent, input.library.as_deref())?.get(&input.id)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SceneInput {
    /// Library id of an imported scene.
    id: String,
    /// Scene file to write (`*.scene.json`, project-relative).
    scene: String,
    /// Folder, relative to the scene file, that receives library files. Default `library`.
    #[serde(default)]
    assets_dir: Option<String>,
    /// Write over an existing scene file.
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    library: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct SceneOutput {
    scene: String,
    entities: usize,
    /// Files copied beside the scene (relative to it).
    copied: Vec<String>,
    /// Scripts and what did not map, per entity (relative to the scene).
    sidecar: String,
    notes: Vec<String>,
}

/// Writes an imported scene into the project (decision 0543): its `library:` references become
/// copied files under `assets_dir`, and the scene is validated before it is written.
fn scene(agent: &mut Agent, input: SceneInput) -> Result<SceneOutput, Errors> {
    use crate::prefab::{copy_library_files, rewrite, safe_dir};
    use engine_core::Diagnostic;
    use engine_import::import::{SCENE_FILE, SCENE_SIDECAR};
    let bad = |msg: String, fix: &str| -> Errors {
        Diagnostic::error(crate::codes::BAD_INPUT, msg).fix(fix).into()
    };
    let lib = library(agent, input.library.as_deref())?;
    let rec = lib.get(&input.id)?;
    if rec.kind != AssetKind::Scene {
        return Err(bad(
            format!("`{}` is a {:?}, not a scene", rec.id, rec.kind),
            "pick an asset of kind scene (library_list with kind `scene`)",
        ));
    }
    if !input.scene.ends_with(".scene.json") {
        return Err(bad(
            "scene files end in `.scene.json`".into(),
            "name the file `<name>.scene.json`",
        ));
    }
    let dir = input.assets_dir.clone().unwrap_or_else(|| "library".into());
    if !safe_dir(&dir) {
        return Err(bad(
            format!("assets_dir `{dir}` must be a relative folder below the scene"),
            "use a plain relative folder such as `library`",
        ));
    }
    let path = agent.resolve(&input.scene)?;
    if path.exists() && !input.replace {
        return Err(bad(
            format!("`{}` already exists", input.scene),
            "pick another name, or set `replace`",
        ));
    }
    let text = crate::read_text(
        &lib.asset_dir(&rec.id).join(SCENE_FILE),
        &format!("{}/{SCENE_FILE}", rec.id),
    )?;
    let mut doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        bad(
            format!("scene `{}` is unreadable: {e}", rec.id),
            "re-import the scene",
        )
    })?;
    let mut ids = std::collections::BTreeSet::new();
    rewrite(&mut doc, &dir, &mut ids)?;
    let canonical = engine_core::scene::format_text(&doc.to_string(), agent.registry())?;
    let scene_dir = path
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    let mut copied = copy_library_files(&lib, &ids, &scene_dir, &dir)?;
    let sidecar = format!("{dir}/{}/{SCENE_SIDECAR}", rec.id);
    let side = std::fs::read(lib.asset_dir(&rec.id).join(SCENE_SIDECAR)).map_err(|e| {
        Errors::from(Diagnostic::error(
            engine_core::error::codes::IO_READ,
            format!("cannot read {}/{SCENE_SIDECAR}: {e}", rec.id),
        ))
    })?;
    crate::write_atomic(&scene_dir.join(&sidecar), &sidecar, &side)?;
    copied.push(sidecar.clone());
    crate::write_atomic(&path, &input.scene, canonical.as_bytes())?;
    Ok(SceneOutput {
        scene: input.scene,
        entities: doc["entities"].as_array().map_or(0, Vec::len),
        copied,
        sidecar,
        notes: rec.notes,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TextInput {
    /// License text a person pasted in.
    text: String,
}

#[derive(Serialize, JsonSchema)]
struct TextOutput {
    /// True when the text limits use to one engine: assets under it must be refused.
    limits_to_one_engine: bool,
    matches: Vec<EngineLimit>,
}

fn check_text(_: &mut Agent, input: TextInput) -> Result<TextOutput, Errors> {
    let matches = engine_limits(&input.text);
    Ok(TextOutput {
        limits_to_one_engine: !matches.is_empty(),
        matches,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PoolInput {
    /// The pool candidate: a file or folder.
    path: String,
    /// Owned library to compare contents with; defaults to the configured one, if any.
    #[serde(default)]
    library: Option<String>,
}

fn pool_check(agent: &mut Agent, input: PoolInput) -> Result<PoolVerdict, Errors> {
    let path = agent.resolve(&input.path)?;
    // Without a configured library the structural checks still run.
    let lib = match library(agent, input.library.as_deref()) {
        Ok(l) => Some(l),
        Err(e)
            if input.library.is_none()
                && e.0
                    .iter()
                    .all(|d| d.code == engine_import::codes::LIBRARY_NOT_CONFIGURED) =>
        {
            None
        }
        Err(e) => return Err(e),
    };
    Ok(engine_import::pool::check(&path, lib.as_ref()))
}

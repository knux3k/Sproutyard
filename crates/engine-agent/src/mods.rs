//! Mods for agents and tests (decisions 0619, 0620, 0625; roadmap packages SHP-7, SHP-11):
//! what a game lets mods do, which mods are installed, which a settings file enables, their
//! load order (`mods_order`), and a full check of every file with the conflict report
//! (`mods_check`). `scene_run` with a settings file lays the enabled mods for its run.

use crate::{Agent, Op, op};
use engine_core::{Diagnostic, Errors};
use engine_mods::{ModSet, game_folder};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

/// Rows listed at most per list; the totals say how many there were.
const MAX_ROWS: usize = 16;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "mods_list",
            "List a game's installed mods, the ones a settings file enables in load order, and why any is refused.",
            false,
            list,
        ),
        op(
            "mods_order",
            "Load order of a game's packs (mods) from their needs, after and ids, and the ones refused.",
            false,
            order,
        ),
        op(
            "mods_check",
            "Check every file of a game's packs as the game's own and report which packs change the same file or field, and which wins.",
            false,
            check,
        ),
        op(
            "mods_pack",
            "Check a mod folder as a game takes it and write it as one pack file, <id>.pack, that players install in a mods folder.",
            false,
            pack,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListInput {
    /// A scene or folder of the game (relative to the project root); default: the project.
    pub game: Option<String>,
    /// The player's settings file: its `mods` key lists the enabled mods.
    pub settings: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ListOutput {
    /// The game takes mods (a `mods` section in its marionette.json).
    pub takes_mods: bool,
    /// Game files mods may replace (names, or folders ending in `/`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replace: Vec<String>,
    /// Installed mod ids, sorted (the game's `mods` folder).
    pub installed: Vec<String>,
    pub installed_total: usize,
    /// Enabled and usable, in load order (the last one wins).
    pub active: Vec<ActiveOut>,
    /// One diagnostic per refused mod; the game starts without it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<Value>")]
    pub refused: Vec<Diagnostic>,
    /// The content id peers compare (empty without mods).
    pub content: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ActiveOut {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// Files it adds.
    pub adds: usize,
    /// Its patch files.
    #[serde(skip_serializing_if = "is_zero")]
    pub patches: usize,
    /// Game files it replaces (16 at most listed).
    pub replaces: Vec<String>,
    pub replaces_total: usize,
    /// Installed as one pack file, `<id>.pack` (decision 0629).
    #[serde(skip_serializing_if = "is_false")]
    pub pack: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The game folder of an operation's `game` (or the project).
fn game_of(agent: &Agent, game: Option<&str>) -> Result<std::path::PathBuf, Errors> {
    let start = match game {
        Some(g) => {
            let p = agent.resolve(g)?;
            if p.is_dir() {
                p
            } else {
                p.parent().map(Path::to_path_buf).unwrap_or(p)
            }
        }
        None => agent.root().to_path_buf(),
    };
    Ok(game_folder(&start))
}

/// The mods a settings file enables for the game in `game`.
fn set_for(game: &Path, settings: Option<&Path>) -> ModSet {
    let enabled = match settings {
        Some(file) => {
            let host = engine_settings::HostSettings::for_project(Some(file.to_path_buf()), game);
            engine_mods::enabled(host.settings.get(engine_mods::SETTINGS_KEY).as_ref())
        }
        None => Vec::new(),
    };
    engine_mods::for_game(game, &enabled, None)
}

fn list(agent: &mut Agent, input: ListInput) -> Result<ListOutput, Errors> {
    let game = game_of(agent, input.game.as_deref())?;
    let rules = engine_mods::GameRules::read(&game).map_err(Errors::from)?;
    let settings = input.settings.as_deref().map(|s| agent.resolve(s)).transpose()?;
    let set = set_for(&game, settings.as_deref());
    let (installed, installed_total) =
        engine_mods::installed(&engine_mods::search_folders(&game, None), MAX_ROWS);
    let mut refused = set.refused.clone();
    refused.truncate(MAX_ROWS);
    Ok(ListOutput {
        takes_mods: rules.on,
        replace: rules.replace.into_iter().take(MAX_ROWS).collect(),
        installed: installed.into_iter().map(|(id, _)| id).collect(),
        installed_total,
        content: set.content(),
        active: set
            .active
            .iter()
            .map(|m| ActiveOut {
                id: m.manifest.id.clone(),
                title: m.manifest.title.clone(),
                version: m.manifest.version.clone(),
                adds: m.files.len() - m.replaces.len() - m.patches.len(),
                patches: m.patches.len(),
                replaces: m.replaces.iter().take(MAX_ROWS).cloned().collect(),
                replaces_total: m.replaces.len(),
                pack: m.is_pack(),
            })
            .collect(),
        refused,
    })
}

/// The mods a settings file enables, laid over the game of a scene for one run.
pub struct RunMods {
    /// Takes them off when dropped.
    pub laid: engine_mods::Laid,
    /// The content id peers compare (decision 0620); empty without mods.
    pub content: String,
    /// One line per refused mod (the run goes on without it).
    pub problems: Vec<String>,
}

/// Lays the mods the settings file `settings` enables over the game of `scene` (relative to
/// the project root) for one run.
pub fn lay_for_scene(agent: &Agent, scene: &str, settings: &Path) -> Result<RunMods, Errors> {
    let path = agent.resolve(scene)?;
    let start = path.parent().map(Path::to_path_buf).unwrap_or(path);
    let set = set_for(&game_folder(&start), Some(settings));
    let problems = set
        .refused
        .iter()
        .take(MAX_ROWS)
        .map(|d| format!("{}: {}", d.code, d.message))
        .collect();
    let laid = set.lay().map_err(|e| {
        Errors::from(Diagnostic::error(
            engine_mods::codes::MANIFEST,
            format!("cannot lay the mods over the game: {e}"),
        ))
    })?;
    Ok(RunMods {
        laid,
        content: set.content(),
        problems,
    })
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetInput {
    /// A scene or folder of the game; default: the project.
    pub game: Option<String>,
    /// The packs to take, by id. Default: the settings file's `mods`, else every installed pack.
    pub mods: Option<Vec<String>>,
    /// A player's settings file whose `mods` key lists the packs.
    pub settings: Option<String>,
}

/// The pack set an operation looks at: the game folder and the resolved set.
fn set_of(agent: &Agent, input: &SetInput) -> Result<(std::path::PathBuf, ModSet), Errors> {
    let game = game_of(agent, input.game.as_deref())?;
    let set = match (&input.mods, &input.settings) {
        (Some(ids), _) => engine_mods::for_game(&game, ids, None),
        (None, Some(s)) => set_for(&game, Some(&agent.resolve(s)?)),
        (None, None) => {
            let search = engine_mods::search_folders(&game, None);
            let (all, _) = engine_mods::installed(&search, engine_mods::MAX_MODS);
            let ids: Vec<String> = all.into_iter().map(|(id, _)| id).collect();
            engine_mods::for_game(&game, &ids, None)
        }
    };
    Ok((game, set))
}

#[derive(Serialize, JsonSchema)]
pub struct OrderRow {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct OrderOutput {
    /// Bottom first: a later pack wins.
    pub order: Vec<OrderRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<Value>")]
    pub refused: Vec<Diagnostic>,
    pub content: String,
}

fn order(agent: &mut Agent, input: SetInput) -> Result<OrderOutput, Errors> {
    let (_, set) = set_of(agent, &input)?;
    let mut refused = set.refused.clone();
    refused.truncate(MAX_ROWS);
    Ok(OrderOutput {
        content: set.content(),
        order: set
            .active
            .iter()
            .map(|m| OrderRow {
                id: m.manifest.id.clone(),
                version: m.manifest.version.clone(),
                needs: m.manifest.needs.clone(),
                after: m.manifest.after.clone(),
            })
            .collect(),
        refused,
    })
}

#[derive(Serialize, JsonSchema)]
pub struct FileOut {
    pub pack: String,
    pub file: String,
    #[schemars(with = "Vec<Value>")]
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Serialize, JsonSchema)]
pub struct ConflictOut {
    pub file: String,
    /// The field; empty when packs hold the whole file.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// Load order; the last wins.
    pub packs: Vec<String>,
    pub winner: String,
}

#[derive(Serialize, JsonSchema)]
pub struct CheckOutput {
    /// No pack is refused and no file has an error.
    pub ok: bool,
    /// Active packs, load order.
    pub order: Vec<String>,
    /// Pack files with problems.
    pub files: Vec<FileOut>,
    pub files_total: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<Value>")]
    pub refused: Vec<Diagnostic>,
    pub conflicts: Vec<ConflictOut>,
    pub conflicts_total: usize,
    pub content: String,
}

/// Checks one pack file as the game's own file of that kind: scenes and prefabs against the
/// game's types. Scripts are checked together, with the packs laid.
fn check_file(agent: &Agent, path: &Path, shown: &str) -> Vec<Diagnostic> {
    if shown.ends_with(".scene.json") {
        match crate::project::check_scene(agent, path, shown) {
            Ok(_) => Vec::new(),
            Err(e) => e.0,
        }
    } else if shown.ends_with(engine_core::prefab::EXT) {
        crate::prefab::file_problems(agent, path, shown).0
    } else {
        Vec::new()
    }
}

/// [`check_file`] for a file of a mod shipped as a pack (decision 0629): read from the pack and
/// checked as the game's file of the same name, with that mod alone laid over the game, as
/// the game will read it.
fn check_packed_file(
    agent: &Agent,
    game: &Path,
    m: &engine_mods::ActiveMod,
    rel: &str,
    shown: &str,
) -> Result<Vec<Diagnostic>, Errors> {
    let path = game.join(rel);
    if shown.ends_with(".scene.json") {
        let text = m.read(rel).map_err(|e| {
            Errors::from(Diagnostic::error(
                engine_mods::codes::PACK,
                format!("{shown}: {e}"),
            ))
        })?;
        let text = String::from_utf8_lossy(&text);
        let registry = agent.registry_for(path.parent().unwrap_or(game))?;
        return Ok(match engine_core::scene::format_text(&text, &registry) {
            Ok(_) => Vec::new(),
            Err(e) => e.with_file(shown).0,
        });
    }
    if !shown.ends_with(engine_core::prefab::EXT) {
        return Ok(Vec::new());
    }
    let laid = engine_host::files::lay_mod_layers(game, &[m.layer()]);
    let found = match laid {
        Ok(()) => crate::prefab::file_problems(agent, &path, shown).0,
        Err(e) => vec![Diagnostic::error(
            engine_mods::codes::PACK,
            format!("cannot lay {shown}'s pack over the game: {e}"),
        )],
    };
    // Taking layers off cannot fail: an empty list checks no folder.
    let _ = engine_host::files::lay_mod_layers(game, &[]);
    Ok(found)
}

fn check(agent: &mut Agent, input: SetInput) -> Result<CheckOutput, Errors> {
    let (game, set) = set_of(agent, &input)?;
    let mut files: Vec<FileOut> = Vec::new();
    for m in &set.active {
        let id = &m.manifest.id;
        for rel in m
            .files
            .iter()
            .filter(|f| !f.starts_with(engine_mods::patch::FOLDER))
        {
            let shown = format!("{id}/{rel}");
            let found = if m.is_pack() {
                check_packed_file(agent, &game, m, rel, &shown)?
            } else {
                check_file(agent, &m.folder.join(rel), &shown)
            };
            let found: Vec<Diagnostic> = found
                .into_iter()
                .filter(|d| d.severity == engine_core::Severity::Error)
                .collect();
            if !found.is_empty() {
                files.push(FileOut {
                    pack: id.clone(),
                    file: rel.clone(),
                    diagnostics: found,
                });
            }
        }
    }
    // Patched scenes against the game's types, as the game will load them.
    for t in set.tables.iter().filter(|t| t.file.ends_with(".scene.json")) {
        let registry = agent.registry_for(
            &game
                .join(&t.file)
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
        )?;
        let text = String::from_utf8_lossy(&t.bytes);
        if let Err(e) = engine_core::scene::format_text(&text, &registry) {
            files.push(FileOut {
                pack: "(patches)".into(),
                file: t.file.clone(),
                diagnostics: e.0,
            });
        }
    }
    #[cfg(feature = "script")]
    files.extend(check_scripts(agent, &game, &set)?);
    let files_total = files.len();
    files.truncate(MAX_ROWS);
    let mut refused = set.refused.clone();
    refused.truncate(MAX_ROWS);
    let conflicts_total = set.conflicts.len();
    Ok(CheckOutput {
        ok: set.refused.is_empty() && files_total == 0,
        order: set.ids().into_iter().map(str::to_string).collect(),
        files,
        files_total,
        refused,
        conflicts: set
            .conflicts
            .iter()
            .take(MAX_ROWS)
            .map(|c| ConflictOut {
                file: c.file.clone(),
                path: c.path.clone(),
                packs: c.packs.clone(),
                winner: c.winner().to_string(),
            })
            .collect(),
        conflicts_total,
        content: set.content(),
    })
}

/// The packs' scripts through the script check, with the packs laid over the game so their
/// imports resolve as they will in play.
#[cfg(feature = "script")]
fn check_scripts(agent: &Agent, game: &Path, set: &ModSet) -> Result<Vec<FileOut>, Errors> {
    let mut scripts: Vec<(String, String)> = Vec::new();
    for m in &set.active {
        for rel in m
            .files
            .iter()
            .filter(|f| f.ends_with(".ts") && !f.ends_with(".d.ts"))
        {
            scripts.push((m.manifest.id.clone(), rel.clone()));
        }
    }
    if scripts.is_empty() {
        return Ok(Vec::new());
    }
    let laid = set.lay().map_err(|e| {
        Errors::from(Diagnostic::error(
            engine_mods::codes::MANIFEST,
            format!("cannot lay the mods over the game: {e}"),
        ))
    })?;
    // One target per script: its folder in the game and its name there.
    let dirs: Vec<std::path::PathBuf> = scripts
        .iter()
        .map(|(_, rel)| game.join(rel).parent().map(Path::to_path_buf).unwrap_or_default())
        .collect();
    let targets: Vec<engine_script::check::Target<'_>> = scripts
        .iter()
        .zip(&dirs)
        .map(|((_, rel), dir)| engine_script::check::Target {
            scene_dir: dir,
            path: rel.rsplit('/').next().unwrap_or(rel).to_string(),
            entry: false,
        })
        .collect();
    let found = crate::script::check_by_game(agent, &targets, false);
    drop(laid);
    let mut out: Vec<FileOut> = Vec::new();
    for d in found
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == engine_core::Severity::Error)
    {
        let file = d.file.clone().unwrap_or_default();
        let (pack, rel) = scripts
            .iter()
            .rev()
            .find(|(_, rel)| file.ends_with(rel.as_str()))
            .map_or(("", file.as_str()), |(id, rel)| (id.as_str(), rel.as_str()));
        match out.iter_mut().find(|f| f.pack == pack && f.file == rel) {
            Some(f) => f.diagnostics.push(d),
            None => out.push(FileOut {
                pack: pack.to_string(),
                file: rel.to_string(),
                diagnostics: vec![d],
            }),
        }
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackInput {
    /// A scene or folder of the game; default: the project.
    pub game: Option<String>,
    /// The mod's id: its folder `<game>/mods/<id>`.
    #[serde(rename = "mod")]
    pub id: String,
    /// Folder for `<id>.pack`, relative to the project root; default `dist/mods`.
    pub out: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct PackOutput {
    /// The pack file written.
    pub file: String,
    /// Files in it, `mod.json` included.
    pub files: usize,
    /// Bytes of the pack file.
    pub bytes: u64,
    /// The mod's hash: the same as its folder's, so peers may hold either form.
    pub hash: String,
}

/// Checks the mod folder `<game>/mods/<id>` with the game's rules, then writes every file of it
/// into one pack (decision 0629). A mod the game would refuse is not packed.
fn pack(agent: &mut Agent, input: PackInput) -> Result<PackOutput, Errors> {
    let shown = input.out.as_deref().unwrap_or("dist/mods");
    let out = agent.resolve(shown)?;
    crate::may_write(&out, shown)?;
    let game = game_of(agent, input.game.as_deref())?;
    let rules = engine_mods::GameRules::read(&game).map_err(Errors::from)?;
    let folder = game.join(engine_mods::FOLDER).join(&input.id);
    if !engine_mods::manifest::valid_id(&input.id) || !folder.join(engine_mods::MANIFEST).is_file() {
        return Err(Diagnostic::error(
            engine_mods::codes::MISSING,
            format!("the game has no mod folder `mods/{}` with a mod.json", input.id),
        )
        .fix("put the mod's folder (with its mod.json) in the game's `mods` folder")
        .into());
    }
    // Checked as the game takes it: what a player's engine would refuse is never packed.
    let m = engine_mods::check::check(&game, &rules, &input.id, &folder).map_err(Errors::from)?;
    let mut w = engine_host::pack::Writer::new();
    for rel in std::iter::once(engine_mods::MANIFEST).chain(m.files.iter().map(String::as_str)) {
        let bytes = m
            .read(rel)
            .map_err(|e| Errors::from(Diagnostic::error(engine_mods::codes::PACK, format!("{rel}: {e}"))))?;
        w.file(rel, bytes)
            .map_err(|e| Errors::from(Diagnostic::error(engine_mods::codes::PACK, format!("{rel}: {e}"))))?;
    }
    let file = out.join(format!("{}.{}", input.id, engine_mods::PACK_EXT));
    let write_error = |e: std::io::Error| {
        Errors::from(Diagnostic::error(
            engine_mods::codes::PACK,
            format!("cannot write {}: {e}", file.display()),
        ))
    };
    std::fs::create_dir_all(&out).map_err(write_error)?;
    let bytes = w.write(&file, true).map_err(write_error)?;
    Ok(PackOutput {
        file: file
            .strip_prefix(agent.root())
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/"),
        files: w.len(),
        bytes,
        hash: m.hash,
    })
}

//! Mods for agents and tests (decisions 0619, 0620, roadmap package SHP-7): what a game lets
//! mods do, which mods are installed, which a settings file enables and in what order, and why
//! any is refused. `scene_run` with a settings file lays the enabled mods for its run.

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
    vec![op(
        "mods_list",
        "List a game's installed mods, the ones a settings file enables in load order, and why any is refused.",
        false,
        list,
    )]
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
    /// Game files it replaces (16 at most listed).
    pub replaces: Vec<String>,
    pub replaces_total: usize,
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
                adds: m.files.len() - m.replaces.len(),
                replaces: m.replaces.iter().take(MAX_ROWS).cloned().collect(),
                replaces_total: m.replaces.len(),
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

//! Kits (decisions 0661, 0662): tested gameplay parts a game adds with one call. A kit is a
//! folder under `kits/<name>/` in the engine repository that mirrors a game's root: its
//! scripts and prefabs live in the kit's home `scenes/kits/<name>/` (paths in them are
//! relative to `scenes/`, like every scene's), its test scene in `scenes/`, its scenario
//! tests and reference images in `tests/`. `kit.json` beside them says what the kit does,
//! its parameters and one example.
//!
//! The files are compiled in (`include_bytes!`), so `kit_add` works offline. Adding copies
//! them into the game, which owns them from then on; `marionette.json` records each file's
//! hash as added, so `kit_status` can tell edited files from untouched ones and an update
//! never overwrites an edit (the new file is written beside it as `<file>.kit-new`).

use crate::{Agent, Op, op, read_text, sha256_hex};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Stable error codes of the kit operations.
pub mod codes {
    /// No kit has this name in this build.
    pub const UNKNOWN: &str = "kit.unknown";
    /// The folder has no `marionette.json`, so there is nowhere to record the kit.
    pub const NO_PROJECT: &str = "kit.no_project";
}

/// One file of a kit, at the path it takes in a game.
pub struct KitFile {
    pub path: &'static str,
    pub bytes: &'static [u8],
}

/// One kit compiled into the binary.
pub struct Kit {
    pub name: &'static str,
    /// The whole `kit.json`.
    pub manifest: &'static str,
    pub files: &'static [KitFile],
}

macro_rules! kit {
    ($name:literal, [$($file:literal),* $(,)?]) => {
        Kit {
            name: $name,
            manifest: include_str!(concat!("../../../kits/", $name, "/kit.json")),
            files: &[$(KitFile {
                path: $file,
                bytes: include_bytes!(concat!("../../../kits/", $name, "/", $file)),
            }),*],
        }
    };
}

/// Every kit, sorted by name. A test checks that each list matches the files on disk.
pub const ALL: &[Kit] = &[
    kit!(
        "cameras",
        [
            "scenes/kit-cameras.scene.json",
            "scenes/kits/cameras/camera.prefab.json",
            "scenes/kits/cameras/camera.ts",
            "scenes/kits/cameras/cameras.actions.json",
            "scenes/kits/cameras/runner.ts",
            "tests/kit-cameras-cuts.png",
            "tests/kit-cameras-cuts.test.json",
            "tests/kit-cameras-first.png",
            "tests/kit-cameras-first.test.json",
            "tests/kit-cameras-follow.png",
            "tests/kit-cameras-follow.test.json",
            "tests/kit-cameras-orbit.png",
            "tests/kit-cameras-orbit.test.json",
            "tests/kit-cameras-side.png",
            "tests/kit-cameras-side.test.json",
            "tests/kit-cameras-top.png",
            "tests/kit-cameras-top.test.json",
            "tests/kit-cameras.inputs.json",
        ]
    ),
    kit!(
        "car",
        [
            "scenes/kit-car-bot.scene.json",
            "scenes/kit-car-crowd.scene.json",
            "scenes/kit-car.scene.json",
            "scenes/kits/car/car.actions.json",
            "scenes/kits/car/car.prefab.json",
            "scenes/kits/car/car.ts",
            "scenes/kits/car/gate.prefab.json",
            "tests/kit-car-drift.inputs.json",
            "tests/kit-car-drift.test.json",
            "tests/kit-car-grip.inputs.json",
            "tests/kit-car-grip.test.json",
            "tests/kit-car-lap.test.json",
            "tests/kit-car.png",
            "tests/kit-car.test.json",
        ]
    ),
    kit!(
        "characters",
        [
            "scenes/kit-characters.scene.json",
            "scenes/kits/characters/character.ts",
            "scenes/kits/characters/characters.actions.json",
            "scenes/kits/characters/first.prefab.json",
            "scenes/kits/characters/third.prefab.json",
            "scenes/kits/characters/usable.ts",
            "tests/kit-characters-blocked.inputs.json",
            "tests/kit-characters-blocked.test.json",
            "tests/kit-characters-crouch.test.json",
            "tests/kit-characters.inputs.json",
            "tests/kit-characters.test.json",
        ]
    ),
    kit!(
        "checkpoints",
        [
            "scenes/kit-checkpoints.scene.json",
            "scenes/kits/checkpoints/checkpoint.prefab.json",
            "scenes/kits/checkpoints/checkpoint.ts",
            "scenes/kits/checkpoints/respawn.ts",
            "scenes/kits/checkpoints/runner.ts",
            "tests/kit-checkpoints.png",
            "tests/kit-checkpoints.test.json",
        ]
    ),
    kit!(
        "daynight",
        [
            "scenes/kit-daynight-crowd.scene.json",
            "scenes/kit-daynight-jump.scene.json",
            "scenes/kit-daynight.scene.json",
            "scenes/kits/daynight/clock.ts",
            "scenes/kits/daynight/daynight.ts",
            "scenes/kits/daynight/demo.ts",
            "scenes/kits/daynight/lamp.ts",
            "tests/kit-daynight-dawn.png",
            "tests/kit-daynight-dawn.test.json",
            "tests/kit-daynight-dusk.png",
            "tests/kit-daynight-dusk.test.json",
            "tests/kit-daynight-jump.test.json",
            "tests/kit-daynight-night.png",
            "tests/kit-daynight-night.test.json",
            "tests/kit-daynight-noon.png",
            "tests/kit-daynight-noon.test.json",
            "tests/kit-daynight.test.json",
        ]
    ),
    kit!(
        "dialogue",
        [
            "scenes/kit-dialogue.scene.json",
            "scenes/kits/dialogue/box.prefab.json",
            "scenes/kits/dialogue/choices.prefab.json",
            "scenes/kits/dialogue/demo.ts",
            "scenes/kits/dialogue/dialogue.actions.json",
            "scenes/kits/dialogue/dialogue.ts",
            "scenes/kits/dialogue/guard.dialogue.ts",
            "tests/kit-dialogue-choices.png",
            "tests/kit-dialogue-choices.test.json",
            "tests/kit-dialogue-keys.inputs.json",
            "tests/kit-dialogue-keys.test.json",
            "tests/kit-dialogue-pad.inputs.json",
            "tests/kit-dialogue-pad.test.json",
            "tests/kit-dialogue-pointer.inputs.json",
            "tests/kit-dialogue-pointer.test.json",
            "tests/kit-dialogue.test.json",
        ]
    ),
    kit!(
        "effects",
        [
            "scenes/kit-effects-crowd.scene.json",
            "scenes/kit-effects-more.scene.json",
            "scenes/kit-effects.scene.json",
            "scenes/kits/effects/crowd.ts",
            "scenes/kits/effects/demo.ts",
            "scenes/kits/effects/dust.prefab.json",
            "scenes/kits/effects/effect.ts",
            "scenes/kits/effects/explosion.prefab.json",
            "scenes/kits/effects/fire.prefab.json",
            "scenes/kits/effects/heal.prefab.json",
            "scenes/kits/effects/hit_flash.prefab.json",
            "scenes/kits/effects/more.ts",
            "scenes/kits/effects/rain.prefab.json",
            "scenes/kits/effects/sfx/asset.json",
            "scenes/kits/effects/sfx/dust.wav",
            "scenes/kits/effects/sfx/explosion.wav",
            "scenes/kits/effects/sfx/heal.wav",
            "scenes/kits/effects/sfx/hit_flash.wav",
            "scenes/kits/effects/sfx/smoke.wav",
            "scenes/kits/effects/sfx/sparkle.wav",
            "scenes/kits/effects/sfx/sparks.wav",
            "scenes/kits/effects/smoke.prefab.json",
            "scenes/kits/effects/snow.prefab.json",
            "scenes/kits/effects/sparkle.prefab.json",
            "scenes/kits/effects/sparks.prefab.json",
            "tests/kit-effects-crowd.test.json",
            "tests/kit-effects-gone.test.json",
            "tests/kit-effects-more.png",
            "tests/kit-effects-more.test.json",
            "tests/kit-effects-stop.test.json",
            "tests/kit-effects.png",
            "tests/kit-effects.test.json",
        ]
    ),
    kit!(
        "enemies",
        [
            "scenes/kit-enemies-crowd.scene.json",
            "scenes/kit-enemies.scene.json",
            "scenes/kits/enemies/bait.ts",
            "scenes/kits/enemies/enemy.ts",
            "scenes/kits/enemies/enemy_body.ts",
            "tests/kit-enemies-crowd.test.json",
            "tests/kit-enemies.png",
            "tests/kit-enemies.test.json",
        ]
    ),
    kit!(
        "grid",
        [
            "scenes/kit-grid-crowd.scene.json",
            "scenes/kit-grid.scene.json",
            "scenes/kits/grid/board.ts",
            "scenes/kits/grid/breakthrough.ts",
            "scenes/kits/grid/grid.actions.json",
            "scenes/kits/grid/grid.ts",
            "tests/kit-grid-match.inputs.json",
            "tests/kit-grid-moves3.inputs.json",
            "tests/kit-grid-moves3.test.json",
            "tests/kit-grid-pointer.inputs.json",
            "tests/kit-grid-pointer.test.json",
            "tests/kit-grid-select.inputs.json",
            "tests/kit-grid-select.test.json",
            "tests/kit-grid-undo.inputs.json",
            "tests/kit-grid-undo.test.json",
            "tests/kit-grid.png",
            "tests/kit-grid.test.json",
        ]
    ),
    kit!(
        "health",
        [
            "scenes/kit-health.scene.json",
            "scenes/kits/health/hazard.prefab.json",
            "scenes/kits/health/hazard.ts",
            "scenes/kits/health/health.ts",
            "scenes/kits/health/health_body.ts",
            "scenes/kits/health/target.prefab.json",
            "tests/kit-health-bar.png",
            "tests/kit-health-bar.test.json",
            "tests/kit-health.test.json",
        ]
    ),
    kit!(
        "interact",
        [
            "scenes/kit-interact.scene.json",
            "scenes/kits/interact/demo.ts",
            "scenes/kits/interact/highlight.prefab.json",
            "scenes/kits/interact/interact.actions.json",
            "scenes/kits/interact/interact.ts",
            "scenes/kits/interact/interactor.ts",
            "scenes/kits/interact/prompt.prefab.json",
            "scenes/kits/interact/usable.prefab.json",
            "scenes/kits/interact/usable.ts",
            "tests/kit-interact-far.inputs.json",
            "tests/kit-interact-far.test.json",
            "tests/kit-interact-prompt.png",
            "tests/kit-interact-rebound.png",
            "tests/kit-interact.inputs.json",
            "tests/kit-interact.test.json",
        ]
    ),
    kit!(
        "locomotion",
        [
            "scenes/kit-locomotion.scene.json",
            "scenes/kits/locomotion/asset.json",
            "scenes/kits/locomotion/character.prefab.json",
            "scenes/kits/locomotion/demo.ts",
            "scenes/kits/locomotion/knight.glb",
            "scenes/kits/locomotion/locomotion.animgraph.json",
            "scenes/kits/locomotion/locomotion.ts",
            "tests/kit-locomotion-jump.png",
            "tests/kit-locomotion-jump.test.json",
            "tests/kit-locomotion.test.json",
        ]
    ),
    kit!(
        "mechanisms",
        [
            "scenes/kit-mechanisms-two.scene.json",
            "scenes/kit-mechanisms.scene.json",
            "scenes/kits/mechanisms/combine.ts",
            "scenes/kits/mechanisms/demo.ts",
            "scenes/kits/mechanisms/mech.ts",
            "scenes/kits/mechanisms/mover.ts",
            "scenes/kits/mechanisms/switch.ts",
            "tests/kit-mechanisms-look.test.json",
            "tests/kit-mechanisms-two.test.json",
            "tests/kit-mechanisms.png",
            "tests/kit-mechanisms.test.json",
        ]
    ),
    kit!(
        "menus",
        [
            "scenes/kit-menus.scene.json",
            "scenes/kits/menus/access.prefab.json",
            "scenes/kits/menus/confirm.prefab.json",
            "scenes/kits/menus/controls.prefab.json",
            "scenes/kits/menus/credits.prefab.json",
            "scenes/kits/menus/demo_game.ts",
            "scenes/kits/menus/language.prefab.json",
            "scenes/kits/menus/loading.prefab.json",
            "scenes/kits/menus/menus.actions.json",
            "scenes/kits/menus/menus.prefab.json",
            "scenes/kits/menus/menus.ts",
            "scenes/kits/menus/mods.prefab.json",
            "scenes/kits/menus/pause.prefab.json",
            "scenes/kits/menus/settings.prefab.json",
            "scenes/kits/menus/slots.prefab.json",
            "scenes/kits/menus/sound.prefab.json",
            "scenes/kits/menus/theme.ts",
            "scenes/kits/menus/title.prefab.json",
            "scenes/kits/menus/video.prefab.json",
            "tests/kit-menus-play.inputs.json",
            "tests/kit-menus-play.png",
            "tests/kit-menus-play.test.json",
            "tests/kit-menus-settings.inputs.json",
            "tests/kit-menus-settings.test.json",
            "tests/kit-menus-title.png",
            "tests/kit-menus.test.json",
        ]
    ),
    kit!(
        "pickups",
        [
            "scenes/kit-pickups.scene.json",
            "scenes/kits/pickups/coin.prefab.json",
            "scenes/kits/pickups/collector.ts",
            "scenes/kits/pickups/hud.prefab.json",
            "scenes/kits/pickups/hud.ts",
            "scenes/kits/pickups/inventory.ts",
            "scenes/kits/pickups/key.prefab.json",
            "scenes/kits/pickups/lock.ts",
            "scenes/kits/pickups/locked_door.prefab.json",
            "scenes/kits/pickups/pickup.ts",
            "tests/kit-pickups.png",
            "tests/kit-pickups.test.json",
        ]
    ),
    kit!(
        "platformer",
        [
            "scenes/kit-platformer.scene.json",
            "scenes/kits/platformer/move.ts",
            "scenes/kits/platformer/platformer.actions.json",
            "scenes/kits/platformer/platformer.ts",
            "scenes/kits/platformer/player.prefab.json",
            "tests/kit-platformer-buffer-late.inputs.json",
            "tests/kit-platformer-buffer-late.test.json",
            "tests/kit-platformer-buffer.inputs.json",
            "tests/kit-platformer-buffer.test.json",
            "tests/kit-platformer-coyote-late.inputs.json",
            "tests/kit-platformer-coyote-late.test.json",
            "tests/kit-platformer-coyote.inputs.json",
            "tests/kit-platformer-coyote.test.json",
            "tests/kit-platformer-dash.inputs.json",
            "tests/kit-platformer-dash.test.json",
            "tests/kit-platformer-jump.inputs.json",
            "tests/kit-platformer-jump.test.json",
            "tests/kit-platformer-run.inputs.json",
            "tests/kit-platformer-run.test.json",
            "tests/kit-platformer-wall-jump.test.json",
            "tests/kit-platformer-wall-slide.png",
            "tests/kit-platformer-wall-slide.test.json",
            "tests/kit-platformer-wall.inputs.json",
        ]
    ),
    kit!(
        "quests",
        [
            "scenes/kit-quests.scene.json",
            "scenes/kits/quests/demo.ts",
            "scenes/kits/quests/log.ts",
            "scenes/kits/quests/quests.ts",
            "scenes/kits/quests/tracker.prefab.json",
            "scenes/kits/quests/tracker.ts",
            "tests/kit-quests-mid.png",
            "tests/kit-quests-mid.test.json",
            "tests/kit-quests.test.json",
        ]
    ),
    kit!(
        "scoreboard",
        [
            "scenes/kit-scoreboard.scene.json",
            "scenes/kits/scoreboard/demo.ts",
            "scenes/kits/scoreboard/hud.ts",
            "scenes/kits/scoreboard/hud_lives.prefab.json",
            "scenes/kits/scoreboard/hud_score.prefab.json",
            "scenes/kits/scoreboard/hud_time.prefab.json",
            "scenes/kits/scoreboard/pauser.ts",
            "scenes/kits/scoreboard/rules.ts",
            "scenes/kits/scoreboard/scoreboard.ts",
            "tests/kit-scoreboard-320x180.png",
            "tests/kit-scoreboard-640.test.json",
            "tests/kit-scoreboard-640x360.png",
            "tests/kit-scoreboard-960.test.json",
            "tests/kit-scoreboard-960x540.png",
            "tests/kit-scoreboard.test.json",
        ]
    ),
    kit!(
        "spawners",
        [
            "scenes/kit-spawners.scene.json",
            "scenes/kits/spawners/shot.prefab.json",
            "scenes/kits/spawners/spawner.ts",
            "scenes/kits/spawners/spawner_body.ts",
            "tests/kit-spawners.png",
            "tests/kit-spawners.test.json",
        ]
    ),
    kit!(
        "topdown",
        [
            "scenes/kit-topdown.scene.json",
            "scenes/kits/topdown/player.prefab.json",
            "scenes/kits/topdown/topdown.actions.json",
            "scenes/kits/topdown/topdown.ts",
            "tests/kit-topdown-eight.inputs.json",
            "tests/kit-topdown-eight.test.json",
            "tests/kit-topdown-pad.inputs.json",
            "tests/kit-topdown-pad.test.json",
            "tests/kit-topdown-pointer.inputs.json",
            "tests/kit-topdown-pointer.test.json",
            "tests/kit-topdown.png",
        ]
    ),
    kit!(
        "weapons",
        [
            "scenes/kit-weapons-crowd.scene.json",
            "scenes/kit-weapons.scene.json",
            "scenes/kits/weapons/dummy.ts",
            "scenes/kits/weapons/trigger.ts",
            "scenes/kits/weapons/weapon.ts",
            "scenes/kits/weapons/weapon_body.ts",
            "scenes/kits/weapons/weapons.actions.json",
            "tests/kit-weapons-crowd.test.json",
            "tests/kit-weapons.inputs.json",
            "tests/kit-weapons.png",
            "tests/kit-weapons.test.json",
        ]
    ),
    kit!(
        "workers",
        [
            "scenes/kit-workers-crowd.scene.json",
            "scenes/kit-workers-out.scene.json",
            "scenes/kit-workers.scene.json",
            "scenes/kits/workers/board_body.ts",
            "scenes/kits/workers/taker.ts",
            "scenes/kits/workers/workers.ts",
            "tests/kit-workers-crowd.test.json",
            "tests/kit-workers-out.test.json",
            "tests/kit-workers.test.json",
        ]
    ),
];

/// Suffix of the newer kit file written beside a file the game edited.
pub const NEW_SUFFIX: &str = ".kit-new";

const MANIFEST: &str = "marionette.json";

impl Kit {
    /// The parsed `kit.json` (a compiled-in file; a test keeps it valid).
    pub fn manifest_json(&self) -> Value {
        serde_json::from_str(self.manifest).unwrap_or(Value::Null)
    }

    pub fn version(&self) -> u64 {
        self.manifest_json()["version"].as_u64().unwrap_or(0)
    }

    pub fn purpose(&self) -> String {
        self.manifest_json()["purpose"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    /// Where `kit.json` goes in a game: the kit's home folder.
    pub fn manifest_path(&self) -> String {
        format!("scenes/kits/{}/kit.json", self.name)
    }

    /// Every file the kit writes into a game, `kit.json` first.
    pub fn game_files(&self) -> Vec<(String, &'static [u8])> {
        let mut out = vec![(self.manifest_path(), self.manifest.as_bytes())];
        out.extend(self.files.iter().map(|f| (f.path.to_string(), f.bytes)));
        out
    }
}

pub fn find(name: &str) -> Result<&'static Kit, Errors> {
    ALL.iter().find(|k| k.name == name).ok_or_else(|| {
        let names: Vec<&str> = ALL.iter().map(|k| k.name).collect();
        Diagnostic::error(codes::UNKNOWN, format!("no kit named `{name}`"))
            .fix(format!("kits: {}", names.join(", ")))
            .into()
    })
}

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "kit_list",
            "Kits (tested gameplay parts) and the version added here, paged.",
            false,
            list,
        ),
        op("kit_info", "A kit's kit.json and its files.", false, info),
        op(
            "kit_add",
            "Copy a kit into the project. Again: updates untouched files, keeps edits (new \
             file beside, `.kit-new`).",
            true,
            add,
        ),
        op(
            "kit_status",
            "Added kits: files untouched, edited or missing.",
            false,
            status,
        ),
    ]
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListInput {
    /// Project folder relative to the root (default: the root).
    pub path: Option<String>,
    /// Where the page starts (`next_offset` of the page before).
    #[serde(default)]
    pub offset: usize,
}

#[derive(Clone, Serialize, JsonSchema)]
pub struct KitRow {
    pub name: String,
    pub version: u64,
    pub purpose: String,
    /// Version added to this project, when it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct ListOutput {
    pub kits: Vec<KitRow>,
    pub total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NameInput {
    pub name: String,
    /// Project folder relative to the root (default: the root).
    pub path: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct InfoOutput {
    pub name: String,
    #[schemars(with = "Value")]
    pub kit: Value,
    /// Paths kit_add writes, relative to the project folder.
    pub files: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct Kept {
    pub file: String,
    /// The kit's newer version of the file.
    pub beside: String,
}

#[derive(Serialize, JsonSchema)]
pub struct AddOutput {
    pub name: String,
    pub version: u64,
    /// Files written (new, or untouched since the last add).
    pub written: Vec<String>,
    /// Files already the same as the kit's.
    pub unchanged: Vec<String>,
    /// Edited files left alone, with the kit's version written beside them.
    pub kept: Vec<Kept>,
    /// Next step for the agent.
    pub next: String,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct StatusInput {
    /// One kit (default: every kit added).
    pub name: Option<String>,
    /// Project folder relative to the root (default: the root).
    pub path: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct FileState {
    pub path: String,
    /// `untouched`, `edited` or `missing`.
    pub state: &'static str,
    /// A newer kit file waits beside it (`<path>.kit-new`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub newer_beside: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct KitStatus {
    pub name: String,
    pub added: u64,
    /// Version in this build (0 when the build does not have the kit any more).
    pub available: u64,
    pub files: Vec<FileState>,
}

#[derive(Serialize, JsonSchema)]
pub struct StatusOutput {
    pub kits: Vec<KitStatus>,
}

/// `dir/rel` as a project path: `rel` alone when `dir` is the root.
fn joined(dir: &str, rel: &str) -> String {
    let dir = dir.trim_end_matches(['/', '\\']);
    if dir.is_empty() || dir == "." {
        rel.to_string()
    } else {
        format!("{dir}/{rel}")
    }
}

/// The project's `marionette.json`, which must exist.
fn read_manifest(agent: &Agent, dir: &str) -> Result<Value, Errors> {
    let shown = joined(dir, MANIFEST);
    let path = agent.resolve(&shown)?;
    if !path.is_file() {
        return Err(Diagnostic::error(
            codes::NO_PROJECT,
            format!("`{shown}` does not exist, so this is not a game project"),
        )
        .fix("make one with project_init or game_make, or pass `path`")
        .into());
    }
    let text = read_text(&path, &shown)?;
    serde_json::from_str(&text).map_err(|e| {
        Diagnostic::error(
            crate::codes::BAD_INPUT,
            format!("`{shown}` is not valid JSON: {e}"),
        )
        .file(shown)
        .into()
    })
}

/// The `kits` record of a project manifest: name to `{version, files: {path: sha256}}`.
fn record(manifest: &Value) -> Option<&Map<String, Value>> {
    manifest.get("kits").and_then(Value::as_object)
}

fn list(agent: &mut Agent, input: ListInput) -> Result<ListOutput, Errors> {
    // A folder that is not a project lists kits without the `added` column.
    let manifest = read_manifest(agent, input.path.as_deref().unwrap_or("")).ok();
    let added = manifest.as_ref().and_then(record);
    let rows = ALL
        .iter()
        .map(|k| KitRow {
            name: k.name.to_string(),
            version: k.version(),
            purpose: k.purpose(),
            added: added
                .and_then(|r| r.get(k.name))
                .and_then(|v| v["version"].as_u64()),
        })
        .collect();
    Ok(list_page(rows, input.offset))
}

/// One page of `rows` (package AI-11): the kit list grows with every kit, so it is paged by
/// bytes like the other listings (`crate::page`).
fn list_page(rows: Vec<KitRow>, offset: usize) -> ListOutput {
    let (kits, next_offset) = crate::page(&rows, offset, None);
    ListOutput {
        kits,
        total: rows.len(),
        next_offset,
    }
}

fn info(_: &mut Agent, input: NameInput) -> Result<InfoOutput, Errors> {
    let kit = find(&input.name)?;
    Ok(InfoOutput {
        name: kit.name.to_string(),
        kit: kit.manifest_json(),
        files: kit.game_files().into_iter().map(|(p, _)| p).collect(),
    })
}

/// The bytes of a project file, or `None` when it does not exist or cannot be read.
fn existing(agent: &Agent, rel: &str) -> Option<Vec<u8>> {
    agent.resolve(rel).ok().and_then(|p| std::fs::read(p).ok())
}

fn add(agent: &mut Agent, input: NameInput) -> Result<AddOutput, Errors> {
    let kit = find(&input.name)?;
    let dir = input.path.unwrap_or_default();
    install(agent, &dir, kit.name, kit.version(), &kit.game_files())
}

/// Writes `files` (game path, bytes) of kit `name` into the project at `dir` and records
/// them. A file is written when it is missing or still has the hash recorded when it was
/// added; a file that differs from both the record and the new bytes is the game's edit and
/// stays, with the new bytes beside it. The record keeps, per file, the hash of the kit's
/// bytes the game last took, so an edit stays visible to `kit_status` after an update.
pub(crate) fn install(
    agent: &Agent,
    dir: &str,
    name: &str,
    version: u64,
    files: &[(String, &[u8])],
) -> Result<AddOutput, Errors> {
    let mut manifest = read_manifest(agent, dir)?;
    let old: Map<String, Value> = record(&manifest)
        .and_then(|r| r.get(name))
        .and_then(|k| k.get("files"))
        .and_then(Value::as_object)
        .cloned() // a small map read before the manifest is changed below
        .unwrap_or_default();
    let mut hashes = Map::new();
    let (mut written, mut unchanged, mut kept) = (Vec::new(), Vec::new(), Vec::new());
    for (rel, bytes) in files {
        let shown = joined(dir, rel);
        let new_hash = sha256_hex(bytes);
        let recorded = old.get(rel.as_str()).and_then(Value::as_str);
        match existing(agent, &shown) {
            Some(have) if have.as_slice() == *bytes => {
                unchanged.push(shown);
                hashes.insert(rel.clone(), Value::String(new_hash));
            }
            Some(have) if recorded != Some(sha256_hex(&have).as_str()) => {
                // The game's own version (edited, or a file the kit did not write): keep it.
                // An edit of an unchanged kit file needs nothing beside it.
                if recorded != Some(new_hash.as_str()) {
                    let beside = format!("{shown}{NEW_SUFFIX}");
                    agent.write_file(&beside, bytes)?;
                    kept.push(Kept { file: shown, beside });
                }
                // Null: the kit never wrote this file, so no later version of it counts as
                // untouched (decision 0772).
                hashes.insert(
                    rel.clone(),
                    recorded.map_or(Value::Null, |r| Value::String(r.to_string())),
                );
            }
            _ => {
                agent.write_file(&shown, bytes)?;
                written.push(shown);
                hashes.insert(rel.clone(), Value::String(new_hash));
            }
        }
    }
    let entry = json!({ "version": version, "files": hashes });
    if !manifest.is_object() {
        manifest = json!({});
    }
    if let Some(m) = manifest.as_object_mut() {
        let kits = m.entry("kits").or_insert_with(|| json!({}));
        if !kits.is_object() {
            *kits = json!({});
        }
        if let Some(k) = kits.as_object_mut() {
            k.insert(name.to_string(), entry);
        }
    }
    agent.write_file(&joined(dir, MANIFEST), crate::json_text(&manifest)?.as_bytes())?;
    let next = if kept.is_empty() {
        format!(
            "read scenes/kits/{name}/kit.json; place its prefabs with prefab_instantiate; check with test_run"
        )
    } else {
        "merge each `.kit-new` file into the edited file by hand, then delete it".to_string()
    };
    Ok(AddOutput {
        name: name.to_string(),
        version,
        written,
        unchanged,
        kept,
        next,
    })
}

fn status(agent: &mut Agent, input: StatusInput) -> Result<StatusOutput, Errors> {
    let dir = input.path.unwrap_or_default();
    let manifest = read_manifest(agent, &dir)?;
    let empty = Map::new();
    let added = record(&manifest).unwrap_or(&empty);
    if let Some(n) = &input.name
        && !added.contains_key(n)
    {
        find(n)?;
        return Err(Diagnostic::error(
            crate::codes::NOT_FOUND,
            format!("kit `{n}` was not added to this project"),
        )
        .fix(format!("kit_add with name `{n}`"))
        .into());
    }
    let mut kits = Vec::new();
    for (name, entry) in added {
        if input.name.as_ref().is_some_and(|n| n != name) {
            continue;
        }
        let mut files = Vec::new();
        if let Some(map) = entry.get("files").and_then(Value::as_object) {
            for (rel, hash) in map {
                let shown = joined(&dir, rel);
                let state = match existing(agent, &shown) {
                    None => "missing",
                    Some(b) if Some(sha256_hex(&b).as_str()) == hash.as_str() => "untouched",
                    Some(_) => "edited",
                };
                let newer_beside = agent
                    .resolve(&format!("{shown}{NEW_SUFFIX}"))
                    .is_ok_and(|p| p.is_file());
                files.push(FileState {
                    path: shown,
                    state,
                    newer_beside,
                });
            }
        }
        kits.push(KitStatus {
            name: name.clone(),
            added: entry["version"].as_u64().unwrap_or(0),
            available: find(name).map_or(0, Kit::version),
            files,
        });
    }
    Ok(StatusOutput { kits })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sproutyard-kits-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join(MANIFEST),
            "{\"format\":\"marionette.project\",\"version\":1,\"name\":\"t\"}",
        )
        .unwrap();
        d
    }

    /// Twice today's kits answer in 2 KB (package AI-11), and so does every page of twenty
    /// times as many; paging reaches every kit.
    #[test]
    fn many_kits_keep_the_list_under_2kb() {
        for times in [2, 20] {
            let rows = || {
                (0..times).flat_map(|i| {
                    ALL.iter().map(move |k| KitRow {
                        name: format!("{}{i}", k.name),
                        version: k.version(),
                        purpose: k.purpose(),
                        added: Some(1),
                    })
                })
            };
            let mut seen = 0;
            let mut offset = Some(0);
            while let Some(o) = offset {
                let page = list_page(rows().collect(), o);
                let bytes = serde_json::to_string(&page).unwrap().len();
                assert!(bytes <= 2048, "{times}x page at {o}: {bytes} bytes");
                assert_eq!(page.total, times * ALL.len());
                seen += page.kits.len();
                offset = page.next_offset;
            }
            assert_eq!(seen, times * ALL.len());
        }
    }

    #[test]
    fn an_update_replaces_untouched_files_and_keeps_edits() {
        let d = project("update");
        let agent = Agent::new(&d, false);
        let v1: Vec<(String, &[u8])> = vec![
            ("scenes/kits/k/a.ts".into(), b"a1"),
            ("scenes/kits/k/b.ts".into(), b"b1"),
            ("scenes/kits/k/c.ts".into(), b"c1"),
        ];
        let out = install(&agent, "", "k", 1, &v1).unwrap();
        assert_eq!(out.written.len(), 3);
        // The game edits a and c; the kit's version 2 changes a and b, not c.
        std::fs::write(d.join("scenes/kits/k/a.ts"), "mine").unwrap();
        std::fs::write(d.join("scenes/kits/k/c.ts"), "mine too").unwrap();
        let v2: Vec<(String, &[u8])> = vec![
            ("scenes/kits/k/a.ts".into(), b"a2"),
            ("scenes/kits/k/b.ts".into(), b"b2"),
            ("scenes/kits/k/c.ts".into(), b"c1"),
            ("scenes/kits/k/d.ts".into(), b"d2"),
        ];
        let out = install(&agent, "", "k", 2, &v2).unwrap();
        assert_eq!(out.written, ["scenes/kits/k/b.ts", "scenes/kits/k/d.ts"]);
        assert_eq!(out.kept.len(), 1, "only a has a newer kit version");
        assert_eq!(out.kept[0].beside, "scenes/kits/k/a.ts.kit-new");
        let read = |p: &str| std::fs::read_to_string(d.join(p)).unwrap();
        assert_eq!(read("scenes/kits/k/a.ts"), "mine");
        assert_eq!(read("scenes/kits/k/a.ts.kit-new"), "a2");
        assert_eq!(read("scenes/kits/k/b.ts"), "b2");
        assert_eq!(read("scenes/kits/k/c.ts"), "mine too");
        // The edits stay edits for kit_status after the update.
        let manifest = read_manifest(&agent, "").unwrap();
        let files = &manifest["kits"]["k"]["files"];
        assert_eq!(files["scenes/kits/k/a.ts"], sha256_hex(b"a1"));
        assert_eq!(files["scenes/kits/k/c.ts"], sha256_hex(b"c1"));
        assert_eq!(manifest["kits"]["k"]["version"], 2);
        assert_eq!(manifest["name"], "t", "other manifest fields stay");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_the_kit_did_not_write_is_never_overwritten() {
        let d = project("foreign");
        std::fs::create_dir_all(d.join("tests")).unwrap();
        std::fs::write(d.join("tests/t.test.json"), "game's own").unwrap();
        let agent = Agent::new(&d, false);
        let files: Vec<(String, &[u8])> = vec![("tests/t.test.json".into(), b"kit's")];
        let out = install(&agent, "", "k", 1, &files).unwrap();
        assert_eq!(out.kept.len(), 1);
        assert_eq!(
            std::fs::read_to_string(d.join("tests/t.test.json")).unwrap(),
            "game's own"
        );
        // Adding again is how a kit is updated: the file is still the game's.
        for version in 2..4 {
            let out = install(&agent, "", "k", version, &files).unwrap();
            assert!(out.written.is_empty(), "{:?}", out.written);
            assert_eq!(
                std::fs::read_to_string(d.join("tests/t.test.json")).unwrap(),
                "game's own"
            );
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}

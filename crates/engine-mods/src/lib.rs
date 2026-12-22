//! Mods (decisions 0619 and 0620, roadmap package SHP-7).
//!
//! A mod is a folder with a manifest (`mod.json`, [`manifest`]) whose files are laid over a
//! game's files: a file the game does not have is added (a new level, prefab, script, picture),
//! a file it has is replaced where the game allows it. A game takes mods only when its
//! `marionette.json` says so ([`GameRules`]); each player enables them in the settings key
//! `mods`, whose order is the load order (bottom first, the last one wins).
//!
//! What a mod may hold is checked before anything is laid ([`check`]): no native code (a
//! library or program for the machine is refused with [`codes::NATIVE_CODE`]), no links, no
//! WebAssembly that imports anything outside the job sandbox, bounded size. Code in a mod runs
//! only where the engine already sandboxes code: scripts (no files, no clock, a work budget
//! per call) and job TypeScript compiled to WebAssembly (no imports but math and noise, a time
//! limit per call). While mods are laid, the file layer confines every read to the game's own
//! folder ([`engine_host::files::lay_mods`]), so no name in a mod reaches another file.
//!
//! The active set has a content id ([`ModSet::content`]): empty without mods, so sessions of
//! unmodded games are unchanged; peers whose ids differ are refused (decision 0620).
//!
//! Layering is the whole loader: a mod's file is found under the game folder's name, so every
//! loader reads it without knowing mods exist. Decision 0625 (SHP-11) adds to it: the load
//! order is computed from the manifests' rules and ids, never from the player's list
//! ([`order`]); a pack may patch single fields of the game's data files ([`patch`]), which
//! are then checked against the game's shapes ([`schema`]) and laid as one more folder on top;
//! and [`ModSet::conflicts`] names every field or file two packs both change and which wins.
//!
//! A mod may also ship as one pack file, `<id>.pack` beside the folders (decision 0629,
//! operation `mods_pack` writes one): it is checked as a folder is, keeps the same hash and
//! content id, and is laid whole ([`Source::Pack`]), never unpacked.
//!
//! Nothing here runs per tick: all of it happens once, before the game loads.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]
// Refusals are `Diagnostic`s returned by value, as in engine-jobs-ts; they happen once, before
// the game loads, and carry what a player or agent needs, so their size does not matter.
#![allow(clippy::result_large_err)]

pub mod check;
pub mod manifest;
pub mod order;
pub mod patch;
pub mod schema;

use engine_core::Diagnostic;
use engine_host::files::{self, Layer};
use engine_host::pack::{Kind, Pack};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use manifest::{FORMAT, MANIFEST, Manifest};

/// Stable error codes (never reused for another meaning).
pub mod codes {
    /// The game's `marionette.json` has a malformed `mods` section.
    pub const RULES: &str = "mods.rules";
    /// Mods are enabled, but the game takes none (no `mods` in its `marionette.json`).
    pub const OFF: &str = "mods.off";
    /// No installed mod has this id.
    pub const MISSING: &str = "mods.missing";
    /// The same mod is enabled twice, or more mods than [`super::MAX_MODS`].
    pub const LIST: &str = "mods.list";
    /// `mod.json` is missing, not JSON, or its id does not fit or match its folder.
    pub const MANIFEST: &str = "mods.manifest";
    /// The mod holds native code: a library or program for the machine.
    pub const NATIVE_CODE: &str = "mods.native_code";
    /// The mod holds a WebAssembly module that imports something outside the job sandbox, or
    /// one that cannot be read.
    pub const WASM_IMPORT: &str = "mods.wasm_import";
    /// The mod holds a symbolic link (or another file that is not a plain file or folder).
    pub const LINK: &str = "mods.link";
    /// The mod is over a size bound (files, bytes, folder depth).
    pub const TOO_BIG: &str = "mods.too_big";
    /// The mod replaces a game file the game does not let mods replace.
    pub const REPLACE: &str = "mods.replace_refused";
    /// The mod holds a file only the game may hold (`marionette.json`, `game.package.json`).
    pub const RESERVED: &str = "mods.reserved_file";
    /// A file the mod names lies outside the game's files (the file layer's refusal while
    /// mods are laid starts with this code).
    pub const OUTSIDE: &str = "mods.outside";
    /// A pack another active pack needs is not active (not enabled, missing or refused).
    pub const NEEDS: &str = "mods.needs";
    /// Packs whose `needs` and `after` rules form a loop (or wait on one).
    pub const CYCLE: &str = "mods.cycle";
    /// The pack does not fit this game's version (its `game_versions`).
    pub const GAME_VERSION: &str = "mods.game_version";
    /// A patch file that does not read, targets a file the game does not let packs patch,
    /// does not fit the file, or leaves it outside the game's shape for it.
    pub const PATCH: &str = "mods.patch";
    /// A scene, prefab or other JSON file of the pack that does not read as one.
    pub const BAD_FILE: &str = "mods.bad_file";
    /// A mod pack file (decision 0629) that does not open, is damaged, is not named after its
    /// id, or holds more than files.
    pub const PACK: &str = "mods.pack";
}

/// Mods enabled at once, at most.
pub const MAX_MODS: usize = 32;
/// Files in one mod, at most.
pub const MAX_FILES: usize = 4096;
/// Bytes in one mod, at most (512 MiB).
pub const MAX_BYTES: u64 = 512 << 20;
/// Folder depth in one mod, at most.
pub const MAX_DEPTH: usize = 16;
/// The settings key that lists the enabled mods, in load order.
pub const SETTINGS_KEY: &str = "mods";
/// The folder, in a game folder or a player's data folder, that holds installed mods.
pub const FOLDER: &str = "mods";
/// The extension of a mod shipped as one pack file, `<id>.pack` (decision 0629).
pub const PACK_EXT: &str = "pack";
/// A pack's notes for people, at its top: hashed with its files, but never counted as
/// replacing a game file or as a conflict between packs (decision 0625).
pub const NOTES: &[&str] = &["LICENSE.md", "README.md"];
/// Files only the game may hold: a mod that has one is refused.
pub const RESERVED: &[&str] = &["marionette.json", "game.package.json"];

/// What a game lets mods do: its `marionette.json` `mods` section,
/// `{"replace": ["assets/", "scenes/levels/one.scene.json"], "tables": ["data/"]}`. Without
/// the section the game takes no mods.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GameRules {
    /// The game takes mods.
    pub on: bool,
    /// Game files mods may replace: a name, or a folder ending in `/` for all below it.
    /// Adding a file the game does not have is always allowed.
    pub replace: Vec<String>,
    /// Game JSON files packs may patch field by field (decision 0625), named the same way.
    pub tables: Vec<String>,
    /// The game's version text that `game_versions` is matched against: `package.version_name`,
    /// else the project's `version` as `N.0.0` (as packaging names it).
    pub version: String,
}

/// Whether `name` is one of `list`: equal to an entry, or below one that ends in `/`.
fn listed(list: &[String], name: &str) -> bool {
    list.iter()
        .any(|r| name == r || (r.ends_with('/') && name.starts_with(r.as_str())))
}

impl GameRules {
    /// The rules in a project's `marionette.json` (parsed).
    pub fn from_project(project: &Value) -> Result<Self, Diagnostic> {
        let Some(section) = project.get(SETTINGS_KEY) else {
            return Ok(Self::default());
        };
        let bad = |m: &str| {
            Diagnostic::error(codes::RULES, format!("marionette.json `mods`: {m}"))
                .file("marionette.json")
                .fix("write \"mods\": {\"replace\": [\"assets/\"]} (an empty list: mods only add files)")
        };
        let Some(section) = section.as_object() else {
            return Err(bad("must be an object"));
        };
        let names = |key: &str| -> Result<Vec<String>, Diagnostic> {
            let mut out = Vec::new();
            match section.get(key) {
                None => {}
                Some(Value::Array(list)) => {
                    for v in list {
                        let Some(s) = v.as_str().filter(|s| check::relative_name(s)) else {
                            return Err(bad(&format!("`{key}` holds names relative to the game folder")));
                        };
                        out.push(s.to_string());
                    }
                }
                Some(_) => return Err(bad(&format!("`{key}` must be a list of names"))),
            }
            Ok(out)
        };
        let version = match (
            project["package"]["version_name"].as_str(),
            project["version"].as_u64(),
        ) {
            (Some(name), _) => name.to_string(),
            (None, Some(n)) => format!("{n}.0.0"),
            (None, None) => String::new(),
        };
        Ok(Self {
            on: true,
            replace: names("replace")?,
            tables: names("tables")?,
            version,
        })
    }

    /// The rules of the game in `game` (its `marionette.json`; none: no mods).
    pub fn read(game: &Path) -> Result<Self, Diagnostic> {
        let file = game.join("marionette.json");
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => {
                return Err(
                    Diagnostic::error(codes::RULES, format!("cannot read marionette.json: {e}"))
                        .file("marionette.json"),
                );
            }
        };
        let v: Value = serde_json::from_str(&text).map_err(|e| {
            Diagnostic::error(codes::RULES, format!("marionette.json is not JSON: {e}"))
                .file("marionette.json")
        })?;
        Self::from_project(&v)
    }

    /// Whether a mod may replace the game file `name`.
    pub fn may_replace(&self, name: &str) -> bool {
        listed(&self.replace, name)
    }

    /// Whether a pack may patch the game file `name` (decision 0625).
    pub fn may_patch(&self, name: &str) -> bool {
        listed(&self.tables, name)
    }
}

/// Where an active mod's files are read from.
#[derive(Clone)]
pub enum Source {
    /// Its folder, [`ActiveMod::folder`].
    Folder,
    /// The pack file [`ActiveMod::folder`] names, opened once when it was checked: the bytes
    /// checked are the bytes laid (decision 0629). Shared with the file layer while laid.
    Pack(Arc<Pack>),
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::Folder => f.write_str("Folder"),
            Source::Pack(p) => write!(f, "Pack({})", p.label().display()),
        }
    }
}

impl PartialEq for Source {
    /// Two packs are the same source when they are the same file.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Source::Folder, Source::Folder) => true,
            (Source::Pack(a), Source::Pack(b)) => a.label() == b.label(),
            _ => false,
        }
    }
}

/// One active mod.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveMod {
    pub manifest: Manifest,
    /// The mod's folder, or its pack file (`<id>.pack`, decision 0629).
    pub folder: PathBuf,
    /// Whether [`Self::folder`] is a folder or a pack, and the opened pack.
    pub source: Source,
    /// The mod's files relative to its folder (`/` separators), sorted; `mod.json` not
    /// included.
    pub files: Vec<String>,
    /// Of `files`, the ones that replace a game file (the rest are added, or are patches).
    pub replaces: Vec<String>,
    /// Its patch files (`patches/...`, sorted by name) and what each says.
    pub patches: Vec<(String, patch::Patch)>,
    /// SHA-256 of the mod's names and bytes (hex).
    pub hash: String,
}

impl ActiveMod {
    /// The bytes of the mod's file `rel` (relative to the mod, `/` separators).
    pub fn read(&self, rel: &str) -> std::io::Result<Vec<u8>> {
        match &self.source {
            Source::Folder => std::fs::read(self.folder.join(rel)),
            Source::Pack(p) => match p.find(Kind::File, rel) {
                Some(e) => p.read(e),
                None => Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("{rel} is not in {}", p.label().display()),
                )),
            },
        }
    }

    /// The mod as the file layer lays it.
    pub fn layer(&self) -> Layer {
        match &self.source {
            Source::Folder => Layer::Folder(self.folder.clone()),
            Source::Pack(p) => Layer::Pack(Arc::clone(p)),
        }
    }

    /// Whether the mod is a pack file.
    pub fn is_pack(&self) -> bool {
        matches!(self.source, Source::Pack(_))
    }
}

/// Two or more active packs change the same game file or the same field of one; the last in
/// load order wins (decision 0625).
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// The game file, relative to the game folder.
    pub file: String,
    /// The field, as the patches wrote its path; empty when packs hold the whole file.
    pub path: String,
    /// The packs, in load order: the last one wins.
    pub packs: Vec<String>,
}

impl Conflict {
    /// The pack whose change is used.
    pub fn winner(&self) -> &str {
        self.packs.last().map_or("", String::as_str)
    }
}

/// A game file as the packs' patches left it, laid over everything else.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// Relative to the game folder.
    pub file: String,
    /// The file's new text (JSON).
    pub bytes: Vec<u8>,
}

/// The mods a player enabled, checked and in load order, and the ones refused.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModSet {
    /// The game folder they are laid over.
    pub game: PathBuf,
    /// Bottom first: a later mod's file wins over an earlier one's.
    pub active: Vec<ActiveMod>,
    /// Why each refused mod was refused (one diagnostic each); the game starts without it.
    pub refused: Vec<Diagnostic>,
    /// Files and fields more than one active pack changes, and which pack wins.
    pub conflicts: Vec<Conflict>,
    /// Game files the active packs patched, as they end up.
    pub tables: Vec<Table>,
}

impl ModSet {
    /// Checks the mods `enabled` (ids) for the game in `game`, looking for each in the folders
    /// `search` in turn (`<folder>/<id>/mod.json`), puts them in load order ([`order`]) and
    /// applies their patches. Nothing is laid. A mod that cannot be used is refused with one
    /// diagnostic and the rest go on.
    pub fn resolve(game: &Path, rules: &GameRules, enabled: &[String], search: &[PathBuf]) -> Self {
        let mut set = Self {
            game: game.to_path_buf(),
            ..Self::default()
        };
        if enabled.is_empty() {
            return set;
        }
        if !rules.on {
            set.refused.push(
                Diagnostic::error(
                    codes::OFF,
                    format!("{} mods are enabled, but this game takes no mods", enabled.len()),
                )
                .fix("the game opts in with a `mods` section in its marionette.json"),
            );
            return set;
        }
        let mut found: Vec<ActiveMod> = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        for id in enabled {
            if seen.contains(&id.as_str()) {
                set.refused.push(Diagnostic::error(
                    codes::LIST,
                    format!("mod `{id}` is enabled twice; the first one is used"),
                ));
                continue;
            }
            seen.push(id);
            if found.len() >= MAX_MODS {
                set.refused.push(Diagnostic::error(
                    codes::LIST,
                    format!("mod `{id}`: more than {MAX_MODS} mods are enabled"),
                ));
                continue;
            }
            match find(id, search) {
                Some(folder) => match check::check(game, rules, id, &folder) {
                    Ok(m) => found.push(m),
                    Err(d) => set.refused.push(d),
                },
                None => set.refused.push(
                    Diagnostic::error(codes::MISSING, format!("mod `{id}` is not installed"))
                        .fix("put the mod's folder (with its mod.json) in a `mods` folder"),
                ),
            }
        }
        found.retain(|m| {
            let fits = m.manifest.game_versions.is_empty()
                || m.manifest
                    .game_versions
                    .iter()
                    .any(|v| manifest::version_fits(&rules.version, v));
            if !fits {
                set.refused.push(
                    Diagnostic::error(
                        codes::GAME_VERSION,
                        format!(
                            "pack `{}` is refused: it fits game versions {}, this game is `{}`",
                            m.manifest.id,
                            m.manifest.game_versions.join(", "),
                            rules.version
                        ),
                    )
                    .file(format!("{}/{MANIFEST}", m.manifest.id))
                    .fix("use a version of the pack made for this game version"),
                );
            }
            fits
        });
        let ordered = order::order(found, &mut set.refused);
        apply_packs(&mut set, ordered);
        set
    }

    /// The content id peers compare (decision 0620): empty without active mods, else
    /// `mods1:` and the SHA-256 of every active mod's id and hash in load order.
    pub fn content(&self) -> String {
        if self.active.is_empty() {
            return String::new();
        }
        let mut h = Sha256::new();
        for m in &self.active {
            h.update(m.manifest.id.as_bytes());
            h.update(b"\n");
            h.update(m.hash.as_bytes());
            h.update(b"\n");
        }
        format!("mods1:{}", hex(&h.finalize()))
    }

    /// The active mods' ids in load order.
    pub fn ids(&self) -> Vec<&str> {
        self.active.iter().map(|m| m.manifest.id.as_str()).collect()
    }

    /// The active packs as a save records them (decision 0625): `id@version`, or `id` for a
    /// pack without a version, in load order.
    pub fn pack_entries(&self) -> Vec<String> {
        self.active
            .iter()
            .map(|m| {
                if m.manifest.version.is_empty() {
                    m.manifest.id.clone()
                } else {
                    format!("{}@{}", m.manifest.id, m.manifest.version)
                }
            })
            .collect()
    }

    /// The report for the player's settings screen, as `{setting:<key>}` labels:
    /// `mods.active`, `mods.conflicts`, `mods.refused` (each `none` when empty).
    pub fn report_labels(&self) -> Vec<(String, String)> {
        let join = |items: Vec<String>| {
            let total = items.len();
            let mut text = items.into_iter().take(REPORT_ROWS).collect::<Vec<_>>().join("; ");
            if total > REPORT_ROWS {
                text.push_str(&format!("; and {} more", total - REPORT_ROWS));
            }
            if text.is_empty() { "none".to_string() } else { text }
        };
        let active = self
            .active
            .iter()
            .map(|m| {
                if m.manifest.version.is_empty() {
                    m.manifest.title.clone()
                } else {
                    format!("{} {}", m.manifest.title, m.manifest.version)
                }
            })
            .collect();
        let conflicts = self.conflicts.iter().map(Conflict::line).collect();
        let refused = self
            .refused
            .iter()
            .map(|d| format!("{} ({})", d.message, d.code))
            .collect();
        vec![
            ("mods.active".to_string(), join(active)),
            ("mods.conflicts".to_string(), join(conflicts)),
            ("mods.refused".to_string(), join(refused)),
        ]
    }

    /// Lays the active mods over the game folder, then the tables their patches changed, and
    /// confines reads to the game folder until the returned guard is dropped. Records the set
    /// for saves and the settings screen ([`engine_host::packs`]). Without active mods nothing
    /// is laid and nothing is confined.
    pub fn lay(&self) -> std::io::Result<Laid> {
        let mut layers: Vec<Layer> = self.active.iter().map(ActiveMod::layer).collect();
        if layers.is_empty() {
            engine_host::packs::set(Vec::new(), Vec::new());
            return Ok(Laid {
                game: None,
                patched: None,
            });
        }
        let patched = if self.tables.is_empty() {
            None
        } else {
            let dir = engine_host::temp_dir("mods-patched")?;
            for t in &self.tables {
                let to = dir.path().join(&t.file);
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&to, &t.bytes)?;
            }
            layers.push(Layer::Folder(dir.path().to_path_buf()));
            Some(dir)
        };
        engine_host::files::lay_mod_layers(&self.game, &layers)?;
        engine_host::packs::set(self.pack_entries(), self.report_labels());
        Ok(Laid {
            game: Some(self.game.clone()),
            patched,
        })
    }
}

/// Lines of each list in the settings screen's report, at most.
const REPORT_ROWS: usize = 8;

impl Conflict {
    /// One line for people: `scenes/main.scene.json /entities/id=5/x: b wins over a`.
    pub fn line(&self) -> String {
        let losers: Vec<&str> = self.packs[..self.packs.len().saturating_sub(1)]
            .iter()
            .map(String::as_str)
            .collect();
        let place = if self.path.is_empty() {
            self.file.clone()
        } else {
            format!("{} {}", self.file, self.path)
        };
        format!("{place}: {} wins over {}", self.winner(), losers.join(", "))
    }
}

/// Mods laid over a game folder; dropping it takes them off (and ends the confinement).
#[derive(Debug)]
pub struct Laid {
    game: Option<PathBuf>,
    /// The folder of patched tables, removed when the mods are taken off.
    patched: Option<engine_host::TempDir>,
}

impl Laid {
    /// Leaves the mods laid for the rest of the process (a packaged game that plays until it
    /// exits).
    pub fn keep(mut self) {
        self.game = None;
        if let Some(dir) = self.patched.take() {
            // The patched tables must outlive this guard. The folder is in the process's run
            // folder, which `engine_host::shutdown` (or the next start's sweep) removes.
            std::mem::forget(dir);
        }
    }
}

impl Drop for Laid {
    fn drop(&mut self) {
        if let Some(game) = self.game.take() {
            // Taking layers off cannot fail: an empty list checks no folder.
            let _ = engine_host::files::lay_mods(&game, &[]);
            engine_host::packs::set(Vec::new(), Vec::new());
        }
    }
}

/// Builds the patched tables in load order and keeps the packs whose patches fit (decision
/// 0625). For each pack in turn: a table it holds as a whole file starts over from its file;
/// then its patches apply to the tables as the packs before it left them; then each table it
/// changed must still read as what it is (scene, prefab) or fit the game's shape for it. A
/// pack that fails is refused, the tables stay as they were, and so is every later pack that
/// needs it. Then the conflicts are named.
fn apply_packs(set: &mut ModSet, ordered: Vec<ActiveMod>) {
    let mut tables: BTreeMap<String, Value> = BTreeMap::new();
    // (file, field) -> packs that changed it, in load order.
    let mut touched: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for m in ordered {
        let id = m.manifest.id.clone();
        if let Some(need) = m
            .manifest
            .needs
            .iter()
            .find(|n| !set.active.iter().any(|a| a.manifest.id == **n))
        {
            set.refused.push(order::needs_refusal(&id, need));
            continue;
        }
        match patch_one(&set.game, &set.active, &tables, &m) {
            Ok((work, keys)) => {
                for (file, value) in work {
                    tables.insert(file, value);
                }
                for key in keys {
                    let packs = touched.entry(key).or_default();
                    if packs.last() != Some(&id) {
                        packs.push(id.clone());
                    }
                }
                set.active.push(m);
            }
            Err(d) => set.refused.push(d),
        }
    }
    // Whole files held by more than one pack.
    let mut holders: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for m in &set.active {
        for f in m
            .files
            .iter()
            .filter(|f| !f.starts_with(patch::FOLDER) && !NOTES.contains(&f.as_str()))
        {
            holders.entry(f.as_str()).or_default().push(m.manifest.id.clone());
        }
    }
    for (file, packs) in holders {
        touched
            .entry((file.to_string(), String::new()))
            .or_default()
            .extend(packs);
    }
    set.conflicts = touched
        .into_iter()
        .filter(|(_, packs)| packs.len() > 1)
        .map(|((file, path), mut packs)| {
            // Load order, so the last one is the winner.
            packs.sort_by_key(|p| set.active.iter().position(|a| a.manifest.id == *p));
            packs.dedup();
            Conflict { file, path, packs }
        })
        .filter(|c| c.packs.len() > 1)
        .collect();
    set.tables = tables
        .into_iter()
        .filter_map(|(file, value)| {
            serde_json::to_vec_pretty(&value)
                .ok()
                .map(|bytes| Table { file, bytes })
        })
        .collect();
}

/// The tables one pack changes (new values, by file) and the (file, field) keys it touched;
/// or why it is refused.
type PackChanges = (BTreeMap<String, Value>, Vec<(String, String)>);

/// Applies one pack's files and patches to copies of the tables it touches.
fn patch_one(
    game: &Path,
    below: &[ActiveMod],
    tables: &BTreeMap<String, Value>,
    m: &ActiveMod,
) -> Result<PackChanges, Diagnostic> {
    let id = &m.manifest.id;
    let refuse = |file: &str, msg: String| {
        Diagnostic::error(codes::PATCH, format!("pack `{id}` is refused: {msg}")).file(format!("{id}/{file}"))
    };
    // Copies: a pack that fails half way must leave the tables as they were.
    let mut work: BTreeMap<String, Value> = BTreeMap::new();
    let mut keys: Vec<(String, String)> = Vec::new();
    for f in m.files.iter().filter(|f| tables.contains_key(*f)) {
        let v = read_mod_json(m, f).map_err(|e| refuse(f, e))?;
        work.insert(f.clone(), v);
        keys.push((f.clone(), String::new()));
    }
    for (file, p) in &m.patches {
        if !work.contains_key(&p.file) {
            let base = match tables.get(&p.file) {
                // A copy, as above.
                Some(v) => v.clone(),
                None => base_of(game, below, &p.file).map_err(|e| refuse(file, e))?,
            };
            work.insert(p.file.clone(), base);
        }
        let Some(doc) = work.get_mut(&p.file) else {
            continue;
        };
        for op in &p.ops {
            match patch::apply(doc, op) {
                Ok(Some(key)) => keys.push((p.file.clone(), key)),
                Ok(None) => {}
                Err(e) => return Err(refuse(file, format!("{} in `{}`", e, p.file))),
            }
        }
    }
    for (file, value) in &work {
        fits(game, file, value).map_err(|e| refuse(file, format!("`{file}` after its patches: {e}")))?;
    }
    Ok((work, keys))
}

/// A JSON file of the game itself, also when it is packed.
fn read_json(path: &Path) -> Result<Value, String> {
    let bytes = files::own_read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{} is not JSON: {e}", path.display()))
}

/// The mod's file `rel` as JSON, from its folder or its pack.
fn read_mod_json(m: &ActiveMod, rel: &str) -> Result<Value, String> {
    let shown = format!("{}/{rel}", m.manifest.id);
    let bytes = m.read(rel).map_err(|e| format!("cannot read {shown}: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{shown} is not JSON: {e}"))
}

/// A table as it is before any patch: the file of the last pack below that holds it, else the
/// game's own.
fn base_of(game: &Path, below: &[ActiveMod], file: &str) -> Result<Value, String> {
    if let Some(m) = below.iter().rev().find(|m| m.files.iter().any(|f| f == file)) {
        return read_mod_json(m, file);
    }
    let from = game.join(file);
    if !files::own_exists(&from) {
        return Err(format!("it patches `{file}`, which the game does not have"));
    }
    read_json(&from)
}

/// Whether a patched table is still what it was: a scene, a prefab, or a table that fits the
/// game's shape for it ([`schema`]); a table without a shape only has to be JSON.
fn fits(game: &Path, file: &str, value: &Value) -> Result<(), String> {
    if file.ends_with(".scene.json") || file.ends_with(engine_core::prefab::EXT) {
        return check::well_formed(file, value.to_string().as_bytes());
    }
    let shape = game.join(schema::file_for(file));
    if !files::own_exists(&shape) {
        return Ok(());
    }
    let s = read_json(&shape)?;
    schema::check(value, &s)
}

/// Where mod `id` is in the mods folder `dir`: its folder `<id>/` with a `mod.json`, else its
/// pack file `<id>.pack` (decision 0629).
fn in_folder(dir: &Path, id: &str) -> Option<PathBuf> {
    let folder = dir.join(id);
    if folder.join(MANIFEST).is_file() {
        return Some(folder);
    }
    let pack = dir.join(format!("{id}.{PACK_EXT}"));
    // A link is found here and refused by the check, never followed.
    std::fs::symlink_metadata(&pack)
        .is_ok_and(|m| !m.is_dir())
        .then_some(pack)
}

/// The folder or pack file of mod `id`: the first of `search` that holds it.
fn find(id: &str, search: &[PathBuf]) -> Option<PathBuf> {
    if !manifest::valid_id(id) {
        return None;
    }
    search.iter().find_map(|dir| in_folder(dir, id))
}

/// Installed mods: `(id, folder or pack file)` of every `<folder>/<id>/mod.json` and
/// `<folder>/<id>.pack` in `search`, the first folder's copy of an id winning (in one folder,
/// the folder form before the pack), sorted by id; at most `limit`, and how many there were.
pub fn installed(search: &[PathBuf], limit: usize) -> (Vec<(String, PathBuf)>, usize) {
    let mut all: Vec<(String, PathBuf)> = Vec::new();
    for dir in search {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        // Sorted, so a folder `<id>` comes before its pack `<id>.pack` in every listing.
        let mut names: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            // A pack file names its mod without the extension; a folder by its whole name.
            let id = match name.strip_suffix(&format!(".{PACK_EXT}")) {
                Some(stem) if !dir.join(&name).is_dir() => stem.to_string(),
                _ => name,
            };
            if manifest::valid_id(&id)
                && !all.iter().any(|(have, _)| *have == id)
                && let Some(place) = in_folder(dir, &id)
            {
                all.push((id, place));
            }
        }
    }
    all.sort();
    let total = all.len();
    all.truncate(limit);
    (all, total)
}

/// Where a game's mods are installed: the player's data folder's `mods`, when there is one,
/// then the game folder's own `mods` (mods shipped with the game).
pub fn search_folders(game: &Path, data: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = data.map(|d| d.join(FOLDER)).into_iter().collect();
    out.push(game.join(FOLDER));
    out
}

/// The game folder a path belongs to: the nearest folder at or above `start` with a
/// `marionette.json`, else `start` itself; normalized as the file layer compares paths.
pub fn game_folder(start: &Path) -> PathBuf {
    let start = engine_host::files::normalize(start);
    start
        .ancestors()
        .find(|d| d.join("marionette.json").is_file())
        .map_or_else(|| start.clone(), Path::to_path_buf)
}

/// The mod set of the game in `game` for one player: the game's rules, the mods `enabled` in
/// the player's settings, looked for in [`search_folders`]. Nothing is laid.
pub fn for_game(game: &Path, enabled: &[String], data: Option<&Path>) -> ModSet {
    let game = engine_host::files::normalize(game);
    if enabled.is_empty() {
        return ModSet {
            game,
            ..ModSet::default()
        };
    }
    match GameRules::read(&game) {
        Ok(rules) => {
            let search = search_folders(&game, data);
            ModSet::resolve(&game, &rules, enabled, &search)
        }
        Err(d) => ModSet {
            game,
            refused: vec![d],
            ..ModSet::default()
        },
    }
}

/// The enabled mods in a settings value (the `mods` key: a list of ids).
pub fn enabled(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rules_come_from_the_project() {
        assert!(!GameRules::from_project(&json!({})).unwrap().on);
        let r = GameRules::from_project(&json!({"mods": {"replace": ["assets/", "scenes/a.scene.json"]}}))
            .unwrap();
        assert!(r.on);
        assert!(r.may_replace("assets/x/y.png"));
        assert!(r.may_replace("scenes/a.scene.json"));
        assert!(!r.may_replace("scenes/b.scene.json"));
        assert!(!r.may_replace("assetsx.png"));
        for bad in [
            json!({"mods": true}),
            json!({"mods": {"replace": "assets/"}}),
            json!({"mods": {"replace": ["../x"]}}),
            json!({"mods": {"replace": ["/abs"]}}),
        ] {
            assert_eq!(
                GameRules::from_project(&bad).unwrap_err().code,
                codes::RULES,
                "{bad}"
            );
        }
    }

    #[test]
    fn no_mods_means_no_content_id_and_nothing_laid() {
        let set = ModSet::resolve(Path::new("game"), &GameRules::default(), &[], &[]);
        assert_eq!(set.content(), "");
        let laid = set.lay().unwrap();
        assert!(laid.game.is_none());
        assert!(laid.patched.is_none());
        let off = ModSet::resolve(Path::new("game"), &GameRules::default(), &["a".into()], &[]);
        assert_eq!(off.refused[0].code, codes::OFF);
        assert!(off.active.is_empty());
    }

    #[test]
    fn enabled_reads_a_list() {
        assert_eq!(enabled(Some(&json!(["a", "b"]))), vec!["a", "b"]);
        assert!(enabled(None).is_empty());
        assert!(enabled(Some(&json!("a"))).is_empty());
    }
}

//! Save games (decision 0076).
//!
//! - [`SaveFormat`]: a scene resource naming the game, its save version, autosave settings
//!   and an optional migrations file. [`SaveModule`] registers it.
//! - [`format`]: the `.msave` file: a magic line, one header line of JSON (readable without
//!   the rest), then the scene text and module bytes, checked by SHA-256.
//! - [`SaveStore`]: named slots in one folder; writes go to a temporary file, the old save
//!   becomes `<slot>.msave.bak`, then a rename; reads fall back to the backup.
//! - [`migrate`]: data steps (rename, remove, set fields) and Rust steps that take an old
//!   save's scene up one version at a time.
//! - [`SaveWriter`]: a background thread that turns a [`StateCapture`] into a file, so the
//!   tick pays only for the copy (decision 0073).
//! - [`Autosaver`]: autosave every N ticks and on `save_request` events, rotating through
//!   `auto-0..auto-(n-1)`.
//! - [`SaveHost`]: what a runner does between ticks: autosave, `save_request`, `load_request`
//!   answered as recorded input, and the slot list as presentation (decision 0370).
//!
//! Loading: [`load`] reads a slot, migrates, and restores a [`Sim`].
//!
//! Saves in parts (decision 0623): a module that registers `engine_core::parts::PartFns`
//! has its large state written as separate part files, only those whose content changed,
//! beside a small manifest; [`Pending::into_file`] splits, [`restore`] joins. Slots,
//! autosave and the script calls are the same for both kinds of save.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod autosave;
pub mod disk;
pub mod format;
pub mod host;
pub mod migrate;
pub mod store;
pub mod writer;

pub use autosave::Autosaver;
pub use disk::MemoryFolder;
pub use format::{PartRef, SaveFile, SaveHeader, SavePart};
pub use host::{SaveHost, SaveSlot, SaveSlots};
pub use migrate::{Change, Migrations, MigrationsFile};
pub use store::{SaveStore, SlotInfo, WritePlan, WriteStep, Written};
pub use writer::{SaveWriter, WriteResult};

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::module::{Module, SceneDir};
use engine_core::parts::{Part, PartFns, PartMigrate};
use engine_core::scene::Scene;
use engine_core::sim::module_bytes;
use engine_core::{Diagnostic, Errors, Registry, Sim, SimSnapshot, StateCapture};
use std::sync::Arc;

/// Stable error codes of this crate (never change what one means).
pub mod codes {
    pub const NOT_FOUND: &str = "save.not_found";
    pub const CORRUPT: &str = "save.corrupt";
    pub const NEWER: &str = "save.newer";
    pub const OTHER_GAME: &str = "save.other_game";
    pub const BAD_SLOT: &str = "save.bad_slot";
    pub const IO: &str = "save.io";
    pub const MIGRATION: &str = "save.migration";
    pub const FORMAT: &str = "save.format";
    pub const META: &str = "save.meta";
    /// The save was made with packs (mods) that are not active now (decision 0625).
    pub const PACKS: &str = "save.packs";
    /// A value cannot be written so that it loads again (NaN or infinity).
    pub const VALUE: &str = "save.value";
}

/// How a game's saves are named and versioned. Put it in the game's scene; a world without
/// it saves as game `""`, version 1, with autosave off.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct SaveFormat {
    /// Game id written in every save; a save of another game is refused on load.
    pub game: String,
    /// Save version, starting at 1. Raise it when saved data changes shape and add a
    /// migration step from the old version.
    pub version: u32,
    /// Autosave every this many ticks (0: only on `save_request` events).
    pub autosave_every: u64,
    /// Autosave slots `auto-0` .. `auto-(n-1)`, overwritten oldest first (at least 1).
    pub autosave_slots: u32,
    /// Data migrations file (JSON, relative to the scene folder); empty for none.
    pub migrations: String,
}

impl Default for SaveFormat {
    fn default() -> Self {
        Self {
            game: String::new(),
            version: 1,
            autosave_every: 0,
            autosave_slots: 3,
            migrations: String::new(),
        }
    }
}

/// Migrations available to the running world: the scene's migrations file plus Rust steps
/// given to [`SaveModule::with`]. Inserted by the module; not saved, not hashed.
#[derive(Resource, Clone, Default)]
pub struct SaveMigrations(pub Arc<Migrations>);

/// Registers [`SaveFormat`] and builds [`SaveMigrations`] when a scene loads.
#[derive(Default)]
pub struct SaveModule {
    rust: Arc<Migrations>,
}

impl SaveModule {
    /// A module with a game's own Rust migration steps (merged after the data steps of the
    /// same version).
    pub fn with(migrations: Migrations) -> Self {
        Self {
            rust: Arc::new(migrations),
        }
    }
}

impl Module for SaveModule {
    fn name(&self) -> &'static str {
        "save"
    }

    fn register(&self, registry: &mut Registry) {
        registry.register_resource::<SaveFormat>();
    }

    /// The migrations file `SaveFormat` names is read when the world is built (decision 0351).
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["SaveFormat"]
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        // Once per session start: the module keeps its Rust steps for the next init.
        let mut all = (*self.rust).clone();
        if let Some(file) = world
            .get_resource::<SaveFormat>()
            .map(|f| f.migrations.clone())
            .filter(|f| !f.is_empty())
        {
            let dir = world
                .get_resource::<SceneDir>()
                .map(|d| d.0.clone())
                .unwrap_or_default();
            let data = MigrationsFile::read(&dir.join(&file), &file)?;
            all = data.into_migrations().merged(all);
        }
        world.insert_resource(SaveMigrations(Arc::new(all)));
        Ok(())
    }
}

/// The world's [`SaveFormat`], or the default.
pub fn format_of(world: &World) -> SaveFormat {
    world.get_resource::<SaveFormat>().cloned().unwrap_or_default()
}

fn format_json(f: &SaveFormat) -> serde_json::Value {
    serde_json::json!({
        "game": f.game,
        "version": f.version,
        "autosave_every": f.autosave_every,
        "autosave_slots": f.autosave_slots,
        "migrations": f.migrations,
    })
}

/// What a save carries besides the state: a label and small game data for a slot menu.
#[derive(Debug, Clone, Default)]
pub struct SaveInfo {
    pub label: String,
    /// Small JSON (at most [`format::META_MAX`] bytes as text): play time, chapter, money.
    pub meta: serde_json::Value,
}

/// A save ready to write: the copied state plus the header fields known on the main thread.
pub struct Pending {
    pub state: StateCapture,
    pub format: SaveFormat,
    pub info: SaveInfo,
}

impl Pending {
    /// Copies `sim`'s state (the only part that runs on the tick's thread).
    pub fn capture(sim: &mut Sim, info: SaveInfo) -> Self {
        Self {
            format: format_of(&sim.world),
            state: sim.capture_state(),
            info,
        }
    }

    /// Builds the file (scene text, parts and checksums): the slow part, any thread. Each
    /// of the registry's part functions takes its parts out of the scene first (decision
    /// 0623); with none, the file is a single-file save as before. State that would not load
    /// again is an error, so the slot keeps the save it has.
    pub fn into_file(self, registry: &Registry, saved_unix: u64) -> Result<SaveFile, Errors> {
        let StateCapture {
            capture,
            tick,
            rng,
            modules,
        } = self.state;
        let modules = module_bytes(modules);
        let mut scene = capture.into_scene(registry);
        check_values(registry, &scene)?;
        let parts = if registry.parts().is_empty() {
            Vec::new()
        } else {
            split_parts(registry, &mut scene, self.format.version)?
        };
        let snap = SimSnapshot {
            scene: scene.to_text(),
            tick,
            rng,
            modules,
        };
        SaveFile::with_parts(&snap, &self.format, self.info, saved_unix, parts)
    }
}

/// Refuses values that JSON cannot hold: NaN and the infinities are written as `null`, which
/// a number field does not read back, so one of them would make the whole save unloadable.
/// `null` is also an ordinary empty `Option`, so a value with one in it is read back to tell.
fn check_values(registry: &Registry, scene: &Scene) -> Result<(), Errors> {
    let bad = |entity: Option<u64>, name: &str, value: &serde_json::Value| -> Option<Diagnostic> {
        let mut fields = Vec::new();
        null_paths(value, "", &mut fields);
        if fields.is_empty() {
            return None;
        }
        let why = registry.from_json(registry.get(name)?, value).err()?;
        let mut d = Diagnostic::error(
            codes::VALUE,
            format!(
                "{}`{name}` would not load again, NaN or infinity in one of: {} ({why})",
                entity.map_or(String::new(), |id| format!("entity {id}: ")),
                fields.join(", ")
            ),
        )
        .component(name)
        .fix("find the system or script that makes the number; the slot keeps its last save");
        if let [field] = fields.as_slice() {
            d = d.field(field.as_str());
        }
        if let Some(id) = entity {
            d = d.entity(id);
        }
        Some(d)
    };
    let mut errors = Errors::default();
    for (name, value) in &scene.resources {
        errors.0.extend(bad(None, name, value));
    }
    for e in &scene.entities {
        for (name, value) in &e.components {
            errors.0.extend(bad(Some(e.id), name, value));
            if errors.0.len() >= MAX_BAD_VALUES {
                return Err(errors);
            }
        }
    }
    if errors.0.is_empty() { Ok(()) } else { Err(errors) }
}

/// Most bad values named in one refused save.
const MAX_BAD_VALUES: usize = 20;

/// Adds the dotted path of every `null` in `value` (an empty `Option` is one too, so the
/// reader gets all of them; at most [`MAX_BAD_VALUES`]).
fn null_paths(value: &serde_json::Value, at: &str, out: &mut Vec<String>) {
    use serde_json::Value;
    if out.len() >= MAX_BAD_VALUES {
        return;
    }
    // The path is made only below a value that holds others, not per number.
    let mut each = |key: &dyn std::fmt::Display, v: &Value| {
        if v.is_null() || v.is_array() || v.is_object() {
            let path = if at.is_empty() {
                key.to_string()
            } else {
                format!("{at}.{key}")
            };
            null_paths(v, &path, out);
        }
    };
    match value {
        Value::Null => out.push(at.to_string()),
        Value::Array(a) => a.iter().enumerate().for_each(|(i, v)| each(&i, v)),
        Value::Object(o) => o.iter().for_each(|(k, v)| each(k, v)),
        _ => {}
    }
}

/// Runs every part function's `split` on `scene`; parts get save `version`.
fn split_parts(registry: &Registry, scene: &mut Scene, version: u32) -> Result<Vec<SavePart>, Errors> {
    let mut parts = Vec::new();
    let mut out = Vec::new();
    for fns in registry.parts() {
        (fns.split)(scene, &mut out);
        out.sort_by(|a, b| a.key.cmp(&b.key));
        for (i, part) in out.iter().enumerate() {
            let twice = i > 0 && out[i - 1].key == part.key;
            if twice || !engine_core::parts::valid_name(&part.key, 64) {
                return Err(Diagnostic::error(
                    codes::FORMAT,
                    format!(
                        "module `{}` gave a part key `{}` that is {}",
                        fns.name,
                        part.key,
                        if twice {
                            "used twice"
                        } else {
                            "not 1 to 64 of a-z, 0-9, `_`, `-`"
                        }
                    ),
                )
                .into());
            }
        }
        parts.extend(out.drain(..).map(|p| SavePart::new(fns.name, p, version)));
    }
    Ok(parts)
}

/// What [`load`] did.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Loaded {
    pub tick: u64,
    /// Save version found in the file.
    pub from_version: u32,
    /// Version after migration (the game's current version).
    pub to_version: u32,
    /// True when module state (physics internals, held input) was restored too, so the game
    /// continues exactly as it would have. Migrated saves rebuild that state from
    /// components instead.
    pub exact: bool,
    /// Set when the slot file was missing or damaged and its backup was loaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovered: Option<String>,
}

/// Reads `slot` from `store`, migrates it to the running game's version and restores `sim`.
pub fn load(sim: &mut Sim, store: &SaveStore, slot: &str) -> Result<Loaded, Errors> {
    let (file, recovered) = store.read(slot)?;
    let mut loaded = restore(sim, file)?;
    loaded.recovered = recovered;
    Ok(loaded)
}

/// Restores `sim` from a decoded save (see [`load`]).
pub fn restore(sim: &mut Sim, file: SaveFile) -> Result<Loaded, Errors> {
    let (snap, scene, loaded) = RestoreFor::of(sim).prepare_parsed(file)?;
    sim.restore_parsed(&snap, scene)?;
    Ok(loaded)
}

/// Reads `slot` from `store` and gives the snapshot to restore and what a load will have
/// done; nothing in `sim` changes. A host then restores it, on the ticking thread
/// ([`Sim::restore`]) or on the build thread ([`Sim::begin_restore`], decision 0918).
pub fn read_for_load(sim: &Sim, store: &SaveStore, slot: &str) -> Result<(SimSnapshot, Loaded), Errors> {
    RestoreFor::of(sim).read(store, slot)
}

/// A decoded save checked and migrated for `sim`: the snapshot to restore and the [`Loaded`]
/// a restore of it reports.
pub fn prepare_restore(sim: &Sim, file: SaveFile) -> Result<(SimSnapshot, Loaded), Errors> {
    RestoreFor::of(sim).prepare(file)
}

/// What checking and migrating a save for a running world reads of it, owned (decision
/// 0919): taken on the world's thread, used where the file is read, which may be the build
/// thread. The world's save format, its migration steps (shared), its module names and its
/// modules' part functions.
pub struct RestoreFor {
    current: SaveFormat,
    migrations: Arc<Migrations>,
    names: Vec<&'static str>,
    parts: Vec<PartFns>,
}

impl RestoreFor {
    pub fn of(sim: &Sim) -> Self {
        Self {
            current: format_of(&sim.world),
            migrations: sim
                .world
                .get_resource::<SaveMigrations>()
                .map(|m| Arc::clone(&m.0)) // a refcount bump, not a copy of the steps
                .unwrap_or_default(),
            names: sim.modules().iter().map(|m| m.name()).collect(),
            parts: sim.registry().parts().to_vec(),
        }
    }

    /// The snapshot to restore from `file` and the [`Loaded`] a restore of it reports.
    pub fn prepare(&self, file: SaveFile) -> Result<(SimSnapshot, Loaded), Errors> {
        let (mut snap, scene, loaded) = self.prepare_parsed(file)?;
        snap.scene = scene.to_text();
        Ok((snap, loaded))
    }

    /// [`Self::prepare`] for a load: the scene stays parsed and the snapshot's `scene` text
    /// is empty, for [`Sim::restore_parsed`] (decision 1004).
    fn prepare_parsed(&self, file: SaveFile) -> Result<(SimSnapshot, Scene, Loaded), Errors> {
        let (snap, scene, from, exact) =
            prepare_scene(file, &self.current, &self.migrations, &self.names, &self.parts)?;
        let loaded = Loaded {
            tick: snap.tick,
            from_version: from,
            to_version: self.current.version,
            exact,
            recovered: None,
        };
        Ok((snap, scene, loaded))
    }

    /// [`Self::read`] for a load, as [`Self::prepare_parsed`].
    pub(crate) fn read_parsed(
        &self,
        store: &SaveStore,
        slot: &str,
    ) -> Result<(SimSnapshot, Scene, Loaded), Errors> {
        let (file, recovered) = store.read(slot)?;
        let (snap, scene, mut loaded) = self.prepare_parsed(file)?;
        loaded.recovered = recovered;
        Ok((snap, scene, loaded))
    }

    /// Reads `slot` from `store` and prepares it: what [`read_for_load`] does, with nothing
    /// borrowed from the world, so it can run on the build thread.
    pub fn read(&self, store: &SaveStore, slot: &str) -> Result<(SimSnapshot, Loaded), Errors> {
        let (file, recovered) = store.read(slot)?;
        let (snap, mut loaded) = self.prepare(file)?;
        loaded.recovered = recovered;
        Ok((snap, loaded))
    }
}

/// Checks game and version, migrates, and gives the snapshot to restore, the version the
/// file had, and whether module state is kept (`exact`). Module bytes are dropped when a
/// migration ran or a module is no longer present (`modules`: the running module names).
/// A save in parts is refused here: [`prepare_with_parts`] needs the part functions.
pub fn prepare(
    file: SaveFile,
    current: &SaveFormat,
    migrations: &Migrations,
    modules: &[&'static str],
) -> Result<(SimSnapshot, u32, bool), Errors> {
    prepare_with_parts(file, current, migrations, modules, &[])
}

/// [`prepare`] for a save that may be in parts: after the scene is migrated from the save's
/// version, each module's parts are migrated from their own version and joined back into it
/// (decision 0623). A part whose module has no part functions here is refused.
pub fn prepare_with_parts(
    file: SaveFile,
    current: &SaveFormat,
    migrations: &Migrations,
    modules: &[&'static str],
    part_fns: &[PartFns],
) -> Result<(SimSnapshot, u32, bool), Errors> {
    let (mut snap, scene, from, exact) = prepare_scene(file, current, migrations, modules, part_fns)?;
    snap.scene = scene.to_text();
    Ok((snap, from, exact))
}

/// [`prepare_with_parts`] without writing the scene back to text: the snapshot's `scene` is
/// empty.
fn prepare_scene(
    mut file: SaveFile,
    current: &SaveFormat,
    migrations: &Migrations,
    modules: &[&'static str],
    part_fns: &[PartFns],
) -> Result<(SimSnapshot, Scene, u32, bool), Errors> {
    let h = &file.header;
    if h.game != current.game {
        return Err(Diagnostic::error(
            codes::OTHER_GAME,
            format!("save is from game `{}`, this is `{}`", h.game, current.game),
        )
        .fix("load it with the game that wrote it")
        .into());
    }
    check_packs(&h.packs, &engine_host::packs::packs())?;
    let from = h.version;
    if from > current.version {
        return Err(Diagnostic::error(
            codes::NEWER,
            format!(
                "save version {from} is newer than this game's version {}",
                current.version
            ),
        )
        .fix("update the game; old builds cannot read newer saves")
        .into());
    }
    // The parts move out of the file before it is consumed: one heap buffer each, no copy.
    let parts = std::mem::take(&mut file.parts);
    let (mut snap, all_modules) = file.into_snapshot(modules)?;
    let mut exact = all_modules;
    // Taken, so the text is freed as soon as it is parsed.
    let mut scene = engine_core::scene::parse(&std::mem::take(&mut snap.scene))?;
    if from < current.version {
        migrations.apply(&mut scene, from, current.version)?;
        // Module bytes are of the old version; the scene folder still holds (decision 0888).
        snap.modules
            .retain(|name, _| *name == engine_core::module::SCENE_FOLDER);
        exact = false;
    }
    join_parts(&mut scene, parts, current.version, migrations, part_fns)?;
    // The running game's format wins over the one the save carried (its migrations file
    // or autosave settings may have changed since).
    if let Some(saved) = scene.resources.get_mut("SaveFormat") {
        *saved = format_json(current);
    }
    Ok((snap, scene, from, exact))
}

/// Refuses a save made with packs (`id@version` or `id`) that `active` lacks, or has in
/// another version, naming each (decision 0625). Packs active now that the save did not have
/// are allowed: a pack may be added to a game in progress.
pub fn check_packs(saved: &[String], active: &[String]) -> Result<(), Errors> {
    let missing: Vec<String> = saved
        .iter()
        .filter(|s| !active.contains(s))
        .map(|s| {
            let id = engine_host::packs::id_of(s);
            match active.iter().find(|a| engine_host::packs::id_of(a) == id) {
                Some(now) => format!("{s} (active: {now})"),
                None => s.clone(),
            }
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(Diagnostic::error(
        codes::PACKS,
        format!(
            "save was made with packs that are not active now: {}",
            missing.join(", ")
        ),
    )
    .fix("enable those packs (the `mods` setting) in these versions, then load it")
    .into())
}

/// Gives each module its parts (sorted by key) to put back into `scene`.
fn join_parts(
    scene: &mut Scene,
    parts: Vec<SavePart>,
    current: u32,
    migrations: &Migrations,
    part_fns: &[PartFns],
) -> Result<(), Errors> {
    if parts.is_empty() {
        return Ok(());
    }
    let mut by_module: std::collections::BTreeMap<String, Vec<Part>> = std::collections::BTreeMap::new();
    for p in parts {
        if p.info.version > current {
            return Err(Diagnostic::error(
                codes::NEWER,
                format!(
                    "save part `{}.{}` is version {}, newer than this game's version {current}",
                    p.info.module, p.info.key, p.info.version
                ),
            )
            .fix("update the game; old builds cannot read newer saves")
            .into());
        }
        by_module.entry(p.info.module).or_default().push(Part {
            key: p.info.key,
            version: p.info.version,
            bytes: p.bytes,
        });
    }
    let run = |fragment: &mut Scene, from: u32| migrations.apply(fragment, from, current);
    let migrate = PartMigrate { current, run: &run };
    for (module, list) in by_module {
        let Some(fns) = part_fns.iter().find(|f| f.name == module) else {
            return Err(Diagnostic::error(
                codes::FORMAT,
                format!("save has parts of `{module}`, which no running module reads"),
            )
            .fix("load it with the modules that wrote it")
            .into());
        };
        (fns.join)(scene, list, &migrate)?;
    }
    Ok(())
}

#[cfg(test)]
mod module_tests {
    use super::*;

    #[test]
    fn the_module_names_itself_and_its_reload_type() {
        assert_eq!(SaveModule::with(Migrations::new()).name(), "save");
        assert_eq!(
            SaveModule::with(Migrations::new()).reload_on_edit(),
            &["SaveFormat"]
        );
    }

    #[test]
    fn a_save_names_the_packs_it_misses() {
        let saved = vec!["night-garden@1.0".to_string(), "cool-hud".to_string()];
        assert!(check_packs(&saved, &saved).is_ok());
        assert!(check_packs(&[], &saved).is_ok());
        let more = vec!["a".to_string(), "night-garden@1.0".into(), "cool-hud".into()];
        assert!(check_packs(&saved, &more).is_ok());
        let e = check_packs(&saved, &["night-garden@2.0".to_string()]).unwrap_err();
        assert_eq!(e.0[0].code, codes::PACKS);
        assert!(
            e.0[0]
                .message
                .ends_with("night-garden@1.0 (active: night-garden@2.0), cool-hud"),
            "{}",
            e.0[0].message
        );
    }
}

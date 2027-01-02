//! What a runner does with saves between ticks (decision 0370): autosave and `save_request`
//! (decision 0076), `load_request`, `delete_request` (decision 0916), and the slot list.
//!
//! - **Asking** is simulation: a script emits `save_request` or `load_request` with an
//!   optional `slot` (`engine.save`, `engine.load`). A load request without a slot loads the
//!   newest slot that would load ("Continue").
//! - **The host** ([`SaveHost`]: the window with `--saves`, `scene_run` and `test_run` with
//!   `saves`) acts after the tick that asked: the saves first, then the load, which waits for
//!   the writer so it reads what was just saved.
//! - **Deleting** a slot (`delete_request` with a `slot`, `engine.deleteSave`) removes that
//!   slot's file, backup and parts and nothing else: the name must pass [`check_slot`], so it
//!   names a file in the save folder and never a path. A request with no slot deletes
//!   nothing. Only a host told it is live play ([`SaveHost::allow_deletes`]) deletes: a run
//!   fed a recording refuses, so a replay never removes a player's saves. Deletes run after
//!   the tick's saves are written and before its load; the answer is `save.slot.<slot>`
//!   going to 0, and the events `save_deleted` and `save_delete_failed`.
//! - **The answer is recorded input**: the direct action [`LOAD_ACTION`] for one tick
//!   ([`answer`] values), so a replay sees it without any save folder. The events
//!   `save_loaded` and `save_load_failed` (with the stable code) are for agents and tests.
//! - **The slot list** is presentation: [`SaveSlots`] and the core's `SaveLabels`
//!   (`{save:<slot>}` text tokens) are never registered, saved or hashed, and no system reads
//!   them. What a script may branch on arrives as the recorded direct actions
//!   `save.slot.<slot>` ([`slot_state`] values) and [`COUNT_ACTION`].
//!
//! The host owns its writer thread (the window writes off the tick; headless runs flush after
//! each request so the slot actions land on the same tick on every run) and keeps a copy of
//! the slot actions it fed, so it feeds only changes.

use crate::store::{SaveStore, SlotInfo, check_slot};
use crate::writer::{SaveWriter, WriteResult};
use crate::{Autosaver, Loaded, Pending, SaveFormat, SaveInfo, codes, format_of};
use bevy_ecs::prelude::*;
use engine_core::module::EventLog;
use engine_core::tokens::SaveLabels;
use engine_core::{Errors, Registry, Sim};
use engine_input::{DeviceState, InputEvent};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;

/// A slot read and migrated for a load: the snapshot, its parsed scene and what the load
/// will have done.
type ReadSlot = Result<(engine_core::SimSnapshot, engine_core::scene::Scene, Loaded), Errors>;

/// Event kind that asks for a load.
pub const LOAD_REQUEST: &str = "load_request";
/// Event recorded when a load worked.
pub const LOADED_EVENT: &str = "save_loaded";
/// Event recorded when a load failed (the world is unchanged).
pub const LOAD_FAILED_EVENT: &str = "save_load_failed";
/// The direct action that answers a load request for one tick.
pub const LOAD_ACTION: &str = "save.load";
/// The direct action holding how many slots would load.
pub const COUNT_ACTION: &str = "save.slots";
/// Prefix of the direct action per slot: `save.slot.<slot>`.
pub const SLOT_ACTION: &str = "save.slot.";
/// Event kind that asks to delete a slot (decision 0916).
pub const DELETE_REQUEST: &str = "delete_request";
/// Event recorded when a delete request was carried out (`existed`: whether any file was there).
pub const DELETED_EVENT: &str = "save_deleted";
/// Event recorded when a delete request was refused or failed (nothing was removed, or for
/// an I/O failure, possibly part of the slot's files).
pub const DELETE_FAILED_EVENT: &str = "save_delete_failed";
/// The code of a delete refused because the run is not live play (it is fed a recording).
pub const DELETE_NOT_LIVE: &str = "save.not_live";

/// Values of [`LOAD_ACTION`]: stable, never reused for another meaning.
pub mod answer {
    pub const LOADED: f32 = 1.0;
    pub const NOT_FOUND: f32 = -1.0;
    /// Damaged file and backup (`save.corrupt`, `save.format`, `save.io`).
    pub const DAMAGED: f32 = -2.0;
    pub const NEWER: f32 = -3.0;
    pub const OTHER_GAME: f32 = -4.0;
    pub const BAD_SLOT: f32 = -5.0;
    pub const MIGRATION: f32 = -6.0;
    /// The save needs packs (mods) that are not active (`save.packs`, decision 0625).
    pub const PACKS: f32 = -8.0;
    /// Any other refusal (the scene in the save does not load in this build).
    pub const OTHER: f32 = -7.0;
}

/// Values of `save.slot.<slot>`: stable, never reused for another meaning.
pub mod slot_state {
    /// No file (the action is unset or 0).
    pub const EMPTY: f32 = 0.0;
    /// The header says this game and a version it reads.
    pub const LOADS: f32 = 1.0;
    /// A file whose header cannot be read, or of another game or a newer version.
    pub const WOULD_NOT_LOAD: f32 = -1.0;
}

/// One slot as a menu shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SaveSlot {
    pub slot: String,
    pub label: String,
    pub tick: u64,
    /// Seconds since 1970 when written (wall clock).
    pub saved_unix: u64,
    /// Judged from the header only: a damaged body is found when loading (the backup is
    /// tried then).
    pub loads: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The save folder's slots, sorted by name. Filled by the host; never registered, saved or
/// hashed, and no system reads it (it differs per machine).
#[derive(Resource, Debug, Clone, Default, PartialEq, Serialize)]
pub struct SaveSlots {
    pub slots: Vec<SaveSlot>,
}

/// What the last load request did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoadAnswer {
    pub slot: String,
    /// The tick the request was answered at.
    pub at: u64,
    pub answer: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loaded: Option<Loaded>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The [`LOAD_ACTION`] value for a load error.
pub fn answer_for(e: &Errors) -> f32 {
    match e.0.first().map(|d| d.code) {
        Some(codes::NOT_FOUND) => answer::NOT_FOUND,
        Some(codes::CORRUPT | codes::FORMAT | codes::IO) => answer::DAMAGED,
        Some(codes::NEWER) => answer::NEWER,
        Some(codes::OTHER_GAME) => answer::OTHER_GAME,
        Some(codes::BAD_SLOT) => answer::BAD_SLOT,
        Some(codes::MIGRATION) => answer::MIGRATION,
        Some(codes::PACKS) => answer::PACKS,
        _ => answer::OTHER,
    }
}

/// Saves, loads and the slot list for one running simulation.
pub struct SaveHost {
    writer: SaveWriter,
    auto: Autosaver,
    events_seen: u64,
    /// Wait for each write before the next tick (headless runs: deterministic slot actions).
    sync: bool,
    /// The slot actions as last fed, so only changes are fed.
    fed: BTreeMap<String, f32>,
    /// Off unless the runner says this is live play: a replay must not delete real saves.
    deletes: bool,
    /// Delete requests of the last tick, in order (`None`: a request without a slot).
    to_delete: Vec<Option<String>>,
    pub deleted: u64,
    pub written: u64,
    pub last_write: Option<WriteResult>,
    pub last_load: Option<LoadAnswer>,
    /// Write and request problems (at most [`SaveHost::PROBLEMS`]).
    pub problems: Vec<String>,
    /// Requested loads build their world on the simulation's build thread (decision 0918).
    hold_loads: bool,
    /// The load whose world is being built: answered when it is in place.
    holding: Option<HeldLoad>,
}

/// What the answer of a load being built needs (decision 0918).
struct HeldLoad {
    slot: String,
    /// The tick that asked.
    asked: u64,
    /// What the read on the build thread found (decision 0919): filled there before the world
    /// is built, read here once it is in place.
    loaded: Arc<std::sync::Mutex<Option<Loaded>>>,
}

impl SaveHost {
    pub const PROBLEMS: usize = 20;

    /// A host for `sim` writing into `dir`. `registry` must be the registry of `sim`'s
    /// modules. With `sync`, each requested save is on disk before the next tick.
    pub fn open(
        dir: impl Into<std::path::PathBuf>,
        sim: &Sim,
        registry: Arc<Registry>,
        sync: bool,
    ) -> Result<Self, Errors> {
        Self::with_store(SaveStore::open(dir)?, sim, registry, sync)
    }

    /// [`SaveHost::open`] on a store already made, such as one in memory
    /// ([`SaveStore::in_memory`], a web page's).
    pub fn with_store(
        store: SaveStore,
        sim: &Sim,
        registry: Arc<Registry>,
        sync: bool,
    ) -> Result<Self, Errors> {
        Ok(Self {
            auto: Autosaver::new(sim, &store),
            writer: SaveWriter::new(store, registry)?,
            events_seen: sim.events().end(),
            sync,
            fed: BTreeMap::new(),
            deletes: false,
            to_delete: Vec::new(),
            deleted: 0,
            written: 0,
            last_write: None,
            last_load: None,
            problems: Vec::new(),
            hold_loads: false,
            holding: None,
        })
    }

    /// Lets a loop that keeps drawing build a requested load's world off its thread
    /// (decisions 0918 and 0919): [`SaveHost::after_step`] and [`SaveHost::load`] (F9) start
    /// the build ([`Sim::begin_restore_read`]: the slot is read, migrated and built on the
    /// build thread) and answer on a later `after_step`, once the world is in place. The loop
    /// runs no tick while [`Sim::building`]; the answer is the same input at the same tick as
    /// a load in place. Off by default (headless runs and agents load in place).
    pub fn hold_loads(&mut self, on: bool) {
        self.hold_loads = on;
    }

    /// Whether a load's world is being built.
    pub fn loading(&self) -> bool {
        self.holding.is_some()
    }

    pub fn store(&self) -> &SaveStore {
        self.writer.store()
    }

    /// Lets `delete_request` remove files. Call it only for live play: never for a run fed
    /// a recording or an input file, so a replay cannot delete a player's saves.
    pub fn allow_deletes(&mut self) {
        self.deletes = true;
    }

    fn problem(&mut self, m: String) {
        if self.problems.len() < Self::PROBLEMS {
            self.problems.push(m);
        }
    }

    /// Fills the slot list and returns the slot actions to queue at the current tick. Call
    /// once before the first tick; [`SaveHost::after_step`] calls it again when needed.
    pub fn attach(&mut self, sim: &mut Sim) -> Vec<InputEvent> {
        // What the world holds now (a load or scene change may have replaced it).
        self.fed = sim
            .world
            .get_resource::<DeviceState>()
            .map(|d| {
                d.direct
                    .iter()
                    .filter(|(k, _)| k.starts_with(SLOT_ACTION) || k.as_str() == COUNT_ACTION)
                    .map(|(k, v)| (k.clone(), *v))
                    .collect()
            })
            .unwrap_or_default();
        self.refresh(sim)
    }

    /// Reads the folder's headers into [`SaveSlots`] and the labels, and returns the slot
    /// actions that changed.
    fn refresh(&mut self, sim: &mut Sim) -> Vec<InputEvent> {
        let format = format_of(&sim.world);
        let listed = match self.writer.store().list() {
            Ok(l) => l,
            Err(e) => {
                self.problem(e.to_string());
                Vec::new()
            }
        };
        let slots = SaveSlots {
            slots: listed.iter().map(|i| slot_entry(i, &format)).collect(),
        };
        let mut want: BTreeMap<String, f32> = BTreeMap::new();
        for s in &slots.slots {
            let v = if s.loads {
                slot_state::LOADS
            } else {
                slot_state::WOULD_NOT_LOAD
            };
            want.insert(format!("{SLOT_ACTION}{}", s.slot), v);
        }
        let count = slots.slots.iter().filter(|s| s.loads).count() as f32;
        want.insert(COUNT_ACTION.to_string(), count);
        let tick = sim.tick();
        let mut events = Vec::new();
        for (k, v) in &want {
            if self.fed.get(k).copied().unwrap_or(0.0) != *v {
                events.push(direct(tick, k, *v));
            }
        }
        for (k, v) in &self.fed {
            if *v != 0.0 && !want.contains_key(k) {
                events.push(direct(tick, k, 0.0));
            }
        }
        want.retain(|_, v| *v != 0.0);
        self.fed = want;
        sim.world.insert_resource(SaveLabels {
            labels: labels(&slots),
        });
        sim.world.insert_resource(slots);
        events
    }

    /// Instead of [`SaveHost::after_step`] while another machine owns the world (a player in a
    /// session, decision 0817): what it asks to save or load is the host's to do, now and
    /// later.
    pub fn pass(&mut self, sim: &Sim) {
        self.events_seen = sim.events().end();
    }

    /// After each tick: queues the saves it asked for (and due autosaves), then honours its
    /// last load request, collects finished writes and refreshes the slot list when anything
    /// changed. Returns the input events to queue (slot actions and the load answer).
    pub fn after_step(&mut self, sim: &mut Sim) -> Vec<InputEvent> {
        // A load being built: nothing else until it is answered (no tick ran meanwhile).
        if self.holding.is_some() {
            return self.finish_held_load(sim);
        }
        let mut events = Vec::new();
        // A scene change drops the unregistered resources: lay them over again.
        if !sim.world.contains_resource::<SaveLabels>() {
            events.extend(self.attach(sim));
        }
        let load = self.read_requests(sim);
        if let Err(e) = self.auto.after_step(sim, &self.writer) {
            self.problem(e.to_string());
        }
        if self.sync {
            self.writer.flush();
        }
        let deletes = std::mem::take(&mut self.to_delete);
        let mut changed = false;
        if !deletes.is_empty() {
            // A write still queued for the slot would make it again after the delete.
            self.writer.flush();
            self.collect();
            for slot in &deletes {
                self.delete(sim, slot.as_deref());
            }
            changed = true;
        }
        if let Some(slot) = load {
            if self.hold_loads {
                events.extend(self.begin_load(sim, slot.as_deref()));
            } else {
                events.extend(self.load(sim, slot.as_deref()));
            }
            return events;
        }
        if self.collect() > 0 || changed {
            events.extend(self.refresh(sim));
        }
        events
    }

    /// Most delete requests honoured per tick; later ones that tick are refused, so a
    /// script that loops cannot stall a frame on file removals.
    pub const DELETES_PER_TICK: usize = 16;

    /// Carries out one delete request and records its event.
    fn delete(&mut self, sim: &mut Sim, slot: Option<&str>) {
        let refused = |code: &'static str, message: String| -> Errors {
            engine_core::Diagnostic::error(code, message).into()
        };
        let result = match slot {
            None => Err(refused(
                codes::BAD_SLOT,
                "a delete request needs a slot; nothing was deleted".into(),
            )),
            Some(_) if !self.deletes => Err(refused(
                DELETE_NOT_LIVE,
                "this run is not live play (a recording or input file): saves are not deleted".into(),
            )),
            // `SaveStore::delete` checks the name first (decision 0916): only
            // `<slot>.msave`, its backup and its parts folder in the save folder are removed.
            Some(s) => self.writer.store().delete(s),
        };
        let name = slot.unwrap_or_default();
        match result {
            Ok(existed) => {
                self.deleted += 1;
                push_event(
                    sim,
                    DELETED_EVENT,
                    serde_json::json!({ "slot": name, "existed": existed }),
                );
            }
            Err(e) => {
                let code = e.0.first().map_or(codes::IO, |d| d.code).to_string();
                let error = e.to_string();
                self.problem(format!("delete {name}: {error}"));
                push_event(
                    sim,
                    DELETE_FAILED_EVENT,
                    serde_json::json!({ "slot": name, "code": code, "error": error }),
                );
            }
        }
    }

    /// The last `load_request` since the previous call: `Some(None)` for "newest". Delete
    /// requests found on the way go to `to_delete`, at most [`SaveHost::DELETES_PER_TICK`].
    fn read_requests(&mut self, sim: &Sim) -> Option<Option<String>> {
        let mut found = None;
        let mut over = 0usize;
        for e in sim.events().since(self.events_seen) {
            if e.kind == LOAD_REQUEST {
                found = Some(e.detail["slot"].as_str().map(str::to_string));
            } else if e.kind == DELETE_REQUEST {
                if self.to_delete.len() < Self::DELETES_PER_TICK {
                    self.to_delete.push(e.detail["slot"].as_str().map(str::to_string));
                } else {
                    over += 1;
                }
            }
        }
        self.events_seen = sim.events().end();
        if over > 0 {
            self.problem(format!(
                "{over} delete requests refused: at most {} a tick",
                Self::DELETES_PER_TICK
            ));
        }
        found
    }

    /// Finished writes since the last call; returns how many.
    fn collect(&mut self) -> usize {
        let results = self.writer.take_results();
        let n = results.len();
        for r in results {
            match &r.error {
                Some(e) => {
                    let m = format!("save {}: {e}", r.slot);
                    self.problem(m);
                }
                None => self.written += 1,
            }
            self.last_write = Some(r);
        }
        n
    }

    /// Saves `slot` now (F5 quick save): queued like a requested save.
    pub fn save(&mut self, sim: &mut Sim, slot: &str, label: &str) -> Result<(), Errors> {
        // The world being replaced is not the one the player sees once the load is in place.
        if self.holding.is_some() {
            return Err(engine_core::Diagnostic::error(codes::IO, "a load is being built")
                .fix("save once the load is in place")
                .into());
        }
        let info = SaveInfo {
            label: label.to_string(),
            meta: serde_json::Value::Null,
        };
        self.writer.submit(slot, Pending::capture(sim, info))?;
        if self.sync {
            self.writer.flush();
        }
        Ok(())
    }

    /// Loads `slot` (`None`: the newest that would load) into `sim`, records the event and
    /// returns the input events to queue: the answer for one tick and the slot actions. A
    /// failed load leaves `sim` as it was. With [`SaveHost::hold_loads`] the world is read and
    /// built on the build thread and the answer comes from a later [`SaveHost::after_step`]
    /// (nothing now unless the slot cannot be asked for at all).
    pub fn load(&mut self, sim: &mut Sim, slot: Option<&str>) -> Vec<InputEvent> {
        if self.hold_loads {
            return self.begin_load(sim, slot);
        }
        let (slot_name, asked, read) = self.read_slot(sim, slot);
        let result = read.and_then(|(snap, scene, loaded)| sim.restore_parsed(&snap, scene).map(|()| loaded));
        self.answer(sim, slot_name, asked, result)
    }

    /// [`SaveHost::load`] with the slot read, migrated and its world built on the build
    /// thread (decisions 0918 and 0919): a slot that cannot be asked for (no slot would load,
    /// a bad name) is answered now; else the build starts and the answer comes from a later
    /// [`SaveHost::after_step`], also when the file cannot be read.
    fn begin_load(&mut self, sim: &mut Sim, slot: Option<&str>) -> Vec<InputEvent> {
        let (slot_name, asked, picked) = self.pick_slot(sim, slot);
        if let Err(e) = picked {
            return self.answer(sim, slot_name, asked, Err(e));
        }
        let plan = crate::RestoreFor::of(sim);
        let store = self.writer.store().clone(); // a folder path, or a handle to a memory folder
        let name = slot_name.clone(); // the build thread's copy of a short name
        let loaded = Arc::new(std::sync::Mutex::new(None));
        let found = Arc::clone(&loaded); // the build thread's half
        sim.begin_restore_parsed(Box::new(move || {
            let (snap, scene, l) = plan.read_parsed(&store, &name)?;
            *found.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(l);
            Ok((snap, Some(scene)))
        }));
        self.holding = Some(HeldLoad {
            slot: slot_name,
            asked,
            loaded,
        });
        Vec::new()
    }

    /// The answer of the load being built once its world is in place (whoever committed it);
    /// nothing while it is still built.
    fn finish_held_load(&mut self, sim: &mut Sim) -> Vec<InputEvent> {
        sim.poll_build();
        if sim.building() {
            return Vec::new();
        }
        let Some(held) = self.holding.take() else {
            return Vec::new();
        };
        let loaded = held
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let result = match (sim.take_restore_result(), loaded) {
            (Some(Ok(())), Some(loaded)) => Ok(loaded),
            (Some(Err(e)), _) => Err(e),
            // Stopped before it was in place: the world is unchanged.
            (None | Some(Ok(())), _) => Err(engine_core::Diagnostic::error(
                codes::IO,
                "the load was stopped before it finished",
            )
            .fix("ask again")
            .into()),
        };
        self.answer(sim, held.slot, held.asked, result)
    }

    /// The slot a load asks for (`None`: the newest that would load), the tick that asked,
    /// and the slot's snapshot read and migrated for `sim`, which is unchanged.
    fn read_slot(&mut self, sim: &mut Sim, slot: Option<&str>) -> (String, u64, ReadSlot) {
        let (name, asked, picked) = self.pick_slot(sim, slot);
        let read = picked.and_then(|()| crate::RestoreFor::of(sim).read_parsed(self.writer.store(), &name));
        (name, asked, read)
    }

    /// The slot a load asks for (`None`: the newest that would load) and the tick that asked,
    /// with every write on disk first and fresh headers; an error when no slot is named that
    /// could be read.
    fn pick_slot(&mut self, sim: &mut Sim, slot: Option<&str>) -> (String, u64, Result<(), Errors>) {
        self.writer.flush();
        self.collect();
        // Fresh headers, so "newest" sees a save written this tick.
        let _ = self.refresh(sim);
        let chosen = match slot {
            Some(s) => Some(s.to_string()),
            None => newest(sim.world.get_resource::<SaveSlots>()),
        };
        let asked = sim.tick();
        let picked = match &chosen {
            Some(s) => check_slot(s),
            None => Err(
                engine_core::Diagnostic::error(codes::NOT_FOUND, "no slot would load")
                    .fix("save first; `save.slots` is 0 while no slot would load")
                    .into(),
            ),
        };
        (chosen.unwrap_or_default(), asked, picked)
    }

    /// Records a load's event and returns its answer for one tick and the slot actions.
    fn answer(
        &mut self,
        sim: &mut Sim,
        slot_name: String,
        asked: u64,
        result: Result<Loaded, Errors>,
    ) -> Vec<InputEvent> {
        let at = sim.tick();
        let answer = match result {
            Ok(loaded) => {
                // The world, its event log and its input state are the save's now.
                self.auto = Autosaver::new(sim, self.writer.store());
                push_event(
                    sim,
                    LOADED_EVENT,
                    serde_json::json!({ "slot": slot_name, "tick": loaded.tick, "from_version": loaded.from_version,
                                        "exact": loaded.exact, "asked_at": asked }),
                );
                LoadAnswer {
                    slot: slot_name,
                    at,
                    answer: answer::LOADED,
                    loaded: Some(loaded),
                    code: None,
                    error: None,
                }
            }
            Err(e) => {
                let code = e.0.first().map_or(codes::IO, |d| d.code).to_string();
                let error = e.to_string();
                push_event(
                    sim,
                    LOAD_FAILED_EVENT,
                    serde_json::json!({ "slot": slot_name, "code": code, "error": error }),
                );
                LoadAnswer {
                    slot: slot_name,
                    at,
                    answer: answer_for(&e),
                    loaded: None,
                    code: Some(code),
                    error: Some(error),
                }
            }
        };
        self.events_seen = sim.events().end();
        let mut events = vec![
            direct(at, LOAD_ACTION, answer.answer),
            direct(at + 1, LOAD_ACTION, 0.0),
        ];
        self.last_load = Some(answer);
        events.extend(self.attach(sim));
        events
    }

    /// Waits for every write and reports what the host did.
    pub fn finish(mut self) -> serde_json::Value {
        self.writer.flush();
        self.collect();
        serde_json::json!({
            "written": self.written,
            "deleted": self.deleted,
            "last": self.last_write,
            "load": self.last_load,
            "problems": self.problems,
        })
    }
}

fn direct(tick: u64, action: &str, value: f32) -> InputEvent {
    InputEvent {
        tick,
        input: None,
        action: Some(action.to_string()),
        value,
        ..InputEvent::default()
    }
}

fn push_event(sim: &mut Sim, kind: &str, detail: serde_json::Value) {
    let tick = sim.tick();
    if let Some(mut log) = sim.world.get_resource_mut::<EventLog>() {
        log.push(tick, kind, None, None, detail);
    }
}

/// The newest slot that would load (latest write time, then the higher tick, then the name).
fn newest(slots: Option<&SaveSlots>) -> Option<String> {
    slots?
        .slots
        .iter()
        .filter(|s| s.loads)
        .max_by(|a, b| {
            (a.saved_unix, a.tick)
                .cmp(&(b.saved_unix, b.tick))
                .then_with(|| b.slot.cmp(&a.slot))
        })
        .map(|s| s.slot.clone())
}

fn slot_entry(i: &SlotInfo, format: &SaveFormat) -> SaveSlot {
    match &i.header {
        Some(h) => {
            let problem = if h.game != format.game {
                Some(format!("save of game `{}`", h.game))
            } else if h.version > format.version {
                Some(format!(
                    "save version {} is newer than {}",
                    h.version, format.version
                ))
            } else {
                // Packs the save needs (decision 0625): the menu says which before a load.
                crate::check_packs(&h.packs, &engine_host::packs::packs())
                    .err()
                    .and_then(|e| e.0.first().map(|d| d.message.clone()))
            };
            SaveSlot {
                slot: i.slot.clone(),
                label: h.label.clone(),
                tick: h.tick,
                saved_unix: h.saved_unix,
                loads: problem.is_none(),
                problem,
            }
        }
        None => SaveSlot {
            slot: i.slot.clone(),
            label: String::new(),
            tick: 0,
            saved_unix: 0,
            // Only the backup can be loaded; the menu shows the slot as damaged.
            loads: false,
            problem: Some(i.problem.clone().unwrap_or_else(|| "no header".into())),
        },
    }
}

/// `{save:<slot>}` and `{save:<slot>.<field>}` texts.
fn labels(slots: &SaveSlots) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for s in &slots.slots {
        let state = if s.loads { "ready" } else { "damaged" };
        let shown = if !s.loads {
            "Damaged".to_string()
        } else if s.label.is_empty() {
            s.slot.clone()
        } else {
            s.label.clone()
        };
        out.insert(s.slot.clone(), shown);
        out.insert(format!("{}.label", s.slot), s.label.clone());
        out.insert(format!("{}.tick", s.slot), s.tick.to_string());
        out.insert(format!("{}.time", s.slot), utc_text(s.saved_unix));
        out.insert(format!("{}.state", s.slot), state.to_string());
    }
    out
}

/// `YYYY-MM-DD HH:MM` (UTC) for seconds since 1970.
pub fn utc_text(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let secs = unix % 86_400;
    // Days to a civil date (proleptic Gregorian), after H. Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3_600,
        (secs % 3_600) / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_text_matches_known_dates() {
        assert_eq!(utc_text(0), "1970-01-01 00:00");
        assert_eq!(utc_text(951_782_400), "2000-02-29 00:00");
        assert_eq!(utc_text(1_796_540_400), "2026-12-06 07:00");
    }

    #[test]
    fn newest_takes_the_latest_loadable_slot() {
        let s = |slot: &str, t: u64, loads: bool| SaveSlot {
            slot: slot.into(),
            label: String::new(),
            tick: 1,
            saved_unix: t,
            loads,
            problem: None,
        };
        let slots = SaveSlots {
            slots: vec![s("a", 5, true), s("b", 9, false), s("c", 7, true)],
        };
        assert_eq!(newest(Some(&slots)).as_deref(), Some("c"));
        assert_eq!(newest(Some(&SaveSlots::default())), None);
    }

    fn err(code: &'static str) -> Errors {
        engine_core::Diagnostic::error(code, "x").into()
    }

    // Each load error has its own stable answer number (TLS-10: a swapped arm survived).
    #[test]
    fn answers_are_stable_per_error_code() {
        let cases = [
            (codes::NOT_FOUND, -1.0),
            (codes::CORRUPT, -2.0),
            (codes::FORMAT, -2.0),
            (codes::IO, -2.0),
            (codes::NEWER, -3.0),
            (codes::OTHER_GAME, -4.0),
            (codes::BAD_SLOT, -5.0),
            (codes::MIGRATION, -6.0),
            (codes::META, -7.0),
            (codes::PACKS, -8.0),
        ];
        for (code, want) in cases {
            assert_eq!(answer_for(&err(code)), want, "{code}");
        }
        assert_eq!(answer_for(&Errors::default()), -7.0);
    }

    #[test]
    fn utc_text_shows_minutes_and_hours() {
        assert_eq!(utc_text(12 * 3_600 + 34 * 60 + 59), "1970-01-01 12:34");
        assert_eq!(utc_text(86_400 * 365 + 3_600 + 60), "1971-01-01 01:01");
        assert_eq!(utc_text(951_782_400 + 86_400), "2000-03-01 00:00");
    }

    fn header(game: &str, version: u32, label: &str) -> crate::format::SaveHeader {
        let v = serde_json::json!({
            "format": 1, "game": game, "version": version, "tick": 42, "rng": 0,
            "label": label, "saved_unix": 3_600, "engine": "t", "scene_bytes": 0,
            "modules": [], "sha256": ""
        });
        serde_json::from_value(v).expect("header json")
    }

    fn info(slot: &str, header: Option<crate::format::SaveHeader>) -> SlotInfo {
        SlotInfo {
            slot: slot.into(),
            bytes: 1,
            header,
            problem: None,
            has_backup: false,
        }
    }

    fn format(version: u32) -> SaveFormat {
        SaveFormat {
            game: "g".into(),
            version,
            ..SaveFormat::default()
        }
    }

    #[test]
    fn slot_entry_judges_game_and_version() {
        let f = format(2);
        let ok = slot_entry(&info("a", Some(header("g", 2, "L"))), &f);
        assert!(ok.loads && ok.problem.is_none());
        assert_eq!((ok.tick, ok.saved_unix, ok.label.as_str()), (42, 3_600, "L"));
        let older = slot_entry(&info("a", Some(header("g", 1, ""))), &f);
        assert!(older.loads, "an older version loads through migrations");
        let newer = slot_entry(&info("a", Some(header("g", 3, ""))), &f);
        assert!(!newer.loads && newer.problem.is_some());
        let other = slot_entry(&info("a", Some(header("h", 2, ""))), &f);
        assert!(!other.loads && other.problem.is_some());
        let none = slot_entry(&info("a", None), &f);
        assert!(!none.loads);
        assert_eq!(none.problem.as_deref(), Some("no header"));
    }

    #[test]
    fn labels_name_every_slot_field() {
        let f = format(1);
        let slots = SaveSlots {
            slots: vec![
                slot_entry(&info("one", Some(header("g", 1, "Camp"))), &f),
                slot_entry(&info("two", Some(header("g", 1, ""))), &f),
                slot_entry(&info("bad", None), &f),
            ],
        };
        let l = labels(&slots);
        assert_eq!(l["one"], "Camp");
        assert_eq!(l["two"], "two");
        assert_eq!(l["bad"], "Damaged");
        assert_eq!(l["one.label"], "Camp");
        assert_eq!(l["one.tick"], "42");
        assert_eq!(l["one.time"], "1970-01-01 01:00");
        assert_eq!(l["one.state"], "ready");
        assert_eq!(l["bad.state"], "damaged");
        assert_eq!(l.len(), 15);
    }
}

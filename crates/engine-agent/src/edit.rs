//! Edit operations. Each edit is applied to the scene as data, validated against the schema,
//! and only then written (files: atomically, in canonical form; sessions: reloaded into the
//! live world keeping tick and RNG). A refused edit changes nothing.
//!
//! An edit addresses exactly one target: a scene file (`scene`) or a live session
//! (`session`). File edits never touch running sessions; session edits never touch files until
//! `session_save`. See docs/decisions/0009-live-sessions-and-files.md.

use crate::{Agent, Op, codes, op, read_text, write_atomic};
use engine_core::builtin::SceneRef;
use engine_core::hierarchy::{self, ChildOf};
use engine_core::live_edit::{LiveIds, LiveWorld};
use engine_core::scene::{self, Scene, SceneEntity};
use engine_core::scene_index::{Changed, SceneIndex};
use engine_core::spatial::{Quat, Transform, Vec3};
use engine_core::{Diagnostic, Errors, Registry};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "entity_create",
            "Add an entity (id defaults to the next free id) with optional name and components. \
             Target: `scene` (file) or `session` (live world).",
            true,
            entity_create,
        ),
        op(
            "entity_update",
            "Rename an entity and/or set and remove several components in one validated edit.",
            true,
            entity_update,
        ),
        op(
            "entity_delete",
            "Remove an entity and its children (through `ChildOf`, all levels); `diff.removed` \
             lists every id removed. `keep_children: true` removes only the entity and leaves its \
             children where they are, detached. Fails if other entities still refer to a removed \
             entity.",
            true,
            entity_delete,
        ),
        op(
            "entity_attach",
            "Make an entity a child of another without moving it: adds `ChildOf` with the local \
             placement that keeps it where it is. It then follows the parent. To detach, remove \
             `ChildOf` (`component_remove`); to move a child, set its `ChildOf`.",
            true,
            entity_attach,
        ),
        op(
            "component_set",
            "Add or replace one component on an entity.",
            true,
            component_set,
        ),
        op(
            "component_remove",
            "Remove one component from an entity.",
            true,
            component_remove,
        ),
        op(
            "resource_set",
            "Add or replace one scene resource (e.g. `PhysicsSettings`, `InputConfig`, `AmbientLight`, \
             `FixedStep`).",
            true,
            resource_set,
        ),
        op(
            "resource_remove",
            "Remove one scene resource.",
            true,
            resource_remove,
        ),
    ]
}

/// Operations that edit a scene file through the [`SceneCache`]. Any other operation first
/// has pending scene text written (see [`Agent::call`]).
pub(crate) const CACHED_EDITS: [&str; 7] = [
    "entity_create",
    "entity_update",
    "entity_delete",
    "component_set",
    "component_remove",
    "resource_set",
    "resource_remove",
];

/// Scene files kept indexed between edits (decision 0270), so an edit checks and rewrites
/// only what it touches instead of the whole scene. An entry is used only while the file on
/// disk still holds exactly the text this process last wrote; anything else (a hand edit,
/// another process, another operation) drops it and the whole-scene path runs.
///
/// Inside `batch_run` the text is written once, when the batch ends or before the next
/// operation that is not an edit, instead of after every step.
#[derive(Default)]
pub(crate) struct SceneCache {
    entries: Vec<CachedScene>,
    /// True while a batch runs: edits mark the entry dirty instead of writing, and edits of
    /// a live session are loaded into its world together (see [`SessionEdits`]).
    pub(crate) deferred: bool,
    /// Set when loading a session's pending edits failed: the batch then runs those steps
    /// again one at a time, to stop at the step at fault with its own message.
    pub(crate) load_failed: bool,
    /// Test switch: every edit takes the whole-scene path.
    pub(crate) off: bool,
}

/// A live session's scene kept indexed between edits. Outside a batch each edit still
/// reloads the world (so a refused edit is refused at once), but skips the two snapshots and
/// the comparison. Inside `batch_run`, edits in a row are loaded into the world once.
pub(crate) struct SessionEdits {
    index: SceneIndex,
    /// Log lines of edits not yet loaded into the world (empty: the world is current).
    pending: Vec<String>,
}

impl SessionEdits {
    pub(crate) fn pending(&self) -> bool {
        !self.pending.is_empty()
    }
}

/// Loads a session's pending edits into its world. On failure the world is as it was before
/// those edits and `load_failed` is set.
pub(crate) fn load_pending(agent: &mut Agent, id: &str) -> Result<(), Errors> {
    let Some(session) = agent.sessions.get_mut(id) else {
        return Ok(());
    };
    let Some(mut edits) = session.edits.take() else {
        return Ok(());
    };
    if !edits.pending() {
        session.edits = Some(edits);
        return Ok(());
    }
    session.live = None;
    match session.sim.reload_scene(&edits.index.to_scene()) {
        Ok(()) => {
            for line in edits.pending.drain(..) {
                session.log("edit", line);
            }
            session.edits = Some(edits);
            Ok(())
        }
        Err(e) => {
            agent.scenes.load_failed = true;
            Err(without_positions(e, None))
        }
    }
}

/// True when session `id` has edits not yet loaded into its world.
pub(crate) fn has_pending(agent: &Agent, id: &str) -> bool {
    agent
        .sessions
        .get(id)
        .is_some_and(|s| s.edits.as_ref().is_some_and(SessionEdits::pending))
}

/// The indexed path for a live session. `Ok(None)`: not taken, nothing changed.
fn indexed_session<T>(
    agent: &mut Agent,
    id: &str,
    mut edit: impl FnMut(&mut Edits) -> Option<T>,
    line: impl FnOnce(&T) -> String,
) -> Result<Option<(String, T)>, Errors> {
    let deferred = agent.scenes.deferred;
    let registry = agent.engine.registry();
    let Some(session) = agent.sessions.get_mut(id) else {
        return Ok(None);
    };
    let mut edits = match session.edits.take() {
        Some(e) => Some(e),
        None => {
            let scene = session.sim.snapshot();
            SceneIndex::new(&scene, registry).map(|index| SessionEdits {
                index,
                pending: Vec::new(),
            })
        }
    };
    let mut out = None;
    if let Some(e) = &mut edits
        && let Some(t) = edit(&mut Edits::Index(&mut e.index, registry))
    {
        let line = line(&t);
        // The world is built again now or when the batch loads it: entities change.
        session.live = None;
        if deferred {
            e.pending.push(line);
            out = Some(t);
        } else if session.sim.reload_scene(&e.index.to_scene()).is_ok() {
            session.log("edit", line);
            out = Some(t);
        } else {
            // Refused by the world (a module's own check): the whole-scene path reports it.
            edits = None;
        }
    }
    session.edits = edits;
    Ok(out.map(|t| (format!("session {id}"), t)))
}

/// Edits of a live session made in place (decision 0350). `Ok(None)`: not taken, nothing
/// changed, and the caller goes on to the reload paths, which report any problem.
fn live_session<T>(
    agent: &mut Agent,
    id: &str,
    edit: &mut impl FnMut(&mut Edits) -> Option<T>,
    line: impl FnOnce(&T) -> String,
) -> Result<Option<(String, T)>, Errors> {
    // A batch that already holds edits for one reload goes on holding them: loading them now
    // would cost a reload per edit, and edits must keep their order.
    if has_pending(agent, id) {
        return Ok(None);
    }
    let Some(session) = agent.sessions.get_mut(id) else {
        return Ok(None);
    };
    let mut ids = match session.live.take() {
        Some(ids) => ids,
        None => LiveIds::of(&mut session.sim.world),
    };
    let out = edit(&mut Edits::Live(LiveWorld::new(&mut session.sim, &mut ids)));
    session.live = Some(ids);
    let Some(t) = out else {
        return Ok(None);
    };
    // The indexed copy no longer matches the world.
    session.edits = None;
    session.log("edit", line(&t));
    Ok(Some((format!("session {id}"), t)))
}

/// What an edit's fast path works on: a scene file's index, or a live world changed in place.
/// Both answer the same calls the same way (`None`: not taken, nothing changed).
pub(crate) enum Edits<'a> {
    Index(&'a mut SceneIndex, &'a Registry),
    Live(LiveWorld<'a>),
}

impl Edits<'_> {
    fn entity(&self, id: u64) -> Option<SceneEntity> {
        match self {
            // A copy: the caller changes it into the edit's new value.
            Edits::Index(index, _) => index.entity(id).cloned(),
            Edits::Live(live) => live.entity(id),
        }
    }

    fn next_id(&self) -> u64 {
        match self {
            Edits::Index(index, _) => index.next_id(),
            Edits::Live(live) => live.next_id(),
        }
    }

    fn create(&mut self, e: &SceneEntity) -> Option<Changed> {
        match self {
            Edits::Index(index, registry) => index.create(e, registry),
            Edits::Live(live) => live.create(e),
        }
    }

    fn replace(&mut self, e: &SceneEntity) -> Option<Changed> {
        match self {
            Edits::Index(index, registry) => index.replace(e, registry),
            Edits::Live(live) => live.replace(e),
        }
    }

    fn delete(&mut self, id: u64) -> Option<Changed> {
        match self {
            Edits::Index(index, _) => index.delete(id),
            Edits::Live(live) => live.delete(id),
        }
    }

    fn set_resource(&mut self, name: &str, value: &Value) -> Option<bool> {
        match self {
            Edits::Index(index, registry) => index.set_resource(name, value, registry),
            Edits::Live(live) => live.set_resource(name, value),
        }
    }

    fn remove_resource(&mut self, name: &str) -> Option<()> {
        match self {
            Edits::Index(index, _) => index.remove_resource(name),
            Edits::Live(live) => live.remove_resource(name),
        }
    }
}

struct CachedScene {
    path: PathBuf,
    shown: String,
    index: SceneIndex,
    /// The file's text as last written or read by this process (stale while `dirty`).
    disk: String,
    /// The index is ahead of the file.
    dirty: bool,
}

/// Most scenes kept indexed at once (memory rule: every cache bounded).
const CACHE_KEEP: usize = 4;

impl SceneCache {
    fn take(&mut self, path: &Path) -> Option<CachedScene> {
        let at = self.entries.iter().position(|e| e.path == path)?;
        Some(self.entries.remove(at))
    }

    /// Drops the indexed copy of a scene that was just written another way (a merge), so the
    /// next edit reads the file again. A pending copy would overwrite that write: callers flush
    /// first.
    pub(crate) fn forget(&mut self, path: &Path) {
        self.take(path);
    }

    /// Writes every scene whose text is pending.
    pub(crate) fn flush(&mut self) -> Result<(), Errors> {
        let mut result = Ok(());
        for e in &mut self.entries {
            if e.dirty {
                e.disk = e.index.to_text();
                e.dirty = false;
                if let Err(err) = write_atomic(&e.path, &e.shown, e.disk.as_bytes()) {
                    result = Err(err);
                }
            }
        }
        if result.is_err() {
            // What is on disk is no longer known.
            self.entries.clear();
        }
        result
    }

    fn keep(&mut self, entry: CachedScene) -> Result<(), Errors> {
        let mut result = Ok(());
        while self.entries.len() >= CACHE_KEEP {
            let old = self.entries.remove(0);
            if old.dirty {
                result = write_atomic(&old.path, &old.shown, old.index.to_text().as_bytes());
            }
        }
        self.entries.push(entry);
        result
    }

    /// Remembers a scene the whole-scene path just wrote (`text` is canonical, `index` is
    /// made from it).
    fn remember(&mut self, path: &Path, shown: &str, text: String, index: Option<SceneIndex>) {
        self.take(path);
        if let Some(index) = index {
            // Evicted entries are never dirty here: this runs outside a batch's edits or
            // right after `flush`.
            let _ = self.keep(CachedScene {
                path: path.to_path_buf(),
                shown: shown.to_string(),
                index,
                disk: text,
                dirty: false,
            });
        }
    }
}

fn change_of(c: &Changed) -> Diff {
    let mut d = Diff::default();
    match (&c.before, &c.after) {
        (None, Some(n)) => d.added.push(n.id),
        (Some(o), None) => d.removed.push(o.id),
        (Some(o), Some(n)) => {
            let ok: BTreeSet<&String> = o.components.keys().collect();
            let nk: BTreeSet<&String> = n.components.keys().collect();
            let change = EntityChange {
                id: n.id,
                renamed: o.name != n.name,
                added: nk.difference(&ok).map(|s| s.to_string()).collect(),
                removed: ok.difference(&nk).map(|s| s.to_string()).collect(),
                modified: ok
                    .intersection(&nk)
                    .filter(|k| o.components[**k] != n.components[**k])
                    .map(|s| s.to_string())
                    .collect(),
            };
            if change.renamed
                || !change.added.is_empty()
                || !change.removed.is_empty()
                || !change.modified.is_empty()
            {
                d.changed.push(change);
            }
        }
        (None, None) => {}
    }
    d
}

/// Runs `edit` on the indexed copy of a scene file, when there is a current one, and writes
/// the result (or leaves it pending inside a batch). `Ok(None)` means the indexed path does
/// not apply (no entry, the file changed underneath, a session target, or the edit is not
/// plainly valid): nothing changed and the caller runs [`apply`], which reports problems.
fn indexed<T>(
    agent: &mut Agent,
    target: &EditTarget,
    mut edit: impl FnMut(&mut Edits) -> Option<T>,
    line: impl Fn(&T) -> String,
) -> Result<Option<(String, T)>, Errors> {
    if agent.scenes.off {
        return Ok(None);
    }
    if let (None, Some(id)) = (&target.scene, &target.session) {
        if let Some(out) = live_session(agent, id, &mut edit, &line)? {
            return Ok(Some(out));
        }
        return indexed_session(agent, id, edit, line);
    }
    let (Some(file), None) = (&target.scene, &target.session) else {
        return Ok(None);
    };
    let Ok(path) = agent.resolve(file) else {
        return Ok(None);
    };
    let Some(mut entry) = agent.scenes.take(&path) else {
        return Ok(None);
    };
    if !entry.dirty && !std::fs::read(&path).is_ok_and(|bytes| bytes == entry.disk.as_bytes()) {
        return Ok(None); // changed underneath: the entry is dropped
    }
    let Some(out) = edit(&mut Edits::Index(&mut entry.index, agent.registry())) else {
        // Unchanged; keep it for the whole-scene path's flush and for later edits.
        agent.scenes.keep(entry)?;
        return Ok(None);
    };
    if agent.scenes.deferred {
        entry.dirty = true;
    } else {
        entry.disk = entry.index.to_text();
        write_atomic(&path, file, entry.disk.as_bytes())?;
    }
    entry.shown = file.clone();
    agent.scenes.keep(entry)?;
    Ok(Some((file.clone(), out)))
}

/// An entity edit on the indexed path, falling back to `change` on the whole scene.
fn entity_edit(
    agent: &mut Agent,
    target: &EditTarget,
    fast: impl FnMut(&mut Edits) -> Option<Changed>,
    change: impl FnOnce(&mut Scene, &str) -> Result<(), Errors>,
) -> Result<(String, Diff, Option<u64>), Errors> {
    if let Some((shown, c)) = indexed(agent, target, fast, |c| format!("{:?}", change_of(c)))? {
        let id = c.after.as_ref().or(c.before.as_ref()).map(|e| e.id);
        return Ok((shown, change_of(&c), id));
    }
    let (shown, diff) = apply(agent, target, change)?;
    Ok((shown, diff, None))
}

/// The entity `id` with `set` added or replaced and `remove` taken away, as the indexed
/// path's form of an update. `None` when the entity or a component to remove is missing.
fn updated(
    edits: &Edits,
    id: u64,
    name: Option<&String>,
    set: &Map<String, Value>,
    remove: &[String],
) -> Option<SceneEntity> {
    let mut e = edits.entity(id)?;
    if let Some(name) = name {
        e.name = (!name.is_empty()).then(|| name.clone());
    }
    for (k, v) in set {
        e.components.insert(k.clone(), v.clone());
    }
    for k in remove {
        e.components.remove(k)?;
    }
    owned(&mut e, set, remove);
    Some(e)
}

/// On a prefab copy, components an edit sets or removes become the copy's own (decision 0345).
fn owned(e: &mut SceneEntity, set: &Map<String, Value>, remove: &[String]) {
    engine_core::prefab::mark_owned(
        e,
        set.keys()
            .map(String::as_str)
            .chain(remove.iter().map(String::as_str)),
    );
}

/// Where an edit goes. Exactly one of `scene` and `session` must be set.
#[derive(Deserialize, JsonSchema, Clone)]
pub struct EditTarget {
    /// Scene file to edit, e.g. `scenes/main.scene.json`.
    pub scene: Option<String>,
    /// Live session id (from session_start) to edit instead of a file.
    pub session: Option<String>,
}

/// What an edit changed.
#[derive(Serialize, JsonSchema, Default, Debug, PartialEq)]
pub struct Diff {
    pub added: Vec<u64>,
    pub removed: Vec<u64>,
    pub changed: Vec<EntityChange>,
}

#[derive(Serialize, JsonSchema, Debug, PartialEq)]
pub struct EntityChange {
    pub id: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub renamed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modified: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct EditOutput {
    /// The scene file or session that was changed.
    pub target: String,
    /// The entity the edit was about.
    pub id: u64,
    pub diff: Diff,
}

/// Entity `id` of `s`, borrowed.
fn find(s: &Scene, id: u64) -> Option<&SceneEntity> {
    s.entities.iter().find(|e| e.id == id)
}

pub fn diff(old: &Scene, new: &Scene) -> Diff {
    let ids = |s: &Scene| s.entities.iter().map(|e| e.id).collect::<BTreeSet<u64>>();
    let (a, b) = (ids(old), ids(new));
    let mut d = Diff {
        added: b.difference(&a).copied().collect(),
        removed: a.difference(&b).copied().collect(),
        changed: Vec::new(),
    };
    for id in a.intersection(&b) {
        // Both are there: `id` is in both id sets.
        let (Some(o), Some(n)) = (find(old, *id), find(new, *id)) else {
            continue;
        };
        let ok: BTreeSet<&String> = o.components.keys().collect();
        let nk: BTreeSet<&String> = n.components.keys().collect();
        let change = EntityChange {
            id: *id,
            renamed: o.name != n.name,
            added: nk.difference(&ok).map(|s| s.to_string()).collect(),
            removed: ok.difference(&nk).map(|s| s.to_string()).collect(),
            modified: ok
                .intersection(&nk)
                .filter(|k| o.components[**k] != n.components[**k])
                .map(|s| s.to_string())
                .collect(),
        };
        if change.renamed
            || !change.added.is_empty()
            || !change.removed.is_empty()
            || !change.modified.is_empty()
        {
            d.changed.push(change);
        }
    }
    d
}

/// Line numbers would refer to text that was never written, so a refused edit reports the JSON
/// pointer (still exact) instead.
fn without_positions(mut e: Errors, file: Option<&str>) -> Errors {
    for d in &mut e.0 {
        d.line = None;
        d.column = None;
        if let Some(f) = file {
            d.file = Some(f.to_string());
        }
    }
    e
}

fn entity_mut<'a>(s: &'a mut Scene, id: u64, target: &str) -> Result<&'a mut SceneEntity, Errors> {
    let ids: Vec<String> = s.entities.iter().take(20).map(|e| e.id.to_string()).collect();
    s.entities.iter_mut().find(|e| e.id == id).ok_or_else(|| {
        Errors::from(
            Diagnostic::error(codes::NO_ENTITY, format!("{target} has no entity {id}"))
                .entity(id)
                .fix(format!("existing ids: {}", ids.join(", "))),
        )
    })
}

/// Applies `change` to the target, validates, then writes. Returns the diff.
pub(crate) fn apply(
    agent: &mut Agent,
    target: &EditTarget,
    change: impl FnOnce(&mut Scene, &str) -> Result<(), Errors>,
) -> Result<(String, Diff), Errors> {
    match (&target.scene, &target.session) {
        (Some(file), None) => {
            let path = agent.resolve(file)?;
            agent.scenes.flush()?;
            let text = read_text(&path, file)?;
            let old = scene::parse(&text).map_err(|e| e.with_file(file))?;
            // A game's declared components count as types here (decision 0366).
            let registry = agent.registry_for(path.parent().unwrap_or(Path::new("")))?;
            // The file must already be valid; otherwise report its own problems first.
            scene::format_text(&text, &registry).map_err(|e| e.with_file(file))?;
            let mut new = old.clone();
            change(&mut new, file)?;
            let candidate = new.to_text();
            let canonical =
                scene::format_text(&candidate, &registry).map_err(|e| without_positions(e, Some(file)))?;
            let written = scene::parse(&canonical).map_err(|e| without_positions(e, Some(file)))?;
            let d = diff(&old, &written);
            write_atomic(&path, file, canonical.as_bytes())?;
            // The indexed path keeps the engine's registry, so a game that declares
            // components takes the whole-scene path for its next edit too.
            let index = match &registry {
                crate::GameRegistry::Engine(r) => SceneIndex::new(&written, r),
                crate::GameRegistry::Game(_) => None,
            };
            agent.scenes.remember(&path, file, canonical, index);
            Ok((file.clone(), d))
        }
        (None, Some(id)) => {
            load_pending(agent, id)?;
            let session = crate::session::get_mut(agent, id)?;
            let old = session.sim.snapshot();
            let mut new = old.clone();
            change(&mut new, &format!("session {id}"))?;
            session
                .sim
                .reload(&new.to_text())
                .map_err(|e| without_positions(e, None))?;
            let d = diff(&old, &session.sim.snapshot());
            session.log("edit", format!("{d:?}"));
            Ok((format!("session {id}"), d))
        }
        _ => Err(Diagnostic::error(
            codes::TARGET,
            "an edit needs exactly one of `scene` and `session`",
        )
        .fix("pass `scene` to edit a file, or `session` to edit a live world")
        .into()),
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct EntityCreateInput {
    #[serde(flatten)]
    pub target: EditTarget,
    /// Stable id; default: one more than the largest id in use.
    pub id: Option<u64>,
    pub name: Option<String>,
    /// Components keyed by type name, e.g. {"Position": {"x": 0, "y": 1, "z": 0}}.
    #[serde(default)]
    pub components: Map<String, Value>,
}

fn entity_create(agent: &mut Agent, input: EntityCreateInput) -> Result<EditOutput, Errors> {
    let mut new_id = 0;
    let fast = |edits: &mut Edits| {
        let id = input.id.unwrap_or_else(|| edits.next_id());
        edits.create(&SceneEntity {
            id,
            name: input.name.clone(),
            components: input.components.clone().into_iter().collect(),
        })
    };
    let (target, diff, fast_id) = entity_edit(agent, &input.target, fast, |s, t| {
        let id = input
            .id
            .unwrap_or_else(|| s.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1);
        if s.entities.iter().any(|e| e.id == id) {
            return Err(
                Diagnostic::error(codes::EXISTS, format!("{t} already has entity {id}"))
                    .entity(id)
                    .fix("omit `id` to get the next free one")
                    .into(),
            );
        }
        new_id = id;
        s.entities.push(SceneEntity {
            id,
            name: input.name.clone(),
            components: input.components.clone().into_iter().collect(),
        });
        Ok(())
    })?;
    Ok(EditOutput {
        target,
        id: fast_id.unwrap_or(new_id),
        diff,
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct EntityUpdateInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    /// New name; an empty string removes the name.
    pub name: Option<String>,
    /// Components to add or replace.
    #[serde(default)]
    pub set: Map<String, Value>,
    /// Component type names to remove.
    #[serde(default)]
    pub remove: Vec<String>,
}

fn entity_update(agent: &mut Agent, input: EntityUpdateInput) -> Result<EditOutput, Errors> {
    let id = input.id;
    let fast = |edits: &mut Edits| {
        let e = updated(edits, id, input.name.as_ref(), &input.set, &input.remove)?;
        edits.replace(&e)
    };
    let (target, diff, _) = entity_edit(agent, &input.target, fast, |s, t| {
        let e = entity_mut(s, id, t)?;
        if let Some(name) = &input.name {
            e.name = (!name.is_empty()).then(|| name.clone());
        }
        for (k, v) in &input.set {
            e.components.insert(k.clone(), v.clone());
        }
        for k in &input.remove {
            if e.components.remove(k).is_none() {
                return Err(
                    Diagnostic::error(codes::NOT_FOUND, format!("entity {id} has no `{k}`"))
                        .entity(id)
                        .component(k.clone())
                        .into(),
                );
            }
        }
        owned(e, &input.set, &input.remove);
        Ok(())
    })?;
    Ok(EditOutput { target, id, diff })
}

#[derive(Deserialize, JsonSchema)]
pub struct EntityDeleteInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    /// Remove only this entity: its direct children lose `ChildOf` and keep their place in the
    /// world as their `Transform` (default false: they are removed with it).
    #[serde(default)]
    pub keep_children: bool,
}

/// The parent an entity's `ChildOf` names, read from scene data.
fn parent_in(e: &SceneEntity) -> Option<u64> {
    e.components.get("ChildOf")?.get("parent")?.as_u64()
}

/// Ids of every descendant of `id` in `s` through `ChildOf`, ascending (decision 0344).
fn descendants_in(s: &Scene, id: u64) -> BTreeSet<u64> {
    let mut found = BTreeSet::new();
    let mut stack = vec![id];
    while let Some(at) = stack.pop() {
        for e in &s.entities {
            // `found.insert` refuses a repeat, so a cycle cannot loop.
            if parent_in(e) == Some(at) && e.id != id && found.insert(e.id) {
                stack.push(e.id);
            }
        }
    }
    found
}

fn entity_delete(agent: &mut Agent, input: EntityDeleteInput) -> Result<EditOutput, Errors> {
    let id = input.id;
    // The indexed path removes an entity nothing refers to, so it never has children.
    let fast = |edits: &mut Edits| edits.delete(id);
    let (target, diff, _) = entity_edit(agent, &input.target, fast, |s, t| {
        entity_mut(s, id, t)?;
        if input.keep_children {
            // Where each direct child is now, read before anything changes.
            let kids: Vec<(u64, Transform)> = s
                .entities
                .iter()
                .filter(|e| e.id != id && parent_in(e) == Some(id))
                .map(|e| (e.id, world_placement(s, e.id, 0)))
                .collect();
            for (child, at) in kids {
                let e = entity_mut(s, child, t)?;
                e.components.remove("ChildOf");
                e.components.insert("Transform".into(), transform_json(&at));
                // The renderer takes `Position` as the translation when there is one.
                if e.components.contains_key("Position") {
                    let p = &at.translation;
                    e.components.insert(
                        "Position".into(),
                        serde_json::json!({ "x": p.x, "y": p.y, "z": p.z }),
                    );
                }
            }
            s.entities.retain(|e| e.id != id);
        } else {
            let gone = descendants_in(s, id);
            s.entities.retain(|e| e.id != id && !gone.contains(&e.id));
        }
        Ok(())
    })?;
    Ok(EditOutput { target, id, diff })
}

/// A `Transform` as scene data.
fn transform_json(t: &Transform) -> Value {
    let xyz = |v: Vec3| serde_json::json!({ "x": v.x, "y": v.y, "z": v.z });
    serde_json::json!({
        "translation": xyz(t.translation),
        "rotation": { "x": t.rotation.x, "y": t.rotation.y, "z": t.rotation.z, "w": t.rotation.w },
        "scale": xyz(t.scale),
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct EntityAttachInput {
    #[serde(flatten)]
    pub target: EditTarget,
    /// The entity that becomes the child.
    pub id: u64,
    /// The entity it follows from now on.
    pub parent: u64,
}

pub(crate) fn vec3(v: Option<&Value>, default: f32) -> Vec3 {
    let f = |k: &str| {
        v.and_then(|v| v.get(k))
            .and_then(Value::as_f64)
            .map_or(default, |n| n as f32)
    };
    Vec3::new(f("x"), f("y"), f("z"))
}

/// A `Transform` or the placement part of a `ChildOf`, read from scene data.
pub(crate) fn placement(v: Option<&Value>) -> Transform {
    let r = v.and_then(|v| v.get("rotation"));
    let f = |k: &str, d: f32| {
        r.and_then(|r| r.get(k))
            .and_then(Value::as_f64)
            .map_or(d, |n| n as f32)
    };
    Transform {
        translation: vec3(v.and_then(|v| v.get("translation")), 0.0),
        rotation: Quat {
            x: f("x", 0.0),
            y: f("y", 0.0),
            z: f("z", 0.0),
            w: f("w", 1.0),
        },
        scale: vec3(v.and_then(|v| v.get("scale")), 1.0),
    }
}

/// Where an entity is in the world, from scene data alone: through its `ChildOf` chain if it
/// has one (a file may hold an older `Transform` for a child), else its `Transform` with
/// `Position` as the translation.
pub(crate) fn world_placement(s: &Scene, id: u64, depth: usize) -> Transform {
    let Some(e) = s.entities.iter().find(|e| e.id == id) else {
        return Transform::default();
    };
    let link = e.components.get("ChildOf");
    let parent = link.and_then(|c| c.get("parent")).and_then(Value::as_u64);
    if let (Some(link), Some(parent)) = (link, parent)
        && depth < s.entities.len()
    {
        let local = placement(Some(link));
        return hierarchy::compose(
            &world_placement(s, parent, depth + 1),
            &ChildOf {
                parent: SceneRef(parent),
                translation: local.translation,
                rotation: local.rotation,
                scale: local.scale,
            },
        );
    }
    let mut t = placement(e.components.get("Transform"));
    if let Some(p) = e.components.get("Position") {
        t.translation = vec3(Some(p), 0.0);
    }
    t
}

fn entity_attach(agent: &mut Agent, input: EntityAttachInput) -> Result<EditOutput, Errors> {
    let (id, parent) = (input.id, input.parent);
    let (target, diff) = apply(agent, &input.target, |s, t| {
        entity_mut(s, parent, t)?;
        entity_mut(s, id, t)?;
        let mut old = s.clone();
        // Where the child is now, with any earlier parent still in place.
        let at = world_placement(&old, id, 0);
        if let Some(e) = old.entities.iter_mut().find(|e| e.id == id) {
            e.components.remove("ChildOf");
        }
        let c = hierarchy::local(&world_placement(&old, parent, 0), &at, SceneRef(parent)).ok_or_else(|| {
            Errors::from(
                Diagnostic::error(codes::BAD_INPUT, format!("entity {parent} has a scale of 0 on an axis"))
                    .entity(parent)
                    .fix("give the parent a scale that is not 0, or set `ChildOf` yourself with `component_set`"),
            )
        })?;
        let xyz = |v: Vec3| serde_json::json!({ "x": v.x, "y": v.y, "z": v.z });
        entity_mut(s, id, t)?.components.insert(
            "ChildOf".into(),
            serde_json::json!({
                "parent": parent,
                "translation": xyz(c.translation),
                "rotation": { "x": c.rotation.x, "y": c.rotation.y, "z": c.rotation.z, "w": c.rotation.w },
                "scale": xyz(c.scale),
            }),
        );
        Ok(())
    })?;
    Ok(EditOutput { target, id, diff })
}

#[derive(Deserialize, JsonSchema)]
pub struct ComponentSetInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    /// Component type name, e.g. `Velocity`.
    pub component: String,
    /// The full component value, e.g. {"x": 1, "y": 0, "z": 0}.
    pub value: Value,
}

fn component_set(agent: &mut Agent, input: ComponentSetInput) -> Result<EditOutput, Errors> {
    let id = input.id;
    let fast = |edits: &mut Edits| {
        let set = Map::from_iter([(input.component.clone(), input.value.clone())]);
        let e = updated(edits, id, None, &set, &[])?;
        edits.replace(&e)
    };
    let (target, diff, _) = entity_edit(agent, &input.target, fast, |s, t| {
        let e = entity_mut(s, id, t)?;
        e.components.insert(input.component.clone(), input.value.clone());
        engine_core::prefab::mark_owned(e, [input.component.as_str()]);
        Ok(())
    })?;
    Ok(EditOutput { target, id, diff })
}

#[derive(Deserialize, JsonSchema)]
pub struct ComponentRemoveInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    pub component: String,
}

fn component_remove(agent: &mut Agent, input: ComponentRemoveInput) -> Result<EditOutput, Errors> {
    let id = input.id;
    let fast = |edits: &mut Edits| {
        let gone = [input.component.clone()];
        let e = updated(edits, id, None, &Map::new(), &gone)?;
        edits.replace(&e)
    };
    let (target, diff, _) = entity_edit(agent, &input.target, fast, |s, t| {
        let e = entity_mut(s, id, t)?;
        if e.components.remove(&input.component).is_none() {
            return Err(Diagnostic::error(
                codes::NOT_FOUND,
                format!("entity {id} has no `{}`", input.component),
            )
            .entity(id)
            .component(input.component.clone())
            .into());
        }
        engine_core::prefab::mark_owned(e, [input.component.as_str()]);
        Ok(())
    })?;
    Ok(EditOutput { target, id, diff })
}

#[derive(Deserialize, JsonSchema)]
pub struct ResourceSetInput {
    #[serde(flatten)]
    pub target: EditTarget,
    /// Resource type name, e.g. `PhysicsSettings`.
    pub resource: String,
    /// The full resource value, e.g. {"mode": "Dim3", "gravity": {"x": 0, "y": -9.81, "z": 0}}.
    pub value: Value,
}

#[derive(Serialize, JsonSchema)]
pub struct ResourceEditOutput {
    /// The scene file or session that was changed.
    pub target: String,
    pub resource: String,
    /// True when the resource existed before the edit.
    pub replaced: bool,
}

fn resource_set(agent: &mut Agent, input: ResourceSetInput) -> Result<ResourceEditOutput, Errors> {
    let fast = |edits: &mut Edits| edits.set_resource(&input.resource, &input.value);
    if let Some((target, replaced)) =
        indexed(agent, &input.target, fast, |_| format!("{:?}", Diff::default()))?
    {
        return Ok(ResourceEditOutput {
            target,
            resource: input.resource,
            replaced,
        });
    }
    let mut replaced = false;
    let (target, _) = apply(agent, &input.target, |s, _| {
        replaced = s
            .resources
            .insert(input.resource.clone(), input.value.clone())
            .is_some();
        Ok(())
    })?;
    Ok(ResourceEditOutput {
        target,
        resource: input.resource,
        replaced,
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct ResourceRemoveInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub resource: String,
}

fn resource_remove(agent: &mut Agent, input: ResourceRemoveInput) -> Result<ResourceEditOutput, Errors> {
    let fast = |edits: &mut Edits| edits.remove_resource(&input.resource);
    if let Some((target, ())) = indexed(agent, &input.target, fast, |_| format!("{:?}", Diff::default()))? {
        return Ok(ResourceEditOutput {
            target,
            resource: input.resource,
            replaced: true,
        });
    }
    let (target, _) = apply(agent, &input.target, |s, t| {
        if s.resources.remove(&input.resource).is_none() {
            return Err(Diagnostic::error(
                codes::NOT_FOUND,
                format!("{t} has no resource `{}`", input.resource),
            )
            .fix("observe_tree or the scene file lists the resources in use")
            .into());
        }
        Ok(())
    })?;
    Ok(ResourceEditOutput {
        target,
        resource: input.resource,
        replaced: true,
    })
}

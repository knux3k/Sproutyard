//! What the script stage keeps from one tick to the next so that a steady tick allocates
//! nothing for its own bookkeeping (decision 0363), the cost counters per script file that
//! `observe_stats` shows with `scripts: true` (decision 0364), and the repeat count of a
//! script error.
//!
//! Ownership: everything here is owned by the world's `ScriptHost` (one per world). The id
//! and name maps are moved into the bridge for the script calls of a tick and moved back
//! after them (a move of the map headers, no copy). Nothing here enters the state hash: the
//! maps are a cache of what the world holds, and the counters are measurements of this
//! machine.

use bevy_ecs::prelude::*;
use bevy_ecs::query::QueryData;
use bevy_ecs::world::WorldId;
use marionette_core::scene::{SceneId, SceneName};
use std::collections::BTreeMap;

/// A query kept between ticks. Making a query state costs about ten allocations (its access
/// sets), and the stage asks four of them every tick. Remembers the world it was made for:
/// a query state used with another world would panic, so a different world makes a new one.
pub(crate) struct Kept<D: QueryData + 'static> {
    slot: Option<(WorldId, QueryState<D>)>,
}

impl<D: QueryData + 'static> Default for Kept<D> {
    fn default() -> Self {
        Self { slot: None }
    }
}

impl<D: QueryData + 'static> Kept<D> {
    pub(crate) fn get(&mut self, world: &mut World) -> &mut QueryState<D> {
        let id = world.id();
        let slot = match self.slot.take() {
            Some((w, q)) if w == id => (w, q),
            _ => (id, world.query::<D>()),
        };
        &mut self.slot.insert(slot).1
    }
}

/// Scene ids and names of every scene entity; the lowest id wins when a name repeats.
/// Rebuilt only when the world's ids or names differ from the last build, which a check
/// that allocates nothing finds out (see [`Index::refresh`]).
#[derive(Default)]
pub(crate) struct Index {
    pub(crate) ids: BTreeMap<u64, Entity>,
    pub(crate) names: BTreeMap<String, u64>,
    query: Kept<(Entity, &'static SceneId, Option<&'static SceneName>)>,
}

impl Index {
    /// Makes `ids` and `names` what a fresh build would give for `world`.
    pub(crate) fn refresh(&mut self, world: &mut World) {
        let Self { ids, names, query } = self;
        let q = query.get(world);
        if !same(ids, names, q, world) {
            ids.clear();
            names.clear();
            for (e, id, name) in q.iter(world) {
                ids.insert(id.0, e);
                if let Some(n) = name {
                    names
                        .entry(n.0.clone())
                        .and_modify(|v: &mut u64| *v = (*v).min(id.0))
                        .or_insert(id.0);
                }
            }
        }
    }
}

/// True when a build would give exactly `ids` and `names`: every entity is in `ids` under
/// its id and nothing else is; every named entity's name maps to an id no higher than its
/// own; and every entry of `names` is the id of an entity that has that name (so it is the
/// lowest one, and no entry is left over from a renamed or removed entity).
fn same(
    ids: &BTreeMap<u64, Entity>,
    names: &BTreeMap<String, u64>,
    q: &mut QueryState<(Entity, &'static SceneId, Option<&'static SceneName>)>,
    world: &World,
) -> bool {
    let (mut count, mut claimed) = (0usize, 0usize);
    for (e, id, name) in q.iter(world) {
        count += 1;
        if ids.get(&id.0) != Some(&e) {
            return false;
        }
        if let Some(n) = name {
            match names.get(&n.0) {
                Some(&lowest) if lowest == id.0 => claimed += 1,
                Some(&lowest) if lowest < id.0 => {}
                _ => return false,
            }
        }
    }
    count == ids.len() && claimed == names.len()
}

/// Cost of one script file since its world's scripts were loaded. Turns of every entity that
/// runs the file count here; time spent in files it imports counts for it too.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct FileCost {
    /// Calls into the file: one per entity per tick, plus `onDestroy` calls.
    pub turns: u64,
    /// Wall time of those calls, nanoseconds.
    pub nanos: u64,
    /// The longest single call, nanoseconds.
    pub max_nanos: u64,
    /// Calls that threw.
    pub errors: u64,
}

impl FileCost {
    pub(crate) fn add(&mut self, nanos: u64, failed: bool) {
        self.turns += 1;
        self.nanos += nanos;
        self.max_nanos = self.max_nanos.max(nanos);
        self.errors += u64::from(failed);
    }
}

/// An entity's error that keeps coming back: logged once, then counted (decision 0363).
pub(crate) struct Repeat {
    /// The error text as logged (TypeScript positions).
    pub(crate) message: String,
    /// Absolute position of its `script_error` event in the event log.
    pub(crate) event: u64,
    /// Times it happened in a row, the logged one included.
    pub(crate) count: u64,
}

/// The data a turn reads from each scripted entity.
pub(crate) type TurnData = (
    Entity,
    &'static SceneId,
    &'static crate::Script,
    Option<&'static crate::ScriptState>,
    Option<&'static crate::ScriptTimers>,
    Option<&'static crate::ScriptInit>,
    Has<marionette_core::active::Off>,
    Has<marionette_core::time::WhilePaused>,
);

/// What an `onDestroy` round reads from each marked entity.
pub(crate) type DestroyData = (
    Entity,
    &'static SceneId,
    &'static crate::DestroyAt,
    Option<&'static crate::Script>,
    Option<&'static crate::ScriptState>,
);

/// Everything the script stage keeps between ticks, apart from the script engine itself.
#[derive(Default)]
pub(crate) struct Stage {
    pub(crate) index: Index,
    pub(crate) turns: Kept<TurnData>,
    pub(crate) destroy: Kept<DestroyData>,
    pub(crate) scripts: Kept<&'static crate::Script>,
    /// Cost per loaded script path.
    pub(crate) costs: BTreeMap<String, FileCost>,
    /// The error each entity failed with last, while it keeps failing.
    pub(crate) repeats: BTreeMap<u64, Repeat>,
}

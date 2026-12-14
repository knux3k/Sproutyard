//! Slow systems (decisions 0355 and 0356): work that need not run every tick (weather, growth,
//! an economy, a far crowd) done a slice at a time, so one full pass over its units takes one
//! period and no single tick pays for all of it.
//!
//! - A module registers a [`SlowSystem`] in its `init` ([`SlowRegistry::add`]): a name, a
//!   period in ticks, a function that counts its units and one that does a range of them. A
//!   script registers one with `engine.everySliced(seconds, count, fn)`; its cursor names the
//!   entity and the exported function.
//! - Each running tick, [`plan`] hands every slow system the next slice of its units. The slice
//!   is a pure function of the system's cursor and unit count, never of measured time, so every
//!   machine does the same work in the same tick. After `k + 1` ticks of a pass a system has
//!   done `floor((k + 1) * count / period)` units; the last tick of the period takes the rest.
//! - [`SlowSystems`] (opt-in) caps the units of all slices in one tick. Due systems are taken
//!   in a fixed order: the one that waited most first, then by name. The first always runs;
//!   each later one runs only while the total stays within the budget, else it waits a tick
//!   and its slice grows. Nothing is skipped: a pass that fell behind ends when its last unit
//!   is done, and the next pass starts on the tick after.
//! - The cursors are a registered resource, [`SlowCursors`]: saved, hashed and sent to late
//!   joiners with the rest of the world. A world without slow systems never gets one and
//!   computes exactly what it computed before.
//! - Slow systems see game time: a paused tick (decision 0340) plans nothing and moves no
//!   cursor. A script's slow system waits while its entity is off, like its timers.
//! - Module slices run in `Stage::Logic` ([`run`]); script slices in their entity's turn in
//!   `Stage::Script`. Their wall time is recorded in [`SlowStats`] for `observe_stats`, never
//!   read by the simulation.

use crate::active::Off;
use crate::builtin::SimClock;
use crate::module::Stage;
use crate::scene::SceneId;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use std::collections::BTreeMap;

/// Prefix of the cursor names of script slow systems: `script:<entity id>:<function>`.
pub const SCRIPT_PREFIX: &str = "script:";

/// Counts a module slow system's units in the current world (cells, towns, agents).
pub type UnitsFn = fn(&World) -> u64;
/// Does units `from..to` of a module slow system.
pub type SliceFn = fn(&mut World, u64, u64);

/// A module's slow system (see the module text). `name` orders it against the others when the
/// budget is short and keys its cursor, so keep it stable across versions; it must not start
/// with [`SCRIPT_PREFIX`].
#[derive(Clone, Copy, Debug)]
pub struct SlowSystem {
    pub name: &'static str,
    /// Ticks of game time one full pass takes, at least 1.
    pub period: u64,
    pub units: UnitsFn,
    pub run: SliceFn,
}

/// The module slow systems of this world, in the order they were added. Runtime, not
/// simulation state: modules add theirs again in `init` after every load and restore.
#[derive(Resource, Clone, Default, Debug)]
pub struct SlowRegistry(pub Vec<SlowSystem>);

impl SlowRegistry {
    /// Adds `system`, or replaces the one of the same name (`init` runs again after a reload).
    /// A name with [`SCRIPT_PREFIX`] or a period of 0 is refused.
    pub fn add(world: &mut World, system: SlowSystem) -> Result<(), String> {
        if system.name.starts_with(SCRIPT_PREFIX) || system.name.is_empty() {
            return Err(format!(
                "slow system name `{}` is empty or starts with `{SCRIPT_PREFIX}`, which script slow systems use",
                system.name
            ));
        }
        if system.period == 0 {
            return Err(format!(
                "slow system `{}`: period must be at least 1 tick",
                system.name
            ));
        }
        let mut registry = world.get_resource_or_insert_with(SlowRegistry::default);
        match registry.0.iter_mut().find(|s| s.name == system.name) {
            Some(s) => *s = system,
            None => registry.0.push(system),
        }
        Ok(())
    }
}

/// Opt-in budget for slow systems (decision 0356): the most units all slices of one tick may
/// do together. The first due system of a tick runs even when its slice alone is larger, so
/// none starves; later ones wait a tick. Without this resource every due slice runs.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SlowSystems {
    pub budget_units: u64,
}

/// The value rule for `SlowSystems` (see [`crate::registry::CheckFn`]): a budget of 0 is
/// refused (it would let only the first due system run each tick, which is what 1 does).
pub fn check(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(s) = value.downcast_mut::<SlowSystems>() else {
        return Err("a value of another type was given for `SlowSystems`".to_string());
    };
    if s.budget_units == 0 {
        return Err("`budget_units` must be at least 1; leave `SlowSystems` out for no budget".to_string());
    }
    Ok(())
}

/// Where one slow system stands in its pass. Written by the engine.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct SlowCursor {
    /// A module system's name, or `script:<entity id>:<function>`.
    pub name: String,
    /// Scene id of a script system's entity; 0 for a module's.
    pub entity: u64,
    /// A script system's exported function; empty for a module's.
    pub call: String,
    /// Ticks one pass takes. 0 marks a script system cancelled this tick (removed at the next
    /// plan).
    pub period: u64,
    /// Units at the last plan (a script's: as it last gave them).
    pub count: u64,
    /// Ticks of the current pass so far.
    pub elapsed: u64,
    /// Units done in the current pass.
    pub done: u64,
    /// Ticks waited in a row for the budget (orders the next tick).
    pub waiting: u64,
    /// Ticks waited in all.
    pub waited: u64,
}

/// The cursor of every slow system, by name (a script may append one during its turn; the next
/// plan puts it in place). Written by the engine; present once a world has had a slow system.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SlowCursors {
    pub list: Vec<SlowCursor>,
}

impl SlowCursors {
    /// Index of the cursor called `name`. A turn may have appended cursors out of order, so
    /// this is a plain scan (a world has tens of slow systems, not thousands).
    fn find(&self, name: &str) -> Option<usize> {
        self.list.iter().position(|c| c.name == name)
    }
}

/// One slice handed out this tick.
#[derive(Debug, Clone, Copy)]
pub struct Slice {
    /// Index in [`SlowCursors::list`] (stable until the next plan).
    pub cursor: usize,
    /// Scene id of a script system's entity; 0 for a module's.
    pub entity: u64,
    pub from: u64,
    pub to: u64,
    /// A module system's function; `None` for a script's.
    run: Option<SliceFn>,
}

/// This tick's slices, made by [`plan`]. Runtime: rebuilt every tick from the cursors.
#[derive(Resource, Debug, Default)]
pub struct SlowPlan {
    /// The tick the slices are for.
    pub tick: u64,
    pub slices: Vec<Slice>,
    /// Reused between ticks: (waiting, cursor index, slice) of the due systems.
    due: Vec<(u64, usize, u64)>,
    /// Reused: whether each cursor may run this tick.
    eligible: Vec<bool>,
    /// Reused: each cursor's module function, `None` for a script's.
    runs: Vec<Option<SliceFn>>,
}

impl SlowPlan {
    /// This tick's slices for the script on scene entity `id`, as (cursor index, from, to).
    pub fn for_entity(&self, id: u64) -> impl Iterator<Item = &Slice> {
        self.slices.iter().filter(move |s| s.entity == id)
    }
}

/// What a slow system cost, for `observe_stats`. Measured wall time: reported, never read by
/// the simulation (decision 0355). Not saved or hashed.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SlowStat {
    /// Units its last slice did.
    pub units_last: u64,
    /// Wall time of its last slice in microseconds.
    pub cost_us_last: f64,
}

/// [`SlowStat`] by cursor name.
#[derive(Resource, Debug, Default)]
pub struct SlowStats(pub BTreeMap<String, SlowStat>);

impl SlowStats {
    /// Records a slice's wall time.
    pub fn cost(world: &mut World, name: &str, started: engine_host::time::Instant) {
        let us = started.elapsed().as_secs_f64() * 1e6;
        let mut stats = world.get_resource_or_insert_with(SlowStats::default);
        match stats.0.get_mut(name) {
            Some(s) => s.cost_us_last = us,
            None => {
                stats.0.insert(
                    name.to_string(),
                    SlowStat {
                        units_last: 0,
                        cost_us_last: us,
                    },
                );
            }
        }
    }
}

/// Scene id to entity for script cursors. Runtime cache, checked on every use.
#[derive(Resource, Debug, Default)]
struct EntityCache(BTreeMap<u64, Entity>);

/// One row of [`report`].
#[derive(Debug, Clone, PartialEq)]
pub struct SlowRow {
    pub name: String,
    pub period: u64,
    pub count: u64,
    /// Units per tick when nothing waits: `count / period`, rounded up.
    pub units_per_tick: u64,
    pub done: u64,
    pub elapsed: u64,
    pub waited: u64,
    pub units_last: u64,
    pub cost_us_last: f64,
}

/// Every slow system of the world, by name, with its last cost.
pub fn report(world: &World) -> Vec<SlowRow> {
    let Some(cursors) = world.get_resource::<SlowCursors>() else {
        return Vec::new();
    };
    let stats = world.get_resource::<SlowStats>();
    let mut rows: Vec<SlowRow> = cursors
        .list
        .iter()
        .filter(|c| c.period > 0)
        .map(|c| {
            let stat = stats.and_then(|s| s.0.get(&c.name)).copied().unwrap_or_default();
            SlowRow {
                name: c.name.clone(),
                period: c.period,
                count: c.count,
                units_per_tick: c.count.div_ceil(c.period),
                done: c.done,
                elapsed: c.elapsed,
                waited: c.waited,
                units_last: stat.units_last,
                cost_us_last: stat.cost_us_last,
            }
        })
        .collect();
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    rows
}

/// The cursor name of a script slow system.
pub fn script_name(entity: u64, call: &str) -> String {
    format!("{SCRIPT_PREFIX}{entity}:{call}")
}

/// A script's `engine.everySliced`: adds or updates the slow system of scene entity `entity`
/// calling `call`. A running pass keeps its place (a new count or period applies from the next
/// plan); one cancelled earlier in this tick starts afresh.
pub fn set_script(world: &mut World, entity: u64, call: &str, period: u64, count: u64) -> Result<(), String> {
    if period == 0 {
        return Err("script.bad_value: everySliced needs a period of at least one tick".into());
    }
    let name = script_name(entity, call);
    let mut cursors = world.get_resource_or_insert_with(SlowCursors::default);
    match cursors.find(&name) {
        Some(i) => {
            let c = &mut cursors.list[i];
            if c.period == 0 {
                c.elapsed = 0;
                c.done = 0;
                c.waiting = 0;
            }
            c.period = period;
            c.count = count;
        }
        None => cursors.list.push(SlowCursor {
            name,
            entity,
            call: call.to_string(),
            period,
            count,
            ..Default::default()
        }),
    }
    Ok(())
}

/// A script's `engine.cancelSliced`: true when the entity had such a slow system.
pub fn cancel_script(world: &mut World, entity: u64, call: &str) -> bool {
    let name = script_name(entity, call);
    let Some(mut cursors) = world.get_resource_mut::<SlowCursors>() else {
        return false;
    };
    match cursors.find(&name) {
        Some(i) if cursors.list[i].period > 0 => {
            cursors.list[i].period = 0;
            true
        }
        _ => false,
    }
}

/// Adds the slow-system systems: the plan before scripts, module slices at the end of logic.
pub(crate) fn add_systems(schedule: &mut Schedule) {
    schedule.add_systems(plan.after(Stage::Input).before(Stage::Script));
    schedule.add_systems(run.in_set(Stage::Logic).after(crate::tween::run));
}

/// Units a system should have done after `elapsed + 1` ticks of its pass.
fn target(c: &SlowCursor) -> u64 {
    if c.elapsed + 1 >= c.period {
        return c.count;
    }
    // u128: `count * period` may pass u64 for large counts.
    let t = u128::from(c.elapsed + 1) * u128::from(c.count) / u128::from(c.period);
    u64::try_from(t).unwrap_or(c.count).min(c.count)
}

/// Hands out this tick's slices (see the module text). Exclusive: it reads the units of module
/// systems from the world. Writes nothing in a world that never had a slow system.
pub fn plan(world: &mut World) {
    let has_modules = world
        .get_resource::<SlowRegistry>()
        .is_some_and(|r| !r.0.is_empty());
    if !has_modules && !world.contains_resource::<SlowCursors>() {
        return;
    }
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let mut plan = world.remove_resource::<SlowPlan>().unwrap_or_default();
    plan.tick = tick;
    plan.slices.clear();
    if !crate::time::paused_now(world) {
        if !world.contains_resource::<SlowCursors>() {
            world.insert_resource(SlowCursors::default());
        }
        world.resource_scope(|world, mut cursors: Mut<SlowCursors>| {
            plan_into(world, &mut cursors, &mut plan);
        });
    }
    world.insert_resource(plan);
}

fn plan_into(world: &mut World, cursors: &mut SlowCursors, plan: &mut SlowPlan) {
    // Cancelled script systems go, and those whose entity is gone; systems a turn appended
    // move into name order.
    cursors
        .list
        .retain(|c| c.period > 0 && (c.entity == 0 || entity_of(world, c.entity).is_some()));
    if !cursors.list.is_sorted_by(|a, b| a.name <= b.name) {
        cursors.list.sort_by(|a, b| a.name.cmp(&b.name));
    }
    // Module systems: a cursor for each, with its period and unit count now. A few function
    // pointers, copied because counting units borrows the world.
    let modules: Vec<SlowSystem> = world
        .get_resource::<SlowRegistry>()
        .map(|r| r.0.clone())
        .unwrap_or_default();
    for m in &modules {
        let count = (m.units)(world);
        let i = match cursors.list.binary_search_by(|c| c.name.as_str().cmp(m.name)) {
            Ok(i) => i,
            Err(i) => {
                cursors.list.insert(
                    i,
                    SlowCursor {
                        name: m.name.to_string(),
                        ..Default::default()
                    },
                );
                i
            }
        };
        let c = &mut cursors.list[i];
        c.period = m.period;
        c.count = count;
    }
    // Which cursors run this tick: a module's when it is registered, a script's while its
    // entity is on. Indices are final from here.
    plan.eligible.clear();
    plan.eligible.resize(cursors.list.len(), false);
    plan.runs.clear();
    plan.runs.resize(cursors.list.len(), None);
    for m in &modules {
        if let Ok(i) = cursors.list.binary_search_by(|c| c.name.as_str().cmp(m.name)) {
            plan.eligible[i] = true;
            plan.runs[i] = Some(m.run);
        }
    }
    for (i, c) in cursors.list.iter().enumerate() {
        if c.entity != 0
            && let Some(e) = entity_of(world, c.entity)
        {
            plan.eligible[i] = world.get::<Off>(e).is_none();
        }
    }
    // Due systems: the waiting ones first, then by name (index order).
    plan.due.clear();
    for (i, c) in cursors.list.iter().enumerate() {
        if !plan.eligible[i] {
            continue;
        }
        let slice = target(c).saturating_sub(c.done);
        if slice > 0 {
            plan.due.push((c.waiting, i, slice));
        }
    }
    plan.due
        .sort_unstable_by_key(|&(waiting, i, _)| (std::cmp::Reverse(waiting), i));
    let budget = world.get_resource::<SlowSystems>().map(|s| s.budget_units);
    let mut used: u64 = 0;
    let mut first = true;
    for &(_, i, slice) in &plan.due {
        let fits = first || budget.is_none_or(|b| used.saturating_add(slice) <= b);
        let c = &mut cursors.list[i];
        if fits {
            first = false;
            used = used.saturating_add(slice);
            plan.slices.push(Slice {
                cursor: i,
                entity: c.entity,
                from: c.done,
                to: c.done + slice,
                run: plan.runs[i],
            });
            c.done += slice;
            c.waiting = 0;
        } else {
            c.waiting += 1;
            c.waited += 1;
        }
    }
    // The pass clock: one tick on for every eligible system; a pass ends once its period has
    // passed and its last unit is done.
    for (i, c) in cursors.list.iter_mut().enumerate() {
        if !plan.eligible[i] {
            continue;
        }
        c.elapsed += 1;
        if c.elapsed >= c.period && c.done >= c.count {
            c.elapsed = 0;
            c.done = 0;
        }
    }
    // Slices in name order, so module slices run in a fixed order.
    plan.slices.sort_unstable_by_key(|s| s.cursor);
    let mut stats = world.remove_resource::<SlowStats>().unwrap_or_default();
    for s in &plan.slices {
        let name = &cursors.list[s.cursor].name;
        match stats.0.get_mut(name.as_str()) {
            Some(st) => st.units_last = s.to - s.from,
            None => {
                stats.0.insert(
                    name.clone(),
                    SlowStat {
                        units_last: s.to - s.from,
                        cost_us_last: 0.0,
                    },
                );
            }
        }
    }
    // Both runtime maps keep only systems that still exist (bounded, decision 0032): a game
    // that makes and cancels script slow systems for hours does not grow them.
    if stats.0.len() > cursors.list.len() {
        stats
            .0
            .retain(|name, _| cursors.list.iter().any(|c| c.name == *name));
    }
    world.insert_resource(stats);
    let scripts = cursors.list.iter().filter(|c| c.entity != 0).count();
    if let Some(mut cache) = world.get_resource_mut::<EntityCache>()
        && cache.0.len() > scripts
    {
        cache
            .0
            .retain(|id, _| cursors.list.iter().any(|c| c.entity == *id));
    }
}

/// The entity with scene id `id`, from the cache when it is still right, else after a scan.
fn entity_of(world: &mut World, id: u64) -> Option<Entity> {
    let cached = world
        .get_resource::<EntityCache>()
        .and_then(|c| c.0.get(&id).copied());
    if let Some(e) = cached
        && world.get::<SceneId>(e).is_some_and(|s| s.0 == id)
    {
        return Some(e);
    }
    let mut q = world.query::<(Entity, &SceneId)>();
    let found = q.iter(world).find(|(_, s)| s.0 == id).map(|(e, _)| e);
    let mut cache = world.get_resource_or_insert_with(EntityCache::default);
    match found {
        Some(e) => {
            cache.0.insert(id, e);
        }
        None => {
            cache.0.remove(&id);
        }
    }
    found
}

/// Runs this tick's module slices, in name order (`Stage::Logic`).
pub fn run(world: &mut World) {
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let Some(mut plan) = world.get_resource_mut::<SlowPlan>() else {
        return;
    };
    if plan.tick != tick || plan.slices.is_empty() {
        return;
    }
    // Taken out (a move, no copy) so slices may borrow the world; put back after.
    let slices = std::mem::take(&mut plan.slices);
    for s in &slices {
        let Some(f) = s.run else { continue };
        let started = engine_host::time::Instant::now();
        f(world, s.from, s.to);
        if world.contains_resource::<SlowCursors>() {
            world.resource_scope(|world, cursors: Mut<SlowCursors>| {
                if let Some(c) = cursors.list.get(s.cursor) {
                    SlowStats::cost(world, &c.name, started);
                }
            });
        }
    }
    if let Some(mut plan) = world.get_resource_mut::<SlowPlan>() {
        plan.slices = slices;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Sim;
    use crate::module::Module;
    use crate::time::TimeControl;
    use serde_json::json;
    use std::sync::Arc;

    /// How often each unit was touched (runtime, for the test only).
    #[derive(Resource, Default)]
    struct Touched(Vec<u32>);

    const UNITS: u64 = 100_000;

    fn units(_: &World) -> u64 {
        UNITS
    }

    fn touch(world: &mut World, from: u64, to: u64) {
        let mut t = world.get_resource_or_insert_with(Touched::default);
        if t.0.len() < UNITS as usize {
            t.0.resize(UNITS as usize, 0);
        }
        for u in from..to {
            t.0[u as usize] += 1;
        }
    }

    fn small(_: &World) -> u64 {
        60
    }

    fn nothing(_: &mut World, _: u64, _: u64) {}

    /// A module with one slow system over 100,000 units, period 50; optionally two more over
    /// 60 units each with period 1, to fill a budget.
    struct Test {
        crowded: bool,
    }

    impl Module for Test {
        fn name(&self) -> &'static str {
            "slow-test"
        }
        fn init(&self, world: &mut World) -> crate::Result<()> {
            let add = |world: &mut World, s| {
                SlowRegistry::add(world, s)
                    .map_err(|e| crate::Errors(vec![crate::Diagnostic::error("test", e)]))
            };
            add(
                world,
                SlowSystem {
                    name: "cells",
                    period: 50,
                    units,
                    run: touch,
                },
            )?;
            if self.crowded {
                add(
                    world,
                    SlowSystem {
                        name: "a",
                        period: 1,
                        units: small,
                        run: nothing,
                    },
                )?;
                add(
                    world,
                    SlowSystem {
                        name: "b",
                        period: 1,
                        units: small,
                        run: nothing,
                    },
                )?;
            }
            Ok(())
        }
    }

    fn scene(resources: serde_json::Value) -> String {
        json!({
            "format": "marionette.scene",
            "version": 1,
            "resources": resources,
            "entities": [ { "id": 1, "components": { "Position": { "x": 0.0, "y": 0.0, "z": 0.0 } } } ]
        })
        .to_string()
    }

    fn sim(resources: serde_json::Value, crowded: bool) -> Sim {
        let modules: crate::Modules = Arc::new(vec![Box::new(Test { crowded })]);
        Sim::with_modules(&scene(resources), None, 1, modules, std::path::PathBuf::new()).unwrap()
    }

    fn touched(sim: &Sim) -> &[u32] {
        &sim.world.resource::<Touched>().0
    }

    fn cursor<'a>(sim: &'a Sim, name: &str) -> &'a SlowCursor {
        let c = sim.world.resource::<SlowCursors>();
        c.list.iter().find(|c| c.name == name).unwrap()
    }

    #[test]
    fn every_unit_once_per_period_in_even_slices() {
        let mut sim = sim(json!({}), false);
        for pass in 1..=3u32 {
            for k in 0..50u64 {
                sim.step();
                // After k + 1 ticks: exactly floor((k + 1) * count / period) units.
                let done = cursor(&sim, "cells").done;
                let expect = if k == 49 { 0 } else { (k + 1) * UNITS / 50 };
                assert_eq!(done, expect, "pass {pass} tick {k}");
            }
            assert!(touched(&sim).iter().all(|&n| n == pass), "pass {pass}");
        }
    }

    #[test]
    fn a_world_without_slow_systems_gets_nothing() {
        let mut s = Sim::from_text(&scene(json!({})), None, crate::default_registry(), 1).unwrap();
        s.run(5);
        assert!(s.world.get_resource::<SlowCursors>().is_none());
        assert!(s.world.get_resource::<SlowPlan>().is_none());
    }

    #[test]
    fn a_pause_holds_the_pass_and_game_time_drives_it() {
        let t = json!({ "TimeControl": { "paused": false, "scale": 8.0, "paused_ticks": 0 } });
        let mut sim = sim(t, false);
        sim.run(20);
        sim.world.resource_mut::<TimeControl>().paused = true;
        sim.run(1);
        let held = cursor(&sim, "cells").clone();
        sim.run(37);
        assert_eq!(cursor(&sim, "cells"), &held);
        sim.world.resource_mut::<TimeControl>().paused = false;
        // A pause set between ticks holds from the next one: 20 game ticks ran, 30 more end the
        // pass.
        sim.run(29);
        assert_eq!(touched(&sim).iter().filter(|&&n| n == 0).count(), 2_000);
        sim.run(1);
        assert!(touched(&sim).iter().all(|&n| n == 1));
        assert_eq!(cursor(&sim, "cells").done, 0);
    }

    #[test]
    fn a_saved_world_goes_on_where_it_stood() {
        let mut straight = sim(json!({}), false);
        straight.run(130);
        let mut first = sim(json!({}), false);
        first.run(70);
        let snap = first.save_state();
        let mut second = sim(json!({}), false);
        second.restore(&snap).unwrap();
        second.run(60);
        assert_eq!(second.state_hash(), straight.state_hash());
        // The restored world did only what was left: units 40,000 on of pass 2 (ticks 70 to
        // 99), then the first 60,000 of pass 3 (ticks 100 to 129).
        let t = touched(&second);
        assert_eq!((t[0], t[50_000], t[99_999]), (1, 2, 1));
        assert_eq!(cursor(&second, "cells"), cursor(&straight, "cells"));
    }

    #[test]
    fn systems_over_budget_take_turns_in_a_fixed_order() {
        let mut sim = sim(json!({ "SlowSystems": { "budget_units": 100 } }), true);
        // `cells` wants 2,000 a tick, `a` and `b` 60 each: one system a tick fits.
        let mut order = Vec::new();
        for _ in 0..6 {
            sim.step();
            let plan = sim.world.resource::<SlowPlan>();
            let names: Vec<String> = plan
                .slices
                .iter()
                .map(|s| sim.world.resource::<SlowCursors>().list[s.cursor].name.clone())
                .collect();
            order.push(names.join(","));
        }
        assert_eq!(order, ["a", "b", "cells", "a", "b", "cells"]);
        assert_eq!(cursor(&sim, "cells").waited, 4);
    }

    #[test]
    fn a_zero_budget_is_refused() {
        let r = crate::default_registry();
        let entry = r.get("SlowSystems").unwrap();
        assert!(r.from_json(entry, &json!({ "budget_units": 0 })).is_err());
    }

    #[test]
    fn script_systems_wait_while_off_and_go_with_their_entity() {
        let mut world = World::new();
        world.insert_resource(SimClock::default());
        let e = world.spawn(SceneId(7)).id();
        set_script(&mut world, 7, "grow", 4, 10).unwrap();
        assert!(set_script(&mut world, 7, "grow", 0, 10).is_err());
        let step = |world: &mut World| {
            plan(world);
            let mut c = world.resource_mut::<SimClock>();
            c.tick += 1;
        };
        step(&mut world);
        let slices = |w: &World| {
            w.resource::<SlowPlan>()
                .for_entity(7)
                .map(|s| (s.from, s.to))
                .collect::<Vec<_>>()
        };
        assert_eq!(slices(&world), [(0, 2)]);
        // Off: no slice, the pass clock stands.
        world.entity_mut(e).insert(Off);
        step(&mut world);
        assert!(slices(&world).is_empty());
        world.entity_mut(e).remove::<Off>();
        step(&mut world);
        assert_eq!(slices(&world), [(2, 5)]);
        // Cancelled: gone at the next plan; set again, it starts afresh.
        assert!(cancel_script(&mut world, 7, "grow"));
        assert!(!cancel_script(&mut world, 7, "grow"));
        step(&mut world);
        assert!(world.resource::<SlowCursors>().list.is_empty());
        set_script(&mut world, 7, "grow", 4, 10).unwrap();
        step(&mut world);
        assert_eq!(slices(&world), [(0, 2)]);
        // The entity goes, and its cursor with it.
        world.despawn(e);
        step(&mut world);
        assert!(world.resource::<SlowCursors>().list.is_empty());
    }

    /// The scheduler's own cost (package CORE-10: under 0.05 ms a tick for 64 systems), with
    /// half of them due each tick and a budget that makes some wait. Checked in release builds
    /// only; a debug build prints the number.
    #[test]
    fn sixty_four_systems_cost_under_fifty_microseconds_a_tick() {
        fn many(_: &World) -> u64 {
            1_000
        }
        const NAMES: [&str; 64] = [
            "s00", "s01", "s02", "s03", "s04", "s05", "s06", "s07", "s08", "s09", "s10", "s11", "s12", "s13",
            "s14", "s15", "s16", "s17", "s18", "s19", "s20", "s21", "s22", "s23", "s24", "s25", "s26", "s27",
            "s28", "s29", "s30", "s31", "s32", "s33", "s34", "s35", "s36", "s37", "s38", "s39", "s40", "s41",
            "s42", "s43", "s44", "s45", "s46", "s47", "s48", "s49", "s50", "s51", "s52", "s53", "s54", "s55",
            "s56", "s57", "s58", "s59", "s60", "s61", "s62", "s63",
        ];
        let mut world = World::new();
        world.insert_resource(SimClock::default());
        world.insert_resource(SlowSystems { budget_units: 400 });
        for (i, name) in NAMES.iter().enumerate() {
            let period = if i % 2 == 0 { 2_000 } else { 30 };
            SlowRegistry::add(
                &mut world,
                SlowSystem {
                    name,
                    period,
                    units: many,
                    run: nothing,
                },
            )
            .unwrap();
        }
        let ticks = 2_000u64;
        let started = engine_host::time::Instant::now();
        for t in 0..ticks {
            world.resource_mut::<SimClock>().tick = t;
            plan(&mut world);
            run(&mut world);
        }
        let us = started.elapsed().as_secs_f64() * 1e6 / ticks as f64;
        println!("slow-system scheduler: {us:.2} us a tick for 64 systems");
        assert!(world.resource::<SlowCursors>().list.iter().any(|c| c.waited > 0));
        if !cfg!(debug_assertions) {
            assert!(us < 50.0, "{us:.2} us a tick");
        }
    }
}

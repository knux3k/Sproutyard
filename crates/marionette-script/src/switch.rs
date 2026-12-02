//! `onEnable` and `onDisable` (decision 0342): calls for entities switched on or off.
//!
//! The core records every switch of a tick in [`OffChanges`]; this module calls the hooks of
//! the entries it has not handled yet, in the order they were recorded, at two points: before
//! the script turns (switches made between ticks and at the tick's start) and right after the
//! core's update that follows the script stage (switches scripts made). Only entities whose
//! script has started (they have `ScriptState`) are called: one that comes on for the first
//! time gets `start` on its next turn instead.
//!
//! An off entity's timers keep their remaining time: going off records the tick in the
//! timers' text (`off`), coming on moves every timer later by the ticks spent off. Both are
//! part of `ScriptTimers`, so saves and the state hash carry them.

use super::*;
use marionette_core::active::OffChanges;

/// The system after the core's `AfterScripts` update.
pub(crate) fn after_scripts(world: &mut World) {
    let Some(host) = world.remove_resource::<ScriptHost>() else {
        return;
    };
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    hooks(world, &host, tick);
    world.insert_resource(host);
}

/// Calls the hooks for switches not handled yet. Costs one resource lookup when nothing
/// switched.
pub(crate) fn hooks(world: &mut World, host: &ScriptHost, tick: u64) {
    let switched: Vec<(u64, bool)> = match world.get_resource_mut::<OffChanges>() {
        Some(mut c) if c.hooked < c.switched.len() => {
            let new = c.switched[c.hooked..].to_vec();
            c.hooked = c.switched.len();
            new
        }
        _ => return,
    };
    let (ids, names) = index(world);
    // (id, entity, on, path, state, timers): started scripts only, in recorded order.
    let mut work = Vec::with_capacity(switched.len());
    for (id, on) in switched {
        let Some(&e) = ids.get(&id) else {
            continue;
        };
        let (Some(script), Some(state)) = (world.get::<Script>(e), world.get::<ScriptState>(e)) else {
            continue;
        };
        if !host.scripts.contains(&script.path) {
            continue;
        }
        let timers = world.get::<ScriptTimers>(e).map(|t| t.data.clone());
        work.push((id, e, on, script.path.clone(), state.data.clone(), timers));
    }
    if work.is_empty() {
        return;
    }
    lend(host, world, ids, names);
    let mut results: Vec<Turn> = Vec::with_capacity(work.len());
    host.ctx.with(|ctx| {
        let (Ok(switch), Ok(modules)) = (
            ctx.globals().get::<_, Function>("__switch"),
            ctx.globals().get::<_, Object>(MODULES),
        ) else {
            return;
        };
        for (id, e, on, path, state, timers) in work {
            let Ok(module) = modules.get::<_, Object>(path.as_str()) else {
                continue;
            };
            if let Some(lent) = bridge_lock(&host.bridge).as_mut() {
                lent.bridge.current = id;
            }
            host.fuel.store(0, Ordering::Relaxed);
            let out = outcome(guarded(&ctx, &host.fuel, || {
                let a = switch.call((module, id as f64, state.as_str(), on, timers.as_deref()))?;
                while ctx.execute_pending_job() {}
                Ok(a)
            }));
            results.push((id, e, Some(state), timers, out, path));
        }
    });
    take_back(host, world);
    apply(world, host, tick, results);
}

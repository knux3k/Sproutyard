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
use engine_core::active::OffChanges;

/// The system after the core's `AfterScripts` update.
pub(crate) fn after_scripts(world: &mut World) {
    let Some(mut host) = world.remove_resource::<ScriptHost>() else {
        return;
    };
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    hooks(world, &mut host, tick);
    world.insert_resource(host);
}

/// One hook call: the entity, which way it switched, its script and the texts it starts from
/// (script strings made before the world is lent, as for a turn).
struct Call<'h, 'js> {
    id: u64,
    entity: Entity,
    on: bool,
    path: &'h str,
    state: Option<rquickjs::String<'js>>,
    timers: Option<rquickjs::String<'js>>,
    out: Option<Outcome>,
}

/// Calls the hooks for switches not handled yet. Costs one resource lookup when nothing
/// switched.
pub(crate) fn hooks(world: &mut World, host: &mut ScriptHost, tick: u64) {
    // Copied out because the world is lent to the calls below; a tick switches few entities.
    let switched: Vec<(u64, bool)> = match world.get_resource_mut::<OffChanges>() {
        Some(mut c) if c.hooked < c.switched.len() => {
            let new = c.switched[c.hooked..].to_vec();
            c.hooked = c.switched.len();
            new
        }
        _ => return,
    };
    let ScriptHost {
        scripts,
        bridge,
        spare,
        registry,
        fuel,
        store,
        stage,
        ctx,
        ..
    } = host;
    let lender = Lender {
        spare,
        bridge,
        registry,
        fuel,
    };
    stage.index.refresh(world);
    let stuck = Cell::new(false);
    ctx.with(|ctx| {
        let (Ok(switch), Ok(modules)) = (
            ctx.globals().get::<_, Function>("__switch"),
            ctx.globals().get::<_, Object>(MODULES),
        ) else {
            return;
        };
        // Started scripts only (they have `ScriptState`), in recorded order.
        let mut work: Vec<Call<'_, '_>> = Vec::with_capacity(switched.len());
        for (id, on) in switched {
            let Some(&e) = stage.index.ids.get(&id) else {
                continue;
            };
            let (Some(script), Some(state)) = (world.get::<Script>(e), world.get::<ScriptState>(e)) else {
                continue;
            };
            let Some(path) = scripts.get(script.path.as_str()) else {
                continue;
            };
            work.push(Call {
                id,
                entity: e,
                on,
                path: path.as_str(),
                state: js_text(&ctx, Some(state.data.as_str())),
                timers: js_text(&ctx, world.get::<ScriptTimers>(e).map(|t| t.data.as_str())),
                out: None,
            });
        }
        if work.is_empty() {
            return;
        }
        lender.lend(world, &mut stage.index);
        for c in &mut work {
            let (Ok(module), Some(state)) = (modules.get::<_, Object>(c.path), c.state.take()) else {
                continue;
            };
            if !lender.current(c.id) {
                continue;
            }
            let started = engine_host::time::Instant::now();
            let out = call_hook(&ctx, fuel, &stuck, || {
                switch.call((module, c.id as f64, state, c.on, c.timers.take()))
            });
            if let Some(cost) = stage.costs.get_mut(c.path) {
                cost.add(nanos_since(started), out.error.is_some());
            }
            c.out = Some(out);
        }
        lender.take_back(world, &mut stage.index);
        for c in work {
            let Some(out) = c.out else { continue };
            // The entity may be gone: `crowdPut` and `scatterPut` remove it at once.
            if let Ok(mut entity) = world.get_entity_mut(c.entity) {
                if let Some(data) = out.timers {
                    entity.insert(ScriptTimers { data });
                }
                if let Some(data) = out.state {
                    entity.insert(ScriptState { data });
                }
            }
            if let Some(message) = out.error {
                script_error(world, stage, store, tick, Some(c.id), c.path, &message);
            }
        }
    });
    host.restart_if_stuck(world, tick);
}

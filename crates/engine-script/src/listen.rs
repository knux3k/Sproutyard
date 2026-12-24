//! Events to listeners (decision 0367): `engine.listen(kind)` records the kind on the entity
//! ([`EventListen`], part of the state hash), and every event of that kind in the previous
//! tick's [`EventLog`] reaches the entity's `onEvent(self, event)` at its turn, so listeners
//! hear an event one tick after it was emitted, in id order (the order of turns).
//!
//! The log is the engine's own, so engine events (`collision_started`, `sound`, a module's
//! event) are heard the same way as a script's `engine.emit`.

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::world::World;
use bevy_reflect::Reflect;
use engine_core::module::{EngineEvent, EventLog};

/// Kinds one entity listens to, sorted with no repeats (made so on every value read).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct EventListen {
    pub kinds: Vec<String>,
}

/// Kinds one entity may listen to, and the longest kind.
pub const MAX_KINDS: usize = 32;
pub const MAX_KIND: usize = 64;
/// Events one turn hears at most; later ones of the tick are dropped for that entity.
pub const MAX_HEARD: usize = 256;

/// The value rule of [`EventListen`]: sorted, no repeats, bounded.
pub fn check(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(l) = value.downcast_mut::<EventListen>() else {
        return Ok(());
    };
    l.kinds.sort_unstable();
    l.kinds.dedup();
    if l.kinds.len() > MAX_KINDS {
        return Err(format!("{} kinds; at most {MAX_KINDS}", l.kinds.len()));
    }
    match l.kinds.iter().find(|k| k.is_empty() || k.len() > MAX_KIND) {
        Some(k) => Err(format!(
            "event kind `{k}` is empty or longer than {MAX_KIND} bytes"
        )),
        None => Ok(()),
    }
}

/// Adds (`on`) or removes a kind on `e`. The error is the script's message.
pub(crate) fn set(world: &mut World, e: Entity, kind: &str, on: bool) -> Result<(), String> {
    if kind.is_empty() || kind.len() > MAX_KIND {
        return Err(format!(
            "script.bad_value: event kind `{kind}` is empty or longer than {MAX_KIND} bytes"
        ));
    }
    let Ok(mut ent) = world.get_entity_mut(e) else {
        return Err(format!("script.no_entity: entity {e} does not exist"));
    };
    let Some(mut l) = ent.get_mut::<EventListen>() else {
        if on {
            ent.insert(EventListen {
                kinds: vec![kind.to_string()],
            });
        }
        return Ok(());
    };
    match (l.kinds.binary_search_by(|k| k.as_str().cmp(kind)), on) {
        (Err(i), true) => {
            if l.kinds.len() >= MAX_KINDS {
                return Err(format!(
                    "script.bad_value: an entity listens to at most {MAX_KINDS} kinds"
                ));
            }
            l.kinds.insert(i, kind.to_string());
        }
        (Ok(i), false) => {
            l.kinds.remove(i);
        }
        _ => {}
    }
    Ok(())
}

/// Events a snapshot carries for the first tick after it is restored (decision 0367): the
/// previous tick's events of kinds some entity listens to, and its contact and hand events
/// (decision 0886). A world restored into a fresh simulation has an empty log, so without
/// them the scripts would miss that tick. Kept by [`save`] and [`load`] (the script
/// module's snapshot bytes), dropped after that tick.
#[derive(bevy_ecs::resource::Resource, Debug, Clone, Default)]
pub(crate) struct HeardCarry {
    pub tick: u64,
    pub events: Vec<EngineEvent>,
}

/// The listened events of tick `previous`, from the carry when it holds that tick, else
/// from the log.
pub(crate) fn events_of(world: &World, previous: u64) -> Box<dyn Iterator<Item = &EngineEvent> + '_> {
    match world.get_resource::<HeardCarry>().filter(|c| c.tick == previous) {
        Some(c) => Box::new(c.events.iter()),
        None => match world.get_resource::<EventLog>() {
            Some(log) => Box::new(log.of_tick(previous)),
            None => Box::new(std::iter::empty()),
        },
    }
}

/// The events of tick `previous` that `e` listens to, as the JSON list `onEvent` is called
/// with (one call per item). `None` when there are none, the usual case.
pub(crate) fn heard(world: &World, e: Entity, previous: Option<u64>) -> Option<String> {
    let previous = previous?;
    let l = world.get::<EventListen>(e)?;
    let mut out = Vec::new();
    for ev in events_of(world, previous) {
        if l.kinds.binary_search_by(|k| k.as_str().cmp(&ev.kind)).is_err() {
            continue;
        }
        out.push(serde_json::json!({
            "kind": ev.kind,
            "tick": ev.tick,
            "entity": ev.entity,
            "other": ev.other,
            "detail": ev.detail,
        }));
        if out.len() >= MAX_HEARD {
            break;
        }
    }
    if out.is_empty() {
        return None;
    }
    Some(serde_json::Value::Array(out).to_string())
}

/// True when tick `previous` has any event: when it has none, no entity is looked at.
pub(crate) fn any(world: &World, previous: Option<u64>) -> bool {
    previous.is_some_and(|p| events_of(world, p).next().is_some())
}

/// True for the events every script hears next tick without listening: contacts (the
/// collision and trigger hooks) and hand feedback (`onMessage`, decision 0517).
pub(crate) fn always_heard(kind: &str) -> bool {
    kind == "collision_started" || kind == "collision_stopped" || kind.starts_with("hand_")
}

/// The snapshot bytes: the last tick's events that some entity listens to, and its contact
/// and hand events (decision 0886), as JSON. `None` when there are none.
pub(crate) fn save(world: &World, previous: Option<u64>) -> Option<Vec<u8>> {
    let previous = previous?;
    let mut kinds: Vec<&str> = Vec::new();
    if let Some(mut q) = world.try_query::<&EventListen>() {
        for l in q.iter(world) {
            kinds.extend(l.kinds.iter().map(String::as_str));
        }
    }
    kinds.sort_unstable();
    kinds.dedup();
    let events: Vec<&EngineEvent> = events_of(world, previous)
        .filter(|e| always_heard(&e.kind) || kinds.binary_search(&e.kind.as_str()).is_ok())
        .collect();
    if events.is_empty() {
        return None;
    }
    serde_json::to_vec(&serde_json::json!({ "tick": previous, "events": events })).ok()
}

/// Restores what [`save`] wrote.
pub(crate) fn load(world: &mut World, bytes: &[u8]) -> engine_core::Result<()> {
    let bad = |e: String| {
        engine_core::Errors::from(engine_core::Diagnostic::error(
            crate::codes::SNAPSHOT,
            format!("script snapshot bytes are damaged: {e}"),
        ))
    };
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| bad(e.to_string()))?;
    let tick = v["tick"].as_u64().ok_or_else(|| bad("no tick".into()))?;
    let events = v["events"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|e| EngineEvent {
                    tick: e["tick"].as_u64().unwrap_or(tick),
                    kind: e["kind"].as_str().unwrap_or("").to_string(),
                    entity: e["entity"].as_u64(),
                    other: e["other"].as_u64(),
                    detail: e.get("detail").cloned().unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    world.insert_resource(HeardCarry { tick, events });
    Ok(())
}

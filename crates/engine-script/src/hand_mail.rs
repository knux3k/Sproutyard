//! Hand feedback for scripts (decision 0517): the hands module records `hand_touch`,
//! `hand_grab`, `hand_strain`, `hand_impact` and `hand_release` as engine events; here, at the
//! start of the next script stage, each becomes an `onMessage` for the hand's script (from the
//! object) and for the object's script (from the hand). Like contacts, it reads the events of
//! the previous game tick, so it needs no link to the hands module.

use crate::{Script, ScriptInbox};
use bevy_ecs::prelude::*;
use engine_core::module::EventLog;
use engine_core::scene::SceneId;
use serde_json::{Value, json};

/// Most hand messages delivered per tick (bounded, decision 0032).
const MAX: usize = 64;

pub(crate) fn deliver(world: &mut World, previous: Option<u64>) {
    let Some(previous) = previous else {
        return;
    };
    let Some(log) = world.get_resource::<EventLog>() else {
        return;
    };
    let mut mail: Vec<(u64, Value)> = Vec::new();
    for ev in log.of_tick(previous) {
        if !ev.kind.starts_with("hand_") || mail.len() >= MAX {
            continue;
        }
        let Some(hand) = ev.entity else {
            continue;
        };
        let object = ev.other.unwrap_or(0);
        mail.push((
            hand,
            json!({ "from": object, "kind": ev.kind, "detail": ev.detail }),
        ));
        if object != 0 && object != hand {
            mail.push((
                object,
                json!({ "from": hand, "kind": ev.kind, "detail": ev.detail }),
            ));
        }
    }
    if mail.is_empty() {
        return;
    }
    let mut q = world.query_filtered::<(Entity, &SceneId), With<Script>>();
    let targets: Vec<(u64, Entity)> = q.iter(world).map(|(e, id)| (id.0, e)).collect();
    for (to, message) in mail {
        let Some(&(_, e)) = targets.iter().find(|(id, _)| *id == to) else {
            continue;
        };
        let mut list: Vec<Value> = world
            .get::<ScriptInbox>(e)
            .and_then(|i| serde_json::from_str(&i.data).ok())
            .unwrap_or_default();
        list.push(message);
        let data = Value::Array(list).to_string();
        world.entity_mut(e).insert(ScriptInbox { data });
    }
}

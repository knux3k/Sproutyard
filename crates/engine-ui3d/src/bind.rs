//! `UiBind` (decision 0529): widget values tied to `GameState`, component fields and player
//! settings. One system in `Stage::Input`, right after the pointers and focus moved the
//! widgets, so a slider the player dragged reaches its source on the same tick.
//!
//! Everything it reads or writes is simulation state (or a recorded request), so a replay and a
//! restored save sync the same way. A world without `UiBind` pays one archetype scan.

use crate::components::*;
use bevy_ecs::prelude::*;
use engine_core::active::Off;
use engine_core::compose::GameState;
use engine_core::module::EventLog;
use engine_core::scene::SceneId;
use engine_core::tokens::number_text;
use serde_json::{Value, json};

/// Stable error code of a `to` that names no source kind or a malformed component path.
pub const BAD_SOURCE: &str = "ui.bad_bind";

/// What a `to` names.
enum Source<'a> {
    State(&'a str),
    Field(&'a str),
    Setting(&'a str),
}

fn source(to: &str) -> Option<Source<'_>> {
    if let Some(k) = to.strip_prefix("state:") {
        return (!k.is_empty()).then_some(Source::State(k));
    }
    if let Some(p) = to.strip_prefix("c:") {
        return engine_core::fields::split(p).map(|_| Source::Field(p));
    }
    let k = to.strip_prefix("setting:")?;
    (!k.is_empty()).then_some(Source::Setting(k))
}

/// The value rule of `UiBind`: every binding names an item and a source kind.
pub fn check(value: &mut dyn bevy_reflect::Reflect) -> std::result::Result<(), String> {
    let Some(b) = value.downcast_mut::<UiBind>() else {
        return Err("a value of another type was given for `UiBind`".into());
    };
    for (i, x) in b.binds.iter().enumerate() {
        if x.item.is_empty() {
            return Err(format!("`UiBind` binding {i}: `item` is empty"));
        }
        if source(&x.to).is_none() {
            return Err(format!(
                "`UiBind` binding {i}: `to` must be `state:<key>`, `c:<entity>.<Component>.<field>` or `setting:<key>`, not `{}`",
                x.to
            ));
        }
    }
    Ok(())
}

/// The widget's value as a number, and whether it is a switch.
fn widget_value(w: &UiWidget) -> Option<f32> {
    match w {
        UiWidget::Slider { value, .. } | UiWidget::Progress { value, .. } => Some(*value),
        UiWidget::Toggle { on, .. } => Some(f32::from(u8::from(*on))),
        UiWidget::List { selected, .. } => Some(*selected as f32),
        _ => None,
    }
}

fn set_widget(w: &mut UiWidget, v: f32) {
    match w {
        UiWidget::Slider { value, .. } | UiWidget::Progress { value, .. } => *value = v,
        UiWidget::Toggle { on, .. } => *on = v >= 0.5,
        UiWidget::List { selected, .. } => *selected = v.round() as i32,
        _ => {}
    }
}

/// `v` as the JSON a source keeps: a switch as a bool, a row as a whole number, else a number
/// with the shortest text of the `f32`.
fn json_of(w: &UiWidget, v: f32) -> Value {
    match w {
        UiWidget::Toggle { .. } => json!(v >= 0.5),
        UiWidget::List { .. } => json!(v.round() as i64),
        _ => v.to_string().parse::<f64>().map_or(Value::Null, |n| json!(n)),
    }
}

fn read(world: &World, s: &Source) -> Option<f32> {
    match s {
        Source::State(k) => match world.get_resource::<GameState>()?.get(k)? {
            Value::Number(n) => n.as_f64().map(|n| n as f32),
            Value::Bool(b) => Some(f32::from(u8::from(b))),
            _ => None,
        },
        Source::Field(p) => engine_core::fields::read_number(world, p).map(|n| n as f32),
        // A setting is presentation: its value never enters the widget (decision 0529).
        Source::Setting(_) => None,
    }
}

/// Writes `v` to the source. False when it could not (the sync tries again next tick).
fn write(world: &mut World, s: &Source, w: &UiWidget, v: f32) -> bool {
    match s {
        Source::State(k) => {
            let mut state = world.get_resource_or_insert_with(GameState::default);
            state.set(k, json_of(w, v)).is_ok()
        }
        Source::Field(p) => engine_core::fields::write_number(world, p, f64::from(v)).is_ok(),
        Source::Setting(k) => {
            let text = match w {
                UiWidget::Toggle { .. } => (v >= 0.5).to_string(),
                _ => number_text(f64::from(v), ""),
            };
            let mut req = world.get_resource_or_insert_with(engine_settings::SettingsRequest::default);
            // One request at a time; the host's answer empties it.
            if !req.key.is_empty() {
                return false;
            }
            req.key = (*k).to_string();
            req.value = text;
            true
        }
    }
}

/// Syncs every `UiBind` (entities in scene-id order).
pub(crate) fn ui_bind(world: &mut World) {
    let Some(id) = world.components().component_id::<UiBind>() else {
        return;
    };
    if !world.archetypes().iter().any(|a| !a.is_empty() && a.contains(id)) {
        return;
    }
    let mut order: Vec<(u64, Entity)> = world
        .query_filtered::<(&SceneId, Entity), (With<UiBind>, With<UiContent>, Without<Off>)>()
        .iter(world)
        .map(|(s, e)| (s.0, e))
        .collect();
    order.sort_unstable();
    for (scene_id, e) in order {
        let Some(mut binds) = world
            .get_mut::<UiBind>(e)
            .map(|mut b| std::mem::take(&mut b.binds))
        else {
            continue;
        };
        for b in &mut binds {
            sync(world, e, scene_id, b);
        }
        if let Some(mut slot) = world.get_mut::<UiBind>(e) {
            slot.binds = binds;
        }
    }
}

fn sync(world: &mut World, e: Entity, scene_id: u64, b: &mut UiBinding) {
    let Some(src) = source(&b.to) else { return };
    let item = world
        .get::<UiContent>(e)
        .and_then(|c| c.items.iter().position(|i| i.id == b.item));
    let Some(item) = item else {
        report(world, scene_id, b, "ui.bind_no_item");
        return;
    };
    let Some(widget) = world.get::<UiContent>(e).map(|c| c.items[item].widget.clone()) else {
        return;
    };
    let Some(wv) = widget_value(&widget) else {
        report(world, scene_id, b, "ui.bind_not_a_value");
        return;
    };
    let from_source = read(world, &src);
    let to_source = if !b.live {
        // First tick: the source leads; a source with no value takes the widget's.
        match from_source {
            Some(s) => {
                put(world, e, item, s);
                b.seen = s;
                b.live = true;
                return;
            }
            // A setting is not the simulation's to read: the scene's value stands until the
            // player moves the widget.
            None if matches!(src, Source::Setting(_)) => {
                b.seen = wv;
                b.live = true;
                return;
            }
            None => true,
        }
    } else {
        wv != b.seen
    };
    if to_source {
        if write(world, &src, &widget, wv) {
            b.seen = wv;
            b.live = true;
        }
    } else if let Some(s) = from_source
        && s != b.seen
    {
        put(world, e, item, s);
        b.seen = s;
    }
}

fn put(world: &mut World, e: Entity, item: usize, v: f32) {
    if let Some(mut c) = world.get_mut::<UiContent>(e) {
        set_widget(&mut c.items[item].widget, v);
    }
}

/// One event per binding and problem: `live` stays false for a binding that never worked, so the
/// first report marks it and the later ticks stay quiet.
fn report(world: &mut World, scene_id: u64, b: &mut UiBinding, code: &str) {
    if b.live {
        return;
    }
    b.live = true;
    let tick = world
        .get_resource::<engine_core::builtin::SimClock>()
        .map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        log.push(
            tick,
            "ui_bind_failed",
            Some(scene_id),
            None,
            json!({ "code": code, "item": b.item, "to": b.to }),
        );
    }
}

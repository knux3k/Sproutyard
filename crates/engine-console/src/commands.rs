//! The commands. Each takes the world and the rest of the line and gives rows of output or an
//! error row. They use what a script can use, so the same line gives the same result in a
//! window, a headless run and a replay.

use bevy_ecs::prelude::*;
use engine_core::builtin::{Position, SimClock};
use engine_core::console::{COMMAND_EVENT, ConsoleCommands, ConsoleLayers, MAX_ARGS};
use engine_core::copy::max_scene_id;
use engine_core::module::EventLog;
use engine_core::prefab::{SpawnRequest, spawn};
use engine_core::scene::{SceneId, SceneName};
use engine_core::spatial::{Transform, Vec3};
use engine_core::time::{SCALE_MAX, SCALE_MIN, TimeControl, TimeLimits};
use engine_core::{Kind, Registry};

/// Longest value `res` prints; the full value is what `observe_resource` is for.
const VALUE_CHARS: usize = 400;

/// Runs one typed line. Errors come back as an `error:` row; an empty line prints nothing.
pub(crate) fn run(world: &mut World, registry: &Registry, line: &str) -> Vec<String> {
    let line = line.trim();
    if line.is_empty() {
        return Vec::new();
    }
    let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let rest = rest.trim();
    let result = match name {
        "help" => Ok(help(world)),
        "pause" => time(world, Some(true), None),
        "resume" => time(world, Some(false), None),
        "speed" => speed(world, rest),
        "res" => res(world, registry, rest),
        "set" => set(world, registry, rest),
        "tp" => tp(world, rest),
        "spawn" => spawn_prefab(world, registry, rest),
        "layer" => layer(world, rest),
        other => game_command(world, other, rest),
    };
    result.unwrap_or_else(|e| vec![format!("error: {e}")])
}

fn help(world: &World) -> Vec<String> {
    let mut rows = vec![
        "pause | resume | speed <scale>      time".to_string(),
        "res [Name]                          read a resource".to_string(),
        "set <Name> <json>                   replace a resource".to_string(),
        "tp <x> <y> <z>                      move the entity named player".to_string(),
        "spawn <prefab> [x y z]              spawn a prefab of PrefabSet".to_string(),
        "layer [name | labels | off]         debug layers drawn in the window".to_string(),
    ];
    if let Some(list) = world.get_resource::<ConsoleCommands>() {
        rows.extend(list.0.iter().map(|c| format!("{:<12}{}", c.name, c.help)));
    }
    rows
}

/// `pause`, `resume`, `speed`: the `TimeControl` resource, made when the scene has none.
fn time(world: &mut World, paused: Option<bool>, scale: Option<f32>) -> Result<Vec<String>, String> {
    let mut t = world.get_resource_or_insert_with(TimeControl::default);
    if let Some(p) = paused {
        t.paused = p;
    }
    if let Some(s) = scale {
        t.scale = s;
    }
    Ok(vec![format!(
        "{} at speed {}",
        if t.paused { "paused" } else { "running" },
        t.scale
    )])
}

fn speed(world: &mut World, rest: &str) -> Result<Vec<String>, String> {
    let max = world
        .get_resource::<TimeLimits>()
        .map_or(SCALE_MAX, |l| l.max_scale);
    let s: f32 = rest
        .parse()
        .map_err(|_| format!("speed needs a number from {SCALE_MIN} to {max}"))?;
    if !s.is_finite() || !(SCALE_MIN..=max).contains(&s) {
        return Err(format!("speed must be from {SCALE_MIN} to {max}"));
    }
    time(world, None, Some(s))
}

fn resource_entry<'r>(
    registry: &'r Registry,
    name: &str,
) -> Result<&'r engine_core::registry::TypeEntry, String> {
    registry
        .get(name)
        .filter(|e| e.kind == Kind::Resource)
        .ok_or_else(|| format!("`{name}` is not a resource (res lists the ones this scene has)"))
}

fn res(world: &World, registry: &Registry, rest: &str) -> Result<Vec<String>, String> {
    if rest.is_empty() {
        let names: Vec<&str> = registry
            .entries()
            .filter(|e| e.kind == Kind::Resource && e.get(world, None).is_some())
            .map(|e| e.name)
            .collect();
        return Ok(vec![names.join(" ")]);
    }
    let entry = resource_entry(registry, rest)?;
    let value = entry
        .get(world, None)
        .ok_or_else(|| format!("this scene has no `{rest}`"))?;
    let text = registry.to_json(value).to_string();
    Ok(vec![text.chars().take(VALUE_CHARS).collect()])
}

fn set(world: &mut World, registry: &Registry, rest: &str) -> Result<Vec<String>, String> {
    let (name, json) = rest
        .split_once(char::is_whitespace)
        .ok_or("set needs a resource name and a JSON value")?;
    let entry = resource_entry(registry, name)?;
    let value: serde_json::Value = serde_json::from_str(json.trim()).map_err(|e| format!("not JSON: {e}"))?;
    let mut boxed = registry
        .from_json(entry, &value)
        .map_err(|e| format!("`{name}` does not accept it: {e}"))?;
    entry.check(boxed.as_mut())?;
    entry.insert(world, None, boxed)?;
    Ok(vec![format!("{name} set")])
}

/// Three finite numbers.
fn point(rest: &str) -> Result<Vec3, String> {
    let n: Vec<f32> = rest
        .split_whitespace()
        .map(|w| w.parse::<f32>().ok().filter(|v| v.is_finite()))
        .collect::<Option<_>>()
        .ok_or("coordinates are numbers")?;
    match n[..] {
        [x, y, z] => Ok(Vec3::new(x, y, z)),
        _ => Err("needs x y z".to_string()),
    }
}

fn tp(world: &mut World, rest: &str) -> Result<Vec<String>, String> {
    let to = point(rest)?;
    let mut q = world.query::<(Entity, &SceneId, &SceneName)>();
    let player = q
        .iter(world)
        .filter(|(_, _, n)| n.0.eq_ignore_ascii_case("player"))
        .min_by_key(|(_, id, _)| id.0)
        .map(|(e, id, _)| (e, id.0));
    let (e, id) = player.ok_or("no entity is named player")?;
    let mut ent = world.entity_mut(e);
    if let Some(mut p) = ent.get_mut::<Position>() {
        (p.x, p.y, p.z) = (to.x, to.y, to.z);
    } else if let Some(mut t) = ent.get_mut::<Transform>() {
        t.translation = to;
    } else {
        return Err(format!("entity {id} has no Position or Transform"));
    }
    Ok(vec![format!("entity {id} at {} {} {}", to.x, to.y, to.z)])
}

fn spawn_prefab(world: &mut World, registry: &Registry, rest: &str) -> Result<Vec<String>, String> {
    let (file, at) = match rest.split_once(char::is_whitespace) {
        Some((f, p)) => (f, Some(point(p)?)),
        None if rest.is_empty() => return Err("spawn needs a prefab file".to_string()),
        None => (rest, None),
    };
    let at = at.map(|translation| Transform {
        translation,
        ..Transform::default()
    });
    let max_live = max_scene_id(world);
    let req = SpawnRequest {
        file,
        at,
        overrides: None,
        name: None,
    };
    let made = spawn(world, registry, &req, max_live).map_err(|errs| {
        errs.0
            .first()
            .map_or("refused".to_string(), |d| format!("{}: {}", d.code, d.message))
    })?;
    let root = made.first().map_or(0, |m| m.0);
    Ok(vec![format!("spawned {} entities, root {root}", made.len())])
}

fn layer(world: &mut World, rest: &str) -> Result<Vec<String>, String> {
    let known: Vec<&'static str> = engine_core::debug::layers(world).iter().map(|l| l.0).collect();
    let mut on = world.get_resource_or_insert_with(ConsoleLayers::default);
    match rest {
        "" => {}
        "off" => *on = ConsoleLayers::default(),
        "labels" => on.labels = !on.labels,
        name if known.contains(&name) => match on.layers.iter().position(|l| l == name) {
            Some(i) => {
                on.layers.remove(i);
            }
            None => on.layers.push(name.to_string()),
        },
        name => return Err(format!("no layer `{name}`; known: {}", known.join(" "))),
    }
    let shown: Vec<String> = known
        .iter()
        .map(|k| format!("{}{k}", if on.layers.iter().any(|l| l == k) { "*" } else { "" }))
        .collect();
    Ok(vec![format!(
        "{} (labels {})",
        shown.join(" "),
        if on.labels { "on" } else { "off" }
    )])
}

/// A command a script added: sent as an event the scripts that listen hear next tick.
fn game_command(world: &mut World, name: &str, rest: &str) -> Result<Vec<String>, String> {
    let known = world
        .get_resource::<ConsoleCommands>()
        .is_some_and(|c| c.0.iter().any(|g| g.name == name));
    if !known {
        return Err(format!("no command `{name}`; help lists them"));
    }
    let args: String = rest.chars().take(MAX_ARGS).collect();
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        log.push(
            tick,
            COMMAND_EVENT,
            None,
            None,
            serde_json::json!({ "name": name, "args": args }),
        );
    }
    Ok(vec![format!("{name} sent")])
}

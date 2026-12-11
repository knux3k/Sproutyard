//! Reading and writing one number of one component by name (decision 0528): the path
//! `<entity>.<Component>.<field>` that UI text tokens (`{c:...}`) and `UiBind` use.
//!
//! `<entity>` is a scene id (`7`) or an entity name (`player`). Reads go through
//! [`ComponentRead`], writes through [`crate::tween::ComponentAccess`]; both are tables of plain
//! function pointers filled by [`crate::registry::Registry::init_world`], never registered,
//! saved or hashed.

use crate::scene::{SceneId, SceneName};
use bevy_ecs::prelude::*;
use bevy_reflect::{GetPath, PartialReflect, Reflect};
use std::collections::BTreeMap;

/// Reads a component by registered name. A plain function pointer per type.
pub type GetFn = for<'w> fn(&'w World, Option<Entity>) -> Option<&'w dyn Reflect>;

/// Per-world table from component name to its [`GetFn`] (components only).
#[derive(Resource, Clone, Default)]
pub struct ComponentRead(pub BTreeMap<&'static str, GetFn>);

/// A `<entity>.<Component>.<field>` path split into its three parts. `None` when a part is
/// missing.
pub fn split(path: &str) -> Option<(&str, &str, &str)> {
    let (who, rest) = path.split_once('.')?;
    let (component, field) = rest.split_once('.')?;
    (!who.is_empty() && !component.is_empty() && !field.is_empty()).then_some((who, component, field))
}

/// The entity `who` names: a scene id when it is a whole number, else a scene name. The
/// lowest scene id wins when two entities share a name.
pub fn find(world: &World, who: &str) -> Option<Entity> {
    let id = who.parse::<u64>().ok();
    let mut best: Option<(u64, Entity)> = None;
    for e in world.iter_entities() {
        let Some(sid) = e.get::<SceneId>() else { continue };
        let hit = match id {
            Some(id) => sid.0 == id,
            None => e.get::<SceneName>().is_some_and(|n| n.0 == who),
        };
        if hit && best.is_none_or(|(b, _)| sid.0 < b) {
            best = Some((sid.0, e.id()));
        }
    }
    best.map(|(_, e)| e)
}

/// A number or switch in a reflected field, as `f64`; `None` for any other type.
fn number_of(f: &dyn PartialReflect) -> Option<f64> {
    if let Some(v) = f.try_downcast_ref::<f32>() {
        return Some(f64::from(*v));
    }
    if let Some(v) = f.try_downcast_ref::<f64>() {
        return Some(*v);
    }
    if let Some(v) = f.try_downcast_ref::<i32>() {
        return Some(f64::from(*v));
    }
    if let Some(v) = f.try_downcast_ref::<u32>() {
        return Some(f64::from(*v));
    }
    if let Some(v) = f.try_downcast_ref::<i64>() {
        return Some(*v as f64);
    }
    if let Some(v) = f.try_downcast_ref::<u64>() {
        return Some(*v as f64);
    }
    if let Some(v) = f.try_downcast_ref::<bool>() {
        return Some(f64::from(u8::from(*v)));
    }
    None
}

/// The field at `path` (`<entity>.<Component>.<field>`) as a number (a switch is 0 or 1).
pub fn read_number(world: &World, path: &str) -> Option<f64> {
    let (who, component, field) = split(path)?;
    let read = world.get_resource::<ComponentRead>()?.0.get(component)?;
    let c = read(world, Some(find(world, who)?))?;
    number_of(c.reflect_path(field).ok()?)
}

/// Why a write failed: a stable code.
pub type WriteError = &'static str;

/// Writes `value` to the number or switch at `path`. Whole-number types round to the nearest.
pub fn write_number(world: &mut World, path: &str, value: f64) -> Result<(), WriteError> {
    let (who, component, field) = split(path).ok_or("ui.bad_path")?;
    let get_mut = *world
        .get_resource::<crate::tween::ComponentAccess>()
        .and_then(|a| a.0.get(component))
        .ok_or("ui.unknown_component")?;
    let e = find(world, who).ok_or("ui.no_entity")?;
    let c = get_mut(world, e).ok_or("ui.no_component")?;
    let f = c.reflect_path_mut(field).map_err(|_| "ui.no_field")?;
    if let Some(v) = f.try_downcast_mut::<f32>() {
        *v = value as f32;
    } else if let Some(v) = f.try_downcast_mut::<f64>() {
        *v = value;
    } else if let Some(v) = f.try_downcast_mut::<i32>() {
        *v = value.round() as i32;
    } else if let Some(v) = f.try_downcast_mut::<u32>() {
        *v = value.round().max(0.0) as u32;
    } else if let Some(v) = f.try_downcast_mut::<bool>() {
        *v = value >= 0.5;
    } else {
        return Err("ui.not_a_number");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_split_into_three_parts() {
        assert_eq!(split("7.Health.value"), Some(("7", "Health", "value")));
        assert_eq!(
            split("hero.Transform.translation.y"),
            Some(("hero", "Transform", "translation.y"))
        );
        assert_eq!(split("7.Health"), None);
        assert_eq!(split(".A.b"), None);
    }
}

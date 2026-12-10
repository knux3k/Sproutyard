//! Scripts reach a game's declared components (decision 0366) by name, like registered ones.
//!
//! The declarations are the world's [`GameTypes`] resource (an `Arc` to one shared list); the
//! values are the entity's [`GameData`] store. Each call returns `None` when `name` is not a
//! declared component, so the caller goes on to the registered types.

use bevy_ecs::entity::Entity;
use bevy_ecs::world::World;
use engine_core::game_data::{self, GameData, GamePart, GameTypes};

/// True when `name` is declared.
pub(crate) fn declared(world: &World, name: &str) -> bool {
    world
        .get_resource::<GameTypes>()
        .is_some_and(|t| t.get(name).is_some())
}

/// The component's JSON text: `Some(None)` when the entity has none.
pub(crate) fn get(world: &World, e: Entity, name: &str) -> Option<Option<String>> {
    if !declared(world, name) {
        return None;
    }
    Some(
        world
            .get::<GameData>(e)
            .and_then(|d| d.get(name))
            .map(|p| game_data::part_to_json(p).to_string()),
    )
}

pub(crate) fn has(world: &World, e: Entity, name: &str) -> Option<bool> {
    if !declared(world, name) {
        return None;
    }
    Some(world.get::<GameData>(e).is_some_and(|d| d.get(name).is_some()))
}

/// Reads `value` as the declared component `name`; the error is the script's message.
pub(crate) fn read(world: &World, name: &str, value: &serde_json::Value) -> Option<Result<GamePart, String>> {
    let types = world.get_resource::<GameTypes>()?;
    let decl = types.get(name)?;
    Some(decl.read(value).map_err(|p| {
        format!(
            "script.bad_value: `{name}` does not accept {value}: {}",
            game_data::problems_text(&p)
        )
    }))
}

/// Writes the declared component `name` on `e`, adding the store when it has none.
pub(crate) fn set(
    world: &mut World,
    e: Entity,
    name: &str,
    value: &serde_json::Value,
) -> Option<Result<(), String>> {
    let part = match read(world, name, value)? {
        Ok(p) => p,
        Err(msg) => return Some(Err(msg)),
    };
    Some(put(world, e, part))
}

/// Puts `part` into `e`'s store.
pub(crate) fn put(world: &mut World, e: Entity, part: GamePart) -> Result<(), String> {
    let Ok(mut ent) = world.get_entity_mut(e) else {
        return Err(format!("script.no_entity: entity {e} does not exist"));
    };
    match ent.get_mut::<GameData>() {
        Some(mut d) => d.set(part),
        None => {
            let mut d = GameData::default();
            d.set(part);
            ent.insert(d);
        }
    }
    Ok(())
}

//! Kept cells as save parts (decision 0624): each `WorldCellState.stored` cell's entities
//! are written as the part `cells.<x>_<z>`, so a save after ten cells changed writes ten
//! parts, not every kept cell. The store itself stays in the hashed resource.
//!
//! Both functions work on the scene value being saved or loaded (JSON), on the save
//! writer's thread or at load; the world is never touched. Part bytes are the entities'
//! compact JSON text exactly as the store holds it, so a loaded world hashes as it did.

use engine_core::error::{Diagnostic, Result};
use engine_core::parts::{Part, PartFns, PartMigrate};
use engine_core::scene::{Scene, SceneEntity};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The world cells module's part functions.
pub const PARTS: PartFns = PartFns {
    name: "cells",
    split,
    join,
};

/// Stable error code: a save's cell part does not fit the cells it was saved with.
pub const PART: &str = "cells.part";

fn key(cell: &Value) -> Option<String> {
    let x = cell.get("x")?.as_i64()?;
    let z = cell.get("z")?.as_i64()?;
    Some(format!("{x}_{z}"))
}

fn stored(scene: &mut Scene) -> Option<&mut Vec<Value>> {
    scene
        .resources
        .get_mut("WorldCellState")?
        .get_mut("stored")?
        .as_array_mut()
}

/// Moves each kept cell's entities into a part, leaving "" in the scene.
fn split(scene: &mut Scene, out: &mut Vec<Part>) {
    let Some(list) = stored(scene) else {
        return;
    };
    for cell in list.iter_mut() {
        let Some(key) = key(cell) else {
            continue;
        };
        let Some(Value::String(text)) = cell.get_mut("entities") else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        out.push(Part {
            key,
            version: 0,
            // The scene is the writer's own copy: the text moves into the part, no copy.
            bytes: std::mem::take(text).into_bytes(),
        });
    }
}

/// Puts each part's entities back into its kept cell, migrating old parts first.
fn join(scene: &mut Scene, parts: Vec<Part>, migrate: &PartMigrate) -> Result<()> {
    // The map's key is a copy of the part's short key; the bytes move, never copied.
    let mut by_key: BTreeMap<String, Part> = parts.into_iter().map(|p| (p.key.clone(), p)).collect();
    if let Some(list) = stored(scene) {
        for cell in list.iter_mut() {
            let Some(k) = key(cell) else {
                continue;
            };
            let Some(part) = by_key.remove(&k) else {
                continue;
            };
            let mut text = String::from_utf8(part.bytes)
                .map_err(|_| Diagnostic::error(PART, format!("cell part `{k}` is not UTF-8")))?;
            if part.version < migrate.current {
                text = migrated(&text, part.version, migrate)
                    .map_err(|e| Diagnostic::error(PART, format!("cell part `{k}`: {e}")))?;
            }
            if let Some(slot) = cell.get_mut("entities") {
                *slot = Value::String(text);
            }
        }
    }
    if let Some(k) = by_key.keys().next() {
        return Err(
            Diagnostic::error(PART, format!("cell part `{k}` names no kept cell in the save"))
                .fix("the save is damaged; load its backup or another slot")
                .into(),
        );
    }
    Ok(())
}

/// The entities of an old part as a scene fragment, migrated, and back in the store's form.
fn migrated(text: &str, from: u32, migrate: &PartMigrate) -> std::result::Result<String, String> {
    let list: Vec<Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut fragment = Scene::default();
    for item in list {
        let id = item
            .get("id")
            .and_then(Value::as_u64)
            .ok_or("an entity without an id")?;
        let name = item.get("name").and_then(Value::as_str).map(str::to_owned);
        let components = match item.get("components") {
            Some(Value::Object(m)) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            _ => BTreeMap::new(),
        };
        fragment.entities.push(SceneEntity { id, name, components });
    }
    (migrate.run)(&mut fragment, from).map_err(|e| {
        e.0.first()
            .map_or_else(|| "migration failed".to_string(), |d| d.message.clone())
    })?;
    let out: Vec<Value> = fragment
        .entities
        .into_iter()
        .map(|e| {
            let mut obj = Map::new();
            obj.insert(
                "components".into(),
                Value::Object(e.components.into_iter().collect()),
            );
            obj.insert("id".into(), json!(e.id));
            if let Some(n) = e.name {
                obj.insert("name".into(), json!(n));
            }
            Value::Object(obj)
        })
        .collect();
    Ok(Value::Array(out).to_string())
}

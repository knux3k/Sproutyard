//! Cutting one large scene into cell files by position (`world_cells_bake`).
//!
//! Entities that refer to each other (through any `SceneRef`, `ChildOf` included) form a
//! group and stay together, so a cell file never refers outside itself. A group goes to the
//! cell of its first root with a place (`Position`, else `Transform`; lowest id, no
//! `ChildOf`); a group that holds a `StreamAnchor`, a `RoundWorld`, a `Camera` or a `Placed`
//! (WLD-21), or has no place, stays in the main scene. Every entity a cell gets carries `InCell`. On a round world (decision 0756)
//! a group goes to the face strip cell of its root's place on the sphere, as the running
//! module would put it.
//!
//! Ownership: [`bake`] borrows the scene and the registry and returns new scenes it owns;
//! component values are copied once (canonical form), never shared.

use crate::{WorldCells, cell_of, check_settings};
use engine_core::copy;
use engine_core::error::{Diagnostic, Errors, Result};
use engine_core::registry::Registry;
use engine_core::scene::{Scene, SceneEntity};
use serde_json::json;
use std::collections::BTreeMap;

/// What a bake made.
pub struct Baked {
    /// The scene to run: what stayed, its resources and `WorldCells`.
    pub main: Scene,
    /// One scene per non-empty cell, ordered by (x, z).
    pub cells: Vec<((i32, i32), Scene)>,
    /// Entities moved into cells, and groups of entities that refer to each other.
    pub moved: usize,
    pub groups: usize,
    /// Most entities in one cell.
    pub largest: usize,
}

/// Finds the group of `i` (union-find with path halving).
fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Cuts `scene` into cells of `cell_m` metres whose files go in `folder` (as written into
/// `WorldCells.folder`). An existing `WorldCells` keeps its bands, lead and budget; a
/// `WorldCellState` is dropped, since the cells it names no longer exist as they were.
/// `faces`: the scene is a round world (its `RoundWorld` with `cell_m`).
pub fn bake(
    scene: &Scene,
    registry: &Registry,
    cell_m: f32,
    folder: &str,
    faces: Option<&crate::round::Faces>,
) -> Result<Baked> {
    let mut entities: Vec<&SceneEntity> = scene.entities.iter().collect();
    entities.sort_by_key(|e| e.id);
    let index: BTreeMap<u64, usize> = entities.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    let mut parent: Vec<usize> = (0..entities.len()).collect();
    for (i, e) in entities.iter().enumerate() {
        for (name, value) in &e.components {
            for r in copy::refs_of(registry, name, value, e.id)? {
                if let Some(&j) = index.get(&r) {
                    let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                    if a != b {
                        parent[a.max(b)] = a.min(b);
                    }
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..entities.len() {
        let g = find(&mut parent, i);
        groups.entry(g).or_default().push(i);
    }
    // `Position`, else `Transform.translation`, as the module reads it.
    let position = |e: &SceneEntity| -> Option<[f64; 3]> {
        let p = e
            .components
            .get("Position")
            .or_else(|| e.components.get("Transform").and_then(|t| t.get("translation")))?;
        let x = p.get("x")?.as_f64()?;
        let z = p.get("z")?.as_f64()?;
        let y = p.get("y").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
        Some([x, y, z])
    };
    let mut main: Vec<SceneEntity> = Vec::new();
    let mut cells: BTreeMap<(i32, i32), Vec<SceneEntity>> = BTreeMap::new();
    let mut moved = 0;
    for members in groups.values() {
        // The planet of a round world stays too: the module needs it before any cell loads.
        // Cameras stay where the game put them (a cell would take the view away when it
        // unloads), and so does what the game marked `Placed` (WLD-21).
        let anchored = members.iter().any(|&i| {
            let c = &entities[i].components;
            ["StreamAnchor", "RoundWorld", "Camera", "Placed"]
                .iter()
                .any(|k| c.contains_key(*k))
        });
        let root = members
            .iter()
            .find(|&&i| !entities[i].components.contains_key("ChildOf") && position(entities[i]).is_some())
            .or_else(|| members.iter().find(|&&i| position(entities[i]).is_some()));
        let cell = match (anchored, root) {
            (false, Some(&r)) => position(entities[r]).map(|p| match faces {
                Some(f) => f.cell_of(p),
                // As before round worlds: the stored f32 values.
                None => cell_of(p[0] as f32, p[2] as f32, cell_m),
            }),
            _ => None,
        };
        for &i in members {
            let e = entities[i];
            let mut components = BTreeMap::new();
            for (name, value) in &e.components {
                components.insert(name.clone(), copy::canonical_value(registry, name, value, e.id)?);
            }
            if let Some(c) = cell {
                components.insert("InCell".into(), json!({ "x": c.0, "z": c.1 }));
            }
            let out = SceneEntity {
                id: e.id,
                name: e.name.clone(),
                components,
            };
            match cell {
                Some(c) => {
                    cells.entry(c).or_default().push(out);
                    moved += 1;
                }
                None => main.push(out),
            }
        }
    }
    let mut resources = scene.resources.clone();
    resources.remove("WorldCellState");
    let mut wc = match resources.get("WorldCells") {
        Some(v) => registry
            .value_from_json::<WorldCells>("WorldCells", v)
            .map_err(|e| Errors::from(Diagnostic::error(crate::codes::SETTINGS, e)))?,
        None => WorldCells {
            folder: String::new(),
            cell_m,
            bands: vec![cell_m, 3.0 * cell_m],
            lead: 2,
            per_tick: 500,
        },
    };
    wc.folder = folder.to_owned();
    wc.cell_m = cell_m;
    check_settings(&wc)?;
    resources.insert(
        "WorldCells".into(),
        json!({
            "folder": wc.folder,
            "cell_m": wc.cell_m,
            "bands": wc.bands,
            "lead": wc.lead,
            "per_tick": wc.per_tick,
        }),
    );
    let largest = cells.values().map(Vec::len).max().unwrap_or(0);
    let groups_count = groups.len();
    Ok(Baked {
        main: Scene {
            resources,
            entities: main,
        },
        cells: cells
            .into_iter()
            .map(|(c, entities)| {
                (
                    c,
                    Scene {
                        resources: BTreeMap::new(),
                        entities,
                    },
                )
            })
            .collect(),
        moved,
        groups: groups_count,
        largest,
    })
}

/// The file name of cell `c` inside the cells folder.
pub fn file_name(c: (i32, i32)) -> String {
    format!("{}_{}.cell.json", c.0, c.1)
}

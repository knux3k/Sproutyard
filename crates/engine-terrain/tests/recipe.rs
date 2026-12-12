//! World recipes (package WLD-18, decision 0582) with the terrain module: tiles made from one
//! seed file, the file's hash in the scene, ground stores started by the recipe, the climate
//! seam, a changed file reported, and a bad file refused with its code.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::climate::ClimateAccess;
use engine_core::ground::{GroundAccess, GroundRead};
use engine_core::module::EventLog;
use engine_core::scene::SceneId;
use engine_terrain::recipe::{Prepared, WorldRecipe, hash_bytes, hash_text};
use engine_terrain::stores;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

const RECIPE: &str = r#"{
    "version": 1, "seed": 11, "world": { "size_m": [256, 256] }, "coarse": 64,
    "land": { "share": 0.5, "wavelength_m": 180, "sea_level_m": 20, "high_m": 6, "depth_m": 8 },
    "relief": { "ranges_m": 14, "range_wavelength_m": 90, "detail_m": 0.4, "detail_wavelength_m": 12, "passes": 3 },
    "climate": { "axis": "z", "warm_c": [22, 4], "wind_from": "west", "wet": 800, "rain_out": 40 },
    "climates": [ { "name": "dry", "wet": [0, 400] }, { "name": "mild" } ],
    "layers": [ { "layer": 1, "where": { "height_m": [-100, 0.5] } },
                { "layer": 3, "where": { "slope_deg": [25, 90] } },
                { "layer": 2, "where": { "climates": ["dry"] } } ],
    "stores": [ { "store": "ore", "amount": 300, "where": { "height_m": [0, 1000] } } ],
    "scatter": [ { "rule": "trees", "where": { "climates": ["mild"], "layers": [0] } } ]
}"#;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
    ])
}

fn dir(name: &str, recipe: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-recipe-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("isle.world.json"), recipe).unwrap();
    d
}

fn layer(g: f32) -> Value {
    json!({"texture": "", "color": {"r": 0.3, "g": g, "b": 0.2, "a": 1.0}, "roughness": 0.9, "tiling_m": 4.0, "numbers": []})
}

/// 4 x 4 tiles of 64 m from the recipe, with an ore store the recipe starts.
fn scene(hash: &str) -> String {
    json!({"format": "marionette.scene", "version": 1,
        "resources": {
            "FixedStep": {"dt": 1.0 / 60.0},
            "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}}
        },
        "entities": [{"id": 1, "name": "ground", "components": {
            "TerrainTiles": {
                "folder": "", "tiles_x": 4, "tiles_z": 4, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
                "noise": {"kind": 1, "seed": 7, "wavelength_m": 40.0, "amplitude_m": 0.0, "octaves": 1},
                "layers": [layer(0.5), layer(0.6), layer(0.7), layer(0.8)],
                "follow_cells": false, "loaded": [], "edited": []
            },
            "WorldRecipe": {"file": "isle.world.json", "hash": hash},
            "GroundStores": {"stores": [{
                "name": "ore", "unit": "kg", "cell_mm": 8000, "cap": 1000, "spread": 0,
                "cm3_per_unit": 0, "thresholds": [],
                "start": {"amount": 0, "noise": 1, "seed": 4, "wavelength_m": 0.0, "octaves": 1,
                          "low_m": 0.0, "high_m": 0.0, "max_slope_deg": 0.0, "layer": 0, "min_weight": 0}
            }], "tiles": [], "ledgers": []},
            "Transform": {
                "translation": {"x": 0.0, "y": 0.0, "z": 0.0},
                "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
                "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
            }
        }}]
    })
    .to_string()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, i)| i.0 == id).unwrap().0
}

fn heights(s: &Sim, x_mm: i64, z_mm: i64, n: usize) -> Vec<i64> {
    let read = GroundRead {
        x_mm,
        z_mm,
        cell_mm: 1000,
        columns: n,
        rows: n,
    };
    let mut out = vec![0; n * n];
    GroundAccess::read_heights(&s.world, &read, &mut out).unwrap();
    out
}

#[test]
fn tiles_are_made_from_the_recipe_and_its_hash_is_in_the_scene() {
    let d = dir("tiles", RECIPE);
    let mut s = Sim::with_modules(&scene(""), None, 1, modules(), d.clone()).unwrap();
    s.run(1);
    let e = entity(&mut s, 1);
    let wr = s.world.get::<WorldRecipe>(e).unwrap().clone();
    assert_eq!(wr.hash, hash_text(hash_bytes(RECIPE.as_bytes())));
    // The ground is the recipe's bytes: tile (2, 1) read through the seam is the pure function.
    let p = Prepared::new(RECIPE, &engine_jobs::Jobs::inline()).unwrap();
    let (want, _) = p.flat_tile(128.0, 64.0, 1.0, 65, 5);
    let got = heights(&s, 128_000, 64_000, 64);
    for j in 0..64 {
        for i in 0..64 {
            // The seam reads cell centres; a cell's centre height lies between its corners.
            let corners = [
                want[j * 65 + i],
                want[j * 65 + i + 1],
                want[(j + 1) * 65 + i],
                want[(j + 1) * 65 + i + 1],
            ]
            .map(|v| i64::from(v) * 5);
            let (lo, hi) = (*corners.iter().min().unwrap(), *corners.iter().max().unwrap());
            let g = got[j * 64 + i];
            assert!(g >= lo && g <= hi, "cell {i}, {j}: {g} not in {lo}..{hi}");
        }
    }
    // Sea and land: the recipe's sea level is 20 m.
    let all = heights(&s, 0, 0, 256);
    assert!(all.iter().any(|h| *h < 20_000) && all.iter().any(|h| *h > 20_000));
    // Nothing is stored until a tile is edited.
    let t = s.world.get::<engine_terrain::TerrainTiles>(e).unwrap();
    assert!(t.edited.is_empty());
    // The store starts where the recipe says: only on land, never past its amount.
    let info = stores::info(&mut s.world, 1).unwrap();
    let started = info.stores[0].started;
    assert!(started > 0 && started < 300 * 32 * 32, "{info:?}");
    // The climate seam answers inside the world and not outside.
    let access = *s.world.resource::<ClimateAccess>();
    let c = (access.at)(&s.world, [40.0, 0.0, 200.0]).unwrap();
    assert!(c.warm_c < 22.0 && c.wet <= 800.0, "{c:?}");
    assert!((access.at)(&s.world, [-5.0, 0.0, 10.0]).is_none());
    assert!((access.keep)(&s.world, "trees", [40.0, 0.0, 200.0]).is_some());
    assert!((access.keep)(&s.world, "no-such-rule", [40.0, 0.0, 200.0]).is_none());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_changed_recipe_is_reported_and_a_bad_one_refused() {
    let d = dir("changed", RECIPE);
    let mut s = Sim::with_modules(&scene("0123456789abcdef"), None, 1, modules(), d.clone()).unwrap();
    s.run(1);
    let log = s.world.resource::<EventLog>();
    assert!(
        log.events.iter().any(|ev| ev.kind == "world_recipe_changed"),
        "a different hash in the scene is reported"
    );
    let e = entity(&mut s, 1);
    assert_eq!(
        s.world.get::<WorldRecipe>(e).unwrap().hash,
        hash_text(hash_bytes(RECIPE.as_bytes()))
    );
    std::fs::write(
        d.join("isle.world.json"),
        RECIPE.replace("\"version\": 1", "\"version\": 9"),
    )
    .unwrap();
    let err = match Sim::with_modules(&scene(""), None, 1, modules(), d.clone()) {
        Ok(_) => panic!("a bad recipe loads"),
        Err(e) => e.to_string(),
    };
    assert!(
        err.contains("terrain.recipe") && err.contains("version 9"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_recipe_that_does_not_fit_the_tiles_is_refused() {
    let d = dir("size", &RECIPE.replace("[256, 256]", "[512, 256]"));
    let err = match Sim::with_modules(&scene(""), None, 1, modules(), d.clone()) {
        Ok(_) => panic!("a recipe of another size loads"),
        Err(e) => e.to_string(),
    };
    assert!(err.contains("size_m"), "{err}");
    let _ = std::fs::remove_dir_all(d);
}

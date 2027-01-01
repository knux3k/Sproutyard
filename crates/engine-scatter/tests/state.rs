//! Scatter as state (package WLD-17, decision 0581): a copy taken out of a forest of 100,000
//! copies, carried and planted elsewhere survives a save and a load with pinned hashes; a
//! stage pass moves every row once per period on one and four threads; changed cells save in
//! groups and older one-cell parts still load; finding along a ray names the copy in front; and a scatter without the
//! state is built exactly as before.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::module::{ScatterAccess, ScatterFilter, ScatterPlant, ScatterRowView};
use engine_core::scene::{Scene, SceneId};
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks, Transform};
use engine_scatter::{ScatterPiece, copies, info, state};
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_scatter::ScatterModule),
    ])
}

fn at(t: [f32; 3]) -> Value {
    json!({
        "translation": {"x": t[0], "y": t[1], "z": t[2]},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
    })
}

/// A flat terrain `side` metres across, centred on the origin, at height 0.
fn terrain(side: u32) -> Value {
    json!({
        "Terrain": {
            "heights": "",
            "noise": {"kind": 1, "seed": 4, "wavelength_m": 40.0, "amplitude_m": 0.0, "octaves": 1},
            "columns": side, "rows": side, "cell_mm": 1000, "step_mm": 5,
            "layers": [{"texture": "", "color": {"r": 0.3, "g": 0.5, "b": 0.2, "a": 1.0}, "roughness": 0.9, "tiling_m": 4.0, "numbers": []}],
            "splat": "",
            "edits": []
        },
        "Transform": at([-(side as f32) / 2.0, 0.0, -(side as f32) / 2.0])
    })
}

fn trees(size: f32, cell_m: f32) -> Value {
    json!({
        "items": [
            {"asset": "primitive:cone", "weight": 3.0, "height_m": 4.0, "sway": 0.0, "collider_radius": 0.3,
             "color": {"r": 0.1, "g": 0.4, "b": 0.1, "a": 1.0}},
            {"asset": "primitive:sphere", "weight": 1.0, "height_m": 1.0, "sway": 0.0, "collider_radius": 0.0,
             "color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0}}
        ],
        "surface": "Ground", "size_x": size, "size_z": size,
        "density": 1.0, "spacing": 0.0, "min_height": -100.0, "max_height": 100.0,
        "max_slope_degrees": 60.0, "mask_m": 0.0, "mask_cut": 0.0, "turn_degrees": 360.0,
        "scale_min": 0.8, "scale_max": 1.2, "seed": 11, "reach": 20.0, "cell_m": cell_m,
        "far_m": 0.0, "thin_m": 0.0
    })
}

fn stages() -> Value {
    json!([
        {"item": 0, "stage": 1, "asset": "primitive:capsule", "scale": 0.3, "height_m": 0.0, "collider": false, "prefab": ""},
        {"item": 0, "stage": 2, "asset": "primitive:cylinder", "scale": 1.0, "height_m": 0.5, "collider": true, "prefab": ""}
    ])
}

fn state_of(rules: Value, period: u32) -> Value {
    json!({"stages": stages(), "rules": rules, "period": period, "cells": [], "next_id": 0})
}

fn scene(size: f32, cell_m: f32, state: Option<Value>) -> String {
    let mut forest = json!({"Scatter": trees(size, cell_m), "Transform": at([0.0, 0.0, 0.0])});
    if let Some(s) = state {
        forest["ScatterState"] = s;
    }
    let side = (size as u32 + 4).next_multiple_of(2);
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": {
            "FixedStep": {"dt": 1.0 / 60.0},
            "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}}
        },
        "entities": [
            {"id": 1, "name": "ground", "components": terrain(side)},
            {"id": 2, "name": "forest", "components": forest}
        ]
    })
    .to_string()
}

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, None, 1, modules(), std::env::temp_dir()).unwrap()
}

fn access(s: &Sim) -> ScatterAccess {
    *s.world.resource::<ScatterAccess>()
}

fn entity(s: &mut Sim, id: u64) -> Entity {
    let mut q = s.world.query::<(Entity, &SceneId)>();
    q.iter(&s.world).find(|(_, i)| i.0 == id).unwrap().0
}

fn drawn(s: &Sim, asset: &str) -> usize {
    let hooks = s.world.resource::<BulkDrawHooks>().clone();
    let mut out: Vec<BulkDraw> = Vec::new();
    for h in &hooks.0 {
        h(&s.world, &BulkDrawContext::default(), &mut out);
    }
    out.iter()
        .filter(|b| b.asset == asset)
        .map(|b| b.transforms.len())
        .sum()
}

/// Pinned once from the run below; a change means placement, the state's text or the hash
/// changed.
const FOREST_HASH: &str = "1091ae9e8819bb178b6491c0e34f6abf3a6a366bbffd1f3717f01d027e5a5836";

#[test]
fn a_hand_takes_a_tree_out_of_a_forest_of_100000_carries_it_and_plants_it_elsewhere() {
    let text = scene(317.0, 16.0, Some(state_of(json!([]), 0)));
    let mut s = sim(&text);
    s.run(2);
    let a = access(&s);
    let all = (a.count)(&s.world, 2, ScatterFilter::default()).unwrap();
    assert_eq!(all, 317 * 317, "a forest of 100,489 copies");
    // The hand points down at a tree from 20 m above a spot in the forest.
    let spot = [30.2f32, 0.0, -41.7];
    let near = (a.near)(&s.world, 2, spot, 3.0, 64, 0);
    let tree = *near.iter().find(|v| v.item == 0).unwrap();
    let ray = (a.ray)(
        &s.world,
        0,
        [tree.position[0], 20.0, tree.position[2]],
        [0.0, -1.0, 0.0],
        40.0,
    )
    .expect("the ray names the copy under it");
    assert_eq!((ray.scatter, ray.row), (2, tree.row));
    assert!((ray.distance - (20.0 - 4.0 * tree.scale)).abs() < 1e-3, "{ray:?}");

    let piece = (a.take)(&mut s.world, None, 2, tree.row).unwrap();
    assert_eq!((a.count)(&s.world, 2, ScatterFilter::default()).unwrap(), all - 1);
    assert!((a.row)(&s.world, 2, tree.row).is_none(), "out while carried");
    let e = entity(&mut s, piece);
    let p = *s.world.get::<ScatterPiece>(e).unwrap();
    assert_eq!((p.scatter.0, p.row, p.item), (2, tree.row, 0));
    let t = *s.world.get::<Transform>(e).unwrap();
    assert!((t.translation.x - tree.position[0]).abs() < 1e-4);
    assert!((t.scale.x - tree.scale).abs() < 1e-6);
    // Carried 60 ticks toward a clearing 25 m away, then planted.
    for _ in 0..60 {
        s.world.get_mut::<Transform>(e).unwrap().translation.x += 25.0 / 60.0;
        s.run(1);
    }
    let row = (a.put)(&mut s.world, piece).unwrap();
    assert_eq!(row, tree.row, "the row keeps its id");
    assert!(s.world.get_entity(e).is_err(), "the entity is gone");
    let moved = (a.row)(&s.world, 2, row).unwrap();
    assert!(
        (moved.position[0] - (tree.position[0] + 25.0)).abs() < 2e-3,
        "{moved:?}"
    );
    assert!(moved.position[1].abs() < 1e-3, "on the ground");
    assert_eq!((a.count)(&s.world, 2, ScatterFilter::default()).unwrap(), all);
    let at_old = |s: &Sim| {
        (access(s).near)(&s.world, 2, tree.position, 0.01, 64, 0)
            .iter()
            .any(|v| v.row == tree.row)
    };
    let at_new = |s: &Sim| {
        (access(s).near)(&s.world, 2, moved.position, 0.01, 64, 0)
            .iter()
            .any(|v| v.row == tree.row)
    };
    assert!(!at_old(&s) && at_new(&s));

    // A save written as scene text and loaded again: the first place empty, the second holds
    // the tree, the same hash.
    s.run(1);
    let hash = s.state_hash();
    let saved = s.snapshot().to_text();
    let st = s.snapshot().entities.into_iter().find(|e| e.id == 2).unwrap();
    let cells = st.components["ScatterState"]["cells"].as_array().unwrap().len();
    assert_eq!(cells, 2, "two changed cells: {st:?}");
    let mut b = Sim::with_modules(&saved, None, 1, modules(), std::env::temp_dir()).unwrap();
    assert!(!at_old(&b) && at_new(&b), "after a load");
    assert_eq!(b.snapshot().to_text(), saved);
    // A snapshot restore keeps it too, and both worlds go on alike.
    let snap = s.save_state();
    let mut c = sim(&text);
    c.restore(&snap).unwrap();
    assert_eq!(c.state_hash(), hash);
    assert!(!at_old(&c) && at_new(&c));
    s.run(30);
    c.run(30);
    assert_eq!(s.state_hash(), c.state_hash());
    assert_eq!(hash, FOREST_HASH, "pinned");
}

#[test]
fn a_stage_pass_moves_every_row_once_per_period_on_one_and_four_threads() {
    let run = |threads: usize| {
        let rules = json!([{"item": 0, "from": 0, "to": 1, "after": 1}, {"item": -1, "from": 1, "to": 2, "after": 2}]);
        let mut s = sim(&scene(64.0, 8.0, Some(state_of(rules, 30))));
        s.world.insert_resource(engine_jobs::Jobs::with_threads(threads));
        s.run(1);
        let a = access(&s);
        let trees = (a.count)(
            &s.world,
            2,
            ScatterFilter {
                item: Some(0),
                ..ScatterFilter::default()
            },
        )
        .unwrap();
        assert!(trees > 2000, "{trees}");
        // Ticks 0 to 29: one period, each cell visited once (the slice follows the game tick).
        s.run(29);
        let c = copies::counts(&s.world, 2, &ScatterFilter::default()).unwrap();
        assert_eq!(
            c.stages.get(&1).copied(),
            Some(trees),
            "one period: every tree at stage 1 {c:?}"
        );
        assert_eq!(c.pass_moves, trees);
        assert_eq!(
            drawn(&s, "primitive:capsule"),
            trees as usize,
            "seedlings drawn with their model"
        );
        assert_eq!(drawn(&s, "primitive:cone"), 0);
        // Seedlings have no collider; the spheres never had one.
        assert_eq!(info(&s.world, 2).unwrap().colliders, 0);
        s.run(30);
        let c = copies::counts(&s.world, 2, &ScatterFilter::default()).unwrap();
        assert_eq!(c.stages.get(&1).copied(), Some(trees), "aged once, not yet moved");
        s.run(30);
        let c = copies::counts(&s.world, 2, &ScatterFilter::default()).unwrap();
        assert_eq!(
            c.stages.get(&2).copied(),
            Some(trees),
            "three periods: stumps {c:?}"
        );
        assert_eq!(
            info(&s.world, 2).unwrap().colliders,
            trees as usize,
            "stumps collide"
        );
        s.state_hash()
    };
    let one = run(1);
    assert_eq!(one, run(4));
}

#[test]
fn changed_cells_save_in_groups_and_old_one_cell_parts_load() {
    let mut s = sim(&scene(64.0, 8.0, Some(state_of(json!([]), 0))));
    s.run(1);
    let a = access(&s);
    for i in 0..10 {
        let at = [-28.0 + 8.0 * (i % 8) as f32, 0.0, -28.0 + 8.0 * (i / 8) as f32];
        (a.plant)(
            &mut s.world,
            2,
            ScatterPlant {
                item: 1,
                stage: 0,
                at,
                turn_degrees: 30.0,
                scale: 1.5,
            },
        )
        .unwrap();
    }
    let whole = s.snapshot();
    let st = whole.entities.iter().find(|e| e.id == 2).unwrap();
    assert_eq!(st.components["ScatterState"]["next_id"], state::ADDED_BASE + 10);
    let mut cut: Scene = whole.clone();
    let mut parts = Vec::new();
    (state::PARTS.split)(&mut cut, &mut parts);
    // The ten cells are two rows of an 8 by 8 grid: all in the first group of 32.
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].key, "2_g0");
    assert_eq!(parts[0].bytes.iter().filter(|b| **b == b'\n').count(), 10);
    let migrate = engine_core::parts::PartMigrate {
        current: 1,
        run: &|_, _| Ok(()),
    };
    // What an older save holds: one part per cell.
    let old: Vec<_> = std::str::from_utf8(&parts[0].bytes)
        .unwrap()
        .lines()
        .map(|line| {
            let (cell, rows) = line.split_once(' ').unwrap();
            engine_core::parts::Part {
                key: format!("2_{cell}"),
                version: 1,
                bytes: rows.as_bytes().to_vec(),
            }
        })
        .collect();
    let mut again = cut.clone();
    // A second split of a scene whose rows are already out gives nothing.
    let mut none = Vec::new();
    (state::PARTS.split)(&mut again, &mut none);
    assert!(none.is_empty());
    (state::PARTS.join)(&mut again, old, &migrate).unwrap();
    assert_eq!(again.to_text(), whole.to_text());
    (state::PARTS.join)(&mut cut, parts, &migrate).unwrap();
    assert_eq!(cut.to_text(), whole.to_text());
    let stray = engine_core::parts::Part {
        key: "2_9999".into(),
        version: 1,
        bytes: b"AQAAAA".to_vec(),
    };
    assert!((state::PARTS.join)(&mut cut, vec![stray], &migrate).is_err());
}

#[test]
fn a_scatter_without_the_state_is_built_as_before_and_refuses_edits() {
    let mut plain = sim(&scene(64.0, 8.0, None));
    let mut with = sim(&scene(64.0, 8.0, Some(state_of(json!([]), 0))));
    plain.run(2);
    with.run(2);
    let (p, w) = (info(&plain.world, 2).unwrap(), info(&with.world, 2).unwrap());
    assert_eq!(p.hash, w.hash, "an untouched state draws the same copies");
    assert_eq!(p.colliders, w.colliders);
    let a = access(&plain);
    let err = (a.take)(&mut plain.world, None, 2, 5).unwrap_err();
    assert!(err.contains("no ScatterState"), "{err}");
    assert!((a.row)(&plain.world, 2, 5).is_none());
    assert!((a.ray)(&plain.world, 0, [0.0, 10.0, 0.0], [0.0, -1.0, 0.0], 30.0).is_none());
    // An untouched state stores nothing.
    let snap = with.snapshot();
    let st = &snap.entities.iter().find(|e| e.id == 2).unwrap().components["ScatterState"];
    assert_eq!(st["cells"], json!([]));
    assert_eq!(st["next_id"], 0);
    // A stage table naming a missing item is refused when the scatter is built.
    let bad = json!({"stages": [{"item": 7, "stage": 1, "asset": "", "scale": 1.0, "height_m": 0.0, "collider": true, "prefab": ""}],
        "rules": [], "period": 0, "cells": [], "next_id": 0});
    let err = Sim::with_modules(
        &scene(16.0, 8.0, Some(bad)),
        None,
        1,
        modules(),
        std::env::temp_dir(),
    )
    .err()
    .unwrap();
    assert!(format!("{err:?}").contains("names item 7"), "{err:?}");
}

#[test]
fn set_stage_by_filter_and_numbers_follow_a_row() {
    let mut s = sim(&scene(64.0, 8.0, Some(state_of(json!([]), 0))));
    s.run(1);
    let a = access(&s);
    let f = ScatterFilter {
        item: Some(0),
        near: Some([0.0, 0.0, 6.0]),
        ..ScatterFilter::default()
    };
    let n = (a.count)(&s.world, 2, f).unwrap();
    assert!(n > 50, "{n}");
    assert_eq!(
        (a.set_stage)(&mut s.world, 2, f, 2, 10).unwrap(),
        10,
        "at most the limit"
    );
    assert_eq!((a.set_stage)(&mut s.world, 2, f, 2, u64::MAX).unwrap(), n - 10);
    let f2 = ScatterFilter {
        stage: Some(2),
        ..ScatterFilter::default()
    };
    assert_eq!((a.count)(&s.world, 2, f2).unwrap(), n);
    assert_eq!(
        drawn(&s, "primitive:cylinder"),
        n as usize,
        "stumps drawn as stumps"
    );
    let row = (a.near)(&s.world, 2, [0.0, 0.0, 0.0], 6.0, 1, 0)[0];
    (a.set_data)(&mut s.world, 2, row.row, [7, -3]).unwrap();
    assert_eq!((a.row)(&s.world, 2, row.row).unwrap().data, [7, -3]);
    let piece = (a.take)(&mut s.world, None, 2, row.row).unwrap();
    let e = entity(&mut s, piece);
    let p = *s.world.get::<ScatterPiece>(e).unwrap();
    assert_eq!((p.a, p.b, p.stage), (7, -3, row.stage));
    (a.put)(&mut s.world, piece).unwrap();
    assert_eq!(
        (a.row)(&s.world, 2, row.row).unwrap().data,
        [7, -3],
        "numbers travel with the copy"
    );
    let outside = (a.plant)(
        &mut s.world,
        2,
        ScatterPlant {
            item: 0,
            stage: 1,
            at: [500.0, 0.0, 0.0],
            turn_degrees: 0.0,
            scale: 1.0,
        },
    );
    assert!(outside.unwrap_err().contains("outside"));
}

/// Rows close together and across cell edges, some on top of each other.
fn bed() -> Vec<ScatterPlant> {
    (0..120u32)
        .map(|i| ScatterPlant {
            item: 0,
            stage: 1 + i % 2,
            at: [(i % 12) as f32 * 0.9 - 5.0, 0.0, (i / 12) as f32 * 1.7 - 8.0],
            turn_degrees: (i * 31 % 360) as f32,
            scale: 1.0,
        })
        .collect()
}

#[test]
fn planting_many_at_once_ends_as_planting_one_by_one() {
    let text = scene(48.0, 8.0, Some(state_of(json!([]), 0)));
    let (mut one, mut many) = (sim(&text), sim(&text));
    one.run(1);
    many.run(1);
    let (a, b) = (access(&one), access(&many));
    let rows = bed();
    let singles: Vec<u64> = rows
        .iter()
        .map(|p| (a.plant)(&mut one.world, 2, *p).unwrap())
        .collect();
    let batch = (b.plant_many)(&mut many.world, 2, &rows, 0.0).unwrap();
    assert_eq!(batch, singles.into_iter().map(Some).collect::<Vec<_>>());
    one.run(2);
    many.run(2);
    assert_eq!(one.state_hash(), many.state_hash());
    let shown = |s: &Sim| {
        (
            drawn(s, "primitive:capsule"),
            drawn(s, "primitive:cylinder"),
            drawn(s, "primitive:cone"),
        )
    };
    assert_eq!(shown(&one), shown(&many));
    // What was appended is what a rebuild from the save draws and collides with.
    let before = (shown(&many), many.state_hash());
    let save = many.save_state();
    many.restore(&save).unwrap();
    many.run(0);
    assert_eq!((shown(&many), many.state_hash()), before);

    // A bad row anywhere plants nothing.
    let mut bad = bed();
    bad[60].item = 9;
    let count = (b.count)(&many.world, 2, ScatterFilter::default()).unwrap();
    assert!((b.plant_many)(&mut many.world, 2, &bad, 0.0).is_err());
    assert_eq!(
        (b.count)(&many.world, 2, ScatterFilter::default()).unwrap(),
        count
    );
}

/// `near` and `occupied` look up grid squares; the answer is the one a look at every row gives.
#[test]
fn a_small_search_finds_what_a_look_at_every_row_finds() {
    let mut s = sim(&scene(48.0, 8.0, Some(state_of(json!([]), 0))));
    s.run(1);
    let a = access(&s);
    (a.plant_many)(&mut s.world, 2, &bed(), 0.0).unwrap();
    let e = (a.near)(&s.world, 2, [3.0, 0.0, 3.0], 3.0, 1, 0)[0].row;
    (a.take)(&mut s.world, None, 2, e).unwrap();
    // Every row there is: a radius that covers the area looks at each one.
    let all: Vec<ScatterRowView> = (0..)
        .step_by(64)
        .map(|skip| (a.near)(&s.world, 2, [0.0; 3], 500.0, 64, skip))
        .take_while(|page| !page.is_empty())
        .flatten()
        .collect();
    let count = (a.count)(&s.world, 2, ScatterFilter::default()).unwrap();
    assert_eq!(all.len() as u64, count);
    let mut points = Vec::new();
    for i in 0..900u32 {
        let h = |k: u32| (i.wrapping_mul(k) % 1009) as f32 / 1009.0;
        points.push([h(389) * 56.0 - 28.0, 0.0, h(631) * 56.0 - 28.0]);
    }
    for r in [0.0f32, 0.35, 0.8, 3.0, 11.0] {
        let taken = (a.occupied)(&s.world, 2, &points, r);
        for (p, taken) in points.iter().zip(taken) {
            let want: Vec<u64> = all
                .iter()
                .filter(|v| {
                    let dx = f64::from(v.position[0]) - f64::from(p[0]);
                    let dz = f64::from(v.position[2]) - f64::from(p[2]);
                    dx * dx + dz * dz <= f64::from(r) * f64::from(r)
                })
                .map(|v| v.row)
                .collect();
            let found = (a.near)(&s.world, 2, *p, r, 64, 0);
            assert_eq!(found.len(), want.len().min(64), "{p:?} within {r}");
            assert!(found.iter().all(|v| want.contains(&v.row)));
            assert_eq!(taken, !want.is_empty(), "{p:?} within {r}");
        }
    }
}

#[test]
fn spacing_counts_rows_planted_earlier_in_the_same_call() {
    let mut s = sim(&scene(48.0, 8.0, Some(state_of(json!([]), 0))));
    s.run(1);
    let a = access(&s);
    let rows = bed();
    let free = |p: &[f32; 3], s: &Sim| !(a.occupied)(&s.world, 2, &[*p], 0.5)[0];
    let before: Vec<bool> = rows.iter().map(|p| free(&p.at, &s)).collect();
    let got = (a.plant_many)(&mut s.world, 2, &rows, 0.5).unwrap();
    assert!(got.iter().zip(&before).all(|(g, free)| g.is_none() || *free));
    // Each spot once more, twice in one call: the second copy of a spot is refused.
    let spot = ScatterPlant {
        at: [21.0, 0.0, 21.0],
        ..rows[0]
    };
    let clear = (a.near)(&s.world, 2, spot.at, 0.3, 64, 0);
    for v in clear {
        (a.take)(&mut s.world, None, 2, v.row).unwrap();
    }
    let twice = (a.plant_many)(&mut s.world, 2, &[spot, spot], 0.3).unwrap();
    assert!(twice[0].is_some() && twice[1].is_none(), "{twice:?}");
}

/// Computed and planted rows with colliders, one listed twice and one that was never there.
#[test]
fn taking_many_at_once_ends_as_taking_one_by_one() {
    let text = scene(48.0, 8.0, Some(state_of(json!([]), 0)));
    let build = || {
        let mut s = sim(&text);
        s.run(1);
        let a = access(&s);
        (a.plant_many)(&mut s.world, 2, &bed(), 0.0).unwrap();
        s.run(1);
        s
    };
    let (mut one, mut many) = (build(), build());
    let a = access(&one);
    let mut rows: Vec<u64> = (a.near)(&one.world, 2, [0.0; 3], 6.0, 64, 0)
        .iter()
        .step_by(2)
        .map(|v| v.row)
        .collect();
    rows.insert(3, rows[0]);
    rows.insert(5, 999_999_999_999);
    assert!(rows.iter().any(|r| *r >= 1 << 32) && rows.iter().any(|r| *r < 1 << 32));
    let singles: Vec<_> = rows
        .iter()
        .map(|r| (a.take)(&mut one.world, None, 2, *r))
        .collect();
    let batch = (a.take_many)(&mut many.world, None, 2, &rows).unwrap();
    assert_eq!(batch, singles);
    assert!(batch[3].is_err() && batch[5].is_err() && batch[4].is_ok());
    one.run(3);
    many.run(3);
    assert_eq!(one.state_hash(), many.state_hash());
    for asset in ["primitive:capsule", "primitive:cylinder", "primitive:cone"] {
        assert_eq!(drawn(&one, asset), drawn(&many, asset), "{asset}");
    }
    assert!((a.take_many)(&mut many.world, None, 77, &rows).is_err());
}

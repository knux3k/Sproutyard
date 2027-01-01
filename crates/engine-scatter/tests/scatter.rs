//! Scatter (decisions 0431 and 0432, package WLD-4): copies stand on the ground and follow
//! sculpting cell by cell, large items get colliders that bodies rest on and that a snapshot
//! carries, and drawing thins with distance and sways grass only while there is wind.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::ground::{GroundEdit, GroundEditMode};
use engine_core::scene::SceneId;
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks, Hidden, Transform};
use engine_scatter::{KEY_BIT, Scatter, info};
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

fn terrain() -> Value {
    json!({
        "Terrain": {
            "heights": "",
            "noise": {"kind": 1, "seed": 4, "wavelength_m": 40.0, "amplitude_m": 4.0, "octaves": 3},
            "columns": 64, "rows": 64, "cell_mm": 1000, "step_mm": 5,
            "layers": [{"texture": "", "color": {"r": 0.3, "g": 0.5, "b": 0.2, "a": 1.0}, "roughness": 0.9, "tiling_m": 4.0, "numbers": []}],
            "splat": "",
            "edits": []
        },
        "Transform": at([-32.0, 0.0, -32.0])
    })
}

fn item(asset: &str, sway: f32, collider: f32) -> Value {
    json!({"asset": asset, "weight": 1.0, "height_m": 0.5, "sway": sway, "collider_radius": collider,
        "color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0}})
}

fn scatter(items: Value, density: f32, seed: u32) -> Value {
    json!({
        "Scatter": {
            "items": items, "surface": "Ground", "size_x": 56.0, "size_z": 56.0,
            "density": density, "spacing": 0.1, "min_height": -100.0, "max_height": 100.0,
            "max_slope_degrees": 60.0, "mask_m": 0.0, "mask_cut": 0.0, "turn_degrees": 360.0,
            "scale_min": 0.8, "scale_max": 1.2, "seed": seed, "reach": 20.0, "cell_m": 8.0,
            "far_m": 0.0, "thin_m": 0.0
        },
        "Transform": at([0.0, 0.0, 0.0])
    })
}

fn scene(extra: &[Value], wind: Option<f32>) -> String {
    let mut entities = vec![json!({"id": 1, "name": "ground", "components": terrain()})];
    entities.push(json!({"id": 2, "name": "grass",
        "components": scatter(json!([item("mesh:scatter/grass", 0.5, 0.0)]), 3.0, 5)}));
    entities.push(json!({"id": 3, "name": "rocks",
        "components": scatter(json!([item("primitive:sphere", 0.0, 0.4)]), 0.02, 6)}));
    entities.extend_from_slice(extra);
    let mut resources = json!({
        "FixedStep": {"dt": 1.0 / 60.0},
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}}
    });
    if let Some(s) = wind {
        resources["Wind"] =
            json!({"direction": {"x": 1.0, "y": 0.0, "z": 0.0}, "strength": s, "gustiness": 0.4});
    }
    json!({"format": "marionette.scene", "version": 1, "resources": resources, "entities": entities})
        .to_string()
}

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, None, 1, modules(), std::env::temp_dir()).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, i)| i.0 == id).unwrap().0
}

fn draws(sim: &Sim, eye: Option<[f32; 3]>) -> Vec<BulkDraw> {
    let hooks = sim.world.resource::<BulkDrawHooks>().clone();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye,
        forward: None,
    };
    let mut out = Vec::new();
    for h in &hooks.0 {
        h(&sim.world, &ctx, &mut out);
    }
    out.retain(|d| !d.asset.starts_with("mesh:terrain"));
    out
}

fn copies(d: &[BulkDraw], asset: &str) -> usize {
    d.iter()
        .filter(|d| d.asset == asset)
        .map(|d| d.transforms.len())
        .sum()
}

#[test]
fn copies_stand_on_the_ground_and_follow_sculpting_cell_by_cell() {
    let mut s = sim(&scene(&[], None));
    let g = entity(&mut s, 1);
    let i = info(&s.world, 2).unwrap();
    // 56 x 56 m at 3 per square metre, all on the terrain (slopes stay under 60 degrees).
    assert_eq!(i.candidates, 96 * 96, "{i:?}");
    assert_eq!(i.copies + i.dropped.slope, i.candidates);
    assert_eq!(i.cells, [7, 7]);
    let d = draws(&s, None);
    assert_eq!(copies(&d, "mesh:scatter/grass") as u64, i.copies);
    for t in d.iter().flat_map(|d| d.transforms.iter()).step_by(37) {
        let (h, _) = engine_terrain::height_at(&s.world, g, f64::from(t[9]), f64::from(t[11])).unwrap();
        assert!(
            (h - f64::from(t[10])).abs() < 1e-4,
            "copy at {} over ground {h}",
            t[10]
        );
    }
    let before = i.counts.clone();
    let near = |d: &[BulkDraw]| -> Vec<[f32; 3]> {
        d.iter()
            .filter(|d| d.asset == "mesh:scatter/grass")
            .flat_map(|d| d.transforms.iter())
            .filter(|t| (t[9] - 10.0).abs() < 1.5 && (t[11] - 10.0).abs() < 1.5)
            .map(|t| [t[9], t[10], t[11]])
            .collect()
    };
    let low = near(&d);
    let far_before: Vec<[f32; 12]> = d
        .iter()
        .flat_map(|d| d.transforms.iter())
        .filter(|t| t[9] < -15.0 && t[11] < -15.0)
        .copied()
        .collect();
    let stroke = GroundEdit {
        mode: GroundEditMode::Raise,
        x: 10.0,
        z: 10.0,
        radius: 4.0,
        amount: 400,
        layer: 0,
        height: 0,
    };
    engine_terrain::edit(&mut s.world, g, &stroke).unwrap();
    s.run(1);
    let d = draws(&s, None);
    let high = near(&d);
    assert_eq!(low.len(), high.len());
    assert!(
        low.iter()
            .zip(&high)
            .all(|(a, b)| a[0] == b[0] && b[1] > a[1] + 1.0),
        "copies under the stroke rose with the ground"
    );
    let far_after: Vec<[f32; 12]> = d
        .iter()
        .flat_map(|d| d.transforms.iter())
        .filter(|t| t[9] < -15.0 && t[11] < -15.0)
        .copied()
        .collect();
    assert_eq!(far_before, far_after, "cells away from the stroke are untouched");
    assert_eq!(info(&s.world, 2).unwrap().counts.len(), before.len());
}

/// The patch is smaller than one grid step, so it holds no cells at all.
#[test]
fn ground_that_changes_under_a_tiny_scatter_is_fine() {
    let mut tiny = scatter(json!([item("primitive:sphere", 0.0, 0.0)]), 0.05, 7);
    tiny["Scatter"]["size_x"] = json!(4.0);
    tiny["Scatter"]["size_z"] = json!(4.0);
    let mut s = sim(&scene(
        &[json!({"id": 4, "name": "tiny", "components": tiny})],
        None,
    ));
    assert_eq!(info(&s.world, 4).unwrap().copies, 0);
    let g = entity(&mut s, 1);
    let stroke = GroundEdit {
        mode: GroundEditMode::Raise,
        x: 0.0,
        z: 0.0,
        radius: 4.0,
        amount: 400,
        layer: 0,
        height: 0,
    };
    engine_terrain::edit(&mut s.world, g, &stroke).unwrap();
    s.run(2);
    assert_eq!(info(&s.world, 4).unwrap().copies, 0);
}

#[test]
fn the_same_scene_gives_the_same_placement_and_a_snapshot_keeps_the_colliders() {
    let rock_keys = |s: &Sim| -> Vec<u64> {
        engine_physics::body_keys(&s.world)
            .into_iter()
            .filter(|k| k & KEY_BIT != 0)
            .collect()
    };
    // Find a rock, then drop a ball onto it.
    let probe = sim(&scene(&[], None));
    let p = engine_physics::body_state(&probe.world, rock_keys(&probe)[0])
        .unwrap()
        .position;
    let text = scene(
        &[json!({"id": 9, "components": {
            "RigidBody": {"kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 2.0, "gravity_scale": 1.0, "lock_rotations": false},
            "Collider": {"shape": {"Ball": {"radius": 0.2}}, "friction": 1.0, "restitution": 0.0, "density": 1.0, "sensor": false},
            "Transform": at([p[0], p[1] + 3.0, p[2]])
        }})],
        None,
    );
    let mut a = sim(&text);
    let mut b = sim(&text);
    assert_eq!(info(&a.world, 2).unwrap().hash, info(&b.world, 2).unwrap().hash);
    let rocks = info(&a.world, 3).unwrap();
    assert!(
        rocks.copies > 20 && rocks.colliders as u64 == rocks.copies,
        "{rocks:?}"
    );
    assert_eq!(rock_keys(&a).len(), rocks.colliders);
    a.run(30);
    let snap = a.save_state();
    let mut c = sim(&text);
    c.restore(&snap).unwrap();
    a.run(150);
    b.run(180);
    c.run(150);
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.state_hash(), c.state_hash());
    let ball = entity(&mut a, 9);
    let y = a.world.get::<Transform>(ball).unwrap().translation.y;
    // The cylinder's top is above its centre `p`: the ball rests on it, not on the ground.
    assert!(y > p[1] + 0.2, "the ball rests on the rock ({y} over {})", p[1]);
}

#[test]
fn turning_a_scatter_off_or_hiding_it_removes_what_it_made() {
    let mut s = sim(&scene(&[], None));
    let rocks = entity(&mut s, 3);
    let before = info(&s.world, 3).unwrap().colliders;
    assert!(before > 0);
    s.world.entity_mut(rocks).insert(Hidden);
    assert_eq!(copies(&draws(&s, None), "primitive:sphere"), 0);
    s.world.entity_mut(rocks).remove::<Hidden>();
    s.world.entity_mut(rocks).remove::<Scatter>();
    s.run(1);
    assert!(info(&s.world, 3).is_none());
    let left = engine_physics::body_keys(&s.world)
        .into_iter()
        .filter(|k| k & KEY_BIT != 0)
        .count();
    assert_eq!(left, 0, "colliders go with the scatter");
}

#[test]
fn distance_thins_and_wind_sways_only_the_grass() {
    let mut still = sim(&scene(&[], None));
    let calm = sim(&scene(&[], Some(0.0)));
    let windy = sim(&scene(&[], Some(6.0)));
    let all = draws(&still, None);
    // No wind and still air draw the same list: no shader, no values.
    assert_eq!(all, draws(&calm, None));
    assert!(all.iter().all(|d| d.shader.is_none() && d.values.is_empty()));
    let blown = draws(&windy, None);
    for d in &blown {
        if d.asset == "mesh:scatter/grass" {
            assert_eq!(d.shader.as_ref().unwrap().shader, engine_scatter::grass::SHADER);
            assert_eq!(d.values.len(), d.transforms.len());
            let v = d.values[0];
            assert_eq!(
                [v[0], v[1], v[2]],
                [d.transforms[0][9], d.transforms[0][10], d.transforms[0][11]]
            );
        } else {
            assert!(d.shader.is_none(), "rocks do not sway");
        }
    }
    assert_eq!(
        blown.iter().map(|d| &d.transforms).collect::<Vec<_>>(),
        all.iter().map(|d| &d.transforms).collect::<Vec<_>>()
    );
    // Thinning: from 20 m a falling share, none past 60 m.
    let g = entity(&mut still, 2);
    {
        let mut sc = still.world.get_mut::<Scatter>(g).unwrap();
        sc.thin_m = 20.0;
        sc.far_m = 60.0;
    }
    still.run(1);
    let n_all = copies(&all, "mesh:scatter/grass");
    let near = copies(&draws(&still, Some([0.0, 2.0, 0.0])), "mesh:scatter/grass");
    let edge = copies(&draws(&still, Some([60.0, 2.0, 0.0])), "mesh:scatter/grass");
    let gone = copies(&draws(&still, Some([200.0, 2.0, 0.0])), "mesh:scatter/grass");
    assert!(
        near <= n_all && edge > 0 && edge < near,
        "{edge} of {near} of {n_all}"
    );
    assert_eq!(gone, 0);
}

#[test]
fn cells_behind_the_one_camera_are_skipped_whole() {
    let camera = json!({"id": 8, "components": {
        "Camera": {"projection": {"Perspective": {"fov_y_degrees": 50.0, "near": 0.1, "far": 500.0}},
            "clear_color": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0}},
        "Transform": at([0.0, 3.0, 0.0])
    }});
    let s = sim(&scene(std::slice::from_ref(&camera), None));
    let n = |eye: [f32; 3], forward: Option<[f32; 3]>| {
        let hooks = s.world.resource::<BulkDrawHooks>().clone();
        let ctx = BulkDrawContext {
            alpha: 1.0,
            eye: Some(eye),
            forward,
        };
        let mut out = Vec::new();
        for h in &hooks.0 {
            h(&s.world, &ctx, &mut out);
        }
        copies(&out, "mesh:scatter/grass")
    };
    let all = n([0.0, 3.0, 0.0], None);
    let ahead = n([0.0, 3.0, 0.0], Some([0.0, 0.0, -1.0]));
    // Looking along -Z from the middle: the 70 degree cone keeps about two fifths.
    assert!(ahead > all / 4 && ahead < all * 3 / 4, "{ahead} of {all}");
    // Every copy in front of the eye is still drawn: the cells it drops lie behind.
    let behind_dropped = n([0.0, 3.0, 40.0], Some([0.0, 0.0, -1.0]));
    assert_eq!(
        behind_dropped, all,
        "from outside the area looking in, nothing is cut"
    );
    // Two cameras: no cone (the hook knows only the first).
    let mut two = camera;
    two["id"] = json!(10);
    let s2 = sim(&scene(
        &[
            two,
            json!({"id": 11, "components": {
                "Camera": {"projection": {"Perspective": {"fov_y_degrees": 50.0, "near": 0.1, "far": 500.0}},
                    "clear_color": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0}},
                "Transform": at([0.0, 3.0, 0.0])
            }}),
        ],
        None,
    ));
    let hooks = s2.world.resource::<BulkDrawHooks>().clone();
    let mut out = Vec::new();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: Some([0.0, 3.0, 0.0]),
        forward: Some([0.0, 0.0, -1.0]),
    };
    for h in &hooks.0 {
        h(&s2.world, &ctx, &mut out);
    }
    assert_eq!(copies(&out, "mesh:scatter/grass"), all);
}

/// 49 cells of grass come as a few draws, so a swaying item is not a GPU draw call per cell.
#[test]
fn a_model_is_drawn_from_all_its_cells_at_once() {
    let mut s = sim(&scene(&[], Some(6.0)));
    s.run(1);
    let i = info(&s.world, 2).unwrap();
    let d = draws(&s, None);
    let grass: Vec<&BulkDraw> = d.iter().filter(|d| d.asset == "mesh:scatter/grass").collect();
    assert_eq!(copies(&d, "mesh:scatter/grass") as u64, i.copies);
    // No draw above the limit, and no more of them than the limit asks for, plus one.
    assert!(grass.iter().all(|d| d.transforms.len() <= 2048));
    assert!(
        grass.len() <= i.copies.div_ceil(2048) as usize + 1,
        "{}",
        grass.len()
    );
    assert!(grass.iter().all(|d| d.values.len() == d.transforms.len()));
    // Each copy still carries its own base point.
    for d in grass {
        assert!(
            d.transforms
                .iter()
                .zip(&d.values)
                .all(|(t, v)| t[9..12] == v[0..3])
        );
    }
}

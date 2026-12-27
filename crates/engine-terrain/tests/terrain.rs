//! Terrain (decisions 0428 to 0430, package WLD-3): bodies rest on the surface, sculpting
//! gives the same bytes every time, edits are scene state that a snapshot carries, the ground
//! seam reads whole millimetres, and drawing picks a detail level per chunk.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode, GroundRead, GroundRect, NO_GROUND};
use engine_core::scene::SceneId;
use engine_core::spatial::{BulkDrawContext, BulkDrawHooks, Transform};
use engine_terrain::{Terrain, edit, height_at, info};
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
    ])
}

fn at(t: [f32; 3]) -> Value {
    json!({
        "translation": {"x": t[0], "y": t[1], "z": t[2]},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
    })
}

fn terrain(columns: u32, rows: u32, cell_mm: u32, amplitude: f32, origin: [f32; 3]) -> Value {
    json!({
        "Terrain": {
            "heights": "",
            "noise": {"kind": 1, "seed": 7, "wavelength_m": 40.0, "amplitude_m": amplitude, "octaves": 4},
            "columns": columns, "rows": rows, "cell_mm": cell_mm, "step_mm": 5,
            "layers": [
                {"texture": "", "color": {"r": 0.3, "g": 0.5, "b": 0.2, "a": 1.0}, "roughness": 0.9, "tiling_m": 4.0, "numbers": [12, -3]},
                {"texture": "", "color": {"r": 0.5, "g": 0.4, "b": 0.3, "a": 1.0}, "roughness": 0.8, "tiling_m": 2.0, "numbers": []}
            ],
            "splat": "",
            "edits": []
        },
        "Transform": at(origin)
    })
}

fn ball(id: u64, p: [f32; 3]) -> Value {
    json!({"id": id, "components": {
        "RigidBody": {"kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 2.0, "gravity_scale": 1.0, "lock_rotations": false},
        "Collider": {"shape": {"Ball": {"radius": 0.25}}, "friction": 1.0, "restitution": 0.0, "density": 1.0, "sensor": false},
        "Transform": at(p)
    }})
}

fn scene(ground: Value, balls: &[[f32; 3]]) -> String {
    let mut entities = vec![json!({"id": 1, "name": "ground", "components": ground})];
    for (i, b) in balls.iter().enumerate() {
        entities.push(ball(2 + i as u64, *b));
    }
    json!({
        "format": "marionette.scene",
        "version": 1,
        "resources": {
            "FixedStep": {"dt": 1.0 / 60.0},
            "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}}
        },
        "entities": entities
    })
    .to_string()
}

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, None, 1, modules(), std::env::temp_dir()).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, i)| i.0 == id).unwrap().0
}

fn stroke(mode: GroundEditMode, x: f64, z: f64, radius: f64, amount: i64) -> GroundEdit {
    GroundEdit {
        mode,
        x,
        z,
        radius,
        amount,
        layer: 1,
        height: 0,
    }
}

#[test]
fn bodies_rest_on_the_surface_within_a_centimetre() {
    let spots = [
        [5.3, 9.0, 7.1],
        [31.7, 9.0, 12.2],
        [60.2, 9.0, 61.9],
        [90.4, 9.0, 33.3],
        [100.0, 9.0, 100.0],
    ];
    let mut s = sim(&scene(terrain(128, 128, 1000, 6.0, [-10.0, 1.0, -10.0]), &spots));
    s.run(300);
    let ground = entity(&mut s, 1);
    for (i, p) in spots.iter().enumerate() {
        let e = entity(&mut s, 2 + i as u64);
        let t = *s.world.get::<Transform>(e).unwrap();
        let (h, n) = height_at(
            &s.world,
            ground,
            f64::from(t.translation.x),
            f64::from(t.translation.z),
        )
        .unwrap();
        // The ball's lowest point along the surface normal sits on the triangle.
        let gap = (f64::from(t.translation.y) - h) * n[1] - 0.25;
        assert!(
            gap.abs() < 0.01,
            "ball {i} from {p:?} rests {gap} m off the ground"
        );
    }
    assert_eq!(info(&s.world, 1).unwrap().bodies, 4);
}

#[test]
fn sculpting_twice_gives_the_same_bytes_and_saves_with_the_scene() {
    let text = scene(terrain(100, 70, 1000, 3.0, [0.0, 0.0, 0.0]), &[[20.0, 6.0, 20.0]]);
    let run = || {
        let mut s = sim(&text);
        s.run(5);
        let g = entity(&mut s, 1);
        let n = edit(
            &mut s.world,
            g,
            &stroke(GroundEditMode::Raise, 20.0, 20.0, 6.0, 400),
        )
        .unwrap();
        assert!(n > 80);
        edit(
            &mut s.world,
            g,
            &stroke(GroundEditMode::Smooth, 22.0, 18.0, 4.0, 60),
        )
        .unwrap();
        edit(
            &mut s.world,
            g,
            &stroke(GroundEditMode::Paint, 64.5, 66.0, 5.0, 200),
        )
        .unwrap();
        let mut f = stroke(GroundEditMode::Flatten, 50.0, 40.0, 8.0, 50);
        f.height = 100;
        edit(&mut s.world, g, &f).unwrap();
        s.run(30);
        s
    };
    let (mut a, mut b) = (run(), run());
    let (ea, eb) = (entity(&mut a, 1), entity(&mut b, 1));
    let edits = a.world.get::<Terrain>(ea).unwrap().edits.clone();
    assert!(edits.len() >= 3, "{edits:?}");
    assert_eq!(edits, b.world.get::<Terrain>(eb).unwrap().edits);
    assert_eq!(a.state_hash(), b.state_hash());
    // The edits are scene text: a world loaded from it has the same ground and goes on alike.
    let saved = a.snapshot().to_text();
    let mut c = sim(&saved);
    assert_eq!(c.content_hash(), a.content_hash());
    let (ga, gc) = (entity(&mut a, 1), entity(&mut c, 1));
    for (x, z) in [(20.0, 20.0), (64.5, 66.0), (50.0, 40.0), (3.0, 3.0)] {
        assert_eq!(height_at(&a.world, ga, x, z), height_at(&c.world, gc, x, z));
    }
    // A restored snapshot goes on exactly like the run it was taken from.
    let snap = a.save_state();
    let mut d = sim(&text);
    d.restore(&snap).unwrap();
    a.run(60);
    d.run(60);
    assert_eq!(a.state_hash(), d.state_hash());
    // One more stroke changes the hash.
    let before = c.content_hash();
    edit(
        &mut c.world,
        gc,
        &stroke(GroundEditMode::Lower, 10.0, 10.0, 3.0, 5),
    )
    .unwrap();
    assert_ne!(before, c.content_hash());
}

#[test]
fn the_ground_seam_reads_millimetres_versions_and_changes() {
    let mut s = sim(&scene(terrain(64, 64, 500, 0.0, [1.0, 2.0, 3.0]), &[]));
    s.run(1);
    let access = *s.world.resource::<GroundAccess>();
    let read = GroundRead {
        x_mm: 0,
        z_mm: 2000,
        cell_mm: 8000,
        columns: 6,
        rows: 2,
    };
    let mut out = vec![0i64; read.len()];
    let on = (access.heights)(&s.world, &read, &mut out);
    // The terrain spans 1 m to 33 m in X and 3 m to 35 m in Z; flat at its own height (2 m).
    assert_eq!(on, 8);
    assert_eq!(out[0], 2000);
    assert_eq!(out[4], NO_GROUND);
    let v0 = (access.version)(&s.world, 10_000, 10_000);
    assert_ne!(v0, 0);
    assert_eq!((access.version)(&s.world, -5_000, 0), 0);
    let mut nums = Vec::new();
    (access.numbers)(&s.world, 10_000, 10_000, 0, &mut nums);
    assert_eq!(nums, vec![12, -3]);
    // An edit through the seam: the version of that chunk moves and the rectangle is listed
    // until the end of the tick.
    let changed = (access.edit)(&mut s.world, &stroke(GroundEditMode::Raise, 10.0, 10.0, 2.0, 100)).unwrap();
    assert!(changed > 0);
    let mut rects: Vec<GroundRect> = Vec::new();
    (access.changed)(&s.world, &mut rects);
    assert_eq!(rects.len(), 1);
    s.run(1);
    assert_ne!((access.version)(&s.world, 10_000, 10_000), v0);
    rects.clear();
    (access.changed)(&s.world, &mut rects);
    assert!(rects.is_empty());
    let mut fine = vec![0i64; 1];
    let centre = GroundRead {
        x_mm: 9750,
        z_mm: 9750,
        cell_mm: 500,
        columns: 1,
        rows: 1,
    };
    (access.heights)(&s.world, &centre, &mut fine);
    assert_eq!(fine[0], 2000 + 500);
    let (h, n) = (access.height_at)(&s.world, 10.0, 10.0).unwrap();
    assert!((h - 2.5).abs() < 1e-9 && n[1] > 0.0 && n[1] <= 1.0);
}

#[test]
fn drawing_picks_a_level_per_chunk_and_skips_hidden_terrain() {
    let mut s = sim(&scene(terrain(512, 128, 1000, 4.0, [0.0, 0.0, 0.0]), &[]));
    s.run(1);
    let hooks = s.world.resource::<BulkDrawHooks>().clone();
    let mut out = Vec::new();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: Some([10.0, 20.0, 10.0]),
        forward: Some([1.0, 0.0, 0.0]),
    };
    for h in &hooks.0 {
        h(&s.world, &ctx, &mut out);
    }
    assert_eq!(out.len(), 16);
    assert!(out[0].asset.ends_with("/0/0"), "{}", out[0].asset);
    // Chunk 7 is 470 m away, past 4 chunk sides: level 2.
    assert!(out[7].asset.ends_with("/2"), "{}", out[7].asset);
    assert!(out[3].asset.ends_with("/1"), "{}", out[3].asset);
    let meshes = s.world.resource::<engine_core::mesh::GameMeshes>();
    for d in &out {
        assert!(meshes.get(d.asset.strip_prefix("mesh:").unwrap()).is_some());
    }
    let g = entity(&mut s, 1);
    s.world.entity_mut(g).insert(engine_core::spatial::Hidden);
    out.clear();
    for h in &hooks.0 {
        h(&s.world, &ctx, &mut out);
    }
    assert!(out.is_empty());
}

#[test]
fn a_scene_without_terrain_has_no_terrain_state() {
    let mut s = sim(&scene(
        json!({"Transform": at([0.0, 0.0, 0.0])}),
        &[[0.0, 1.0, 0.0]],
    ));
    s.run(10);
    assert!(!s.world.contains_resource::<engine_terrain::TerrainWorld>());
    assert!(!s.world.contains_resource::<GroundAccess>());
}

/// Readers (water, paths, plants) read again only what a stroke lists, so the list must hold
/// every point whose height moved, off the vertices too (decision 0983).
#[test]
fn an_edit_lists_every_point_it_moves() {
    let mut s = sim(&scene(terrain(64, 64, 500, 0.0, [1.0, 2.0, 3.0]), &[]));
    s.run(1);
    let access = *s.world.resource::<GroundAccess>();
    let read = GroundRead {
        x_mm: 1000,
        z_mm: 3000,
        cell_mm: 500,
        columns: 64,
        rows: 64,
    };
    let mut before = vec![0i64; read.len()];
    (access.heights)(&s.world, &read, &mut before);
    // Off the vertices, so the ones at the stroke's rim move as well.
    (access.edit)(
        &mut s.world,
        &stroke(GroundEditMode::Raise, 14.7, 17.3, 5.0, 2000),
    )
    .unwrap();
    let mut after = vec![0i64; read.len()];
    (access.heights)(&s.world, &read, &mut after);
    let mut rects: Vec<GroundRect> = Vec::new();
    (access.changed)(&s.world, &mut rects);
    let mut moved = 0;
    for (i, _) in before.iter().zip(&after).enumerate().filter(|(_, (a, b))| a != b) {
        let x = read.x_mm + (i % read.columns) as i64 * read.cell_mm + read.cell_mm / 2;
        let z = read.z_mm + (i / read.columns) as i64 * read.cell_mm + read.cell_mm / 2;
        moved += 1;
        assert!(
            rects
                .iter()
                .any(|r| (r.x_mm..r.x_mm + r.width_mm).contains(&x)
                    && (r.z_mm..r.z_mm + r.depth_mm).contains(&z)),
            "{x}, {z} moved outside {rects:?}"
        );
    }
    assert!(moved > 0);
}

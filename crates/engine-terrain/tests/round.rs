//! Terrain tiles on a round world (package WLD-15, decisions 0605 and 0606): faces meet bit
//! for bit, a hole dug across a face edge is one hole, a read across an edge is refused, a
//! body dropped on the far side rests as on flat tiles, tiles follow world cells over faces,
//! and edited tiles of two faces save as parts.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode, GroundRead, GroundStrip};
use engine_core::round::{Sphere, shared_vertices};
use engine_core::scene::{Scene, SceneId};
use engine_core::spatial::{BulkDrawContext, BulkDrawHooks, Transform};
use engine_terrain::tiles::{self, TerrainTiles};
use serde_json::{Value, json};
use std::sync::Arc;

/// A face of 2 tiles of 64 cells of 1 m (128 m): radius 128 / (pi / 2).
const RADIUS: f64 = 81.487_330_863_050_4;
const SIDE: f64 = 128.0;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_cells::CellsModule),
    ])
}

fn at(t: [f32; 3]) -> Value {
    json!({
        "translation": {"x": t[0], "y": t[1], "z": t[2]},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
    })
}

fn planet(amplitude: f32, follow: bool) -> Value {
    json!({
        "RoundWorld": {"radius_m": RADIUS, "face_cells": 4},
        "GravityWell": {"surface_gravity": 9.81, "radius": RADIUS, "range": 0.0},
        "TerrainTiles": {
            "folder": "",
            "tiles_x": 12, "tiles_z": 2, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
            "noise": {"kind": 1, "seed": 7, "wavelength_m": 30.0, "amplitude_m": amplitude, "octaves": 3},
            "layers": [
                {"texture": "", "color": {"r": 0.3, "g": 0.5, "b": 0.2, "a": 1.0}, "roughness": 0.9, "tiling_m": 4.0, "numbers": []},
                {"texture": "", "color": {"r": 0.5, "g": 0.4, "b": 0.3, "a": 1.0}, "roughness": 0.8, "tiling_m": 2.0, "numbers": []}
            ],
            "follow_cells": follow,
            "loaded": [],
            "edited": []
        },
        "Transform": at([0.0; 3])
    })
}

fn ball(id: u64, p: [f32; 3]) -> Value {
    json!({"id": id, "components": {
        "RigidBody": {"kind": "Dynamic", "linear_damping": 0.5, "angular_damping": 4.0, "gravity_scale": 1.0, "lock_rotations": false},
        "Collider": {"shape": {"Ball": {"radius": 0.25}}, "friction": 1.0, "restitution": 0.0, "density": 1.0, "sensor": false},
        "Transform": at(p)
    }})
}

fn scene(ground: Value, extra: Vec<Value>, cells: bool) -> String {
    let mut entities = vec![json!({"id": 1, "name": "planet", "components": ground})];
    entities.extend(extra);
    let mut resources = json!({
        "FixedStep": {"dt": 1.0 / 60.0},
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": 0.0, "z": 0.0}}
    });
    if cells {
        resources["WorldCells"] =
            json!({"folder": "cells", "cell_m": 32.0, "bands": [100.0], "lead": 2, "per_tick": 50});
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

fn sphere() -> Sphere {
    Sphere::new(RADIUS, SIDE)
}

/// Height in mm above the sphere at strip point `(x_mm, z_mm)`, through the ground seam.
fn seam_mm(s: &Sim, x_mm: i64, z_mm: i64) -> i64 {
    let access = *s.world.resource::<GroundAccess>();
    let read = GroundRead {
        x_mm: x_mm - 1,
        z_mm: z_mm - 1,
        cell_mm: 2,
        columns: 1,
        rows: 1,
    };
    let mut out = [0i64];
    (access.heights)(&s.world, &read, &mut out);
    out[0]
}

/// The height (mm) of face vertex `(i, j)` (1 m cells) in every copy the faces hold.
fn copies_mm(s: &Sim, f: usize, i: i64, j: i64) -> Vec<i64> {
    let (copies, n) = shared_vertices(f, i, j, 128);
    copies[..n]
        .iter()
        .map(|&(g, gi, gj)| {
            // Straight from the tile that holds the copy on its face.
            let (tx, tz) = ((gi / 64).min(1), (gj / 64).min(1));
            let bytes = tiles::tile_bytes(&s.world, 1, (g as i64 * 2 + tx) as u32, tz as u32).unwrap();
            let v = ((gj - tz * 64) * 65 + (gi - tx * 64)) as usize;
            i64::from(u16::from_le_bytes([bytes[12 + 2 * v], bytes[13 + 2 * v]])) * 5
        })
        .collect()
}

#[test]
fn faces_meet_and_a_hole_across_an_edge_is_one_hole() {
    let mut s = sim(&scene(planet(3.0, false), Vec::new(), false));
    s.run(2);
    let info = tiles::info(&s.world, 1).unwrap();
    assert_eq!((info.loaded, info.bodies), (12 * 2, 24));
    // Noise is taken on the sphere: every edge vertex has the same height on every face.
    for f in 0..6 {
        for k in [0, 17, 64, 100, 128] {
            for (i, j) in [(0, k), (128, k), (k, 0), (k, 128)] {
                let c = copies_mm(&s, f, i, j);
                assert!(c.windows(2).all(|w| w[0] == w[1]), "face {f} ({i}, {j}): {c:?}");
            }
        }
    }
    // Dig on face 2 (+Y), 1 m inside its +X edge: face 0 (+X) is dug too.
    let g = entity(&mut s, 1);
    let edge_before = copies_mm(&s, 2, 128, 64)[0];
    let x = 2.0 * SIDE + 127.0;
    let dug = tiles::edit(
        &mut s.world,
        g,
        &GroundEdit {
            mode: GroundEditMode::Lower,
            x,
            z: 64.0,
            radius: 4.0,
            amount: 400,
            layer: 1,
            height: 0,
        },
    )
    .unwrap();
    assert!(dug > 0);
    let edge = copies_mm(&s, 2, 128, 64);
    assert!(edge[0] < edge_before, "the edge went down: {edge:?}");
    assert!(edge.windows(2).all(|w| w[0] == w[1]), "one hole: {edge:?}");
    for k in 58..=70 {
        let c = copies_mm(&s, 2, 128, k);
        assert!(c.windows(2).all(|w| w[0] == w[1]), "row {k}: {c:?}");
    }
    // Both faces' tiles hold the edit: two tiles edited, one on each face.
    let comp = s.world.get::<TerrainTiles>(g).unwrap().clone();
    let faces: Vec<u32> = comp.edited.iter().map(|e| e.x / 2).collect();
    assert!(faces.contains(&2) && faces.contains(&0), "{faces:?}");
    // A read across the edge between two faces of the strip is refused; within one face, read.
    let access = *s.world.resource::<GroundAccess>();
    let mut out = [0i64; 4];
    let across = GroundRead {
        x_mm: 2 * 128_000 - 2000,
        z_mm: 10_000,
        cell_mm: 1000,
        columns: 4,
        rows: 1,
    };
    assert_eq!((access.heights)(&s.world, &across, &mut out), 0);
    assert_eq!(
        engine_terrain::read_refused(&s.world, &across),
        Some(engine_terrain::codes::CROSSES_FACE)
    );
    let within = GroundRead {
        x_mm: 2 * 128_000 + 1000,
        ..across
    };
    assert_eq!((access.heights)(&s.world, &within, &mut out), 4);
    // Tile meshes are built and drawn (24 tiles of one chunk), bent: placed on the sphere.
    s.run(2);
    let hooks = s.world.resource::<BulkDrawHooks>().clone();
    let mut draws = Vec::new();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: Some([0.0, 100.0, 0.0]),
        forward: Some([0.0, -1.0, 0.0]),
    };
    for h in &hooks.0 {
        h(&s.world, &ctx, &mut draws);
    }
    assert_eq!(draws.len(), 24);
    for d in &draws {
        let t = d.transforms[0];
        let r = f64::from(t[9]).hypot(f64::from(t[10])).hypot(f64::from(t[11]));
        assert!((r - RADIUS).abs() < 1e-3, "chunk anchored on the sphere: {r}");
    }
}

#[test]
fn a_body_on_the_far_side_rests_as_on_flat_ground() {
    // Flat ground (no noise) so the drop is the same everywhere; under face 3 (-Y), point
    // gravity pulls up toward the centre.
    let sp = sphere();
    let p = sp.point_at(3, 40.0, 70.0, 3.0).map(|v| v as f32);
    let mut s = sim(&scene(planet(0.0, false), vec![ball(2, p)], false));
    s.run(600);
    let e = entity(&mut s, 2);
    let t = *s.world.get::<Transform>(e).unwrap();
    let q = [
        f64::from(t.translation.x),
        f64::from(t.translation.y),
        f64::from(t.translation.z),
    ];
    assert_eq!(sp.locate(q).0, 3, "still on the far face");
    let round_gap = sp.height_of(q);
    // The same drop on one flat tile of the same ground, with ordinary gravity.
    let mut flat_ground = planet(0.0, false);
    let obj = flat_ground.as_object_mut().unwrap();
    obj.remove("RoundWorld");
    obj.remove("GravityWell");
    flat_ground["TerrainTiles"]["tiles_x"] = json!(1);
    flat_ground["TerrainTiles"]["tiles_z"] = json!(1);
    let mut text: Value =
        serde_json::from_str(&scene(flat_ground, vec![ball(2, [30.0, 3.0, 30.0])], false)).unwrap();
    text["resources"]["PhysicsSettings"]["gravity"]["y"] = json!(-9.81);
    let mut f = sim(&text.to_string());
    f.run(600);
    let e = entity(&mut f, 2);
    let flat_gap = f64::from(f.world.get::<Transform>(e).unwrap().translation.y);
    assert!(
        (round_gap - flat_gap).abs() < 1e-3,
        "rests {round_gap} m above the sphere; on flat tiles {flat_gap} m"
    );
}

#[test]
fn tiles_follow_cells_across_a_face_edge() {
    let sp = sphere();
    // An anchor on face 2 (+Y), 4 m inside its +X edge.
    let p = sp.point_at(2, 124.0, 64.0, 1.0);
    let anchor = json!({"id": 100, "name": "walker", "components": {
        "Position": {"x": p[0], "y": p[1], "z": p[2]},
        "StreamAnchor": {"radius": 20.0, "keep": 8.0}
    }});
    let mut s = sim(&scene(planet(2.0, true), vec![anchor], true));
    s.run(10);
    let view = s.world.resource::<engine_cells::CellView>().clone();
    let faces: std::collections::BTreeSet<i32> = view.live.iter().map(|c| c.0 / 4).collect();
    assert!(
        faces.contains(&2) && faces.contains(&0),
        "cells on both faces: {:?}",
        view.live
    );
    let comp = {
        let g = entity(&mut s, 1);
        s.world.get::<TerrainTiles>(g).unwrap().clone()
    };
    let tile_faces: std::collections::BTreeSet<u32> = comp.loaded.iter().map(|k| k.x / 2).collect();
    assert_eq!(tile_faces, [0, 2].into_iter().collect(), "{:?}", comp.loaded);
    assert!(comp.loaded.len() < 24, "only the tiles near the anchor");
}

#[test]
fn edits_on_two_faces_save_as_parts() {
    let mut s = sim(&scene(planet(0.0, false), Vec::new(), false));
    s.run(1);
    let g = entity(&mut s, 1);
    tiles::edit(
        &mut s.world,
        g,
        &GroundEdit {
            mode: GroundEditMode::Raise,
            x: 2.0 * SIDE + 127.5,
            z: 10.0,
            radius: 3.0,
            amount: 100,
            layer: 1,
            height: 0,
        },
    )
    .unwrap();
    let whole = s.snapshot();
    let mut cut: Scene = whole.clone();
    let mut parts = Vec::new();
    (tiles::PARTS.split)(&mut cut, &mut parts);
    let keys: Vec<&str> = parts.iter().map(|p| p.key.as_str()).collect();
    // Face 0's tile 1 (its +Z... column 1) and face 2's last tile column (5).
    assert!(keys.len() >= 2, "{keys:?}");
    let migrate = engine_core::parts::PartMigrate {
        current: 1,
        run: &|_, _| Ok(()),
    };
    (tiles::PARTS.join)(&mut cut, parts, &migrate).unwrap();
    assert_eq!(cut.to_text(), whole.to_text());
    // A world built from the saved scene has the same ground.
    let mut back = sim(&whole.to_text());
    back.run(1);
    for (x, z) in [(2 * 128_000 + 127_000, 10_000), (127_000, 10_000)] {
        assert_eq!(seam_mm(&back, x, z), seam_mm(&s, x, z));
    }
}

#[test]
fn bad_round_tiles_are_refused() {
    let mut ground = planet(0.0, false);
    ground["TerrainTiles"]["tiles_x"] = json!(10);
    let text = scene(ground, Vec::new(), false);
    let err = Sim::with_modules(&text, None, 1, modules(), std::env::temp_dir())
        .err()
        .unwrap();
    assert!(format!("{err:?}").contains("six faces"), "{err:?}");
    // A face side that is not a quarter great circle.
    let mut ground = planet(0.0, false);
    ground["RoundWorld"]["radius_m"] = json!(60.0);
    let text = scene(ground, Vec::new(), false);
    assert!(Sim::with_modules(&text, None, 1, modules(), std::env::temp_dir()).is_err());
}

fn quat_from(right: [f64; 3], up: [f64; 3], back: [f64; 3]) -> [f64; 4] {
    // Rotation matrix with columns right, up, back (x, y, z) to a quaternion.
    let (m00, m11, m22) = (right[0], up[1], back[2]);
    let tr = m00 + m11 + m22;
    if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [
            (up[2] - back[1]) / s,
            (back[0] - right[2]) / s,
            (right[1] - up[0]) / s,
            0.25 * s,
        ]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [
            0.25 * s,
            (up[0] + right[1]) / s,
            (back[0] + right[2]) / s,
            (up[2] - back[1]) / s,
        ]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [
            (up[0] + right[1]) / s,
            0.25 * s,
            (back[1] + up[2]) / s,
            (back[0] - right[2]) / s,
        ]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [
            (back[0] + right[2]) / s,
            (back[1] + up[2]) / s,
            0.25 * s,
            (right[1] - up[0]) / s,
        ]
    }
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    a.map(|v| v / l)
}

/// Distance from point `p` to the segment `a`-`b`.
fn to_segment(p: [f64; 3], a: [f64; 3], b: [f64; 3]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    let l2: f64 = ab.iter().map(|v| v * v).sum();
    let t = if l2 > 0.0 {
        (ap.iter().zip(&ab).map(|(x, y)| x * y).sum::<f64>() / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (0..3)
        .map(|i| (a[i] + ab[i] * t - p[i]).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// Walks the great circle through a corner; on the round tiles, or (`ball`) on a smooth
/// sphere collider of the same radius. Returns how close the path comes back to its start,
/// the faces it crossed, how close it passed the corner, and the end hash.
fn walk_round(ball: bool) -> (f64, std::collections::BTreeSet<usize>, f64, String) {
    let sp = sphere();
    // A great circle through the corner (+X, +Y, +Z): plane normal (1, 2, -3).
    let n = unit([1.0, 2.0, -3.0]);
    let up = unit([3.0, 0.0, 1.0]);
    let fwd = unit(cross(n, up));
    let right = cross(fwd, up);
    let back = fwd.map(|v| -v);
    let q = quat_from(right, up, back);
    let start = up.map(|v| v * (RADIUS + 0.85));
    let walker = json!({"id": 3, "name": "walker", "components": {
        "Transform": {
            "translation": {"x": start[0], "y": start[1], "z": start[2]},
            "rotation": {"x": q[0], "y": q[1], "z": q[2], "w": q[3]},
            "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
        },
        "RigidBody": {"kind": "Kinematic", "linear_damping": 0.0, "angular_damping": 0.0, "gravity_scale": 1.0, "lock_rotations": true},
        "Collider": {"shape": {"Capsule": {"half_height": 0.5, "radius": 0.3}}, "friction": 0.7, "restitution": 0.0, "density": 1.0, "sensor": false},
        "CharacterController": {"speed": 4.0, "jump_speed": 5.0, "gravity": 9.81, "mass": 70.0, "move_x": "", "move_forward": "", "jump": ""},
        "CharacterInput": {"move_x": 0.0, "move_forward": 1.0, "jump": false},
        "PlanetCharacter": {"align_speed": 0.0, "thrust": 0.0, "climb_speed": 0.0, "thrust_action": "", "face_movement": false}
    }});
    // Half-metre cells, streamed with world cells round the walker (its anchor).
    let mut ground = planet(0.0, true);
    ground["TerrainTiles"]["cell_mm"] = json!(500);
    ground["TerrainTiles"]["tiles_x"] = json!(24);
    ground["TerrainTiles"]["tiles_z"] = json!(4);
    let mut walker = walker;
    walker["components"]["StreamAnchor"] = json!({"radius": 20.0, "keep": 8.0});
    let mut s = if ball {
        let mut g = planet(0.0, false);
        if let Some(o) = g.as_object_mut() {
            o.remove("TerrainTiles");
        }
        g["Collider"] = json!({"shape": {"Ball": {"radius": RADIUS}}, "friction": 0.7, "restitution": 0.0, "density": 1.0, "sensor": false});
        sim(&scene(g, vec![walker], false))
    } else {
        sim(&scene(ground, vec![walker], true))
    };
    let e = entity(&mut s, 3);
    let place = |s: &Sim| {
        let t = s.world.get::<Transform>(e).unwrap().translation;
        [f64::from(t.x), f64::from(t.y), f64::from(t.z)]
    };
    // Settle onto the ground first; the start is where it stands then.
    s.run(120);
    let start = place(&s);
    let mut faces = std::collections::BTreeSet::new();
    let corner = unit([1.0, 1.0, 1.0]).map(|v| v * RADIUS);
    let mut near_corner = f64::MAX;
    let mut closest_back = f64::MAX;
    let mut last = start;
    let mut gone = 0.0;
    // One lap is about 517 m at 4 m/s: 130 s. Walk until the path has come back past the start.
    for _ in 0..60 * 140 {
        s.step();
        let p = place(&s);
        faces.insert(sp.locate(p).0);
        let surface = unit(p).map(|v| v * RADIUS);
        near_corner = near_corner.min(
            (0..3)
                .map(|i| (surface[i] - corner[i]).powi(2))
                .sum::<f64>()
                .sqrt(),
        );
        gone += (0..3).map(|i| (p[i] - last[i]).powi(2)).sum::<f64>().sqrt();
        if gone > 400.0 {
            closest_back = closest_back.min(to_segment(start, last, p));
        }
        last = p;
    }
    (closest_back, faces, near_corner, s.state_hash())
}

#[test]
fn a_character_walks_round_the_world_through_a_corner() {
    let (back, faces, corner, hash) = walk_round(false);
    assert!(faces.len() >= 4, "through four faces: {faces:?}");
    assert!(corner < 2.0, "passes the corner: {corner} m from it");
    // The character's heading is turned in 32-bit floats every tick, so after a 517 m lap
    // its path is a few millimetres out of its plane on any ground. The faces, edges and
    // the corner add nothing to that: the same walk on a smooth sphere collider comes back
    // as close, within 1 mm.
    let (smooth, _, _, _) = walk_round(true);
    assert!(back < 0.01, "comes back within 1 cm of its start: {back} m");
    assert!(
        (back - smooth).abs() < 1e-3,
        "round tiles {back} m, smooth sphere {smooth} m"
    );
    assert_eq!(walk_round(false).3, hash, "the walk repeats bit for bit");
}

#[test]
fn the_height_under_a_point_in_space_follows_a_dig() {
    let mut s = sim(&scene(planet(3.0, false), Vec::new(), false));
    s.run(2);
    let sp = sphere();
    let strip = GroundStrip::of(&s.world).unwrap();
    // A point 10 m above face 3 (-Y), away from the strip's flat reading of its x and z.
    let p = sp.point_at(3, 40.0, 70.0, 10.0);
    let (x, z) = strip.xz(p);
    assert!(
        (x - (3.0 * SIDE + 40.0)).abs() < 2e-3 && (z - 70.0).abs() < 2e-3,
        "{x} {z}"
    );
    let before = GroundAccess::height_at_point(&s.world, p).unwrap();
    let mm = seam_mm(&s, (x * 1000.0).round() as i64, 70_000);
    assert!(
        (before.height * 1000.0 - mm as f64).abs() < 10.0,
        "{before:?} {mm}"
    );
    assert!((sp.height_of(before.point) - before.height).abs() < 1e-5);
    let dug = GroundAccess::edit(
        &mut s.world,
        &GroundEdit {
            mode: GroundEditMode::Lower,
            x,
            z,
            radius: 4.0,
            amount: 200,
            layer: 0,
            height: 0,
        },
    )
    .unwrap()
    .unwrap();
    assert!(dug > 0);
    let after = GroundAccess::height_at_point(&s.world, p).unwrap();
    assert!(after.height < before.height - 0.5, "{before:?} -> {after:?}");
    assert_eq!(strip.height_at_point(&s.world, p), Some(after));
    // The planet's centre is under no ground.
    assert_eq!(GroundAccess::height_at_point(&s.world, [0.0; 3]), None);
}

/// Unit normal of three ground points a few centimetres apart round `(face, s, t)`, read
/// only through their positions: a check that owes nothing to how `normal` is worked out.
fn measured_normal(s: &Sim, sp: &Sphere, face: usize, u: f64, v: f64) -> [f64; 3] {
    let at = |du: f64, dv: f64| {
        let p = sp.point_at(face, u + du, v + dv, 10.0);
        GroundAccess::height_at_point(&s.world, p).unwrap().point
    };
    let along = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let ts = along(at(0.02, 0.0), at(-0.02, 0.0));
    let tt = along(at(0.0, 0.02), at(0.0, -0.02));
    let n = [
        tt[1] * ts[2] - tt[2] * ts[1],
        tt[2] * ts[0] - tt[0] * ts[2],
        tt[0] * ts[1] - tt[1] * ts[0],
    ];
    let len = n.iter().map(|v| v * v).sum::<f64>().sqrt();
    n.map(|v| v / len)
}

fn degrees_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    dot.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Checks the normal against the ground's own points at places inside one triangle each
/// (0.7 and 0.3 into a 1 m cell); returns the largest lean from straight up, in degrees.
fn normals_match(s: &Sim, places: &[(usize, f64, f64)]) -> f64 {
    let sp = sphere();
    let mut steepest = 0.0f64;
    for &(face, u, v) in places {
        let p = sp.point_at(face, u, v, 10.0);
        let got = GroundAccess::height_at_point(&s.world, p).unwrap().normal;
        let want = measured_normal(s, &sp, face, u, v);
        let off = degrees_between(got, want);
        // Strip points are whole millimetres: under a degree over 4 cm.
        assert!(
            off < 4.0,
            "face {face} ({u}, {v}): {got:?} against {want:?}, {off}"
        );
        steepest = steepest.max(degrees_between(got, sp.dir_at(face, u, v)));
    }
    steepest
}

#[test]
fn the_normal_under_a_point_leans_with_the_slope() {
    let mut s = sim(&scene(planet(10.0, false), Vec::new(), false));
    s.run(2);
    // Face middles and near a corner, where cells are least like flat ones.
    let places: Vec<(usize, f64, f64)> = (0..6)
        .flat_map(|f| [(f, 64.7, 64.3), (f, 9.7, 11.3), (f, 40.7, 101.3)])
        .collect();
    let steepest = normals_match(&s, &places);
    assert!(steepest > 10.0, "the noise has slopes: {steepest}");

    // Both sides of the edge between faces 2 and 0, then a hole dug across it.
    let edge = [(2, 126.7, 64.3), (2, 127.7, 62.3)];
    normals_match(&s, &edge);
    let g = entity(&mut s, 1);
    let stroke = GroundEdit {
        mode: GroundEditMode::Lower,
        x: 2.0 * SIDE + 127.0,
        z: 64.0,
        radius: 6.0,
        amount: 600,
        layer: 0,
        height: 0,
    };
    let sp = sphere();
    let before = GroundAccess::height_at_point(&s.world, sp.point_at(2, 124.7, 64.3, 10.0))
        .unwrap()
        .normal;
    assert!(tiles::edit(&mut s.world, g, &stroke).unwrap() > 0);
    let after = GroundAccess::height_at_point(&s.world, sp.point_at(2, 124.7, 64.3, 10.0))
        .unwrap()
        .normal;
    assert!(degrees_between(before, after) > 5.0, "{before:?} -> {after:?}");
    // The same ground point on the far side of the edge, found through face 0.
    let over = |u: f64| {
        let p = sp.point_at(2, u, 64.3, 10.0);
        let (face, a, b) = sp.locate(p);
        (face, a, b)
    };
    let (face, a, b) = over(130.3);
    assert_eq!(face, 0);
    let across = [
        (2, 124.7, 64.3),
        (2, 127.7, 64.3),
        (face, a.floor() + 0.7, b.floor() + 0.3),
    ];
    normals_match(&s, &across);
}

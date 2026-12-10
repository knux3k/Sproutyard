//! Positions far from the origin (package WLD-12, decision 0379): a body dropped 5,000 km out
//! rests where the same drop rests at the origin, to the bit in its offsets, and within 1 mm
//! of the plain scene that has no cells at all.

use engine_core::Sim;
use engine_core::frame::CellPosition;
use engine_core::scene::SceneName;
use engine_core::spatial::Transform;
use serde_json::{Value, json};

const CELL: f64 = 1000.0;

fn t(x: f64, y: f64, z: f64, s: [f64; 3]) -> Value {
    json!({"translation": {"x": x, "y": y, "z": z},
           "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
           "scale": {"x": s[0], "y": s[1], "z": s[2]}})
}

fn cuboid(h: [f64; 3]) -> Value {
    json!({"shape": {"Cuboid": {"half_extents": {"x": h[0], "y": h[1], "z": h[2]}}},
           "friction": 0.7, "restitution": 0.0, "density": 1.0, "sensor": false})
}

/// A ground slab and a crate in cell `cx + 1`, an anchor near the end of cell `cx`, so the
/// group's origin is a cell away from the bodies. `cells: false` writes the same places as
/// plain translations without `WorldCells`.
fn scene(cx: i32, cells: bool) -> String {
    let place = |cell: i32, off: [f64; 3], s: [f64; 3]| {
        if cells {
            (
                Some(json!({"x": cell, "y": 0, "z": 0})),
                t(off[0], off[1], off[2], s),
            )
        } else {
            (None, t(f64::from(cell) * CELL + off[0], off[1], off[2], s))
        }
    };
    let mut ents = Vec::new();
    let mut add = |id: u64, name: &str, cell: i32, off: [f64; 3], s: [f64; 3], mut comps: Value| {
        let (c, tr) = place(cell, off, s);
        comps["Transform"] = tr;
        if let Some(c) = c {
            comps["CellPosition"] = c;
        }
        ents.push(json!({"id": id, "name": name, "components": comps}));
    };
    add(
        1,
        "site",
        cx,
        [990.0, 0.0, 500.0],
        [1.0; 3],
        json!({"StreamAnchor": {"radius": 100.0, "keep": 50.0}}),
    );
    add(
        2,
        "ground",
        cx + 1,
        [10.0, -0.5, 500.0],
        [1.0; 3],
        json!({"Collider": cuboid([30.0, 0.5, 30.0])}),
    );
    add(
        3,
        "crate",
        cx + 1,
        [2.37, 3.0, 499.61],
        [1.0; 3],
        json!({
            "Collider": cuboid([0.5, 0.5, 0.5]),
            "RigidBody": {"kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 0.0,
                          "gravity_scale": 1.0, "lock_rotations": false},
            "Velocity": {"x": 0.4, "y": 0.0, "z": -0.3},
            "AngularVelocity": {"x": 0.0, "y": 0.5, "z": 0.2}
        }),
    );
    let mut resources = json!({
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}}
    });
    if cells {
        resources["WorldCells"] =
            json!({"folder": "cells", "cell_m": CELL, "bands": [], "lead": 0, "per_tick": 500});
    }
    json!({"format": "marionette.scene", "version": 1, "resources": resources, "entities": ents}).to_string()
}

fn run(text: &str, ticks: u32) -> Sim {
    let dir = std::env::temp_dir();
    let mut sim = Sim::with_modules(text, None, 1, engine_agent::engine::modules(), dir)
        .unwrap_or_else(|e| panic!("{e}"));
    for _ in 0..ticks {
        sim.step();
    }
    sim
}

fn crate_place(sim: &mut Sim) -> ([i32; 3], Transform) {
    let mut q = sim
        .world
        .query::<(&SceneName, &Transform, Option<&CellPosition>)>();
    let (_, t, c) = q
        .iter(&sim.world)
        .find(|(n, ..)| n.0 == "crate")
        .unwrap_or_else(|| panic!("no crate"));
    (c.map_or([0; 3], |c| c.cell()), *t)
}

fn bits(t: &Transform) -> [u32; 7] {
    let (p, r) = (t.translation, t.rotation);
    [p.x, p.y, p.z, r.x, r.y, r.z, r.w].map(f32::to_bits)
}

#[test]
fn a_drop_far_out_rests_where_it_rests_at_the_origin() {
    let ticks = 300;
    let mut near = run(&scene(0, true), ticks);
    let mut far = run(&scene(5000, true), ticks);
    let mut plain = run(&scene(0, false), ticks);
    let (cn, tn) = crate_place(&mut near);
    let (cf, tf) = crate_place(&mut far);
    let (_, tp) = crate_place(&mut plain);
    assert_eq!(cn, [1, 0, 0]);
    assert_eq!(cf, [5001, 0, 0]);
    // The same offsets to the bit: the cells never enter a float.
    assert_eq!(bits(&tn), bits(&tf), "near {tn:?} far {tf:?}");
    // It fell and came to rest on the slab.
    assert!((tn.translation.y - 0.5).abs() < 0.01, "{tn:?}");
    // Within 1 mm of the scene without cells (absolute coordinates near the origin).
    let abs = f64::from(tn.translation.x) + CELL;
    let d = [
        abs - f64::from(tp.translation.x),
        f64::from(tn.translation.y - tp.translation.y),
        f64::from(tn.translation.z - tp.translation.z),
    ];
    assert!(d.iter().all(|v| v.abs() < 1e-3), "{d:?}: {tn:?} vs {tp:?}");
    eprintln!("near {tn:?}\nplain {tp:?}\ndiff {d:?}");
}

fn repo() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn walker(sim: &mut Sim) -> (bevy_ecs::entity::Entity, [i32; 3], Transform) {
    let mut q = sim
        .world
        .query::<(bevy_ecs::entity::Entity, &SceneName, &Transform, &CellPosition)>();
    let (e, _, t, c) = q
        .iter(&sim.world)
        .find(|(_, n, ..)| n.0 == "walker")
        .unwrap_or_else(|| panic!("no walker"));
    (e, c.cell(), *t)
}

/// The walker's place in metres from the origin, exact in `f64`.
fn absolute(cell: [i32; 3], t: &Transform) -> [f64; 3] {
    engine_core::frame::CellPoint::new(cell, [t.translation.x, t.translation.y, t.translation.z])
        .absolute(20.0)
}

/// The walk example without cells: every place written as plain metres near the origin (cell
/// 250,000 becomes x = 0), no anchor and no script (the script only turns at cell 250,005).
fn plain_walk() -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/far-walk.scene.json")).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    v["resources"].as_object_mut().unwrap().remove("WorldCells");
    for e in v["entities"].as_array_mut().unwrap() {
        let c = e["components"].as_object_mut().unwrap();
        c.remove("StreamAnchor");
        c.remove("Script");
        if let Some(cp) = c.remove("CellPosition") {
            let k = cp["x"].as_f64().unwrap() - 250_000.0;
            let x = c["Transform"]["translation"]["x"].as_f64().unwrap();
            c.get_mut("Transform").unwrap()["translation"]["x"] = json!(x + 20.0 * k);
        }
    }
    Sim::with_modules(
        &v.to_string(),
        None,
        1,
        engine_agent::engine::modules(),
        repo().join("examples"),
    )
    .unwrap()
}

/// The walk example with every cell moved back to 0..: the same cells, groups and script near
/// the origin, so the far walk must match it bit for bit.
fn near_walk() -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/far-walk.scene.json")).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    for e in v["entities"].as_array_mut().unwrap() {
        let c = e["components"].as_object_mut().unwrap();
        if let Some(cp) = c.get_mut("CellPosition") {
            let k = cp["x"].as_i64().unwrap() - 250_000;
            cp["x"] = json!(k);
        }
    }
    Sim::with_modules(
        &v.to_string(),
        None,
        1,
        engine_agent::engine::modules(),
        repo().join("examples"),
    )
    .unwrap()
}

#[test]
fn a_walker_crosses_four_cell_borders_without_a_step() {
    let agent = engine_agent::Agent::new(repo(), true);
    let mut sim = agent.load_sim("examples/far-walk.scene.json", 1).unwrap();
    let mut plain = plain_walk();
    let mut near = near_walk();
    let (_, mut last_cell, _) = walker(&mut sim);
    let mut changes = Vec::new();
    let mut gaps = Vec::new();
    let mut before = [0.0; 3];
    for _ in 0..1150 {
        let (_, c, t) = walker(&mut sim);
        before = absolute(c, &t);
        sim.step();
        plain.step();
        near.step();
        let (_, c, t) = walker(&mut sim);
        // Bit for bit the walk of the same cells near the origin.
        let (_, nc, nt) = walker(&mut near);
        assert_eq!([c[0] - 250_000, c[1], c[2]], nc, "tick {}", sim.tick());
        assert_eq!(bits(&t), bits(&nt), "tick {}", sim.tick());
        if c != last_cell {
            changes.push((sim.tick(), c[0]));
            last_cell = c;
        }
        // The same walk without cells at all matches to 0.1 mm through all four borders. Later a
        // ground slab joins the walker's group and Rapier meets its contacts in another order (a
        // 2 mm bump at tick 1116), after which the two walks drift apart as any two
        // differently-ordered contact solves do.
        let far = absolute(c, &t);
        let mut q = plain.world.query::<(&SceneName, &Transform)>();
        let (_, p) = q.iter(&plain.world).find(|(n, _)| n.0 == "walker").unwrap();
        let d = [
            far[0] - 5_000_000.0 - f64::from(p.translation.x),
            far[1] - f64::from(p.translation.y),
            far[2] - f64::from(p.translation.z),
        ];
        assert!(
            sim.tick() > 1100 || d.iter().all(|v| v.abs() < 1e-4),
            "tick {}: {d:?}",
            sim.tick()
        );
        // Drawn relative to the view's cell: the camera follows the walker as a child, so the
        // walker's place seen from the camera stays put, also in the ticks it changes cell.
        let frame = engine_render::extract::extract(&sim.world);
        let cam = frame.cameras.first().map(|c| c.world.w_axis.truncate());
        let me = frame
            .meshes
            .iter()
            .find(|m| m.entity == 1)
            .map(|m| m.world.w_axis.truncate());
        if let (Some(cam), Some(me)) = (cam, me) {
            gaps.push(me - cam);
        }
    }
    // Four borders, at pinned ticks.
    assert_eq!(
        changes,
        [(246, 250_001), (493, 250_002), (741, 250_003), (990, 250_004)]
    );
    let worst = gaps
        .iter()
        .map(|g| (*g - gaps[0]).length())
        .fold(0.0f32, f32::max);
    assert!(
        worst < 1e-5,
        "the drawn walker moved against its camera by {worst} m"
    );
    // The script reads the distance from the walker to slab `ground_1` (cell 250,000, x = 10)
    // through `engine.cells.relative`. Scripts run before physics, so it sees the walker where
    // it stood before the last step.
    let g = sim.world.resource::<engine_core::compose::GameState>().clone();
    let want = 5_000_010.0 - before[0];
    let got = g.get("to_first").and_then(|v| v.as_f64()).unwrap();
    assert!((got - want).abs() < 2e-3, "script {got}, cells {want}");
}

/// The two examples repeat with their pinned state hashes and reference images: the walk
/// 5,000 km out, and one world seen from a table (scale 1) and from 85 km away through a
/// camera at `ViewScale` 10,000 (decision 0447).
#[test]
fn the_far_examples_repeat() {
    for test in ["far-walk", "far-scale-hand", "far-scale-orbit"] {
        let mut agent = engine_agent::Agent::new(repo(), false);
        let out = agent
            .call(
                "test_run",
                json!({ "path": format!("examples/{test}.test.json") }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{test}: {out}");
    }
}

//! Timing budgets of the engine itself (decision 0023): scene edits (decision 0270), scripts
//! (decision 0271) and children (decision 0272). Wall-clock numbers depend on the machine, so these run only when
//! asked, in a release build, one test at a time:
//!
//! `cargo test --release -p engine-cli --test engine_budgets -- --ignored --test-threads=1`
//!
//! CI runs them on every push (job `perf`). The measured value is printed so a regression
//! shows long before it fails. A game's own budgets live with the game (the factory example:
//! `examples/factory/tests/perf_budgets.rs`).

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Instant;

// Counted, so the script budgets can check allocations per tick (decision 0363). A few
// relaxed atomic adds per allocation; the timing budgets were set without it.
#[global_allocator]
static ALLOC: engine_host::alloc::Counting = engine_host::alloc::Counting;

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-engine-budget-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input)
        .unwrap_or_else(|e| panic!("{op} failed: {e}"))
}

/// Shared CI runners are slower and noisier than the reference desktop, so CI sets
/// `SPROUTYARD_BUDGET_SCALE=2` (decision 0023); on the reference desktop it is 1.
fn scale() -> f64 {
    std::env::var("SPROUTYARD_BUDGET_SCALE")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|s| *s >= 1.0)
        .unwrap_or(1.0)
}

fn check(name: &str, measured: f64, budget: f64) {
    let budget = budget * scale();
    println!("budget {name}: {measured:.3} ms (budget {budget} ms)");
    assert!(
        measured <= budget,
        "{name}: {measured:.3} ms is over its {budget} ms budget"
    );
}

/// Building a 10,000 entity scene file in one batch (decision 0270).
const EDIT_BUILD_10K_MS: f64 = 2000.0;
/// One edit of that file outside a batch (the file's text is written again each time), median.
const EDIT_FILE_10K_MS: f64 = 20.0;
/// Adding 10,000 entities to a live session in one batch.
const EDIT_SESSION_BATCH_10K_MS: f64 = 2500.0;
/// One edit of that session outside a batch, made in place (decision 0350; 500 ms while every
/// edit built the world again).
const EDIT_SESSION_10K_MS: f64 = 5.0;
/// One `component_set` on that session after a tick (decision 0350, roadmap CORE-6), median:
/// under 5 ms, and under this share of building the world again from its scene.
const LIVE_SET_10K_MS: f64 = 5.0;
const LIVE_SET_SHARE_OF_RELOAD: f64 = 0.05;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn scene_edit_budgets() {
    let d = dir().join("edits");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = "scenes/big.scene.json";
    let cube = |i: u32, target: (&str, &str)| {
        json!({ "op": "entity_create", "input": { target.0: target.1, "name": format!("cube{i}"),
            "components": {
                "Transform": { "translation": { "x": i % 100, "y": 0.5, "z": i / 100 },
                    "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
                "Model": { "asset": "primitive:cube" } } } })
    };
    let mut ops = vec![json!({ "op": "scene_create", "input": { "scene": scene, "template": "basic" } })];
    ops.extend((0..10_000).map(|i| cube(i, ("scene", scene))));
    let t = Instant::now();
    call(&mut agent, "batch_run", json!({ "ops": ops }));
    check(
        "build a 10,000 entity scene in one batch",
        t.elapsed().as_secs_f64() * 1000.0,
        EDIT_BUILD_10K_MS,
    );

    let mut times: Vec<f64> = (0..41)
        .map(|i| {
            let t = Instant::now();
            call(
                &mut agent,
                "component_set",
                json!({ "scene": scene, "id": 100 + i, "component": "Velocity", "value": { "x": 1, "y": 0, "z": i } }),
            );
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    check(
        "one edit of a 10,000 entity scene file (median)",
        times[20],
        EDIT_FILE_10K_MS,
    );

    call(
        &mut agent,
        "scene_create",
        json!({ "scene": "scenes/live.scene.json", "template": "basic" }),
    );
    let s = call(
        &mut agent,
        "session_start",
        json!({ "scene": "scenes/live.scene.json" }),
    );
    let id = s["session"].as_str().unwrap();
    let ops: Vec<Value> = (0..10_000).map(|i| cube(i, ("session", id))).collect();
    let t = Instant::now();
    call(&mut agent, "batch_run", json!({ "ops": ops }));
    check(
        "add 10,000 entities to a live session in one batch",
        t.elapsed().as_secs_f64() * 1000.0,
        EDIT_SESSION_BATCH_10K_MS,
    );
    let t = Instant::now();
    call(
        &mut agent,
        "entity_create",
        cube(1, ("session", id))["input"].clone(),
    );
    check(
        "one edit of a 10,000 entity live session",
        t.elapsed().as_secs_f64() * 1000.0,
        EDIT_SESSION_10K_MS,
    );

    // The usual way of tuning a running game: one value, a tick, the next value. The tick
    // drops the entity lookup, so each edit pays to find its entity again.
    let mut sets: Vec<f64> = (0..21)
        .map(|i| {
            call(&mut agent, "session_step", json!({ "session": id, "ticks": 1 }));
            let t = Instant::now();
            call(
                &mut agent,
                "component_set",
                json!({ "session": id, "id": 200 + i, "component": "Velocity", "value": { "x": 1, "y": 0, "z": i } }),
            );
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    sets.sort_by(f64::total_cmp);
    let set_ms = sets[10];
    check(
        "one component_set on a 10,000 entity live session (median)",
        set_ms,
        LIVE_SET_10K_MS,
    );
    let sim = agent.session_sim(id).unwrap();
    let scene = sim.snapshot();
    let t = Instant::now();
    sim.reload_scene(&scene).unwrap();
    let reload_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "budget live set vs reload: {set_ms:.3} ms vs {reload_ms:.3} ms ({:.2}%, budget {}%)",
        100.0 * set_ms / reload_ms,
        100.0 * LIVE_SET_SHARE_OF_RELOAD
    );
    assert!(
        set_ms <= LIVE_SET_SHARE_OF_RELOAD * reload_ms,
        "one live component_set costs {set_ms:.3} ms, over {}% of a reload ({reload_ms:.3} ms)",
        100.0 * LIVE_SET_SHARE_OF_RELOAD
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Decision 0271: a tick of 1,000 scripts whose `update` does nothing (measured 2.6 ms; 6.7 ms
/// before).
#[cfg(feature = "script")]
const SCRIPT_EMPTY_1K_MS: f64 = 5.0;
/// Decision 0271: a tick of 1,000 scripts that read, change and write their `Transform`
/// (measured 10.8 ms; 34.6 ms before).
#[cfg(feature = "script")]
const SCRIPT_MOVER_1K_MS: f64 = 18.0;

/// A scene of `n` cubes that each run `script` (written beside the scene), and its tick cost.
#[cfg(feature = "script")]
fn scripted(agent: &mut Agent, d: &std::path::Path, tag: &str, n: u32, script: &str) -> Value {
    let scene = format!("scenes/{tag}.scene.json");
    std::fs::create_dir_all(d.join("scenes")).unwrap();
    std::fs::write(d.join(format!("scenes/{tag}.ts")), script).unwrap();
    let mut ops = vec![json!({ "op": "scene_create", "input": { "scene": scene, "template": "basic" } })];
    ops.extend((0..n).map(|i| {
        json!({ "op": "entity_create", "input": { "scene": scene, "components": {
            "Transform": { "translation": { "x": i % 100, "y": 0.5, "z": i / 100 },
                "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
            "Script": { "path": format!("{tag}.ts") } } } })
    }));
    call(agent, "batch_run", json!({ "ops": ops }));
    call(
        agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
    )
}

/// Decision 0363: heap allocations per tick, counted (not timed, so not scaled for slower
/// runners). Each of the six proof games idle, as `perf_suite` runs them: 383 to 646 before
/// decision 0363, 101 to 294 after (one job thread; most of the rest is physics and other
/// stages). And 1,000 moving scripts: 19,526 per tick before, 2,091 after (one for the call
/// into the script engine, one for the component written back).
#[cfg(feature = "script")]
const PROOF_GAME_ALLOCS: f64 = 350.0;
#[cfg(feature = "script")]
const SCRIPT_MOVER_1K_ALLOCS: f64 = 2500.0;

#[cfg(feature = "script")]
fn check_allocs(name: &str, measured: f64, budget: f64) {
    println!("budget {name}: {measured:.1} allocations per tick (budget {budget})");
    assert!(
        measured <= budget,
        "{name}: {measured:.1} allocations per tick is over its budget of {budget}"
    );
}

/// The script skill's own example: read a component, change it, write it back.
#[cfg(feature = "script")]
const MOVER: &str = r#"export function start(self: Entity): void {
  self.state.speed = 2;
}
export function update(self: Entity): void {
  const t = self.get("Transform");
  if (!t) return;
  t.translation.x += engine.action("move_x") * self.state.speed * engine.dt;
  self.set("Transform", t);
}
"#;

#[test]
#[cfg(feature = "script")]
#[ignore = "timing: release builds only, see the file header"]
fn script_budgets() {
    let d = dir().join("scripts");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let empty = scripted(
        &mut agent,
        &d,
        "empty",
        1000,
        "export function update(self: Entity): void {}\n",
    );
    let ms = |r: &Value| r["avg_ms"].as_f64().unwrap();
    check(
        "1,000 scripts with an empty update",
        ms(&empty),
        SCRIPT_EMPTY_1K_MS,
    );
    let mover = scripted(&mut agent, &d, "mover", 1000, MOVER);
    check(
        "1,000 scripts that move their entity",
        ms(&mover),
        SCRIPT_MOVER_1K_MS,
    );
    check_allocs(
        "1,000 scripts that move their entity",
        mover["allocs_per_tick"].as_f64().unwrap(),
        SCRIPT_MOVER_1K_ALLOCS,
    );
    let _ = std::fs::remove_dir_all(&d);
    let games = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../games");
    for game in [
        "lantern-keeper",
        "ember-run",
        "cloudstep",
        "crystal-ward",
        "dust-circuit",
        "signal-yard",
    ] {
        let mut agent = Agent::new(games.join(game), true);
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": "scenes/main.scene.json", "ticks": 600, "warmup": 60, "threads": 1 }),
        );
        check_allocs(game, r["allocs_per_tick"].as_f64().unwrap(), PROOF_GAME_ALLOCS);
    }
}

/// Decision 0366: a tick of 1,000 entities that each hold two declared components
/// (`components.json`) and run a script that reads both and writes one back. Declared
/// components cross as JSON text, so this costs more than the mover's typed path (26 ms
/// in a debug build; the release figure is printed by the CI `perf` job).
#[cfg(feature = "script")]
const GAME_COMPONENTS_1K_MS: f64 = 25.0;

#[cfg(feature = "script")]
const GAME_COMPONENTS: &str = r#"{ "version": 1, "components": {
  "Health": { "fields": { "hp": { "type": "integer", "default": 100 }, "max": { "type": "integer", "default": 100 } } },
  "Pickup": { "fields": { "kind": { "type": "string", "default": "coin" }, "value": { "type": "number", "default": 1 }, "owner": { "type": "entity" } } }
} }"#;

#[cfg(feature = "script")]
const GAME_SCRIPT: &str = r#"export function update(self: Entity): void {
  const h = self.get("Health")!;
  const p = self.get("Pickup")!;
  self.set("Health", { hp: h.hp > 0 ? h.hp - Math.round(p.value) : h.max, max: h.max });
}
"#;

#[test]
#[cfg(feature = "script")]
#[ignore = "timing: release builds only, see the file header"]
fn game_component_budgets() {
    let d = dir().join("game-components");
    std::fs::create_dir_all(d.join("scenes")).unwrap();
    std::fs::write(
        d.join("marionette.json"),
        r#"{ "format": "marionette.project", "name": "budget", "version": 1 }"#,
    )
    .unwrap();
    std::fs::write(d.join("components.json"), GAME_COMPONENTS).unwrap();
    std::fs::write(d.join("scenes/game.ts"), GAME_SCRIPT).unwrap();
    let entities: Vec<Value> = (1..=1000u64)
        .map(|id| {
            json!({ "id": id, "components": {
                "Health": { "hp": id % 100 },
                "Pickup": { "value": (id % 3) as f64 },
                "Script": { "path": "game.ts" } } })
        })
        .collect();
    let scene = json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": entities });
    std::fs::write(d.join("scenes/game.scene.json"), scene.to_string()).unwrap();
    let mut agent = Agent::new(&d, false);
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": "scenes/game.scene.json", "ticks": 300, "warmup": 60 }),
    );
    check(
        "1,000 scripts on two declared components",
        r["avg_ms"].as_f64().unwrap(),
        GAME_COMPONENTS_1K_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Decision 0470: a tick of 200 characters standing on 200 kinematic platforms
/// (`CharacterOptions` with riding, steps and snapping on: one ground probe and one
/// controller move each). Measured 1.31 ms on a 4-core cloud runner, 1.29 ms without options.
const RIDERS_200_MS: f64 = 4.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn platform_rider_budgets() {
    let d = dir().join("riders");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = "scenes/riders.scene.json";
    let place = |x: f32, y: f32, z: f32| {
        json!({ "translation": { "x": x, "y": y, "z": z },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let body = |lock: bool| json!({ "kind": "Kinematic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": lock });
    let collider = |shape: Value| json!({ "shape": shape, "friction": 0.7, "restitution": 0, "density": 1, "sensor": false });
    let mut ops = vec![
        json!({ "op": "scene_create", "input": { "scene": scene, "template": "basic" } }),
        json!({ "op": "resource_set", "input": { "scene": scene, "resource": "PhysicsSettings",
            "value": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } } }),
    ];
    for i in 0..200u32 {
        let (x, z) = ((i % 20) as f32 * 5.0, (i / 20) as f32 * 5.0);
        ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": {
            "Transform": place(x, 0.0, z), "RigidBody": body(false),
            "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 2, "y": 0.25, "z": 2 } } })) } } }));
        ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": {
            "Transform": place(x, 1.07, z), "RigidBody": body(true),
            "Collider": collider(json!({ "Capsule": { "half_height": 0.5, "radius": 0.3 } })),
            "CharacterController": { "speed": 4.0, "jump_speed": 5.0, "gravity": 9.81, "mass": 70.0,
                "move_x": "", "move_forward": "", "jump": "" },
            "CharacterInput": { "move_x": 0.0, "move_forward": 0.0, "jump": false },
            "CharacterOptions": { "ride_platforms": true, "keep_platform_velocity": true, "step_height": 0.3,
                "step_min_width": 0.2, "max_climb_slope": 45.0, "min_slide_slope": 50.0, "snap_distance": 0.2 } } } }));
    }
    call(&mut agent, "batch_run", json!({ "ops": ops }));
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
    );
    check(
        "200 characters riding platforms",
        r["avg_ms"].as_f64().unwrap(),
        RIDERS_200_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package PHY-17 (decision 0358): a tick in which 100 characters in the open all change
/// shape (crouch or stand: the new shape, an overlap test when it grows, the collider set in
/// place), median of 120 ticks. Measured 0.82 to 0.86 ms on 4 cloud cores, against 0.77 to
/// 0.82 ms for the same tick with no change (0.78 to 0.80 ms with the shape check taken out:
/// a tick without changes costs nothing measurable).
const SHAPES_100_MS: f64 = 3.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn character_shape_budgets() {
    let place = |x: f32, y: f32, z: f32| {
        json!({ "translation": { "x": x, "y": y, "z": z },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let collider = |shape: Value| json!({ "shape": shape, "friction": 0.7, "restitution": 0, "density": 1, "sensor": false });
    let capsule = |h: f32| json!({ "Capsule": { "half_height": h, "radius": 0.3 } });
    let mut entities = vec![
        json!({ "id": 1, "components": { "Transform": place(15.0, -0.5, 15.0),
        "Collider": collider(json!({ "Cuboid": { "half_extents": { "x": 20, "y": 0.5, "z": 20 } } })) } }),
    ];
    for i in 0..100u32 {
        let (x, z) = ((i % 10) as f32 * 3.0, (i / 10) as f32 * 3.0);
        entities.push(json!({ "id": 10 + i, "components": {
            "Transform": place(x, 0.92, z),
            "RigidBody": { "kind": "Kinematic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": true },
            "Collider": collider(capsule(0.6)),
            "CharacterController": { "speed": 4.0, "jump_speed": 5.0, "gravity": 9.81, "mass": 70.0,
                "move_x": "", "move_forward": "", "jump": "" },
            "CharacterInput": { "move_x": 0.0, "move_forward": 0.0, "jump": false } } }));
    }
    let scene = json!({ "format": "marionette.scene", "version": 1, "resources": {
        "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": entities })
    .to_string();
    let modules = std::sync::Arc::new(vec![
        Box::new(engine_physics::PhysicsModule) as Box<dyn engine_core::Module>
    ]);
    let mut sim = engine_core::Sim::with_modules(&scene, None, 1, modules, Default::default())
        .unwrap_or_else(|e| panic!("{e}"));
    sim.run(60);
    let bodies: Vec<bevy_ecs::entity::Entity> = {
        let mut q = sim.world.query::<(
            bevy_ecs::entity::Entity,
            &engine_physics::components::CharacterController,
        )>();
        q.iter(&sim.world).map(|(e, _)| e).collect()
    };
    assert_eq!(bodies.len(), 100);
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut idle = Vec::new();
    for _ in 0..120 {
        let t = Instant::now();
        sim.step();
        idle.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let mut changing = Vec::new();
    for k in 0..120 {
        let h = if k % 2 == 0 { 0.25 } else { 0.6 };
        for &e in &bodies {
            if let Some(mut c) = sim.world.get_mut::<engine_physics::components::Collider>(e) {
                c.shape = engine_physics::components::ColliderShape::Capsule {
                    half_height: h,
                    radius: 0.3,
                };
            }
        }
        let t = Instant::now();
        sim.step();
        changing.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let refused = sim
        .events()
        .since(0)
        .filter(|e| e.kind == engine_physics::SHAPE_REFUSED)
        .count();
    assert_eq!(refused, 0, "in the open every change is taken");
    println!("100 characters, no change: {:.3} ms a tick", median(idle));
    check(
        "a tick of 100 characters changing shape",
        median(changing),
        SHAPES_100_MS,
    );
}

/// Package NAV-1 (decision 0486): a tick of 1,000 navigation agents crossing a flat area of
/// 256 × 256 cells round walls and pillars (measured 1.0 ms on 4 cloud cores), and the tick
/// that bakes the area's 65,536 cells with box casts (measured 15 to 36 ms).
const NAV_FLAT_CROWD_MS: f64 = 3.0;
const NAV_FLAT_BAKE_MS: f64 = 120.0;
/// Package NAV-2 (decision 0488): baking the two-floor area of `examples/nav-floors.scene.json`
/// (80 by 80 cells, two floors: a box cast per floor and overlap tests between them, then
/// links and cost boxes placed). Measured on 4 cloud cores: 12 ms.
const NAV_FLOORS_BAKE_MS: f64 = 40.0;
/// The door scene's mean tick over 30 s (a climber, a ladder link, a door shut and reopened
/// by a script). Measured on 4 cloud cores: 0.03 ms.
const NAV_FLOORS_MS: f64 = 1.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn navigation_budgets() {
    let d = dir().join("nav");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/nav-flat-crowd.scene.json"
    ));
    let scene = scene.to_string_lossy();
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 600, "warmup": 60 }),
    );
    check(
        "1,000 agents on a 256 by 256 cell flat area",
        r["avg_ms"].as_f64().unwrap(),
        NAV_FLAT_CROWD_MS,
    );
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 1, "warmup": 0 }),
    );
    check(
        "baking a 256 by 256 cell flat area",
        r["max_ms"].as_f64().unwrap(),
        NAV_FLAT_BAKE_MS,
    );
    // Package NAV-4 (decisions 0490 and 0491): the same crowd with `NavPassing`, from 30 to
    // 60 s, when the streams meet in the gaps (jams found, detours planned), inside the same
    // budget. Measured: see decision 0490.
    let scene = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/nav-passing-crowd.scene.json"
    ));
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene.to_string_lossy(), "ticks": 1800, "warmup": 1800 }),
    );
    check(
        "1,000 passing agents meeting in gaps",
        r["avg_ms"].as_f64().unwrap(),
        NAV_FLAT_CROWD_MS,
    );
    let floors = |name: &str| {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
            .join(name)
            .to_string_lossy()
            .into_owned()
    };
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": floors("nav-floors.scene.json"), "ticks": 1, "warmup": 0 }),
    );
    check(
        "baking a two-floor 80 by 80 cell area",
        r["max_ms"].as_f64().unwrap(),
        NAV_FLOORS_BAKE_MS,
    );
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": floors("nav-floors-door.scene.json"), "ticks": 1800, "warmup": 0 }),
    );
    check(
        "a ladder link and a door link over 30 s",
        r["avg_ms"].as_f64().unwrap(),
        NAV_FLOORS_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package NAV-6 (decision 0494): navigation's share of a 64 by 64 cell dig on an area that
/// follows the ground (`examples/nav-ground-pit.scene.json`, 0.5 m cells): a stroke of 16 m
/// radius, its 67 by 67 cells re-read 2,048 a tick, summed over the ticks it takes, as the
/// difference from the same terrain and digs without the area. Measured on 4 cloud cores:
/// 0.56 ms.
const NAV_GROUND_DIG_MS: f64 = 1.0;
/// The same area's extra tick while the ground is still (navigation's step with no agents;
/// nothing is read). Measured on 4 cloud cores: 0.013 ms.
const NAV_GROUND_STILL_MS: f64 = 0.02;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn nav_ground_budgets() {
    use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode};
    let examples = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let text = std::fs::read_to_string(examples.join("nav-ground-pit.scene.json")).unwrap();
    let mut scene: Value = serde_json::from_str(&text).unwrap();
    // No walkers and no script: only the ground, the area and the digs below.
    let ents = scene["entities"].as_array_mut().unwrap();
    ents.retain(|e| e["id"].as_u64().is_some_and(|id| id < 100));
    for e in ents.iter_mut() {
        if let Some(c) = e["components"].as_object_mut() {
            c.remove("Script");
        }
    }
    let with = scene.to_string();
    for e in scene["entities"].as_array_mut().unwrap().iter_mut() {
        if let Some(c) = e["components"].as_object_mut() {
            c.remove("NavArea");
            c.remove("NavGround");
        }
    }
    let without = scene.to_string();
    // (still ms a tick, dig ms summed over the 8 ticks after each stroke), means of 20 digs.
    let measure = |text: &str| {
        let modules = engine_agent::engine::modules();
        let mut sim = engine_core::Sim::with_modules(text, None, 1, modules, examples.clone()).unwrap();
        for _ in 0..120 {
            sim.step();
        }
        let t = Instant::now();
        for _ in 0..600 {
            sim.step();
        }
        let still = t.elapsed().as_secs_f64() * 1000.0 / 600.0;
        let mut dig = 0.0;
        for k in 0..20 {
            let mode = if k % 2 == 0 {
                GroundEditMode::Lower
            } else {
                GroundEditMode::Raise
            };
            let edit = GroundEdit {
                mode,
                x: 0.0,
                z: 0.0,
                radius: 16.0,
                amount: 40,
                layer: 0,
                height: 0,
            };
            let access = *sim.world.resource::<GroundAccess>();
            (access.edit)(&mut sim.world, &edit).unwrap();
            let t = Instant::now();
            for _ in 0..8 {
                sim.step();
            }
            dig += t.elapsed().as_secs_f64() * 1000.0;
        }
        (still, dig / 20.0)
    };
    // Warm both, then measure each twice and keep the lower (shared runners are noisy).
    let _ = measure(&with);
    let a = [measure(&with), measure(&with)];
    let b = [measure(&without), measure(&without)];
    let low = |v: [(f64, f64); 2], f: fn(&(f64, f64)) -> f64| f(&v[0]).min(f(&v[1]));
    check(
        "re-reading a 64 by 64 cell dig, over the ticks it takes",
        (low(a, |m| m.1) - low(b, |m| m.1)).max(0.0),
        NAV_GROUND_DIG_MS,
    );
    check(
        "an area that follows still ground, per tick",
        (low(a, |m| m.0) - low(b, |m| m.0)).max(0.0),
        NAV_GROUND_STILL_MS,
    );
}

/// Package NAV-5 (decisions 0492 and 0493): 10,000 crowd rows in four streams crossing a
/// 1 km area to four goals (`examples/nav-crowd-10k.scene.json`). The tick from 120 to 140 s,
/// while about 2,000 rows are in band 0 (1,541 rising to 2,541), the rest in bands 1 and 2.
/// Measured on 4 cloud cores: 1.73 ms.
const CROWD_10K_MS: f64 = 2.0;
/// Every row has arrived by then (measured: all by 860 s).
const CROWD_10K_ARRIVED_TICKS: u64 = 60 * 900;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn crowd_budgets() {
    let d = dir().join("crowd");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/nav-crowd-10k.scene.json"
    ));
    let scene = scene.to_string_lossy();
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 1200, "warmup": 7200 }),
    );
    check(
        "10,000 crowd rows, about 2,000 in band 0",
        r["avg_ms"].as_f64().unwrap(),
        CROWD_10K_MS,
    );
    let r = call(
        &mut agent,
        "crowd_info",
        json!({ "scene": scene, "ticks": CROWD_10K_ARRIVED_TICKS, "crowd": 1000 }),
    );
    let arrived = r["crowd"]["status"]["arrived"].as_u64().unwrap_or(0);
    println!("crowd: {arrived} of 10,000 arrived in 900 s");
    assert_eq!(arrived, 10_000, "{}", r["crowd"]["status"]);
    let _ = std::fs::remove_dir_all(&d);
}

/// Package NAV-8 (decisions 0821 and 0822): 2,000 rows sent to 2,000 points of their own
/// round four walls on a 200 m area (`examples/nav-crowd-own.scene.json`), 250 a tick from
/// tick 10, then for 20 s a tenth of them a second sent elsewhere, one in ten of those to follow
/// another row and one in twenty a moving entity. Ticks 3 to 25 s: the tile graph's build and
/// the queue of searches among them.
///
/// The simulation is deterministic, so every run does the same work on each tick. Each tick is
/// timed as the fastest of [`CROWD_OWN_RUNS`] runs, which takes out the stalls a shared machine
/// adds at random (on 4 shared cloud cores one plain run shows ticks of 4 to 7 ms that land in
/// whichever system is running, even ones that take 0.05 ms; the same scene with one shared
/// goal shows 3 ms ticks). Measured that way: mean 2.0 ms, p99 3.0 ms, worst 3.9 ms at ticks 3
/// and 4 (2,000 rows spawning and their shared field, before any target), 3.5 ms in ticks of
/// NAV-8 work (the 200 changes a second).
const CROWD_OWN_RUNS: usize = 4;
const CROWD_OWN_MS: f64 = 2.5;
const CROWD_OWN_P99_MS: f64 = 3.5;
const CROWD_OWN_WORST_MS: f64 = 4.0;
/// Every row has arrived by then (measured: 1,990 by 240 s, all by 300 s; routes through the
/// four walls run to 400 m).
const CROWD_OWN_ARRIVED_TICKS: u64 = 60 * 360;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn crowd_own_budgets() {
    let examples = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let name = "nav-crowd-own.scene.json";
    let text = std::fs::read_to_string(examples.join(name)).unwrap();
    let ticks = 1500;
    let mut best = vec![f64::MAX; ticks];
    for _ in 0..CROWD_OWN_RUNS {
        let modules = engine_agent::engine::modules();
        let mut sim =
            engine_core::Sim::with_modules(&text, Some(name), 1, modules, examples.clone()).unwrap();
        sim.step();
        sim.step();
        for b in best.iter_mut() {
            let t = Instant::now();
            sim.step();
            *b = b.min(t.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let mean = best.iter().sum::<f64>() / ticks as f64;
    // The slowest ticks, so a regression shows which part of the run grew.
    let mut order: Vec<usize> = (0..ticks).collect();
    order.sort_by(|&a, &b| best[b].total_cmp(&best[a]));
    for &i in order.iter().take(6) {
        println!("crowd own: tick {} {:.3} ms", i + 3, best[i]);
    }
    let mut sorted = best.clone();
    sorted.sort_by(f64::total_cmp);
    check(
        "2,000 rows with places of their own, mean tick",
        mean,
        CROWD_OWN_MS,
    );
    check(
        "2,000 rows with places of their own, 99th percentile tick",
        sorted[ticks * 99 / 100],
        CROWD_OWN_P99_MS,
    );
    check(
        "2,000 rows with places of their own, worst tick",
        sorted[ticks - 1],
        CROWD_OWN_WORST_MS,
    );
    let d = dir().join("crowd-own");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = examples.join(name);
    let r = call(
        &mut agent,
        "crowd_info",
        json!({ "scene": scene.to_string_lossy(), "ticks": CROWD_OWN_ARRIVED_TICKS, "crowd": 1000 }),
    );
    let arrived = r["crowd"]["status"]["arrived"].as_u64().unwrap_or(0);
    println!("crowd own: {arrived} of 2,000 arrived in 360 s");
    assert_eq!(arrived, 2_000, "{}", r["crowd"]["status"]);
    let _ = std::fs::remove_dir_all(&d);
}

/// Package NAV-9 (decision 0823): who stands near whom. 500 rows asked, each for up to 16 rows
/// within 5 m, in the 10,000 rows of `examples/nav-crowd-10k.scene.json` at 120 s, once a tick
/// for a second: the lookup is built again each tick, as the rows have walked. Measured on 4
/// shared cloud cores: median 0.7 to 0.9 ms, about half of it the build reading every row
/// just written by the tick's threads. The plan's 0.5 ms is not met there (decision 0823).
const CROWD_NEAR_MS: f64 = 1.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn crowd_near_budgets() {
    use engine_core::module::CrowdAccess;
    let examples = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let text = std::fs::read_to_string(examples.join("nav-crowd-10k.scene.json")).unwrap();
    let modules = engine_agent::engine::modules();
    let mut sim = engine_core::Sim::with_modules(&text, None, 1, modules, examples.clone()).unwrap();
    for _ in 0..7200 {
        sim.step();
    }
    let access = *sim.world.resource::<CrowdAccess>();
    let asked: Vec<u32> = (0..500u32).map(|k| k * 20).collect();
    let mut spent = Vec::with_capacity(60);
    let mut found = 0;
    for _ in 0..60 {
        sim.step();
        let t = Instant::now();
        let got = (access.near)(&mut sim.world, 1000, &asked, 5.0, 16).unwrap();
        spent.push(t.elapsed().as_secs_f64() * 1000.0);
        found += got.iter().map(Vec::len).sum::<usize>();
    }
    spent.sort_by(f64::total_cmp);
    println!(
        "crowd near: {found} rows found in 60 ticks, worst {:.3} ms",
        spent[59]
    );
    assert!(found > 0);
    check(
        "500 questions of who stands near whom in 10,000 rows, median tick",
        spent[30],
        CROWD_NEAR_MS,
    );
}

/// Package PHY-15 (decision 0608): the same 10,000 rows in four streams on a round world of
/// radius 1 km, crossing where three faces meet (a cube corner), each stream walking 940 m
/// over the faces as the flat streams cross the centre, measured from an anchor at that
/// corner through the same world cell bands (about 2,300 rows in band 0 to the flat
/// crowd's 2,000). The share of the flat crowd's time is printed and not held: it went from
/// 1.3 to 1.7 with the machine and the run. `scripts/crowd-step-cost.sh` holds both crowds'
/// instructions instead (decision 0954).
const CROWD_ROUND_MS: f64 = 4.0;

fn round_crowd_scene() -> String {
    let r = 1000.0f64;
    // The corner direction, two directions across it, and the angle of 470 m.
    let k = 1.0 / 3f64.sqrt();
    let u = [k, k, k];
    let e1 = [1.0 / 2f64.sqrt(), -1.0 / 2f64.sqrt(), 0.0];
    let e2 = [
        u[1] * e1[2] - u[2] * e1[1],
        u[2] * e1[0] - u[0] * e1[2],
        u[0] * e1[1] - u[1] * e1[0],
    ];
    let th = 470.0 / r;
    let pt = |e: [f64; 3], s: f64| {
        let p: Vec<f64> = (0..3)
            .map(|i| r * (th.cos() * u[i] + s * th.sin() * e[i]))
            .collect();
        json!({ "x": p[0], "y": p[1], "z": p[2] })
    };
    let starts = [pt(e1, -1.0), pt(e1, 1.0), pt(e2, -1.0), pt(e2, 1.0)];
    let goals = vec![pt(e1, 1.0), pt(e1, -1.0), pt(e2, 1.0), pt(e2, -1.0)];
    let tf = |p: [f64; 3]| {
        json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
    };
    let mut entities = vec![
        json!({ "id": 10, "name": "planet", "components": {
            "RoundWorld": { "radius_m": r, "face_cells": 6 },
            "NavSurface": { "radius": r, "resolution": 128, "max_grade": 1.0, "probe": 0.0,
                            "sea_level": 0.0, "clearance": 0.0 },
            "Transform": tf([0.0; 3]) } }),
        json!({ "id": 11, "name": "anchor", "components": {
            "StreamAnchor": { "radius": 32.0, "keep": 16.0 },
            "Transform": tf([r * k, r * k, r * k]) } }),
        json!({ "id": 1000, "name": "crowd", "components": { "Crowd": {
            "area": 10, "capacity": 10000, "arrive_distance": 20.0, "state": [], "goals": goals,
            "kinds": [
                { "name": "walker", "speed": 1.4, "radius": 0.3, "draw": null, "walk_clip": 0, "idle_clip": 0 },
                { "name": "runner", "speed": 2.0, "radius": 0.35, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } }),
    ];
    for (k, at) in starts.into_iter().enumerate() {
        entities.push(
            json!({ "id": 1001 + k, "name": format!("spawn {k}"), "components": { "CrowdSpawn": {
            "crowd": 1000, "count": 2500, "per_tick": 500, "at": at,
            "spread": 110.0, "goal": k, "kind": k % 2, "tag": k } } }),
        );
    }
    json!({ "format": "marionette.scene", "version": 1, "entities": entities,
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "WorldCells": { "folder": "round-crowd-cells", "cell_m": r * std::f64::consts::FRAC_PI_2 / 6.0,
                "bands": [250.0, 400.0], "lead": 0, "per_tick": 500 } } })
    .to_string()
}

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn crowd_round_budgets() {
    let d = dir().join("crowd-round");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let flat = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/nav-crowd-10k.scene.json"
    ));
    let flat = flat.to_string_lossy();
    std::fs::write(d.join("round.scene.json"), round_crowd_scene()).unwrap();
    let mut avg = |scene: &str| {
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 1200, "warmup": 7200 }),
        );
        r["avg_ms"].as_f64().unwrap()
    };
    let flat_ms = avg(&flat);
    let round_ms = avg("round.scene.json");
    println!(
        "round {round_ms:.3} ms vs flat {flat_ms:.3} ms, {:.1}%",
        round_ms / flat_ms * 100.0
    );
    check("10,000 crowd rows on a round world", round_ms, CROWD_ROUND_MS);
    let r = call(
        &mut agent,
        "crowd_info",
        json!({ "scene": "round.scene.json", "ticks": CROWD_10K_ARRIVED_TICKS, "crowd": 1000 }),
    );
    let arrived = r["crowd"]["status"]["arrived"].as_u64().unwrap_or(0);
    println!("round crowd: {arrived} of 10,000 arrived in 900 s");
    assert_eq!(arrived, 10_000, "{}", r["crowd"]["status"]);
    let _ = std::fs::remove_dir_all(&d);
}

/// Package ANI-2 (decision 0452): a tick of 500 knights (41 bones) driven by an animation
/// graph that changes state about every second, and the extra cost of the graph over the
/// same 500 knights playing the same blend space with a plain `Animator`. Measured on 4 cloud
/// cores: 9.2 ms a tick (nearly all of it sampling 41 bones), the graph 0.8 ms of that.
const GRAPH_500_MS: f64 = 20.0;
const GRAPH_500_EXTRA_MS: f64 = 2.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn animation_graph_budgets() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = dir().join("graphs");
    std::fs::create_dir_all(d.join("scenes/assets")).unwrap();
    std::fs::copy(
        repo.join("examples/assets/knight.glb"),
        d.join("scenes/assets/knight.glb"),
    )
    .unwrap();
    // The example graph with exit times in place of conditions, so every knight cycles
    // move, jump, fall, land with no script.
    let graph = std::fs::read_to_string(repo.join("examples/knight.animgraph.json"))
        .unwrap()
        .replace(
            r#""when": [ { "param": "jump" } ], "fade": 0.1"#,
            r#""exit": 0.9, "fade": 0.1"#,
        )
        .replace(
            r#""when": [ { "param": "grounded" } ], "fade": 0.1"#,
            r#""exit": 0.9, "fade": 0.1"#,
        )
        .replace(r#""when": [ { "param": "cheer" } ]"#, r#""exit": 0"#);
    std::fs::write(d.join("scenes/cycle.animgraph.json"), graph).unwrap();
    let mut agent = Agent::new(&d, false);
    let space = json!({ "spaces": [ { "name": "move", "sync": true, "rate": 0, "x": 2.0, "y": 0, "target_x": 2.0, "target_y": 0,
        "points": [ { "clip": "Idle", "x": 0, "y": 0 }, { "clip": "Walking_A", "x": 1.5, "y": 0 }, { "clip": "Running_A", "x": 4, "y": 0 } ] } ] });
    let layer = json!({ "clip": "move", "time": 0, "speed": 1, "looping": true, "weight": 1, "target_weight": 1, "fade": 0 });
    let mut tick_ms = Vec::new();
    for graph in [false, true] {
        let scene = if graph {
            "scenes/graph.scene.json"
        } else {
            "scenes/plain.scene.json"
        };
        let mut ops = vec![json!({ "op": "scene_create", "input": { "scene": scene } })];
        for i in 0..500u32 {
            let mut c = json!({
                "Transform": { "translation": { "x": (i % 25) as f32 * 1.5, "y": 0, "z": (i / 25) as f32 * 1.5 },
                    "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
                "Model": { "asset": "assets/knight.glb" } });
            if graph {
                c["AnimGraph"] = json!({ "file": "cycle.animgraph.json" });
                c["AnimParams"] = json!({ "values": [ { "name": "speed", "value": 2.0 } ] });
            } else {
                c["Animator"] = json!({ "layers": [layer.clone()] });
                c["BlendSpaces"] = space.clone();
            }
            ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": c } }));
        }
        call(&mut agent, "batch_run", json!({ "ops": ops }));
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
        );
        tick_ms.push(r["avg_ms"].as_f64().unwrap());
    }
    // The graph really changes states while it is timed.
    let events = call(
        &mut agent,
        "observe_events",
        json!({ "scene": "scenes/graph.scene.json", "seed": 1, "ticks": 120, "kind": "anim_state", "limit": 1 }),
    );
    assert!(events["total"].as_u64().unwrap() >= 1000, "{events}");
    check("500 graph-driven knights", tick_ms[1], GRAPH_500_MS);
    check(
        "the graph over a plain Animator, 500 knights",
        (tick_ms[1] - tick_ms[0]).max(0.0),
        GRAPH_500_EXTRA_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package ANI-4 (decisions 0456, 0457): 100 walking knights on a ground collider, each with
/// two `Foot` chains (one ray each) and sinking hips, a hand reaching a point and a head
/// looking at it, against the same 100 knights without `AnimIk`. Measured on 4 cloud cores:
/// 1.2 ms a tick, the chains 0.65 ms of that (6.5 microseconds a knight for 4 chains).
const IK_100_MS: f64 = 4.0;
const IK_100_EXTRA_MS: f64 = 2.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn animation_ik_budgets() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = dir().join("ik");
    std::fs::create_dir_all(d.join("scenes/assets")).unwrap();
    std::fs::copy(
        repo.join("examples/assets/knight.glb"),
        d.join("scenes/assets/knight.glb"),
    )
    .unwrap();
    let mut agent = Agent::new(&d, false);
    let v = |x: f32, y: f32, z: f32| json!({ "x": x, "y": y, "z": z });
    let chain = |name: &str, kind: &str, bones: [&str; 3], point: Value, max_angle: f32| {
        json!({ "name": name, "kind": kind, "bones": bones, "target": null, "point": point, "pole": null,
            "axis": v(0.0, 0.0, 1.0), "max_angle": max_angle, "weight": 1.0, "iterations": 10, "probe": 0.4 })
    };
    let mut tick_ms = Vec::new();
    for ik in [false, true] {
        let scene = if ik {
            "scenes/ik.scene.json"
        } else {
            "scenes/plain.scene.json"
        };
        let mut ops = vec![
            json!({ "op": "scene_create", "input": { "scene": scene } }),
            json!({ "op": "resource_set", "input": { "scene": scene, "resource": "PhysicsSettings",
                "value": { "gravity": v(0.0, -9.81, 0.0), "mode": "Dim3" } } }),
            json!({ "op": "entity_create", "input": { "scene": scene, "components": {
                "Transform": { "translation": v(15.0, -0.1, 15.0), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(40.0, 0.2, 40.0) },
                "RigidBody": { "kind": "Fixed", "linear_damping": 0.0, "angular_damping": 0.0, "gravity_scale": 1.0, "lock_rotations": false },
                "Collider": { "shape": { "Cuboid": { "half_extents": v(0.5, 0.5, 0.5) } }, "friction": 0.8, "restitution": 0.0, "density": 1.0, "sensor": false } } } }),
        ];
        for i in 0..100u32 {
            let (x, z) = ((i % 10) as f32 * 3.0, (i / 10) as f32 * 3.0);
            let mut c = json!({
                "Transform": { "translation": v(x, 0.0, z), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) },
                "Model": { "asset": "assets/knight.glb" },
                "Animator": { "layers": [ { "clip": "Walking_A", "time": (i as f32) * 0.01, "speed": 1, "looping": true, "weight": 1, "target_weight": 1, "fade": 0 } ] } });
            if ik {
                let ball = v(x + 0.35, 0.95, z + 0.3);
                c["AnimIk"] = json!({ "hips": "hips", "chains": [
                    chain("left foot", "Foot", ["upperleg.l", "lowerleg.l", "foot.l"], v(0.0, 0.0, 0.0), 180.0),
                    chain("right foot", "Foot", ["upperleg.r", "lowerleg.r", "foot.r"], v(0.0, 0.0, 0.0), 180.0),
                    json!({ "name": "look", "kind": "Look", "bones": ["chest", "head"], "target": null, "point": ball.clone(), "pole": null,
                        "axis": v(0.0, 0.0, 1.0), "max_angle": 60.0, "weight": 1.0, "iterations": 10, "probe": 0.4 }),
                    chain("hand", "Reach", ["upperarm.l", "lowerarm.l", "hand.l"], ball, 180.0),
                ] });
            }
            ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": c } }));
        }
        call(&mut agent, "batch_run", json!({ "ops": ops }));
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
        );
        tick_ms.push(r["avg_ms"].as_f64().unwrap());
    }
    // The chains really act: a hand sits on its point.
    let pose = call(
        &mut agent,
        "anim_pose",
        json!({ "scene": "scenes/ik.scene.json", "seed": 1, "ticks": 30, "id": 2, "nodes": ["hand.l"] }),
    );
    let p = &pose["nodes"][0]["position"];
    let miss = ((p[0].as_f64().unwrap() - 0.35).powi(2)
        + (p[1].as_f64().unwrap() - 0.95).powi(2)
        + (p[2].as_f64().unwrap() - 0.3).powi(2))
    .sqrt();
    assert!(miss < 0.01, "{pose}");
    check(
        "100 knights with feet, hand and look chains",
        tick_ms[1],
        IK_100_MS,
    );
    check(
        "the chains over plain animation, 100 knights",
        (tick_ms[1] - tick_ms[0]).max(0.0),
        IK_100_EXTRA_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package ANI-15 (decisions 0836, 0837): 100 knights moved round a circle by the example's
/// walker script, each with an `AnimGait` stepping two legs and swinging two arms over a
/// ground collider, against the same 100 knights and scripts without it. Measured on 4 cloud
/// cores (`cargo test --release -p engine-anim --test gait timing -- --ignored`): the stepping
/// 0.99 ms a tick for 100 (10 microseconds a knight).
const GAIT_100_EXTRA_MS: f64 = 2.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn animation_gait_budgets() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = dir().join("gait");
    std::fs::create_dir_all(d.join("scenes/assets")).unwrap();
    std::fs::create_dir_all(d.join("scenes/scripts")).unwrap();
    std::fs::copy(
        repo.join("examples/assets/knight.glb"),
        d.join("scenes/assets/knight.glb"),
    )
    .unwrap();
    std::fs::copy(
        repo.join("examples/scripts/knight-walker.ts"),
        d.join("scenes/scripts/knight-walker.ts"),
    )
    .unwrap();
    let mut agent = Agent::new(&d, false);
    let v = |x: f32, y: f32, z: f32| json!({ "x": x, "y": y, "z": z });
    let mut tick_ms = Vec::new();
    for gait in [false, true] {
        let scene = if gait {
            "scenes/gait.scene.json"
        } else {
            "scenes/plain.scene.json"
        };
        let mut ops = vec![
            json!({ "op": "scene_create", "input": { "scene": scene } }),
            json!({ "op": "resource_set", "input": { "scene": scene, "resource": "PhysicsSettings",
                "value": { "gravity": v(0.0, -9.81, 0.0), "mode": "Dim3" } } }),
            json!({ "op": "entity_create", "input": { "scene": scene, "components": {
                "Transform": { "translation": v(0.0, -0.1, 0.0), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(30.0, 0.2, 30.0) },
                "RigidBody": { "kind": "Fixed", "linear_damping": 0.0, "angular_damping": 0.0, "gravity_scale": 1.0, "lock_rotations": false },
                "Collider": { "shape": { "Cuboid": { "half_extents": v(0.5, 0.5, 0.5) } }, "friction": 0.8, "restitution": 0.0, "density": 1.0, "sensor": false } } } }),
        ];
        let mut legs = Vec::new();
        for (pair, [up, low, end]) in [
            (0, ["upperarm", "lowerarm", "hand"]),
            (1, ["upperleg", "lowerleg", "foot"]),
        ] {
            for (side, tag) in [(-1.0, "l"), (1.0, "r")] {
                legs.push(
                    json!({ "bones": [format!("{up}.{tag}"), format!("{low}.{tag}"), format!("{end}.{tag}")],
                    "pair": pair, "side": side }),
                );
            }
        }
        for i in 0..100u32 {
            let a = i as f32 * std::f32::consts::TAU / 100.0;
            let mut c = json!({
                "Transform": { "translation": v(a.sin() * 3.0, 0.0, a.cos() * 3.0), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) },
                "Model": { "asset": "assets/knight.glb" },
                "Script": { "path": "scripts/knight-walker.ts" },
                "Animator": { "layers": [ { "clip": "Idle", "time": (i as f32) * 0.01, "speed": 1, "looping": true, "weight": 1, "target_weight": 1, "fade": 0 } ] } });
            if gait {
                c["AnimGait"] = json!({ "legs": legs, "hips": "hips", "spine": "spine", "forward": v(0.0, 0.0, 1.0),
                    "stance": 1.0, "weight": 0.4, "probe": 0.4 });
            }
            ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": c } }));
        }
        call(&mut agent, "batch_run", json!({ "ops": ops }));
        // From the walk (tick 120) into the trot.
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 300, "warmup": 120 }),
        );
        tick_ms.push(r["avg_ms"].as_f64().unwrap());
    }
    check(
        "stepping over plain animation, 100 knights",
        (tick_ms[1] - tick_ms[0]).max(0.0),
        GAIT_100_EXTRA_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package ANI-9 (decision 0467): hand poses and reacting layers. Hands: 20 copies of the
/// example's two tracked hands, each holding its ball or handle with fingers closed round the
/// collider (rays every tick), against the same scene without `HandPose`; the cost of 2 hands
/// is a tenth of the difference. Characters: 100 idling knights with four reacting layers
/// (lean, flinch, look, breathe) against the same knights without. Measured on 4 cloud cores:
/// 2 hands 0.1 ms (0.05 ms a hand, nearly all of it the finger rays), 100 reacting knights
/// 0.69 ms over plain animation (7 microseconds each).
const HANDS_2_MS: f64 = 0.3;
const REACT_100_EXTRA_MS: f64 = 2.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn animation_hand_pose_budgets() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = dir().join("hand-poses");
    std::fs::create_dir_all(d.join("assets")).unwrap();
    for f in ["hand.glb", "knight.glb"] {
        std::fs::copy(repo.join("examples/assets").join(f), d.join("assets").join(f)).unwrap();
    }
    let example: Value =
        serde_json::from_str(&std::fs::read_to_string(repo.join("examples/hand-poses.scene.json")).unwrap())
            .unwrap();
    // Entities 3 to 10 are the two hands, their grips, models and held things; copy them 10
    // times, 1 m apart along z, with ids moved by 100 per copy.
    let mut tick_ms = Vec::new();
    for posed in [false, true] {
        let mut scene = example.clone();
        let hands: Vec<Value> = scene["entities"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| (3..=10).contains(&e["id"].as_u64().unwrap()))
            .cloned()
            .collect();
        let mut entities: Vec<Value> = scene["entities"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["id"].as_u64().unwrap() <= 2)
            .cloned()
            .collect();
        for k in 0..10u64 {
            let text = serde_json::to_string(&hands).unwrap();
            let mut copy: Vec<Value> = serde_json::from_str(&text).unwrap();
            for e in &mut copy {
                let id = e["id"].as_u64().unwrap();
                e["id"] = json!(id + 100 * k);
                let c = &mut e["components"];
                if let Some(t) = c.get_mut("Transform") {
                    let z = t["translation"]["z"].as_f64().unwrap();
                    t["translation"]["z"] = json!(z + k as f64);
                }
                for (comp, field) in [
                    ("Hand", None),
                    ("HandCommand", Some("grab")),
                    ("HandPose", Some("hand")),
                ] {
                    if let (Some(v), Some(f)) = (c.get_mut(comp), field) {
                        v[f] = json!(v[f].as_u64().unwrap() + 100 * k);
                    }
                }
                if let Some(h) = c.get_mut("Hand") {
                    let f = &mut h["source"]["Tracked"]["follow"];
                    *f = json!(f.as_u64().unwrap() + 100 * k);
                }
                if !posed && let Some(o) = c.as_object_mut() {
                    o.remove("HandPose");
                }
            }
            entities.extend(copy);
        }
        scene["entities"] = json!(entities);
        let name = if posed {
            "posed.scene.json"
        } else {
            "plain.scene.json"
        };
        std::fs::write(d.join(name), serde_json::to_string_pretty(&scene).unwrap()).unwrap();
        let mut agent = Agent::new(&d, false);
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": name, "ticks": 600, "warmup": 60 }),
        );
        tick_ms.push(r["avg_ms"].as_f64().unwrap());
        if posed {
            // The fingers really stop on the collider in every copy.
            let state = call(
                &mut agent,
                "observe_entity",
                json!({ "scene": name, "seed": 1, "ticks": 10, "id": 910 }),
            );
            let curls = &state["components"]["HandPoseState"]["curl"];
            assert!(
                curls.as_array().unwrap()[1..]
                    .iter()
                    .all(|c| c.as_f64().unwrap() < 1.0),
                "{state}"
            );
        }
    }
    let hands_2 = (tick_ms[1] - tick_ms[0]).max(0.0) / 10.0;

    let v = |x: f32, y: f32, z: f32| json!({ "x": x, "y": y, "z": z });
    let layer = |kind: &str, bones: &[&str], param: &str, amount: f32, limit: f32, time: f32, axis: Value| json!({ "kind": kind, "bones": bones, "param": param, "amount": amount, "limit": limit, "time": time, "axis": axis });
    let mut agent = Agent::new(&d, false);
    let mut react_ms = Vec::new();
    for react in [false, true] {
        let scene = if react {
            "react.scene.json"
        } else {
            "still.scene.json"
        };
        let mut ops = vec![json!({ "op": "scene_create", "input": { "scene": scene } })];
        for i in 0..100u32 {
            let (x, z) = ((i % 10) as f32 * 3.0, (i / 10) as f32 * 3.0);
            let mut c = json!({
                "Transform": { "translation": v(x, 0.0, z), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) },
                "Model": { "asset": "assets/knight.glb" },
                "Animator": { "layers": [ { "clip": "Idle", "time": (i as f32) * 0.01, "speed": 1, "looping": true, "weight": 1, "target_weight": 1, "fade": 0 } ] } });
            if react {
                c["AnimParams"] = json!({ "values": [
                    { "name": "lean_x", "value": 2.0 }, { "name": "lean_z", "value": 1.0 },
                    { "name": "hit", "value": 1.0 }, { "name": "hit_x", "value": x }, { "name": "hit_y", "value": 1.2 }, { "name": "hit_z", "value": z + 1.0 },
                    { "name": "look", "value": 1.0 }, { "name": "look_x", "value": x + 1.0 }, { "name": "look_y", "value": 1.6 }, { "name": "look_z", "value": z + 2.0 } ] });
                c["AnimReact"] = json!({ "layers": [
                    layer("Lean", &["spine", "chest"], "lean", 2.0, 15.0, 0.0, v(0.0, 0.0, 0.0)),
                    // A long flinch, so it decays through the whole timed run.
                    layer("Flinch", &["spine", "chest"], "hit", 20.0, 0.0, 30.0, v(0.0, 0.0, 0.0)),
                    layer("Look", &["head"], "look", 60.0, 0.0, 0.0, v(0.0, 0.0, 1.0)),
                    layer("Breathe", &["chest"], "", 2.0, 0.0, 4.0, v(1.0, 0.0, 0.0)) ] });
            }
            ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": c } }));
        }
        call(&mut agent, "batch_run", json!({ "ops": ops }));
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
        );
        react_ms.push(r["avg_ms"].as_f64().unwrap());
    }
    check("2 hands holding, fingers on the collider", hands_2, HANDS_2_MS);
    check(
        "reacting layers over plain animation, 100 knights",
        (react_ms[1] - react_ms[0]).max(0.0),
        REACT_100_EXTRA_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package ANI-6 (decisions 0461, 0462): 20 copies of the example's knight with its 12-body
/// ragdoll and its flight of stairs, 3 m apart. Falling: the first 240 ticks with every ragdoll
/// in physics (they fall, tumble and come to rest). Held: the same with `physics` off, every
/// knight idling and its bodies following the bones. Measured on 4 cloud cores: falling 2.9 ms a
/// tick (0.15 ms a ragdoll), held 0.81 ms (0.04 ms a ragdoll).
const RAGDOLL_20_FALL_MS: f64 = 6.0;
const RAGDOLL_20_HELD_MS: f64 = 2.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn animation_ragdoll_budgets() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = dir().join("ragdolls");
    std::fs::create_dir_all(d.join("assets")).unwrap();
    std::fs::copy(
        repo.join("examples/assets/knight.glb"),
        d.join("assets/knight.glb"),
    )
    .unwrap();
    let example: Value = serde_json::from_str(
        &std::fs::read_to_string(repo.join("examples/knight-ragdoll.scene.json")).unwrap(),
    )
    .unwrap();
    let mut ms = Vec::new();
    for physics in [true, false] {
        let mut scene = example.clone();
        let all = scene["entities"].as_array().unwrap().clone();
        // Camera, sun and ground stay (the ground made long enough); the stairs (4 to 9),
        // the knight (10) and its bodies (11 to 22) are copied with ids moved by 100 a copy.
        let mut entities: Vec<Value> = all
            .iter()
            .filter(|e| e["id"].as_u64().unwrap() <= 3)
            .cloned()
            .collect();
        entities[2]["components"]["Transform"]["scale"]["x"] = json!(80.0);
        let copied: Vec<&Value> = all
            .iter()
            .filter(|e| (4..=22).contains(&e["id"].as_u64().unwrap()))
            .collect();
        for k in 0..20u64 {
            for e in &copied {
                let mut e = (*e).clone();
                e["id"] = json!(e["id"].as_u64().unwrap() + 100 * k);
                let c = &mut e["components"];
                let x = &mut c["Transform"]["translation"]["x"];
                *x = json!(x.as_f64().unwrap() + 3.0 * k as f64 - 30.0);
                if let Some(j) = c.get_mut("Joint") {
                    j["other"] = json!(j["other"].as_u64().unwrap() + 100 * k);
                }
                if let Some(r) = c.get_mut("Ragdoll") {
                    r["physics"] = json!(physics);
                    for p in r["parts"].as_array_mut().unwrap() {
                        p["body"] = json!(p["body"].as_u64().unwrap() + 100 * k);
                    }
                }
                entities.push(e);
            }
        }
        scene["entities"] = json!(entities);
        let name = if physics {
            "fall.scene.json"
        } else {
            "held.scene.json"
        };
        std::fs::write(d.join(name), serde_json::to_string_pretty(&scene).unwrap()).unwrap();
        let mut agent = Agent::new(&d, false);
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": name, "ticks": 240, "warmup": 0 }),
        );
        ms.push(r["avg_ms"].as_f64().unwrap());
        if physics {
            // Every copy fell and lies still by the end.
            let p = call(
                &mut agent,
                "observe_physics",
                json!({ "scene": name, "seed": 1, "ticks": 600 }),
            );
            assert_eq!(p["dynamic"], 240, "{p}");
            assert_eq!(p["awake"], 0, "{p}");
        }
    }
    check(
        "20 ragdolls falling down stairs, per tick",
        ms[0],
        RAGDOLL_20_FALL_MS,
    );
    check(
        "20 held ragdolls following idling knights, per tick",
        ms[1],
        RAGDOLL_20_HELD_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package ANI-17 (decisions 0839, 0840, 0846): 100 full characters of a crowd (`BodyCharacter`),
/// each of its own shape and stance, stepping, with a hand on a point and the head looking at
/// it. The tick against the same knights stepping and reaching as plain models; the render CPU
/// of both eyes against the same knights as plain models. Measured on 4 cloud cores: 0.17 ms a
/// tick over the 2.46 ms of the plain ones; 1.20 ms of render CPU either way.
const BODY_100_EXTRA_MS: f64 = 0.6;
const BODY_100_RENDER_MS: f64 = 0.5;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn body_character_budgets() {
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU budget: {e}");
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = dir().join("bodies");
    std::fs::create_dir_all(d.join("assets")).unwrap();
    for f in ["knight.glb", "knight-walk.crowd"] {
        std::fs::copy(repo.join("examples/assets").join(f), d.join("assets").join(f)).unwrap();
    }
    let v = |x: f32, y: f32, z: f32| json!({ "x": x, "y": y, "z": z });
    let place = |t: Value| json!({ "translation": t, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) });
    let white = json!({ "r": 1, "g": 1, "b": 1, "a": 1 });
    let leg = |bones: [&str; 3], pair: u32, tag: &str| json!({ "bones": bones.map(|b| format!("{b}.{tag}")), "pair": pair, "side": if tag == "l" { -1.0 } else { 1.0 } });
    let (arm, shank) = (["upperarm", "lowerarm", "hand"], ["upperleg", "lowerleg", "foot"]);
    let legs = [
        leg(arm, 0, "l"),
        leg(arm, 0, "r"),
        leg(shank, 1, "l"),
        leg(shank, 1, "r"),
    ];
    let (mut tick_ms, mut frame_ms) = (Vec::new(), Vec::new());
    for body in [false, true] {
        let mut entities = vec![
            json!({ "id": 1, "name": "camera", "components": {
                "Camera": { "clear_color": white, "projection": { "Perspective": { "far": 300.0, "fov_y_degrees": 60.0, "near": 0.1 } } },
                "Transform": place(v(0.0, 1.7, 0.0)) } }),
            json!({ "id": 2, "name": "crowd", "components": { "CrowdDraw": { "bake": "assets/knight-walk.crowd",
                "near": 12.0, "mid": 40.0, "far": 0.0, "shadows": false, "copies": [] } } }),
        ];
        for i in 0..100u32 {
            let (x, z) = ((i % 10) as f32 - 4.5, -3.0 - (i / 10) as f32);
            let point = v(x + 0.35, 0.95, z + 0.3);
            let chain = |name: &str, kind: &str, bones: &[&str], most: f32| {
                json!({ "name": name, "kind": kind, "bones": bones, "target": null, "point": point, "pole": null,
                    "axis": v(0.0, 0.0, 1.0), "max_angle": most, "weight": 1.0, "iterations": 10, "probe": 0.4 })
            };
            let mut c = json!({
                "Transform": place(v(x, 0.0, z)),
                "Model": { "asset": "assets/knight.glb" },
                "Animator": { "layers": [ { "clip": "Idle", "time": i as f32 * 0.01, "speed": 1, "looping": true, "weight": 1, "target_weight": 1, "fade": 0 } ] },
                "AnimGait": { "legs": legs, "hips": "hips", "spine": "spine", "forward": v(0.0, 0.0, 1.0), "stance": 1.0, "weight": 0.4, "probe": 0.4 },
                "AnimIk": { "hips": "", "chains": [
                    chain("look", "Look", &["chest", "head"], 60.0),
                    chain("hand", "Reach", &["upperarm.l", "lowerarm.l", "hand.l"], 180.0) ] } });
            if body {
                c["BodyCharacter"] = json!({ "crowd": 2, "shape": [{ "channel": "legs", "value": 0.5 + 0.015 * i as f32 }],
                    "stance": (i % 5) as f32 / 4.0, "body": 0, "tint": white, "second": white, "patch": 0, "patch_place": 0, "hide": 0 });
            }
            entities.push(json!({ "id": 10 + i, "name": format!("knight {i}"), "components": c }));
        }
        let scene =
            json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": entities });
        let path = d.join("bodies.scene.json");
        std::fs::write(&path, scene.to_string()).unwrap();
        let mut sim = engine_agent::engine::load_file(&path, "bodies", 1).unwrap();
        let mut off = engine_render::Offscreen::new(&gpu, 64, 64, 1, d.clone());
        let (mut ticks, mut frames) = (Vec::new(), Vec::new());
        for _ in 0..140 {
            let mut q = sim
                .world
                .query_filtered::<&mut engine_core::spatial::Transform, bevy_ecs::prelude::With<engine_core::spatial::Model>>();
            for mut t in q.iter_mut(&mut sim.world) {
                t.translation.z += 0.02;
            }
            let t = Instant::now();
            sim.step();
            ticks.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        for _ in 0..22 {
            sim.step();
            let t = Instant::now();
            let frame = engine_render::extract(&sim.world);
            let extract = t.elapsed().as_secs_f64() * 1000.0;
            off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
            frames.push(extract + off.last_timing.record_ms);
        }
        let median = |v: &mut Vec<f64>, warm: usize| {
            let mut v = v.split_off(warm);
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        tick_ms.push(median(&mut ticks, 20));
        frame_ms.push(median(&mut frames, 2));
    }
    println!(
        "tick: plain {:.3} ms, full characters {:.3} ms",
        tick_ms[0], tick_ms[1]
    );
    println!(
        "render CPU: plain {:.3} ms, full characters {:.3} ms",
        frame_ms[0], frame_ms[1]
    );
    check(
        "a shape and stance of its own over plain stepping, 100 knights, per tick",
        (tick_ms[1] - tick_ms[0]).max(0.0),
        BODY_100_EXTRA_MS,
    );
    check(
        "100 full characters over plain models, render CPU, both eyes",
        (frame_ms[1] - frame_ms[0]).max(0.0),
        BODY_100_RENDER_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package ANI-8 (decision 0466): 10,000 knights drawn from the crowd bake, both eyes of a
/// headset. The CPU writes one 76-byte instance per copy (52 when measured; 60 with ANI-11's up,
/// 76 with ANI-12's look block) and records one draw per part and
/// level; the vertex stage reads the poses. Budget: the render CPU a frame spends over the
/// same frame without the crowd (extract with the game's hook, prepare, instances, recording
/// and submit), median of 20 frames. Measured on 4 cloud cores with lavapipe: 0.78 ms.
const CROWD_10K_RENDER_MS: f64 = 1.0;

/// 10,000 copies spread from 6 to 200 metres in front of the camera, every clip, each with
/// its own phase: most are far, as in a real crowd.
fn ten_thousand_knights(
    _: &bevy_ecs::world::World,
    _: &engine_core::spatial::BulkDrawContext,
    out: &mut Vec<engine_core::spatial::CrowdCopies>,
) {
    let mut copies = Vec::with_capacity(10_000);
    for i in 0..10_000u32 {
        let (row, col) = (i / 100, i % 100);
        copies.push(engine_core::spatial::CrowdCopy {
            position: engine_core::spatial::Vec3::new(col as f32 * 2.0 - 99.0, 0.0, -6.0 - row as f32 * 2.0),
            yaw_degrees: (i % 36) as f32 * 10.0,
            clip: i % 8,
            phase: (i % 97) as f32 / 97.0,
            blend_clip: (i + 1) % 8,
            blend: if i % 3 == 0 { 0.3 } else { 0.0 },
            ..Default::default()
        });
    }
    out.push(engine_core::spatial::CrowdCopies { entity: 2, copies });
}

/// The same 10,000 copies, each with a look of its own (package ANI-12, decision 0824): a
/// second colour, every seventh half faded, a patch on two in three, a part hidden on one in
/// four.
fn ten_thousand_dressed_knights(
    world: &bevy_ecs::world::World,
    ctx: &engine_core::spatial::BulkDrawContext,
    out: &mut Vec<engine_core::spatial::CrowdCopies>,
) {
    let first = out.len();
    ten_thousand_knights(world, ctx, out);
    for c in out.iter_mut().skip(first) {
        for (i, copy) in c.copies.iter_mut().enumerate() {
            let k = (i % 6) as f32 / 6.0;
            copy.second = engine_core::spatial::Color {
                r: k,
                g: 1.0 - k,
                b: 0.5,
                a: 1.0,
            };
            copy.faded = if i.is_multiple_of(7) { 0.5 } else { 0.0 };
            copy.patch = (i % 3) as u32;
            copy.hide = u32::from(i.is_multiple_of(4));
        }
    }
}

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn crowd_draw_budgets() {
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU budget: {e}");
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = dir().join("crowd");
    std::fs::create_dir_all(d.join("assets")).unwrap();
    for f in ["knight.glb", "knight.crowd"] {
        std::fs::copy(repo.join("examples/assets").join(f), d.join("assets").join(f)).unwrap();
    }
    let scene = json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": [
        { "id": 1, "name": "camera", "components": {
            "Camera": { "clear_color": { "r": 0.5, "g": 0.6, "b": 0.8, "a": 1.0 },
                "projection": { "Perspective": { "far": 300.0, "fov_y_degrees": 60.0, "near": 0.1 } } },
            "Transform": { "translation": { "x": 0, "y": 1.7, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                "scale": { "x": 1, "y": 1, "z": 1 } } } },
        // The far mesh past 40 m, as when this was measured (cards: `crowd_card_budgets`).
        { "id": 2, "name": "crowd", "components": { "CrowdDraw": { "bake": "assets/knight.crowd",
            "near": 12.0, "mid": 40.0, "far": 0.0, "shadows": false, "copies": [] }, "CrowdFarMesh": {} } }
    ] });
    let path = d.join("crowd.scene.json");
    std::fs::write(&path, scene.to_string()).unwrap();
    let mut sim = engine_agent::engine::load_file(&path, "crowd", 1).unwrap();
    let mut off = engine_render::Offscreen::new(&gpu, 64, 64, 1, d.clone());
    let median = |mut v: Vec<f64>| {
        // The first two frames upload the bake and grow buffers.
        let mut v = v.split_off(2);
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let frame_ms = |sim: &mut engine_core::Sim, off: &mut engine_render::Offscreen| {
        let (mut extract, mut record) = (Vec::new(), Vec::new());
        let mut instances = 0;
        for _ in 0..22 {
            sim.step();
            let t = Instant::now();
            let frame = engine_render::extract(&sim.world);
            extract.push(t.elapsed().as_secs_f64() * 1000.0);
            let stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
            instances = stats.instances;
            record.push(off.last_timing.record_ms);
        }
        let (e, r) = (median(extract), median(record));
        println!("extract (with the game's hook) {e:.3} ms, prepare and record {r:.3} ms");
        (e + r, instances)
    };
    let (empty, none) = frame_ms(&mut sim, &mut off);
    engine_core::spatial::CrowdDrawHooks::add(&mut sim.world, ten_thousand_knights);
    let (full, instances) = frame_ms(&mut sim, &mut off);
    assert_eq!(instances - none, 10_000 * 15, "every copy drawn, all 15 parts");
    println!("frame render CPU without the crowd {empty:.3} ms, with 10,000 knights {full:.3} ms");
    check(
        "10,000 crowd copies, render CPU over an empty frame, both eyes",
        (full - empty).max(0.0),
        CROWD_10K_RENDER_MS,
    );
    // Each with a look of its own (ANI-12): the same budget, as the look rides in the instance.
    let mut looks = scene.clone();
    looks["entities"][1]["components"]["CrowdLooks"] = json!({
        "second_parts": ["Knight_Body", "Knight_Cape"], "hide_parts": ["Knight_Helmet"],
        "patches": "", "patch_count": 0, "places": [] });
    std::fs::write(&path, looks.to_string()).unwrap();
    let mut sim = engine_agent::engine::load_file(&path, "crowd", 1).unwrap();
    let mut off = engine_render::Offscreen::new(&gpu, 64, 64, 1, d.clone());
    let (empty, _) = frame_ms(&mut sim, &mut off);
    engine_core::spatial::CrowdDrawHooks::add(&mut sim.world, ten_thousand_dressed_knights);
    let (dressed, instances) = frame_ms(&mut sim, &mut off);
    assert_eq!(instances - none, 10_000 * 15, "every copy drawn, all 15 parts");
    println!("with looks: without the crowd {empty:.3} ms, with 10,000 dressed knights {dressed:.3} ms");
    check(
        "10,000 crowd copies with their own looks, render CPU over an empty frame, both eyes",
        (dressed - empty).max(0.0),
        CROWD_10K_RENDER_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// 100,000 knights on a 316 by 316 grid from 45 m out, every one past the mid edge (40 m).
fn hundred_thousand_far_knights(
    _: &bevy_ecs::world::World,
    _: &engine_core::spatial::BulkDrawContext,
    out: &mut Vec<engine_core::spatial::CrowdCopies>,
) {
    let mut copies = Vec::with_capacity(100_000);
    for i in 0..100_000u32 {
        let (row, col) = (i / 316, i % 316);
        copies.push(engine_core::spatial::CrowdCopy {
            position: engine_core::spatial::Vec3::new(
                col as f32 * 1.5 - 237.0,
                0.0,
                -45.0 - row as f32 * 1.5,
            ),
            yaw_degrees: (i % 36) as f32 * 10.0,
            clip: i % 8,
            phase: (i % 97) as f32 / 97.0,
            ..Default::default()
        });
    }
    out.push(engine_core::spatial::CrowdCopies { entity: 2, copies });
}

/// Package ANI-10 (decision 0469): 100,000 far knights as image cards, both eyes. The CPU
/// writes one 52-byte instance per card and records one draw for all of them; the cards' GPU
/// time on real hardware is an owner check. Budget as `CROWD_10K_RENDER_MS`: render CPU over
/// the same frame without the crowd, median of 20 frames. Measured on 4 cloud cores with
/// lavapipe: 4.84 ms (about 48 ns a card).
const CROWD_CARDS_100K_RENDER_MS: f64 = 6.5;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn crowd_card_budgets() {
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU budget: {e}");
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = dir().join("crowd-cards");
    std::fs::create_dir_all(d.join("assets")).unwrap();
    for f in ["knight.glb", "knight.crowd"] {
        std::fs::copy(repo.join("examples/assets").join(f), d.join("assets").join(f)).unwrap();
    }
    let scene = json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": [
        { "id": 1, "name": "camera", "components": {
            "Camera": { "clear_color": { "r": 0.5, "g": 0.6, "b": 0.8, "a": 1.0 },
                "projection": { "Perspective": { "far": 1000.0, "fov_y_degrees": 60.0, "near": 0.1 } } },
            "Transform": { "translation": { "x": 0, "y": 1.7, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                "scale": { "x": 1, "y": 1, "z": 1 } } } },
        { "id": 2, "name": "crowd", "components": { "CrowdDraw": { "bake": "assets/knight.crowd",
            "near": 12.0, "mid": 40.0, "far": 0.0, "shadows": false, "copies": [] } } }
    ] });
    let path = d.join("crowd.scene.json");
    std::fs::write(&path, scene.to_string()).unwrap();
    let mut sim = engine_agent::engine::load_file(&path, "crowd", 1).unwrap();
    let mut off = engine_render::Offscreen::new(&gpu, 64, 64, 1, d.clone());
    let frame_ms = |sim: &mut engine_core::Sim, off: &mut engine_render::Offscreen| {
        let (mut extract, mut record) = (Vec::new(), Vec::new());
        let mut stats = engine_render::RenderStats::default();
        for _ in 0..22 {
            sim.step();
            let t = Instant::now();
            let frame = engine_render::extract(&sim.world);
            extract.push(t.elapsed().as_secs_f64() * 1000.0);
            stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
            record.push(off.last_timing.record_ms);
        }
        // The first two frames draw the atlas and grow buffers.
        let median = |v: Vec<f64>| {
            let mut v = v[2..].to_vec();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let (e, r) = (median(extract), median(record));
        println!("extract (with the game's hook) {e:.3} ms, prepare and record {r:.3} ms");
        (e + r, stats)
    };
    let (empty, none) = frame_ms(&mut sim, &mut off);
    engine_core::spatial::CrowdDrawHooks::add(&mut sim.world, hundred_thousand_far_knights);
    let (full, stats) = frame_ms(&mut sim, &mut off);
    assert_eq!(
        stats.instances - none.instances,
        100_000,
        "every copy one card: {stats:?}"
    );
    assert_eq!(
        stats.triangles - none.triangles,
        200_000,
        "two triangles a card: {stats:?}"
    );
    println!("frame render CPU without the crowd {empty:.3} ms, with 100,000 cards {full:.3} ms");
    check(
        "100,000 far crowd copies as cards, render CPU over an empty frame, both eyes",
        (full - empty).max(0.0),
        CROWD_CARDS_100K_RENDER_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package TWO-1 (decision 0440): one 256 by 256 cell tile map (a border, pillars and
/// seeded walls; 64 chunks) with 300 balls bouncing in 2D physics against its merged boxes.
/// Budgets: loading and building the map's batches and boxes, a tick, a tick that also sets
/// one cell (one chunk's quads and boxes rebuilt), and extracting a frame (the map's batches
/// handed to the renderer). Measured on 4 cloud cores: load 17 ms, tick 0.24 ms, edit tick
/// 1.1 ms, extraction 0.03 ms.
const TILEMAP_LOAD_MS: f64 = 50.0;
const TILEMAP_TICK_MS: f64 = 1.0;
const TILEMAP_EDIT_TICK_MS: f64 = 2.5;
const TILEMAP_EXTRACT_MS: f64 = 0.2;

/// One frame of the sound player with 5,000 moving looping sources (decision 0506, roadmap
/// AUD-8): hearing them again, keeping their clocks and ranking out all but the loudest 48.
/// Median of a frame, without the frame that takes them all on.
const AUDIO_RANK_5K_MS: f64 = 0.5;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn many_sound_sources_budget() {
    const SOUNDS: [&str; 3] = ["builtin:beep", "builtin:jump", "builtin:thud"];
    let mut entities = vec![json!({ "id": 1, "components": { "AudioListener": { "volume": 1.0 } } })];
    for i in 0..5_000u32 {
        let (r, a) = (2.0 + i as f32 * 0.02, i as f32 * 2.4);
        let s = if i % 2 == 0 { -10.0 } else { 10.0 };
        entities.push(json!({ "id": i + 2, "components": {
            "Position": { "x": r * a.cos(), "y": 0, "z": r * a.sin() },
            // Half come closer and half go away, so voices keep ranking in and out.
            "Velocity": { "x": s * a.cos(), "y": 0, "z": s * a.sin() },
            "AudioSource": { "sound": SOUNDS[i as usize % 3], "volume": 0.05, "looping": true,
                "trigger": "OnStart" } } }));
    }
    let scene = json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": entities });
    let modules = std::sync::Arc::new(vec![
        Box::new(engine_audio::AudioModule) as Box<dyn engine_core::Module>
    ]);
    let mut sim = engine_core::Sim::with_modules(&scene.to_string(), None, 1, modules, Default::default())
        .unwrap_or_else(|e| panic!("{e}"));
    let mut player = engine_audio::Player::offline(PathBuf::from("."), 48_000).unwrap();
    let mut out = Vec::new();
    let mut times = Vec::new();
    for _ in 0..121 {
        sim.step();
        let t = Instant::now();
        let problems = player.frame(&mut sim.world, 1.0 / 60.0);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(problems.is_empty(), "{problems:?}");
        out.clear();
        player.render_frames(800, &mut out).unwrap();
    }
    let v = player.voice_stats();
    assert_eq!((v.playing, v.silent), (48, 4_952), "{v:?}");
    println!(
        "sound player, 5,000 moving sources: woken {}, silenced {}",
        v.woken, v.silenced
    );
    let mut rest = times.split_off(1);
    rest.sort_by(f64::total_cmp);
    check(
        "a sound player frame with 5,000 moving sources",
        rest[rest.len() / 2],
        AUDIO_RANK_5K_MS,
    );
}

/// Sound round the head (decision 0508, roadmap AUD-9): what 48 voices placed round the head
/// add to the mixing thread over the same 48 panned, as a share of one core (seconds of mixing
/// per second of sound). The package's bound is a tenth of a core.
const HEAD_48_CORE_SHARE: f64 = 0.1;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn sound_round_the_head_budget() {
    let mut entities = vec![json!({ "id": 1, "components": {
        "AudioListener": { "volume": 1.0 }, "SoundHead": { "radius": 0.0875, "near_field": 1.0 } } })];
    for i in 0..48u32 {
        let a = i as f32 * 0.37;
        entities.push(json!({ "id": i + 2, "components": {
            "Position": { "x": 4.0 * a.cos(), "y": (i % 5) as f32 - 2.0, "z": 4.0 * a.sin() },
            "AudioSource": { "sound": "builtin:music_pad", "volume": 0.02, "looping": true,
                "trigger": "OnStart" } } }));
    }
    let scene = json!({ "format": "marionette.scene", "version": 1, "resources": {}, "entities": entities })
        .to_string();
    // Seconds spent mixing 4 s of sound (after a first second to start the voices).
    let mix = |direction: engine_audio::SoundDirection| {
        let modules = std::sync::Arc::new(vec![
            Box::new(engine_audio::AudioModule) as Box<dyn engine_core::Module>
        ]);
        let mut sim = engine_core::Sim::with_modules(&scene, None, 1, modules, Default::default())
            .unwrap_or_else(|e| panic!("{e}"));
        let mut player = engine_audio::Player::offline(PathBuf::from("."), 48_000).unwrap();
        player.set_direction(direction);
        let mut out = Vec::new();
        let mut spent = 0.0;
        for t in 0..300 {
            sim.step();
            let problems = player.frame(&mut sim.world, 1.0 / 60.0);
            assert!(problems.is_empty(), "{problems:?}");
            out.clear();
            let start = Instant::now();
            player.render_frames(800, &mut out).unwrap();
            if t >= 60 {
                spent += start.elapsed().as_secs_f64();
            }
        }
        assert_eq!(player.voice_stats().playing, 48);
        spent / 4.0
    };
    let pan = mix(engine_audio::SoundDirection::Pan);
    let head = mix(engine_audio::SoundDirection::Head);
    println!("mixing 48 voices: panned {pan:.4}, round the head {head:.4} of a core");
    let share = (head - pan).max(0.0);
    let budget = HEAD_48_CORE_SHARE * scale();
    println!("budget sound round the head, 48 voices: {share:.4} of a core (budget {budget})");
    assert!(share <= budget, "{share:.4} of a core is over {budget}");
}

/// Space (decisions 0499 and 0500, roadmap AUD-4): a sound player frame with 64 occluded
/// sources behind real colliders, in a hall (median, rays capped at 16 a frame), and what the
/// hall's reverb adds to the mixing thread as a share of one core.
const OCCLUDE_64_MS: f64 = 0.5;
const SPACE_REVERB_CORE_SHARE: f64 = 0.05;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn sound_space_budget() {
    let pose = |x: f32, y: f32, z: f32| {
        json!({ "translation": { "x": x, "y": y, "z": z },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let scene = |zone: bool| {
        let mut entities = vec![
            json!({ "id": 1, "components": { "AudioListener": { "volume": 1.0 }, "Transform": pose(0.0, 0.0, 0.0) } }),
            // A wall of 16 slabs across the line of hearing.
            json!({ "id": 2, "components": { "Transform": pose(0.0, 0.0, -3.0), "Collider": {
                "density": 1.0, "friction": 0.5, "restitution": 0.0, "sensor": false,
                "shape": { "Cuboid": { "half_extents": { "x": 20.0, "y": 5.0, "z": 0.1 } } } } } }),
        ];
        for i in 0..16u32 {
            entities.push(
                json!({ "id": 10 + i, "components": { "Transform": pose(i as f32 * 3.0 - 24.0, 0.0, 4.0),
                "Collider": { "density": 1.0, "friction": 0.5, "restitution": 0.0, "sensor": false,
                    "shape": { "Cuboid": { "half_extents": { "x": 1.0, "y": 2.0, "z": 1.0 } } } } } }),
            );
        }
        if zone {
            entities.push(json!({ "id": 40, "components": { "Transform": pose(0.0, 0.0, 0.0),
                "ReverbZone": { "size": { "x": 60.0, "y": 10.0, "z": 60.0 }, "fade": 2.0, "decay": 2.5, "wet": 0.5 } } }));
        }
        for i in 0..64u32 {
            let x = (i % 16) as f32 * 2.0 - 15.0;
            let z = if i < 32 {
                -8.0 - (i / 16) as f32
            } else {
                8.0 + (i / 16) as f32
            };
            entities.push(json!({ "id": 100 + i, "components": { "Transform": pose(x, 0.5, z),
                "AudioSource": { "sound": "builtin:music_pad", "volume": 0.02, "looping": true, "trigger": "OnStart" },
                "SoundSpatial": { "min_distance": 1.0, "max_distance": 50.0, "rolloff": "Inverse",
                    "rear_muffle": 0.3, "doppler": 0.0 },
                "SoundOcclusion": { "db": 12.0, "lowpass_hz": 1000.0 } } }));
        }
        json!({ "format": "marionette.scene", "version": 1, "resources": {
            "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": 0, "z": 0 } } },
            "entities": entities })
        .to_string()
    };
    // (median frame ms, seconds of mixing per second of sound after the first second).
    let run = |zone: bool| {
        let modules = std::sync::Arc::new(vec![
            Box::new(engine_audio::AudioModule) as Box<dyn engine_core::Module>,
            Box::new(engine_physics::PhysicsModule) as Box<dyn engine_core::Module>,
        ]);
        let mut sim = engine_core::Sim::with_modules(&scene(zone), None, 1, modules, Default::default())
            .unwrap_or_else(|e| panic!("{e}"));
        let mut player = engine_audio::Player::offline(PathBuf::from("."), 48_000).unwrap();
        let mut out = Vec::new();
        let (mut times, mut mixing) = (Vec::new(), 0.0);
        for t in 0..300 {
            sim.step();
            let start = Instant::now();
            let problems = player.frame(&mut sim.world, 1.0 / 60.0);
            times.push(start.elapsed().as_secs_f64() * 1000.0);
            assert!(problems.is_empty(), "{problems:?}");
            out.clear();
            let start = Instant::now();
            player.render_frames(800, &mut out).unwrap();
            if t >= 60 {
                mixing += start.elapsed().as_secs_f64();
            }
        }
        let v = player.voice_stats();
        assert_eq!(v.playing, 48, "{v:?}");
        assert!(v.occluded >= 32, "{v:?}");
        times.sort_by(f64::total_cmp);
        (times[times.len() / 2], mixing / 4.0)
    };
    let (dry_ms, dry_mix) = run(false);
    let (hall_ms, hall_mix) = run(true);
    println!("64 occluded sources: frame {dry_ms:.3} ms dry, {hall_ms:.3} ms in a hall");
    check(
        "a sound player frame with 64 occluded sources",
        dry_ms.max(hall_ms),
        OCCLUDE_64_MS,
    );
    let share = (hall_mix - dry_mix).max(0.0);
    let budget = SPACE_REVERB_CORE_SHARE * scale();
    println!("budget the hall's reverb: {share:.4} of a core (budget {budget})");
    assert!(share <= budget, "{share:.4} of a core is over {budget}");
}

fn tilemap_scene(edit: bool) -> String {
    const N: usize = 256;
    let mut seed: u32 = 12345;
    let mut rand = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed >> 8
    };
    let rows: Vec<String> = (0..N)
        .map(|y| {
            (0..N)
                .map(|x| {
                    let edge = x == 0 || y == 0 || x == N - 1 || y == N - 1;
                    let pillar = x % 8 == 0 && y % 8 == 0;
                    if edge || pillar || rand() % 100 < 12 {
                        '#'
                    } else {
                        '.'
                    }
                })
                .collect()
        })
        .collect();
    let place = |x: f32, y: f32| {
        json!({ "translation": { "x": x, "y": y, "z": 0 },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let mut entities = vec![json!({ "id": 1, "name": "map", "components": {
        "Transform": place(0.0, 0.0),
        "TileMap": { "tileset": "builtin:atlas", "tile_size": { "width": 32, "height": 32 },
            "cell_size": { "x": 1, "y": 1 }, "depth": 0, "color": { "r": 1, "g": 1, "b": 1, "a": 1 },
            "palette": [{ "symbol": "#", "tile": 4, "solid": true, "one_way": false, "flip_x": false, "flip_y": false }],
            "layers": [{ "rows": rows, "layer": 0 }] } } })];
    let mut placed = 0;
    let mut id = 10;
    for y in (4..N - 4).step_by(11) {
        for x in (3..N - 3).step_by(9) {
            if placed == 300 || rows[y].as_bytes()[x] == b'#' {
                continue;
            }
            let (vx, vy) = ((rand() % 9) as f32 - 4.0, (rand() % 9) as f32 - 4.0);
            entities.push(json!({ "id": id, "components": {
                "Transform": place(x as f32 + 0.5, -(y as f32) - 0.5),
                "RigidBody": { "kind": "Dynamic", "linear_damping": 0, "angular_damping": 0, "gravity_scale": 0, "lock_rotations": true },
                "Collider": { "shape": { "Ball": { "radius": 0.3 } }, "friction": 0, "restitution": 1, "density": 1, "sensor": false },
                "Velocity": { "x": vx, "y": vy, "z": 0 } } }));
            placed += 1;
            id += 1;
        }
    }
    assert_eq!(placed, 300);
    if edit {
        entities
            .push(json!({ "id": 2, "name": "editor", "components": { "Script": { "path": "editor.ts" } } }));
    }
    json!({ "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 1.0 / 60.0 },
            "PhysicsSettings": { "mode": "Dim2", "gravity": { "x": 0, "y": 0, "z": 0 } } },
        "entities": entities })
    .to_string()
}

/// Toggles one interior cell per tick, walking over the whole map.
const TILE_EDITOR: &str = r##"export function update(self: Entity): void {
  const t = engine.tick;
  const x = 1 + ((t * 7) % 254);
  const y = 1 + ((t * 13) % 254);
  engine.setTile(1, x, y, engine.tile(1, x, y) === "#" ? "." : "#");
}
"##;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn tilemap_budgets() {
    let d = dir().join("tilemap");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("map.scene.json"), tilemap_scene(false)).unwrap();
    std::fs::write(d.join("edit.scene.json"), tilemap_scene(true)).unwrap();
    std::fs::write(d.join("editor.ts"), TILE_EDITOR).unwrap();
    let mut agent = Agent::new(&d, false);
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": "map.scene.json", "ticks": 300, "warmup": 60 }),
    );
    check(
        "loading a 256 by 256 tile map (batches and boxes)",
        r["load_ms"].as_f64().unwrap(),
        TILEMAP_LOAD_MS,
    );
    check(
        "a tick of 300 balls in a 256 by 256 tile map",
        r["avg_ms"].as_f64().unwrap(),
        TILEMAP_TICK_MS,
    );
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": "edit.scene.json", "ticks": 300, "warmup": 60 }),
    );
    check(
        "the same tick with one cell set by a script",
        r["avg_ms"].as_f64().unwrap(),
        TILEMAP_EDIT_TICK_MS,
    );
    let engine = engine_agent::engine::Engine::standard();
    let sim = engine
        .load_text(&tilemap_scene(false), None, 1, &d)
        .unwrap_or_else(|e| panic!("{e}"));
    let started = Instant::now();
    let mut batches = 0;
    for _ in 0..100 {
        batches = engine_render::extract::extract(&sim.world).sprite_batches.len();
    }
    assert_eq!(batches, 64);
    check(
        "extracting a frame of a 256 by 256 tile map",
        started.elapsed().as_secs_f64() * 1000.0 / 100.0,
        TILEMAP_EXTRACT_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package WLD-7 (decisions 0436, 0437): the 64 by 64 by 4 grid map dungeon
/// (`examples/grid-dungeon.scene.json`, one entity, 16 chunks, about 6,500 copies and 300
/// boxes): loading it, a tick with four balls on it, a tick that also sets one cell (one
/// chunk's copies and boxes rebuilt), and extracting a frame (the chunks' bulk draws copied
/// into it). Measured on 4 cloud cores: load 32 ms, tick 0.03 ms, edit tick 0.16 ms, extraction
/// 0.07 ms.
const GRIDMAP_LOAD_MS: f64 = 100.0;
const GRIDMAP_TICK_MS: f64 = 0.5;
const GRIDMAP_EDIT_TICK_MS: f64 = 1.0;
const GRIDMAP_EXTRACT_MS: f64 = 0.5;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn gridmap_budgets() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("grid-dungeon.scene.json")).unwrap();
    let engine = engine_agent::engine::Engine::standard();
    let started = Instant::now();
    let mut sim = engine
        .load_text(&text, None, 1, &root)
        .unwrap_or_else(|e| panic!("{e}"));
    check(
        "loading a 64 by 64 by 4 grid map (copies and boxes)",
        started.elapsed().as_secs_f64() * 1000.0,
        GRIDMAP_LOAD_MS,
    );
    let info = engine_tilemap::grid::info(&mut sim.world, 3).unwrap();
    assert_eq!((info.chunks, info.boxes), (16, 297), "{info:?}");
    sim.run(60);
    let started = Instant::now();
    sim.run(300);
    check(
        "a tick of four balls on a 64 by 64 by 4 grid map",
        started.elapsed().as_secs_f64() * 1000.0 / 300.0,
        GRIDMAP_TICK_MS,
    );
    let map = {
        let mut q = sim
            .world
            .query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>();
        q.iter(&sim.world).find(|(_, s)| s.0 == 3).unwrap().0
    };
    let before = engine_tilemap::grid::rebuilds(&sim.world);
    let started = Instant::now();
    for i in 0..300 {
        // A wall cell in the middle of a chunk, opened and closed again.
        let c = if i % 2 == 0 { '.' } else { 'W' };
        engine_tilemap::grid::set_cell(&mut sim.world, map, 1, 40, 37, c).unwrap();
        sim.step();
    }
    check(
        "the same tick with one cell set",
        started.elapsed().as_secs_f64() * 1000.0 / 300.0,
        GRIDMAP_EDIT_TICK_MS,
    );
    let after = engine_tilemap::grid::rebuilds(&sim.world);
    assert_eq!([after[0] - before[0], after[1] - before[1]], [300, 300]);
    let started = Instant::now();
    let mut copies = 0;
    for _ in 0..100 {
        let frame = engine_render::extract::extract(&sim.world);
        copies = frame.bulk.iter().map(|b| b.transforms.len()).sum::<usize>();
    }
    assert!(copies >= info.copies, "{copies} copies drawn");
    check(
        "extracting a frame of a 64 by 64 by 4 grid map",
        started.elapsed().as_secs_f64() * 1000.0 / 100.0,
        GRIDMAP_EXTRACT_MS,
    );
}

/// Package TWO-3 (decisions 0444, 0445): the CPU part of a frame of 64 2D lights, all with
/// shadows, over a 64 by 36 hall of pillars (`examples/lantern-2d-many.scene.json`):
/// extracting the frame (lights, sprites, tile batches and occluder edges) and building the
/// lights' shadow rows and grid.
const LIGHTS_2D_64_MS: f64 = 1.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn lights_2d_budgets() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("lantern-2d-many.scene.json")).unwrap();
    let engine = engine_agent::engine::Engine::standard();
    let sim = engine
        .load_text(&text, None, 1, &root)
        .unwrap_or_else(|e| panic!("{e}"));
    let mut gpu = engine_render::light2d::Light2dGpu::default();
    let mut rows = 0;
    // Warm: the first build sizes the vectors that later frames reuse.
    for _ in 0..10 {
        let frame = engine_render::extract::extract(&sim.world);
        gpu.build(frame.light2d.as_ref().unwrap());
    }
    let started = Instant::now();
    for _ in 0..100 {
        let frame = engine_render::extract::extract(&sim.world);
        gpu.build(frame.light2d.as_ref().unwrap());
        rows = gpu.shadow_rows();
    }
    assert_eq!(rows, 64);
    check(
        "extracting and building a frame of 64 2D lights with shadows",
        started.elapsed().as_secs_f64() * 1000.0 / 100.0,
        LIGHTS_2D_64_MS,
    );
}

/// Package WLD-16 (decisions 0579, 0580): a tick of a 1 km terrain whose ground store of
/// 256 by 256 cells (4 m) spreads, a sixteenth of its rows a tick; the package asks under
/// 0.1 ms for the spreading. Measured 0.13 ms on a cloud container with the terrain's own still
/// tick (0.03 ms) included, so the spreading takes about 0.09 ms.
const STORES_SPREAD_TICK_MS: f64 = 0.3;

fn stores_scene() -> String {
    json!({ "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 1.0 / 60.0 } },
        "entities": [{ "id": 1, "name": "ground", "components": {
            "Transform": { "translation": { "x": 0, "y": 0, "z": 0 },
                "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
            "Terrain": { "heights": "", "noise": { "kind": 1, "seed": 5, "wavelength_m": 200, "amplitude_m": 0, "octaves": 1 },
                "columns": 512, "rows": 512, "cell_mm": 2000, "step_mm": 10,
                "layers": [{ "texture": "", "color": { "r": 0.3, "g": 0.5, "b": 0.2, "a": 1 }, "roughness": 0.9, "tiling_m": 4, "numbers": [] }],
                "splat": "", "edits": [] },
            "GroundStores": { "tiles": [], "ledgers": [], "stores": [{
                "name": "water", "unit": "litre", "cell_mm": 4000, "cap": 60000, "spread": 64,
                "cm3_per_unit": 0, "thresholds": [],
                "start": { "amount": 60000, "noise": 2, "seed": 3, "wavelength_m": 12.0, "octaves": 2,
                    "low_m": 0.0, "high_m": 0.0, "max_slope_deg": 0.0, "layer": 0, "min_weight": 0 } }] } } }] })
    .to_string()
}

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn ground_store_budgets() {
    let d = dir().join("stores");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("stores.scene.json"), stores_scene()).unwrap();
    let mut agent = Agent::new(&d, false);
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": "stores.scene.json", "ticks": 320, "warmup": 32 }),
    );
    check(
        "a tick spreading a ground store of 256 by 256 cells",
        r["avg_ms"].as_f64().unwrap(),
        STORES_SPREAD_TICK_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package WLD-3 (decisions 0428, 0429): a 1 km terrain at 1 m cells. Loading builds the
/// grid from noise, 256 chunks of four meshes and 256 height field bodies (measured 0.11 s
/// on four threads).
const TERRAIN_LOAD_MS: f64 = 1000.0;
/// A tick with the terrain still: one change check (measured 0.02 ms).
const TERRAIN_TICK_MS: f64 = 0.1;
/// A tick in which a script raises or lowers ground 4 m round a point (one to four chunks
/// rebuilt: meshes, collider, body; measured 0.8 ms).
const TERRAIN_EDIT_TICK_MS: f64 = 3.0;
/// Render CPU (extract and record) of the 1 km terrain from above it, both eyes, p50
/// (measured 1.6 ms).
const TERRAIN_RENDER_CPU_MS: f64 = 3.0;

fn terrain_scene(edit: bool) -> String {
    let place = |x: f32, y: f32, z: f32| {
        json!({ "translation": { "x": x, "y": y, "z": z },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let mut entities = vec![
        json!({ "id": 1, "name": "camera", "components": {
            "Camera": { "clear_color": { "r": 0.5, "g": 0.6, "b": 0.8, "a": 1 },
                "projection": { "Perspective": { "far": 2000, "fov_y_degrees": 60, "near": 0.2 } } },
            "LookAt": { "target": { "x": 0, "y": 0, "z": 0 }, "up": { "x": 0, "y": 1, "z": 0 } },
            "Transform": place(0.0, 60.0, 520.0) } }),
        json!({ "id": 2, "name": "sun", "components": { "DirectionalLight": {
            "color": { "r": 1, "g": 1, "b": 1, "a": 1 }, "direction": { "x": -0.4, "y": -0.7, "z": -0.6 }, "illuminance": 1.5 } } }),
        json!({ "id": 3, "name": "ground", "components": {
            "Transform": place(-500.0, 0.0, -500.0),
            "Terrain": { "heights": "", "noise": { "kind": 1, "seed": 5, "wavelength_m": 200, "amplitude_m": 40, "octaves": 6 },
                "columns": 1000, "rows": 1000, "cell_mm": 1000, "step_mm": 10,
                "layers": [{ "texture": "", "color": { "r": 0.3, "g": 0.5, "b": 0.2, "a": 1 }, "roughness": 0.9, "tiling_m": 4, "numbers": [] }],
                "splat": "", "edits": [] } } }),
    ];
    if edit {
        entities
            .push(json!({ "id": 4, "name": "digger", "components": { "Script": { "path": "digger.ts" } } }));
    }
    json!({ "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 1.0 / 60.0 },
            "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": entities })
    .to_string()
}

/// Raises ground round a point that walks over the terrain, and lowers it the tick after.
const TERRAIN_DIGGER: &str = r##"export function update(self: Entity): void {
  const t = engine.tick;
  const k = Math.floor(t / 2);
  const x = ((k * 37) % 900) - 450;
  const z = ((k * 53) % 900) - 450;
  engine.groundEdit({ mode: t % 2 === 0 ? "raise" : "lower", x, z, radius: 4, amount: 100 });
}
"##;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn terrain_budgets() {
    let d = dir().join("terrain");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("land.scene.json"), terrain_scene(false)).unwrap();
    std::fs::write(d.join("dig.scene.json"), terrain_scene(true)).unwrap();
    std::fs::write(d.join("digger.ts"), TERRAIN_DIGGER).unwrap();
    let mut agent = Agent::new(&d, false);
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": "land.scene.json", "ticks": 300, "warmup": 30 }),
    );
    check(
        "loading a 1 km terrain at 1 m cells (grid, meshes, bodies)",
        r["load_ms"].as_f64().unwrap(),
        TERRAIN_LOAD_MS,
    );
    check(
        "a tick of a still 1 km terrain",
        r["avg_ms"].as_f64().unwrap(),
        TERRAIN_TICK_MS,
    );
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": "dig.scene.json", "ticks": 300, "warmup": 30 }),
    );
    check(
        "a tick with one 4 m stroke by a script",
        r["avg_ms"].as_f64().unwrap(),
        TERRAIN_EDIT_TICK_MS,
    );
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping the terrain render budget: {e}");
            let _ = std::fs::remove_dir_all(&d);
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let engine = engine_agent::engine::Engine::standard();
    let mut sim = engine
        .load_text(&terrain_scene(false), None, 1, &d)
        .unwrap_or_else(|e| panic!("{e}"));
    sim.run(2);
    // A small target keeps GPU time out of the way: this budget is the CPU's part.
    let mut off = engine_render::Offscreen::new(&gpu, 64, 64, 1, d.clone());
    let mut cpu = Vec::new();
    let mut stats = None;
    for i in 0..40 {
        let t = Instant::now();
        let frame = engine_render::extract::extract(&sim.world);
        let extract_ms = t.elapsed().as_secs_f64() * 1000.0;
        off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        if i >= 5 {
            cpu.push(extract_ms + off.last_timing.record_ms);
        }
        stats = Some(frame.bulk.len());
    }
    cpu.sort_by(f64::total_cmp);
    assert_eq!(stats, Some(256), "one bulk copy per chunk");
    check(
        "render CPU of a 1 km terrain, two eyes, p50",
        cpu[cpu.len() / 2],
        TERRAIN_RENDER_CPU_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package WLD-4 (decisions 0431, 0432): the meadow example with every grass copy drawn
/// (`far_m` and `thin_m` 0): about 106,000 tufts, 159 shrubs and 256 stones on a 160 m terrain.
/// Loading places every copy and adds the stones' colliders (measured 55 to 61 ms on
/// four cloud cores).
const SCATTER_LOAD_MS: f64 = 300.0;
/// A tick with nothing changed: one comparison per scatter (measured 0.03 ms).
const SCATTER_TICK_MS: f64 = 0.1;
/// The example as written, thinning from 45 m to 110 m: about 58,000 tufts in the view cone
/// drawn (measured 7.9 ms). Held to the 90 Hz frame, 11.1 ms.
const SCATTER_THINNED_CPU_MS: f64 = 11.1;
/// Extract alone: the scatter hook copying the drawn slices (measured 1.5 ms; the rest of the
/// render CPU is the renderer culling each copy against both eyes).
const SCATTER_EXTRACT_MS: f64 = 4.0;
/// Render CPU (extract with the scatter hook, and record) of all 106,000 copies swaying in the
/// wind, both eyes, p50: cells outside the camera's view cone are skipped first, leaving about
/// 84,000 (measured 10.1 ms on four cloud cores with the software renderer, 12.8 ms before the
/// cone; a desktop is unmeasured).
const SCATTER_RENDER_CPU_MS: f64 = 20.0;

fn meadow(all_drawn: bool) -> String {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/scatter-meadow.scene.json");
    let mut scene: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for e in scene["entities"].as_array_mut().unwrap() {
        if !all_drawn {
            break;
        }
        if let Some(s) = e["components"].get_mut("Scatter") {
            s["far_m"] = json!(0.0);
            s["thin_m"] = json!(0.0);
        }
    }
    scene.to_string()
}

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn scatter_budgets() {
    let d = dir().join("scatter");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("meadow.scene.json"), meadow(true)).unwrap();
    let mut agent = Agent::new(&d, false);
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": "meadow.scene.json", "ticks": 300, "warmup": 30 }),
    );
    check(
        "loading a meadow of 106,000 scattered copies (placement, colliders)",
        r["load_ms"].as_f64().unwrap(),
        SCATTER_LOAD_MS,
    );
    check(
        "a tick of a still meadow of 106,000 copies",
        r["avg_ms"].as_f64().unwrap(),
        SCATTER_TICK_MS,
    );
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping the scatter render budget: {e}");
            let _ = std::fs::remove_dir_all(&d);
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let engine = engine_agent::engine::Engine::standard();
    let mut sim = engine
        .load_text(&meadow(true), None, 1, &d)
        .unwrap_or_else(|e| panic!("{e}"));
    sim.run(2);
    // A small target keeps GPU time out of the way: this budget is the CPU's part.
    let mut off = engine_render::Offscreen::new(&gpu, 64, 64, 1, d.clone());
    let (mut cpu, mut ext) = (Vec::new(), Vec::new());
    let mut drawn = 0;
    for i in 0..40 {
        let t = Instant::now();
        let frame = engine_render::extract::extract(&sim.world);
        let extract_ms = t.elapsed().as_secs_f64() * 1000.0;
        off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        if i >= 5 {
            cpu.push(extract_ms + off.last_timing.record_ms);
            ext.push(extract_ms);
        }
        drawn = frame
            .bulk
            .iter()
            .filter(|b| b.asset == "mesh:scatter/grass")
            .map(|b| b.transforms.len())
            .sum::<usize>();
    }
    cpu.sort_by(f64::total_cmp);
    ext.sort_by(f64::total_cmp);
    println!("unthinned meadow draws {drawn} tufts in the view cone");
    check(
        "extract of 106,000 scattered copies (the scatter hook's share), p50",
        ext[ext.len() / 2],
        SCATTER_EXTRACT_MS,
    );
    check(
        "render CPU of 106,000 scattered copies swaying, two eyes, p50",
        cpu[cpu.len() / 2],
        SCATTER_RENDER_CPU_MS,
    );
    // The example as written: cells thin from 45 m and stop at 110 m.
    let mut sim = engine
        .load_text(&meadow(false), None, 1, &d)
        .unwrap_or_else(|e| panic!("{e}"));
    sim.run(2);
    let mut cpu = Vec::new();
    for i in 0..40 {
        let t = Instant::now();
        let frame = engine_render::extract::extract(&sim.world);
        let extract_ms = t.elapsed().as_secs_f64() * 1000.0;
        off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        if i >= 5 {
            cpu.push(extract_ms + off.last_timing.record_ms);
        }
    }
    cpu.sort_by(f64::total_cmp);
    let frame = engine_render::extract::extract(&sim.world);
    let thinned: usize = frame
        .bulk
        .iter()
        .filter(|b| b.asset == "mesh:scatter/grass")
        .map(|b| b.transforms.len())
        .sum();
    println!("thinned meadow draws {thinned} tufts");
    check(
        "render CPU of the meadow as written (thinning 45 to 110 m), two eyes, p50",
        cpu[cpu.len() / 2],
        SCATTER_THINNED_CPU_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package WLD-17 (decision 0581): a forest of 100,489 copies with a `ScatterState` whose
/// rules move every row to another stage on each pass (every cell changes), one pass every
/// 600 ticks in slices of cells, the stages drawn alike and keeping the same colliders
/// (measured 0.042 ms a tick on four cloud cores).
const SCATTER_STAGE_TICK_MS: f64 = 0.1;
/// The same pass when every move also takes the copy's collider away or gives it back: the
/// 4,096 colliders a scatter may have move between the first cells as those lose and regain
/// theirs, so the physics world removes and adds thousands of fixed bodies a pass (measured
/// 0.46 ms).
const SCATTER_STAGE_COLLIDERS_TICK_MS: f64 = 1.0;
/// Taking one copy out of a cell of 1,024 and putting it back: two regroups of the cell from
/// its kept placement and its one collider (measured 0.06 ms for both).
const SCATTER_TAKE_PUT_MS: f64 = 1.0;

fn forest_scene(colliders_change: bool) -> String {
    let stage = if colliders_change {
        json!({ "item": 0, "stage": 1, "asset": "primitive:capsule", "scale": 0.5, "height_m": 0, "collider": false, "prefab": "" })
    } else {
        json!({ "item": 0, "stage": 1, "asset": "", "scale": 1, "height_m": 0, "collider": true, "prefab": "" })
    };
    let place = json!({ "translation": { "x": 0, "y": 0, "z": 0 },
        "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } });
    let mut ground = place.clone();
    ground["translation"] = json!({ "x": -160, "y": 0, "z": -160 });
    json!({ "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 1.0 / 60.0 },
            "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } },
        "entities": [
            { "id": 1, "name": "ground", "components": { "Transform": ground,
                "Terrain": { "heights": "", "noise": { "kind": 1, "seed": 5, "wavelength_m": 60, "amplitude_m": 0, "octaves": 1 },
                    "columns": 320, "rows": 320, "cell_mm": 1000, "step_mm": 10,
                    "layers": [{ "texture": "", "color": { "r": 0.3, "g": 0.5, "b": 0.2, "a": 1 }, "roughness": 0.9, "tiling_m": 4, "numbers": [] }],
                    "splat": "", "edits": [] } } },
            { "id": 2, "name": "forest", "components": { "Transform": place,
                "Scatter": { "items": [{ "asset": "primitive:cone", "weight": 1, "height_m": 4, "sway": 0, "collider_radius": 0.3,
                        "color": { "r": 1, "g": 1, "b": 1, "a": 1 } }],
                    "surface": "Ground", "size_x": 317, "size_z": 317, "density": 1, "spacing": 0,
                    "min_height": -100, "max_height": 100, "max_slope_degrees": 90, "mask_m": 0, "mask_cut": 0,
                    "turn_degrees": 360, "scale_min": 0.8, "scale_max": 1.2, "seed": 3, "reach": 20, "cell_m": 32,
                    "far_m": 0, "thin_m": 0 },
                "ScatterState": { "stages": [stage],
                    "rules": [{ "item": -1, "from": 0, "to": 1, "after": 1 }, { "item": -1, "from": 1, "to": 0, "after": 1 }],
                    "period": 600, "cells": [], "next_id": 0 } } }
        ] })
    .to_string()
}

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn scatter_state_budgets() {
    let d = dir().join("forest");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("forest.scene.json"), forest_scene(false)).unwrap();
    std::fs::write(d.join("felled.scene.json"), forest_scene(true)).unwrap();
    let mut agent = Agent::new(&d, false);
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": "forest.scene.json", "ticks": 600, "warmup": 10 }),
    );
    check(
        "a tick of a stage pass over 100,489 scatter rows, every row moving",
        r["avg_ms"].as_f64().unwrap(),
        SCATTER_STAGE_TICK_MS,
    );
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": "felled.scene.json", "ticks": 600, "warmup": 10 }),
    );
    check(
        "a tick of that pass when every move adds or removes the copy's collider",
        r["avg_ms"].as_f64().unwrap(),
        SCATTER_STAGE_COLLIDERS_TICK_MS,
    );
    let engine = engine_agent::engine::Engine::standard();
    let mut sim = engine
        .load_text(&forest_scene(false), None, 1, &d)
        .unwrap_or_else(|e| panic!("{e}"));
    sim.run(1);
    let access = *sim.world.resource::<engine_core::module::ScatterAccess>();
    let mut times = Vec::new();
    for i in 0..20u32 {
        let at = [-150.0 + 15.0 * i as f32, 0.0, 0.0];
        let row = (access.near)(&sim.world, 2, at, 2.0, 1, 0)[0].row;
        let t = Instant::now();
        let e = (access.take)(&mut sim.world, None, 2, row).unwrap();
        (access.put)(&mut sim.world, e).unwrap();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    check(
        "take a scatter copy out of a cell of 1,024 and put it back, p50",
        times[times.len() / 2],
        SCATTER_TAKE_PUT_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Decision 0857: 300 copies planted in one call, refusing those within 0.4 m of another, into
/// squares that already hold 20 planted copies each. Measured 0.17 ms in a few squares and
/// 0.34 ms over 100, without colliders, on 4 cloud cores.
const SCATTER_PLANT_300_MS: f64 = 0.6;
/// The same with a collider on every copy (a body each, and each touched square's compared).
/// Measured 0.94 ms.
const SCATTER_PLANT_300_COLLIDERS_MS: f64 = 3.0;

/// A thin scatter on flat ground with 20 m squares.
fn bed_scene(collider_radius: &str) -> String {
    forest_scene(false)
        .replace("\"density\":1,", "\"density\":0.05,")
        .replace("\"cell_m\":32,", "\"cell_m\":20,")
        .replace("\"period\":600", "\"period\":0")
        .replace(
            "\"collider_radius\":0.3,",
            &format!("\"collider_radius\":{collider_radius},"),
        )
}

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn scatter_planting_budgets() {
    use engine_core::module::{ScatterAccess, ScatterPlant};
    let engine = engine_agent::engine::Engine::standard();
    let row = |x: f32, z: f32| ScatterPlant {
        item: 0,
        stage: 0,
        at: [x, 0.0, z],
        turn_degrees: 0.0,
        scale: 1.0,
    };
    // 20 to a square of 100 squares: with the 300, under the collider cap.
    let held: Vec<ScatterPlant> = (0..2000)
        .map(|i| {
            let (square, n) = (i / 20, i % 20);
            let (x, z) = ((square % 10) as f32, (square / 10) as f32);
            row(
                x * 20.0 - 100.0 + (n % 5) as f32 * 3.5,
                z * 20.0 - 100.0 + (n / 5) as f32 * 4.5,
            )
        })
        .collect();
    let few: Vec<ScatterPlant> = (0..300)
        .map(|i| row((i % 20) as f32 * 0.9 + 1.0, (i / 20) as f32 * 1.3 + 1.0))
        .collect();
    let every: Vec<ScatterPlant> = (0..300)
        .map(|i| row((i % 20) as f32 * 10.0 - 98.0, (i / 20) as f32 * 13.0 - 98.0))
        .collect();
    for (what, rows, radius, budget) in [
        (
            "300 copies planted in a few squares",
            &few,
            "0",
            SCATTER_PLANT_300_MS,
        ),
        (
            "300 copies planted over 100 squares",
            &every,
            "0",
            SCATTER_PLANT_300_MS,
        ),
        (
            "300 copies with colliders planted over 100 squares",
            &every,
            "0.3",
            SCATTER_PLANT_300_COLLIDERS_MS,
        ),
    ] {
        let mut times = Vec::new();
        for _ in 0..5 {
            let mut sim = engine
                .load_text(&bed_scene(radius), None, 1, &dir())
                .unwrap_or_else(|e| panic!("{e}"));
            sim.run(1);
            let a = *sim.world.resource::<ScatterAccess>();
            (a.plant_many)(&mut sim.world, 2, &held, 0.0).unwrap();
            let t = Instant::now();
            let got = (a.plant_many)(&mut sim.world, 2, rows, 0.4).unwrap();
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            assert!(got.iter().flatten().count() > 150, "most spots are free");
        }
        times.sort_by(f64::total_cmp);
        check(what, times[2], budget);
    }
}

/// Decision 0857: 300 planted copies taken out in one call, each becoming an entity, from
/// squares of 20 planted copies.
const SCATTER_TAKE_300_MS: f64 = 4.0;
/// The same with a collider on every copy.
const SCATTER_TAKE_300_COLLIDERS_MS: f64 = 12.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn scatter_taking_budgets() {
    use engine_core::module::{ScatterAccess, ScatterPlant};
    let engine = engine_agent::engine::Engine::standard();
    let held: Vec<ScatterPlant> = (0..2000)
        .map(|i| {
            let (square, n) = (i / 20, i % 20);
            let (x, z) = ((square % 10) as f32, (square / 10) as f32);
            ScatterPlant {
                item: 0,
                stage: 0,
                at: [
                    x * 20.0 - 100.0 + (n % 5) as f32 * 3.5,
                    0.0,
                    z * 20.0 - 100.0 + (n / 5) as f32 * 4.5,
                ],
                turn_degrees: 0.0,
                scale: 1.0,
            }
        })
        .collect();
    for (what, radius, budget) in [
        ("300 copies taken out in one call", "0", SCATTER_TAKE_300_MS),
        (
            "300 copies with colliders taken out in one call",
            "0.3",
            SCATTER_TAKE_300_COLLIDERS_MS,
        ),
    ] {
        let mut times = Vec::new();
        for _ in 0..5 {
            let mut sim = engine
                .load_text(&bed_scene(radius), None, 1, &dir())
                .unwrap_or_else(|e| panic!("{e}"));
            sim.run(1);
            let a = *sim.world.resource::<ScatterAccess>();
            let planted = (a.plant_many)(&mut sim.world, 2, &held, 0.0).unwrap();
            sim.run(1);
            // Every sixth, so the rows come from many squares.
            let rows: Vec<u64> = planted.into_iter().flatten().step_by(6).take(300).collect();
            let t = Instant::now();
            let got = (a.take_many)(&mut sim.world, None, 2, &rows).unwrap();
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(got.iter().filter(|r| r.is_ok()).count(), 300);
        }
        times.sort_by(f64::total_cmp);
        check(what, times[2], budget);
    }
}

/// Package WLD-2 (decisions 0426, 0427): a smooth path 2 km long through 201 points. Building
/// its arc-length table, then 10,000 points along it (each a binary search and two Newton
/// steps), then a 6 m road swept along it every metre. Measured 0.17, 1.05 and 0.6 ms on 4
/// cloud cores.
const PATH_2KM_BUILD_MS: f64 = 2.0;
const PATH_2KM_10K_SAMPLES_MS: f64 = 3.0;
const PATH_2KM_SWEEP_MS: f64 = 4.0;
/// A tick of 1,000 entities moved along that path, facing along it.
const PATH_RIDERS_1000_MS: f64 = 1.5;

fn path_2km() -> Vec<Value> {
    // 10 m apart along X, swinging 3 m either side: about 2.1 km.
    (0..=200)
        .map(|i| {
            let z = if i % 2 == 0 {
                0.0
            } else if i % 4 == 1 {
                3.0
            } else {
                -3.0
            };
            json!({ "x": f64::from(i) * 10.0, "y": 0.0, "z": z })
        })
        .collect()
}

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn path_budgets() {
    let path = engine_path::Path {
        points: path_2km()
            .iter()
            .map(|p| {
                engine_core::spatial::Vec3::new(
                    p["x"].as_f64().unwrap() as f32,
                    0.0,
                    p["z"].as_f64().unwrap() as f32,
                )
            })
            .collect(),
        closed: false,
        kind: engine_path::PathKind::Smooth,
    };
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let (mut build, mut sample, mut sweep) = (Vec::new(), Vec::new(), Vec::new());
    let recipe = engine_path::PathSweep {
        mesh: "road".into(),
        outline: vec![
            engine_core::spatial::Vec2 { x: -3.0, y: 0.0 },
            engine_core::spatial::Vec2 { x: 3.0, y: 0.0 },
        ],
        u: vec![],
        closed: false,
        smooth: false,
        caps: false,
        banks: vec![],
        step: 1.0,
        uv_length: 6.0,
    };
    for _ in 0..20 {
        let t = Instant::now();
        let curve = engine_path::build(&path).unwrap();
        build.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!((2000.0..2200.0).contains(&curve.length()), "{}", curve.length());
        let t = Instant::now();
        let step = curve.length() / 10_000.0;
        let mut sum = 0.0f32;
        for i in 0..10_000 {
            sum += curve.sample(f64::from(i) * step).position[2];
        }
        sample.push(t.elapsed().as_secs_f64() * 1000.0);
        std::hint::black_box(sum);
        let t = Instant::now();
        let (mesh, stats) = engine_path::sweep_path(&path, &recipe).unwrap();
        sweep.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(stats.rings > 2000, "{stats:?}");
        std::hint::black_box(mesh);
    }
    check("building a 2 km path", median(build), PATH_2KM_BUILD_MS);
    check(
        "10,000 points along a 2 km path",
        median(sample),
        PATH_2KM_10K_SAMPLES_MS,
    );
    check(
        "sweeping a road along a 2 km path",
        median(sweep),
        PATH_2KM_SWEEP_MS,
    );
    let d = dir().join("path");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = "riders.scene.json";
    let mut ops = vec![
        json!({ "op": "scene_create", "input": { "scene": scene, "template": "empty" } }),
        json!({ "op": "entity_create", "input": { "scene": scene, "id": 1, "components": {
            "Path": { "points": path_2km(), "closed": false, "kind": "Smooth" } } } }),
    ];
    for i in 0..1000u32 {
        ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": {
            "Transform": { "translation": { "x": 0, "y": 0, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                "scale": { "x": 1, "y": 1, "z": 1 } },
            "OnPath": { "path": 1, "distance": f64::from(i) * 2.0, "speed": 20.0, "mode": "Loop", "face": true } } } }));
    }
    call(&mut agent, "batch_run", json!({ "ops": ops }));
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
    );
    check(
        "a tick of 1,000 entities moving along a 2 km path",
        r["avg_ms"].as_f64().unwrap(),
        PATH_RIDERS_1000_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package PHY-5 (decision 0477): a 256 by 256 cell fluid field (one layer, 0.5 m cells,
/// 64 chunks) half a metre deep with eight raised stripes a metre deep, so every chunk flows;
/// and the same field as a still lake, whose chunks sleep. Measured on 4 cloud cores: moving
/// tick 3.3 ms, still tick 0.004 ms.
#[cfg(feature = "fluid")]
const FLUID_MOVING_MS: f64 = 6.0;
/// A still lake costs under 5% of a moving field (PHY-5's "Done when").
#[cfg(feature = "fluid")]
const FLUID_STILL_SHARE: f64 = 0.05;

#[cfg(feature = "fluid")]
#[test]
#[ignore = "timing: release builds only, see the file header"]
fn fluid_budgets() {
    let d = dir().join("fluid");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let mut tick = |name: &str, fills: Vec<Value>| {
        let scene = format!("{name}.scene.json");
        std::fs::write(
            d.join(&scene),
            r#"{"format":"marionette.scene","version":1,"entities":[]}"#,
        )
        .unwrap();
        call(
            &mut agent,
            "fluid_create",
            json!({ "scene": scene, "cells": [256, 256], "cell_mm": 500 }),
        );
        for mut input in fills {
            input["scene"] = json!(scene);
            input["mode"] = json!("fill");
            call(&mut agent, "fluid_edit", input);
        }
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
        );
        let s = call(&mut agent, "fluid_read", json!({ "scene": scene, "ticks": 360 }));
        assert_eq!(s["conserved"], json!(true), "{s}");
        (r["avg_ms"].as_f64().unwrap(), s["stepped"].as_u64().unwrap())
    };
    let lake = json!({ "kind": "water", "level": 0.5 });
    let mut fills = vec![lake.clone()];
    for i in 0..8 {
        let x0 = 16 * i;
        fills.push(json!({ "kind": "water", "level": 1.0, "rect": [x0, 0, x0 + 8, 128] }));
    }
    let (moving, stepped) = tick("moving", fills);
    assert_eq!(stepped, 64, "every chunk still flows after 6 seconds");
    let (still, stepped) = tick("still", vec![lake]);
    assert_eq!(stepped, 0, "a still lake sleeps");
    check(
        "a tick of a 256 by 256 fluid field, every chunk flowing",
        moving,
        FLUID_MOVING_MS,
    );
    println!(
        "still lake {still:.4} ms, {:.1}% of moving",
        still / moving * 100.0
    );
    assert!(
        still <= FLUID_STILL_SHARE * moving,
        "still {still} ms vs moving {moving} ms"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package PHY-15 (decision 0607): the moving tick on a round world, one field over the six
/// faces of a sphere (a strip of 630 by 105 cells of 0.5 m, 66,150 cells to the flat field's
/// 65,536), half a metre deep with raised stripes along the strip so every face flows. Its
/// first 120 ticks stay within 10% of the same strip as a flat field (PHY-15's "Cost";
/// measured on 4 cloud cores: 4.2 ms to 4.1). Later the round field costs more because its
/// water keeps moving round the faces where the flat strip's stops against its walls (the
/// same instructions a moving cell), so the usual window is held to the flat budget only.
#[cfg(feature = "fluid")]
const FLUID_ROUND_SHARE: f64 = 1.10;

#[cfg(feature = "fluid")]
#[test]
#[ignore = "timing: release builds only, see the file header"]
fn fluid_round_budgets() {
    let d = dir().join("fluid-round");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let strip = |round: Option<f64>| {
        let world = round.map_or(String::new(), |r| {
            format!(r#""RoundWorld":{{"radius_m":{},"face_cells":105}},"#, r as f32)
        });
        format!(
            r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"components":{{{world}"FluidField":{{"types":"","cells":{{"x":630,"z":105}},"cell_mm":500,"layers":1,"ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":1,"chunks":[]}}}}}}]}}"#
        )
    };
    for (name, round) in [
        ("strip", None),
        ("round", Some(52.5 / std::f64::consts::FRAC_PI_2)),
    ] {
        // A face side of 105 cells of 0.5 m is a quarter great circle of that radius.
        let scene = format!("{name}.scene.json");
        std::fs::write(d.join(&scene), strip(round)).unwrap();
        let mut fills = vec![json!({ "kind": "water", "level": 0.5 })];
        for i in 0..20 {
            let x0 = 16.0 * f64::from(i);
            fills.push(
                json!({ "kind": "water", "level": 1.0, "rect": [x0, 0.0, (x0 + 8.0).min(315.0), 52.5] }),
            );
        }
        for mut input in fills {
            input["scene"] = json!(scene);
            input["mode"] = json!("fill");
            call(&mut agent, "fluid_edit", input);
        }
    }
    let mut avg = |scene: &str, ticks: u64, warmup: u64| {
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": ticks, "warmup": warmup }),
        );
        r["avg_ms"].as_f64().unwrap()
    };
    // The two in turns, the quickest of each: another program on the machine slows one run, and
    // a single pair compared that run with a quiet one.
    let (mut flat_ms, mut round_ms) = (f64::MAX, f64::MAX);
    for _ in 0..3 {
        flat_ms = flat_ms.min(avg("strip.scene.json", 120, 0));
        round_ms = round_ms.min(avg("round.scene.json", 120, 0));
    }
    let late_ms = avg("round.scene.json", 300, 60);
    let s = call(
        &mut agent,
        "fluid_read",
        json!({ "scene": "round.scene.json", "ticks": 360 }),
    );
    assert_eq!(s["conserved"], json!(true), "{s}");
    println!(
        "first 120 ticks: round {round_ms:.3} ms vs the flat strip {flat_ms:.3} ms, {:.1}%",
        round_ms / flat_ms * 100.0
    );
    check(
        "a tick of a round world's fluid field, every face flowing",
        late_ms,
        FLUID_MOVING_MS,
    );
    assert!(
        round_ms <= FLUID_ROUND_SHARE * flat_ms,
        "round {round_ms} ms vs flat {flat_ms} ms"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package PHY-9 (decision 0481), decision 0719's reference size for fine tiles: 16 tiles of
/// 32 x 32 cells of 0.5 m around a focus, every tick, all moving (a dam break across them),
/// over a 64 x 64 coarse field of 8 m cells stepped every 4 ticks. The whole tick: measured
/// 2.0 ms on 4 cloud cores (tiles in parallel, a tile per job). Decision 0719 guessed 0.1 to
/// 0.3 ms; a moving cell costs about 0.25 us a core, as PHY-5 measured, so 18,500 cells
/// cannot be that cheap. Still tiles sleep and cost nothing.
#[cfg(feature = "fluid")]
const FLUID_FINE_16_MS: f64 = 3.0;

#[cfg(feature = "fluid")]
#[test]
#[ignore = "timing: release builds only, see the file header"]
fn fluid_fine_budgets() {
    let d = dir().join("fluid-fine");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = "fine.scene.json";
    let ops = vec![
        json!({ "op": "scene_create", "input": { "scene": scene } }),
        json!({ "op": "fluid_create", "input": { "scene": scene, "id": 1, "cells": [64, 64], "cell_mm": 8000, "every": 4 } }),
        json!({ "op": "component_set", "input": { "scene": scene, "id": 1, "component": "FluidFine",
            "value": { "ratio": 16, "tile_cells": 32, "radius": 23.0, "keep_ticks": 600, "tiles": [] } } }),
        json!({ "op": "fluid_edit", "input": { "scene": scene, "mode": "fill", "kind": "water", "level": 1.0 } }),
        // Focus at the corner of four tiles: 16 tiles lie within 23 m of it.
        json!({ "op": "entity_create", "input": { "scene": scene, "components": {
            "Transform": { "translation": { "x": 256.0, "y": 0, "z": 256.0 },
                "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
            "FluidFocus": { "field": 1, "radius": 0.0 } } } }),
    ];
    call(&mut agent, "batch_run", json!({ "ops": ops }));
    // The western half of the tiles' square 2 m higher: when the tiles open on the first tick
    // a dam break runs through all 16 of them for the whole timed run.
    call(
        &mut agent,
        "fluid_edit",
        json!({ "scene": scene, "mode": "fill", "kind": "water", "level": 3.0,
        "rect": [224.0, 224.0, 256.0, 288.0] }),
    );
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 300, "warmup": 1 }),
    );
    let s = call(&mut agent, "fluid_read", json!({ "scene": scene, "ticks": 301 }));
    assert_eq!(s["tiles"].as_array().map(Vec::len), Some(16), "{s}");
    assert_eq!(s["conserved"], json!(true), "{s}");
    check(
        "a tick with 16 fine tiles moving over a 64 x 64 coarse field",
        r["avg_ms"].as_f64().unwrap(),
        FLUID_FINE_16_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package WLD-10 (decision 0439): what drawing adds to a tick (building the surface meshes of
/// changed chunks, at most 32 chunks a tick at three levels each) on a 256 x 256 field of 2 m
/// cells stepped every 4 ticks with a dam break running through it: the tick with
/// `FluidSurface` minus the same tick without it.
#[cfg(feature = "fluid")]
const FLUID_SURFACE_MS: f64 = 1.0;

#[cfg(feature = "fluid")]
#[test]
#[ignore = "timing: release builds only, see the file header"]
fn fluid_surface_budgets() {
    let d = dir().join("fluid-surface");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let mut tick = |name: &str, surface: bool| {
        let scene = format!("{name}.scene.json");
        let mut ops = vec![
            json!({ "op": "scene_create", "input": { "scene": scene } }),
            json!({ "op": "fluid_create", "input": { "scene": scene, "id": 1, "cells": [256, 256], "cell_mm": 2000, "every": 4 } }),
            json!({ "op": "fluid_edit", "input": { "scene": scene, "mode": "fill", "kind": "water", "level": 1.0 } }),
            json!({ "op": "fluid_edit", "input": { "scene": scene, "mode": "fill", "kind": "water", "level": 3.0,
                "rect": [0.0, 0.0, 160.0, 512.0] } }),
        ];
        if surface {
            ops.push(json!({ "op": "component_set", "input": { "scene": scene, "id": 1, "component": "FluidSurface",
                "value": { "roughness": 0.06, "waves": 0.35, "fade_m": 0.8, "min_depth_mm": 2, "chunks_per_tick": 32 } } }));
        }
        call(&mut agent, "batch_run", json!({ "ops": ops }));
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 400, "warmup": 1 }),
        );
        r["avg_ms"].as_f64().unwrap()
    };
    let plain = tick("plain", false);
    let drawn = tick("drawn", true);
    println!("dam break on 256 x 256 cells: {plain:.3} ms a tick without a surface, {drawn:.3} ms with");
    check(
        "surface meshes of a 256 x 256 field in a dam break (tick with minus without)",
        (drawn - plain).max(0.0),
        FLUID_SURFACE_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package PHY-11 (decision 0483): a whole tick (physics, the fluid and the body pass) with 200
/// dynamic crates afloat in a 64 by 64 field of 0.25 m cells, waves still running from their
/// drop (measured 1.4 to 2.1 ms on 4 cores). The same crates marked `FluidIgnore` are printed
/// beside it.
const FLUID_BODIES_200_MS: f64 = 3.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn fluid_body_budgets() {
    let d = dir().join("fluid-bodies");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let mut tick = |name: &str, ignore: bool| {
        let scene = format!("{name}.scene.json");
        let mut ops = vec![
            json!({ "op": "scene_create", "input": { "scene": scene } }),
            json!({ "op": "resource_set", "input": { "scene": scene, "resource": "PhysicsSettings",
                "value": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } } }),
            json!({ "op": "fluid_create", "input": { "scene": scene, "cells": [64, 64], "cell_mm": 250 } }),
            json!({ "op": "fluid_edit", "input": { "scene": scene, "mode": "fill", "kind": "water", "level": 2.0 } }),
        ];
        for i in 0..200u32 {
            let (x, z) = (1.0 + (i % 14) as f32, 1.0 + (i / 14) as f32);
            let mut c = json!({
                "Transform": { "translation": { "x": x, "y": 2.5, "z": z },
                    "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
                "RigidBody": { "kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 0.0,
                    "gravity_scale": 1.0, "lock_rotations": false },
                "Collider": { "shape": { "Cuboid": { "half_extents": { "x": 0.25, "y": 0.25, "z": 0.25 } } },
                    "friction": 0.5, "restitution": 0.0, "density": 500.0, "sensor": false } });
            if ignore {
                c["FluidIgnore"] = json!({});
                c["RigidBody"]["gravity_scale"] = json!(0.0);
            }
            ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": c } }));
        }
        call(&mut agent, "batch_run", json!({ "ops": ops }));
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
        );
        r["avg_ms"].as_f64().unwrap()
    };
    let afloat = tick("afloat", false);
    let ignored = tick("ignored", true);
    println!("200 crates afloat {afloat:.3} ms, ignored {ignored:.3} ms");
    check("a tick with 200 crates afloat", afloat, FLUID_BODIES_200_MS);
    let _ = std::fs::remove_dir_all(&d);
}

/// Package PHY-6 (decision 0478): a whole physics tick with 1,000 and with 5,000 dynamic cubes
/// in towers (10 high, 1.02 m apart sideways, so towers touch nothing but their own cubes
/// and the floor). "Awake" has the sleep numbers off through `PhysicsTuning`, the worst case
/// of a pile that never settles; "settled" runs the default numbers, so the pile sleeps.
/// Measured on 4 cloud cores, release: 4.2 ms (1,000 awake), 22.4 ms (5,000 awake) and 5.3 ms
/// (5,000 asleep: the sleeping bodies still cost 1 microsecond each a tick in the per-entity
/// sync and write-back, which is the next thing to look at). Budgets are about twice that.
const PHYSICS_1000_AWAKE_MS: f64 = 8.0;
const PHYSICS_5000_AWAKE_MS: f64 = 45.0;
const PHYSICS_5000_SETTLED_MS: f64 = 10.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn physics_budgets() {
    let d = dir().join("physics-bodies");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let mut tick = |count: u32, awake: bool| {
        let scene = format!("pile{count}{}.scene.json", if awake { "a" } else { "s" });
        let mut ops = vec![
            json!({ "op": "scene_create", "input": { "scene": scene } }),
            json!({ "op": "resource_set", "input": { "scene": scene, "resource": "PhysicsSettings",
                "value": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } } }),
            json!({ "op": "entity_create", "input": { "scene": scene, "components": {
                "Transform": { "translation": { "x": 0, "y": -0.5, "z": 0 },
                    "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
                "RigidBody": { "kind": "Fixed", "linear_damping": 0.0, "angular_damping": 0.0,
                    "gravity_scale": 1.0, "lock_rotations": false },
                "Collider": { "shape": { "Cuboid": { "half_extents": { "x": 100, "y": 0.5, "z": 100 } } },
                    "friction": 0.6, "restitution": 0.0, "density": 1.0, "sensor": false } } } }),
        ];
        if awake {
            ops.push(
                json!({ "op": "resource_set", "input": { "scene": scene, "resource": "PhysicsTuning",
                "value": { "substeps": 4, "pgs_iterations": 1, "sleep_speed": 0.0, "sleep_spin": 0.0,
                           "sleep_time": 1.0e6 } } }),
            );
        }
        let columns = if count == 1000 { 10 } else { 25 };
        for i in 0..count {
            let (x, z, y) = (i % columns, (i / columns) % columns, i / (columns * columns));
            ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": {
                "Transform": { "translation": { "x": x as f32 * 1.02, "y": 0.5 + y as f32 * 1.01, "z": z as f32 * 1.02 },
                    "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
                "RigidBody": { "kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 0.0,
                    "gravity_scale": 1.0, "lock_rotations": false },
                "Collider": { "shape": { "Cuboid": { "half_extents": { "x": 0.5, "y": 0.5, "z": 0.5 } } },
                    "friction": 0.6, "restitution": 0.0, "density": 1.0, "sensor": false } } } }));
        }
        call(&mut agent, "batch_run", json!({ "ops": ops }));
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 120, "warmup": 600 }),
        );
        let seen = call(
            &mut agent,
            "observe_physics",
            json!({ "scene": scene, "ticks": 720 }),
        );
        println!(
            "{count} cubes {}: {:.3} ms a tick, awake {}, islands {}, pairs {}",
            if awake { "awake" } else { "settled" },
            r["avg_ms"].as_f64().unwrap(),
            seen["awake"],
            seen["islands"],
            seen["pairs"]
        );
        r["avg_ms"].as_f64().unwrap()
    };
    let (a1, a5, s5) = (tick(1000, true), tick(5000, true), tick(5000, false));
    check(
        "a tick with 1,000 cubes that never sleep",
        a1,
        PHYSICS_1000_AWAKE_MS,
    );
    check(
        "a tick with 5,000 cubes that never sleep",
        a5,
        PHYSICS_5000_AWAKE_MS,
    );
    check("a tick with 5,000 cubes asleep", s5, PHYSICS_5000_SETTLED_MS);
    let _ = std::fs::remove_dir_all(&d);
}

/// Package WLD-14 (decision 0423): a 256 by 256 weather field of 1 km cells, 16 rows a tick,
/// with six pressure centres (the built-in recipe), a whole tick. Measured 0.28 ms on 4 cloud
/// cores (0.18 ms without centres); the plan estimated 0.2 ms. Allocations per tick are those
/// of the same scene without `Weather`, plus at most 4 (the end of a pass).
#[cfg(feature = "weather")]
const WEATHER_256_MS: f64 = 0.4;

#[cfg(feature = "weather")]
#[test]
#[ignore = "timing: release builds only, see the file header"]
fn weather_budgets() {
    let d = dir().join("weather");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let mut run = |name: &str, weather: bool| {
        let scene = format!("{name}.scene.json");
        std::fs::write(
            d.join(&scene),
            r#"{"format":"marionette.scene","version":1,"entities":[]}"#,
        )
        .unwrap();
        if weather {
            call(
                &mut agent,
                "resource_set",
                json!({ "scene": scene, "resource": "Weather", "value": {
                    "cell_m": 1000, "size": { "x": 256, "z": 256 }, "origin": { "x": 0, "z": 0 },
                    "recipe": "", "seed": 3, "period": 16 } }),
            );
        }
        let r = call(
            &mut agent,
            "perf_sim",
            json!({ "scene": scene, "ticks": 1600, "warmup": 160 }),
        );
        (
            r["avg_ms"].as_f64().unwrap(),
            // Absent when the run allocated nothing, as an empty scene's ticks do.
            r["allocs_per_tick"].as_f64().unwrap_or(0.0),
        )
    };
    // Absent must mean none, not uncounted: this binary counts allocations.
    assert!(engine_host::alloc::stats().total_allocs > 0);
    let (ms, allocs) = run("weather", true);
    let (_, base) = run("none", false);
    check(
        "a tick of a 256 by 256 weather field, 16 rows a tick",
        ms,
        WEATHER_256_MS,
    );
    println!("allocations per tick {allocs:.3}, without weather {base:.3}");
    assert!(allocs <= base + 4.0, "{allocs} allocations a tick against {base}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Decision 0272: a tick of 10,000 children in chains of four under moving parents (measured
/// 1.3 ms).
const CHILDREN_10K_MS: f64 = 3.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn hierarchy_budgets() {
    let d = dir().join("children");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = "scenes/children.scene.json";
    let place = |parent: Option<u32>| {
        let mut v = json!({ "translation": { "x": 1, "y": 0, "z": 0 },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } });
        if let Some(p) = parent {
            v["parent"] = json!(p);
        }
        v
    };
    let mut ops = vec![json!({ "op": "scene_create", "input": { "scene": scene, "template": "basic" } })];
    for i in 0..2500u32 {
        let root = 100 + i * 5;
        ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "id": root, "components": {
            "Transform": place(None), "Position": { "x": i, "y": 0, "z": 0 }, "Velocity": { "x": 0, "y": 1, "z": 0 } } } }));
        for k in 1..5 {
            ops.push(
                json!({ "op": "entity_create", "input": { "scene": scene, "id": root + k, "components": {
                "ChildOf": place(Some(root + k - 1)) } } }),
            );
        }
    }
    call(&mut agent, "batch_run", json!({ "ops": ops }));
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
    );
    check(
        "10,000 children following 2,500 moving parents",
        r["avg_ms"].as_f64().unwrap(),
        CHILDREN_10K_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Decision 0475 (PHY-4): a tick of 400 tables, each a dynamic body made of five child
/// colliders, settling on a floor (2,000 parts; physics checks every part's `ChildOf` chain
/// once per tick). Measured 1.3 ms on a 4-core cloud container.
const TABLES_400_MS: f64 = 4.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn compound_body_budgets() {
    let d = dir().join("tables");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = "scenes/tables.scene.json";
    let v = |x: f32, y: f32, z: f32| json!({ "x": x, "y": y, "z": z });
    let place = |p: [f32; 3], parent: Option<u32>| {
        let mut t = json!({ "translation": v(p[0], p[1], p[2]),
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) });
        if let Some(id) = parent {
            t["parent"] = json!(id);
        }
        t
    };
    let cuboid = |x: f32, y: f32, z: f32| {
        json!({ "shape": { "Cuboid": { "half_extents": v(x, y, z) } }, "friction": 0.7,
                "restitution": 0, "density": 1, "sensor": false })
    };
    let mut ops = vec![
        json!({ "op": "scene_create", "input": { "scene": scene } }),
        json!({ "op": "resource_set", "input": { "scene": scene, "resource": "PhysicsSettings",
            "value": { "mode": "Dim3", "gravity": v(0.0, -9.81, 0.0) } } }),
        json!({ "op": "entity_create", "input": { "scene": scene, "id": 1, "components": {
            "Transform": place([0.0, -0.5, 0.0], None), "Collider": cuboid(60.0, 0.5, 60.0) } } }),
    ];
    for i in 0..400u32 {
        let id = 100 + i * 6;
        let (x, z) = ((i % 20) as f32 * 3.0 - 30.0, (i / 20) as f32 * 3.0 - 30.0);
        ops.push(
            json!({ "op": "entity_create", "input": { "scene": scene, "id": id, "components": {
            "Transform": place([x, 1.2, z], None),
            "RigidBody": { "kind": "Dynamic", "linear_damping": 0, "angular_damping": 0.05,
                           "gravity_scale": 1, "lock_rotations": false } } } }),
        );
        ops.push(
            json!({ "op": "entity_create", "input": { "scene": scene, "id": id + 1, "components": {
            "ChildOf": place([0.0, 0.0, 0.0], Some(id)), "Collider": cuboid(1.0, 0.05, 0.5) } } }),
        );
        for (k, (lx, lz)) in [(0.9, 0.4), (-0.9, 0.4), (0.9, -0.4), (-0.9, -0.4)]
            .into_iter()
            .enumerate()
        {
            ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "id": id + 2 + k as u32, "components": {
                "ChildOf": place([lx, -0.5, lz], Some(id)), "Collider": cuboid(0.05, 0.45, 0.05) } } }));
        }
    }
    call(&mut agent, "batch_run", json!({ "ops": ops }));
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
    );
    check(
        "400 tables of five child colliders settling",
        r["avg_ms"].as_f64().unwrap(),
        TABLES_400_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Package PHY-16 (decision 0627): what 1,000 standing houses of 21 pieces add to a tick in
/// which nothing changes, over the same 1,000 entities as plain fixed boxes (median of 300
/// ticks; the boxes take 0.27 ms, the engine's own cost of 1,000 bodies), and the tick that
/// frees 100 pieces (five houses brought down at once, the default cap of 64 a tick raised
/// to 100), median of 9 runs. Measured on 4 cloud cores: 0.001 ms added, 2.5 ms (9 ms while each freed piece's hull
/// read its model file; now from a game mesh stored at load).
const STRUCTURES_1000_ADDED_MS: f64 = 0.05;
const STRUCTURES_FREE_100_MS: f64 = 6.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn structure_budgets() {
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let place = |x: f32, z: f32| {
        json!({ "translation": { "x": x, "y": 0, "z": z },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let scene = |houses: u32, extra: Value| {
        let mut entities = vec![json!({ "id": 1, "components": { "Transform": place(0.0, 0.0),
            "Collider": { "shape": { "Cuboid": { "half_extents": { "x": 400, "y": 0.01, "z": 400 } } },
                "friction": 0.7, "restitution": 0, "density": 1, "sensor": false } } })];
        for k in 0..houses {
            let (x, z) = ((k % 40) as f32 * 10.0 - 200.0, (k / 40) as f32 * 10.0 - 125.0);
            entities.push(json!({ "id": 10 + k, "components": { "Transform": place(x, z),
                "Structure": { "pieces": "assets/house.structure.json", "stage": 3, "support": true } } }));
        }
        let mut resources =
            json!({ "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } });
        if let (Some(r), Some(e)) = (resources.as_object_mut(), extra.as_object()) {
            r.extend(e.clone());
        }
        json!({ "format": "marionette.scene", "version": 1, "resources": resources, "entities": entities })
            .to_string()
    };
    let sim = |text: &str| {
        let modules = std::sync::Arc::new(vec![
            Box::new(engine_physics::PhysicsModule) as Box<dyn engine_core::Module>
        ]);
        engine_core::Sim::with_modules(text, None, 1, modules, examples.clone())
            .unwrap_or_else(|e| panic!("{e}"))
    };
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let ticks = |s: &mut engine_core::Sim, n: usize| {
        (0..n)
            .map(|_| {
                let t = Instant::now();
                s.step();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect::<Vec<f64>>()
    };
    // The same 1,000 entities, each a plain fixed box instead of a house: what any 1,000
    // fixed bodies cost a tick. The houses must add nothing measurable to it.
    let houses = scene(1000, json!({}));
    let boxes = houses.replace(
        r#""Structure":{"pieces":"assets/house.structure.json","stage":3,"support":true}"#,
        r#""Collider":{"density":1,"friction":0.7,"restitution":0,"sensor":false,"shape":{"Cuboid":{"half_extents":{"x":3,"y":2,"z":3}}}}"#,
    );
    assert_ne!(houses, boxes);
    let mut plain = sim(&boxes);
    let mut many = sim(&houses);
    ticks(&mut plain, 30);
    ticks(&mut many, 30);
    let (a, b) = (median(ticks(&mut plain, 300)), median(ticks(&mut many, 300)));
    println!("a tick with 1,000 fixed boxes {a:.4} ms, with 1,000 standing houses {b:.4} ms");
    check(
        "1,000 standing houses over 1,000 fixed boxes",
        (b - a).max(0.0),
        STRUCTURES_1000_ADDED_MS,
    );
    let mut runs = Vec::new();
    for _ in 0..9 {
        let mut s = sim(&scene(
            5,
            json!({ "StructureLimits": { "freed_per_tick": 100, "freed_max": 512 } }),
        ));
        s.step();
        let list = (0..5)
            .map(|k| engine_physics::StructureRequest {
                structure: 10 + k,
                free: vec!["Foundation".into()],
                ..Default::default()
            })
            .collect();
        s.world
            .insert_resource(engine_physics::StructureRequests { list });
        // The tick that frees them: the structure pass spawns the bodies, the step builds them.
        let t = Instant::now();
        s.step();
        runs.push(t.elapsed().as_secs_f64() * 1000.0);
        let freed = s
            .world
            .query::<&engine_physics::StructurePiece>()
            .iter(&s.world)
            .count();
        assert_eq!(freed, 100, "five houses of 21 pieces, 100 a tick");
    }
    check(
        "the tick that frees 100 pieces",
        median(runs),
        STRUCTURES_FREE_100_MS,
    );
}

/// Decision 0473 (PHY-3): a tick of 50 cars driving circles on a floor, each a dynamic body
/// on four ray-cast wheels driven through `VehicleInput` (200 wheel rays a tick). Measured
/// 0.29 ms on a 4-core cloud container.
const VEHICLES_50_MS: f64 = 1.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn vehicle_budgets() {
    let d = dir().join("vehicles");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = "scenes/vehicles.scene.json";
    let v = |x: f32, y: f32, z: f32| json!({ "x": x, "y": y, "z": z });
    let place = |p: [f32; 3]| {
        json!({ "translation": v(p[0], p[1], p[2]),
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) })
    };
    let wheel = |x: f32, z: f32, front: bool| json!({ "position": v(x, -0.1, z), "radius": 0.35, "rest_length": 0.3, "steered": front, "driven": !front });
    let mut ops = vec![
        json!({ "op": "scene_create", "input": { "scene": scene } }),
        json!({ "op": "resource_set", "input": { "scene": scene, "resource": "PhysicsSettings",
            "value": { "mode": "Dim3", "gravity": v(0.0, -9.81, 0.0) } } }),
        json!({ "op": "entity_create", "input": { "scene": scene, "id": 1, "components": {
            "Transform": place([0.0, -0.5, 0.0]),
            "Collider": { "shape": { "Cuboid": { "half_extents": v(400.0, 0.5, 400.0) } }, "friction": 0.7,
                          "restitution": 0, "density": 1, "sensor": false } } } }),
    ];
    for i in 0..50u32 {
        let (x, z) = ((i % 10) as f32 * 40.0 - 180.0, (i / 10) as f32 * 40.0 - 80.0);
        ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "id": 100 + i, "components": {
            "Transform": place([x, 0.7, z]),
            "RigidBody": { "kind": "Dynamic", "linear_damping": 0.05, "angular_damping": 0.5,
                           "gravity_scale": 1, "lock_rotations": false },
            "Collider": { "shape": { "Cuboid": { "half_extents": v(0.9, 0.3, 2.0) } }, "friction": 0.7,
                          "restitution": 0, "density": 250, "sensor": false },
            "Vehicle": { "wheels": [wheel(-0.8, -1.3, true), wheel(0.8, -1.3, true), wheel(-0.8, 1.3, false), wheel(0.8, 1.3, false)],
                "engine_force": 1500.0, "brake_force": 6000.0, "max_steer": 25.0,
                "suspension_stiffness": 30.0, "suspension_damping": 4.0, "suspension_travel": 0.25,
                "grip": 2.0, "side_grip": 1.0, "throttle": "", "brake": "", "steer": "" },
            "VehicleInput": { "throttle": 0.5, "brake": 0.0, "steer": if i % 2 == 0 { 0.6 } else { -0.6 } } } } }));
    }
    call(&mut agent, "batch_run", json!({ "ops": ops }));
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 300, "warmup": 60 }),
    );
    check(
        "50 cars on ray-cast wheels driving circles",
        r["avg_ms"].as_f64().unwrap(),
        VEHICLES_50_MS,
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Decision 0352 (CORE-7): a tick with 10,000 tweens running (one `Position.x` each, an
/// elastic easing that yoyos without end), the whole step including the lookup of each target by
/// name and field path. Median of 200 ticks; measured 1.6 ms on a 4-core cloud machine.
const TWEENS_10K_MS: f64 = 4.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn tween_budgets() {
    let entities: Vec<Value> = (0..10_000u32)
        .map(|i| {
            json!({ "id": i + 1, "components": {
                "Position": { "x": 0.0, "y": 0.0, "z": 0.0 },
                "Tweens": { "list": [{ "path": "Position.x", "from": 0.0, "to": 100.0, "start": 0,
                    "length": 120, "ease": "ElasticInOut", "repeat": 0, "forever": true, "yoyo": true }] } } })
        })
        .collect();
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": entities });
    let mut sim = engine_core::Sim::from_text(&scene.to_string(), None, engine_core::default_registry(), 1)
        .unwrap_or_else(|e| panic!("{e}"));
    sim.run(30);
    let mut ms: Vec<f64> = (0..200)
        .map(|_| {
            let t = Instant::now();
            sim.step();
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    check(
        "a tick with 10,000 tweens running",
        ms[ms.len() / 2],
        TWEENS_10K_MS,
    );
}

/// Decision 0521: laying out 2,000 glyphs of screen text in real fonts (47 texts of 50
/// characters, 43 of them letters, wrapped and kerned, atlas warm), which is the CPU part of drawing them; the GPU
/// draws all font text of a frame in one call per run of layers. Measured 0.10 ms on a 4-core
/// cloud runner; the first frame also bakes the glyphs (printed, not judged).
const FONT_TEXT_2000_MS: f64 = 0.5;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn font_text_budgets() {
    use engine_render::assets::text::{Align, Fonts, TextParams};
    let mut fonts = Fonts::new();
    let chain = fonts.chain("builtin:sans", "", std::path::Path::new("."));
    let line = "Kerned text: AVATAR Wave, Tokyo. Привет κόσμε 1234";
    assert_eq!(line.chars().count(), 50);
    let p = TextParams {
        size: 18.0,
        width: 220.0,
        wrap: true,
        align: Align::Left,
        line_height: 1.0,
    };
    let frame = |fonts: &mut Fonts| {
        (0..47)
            .map(|_| fonts.layout(line, &chain, &p).glyphs.len())
            .sum::<usize>()
    };
    let cold = Instant::now();
    let glyphs = frame(&mut fonts); // bakes the Latin, Greek and Cyrillic blocks once
    println!(
        "first frame with baking: {:.1} ms",
        cold.elapsed().as_secs_f64() * 1000.0
    );
    assert!(glyphs >= 2000, "{glyphs} glyphs");
    let mut times: Vec<f64> = (0..200)
        .map(|_| {
            let t = Instant::now();
            std::hint::black_box(frame(&mut fonts));
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    check(
        "2,000 glyphs of font text laid out",
        times[times.len() / 2],
        FONT_TEXT_2000_MS,
    );
}

/// Decision 0410 (FRM-1): smooth motion between ticks for 10,000 moving models, median of 100
/// frames. The capture runs once per frame (before the frame's last tick); the blended extract
/// replaces the plain one, so its cost over the plain extract is what interpolation adds.
const INTERP_CAPTURE_10K_MS: f64 = 1.5;
const INTERP_EXTRA_10K_MS: f64 = 1.5;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn frame_interpolation_budgets() {
    use engine_render::pace::MotionHistory;
    let mut entities = Vec::with_capacity(10_000);
    for i in 0..10_000u32 {
        entities.push(json!({ "id": i + 1, "components": {
            "Model": { "asset": "primitive:cube" },
            "Position": { "x": i % 100, "y": 0, "z": i / 100 },
            "Velocity": { "x": 1, "y": 0, "z": 0 },
            "Transform": { "translation": { "x": 0, "y": 0, "z": 0 },
                "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } } } }));
    }
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "FrameInterpolation": { "on": true, "snap_distance": 5.0 } },
        "entities": entities });
    let mut sim = engine_core::Sim::from_text(&scene.to_string(), None, engine_core::default_registry(), 1)
        .unwrap_or_else(|e| panic!("{e}"));
    let mut history = MotionHistory::default();
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let (mut capture, mut plain, mut blended) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..100 {
        let t = Instant::now();
        history.capture(&sim.world);
        capture.push(t.elapsed().as_secs_f64() * 1000.0);
        sim.step();
        let t = Instant::now();
        std::hint::black_box(engine_render::extract::extract(&sim.world));
        plain.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        let f = engine_render::extract::extract_blended(&sim.world, 0.5, &history);
        blended.push(t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(f.meshes.len(), 10_000);
    }
    assert_eq!(history.len(), 10_000);
    let (plain, blended) = (median(plain), median(blended));
    println!("extract 10,000 models: plain {plain:.3} ms, blended {blended:.3} ms");
    check(
        "recording 10,000 moving models for smooth motion",
        median(capture),
        INTERP_CAPTURE_10K_MS,
    );
    check(
        "blending 10,000 moving models (over the plain extract)",
        (blended - plain).max(0.0),
        INTERP_EXTRA_10K_MS,
    );
}

/// Package FRM-4 (decision 0415): 1,000 lines of 16 points and 1,000 trails of about 60 points
/// turned into camera-facing ribbons by the quad draw hook (about 75,000 quads), and a tick that
/// records the places of those 1,000 trails. Measured 1.04 and 0.04 ms on 4 cloud cores.
const LINES_1000_DRAW_MS: f64 = 2.0;
const TRAILS_1000_TICK_MS: f64 = 0.2;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn line_budgets() {
    let d = dir().join("line");
    std::fs::create_dir_all(&d).unwrap();
    let mut agent = Agent::new(&d, false);
    let scene = "lines.scene.json";
    let white = json!({ "r": 1, "g": 1, "b": 1, "a": 1 });
    let mut ops = vec![json!({ "op": "scene_create", "input": { "scene": scene, "template": "empty" } })];
    for i in 0..1000u32 {
        let points: Vec<Value> = (0..16u32)
            .map(|k| {
                let a = f64::from(k) * 0.4;
                json!({ "x": a.cos() * (1.0 + f64::from(k) * 0.1), "y": f64::from(k) * 0.05, "z": a.sin() })
            })
            .collect();
        ops.push(json!({ "op": "entity_create", "input": { "scene": scene, "components": {
            "Transform": { "translation": { "x": f64::from(i % 50), "y": 0, "z": f64::from(i / 50) },
                "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
            "Line": { "points": points, "width": 0.05, "color": white, "end_color": white, "closed": false },
            "Trail": { "seconds": 1.0, "width": 0.05, "color": white, "end_color": white, "points": [] } } } }));
    }
    call(&mut agent, "batch_run", json!({ "ops": ops }));
    // The tick that records 1,000 trails, once full.
    let r = call(
        &mut agent,
        "perf_sim",
        json!({ "scene": scene, "ticks": 300, "warmup": 120 }),
    );
    let tick = r["avg_ms"].as_f64().unwrap();
    // The draw of the 1,000 lines and 1,000 trails: each trail is a line of up to 61 points.
    let mut sim = engine_agent::engine::load_file(&d.join(scene), scene, 1).unwrap();
    sim.run(90);
    let ctx = engine_core::spatial::QuadContext {
        alpha: 1.0,
        eye: [25.0, 10.0, 30.0],
    };
    let mut times = Vec::new();
    for _ in 0..20 {
        let mut out = Vec::new();
        let t = Instant::now();
        engine_line::line_hook(&sim.world, &ctx, &mut out);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(
            out[0].vertices.len() >= 4 * 15 * 1000,
            "{}",
            out[0].vertices.len()
        );
        std::hint::black_box(out);
    }
    times.sort_by(f64::total_cmp);
    check(
        "drawing 1,000 lines and 1,000 trails",
        times[times.len() / 2],
        LINES_1000_DRAW_MS,
    );
    check("a tick that records 1,000 trails", tick, TRAILS_1000_TICK_MS);
    let _ = std::fs::remove_dir_all(&d);
}

#[cfg(feature = "script")]
/// Rollback snapshots (decision 0567, roadmap NET-2) of a 1,000-entity scene (999 falling
/// physics cubes on a floor, one script): one checkpoint ([`engine_core::Sim::checkpoint`],
/// taken every tick a rollback game runs), median.
const ROLLBACK_CAPTURE_1K_MS: f64 = 1.0;
#[cfg(feature = "script")]
/// Restoring that snapshot ([`engine_core::Sim::rewind`]: the world, physics and
/// scripts built again from copies), median.
const ROLLBACK_RESTORE_1K_MS: f64 = 8.0;

#[cfg(feature = "script")]
fn rigid_body(kind: &str) -> Value {
    json!({ "kind": kind, "linear_damping": 0.0, "angular_damping": 0.0, "gravity_scale": 1.0, "lock_rotations": false })
}

#[cfg(feature = "script")]
fn collider(half: f64, half_y: f64) -> Value {
    json!({ "density": 1.0, "friction": 0.6, "restitution": 0.0, "sensor": false,
        "shape": { "Cuboid": { "half_extents": { "x": half, "y": half_y, "z": half } } } })
}

#[cfg(feature = "script")]
/// The scene of [`rollback_budgets`]: a floor and `n - 2` dynamic cubes in a grid above it,
/// and one entity with a script.
fn rollback_scene(n: u32) -> String {
    let mut entities = vec![json!({ "id": 1, "name": "floor", "components": {
        "Transform": { "translation": { "x": 0, "y": -0.5, "z": 0 },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
        "RigidBody": rigid_body("Fixed"),
        "Collider": collider(100.0, 0.5) } })];
    entities.push(json!({ "id": 2, "name": "ticker", "components": {
        "Transform": { "translation": { "x": 0, "y": 0, "z": 0 },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
        "Script": { "path": "ticker.ts" } } }));
    for i in 0..n.saturating_sub(2) {
        entities.push(json!({ "id": 3 + i, "components": {
            "Transform": { "translation": { "x": (i % 32) as f32 * 1.5 - 24.0, "y": 1.0 + (i / 1024) as f32 * 1.5,
                "z": ((i / 32) % 32) as f32 * 1.5 - 24.0 },
                "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
            "Model": { "asset": "primitive:cube" },
            "RigidBody": rigid_body("Dynamic"),
            "Velocity": { "x": 0, "y": 0, "z": 0 },
            "Collider": collider(0.5, 0.5) } }));
    }
    json!({ "format": "marionette.scene", "version": 1, "entities": entities, "resources": {} }).to_string()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

#[test]
#[cfg(feature = "script")]
#[ignore = "timing: release builds only, see the file header"]
fn rollback_budgets() {
    let d = dir().join("rollback");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("ticker.ts"),
        "export function update(self: Entity): void {\n  self.state.n = (self.state.n ?? 0) + 1;\n}\n",
    )
    .unwrap();
    let path = d.join("rollback.scene.json");
    std::fs::write(&path, rollback_scene(1000)).unwrap();
    let mut sim = engine_agent::engine::load_file(&path, "rollback.scene.json", 1).unwrap();
    sim.run(60);
    let (mut capture, mut restore, mut text_save, mut text_restore) = (vec![], vec![], vec![], vec![]);
    for _ in 0..30 {
        let t = Instant::now();
        let snap = sim.checkpoint();
        capture.push(t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(snap.entity_count(), 1000);
        sim.run(2);
        let t = Instant::now();
        sim.rewind(&snap).unwrap();
        restore.push(t.elapsed().as_secs_f64() * 1000.0);
        sim.run(3);
    }
    for _ in 0..10 {
        let t = Instant::now();
        let snap = sim.save_state();
        text_save.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        sim.restore(&snap).unwrap();
        text_restore.push(t.elapsed().as_secs_f64() * 1000.0);
        sim.run(1);
    }
    let mut steps = vec![];
    for _ in 0..30 {
        let t = Instant::now();
        sim.step();
        steps.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!(
        "rollback 1k: tick {:.3} ms; scene-text snapshot {:.3} ms, restore {:.3} ms (for comparison)",
        median(steps),
        median(text_save),
        median(text_restore)
    );
    check("rollback capture 1k", median(capture), ROLLBACK_CAPTURE_1K_MS);
    check("rollback restore 1k", median(restore), ROLLBACK_RESTORE_1K_MS);
}

/// Encoding 1,000 moving `Transform`s against their baselines (NET-11, decision 0583; the
/// snapshot budget of decision 0569 section 8 is 0.3 ms for 1,000 whole entities).
const FIELDS_TRANSFORM_1K_MS: f64 = 0.15;
/// Average bytes of one moving `Transform` against its baseline.
const FIELDS_TRANSFORM_BYTES: f64 = 15.0;

#[test]
#[ignore = "timing: release builds only, see the file header"]
fn replication_field_budgets() {
    use engine_core::spatial::{Quat, Transform, Vec3};
    use engine_net::fields::{ReplicatedType, ReplicationList};
    use engine_net::wire::{Reader, Writer};
    let registry = engine_core::default_registry();
    let codec = ReplicationList {
        types: vec![ReplicatedType {
            name: "Transform".into(),
            ..ReplicatedType::default()
        }],
    }
    .compile(&registry)
    .unwrap();
    // A crowd over 200 m square, each turned about its up axis, moving up to 6 m/s and
    // turning up to 90 degrees a second, seen at 20 snapshots a second.
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f32 / (1u64 << 53) as f32
    };
    let yaw = |a: f32| Quat {
        x: 0.0,
        y: (a * 0.5).sin(),
        z: 0.0,
        w: (a * 0.5).cos(),
    };
    let mut base = Vec::with_capacity(1000);
    let mut now = Vec::with_capacity(1000);
    for _ in 0..1000 {
        let (x, z, a) = (
            next() * 200.0 - 100.0,
            next() * 200.0 - 100.0,
            next() * std::f32::consts::TAU,
        );
        let t = Transform {
            translation: Vec3::new(x, 1.0, z),
            rotation: yaw(a),
            scale: Vec3::new(1.0, 1.0, 1.0),
        };
        let step = 6.0 / 20.0;
        let m = Transform {
            translation: Vec3::new(
                x + (next() - 0.5) * 2.0 * step,
                1.0,
                z + (next() - 0.5) * 2.0 * step,
            ),
            rotation: yaw(a + (next() - 0.5) * std::f32::consts::FRAC_PI_2 / 20.0 * 2.0),
            ..t
        };
        base.push(t);
        now.push(m);
    }
    let mut out = Writer::new();
    let mut times = vec![];
    for _ in 0..50 {
        out.buf.clear();
        let t = Instant::now();
        for (v, b) in now.iter().zip(&base) {
            codec.encode(0, v, Some(b), &mut out).unwrap();
        }
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let bytes = out.len() as f64 / 1000.0;
    let t = Instant::now();
    let mut r = Reader::new(&out.buf);
    for b in &base {
        codec.decode(&registry, 0, Some(b), &mut r).unwrap();
    }
    let decode = t.elapsed().as_secs_f64() * 1000.0;
    println!("replication fields: 1,000 moving transforms, {bytes:.2} bytes each; decoding {decode:.3} ms");
    assert!(
        bytes <= FIELDS_TRANSFORM_BYTES,
        "{bytes:.2} bytes per transform, budget {FIELDS_TRANSFORM_BYTES}"
    );
    check(
        "replication fields: encode 1k moving transforms",
        median(times),
        FIELDS_TRANSFORM_1K_MS,
    );
}

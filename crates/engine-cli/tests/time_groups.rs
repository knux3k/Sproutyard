//! Time groups (decision 0357, roadmap CORE-11): in a paused world, `WhilePaused` entities stay
//! alive. A scripted grip moves, a tracked `Hand` on it carries a paused box, and a character
//! on `WhilePaused` keeps walking, while everything else (another box, another character, the
//! ground) stays bit for bit as it was. Fast forward to 64 gives the same ticks as speed 1.
#![cfg(all(feature = "script", feature = "physics", feature = "anim", feature = "hands"))]

use engine_agent::engine::Engine;
use engine_core::Sim;
use engine_core::time::{TimeControl, TimeLimits, game_tick, speed};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const GROUND: u64 = 2;
const BOX: u64 = 3;
const STILL_BOX: u64 = 4;
const WALKER: u64 = 5;
const STILL_WALKER: u64 = 6;
const HAND: u64 = 10;
const GRIP: u64 = 20;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A project folder with the puppet model and the grip's script.
fn project(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-time-groups-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("assets")).unwrap();
    std::fs::create_dir_all(d.join("scripts")).unwrap();
    std::fs::copy(
        repo().join("examples/assets/puppet.glb"),
        d.join("assets/puppet.glb"),
    )
    .unwrap();
    // The grip slides along +x by 2 cm a tick and turns a little: a hand moved by code.
    std::fs::write(
        d.join("scripts/grip.ts"),
        "export function update(self: Entity): void {\n  \
         const t = self.get(\"Transform\")!;\n  \
         self.set(\"Transform\", { ...t, translation: { x: t.translation.x + 0.02, y: 1.0, z: 0.0 } });\n\
         }\n",
    )
    .unwrap();
    d
}

fn xform(p: [f64; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn body(id: u64, kind: &str, p: [f64; 3], h: [f64; 3], extra: Value) -> Value {
    let mut c = json!({
        "Transform": xform(p),
        "Collider": { "shape": { "Cuboid": { "half_extents": { "x": h[0], "y": h[1], "z": h[2] } } },
                      "friction": 0.6, "restitution": 0.0, "density": 1.0, "sensor": false },
        "RigidBody": { "kind": kind, "linear_damping": 0.0, "angular_damping": 0.5,
                       "gravity_scale": 1.0, "lock_rotations": false } });
    if let (Some(c), Some(e)) = (c.as_object_mut(), extra.as_object()) {
        c.extend(e.clone());
    }
    json!({ "id": id, "components": c })
}

fn walker(id: u64, x: f64, live: bool) -> Value {
    let mut c = json!({
        "Animator": { "layers": [{ "clip": "walk", "fade": 0.0, "looping": true, "speed": 1.0,
                                   "target_weight": 1.0, "time": 0.0, "weight": 1.0 }] },
        "Model": { "asset": "assets/puppet.glb" },
        "Transform": xform([x, 0.0, 3.0]) });
    if live {
        c["WhilePaused"] = json!({});
    }
    json!({ "id": id, "components": c })
}

/// The scene, paused from its first tick (`paused`), with time limits `limits`.
fn scene(paused: bool, scale: f64, limits: Option<f64>) -> String {
    let mut resources = json!({
        "FixedStep": { "dt": 0.016666668 },
        "PhysicsSettings": { "gravity": { "x": 0.0, "y": -9.81, "z": 0.0 }, "mode": "Dim3" },
        "TimeControl": { "paused": paused, "scale": scale, "paused_ticks": 0 } });
    if let Some(m) = limits {
        resources["TimeLimits"] = json!({ "max_scale": m });
    }
    json!({ "format": "marionette.scene", "version": 1, "resources": resources,
        "entities": [
            body(GROUND, "Fixed", [0.0, -0.5, 0.0], [20.0, 0.5, 20.0], json!({})),
            body(BOX, "Dynamic", [0.0, 0.25, 0.0], [0.25, 0.25, 0.25], json!({ "Grabbable": { "snap": false } })),
            body(STILL_BOX, "Dynamic", [3.0, 0.25, 0.0], [0.25, 0.25, 0.25], json!({ "Grabbable": { "snap": false } })),
            walker(WALKER, -2.0, true),
            walker(STILL_WALKER, 2.0, false),
            { "id": GRIP, "components": { "Transform": xform([0.0, 1.0, 0.0]),
                "Script": { "path": "scripts/grip.ts" }, "WhilePaused": {} } },
            { "id": HAND, "components": {
                "Hand": { "source": { "Tracked": { "follow": GRIP, "grip": "", "trigger": "" } },
                          "reach": 3.0, "strength": 8.0 },
                "HandCommand": { "grab": BOX, "release": false },
                "WhilePaused": {} } }
        ] })
    .to_string()
}

fn load(text: &str, dir: &Path) -> Sim {
    Engine::standard().load_text(text, None, 1, dir).unwrap()
}

fn components(sim: &mut Sim, id: u64) -> Value {
    let scene: Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    scene["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == json!(id))
        .map(|e| e["components"].clone())
        .unwrap()
}

fn x_of(c: &Value) -> f64 {
    c["Transform"]["translation"]["x"].as_f64().unwrap()
}

fn walk_time(c: &Value) -> f64 {
    c["Animator"]["layers"][0]["time"].as_f64().unwrap()
}

#[test]
fn a_live_hand_carries_a_paused_box_and_a_live_character_walks_while_the_rest_stands_still() {
    let dir = project("live");
    let mut sim = load(&scene(true, 1.0, None), &dir);
    sim.step();
    let before: Vec<Value> = [GROUND, STILL_BOX, STILL_WALKER]
        .iter()
        .map(|&id| components(&mut sim, id))
        .collect();
    let box_x = x_of(&components(&mut sim, BOX));
    for _ in 0..60 {
        sim.step();
    }
    // Paused the whole time: game time has not moved.
    assert_eq!(game_tick(&sim.world), 0);
    assert_eq!(sim.world.resource::<TimeControl>().paused_ticks, 61);
    // The box went with the grip, 2 cm a tick (60 ticks: 1.2 m).
    let held = components(&mut sim, BOX);
    assert!(held.get("Held").is_some(), "the box is held: {held}");
    let moved = x_of(&held) - box_x;
    assert!((moved - 1.2).abs() < 1e-3, "the box moved {moved} m");
    // The live character walked as far as in a world that never paused; the other did not
    // start.
    let mut running = load(&scene(false, 1.0, None), &dir);
    for _ in 0..61 {
        running.step();
    }
    let w = walk_time(&components(&mut sim, WALKER));
    assert!(w > 0.0);
    assert_eq!(w, walk_time(&components(&mut running, WALKER)));
    assert_eq!(
        components(&mut sim, WALKER)["Pose"],
        components(&mut running, WALKER)["Pose"]
    );
    assert_eq!(walk_time(&components(&mut sim, STILL_WALKER)), 0.0);
    // The rest of the paused world is the same, bit for bit.
    let after: Vec<Value> = [GROUND, STILL_BOX, STILL_WALKER]
        .iter()
        .map(|&id| components(&mut sim, id))
        .collect();
    assert_eq!(before, after);
    // The world runs again from where the hand put the box: physics placed its body.
    sim.world.resource_mut::<TimeControl>().paused = false;
    sim.step();
    sim.step();
    let resumed = x_of(&components(&mut sim, BOX));
    assert!(
        (resumed - (box_x + 1.2)).abs() < 0.1,
        "the box is at {resumed} after the pause"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_same_pause_twice_gives_the_same_hash() {
    let dir = project("twice");
    let run = || {
        let mut sim = load(&scene(true, 1.0, None), &dir);
        for _ in 0..40 {
            sim.step();
        }
        sim.world.resource_mut::<TimeControl>().paused = false;
        for _ in 0..40 {
            sim.step();
        }
        sim.state_hash()
    };
    assert_eq!(run(), run());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Steps one real-time loop the way the window does: `frames` frames of `frame` seconds, each
/// stopping once `share` seconds are spent (as `Pacer` does), with `slow` seconds of extra
/// work per tick standing in for a scene that cannot keep up. Returns the ticks run.
fn real_time(sim: &mut Sim, frames: u32, frame: f64, share: f64, slow: f64) -> u64 {
    let dt = 1.0 / 60.0;
    let limit = engine_core::time::FrameShare::new(share);
    let mut owed = 0.0;
    let mut ran = 0;
    for _ in 0..frames {
        owed = engine_core::time::accumulate(owed, frame, dt, &sim.world);
        let mut spent = 0.0;
        while owed >= dt {
            sim.step();
            ran += 1;
            owed -= dt;
            spent += slow;
            if limit.spent(spent, &sim.world) {
                owed %= dt;
            }
        }
    }
    ran
}

#[test]
fn speed_64_runs_the_same_ticks_on_a_fast_and_a_slow_machine() {
    let dir = project("fast");
    let text = scene(false, 64.0, Some(64.0));
    let mut fast = load(&text, &dir);
    let mut slow = load(&text, &dir);
    assert_eq!(speed(&fast.world), 64.0);
    // 30 frames at 60 Hz: a fast machine runs 64 ticks a frame; one whose ticks take 1 ms
    // stops at its 8 ms share, 8 or 9 ticks a frame.
    let fast_ticks = real_time(&mut fast, 30, 1.0 / 60.0, 0.008, 0.0);
    let slow_ticks = real_time(&mut slow, 30, 1.0 / 60.0, 0.008, 0.001);
    assert!(fast_ticks >= 30 * 63, "{fast_ticks}");
    assert!(slow_ticks < fast_ticks / 4, "{slow_ticks}");
    // The slow machine catches up tick for tick: the same hash at the same tick.
    while slow.tick() < fast.tick() {
        slow.step();
    }
    assert_eq!(slow.state_hash(), fast.state_hash());
    // Without `TimeLimits` the same scale stops at 8.
    let capped = load(&scene(false, 64.0, None), &dir);
    assert_eq!(speed(&capped.world), 8.0);
    assert!(capped.world.get_resource::<TimeLimits>().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

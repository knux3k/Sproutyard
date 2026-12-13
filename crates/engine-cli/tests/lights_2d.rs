//! Package TWO-3 (decisions 0444 and 0445): the lantern scenes pass with their reference
//! images (shadows on and off), 2D lights change nothing a tick computes, and a tile map's
//! solid cells reach the frame as occluder edges.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent.call(op, input).unwrap_or_else(|e| panic!("{op}: {e}"))
}

#[test]
fn the_lantern_scenarios_pass_and_repeat() {
    for path in [
        "examples/lantern-2d.test.json",
        "examples/lantern-2d-open.test.json",
    ] {
        let mut hashes = Vec::new();
        for _ in 0..2 {
            let mut agent = Agent::new(root(), false);
            let out = agent.call("test_run", json!({ "path": path })).unwrap();
            assert_eq!(out["failed"], 0, "{path}: {out}");
            hashes.push(out["results"][0]["state_hash"].clone());
        }
        assert_eq!(hashes[0], hashes[1], "{path}");
    }
}

/// The 2D light components are read by the renderer only: removing them before the first
/// tick, or after 29 of 30, leaves the same state hash.
#[test]
fn lights_and_occluders_change_nothing_a_tick_computes() {
    let scene = "examples/lantern-2d.scene.json";
    let text = std::fs::read_to_string(root().join(scene)).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    let mut parts: Vec<(u64, &str)> = Vec::new();
    for e in file["entities"].as_array().unwrap() {
        for c in ["Light2d", "Occluder2d", "SpriteNormal"] {
            if e["components"].get(c).is_some() {
                parts.push((e["id"].as_u64().unwrap(), c));
            }
        }
    }
    assert_eq!(parts.len(), 4, "two lights, the crate's outline and normal map");
    let mut agent = Agent::new(root(), false);
    let strip = |agent: &mut Agent, session: &str| {
        for (id, c) in &parts {
            call(
                agent,
                "component_remove",
                json!({ "session": session, "id": id, "component": c }),
            );
        }
    };
    let s = call(&mut agent, "session_start", json!({ "scene": scene, "seed": 1 }));
    let without = s["session"].as_str().unwrap().to_string();
    strip(&mut agent, &without);
    let a = call(
        &mut agent,
        "session_step",
        json!({ "session": without, "ticks": 30 }),
    );
    let s = call(
        &mut agent,
        "session_start",
        json!({ "scene": scene, "seed": 1, "ticks": 29 }),
    );
    let with = s["session"].as_str().unwrap().to_string();
    strip(&mut agent, &with);
    let b = call(&mut agent, "session_step", json!({ "session": with, "ticks": 1 }));
    assert_eq!(a["state_hash"], b["state_hash"], "{a} {b}");
}

/// The tile map hands its wall outline to the frame through the occluder hook: the
/// lantern room's 20 x 12 map has its outer ring and four inner blocks.
#[test]
fn tile_walls_reach_the_frame_as_edges() {
    let engine = engine_agent::engine::Engine::standard();
    let text = std::fs::read_to_string(root().join("examples/lantern-2d.scene.json")).unwrap();
    let sim = engine
        .load_text(&text, None, 1, &root().join("examples"))
        .unwrap_or_else(|e| panic!("{e}"));
    let frame = engine_render::extract::extract(&sim.world);
    let l = frame.light2d.expect("Darkness2d is set");
    assert_eq!(l.lights.len(), 2);
    assert_eq!(l.segments.len(), 4, "the crate's closed outline");
    let edges: usize = l.shared.iter().map(|s| s.len()).sum();
    // Outer room: 4 outside and 4 inside sides; blocks of 2x2, 1x3, 4x1, 2x1: 4 sides each.
    assert_eq!(edges, 8 + 4 * 4, "{edges}");
    // Hiding the map takes its edges away.
    let mut sim = sim;
    let map = sim
        .world
        .query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>()
        .iter(&sim.world)
        .find(|(_, id)| id.0 == 2)
        .map(|(e, _)| e)
        .unwrap();
    sim.world.entity_mut(map).insert(engine_core::spatial::Hidden);
    let frame = engine_render::extract::extract(&sim.world);
    assert!(frame.light2d.unwrap().shared.is_empty());
}

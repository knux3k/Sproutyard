//! Rollback play (decisions 0566 to 0568, roadmap NET-2) on the two-player example
//! `examples/duel.scene.json`: scripted fighters, run over a simulated bad link through the
//! operation table, and the cheap snapshots underneath.
#![cfg(all(feature = "script", feature = "netplay"))]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input)
        .unwrap_or_else(|e| panic!("{op} failed: {e}"))
}

/// The duel's actions as they travel (each player's own; the scene's action map is for two
/// players on one keyboard).
fn duel(ticks: u64, seed: u64) -> Value {
    json!({ "scene": "duel.scene.json", "mode": "rollback", "players": 2, "ticks": ticks, "seed": seed,
        "actions": ["move_x", "jump", "attack"], "input_change": 0.04, "hash_interval": 60,
        "link": { "latency_ms": 120.0, "jitter_ms": 10.0, "loss": 0.02, "duplicate": 0.0 } })
}

#[test]
fn duel_over_120ms_and_2pct_loss_agrees_on_every_confirmed_hash() {
    let mut a = Agent::new(examples(), true);
    let r = call(&mut a, "net_simulate", duel(3_600, 4));
    assert_eq!(r["all_equal"], true, "{r}");
    assert_eq!(r["desyncs"], json!([]), "{r}");
    // Both players compare every minute's 60 hashes, give or take the edges.
    assert!(r["hash_checks"].as_u64().unwrap() >= 2 * 58, "{r}");
    let rb = &r["rollback"];
    assert!(rb["rollbacks_per_second"].as_f64().unwrap() > 1.0, "{rb}");
    assert!(rb["max_depth"].as_u64().unwrap() <= 12, "{rb}");
    assert_eq!(
        rb["warnings"],
        Value::Null,
        "the fighters keep no module state: {rb}"
    );
}

#[test]
fn a_script_with_module_state_is_reported() {
    let d = std::env::temp_dir().join(format!("sproutyard-rollback-{}", std::process::id()));
    std::fs::create_dir_all(d.join("scripts")).unwrap();
    for f in ["duel.scene.json", "duel.actions.json"] {
        std::fs::copy(examples().join(f), d.join(f)).unwrap();
    }
    let fighter = std::fs::read_to_string(examples().join("scripts/duel-fighter.ts")).unwrap();
    // A counter in a top-level `let`: a restore starts the file again and loses it.
    let hidden = format!(
        "let swings = 0;\n{}",
        fighter.replace("s.cool = COOLDOWN;", "s.cool = COOLDOWN;\n    swings += 1;")
    );
    std::fs::write(d.join("scripts/duel-fighter.ts"), hidden).unwrap();
    let mut a = Agent::new(&d, true);
    let r = call(&mut a, "net_simulate", duel(300, 4));
    let warnings = r["rollback"]["warnings"].as_array().cloned().unwrap_or_default();
    assert!(
        warnings.iter().any(|w| w.as_str().unwrap().contains("swings")),
        "{r}"
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_capture_restored_runs_on_exactly_like_the_uninterrupted_run() {
    let engine = engine_agent::Engine::standard();
    let path = examples().join("duel.scene.json");
    let load = || engine.load_file(&path, "duel.scene.json", 9).unwrap();
    let press = |sim: &mut engine_core::Sim, t: u64| {
        // Both fighters close in, swing now and then, and fighter 0 jumps.
        let v = |on: bool| if on { 1.0 } else { 0.0 };
        let mut xs = [0.0f32; 2];
        let mut q = sim
            .world
            .query::<(&engine_core::scene::SceneId, &engine_core::builtin::Position)>();
        for (id, p) in q.iter(&sim.world) {
            if let Some(x) = xs.get_mut(id.0 as usize - 1) {
                *x = p.x;
            }
        }
        let toward = (xs[1] - xs[0]).signum();
        let events: Vec<engine_input::InputEvent> = [
            ("p0.move_x", toward * v(t % 40 < 30)),
            ("p1.move_x", -toward * v(t % 30 < 20)),
            ("p0.attack", v(t.is_multiple_of(5))),
            ("p1.attack", v(t.is_multiple_of(7))),
            ("p0.jump", v(t.is_multiple_of(50))),
        ]
        .into_iter()
        .map(|(a, value)| engine_input::InputEvent {
            tick: sim.tick(),
            input: None,
            action: Some(a.into()),
            value,
            ..engine_input::InputEvent::default()
        })
        .collect();
        engine_input::feed(&mut sim.world, &events).unwrap();
    };
    let mut straight = load();
    let mut rolled = load();
    let mut snaps = Vec::new();
    for t in 0..240 {
        snaps.push(rolled.checkpoint());
        press(&mut straight, t);
        straight.step();
        press(&mut rolled, t);
        rolled.step();
        // Every 8 ticks, go back 8 and run them again: as a rollback does.
        if t % 8 == 7 {
            let back = &snaps[snaps.len() - 8];
            rolled.rewind(back).unwrap();
            for r in (t - 7)..=t {
                press(&mut rolled, r);
                rolled.step();
            }
        }
        assert_eq!(rolled.tick(), straight.tick());
    }
    assert_eq!(rolled.state_hash(), straight.state_hash());
    // The capture's own hash is the sim's at capture time.
    let c = straight.checkpoint();
    assert_eq!(c.state_hash(straight.registry()), straight.state_hash());
    // And the hits counted: the fight happened.
    let hits: u64 = straight
        .events()
        .events
        .iter()
        .filter(|e| e.kind == "hit")
        .count() as u64;
    assert!(hits > 0, "no hit in 240 ticks");
}

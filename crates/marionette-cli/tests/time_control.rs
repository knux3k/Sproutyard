//! Time control (decision 0340) on `examples/time-control.scene.json`: a falling ball, a
//! game script with a one-second bell, and a `WhilePaused` menu script that pauses and
//! resumes on the "pause" action. Pause pressed at tick 29 holds from tick 30; pressed again at
//! tick 129 it ends after tick 129, so ticks 30 to 129 (100 ticks) are paused.
#![cfg(all(feature = "script", feature = "physics", feature = "netplay"))]

use marionette_agent::{Agent, engine};
use marionette_core::Sim;
use marionette_core::time::{TimeControl, game_tick};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/time-control.scene.json";
const BALL: u64 = 4;
const GAME: u64 = 5;
const MENU: u64 = 6;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load() -> Sim {
    engine::load_file(&root().join(SCENE), SCENE, 1).unwrap()
}

/// Presses and releases the pause key at `tick`.
fn press_pause(sim: &mut Sim, tick: u64) {
    engine::queue_live(sim, tick, "key:KeyP", false, 1.0).unwrap();
    engine::queue_live(sim, tick + 1, "key:KeyP", false, 0.0).unwrap();
}

/// Runs until the sim's tick counter is `tick`.
fn run_to(sim: &mut Sim, tick: u64) {
    while sim.tick() < tick {
        sim.step();
    }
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

fn script_state(sim: &mut Sim, id: u64) -> Value {
    let c = components(sim, id);
    serde_json::from_str(c["ScriptState"]["data"].as_str().unwrap()).unwrap()
}

fn paused_run() -> Sim {
    let mut sim = load();
    press_pause(&mut sim, 29);
    press_pause(&mut sim, 129);
    sim
}

#[test]
fn a_pause_freezes_play_and_game_timers_while_the_menu_keeps_running() {
    let mut sim = paused_run();
    run_to(&mut sim, 30);
    let ball = components(&mut sim, BALL)["Transform"].clone();
    let game = script_state(&mut sim, GAME);
    let menu = script_state(&mut sim, MENU);
    assert!(sim.world.resource::<TimeControl>().paused);
    run_to(&mut sim, 130);
    // 100 paused ticks: the ball has not moved, the game's timers stood still.
    assert_eq!(components(&mut sim, BALL)["Transform"], ball);
    assert_eq!(script_state(&mut sim, GAME), game);
    assert_eq!(sim.world.resource::<TimeControl>().paused_ticks, 100);
    assert!(!sim.world.resource::<TimeControl>().paused);
    assert_eq!(game_tick(&sim.world), 30);
    // The menu's own 0.25 s timer kept firing (every 15 ticks: 6 or 7 times in 100 ticks).
    let blinks = |v: &Value| v["blinks"].as_u64().unwrap();
    let during = blinks(&script_state(&mut sim, MENU)) - blinks(&menu);
    assert!((6..=7).contains(&during), "{during}");
    // The 1 s bell, set at game tick 0 and 0.5 s before the pause, rings 0.5 s of game time
    // (30 ticks) after the pause ends at tick 130: during tick 160.
    run_to(&mut sim, 160);
    assert_eq!(script_state(&mut sim, GAME)["rang"], json!(-1));
    run_to(&mut sim, 161);
    assert_eq!(script_state(&mut sim, GAME)["rang"], json!(60));
}

#[test]
fn after_the_same_game_ticks_a_paused_run_agrees_with_an_unpaused_one() {
    let mut paused = paused_run();
    run_to(&mut paused, 400);
    let mut plain = load();
    run_to(&mut plain, 300);
    assert_eq!(game_tick(&paused.world), 300);
    for id in [BALL, GAME] {
        assert_eq!(
            components(&mut paused, id),
            components(&mut plain, id),
            "entity {id}"
        );
    }
    // The ball fell and landed meanwhile, so the comparison covers physics.
    let y = components(&mut plain, BALL)["Transform"]["translation"]["y"]
        .as_f64()
        .unwrap();
    assert!(y < 1.0, "{y}");
}

#[test]
fn a_game_saved_while_paused_loads_paused() {
    let mut sim = paused_run();
    run_to(&mut sim, 80);
    let snap = sim.save_state();
    let mut loaded = load();
    loaded.restore(&snap).unwrap();
    let ball = components(&mut loaded, BALL)["Transform"].clone();
    run_to(&mut loaded, 90);
    assert!(loaded.world.resource::<TimeControl>().paused);
    assert_eq!(loaded.world.resource::<TimeControl>().paused_ticks, 60);
    assert_eq!(components(&mut loaded, BALL)["Transform"], ball);
}

#[test]
fn lockstep_peers_stay_equal_when_players_pause() {
    let mut a = Agent::new(root(), false);
    let report = a
        .call(
            "net_simulate",
            json!({ "scene": SCENE, "players": 2, "ticks": 600, "actions": ["pause"], "input_change": 0.02 }),
        )
        .unwrap();
    assert_eq!(report["all_equal"], json!(true), "{report}");
}

//! Slow systems (decisions 0355 and 0356) on `examples/slow-systems.scene.json`: a script that
//! grows 100,000 field cells every two seconds of game time and one that trades between 3,000
//! towns every second, under a budget both cannot fit in one tick, with a pause menu. Then a
//! module's slow system over 100,000 units that does its slices on the job pool.
#![cfg(all(feature = "script", feature = "netplay"))]

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_agent::engine::{self, Engine};
use engine_core::Sim;
use engine_core::slow::{SlowCursors, SlowRegistry, SlowSystem};
use engine_core::time::{TimeControl, accumulate, game_tick};
use engine_jobs::Jobs;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/slow-systems.scene.json";
const FIELDS: u64 = 1;
const TOWNS: u64 = 2;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load() -> Sim {
    engine::load_file(&root().join(SCENE), SCENE, 1).unwrap()
}

fn state(sim: &mut Sim, id: u64) -> Value {
    let scene: Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    let e = scene["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == json!(id))
        .unwrap();
    serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap()
}

/// Runs a real-time loop at `scale` (60 Hz frames, as the window does) until game time reaches
/// `game`, pressing pause at the tick counter values in `presses`.
fn play(scale: f32, game: u64, presses: &[u64]) -> Sim {
    let mut sim = load();
    sim.world.resource_mut::<TimeControl>().scale = scale;
    for &t in presses {
        engine::queue_live(&mut sim, t, "key:KeyP", false, 1.0).unwrap();
        engine::queue_live(&mut sim, t + 1, "key:KeyP", false, 0.0).unwrap();
    }
    let dt = f64::from(engine_core::builtin::DEFAULT_DT);
    let mut owed = 0.0;
    while game_tick(&sim.world) < game || sim.world.resource::<TimeControl>().paused {
        owed = accumulate(owed, 1.0 / 60.0, dt, &sim.world);
        while owed >= dt && (game_tick(&sim.world) < game || sim.world.resource::<TimeControl>().paused) {
            owed -= dt;
            sim.step();
        }
    }
    sim
}

#[test]
fn each_cell_once_per_pass_at_every_speed_and_across_a_pause() {
    // 1,200 ticks of game time are ten passes of the fields (two seconds each); the budget
    // makes the fields and the towns take turns, so a pass may end a tick late.
    let plain = play(1.0, 1200, &[]);
    for (scale, presses) in [
        (0.5, &[100u64, 160][..]),
        (1.0, &[400, 700][..]),
        (8.0, &[30, 60][..]),
    ] {
        let mut sim = play(scale, 1200, presses);
        assert_eq!(game_tick(&sim.world), 1200, "scale {scale}");
        let f = state(&mut sim, FIELDS);
        assert_eq!(
            f["gaps"],
            Value::Null,
            "scale {scale}: a slice left a gap or overlapped"
        );
        assert!(f["passes"].as_u64().unwrap() >= 9, "scale {scale}: {f}");
        // Paused or not, at any speed: the same work at the same game tick.
        let mut plain = play(1.0, 1200, &[]);
        assert_eq!(f, state(&mut plain, FIELDS), "scale {scale}");
        assert_eq!(state(&mut sim, TOWNS), state(&mut plain, TOWNS), "scale {scale}");
        let cursors = |s: &Sim| s.world.resource::<SlowCursors>().list.clone();
        assert_eq!(cursors(&sim), cursors(&plain), "scale {scale}");
    }
    // The budget (850) is below both slices together (834 + 50): they took turns.
    let waited: Vec<u64> = plain
        .world
        .resource::<SlowCursors>()
        .list
        .iter()
        .map(|c| c.waited)
        .collect();
    assert!(waited.iter().all(|&w| w > 0), "{waited:?}");
}

#[test]
fn a_restored_save_goes_on_as_if_never_saved() {
    let mut straight = load();
    straight.run(500);
    let mut first = load();
    first.run(250);
    let snap = first.save_state();
    let mut second = load();
    second.restore(&snap).unwrap();
    second.run(250);
    assert_eq!(second.state_hash(), straight.state_hash());
    assert_eq!(state(&mut second, FIELDS)["gaps"], Value::Null);
}

#[test]
fn a_world_without_slow_systems_hashes_as_before() {
    // The drift scene's pinned hash (CLAUDE.md) holds with the scheduler in the schedule.
    let mut sim = engine::load_file(&root().join("examples/drift.scene.json"), "drift", 1).unwrap();
    sim.run(1000);
    assert_eq!(
        sim.state_hash(),
        "7441258fdf64141911d44e0608c48498897564168684fdd86cd244e149926558"
    );
    assert!(sim.world.get_resource::<SlowCursors>().is_none());
}

/// A module's slow system: 100,000 cells, a pass every 40 ticks, each slice summed on the job
/// pool into a hashed resource.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
struct CellTotal {
    sum: u64,
    units: u64,
}

const CELLS: u64 = 100_000;

fn cells(_: &World) -> u64 {
    CELLS
}

fn grow(world: &mut World, from: u64, to: u64) {
    // Each chunk's sum is computed on any thread; folding them in range order keeps the
    // result the same on one thread and on four.
    let parts = world
        .resource::<Jobs>()
        .map_chunks((to - from) as usize, 1024, |r| {
            r.map(|i| {
                let c = from + i as u64;
                c.wrapping_mul(2_654_435_761) ^ (c >> 3)
            })
            .fold(0u64, u64::wrapping_add)
        });
    let mut total = world.resource_mut::<CellTotal>();
    for p in parts {
        total.sum = total.sum.rotate_left(1) ^ p;
    }
    total.units += to - from;
}

struct Cells;

impl engine_core::Module for Cells {
    fn name(&self) -> &'static str {
        "test-cells"
    }
    fn register(&self, registry: &mut engine_core::Registry) {
        registry.register_resource::<CellTotal>();
    }
    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        if !world.contains_resource::<CellTotal>() {
            world.insert_resource(CellTotal::default());
        }
        SlowRegistry::add(
            world,
            SlowSystem {
                name: "cells",
                period: 40,
                units: cells,
                run: grow,
            },
        )
        .map_err(|e| engine_core::Errors(vec![engine_core::Diagnostic::error("test", e)]))
    }
}

#[test]
fn a_module_slow_system_on_the_job_pool_hashes_the_same_on_one_and_four_threads() {
    let game = Engine::builder().module(Cells).build().unwrap();
    let run = |threads: usize| {
        let mut sim = game.load_file(&root().join(SCENE), SCENE, 1).unwrap();
        sim.world.insert_resource(Jobs::with_threads(threads));
        sim.run(400);
        let total = sim.world.resource::<CellTotal>().clone();
        (sim.state_hash(), total)
    };
    let (one, total) = run(1);
    let (four, _) = run(4);
    assert_eq!(one, four, "same on 1 and 4 threads");
    // Its slice (2,500) is over the budget alone, so it runs only when it comes first and
    // catches up then: about one tick in three, yet no unit is skipped or done twice.
    let game = Engine::builder().module(Cells).build().unwrap();
    let mut sim = game.load_file(&root().join(SCENE), SCENE, 1).unwrap();
    sim.run(400);
    let list = &sim.world.resource::<SlowCursors>().list;
    let c = list.iter().find(|c| c.name == "cells").unwrap();
    assert!(c.waited > 0, "{c:?}");
    assert_eq!(total.units % CELLS, c.done, "{total:?} {c:?}");
    assert!(total.units / CELLS >= 3, "{total:?}");
}

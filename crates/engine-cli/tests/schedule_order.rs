//! A game's own system must not move the engine's systems (decision 0889). bevy orders
//! systems that have no constraint between them by the shape of the whole graph, so before
//! the engine's sets one unrelated game system reordered the engine's own work (fluid moved
//! after the built-in motion and the crowds in `Stage::Logic`, the ask module after the first
//! widget system in `Stage::Input`). Here the standard engine and the same engine with game
//! modules run the same scenes: the engine's systems run in the order they ran before the
//! sets, the state hashes agree, and the game's systems run where the rules put them.
#![cfg(all(
    feature = "terrain",
    feature = "physics",
    feature = "nav",
    feature = "fluid",
    feature = "scatter",
    feature = "xr",
    feature = "ask",
    feature = "console",
    feature = "jobs-ts",
    feature = "line",
    feature = "path",
    feature = "timeline",
    feature = "tilemap"
))]

use bevy_ecs::prelude::*;
use engine_agent::engine::Engine;
use engine_core::Sim;
use engine_core::module::{Module, Stage};
use engine_core::sets::{EffectsSet, LogicSet};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The run order of this build's engine (every engine feature) before the sets existed,
/// recorded from main at 809555a: names are `module:stage#n` in run order.
const TODAY: &str = "core:other#1 core:other#2 input:input#1 input:input#2 input:input#3 \
settings:input#1 settings:input#2 ask:input#1 ui3d:input#1 ui3d:input#2 ui3d:input#3 \
ui3d:input#4 console:input#1 core:other#3 script:script#1 core:other#4 core:other#5 \
script:other#1 core:logic#1 physics:logic#1 physics:logic#2 xr:logic#1 hands:logic#1 \
hands:logic#2 hands:logic#3 xr:logic#2 ui3d:logic#1 jobs:logic#1 nav:logic#1 path:logic#1 \
timeline:logic#1 tilemap:logic#1 gridmap:logic#1 terrain:logic#1 fluid:logic#1 \
fluid:logic#2 fluid:logic#3 fluid:logic#4 core:logic#2 core:logic#3 core:logic#4 \
core:logic#5 core:logic#6 core:logic#7 core:logic#8 crowd:logic#1 core:logic#9 \
core:other#6 physics:physics#1 core:other#7 core:other#8 audio:effects#1 audio:effects#2 \
anim:effects#1 anim:effects#2 anim:effects#3 xr:effects#1 line:effects#1 nav:effects#1 scatter:effects#1 \
core:effects#1 xr:other#1 hands:other#1 hands:other#2 hands:other#3 xr:other#2 \
physics:other#1 core:other#9 anim:other#1 anim:other#2 xr:other#3 ui3d:other#1 \
core:end#1 terrain:end#1 core:end#2 core:end#3";

/// A game module with systems that touch nothing: one with no place, one before terrain,
/// one in `Stage::Effects` with no place.
struct Idle;

fn idle() {}
fn early() {}
fn late_effect() {}

impl Module for Idle {
    fn name(&self) -> &'static str {
        "idle_game"
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(idle.in_set(Stage::Logic));
        schedule.add_systems(early.in_set(Stage::Logic).before(LogicSet::Terrain));
        schedule.add_systems(late_effect.in_set(Stage::Effects));
    }
}

/// A second game module, so the game's own systems are more than one module's.
struct Busy;

fn busy(mut n: Local<u32>) {
    *n += 1;
}

impl Module for Busy {
    fn name(&self) -> &'static str {
        "busy_game"
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems((busy.in_set(Stage::Logic), late_effect.after(EffectsSet::Audio)));
    }
}

fn run(engine: &Engine, scene: &str, ticks: u64) -> Sim {
    let mut sim = engine.load_file(&root().join(scene), scene, 1).unwrap();
    sim.run(ticks);
    sim
}

/// The run order without the game's own systems.
fn engine_order(sim: &Sim) -> Vec<String> {
    sim.system_order()
        .into_iter()
        .filter(|n| !n.contains("_game:"))
        .collect()
}

fn at(order: &[String], name: &str) -> usize {
    order
        .iter()
        .position(|n| n.starts_with(name))
        .unwrap_or_else(|| panic!("{name} is not in {order:?}"))
}

#[test]
fn a_game_system_moves_no_engine_system_and_no_hash() {
    let plain = Engine::standard();
    let with_game = Engine::builder().module(Idle).build().unwrap();
    let with_two = Engine::builder().module(Busy).module(Idle).build().unwrap();
    let today: Vec<String> = TODAY.split_whitespace().map(str::to_string).collect();
    for (scene, ticks) in [
        ("examples/fluid-terrain.scene.json", 60),
        ("examples/drift.scene.json", 200),
    ] {
        let mut a = run(&plain, scene, ticks);
        let hash = a.state_hash();
        assert_eq!(engine_order(&a), today, "{scene}: the engine's own order moved");
        for engine in [&with_game, &with_two] {
            let mut b = run(engine, scene, ticks);
            assert_eq!(
                engine_order(&b),
                today,
                "{scene}: a game's system moved engine systems"
            );
            assert_eq!(
                b.state_hash(),
                hash,
                "{scene}: a game's system changed the result"
            );
        }
    }
}

#[test]
fn game_systems_run_where_the_rules_put_them() {
    let engine = Engine::builder().module(Idle).build().unwrap();
    let sim = run(&engine, "examples/drift.scene.json", 1);
    let order = sim.system_order();
    // No place: after every engine system of its stage, before the next stage.
    assert_eq!(
        at(&order, "idle_game:logic#2"),
        at(&order, "core:logic#9") + 1,
        "{order:?}"
    );
    // Before terrain, as it asks.
    assert!(
        at(&order, "idle_game:logic#1") < at(&order, "terrain:logic#1"),
        "{order:?}"
    );
    assert_eq!(
        at(&order, "idle_game:effects#1"),
        at(&order, "core:effects#1") + 1,
        "{order:?}"
    );
    // The same function placed by another module is the game's choice and is left alone.
    let two = Engine::builder().module(Busy).module(Idle).build().unwrap();
    let sim = run(&two, "examples/drift.scene.json", 1);
    let order = sim.system_order();
    assert!(
        at(&order, "busy_game:logic#1") > at(&order, "core:logic#9"),
        "{order:?}"
    );
}

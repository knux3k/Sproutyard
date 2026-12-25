//! Snapshots and checkpoints hold the scene folder (decision 0888): after a `SceneChange` into
//! another folder, a restore in a fresh simulation, and a rewind across the change, resolve
//! relative paths against the folder the state was taken in.

use engine_core::module::{SceneChange, SceneDir};
use engine_core::scene::SceneId;
use engine_core::{Sim, SimSnapshot};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

fn scene(ids: &[u64]) -> String {
    let entities: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "id": id, "name": format!("e{id}"), "components": {} }))
        .collect();
    json!({ "version": 1, "format": "marionette.scene", "resources": {}, "entities": entities }).to_string()
}

fn ids(sim: &mut Sim) -> Vec<u64> {
    let mut q = sim.world.query::<&SceneId>();
    let mut v: Vec<u64> = q.iter(&sim.world).map(|i| i.0).collect();
    v.sort_unstable();
    v
}

/// `game/a/start` (entity 1) and `game/b/level` (2), each folder with its own `next` scene:
/// 10 in `a`, 20 in `b`.
fn game() -> engine_host::TempDir {
    let dir = engine_host::temp_dir("scene-folder").unwrap();
    for (folder, files) in [
        ("a", [("start", 1), ("next", 10)]),
        ("b", [("level", 2), ("next", 20)]),
    ] {
        std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        for (name, id) in files {
            let file = dir.path().join(folder).join(format!("{name}.scene.json"));
            std::fs::write(file, scene(&[id])).unwrap();
        }
    }
    dir
}

/// A fresh simulation started as the game starts: `a/start`.
fn start(game: &Path) -> Sim {
    Sim::with_modules(&scene(&[1]), None, 1, Arc::new(Vec::new()), game.join("a")).unwrap()
}

fn change(sim: &mut Sim, path: &str) {
    sim.world.insert_resource(SceneChange { path: path.into() });
    sim.step();
}

fn folder(sim: &Sim) -> std::path::PathBuf {
    engine_host::files::normalize(&sim.world.resource::<SceneDir>().0)
}

#[test]
fn a_restore_in_a_fresh_simulation_finds_files_next_to_the_saved_scene() {
    let game = game();
    let mut first = start(game.path());
    change(&mut first, "../b/level.scene.json");
    assert_eq!(ids(&mut first), [2]);
    let snap = first.save_state();
    drop(first);

    let mut fresh = start(game.path());
    fresh.restore(&snap).unwrap();
    assert_eq!(
        folder(&fresh),
        engine_host::files::normalize(&game.path().join("b"))
    );
    change(&mut fresh, "next.scene.json");
    assert_eq!(
        ids(&mut fresh),
        [20],
        "`next` is read from `b`, where the state was taken"
    );
}

#[test]
fn a_rewind_across_a_scene_change_goes_back_to_the_old_folder() {
    let game = game();
    let mut sim = start(game.path());
    sim.step();
    let before = sim.checkpoint();
    change(&mut sim, "../b/level.scene.json");
    sim.rewind(&before).unwrap();
    assert_eq!(ids(&mut sim), [1]);
    change(&mut sim, "next.scene.json");
    assert_eq!(ids(&mut sim), [10], "`next` is read from `a` again");
}

/// A snapshot made before decision 0888 names no folder: it restores into the start folder,
/// as a fresh simulation always did.
#[test]
fn a_snapshot_without_a_folder_restores_in_the_start_folder() {
    let game = game();
    let old = SimSnapshot {
        scene: scene(&[2]),
        tick: 5,
        rng: 9,
        modules: Default::default(),
    };
    let mut fresh = start(game.path());
    fresh.restore(&old).unwrap();
    assert_eq!((ids(&mut fresh), fresh.tick()), (vec![2], 5));
    assert_eq!(
        folder(&fresh),
        engine_host::files::normalize(&game.path().join("a"))
    );
    change(&mut fresh, "next.scene.json");
    assert_eq!(ids(&mut fresh), [10]);
}

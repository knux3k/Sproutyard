//! A save holds the scene folder it was taken in (decision 0888): loaded by a fresh process
//! started in the game's first folder, its relative paths resolve where it was taken. Saves
//! written before (no folder in the header) load as they always did, in the start folder.

use engine_core::Sim;
use engine_core::module::{Module, Modules, SceneChange, SceneDir};
use engine_core::scene::SceneId;
use engine_save::format::SaveFile;
use engine_save::{Pending, SaveInfo, SaveModule, SaveStore};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn scene(ids: &[u64]) -> String {
    let entities: Vec<Value> = ids
        .iter()
        .map(|id| {
            json!({ "id": id, "name": format!("e{id}"), "components": {
            "Position": { "x": 0.0, "y": 0.0, "z": 0.0 } } })
        })
        .collect();
    json!({
        "version": 1, "format": "marionette.scene",
        "resources": { "SaveFormat": { "game": "folders", "version": 1, "autosave_every": 0,
            "autosave_slots": 1, "migrations": "" } },
        "entities": entities
    })
    .to_string()
}

fn ids(sim: &mut Sim) -> Vec<u64> {
    let mut q = sim.world.query::<&SceneId>();
    let mut v: Vec<u64> = q.iter(&sim.world).map(|i| i.0).collect();
    v.sort_unstable();
    v
}

/// `a/start` (entity 1) and `b/level` (2), each folder with its own `next` scene: 10 in `a`,
/// 20 in `b`.
fn game() -> engine_host::TempDir {
    let dir = engine_host::temp_dir("save-folder").unwrap();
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
    std::fs::create_dir_all(dir.path().join("saves")).unwrap();
    dir
}

/// A process starting the game: `a/start` with the save module.
fn start(game: &Path) -> Sim {
    let modules: Modules = Arc::new(vec![Box::new(SaveModule::default()) as Box<dyn Module>]);
    Sim::with_modules(&scene(&[1]), None, 7, modules, game.join("a")).unwrap()
}

fn change(sim: &mut Sim, path: &str) {
    sim.world.insert_resource(SceneChange { path: path.into() });
    sim.step();
}

fn folder(sim: &Sim) -> PathBuf {
    engine_host::files::normalize(&sim.world.resource::<SceneDir>().0)
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/taken-in-b-before-0888.msave")
}

#[test]
fn a_save_loaded_by_a_fresh_process_finds_files_next_to_the_saved_scene() {
    let game = game();
    let store = SaveStore::open(game.path().join("saves")).unwrap();
    let mut first = start(game.path());
    change(&mut first, "../b/level.scene.json");
    first.step();
    let file = Pending::capture(&mut first, SaveInfo::default())
        .into_file(first.registry(), 0)
        .unwrap();
    assert_eq!(
        (file.header.format, file.header.scene_folder.as_deref()),
        (engine_save::format::FORMAT_FOLDER, Some("../b"))
    );
    store.write("slot", &file).unwrap();
    let hash = first.state_hash();
    drop(first);

    let mut fresh = start(game.path());
    engine_save::load(&mut fresh, &store, "slot").unwrap();
    assert_eq!(fresh.state_hash(), hash);
    assert_eq!(
        folder(&fresh),
        engine_host::files::normalize(&game.path().join("b"))
    );
    change(&mut fresh, "next.scene.json");
    assert_eq!(
        ids(&mut fresh),
        [20],
        "`next` is read from `b`, where the save was taken"
    );
}

/// A save written before decision 0888 by a game that had changed to `b`: no folder in its
/// header. It loads, restores the same state as before and stays in the start folder.
#[test]
fn a_save_from_before_loads_as_before() {
    let game = game();
    let bytes = std::fs::read(fixture()).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.starts_with("MARIONETTE-SAVE 1\n") && !text.contains("scene_folder"));
    let file = SaveFile::from_bytes(&bytes).unwrap();
    let mut fresh = start(game.path());
    engine_save::restore(&mut fresh, file).unwrap();
    assert_eq!((ids(&mut fresh), fresh.tick()), (vec![2], 2));
    assert_eq!(
        fresh.state_hash(),
        "1da83f69e0502647c4bbd94b56aac2c2b1b53818372401da0e05c0e9b83facee"
    );
    assert_eq!(
        folder(&fresh),
        engine_host::files::normalize(&game.path().join("a"))
    );
    change(&mut fresh, "next.scene.json");
    assert_eq!(ids(&mut fresh), [10]);
}

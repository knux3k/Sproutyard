//! Decision 0777: an `OnStart` sound starts when its entity comes into the game, not only on
//! the game's very first tick: in the next scene, when spawned, and in a run restored between
//! the change and the tick that starts it.

use engine_audio::{AudioModule, AudioSource, SoundTrigger};
use engine_core::module::SceneChange;
use engine_core::{Module, Sim};
use std::sync::Arc;

fn scene(source: u64) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{}},"entities":[
        {{"id":1,"name":"ears","components":{{"AudioListener":{{"volume":1}}}}}},
        {{"id":{source},"name":"river","components":{{"AudioSource":{{"sound":"builtin:beep","volume":1,"looping":true,"trigger":"OnStart"}}}}}}]}}"#
    )
}

fn sounds(sim: &Sim) -> Vec<(u64, u64)> {
    sim.events()
        .events
        .iter()
        .filter(|e| e.kind == "sound")
        .map(|e| (e.tick, e.entity.unwrap_or(0)))
        .collect()
}

#[test]
fn on_start_sounds_start_in_the_next_scene_and_when_spawned() {
    let dir = engine_host::temp_dir("on-start").unwrap();
    std::fs::write(dir.path().join("b.scene.json"), scene(7)).unwrap();
    let modules = Arc::new(vec![Box::new(AudioModule) as Box<dyn Module>]);
    let mut sim = Sim::with_modules(&scene(2), None, 1, modules, dir.path().to_path_buf()).unwrap();
    sim.run(3);
    assert_eq!(sounds(&sim), [(0, 2)]);
    sim.world.insert_resource(SceneChange {
        path: "b.scene.json".into(),
    });
    sim.run(1);
    // Saved after the change and before the tick that starts its sounds.
    let between = sim.save_state();
    let checkpoint = sim.checkpoint();
    sim.run(3);
    assert_eq!(sounds(&sim), [(0, 2), (4, 7)]);
    sim.restore(&between).unwrap();
    sim.run(3);
    assert_eq!(sounds(&sim), [(0, 2), (4, 7)]);
    sim.rewind(&checkpoint).unwrap();
    sim.run(3);
    assert_eq!(sounds(&sim), [(0, 2), (4, 7)]);

    let (e, id) = engine_core::copy::spawn_scene_entity(&mut sim.world, Some("fire"));
    sim.world.entity_mut(e).insert(AudioSource {
        sound: "builtin:beep".into(),
        volume: 1.0,
        looping: false,
        trigger: SoundTrigger::OnStart,
    });
    let spawned = sim.save_state();
    for _ in 0..2 {
        sim.run(4);
        assert_eq!(sounds(&sim), [(0, 2), (4, 7), (7, id.0)]);
        // Restored later on, nothing starts a second time.
        let later = sim.save_state();
        sim.restore(&later).unwrap();
        sim.run(2);
        assert_eq!(sounds(&sim).len(), 3);
        sim.restore(&spawned).unwrap();
    }
}

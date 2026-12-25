//! A skip ends in the state playing through ends in (decision 0886): two tweens on one
//! field, the one later in time listed first, end on the later one's value either way.

use engine_core::Sim;
use engine_core::module::Modules;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_timeline::{Timeline, TimelineModule};
use std::sync::Arc;

const SCENE: &str = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
  {"id":1,"name":"door","components":{"Transform":{"translation":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}}}},
  {"id":2,"name":"intro","components":{"Timeline":{"file":"t.timeline.json","playing":true,"skip":false,"skippable":true,"time":0.0}}}]}"#;

const TIMELINE: &str = r#"{"format":"sproutyard.timeline","version":1,"length":10.0,"tracks":[
  {"kind":"tween","target":"door","field":"Transform.translation.y","start":5,"end":8,"from":0.5,"to":1.0,"ease":"Linear"},
  {"kind":"tween","target":"door","field":"Transform.translation.y","start":1,"end":3,"from":0.0,"to":0.5,"ease":"Linear"}]}"#;

fn door_y(sim: &mut Sim) -> f32 {
    let mut q = sim.world.query::<(&SceneId, &Transform)>();
    q.iter(&sim.world)
        .find(|(id, _)| id.0 == 1)
        .map(|(_, t)| t.translation.y)
        .unwrap()
}

#[test]
fn a_skip_ends_where_playing_ends() {
    let d = engine_host::temp_dir("timeline-skip-order").unwrap();
    std::fs::write(d.path().join("t.timeline.json"), TIMELINE).unwrap();
    let modules: Modules = Arc::new(vec![Box::new(TimelineModule)]);
    let load = || {
        Sim::with_modules(
            SCENE,
            Some("s.scene.json"),
            1,
            Arc::clone(&modules),
            d.path().to_path_buf(),
        )
        .unwrap()
    };
    let mut played = load();
    played.run(700);
    assert_eq!(door_y(&mut played), 1.0, "played through");
    let mut skipped = load();
    let mut q = skipped.world.query::<&mut Timeline>();
    for mut t in q.iter_mut(&mut skipped.world) {
        t.skip = true;
    }
    skipped.run(2);
    assert_eq!(door_y(&mut skipped), 1.0, "skipped");
}

//! A `SpriteFrame` on an entity that starts inactive gets its region once it is switched on
//! (decision 0881). Before, the frame was "changed" only while the entity was off, so its
//! region was never written, and a rewind (which marks everything changed) wrote it: the same
//! tick gave different state with and without a rollback.

use engine_core::Sim;
use engine_core::active::Inactive;
use engine_core::scene::SceneId;
use engine_core::spatial::SpriteRegion;
use serde_json::json;

fn region(sim: &mut Sim, id: u64) -> Option<SpriteRegion> {
    let mut q = sim.world.query::<(&SceneId, Option<&SpriteRegion>)>();
    q.iter(&sim.world)
        .find(|(i, _)| i.0 == id)
        .and_then(|(_, r)| r.copied())
}

#[test]
fn a_frame_set_while_off_is_resolved_when_the_entity_comes_on() {
    let dir = engine_host::temp_dir("sprite-frames").unwrap();
    let atlas = json!({ "image": "atlas.png", "width": 64, "height": 64,
        "regions": { "walk": { "x": 16, "y": 0, "width": 16, "height": 16 } } });
    std::fs::write(dir.path().join("hero.atlas.json"), atlas.to_string()).unwrap();
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": [
        { "id": 1, "components": {
            "Inactive": {},
            "SpriteFrame": { "atlas": "hero.atlas.json", "name": "walk" } } } ] });
    let file = dir.path().join("main.scene.json");
    std::fs::write(&file, scene.to_string()).unwrap();
    let file = file.to_string_lossy().into_owned();
    let modules = std::sync::Arc::new(Vec::new());
    let mut sim = Sim::with_modules(
        &scene.to_string(),
        Some(&file),
        1,
        modules,
        dir.path().to_path_buf(),
    )
    .unwrap();
    sim.run(10);
    let e = sim
        .world
        .query::<(bevy_ecs::entity::Entity, &SceneId)>()
        .iter(&sim.world)
        .find(|(_, i)| i.0 == 1)
        .map(|(e, _)| e)
        .unwrap();
    sim.world.entity_mut(e).remove::<Inactive>();
    sim.run(2);
    let want = SpriteRegion {
        x: 16,
        y: 0,
        width: 16,
        height: 16,
    };
    assert_eq!(region(&mut sim, 1), Some(want));
}

//! Decision 0342: an off entity and everything under it is not drawn, lights nothing, is not
//! a camera, and its screen UI takes no clicks; switching it on brings it all back.

use marionette_core::active::Inactive;
use marionette_core::scene::SceneId;
use marionette_core::{Sim, default_registry};
use marionette_render::{extract, window::button_at};

const T: &str = r#""Transform": {"translation": {"x": 0, "y": 0, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}"#;
const CHILD: &str = r#""ChildOf": {"parent": 1, "translation": {"x": 2, "y": 0, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}"#;
const WHITE: &str = r#"{"r": 1, "g": 1, "b": 1, "a": 1}"#;

/// Entity 1 (a box) holds a lamp, a camera, a sun, a sprite and a screen button as children.
fn scene() -> String {
    format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{}}, "entities": [
      {{"id": 1, "name": "box", "components": {{"Model": {{"asset": "primitive:cube"}}, {T}}}}},
      {{"id": 2, "name": "lamp", "components": {{"PointLight": {{"color": {WHITE}, "intensity": 5.0, "range": 4.0}}, {CHILD}}}}},
      {{"id": 3, "name": "camera", "components": {{"Camera": {{"clear_color": {WHITE},
          "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}}, {CHILD}}}}},
      {{"id": 4, "name": "sun", "components": {{"DirectionalLight": {{"color": {WHITE}, "illuminance": 1.0,
          "direction": {{"x": 0, "y": -1, "z": 0}}}}, {CHILD}}}}},
      {{"id": 5, "name": "sprite", "components": {{"Sprite": {{"image": "", "size": {{"x": 1, "y": 1}}, "color": {WHITE}, "layer": 0}}, {CHILD}}}}},
      {{"id": 6, "name": "button", "components": {{"UiNode": {{"anchor": "TopLeft", "offset": {{"x": 0, "y": 0}}, "size": {{"x": 100, "y": 100}}, "layer": 0}},
          "UiRect": {{"color": {WHITE}}}, "UiButton": {{"action": "press"}}, {CHILD}}}}}
    ]}}"#
    )
}

fn switch(sim: &mut Sim, on: bool) {
    let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
    let e = q.iter(&sim.world).find(|(_, id)| id.0 == 1).unwrap().0;
    if on {
        sim.world.entity_mut(e).remove::<Inactive>();
    } else {
        sim.world.entity_mut(e).insert(Inactive);
    }
    // Between ticks the engine brings `Off` up to date at the next tick's start; an edit
    // made by hand here does the same at once.
    marionette_core::active::refresh(&mut sim.world);
}

#[test]
fn an_off_parent_hides_itself_and_everything_under_it() {
    let mut sim = Sim::from_text(&scene(), None, default_registry(), 1).unwrap();
    let all = |sim: &mut Sim| {
        let f = extract(&sim.world);
        (
            f.meshes.len(),
            f.local_lights.len(),
            f.cameras.len(),
            f.lights.len(),
            f.sprites.len(),
            f.ui.len(),
            button_at(&mut sim.world, 10.0, 10.0, 800.0, 600.0),
        )
    };
    let on = (1, 1, 1, 1, 1, 1, Some("press".to_string()));
    assert_eq!(all(&mut sim), on);
    switch(&mut sim, false);
    assert_eq!(all(&mut sim), (0, 0, 0, 0, 0, 0, None));
    sim.run(3);
    assert_eq!(all(&mut sim), (0, 0, 0, 0, 0, 0, None));
    switch(&mut sim, true);
    assert_eq!(all(&mut sim), on);
}

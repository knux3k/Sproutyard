//! Added scenes and scene changes in the window loop (CORE-5, decisions 0348 and 0349): the
//! pacer that runs a window's ticks from real time honours both requests, the frame drawn
//! after an add shows the added scene's meshes and UI at their own places (no blend from
//! entities they never were), and a removal takes them off the next frame.

use marionette_core::compose::{GameState, SceneAdd, SceneAddRequest, SceneRemove};
use marionette_core::module::SceneChange;
use marionette_core::{Sim, default_registry};
use marionette_render::Pacer;

const CAMERA: &str = r#"{"id": 1, "name": "camera", "components": {"Camera": {"clear_color": {"r": 0, "g": 0, "b": 0, "a": 1},
    "projection": {"Perspective": {"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}},
    "Transform": {"translation": {"x": 0, "y": 2, "z": 10}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}"#;

fn level(extra: &str) -> String {
    format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{"FrameInterpolation": {{"on": true, "snap_distance": 5.0}}}},
        "entities": [{CAMERA}{extra}]}}"#
    )
}

/// Three cubes at x = 0, 1, 2 and a UI panel.
const PART: &str = r#"{"format": "marionette.scene", "version": 1, "entities": [
  {"id": 1, "components": {"Model": {"asset": "primitive:cube"}, "Position": {"x": 0, "y": 0, "z": 0}}},
  {"id": 2, "components": {"Model": {"asset": "primitive:cube"}, "Position": {"x": 1, "y": 0, "z": 0}}},
  {"id": 3, "components": {"Model": {"asset": "primitive:cube"}, "Position": {"x": 2, "y": 0, "z": 0}}},
  {"id": 4, "components": {"UiNode": {"anchor": "TopLeft", "layer": 0, "offset": {"x": 8, "y": 8}, "size": {"x": 100, "y": 20}},
    "UiRect": {"color": {"r": 1, "g": 1, "b": 1, "a": 1}}}}
]}"#;

/// One window frame with a supplied clock (1/60 s): owe the time, run what is owed, draw.
/// Gives the drawn meshes' x positions and the UI element count.
fn frame(pace: &mut Pacer, sim: &mut Sim) -> (Vec<f32>, usize) {
    pace.add(1.0 / 60.0, &sim.world);
    while pace.due(&sim.world) {
        pace.step(sim);
    }
    let f = pace.extract(&sim.world);
    let mut xs: Vec<f32> = f.meshes.iter().map(|m| m.world.w_axis.x).collect();
    xs.sort_by(f32::total_cmp);
    (xs, f.ui.len())
}

#[test]
fn the_window_loop_draws_an_added_scene_and_drops_a_removed_one() {
    let dir = std::env::temp_dir().join(format!("render-scene-add-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("part.scene.json");
    std::fs::write(&part, PART).unwrap();
    let next = dir.join("next.scene.json");
    std::fs::write(&next, level("")).unwrap();

    let mut sim = Sim::from_text(&level(""), None, default_registry(), 1).unwrap();
    let mut pace = Pacer::new();
    // The first frame owes nothing yet; prime the clock.
    frame(&mut pace, &mut sim);
    assert_eq!(frame(&mut pace, &mut sim), (vec![], 0));
    sim.world.insert_resource(SceneAdd {
        list: vec![SceneAddRequest {
            path: part.to_string_lossy().into_owned(),
            tag: "part".into(),
        }],
    });
    // The add is honoured after the next tick; that frame draws the copies where they are.
    assert_eq!(frame(&mut pace, &mut sim), (vec![0.0, 1.0, 2.0], 1));
    assert_eq!(frame(&mut pace, &mut sim), (vec![0.0, 1.0, 2.0], 1));
    sim.world.insert_resource(SceneRemove {
        tags: vec!["part".into()],
    });
    assert_eq!(frame(&mut pace, &mut sim), (vec![], 0));

    // A scene change in the same loop keeps the game state and adds into the new scene.
    sim.world.insert_resource(GameState::default());
    sim.world
        .resource_mut::<GameState>()
        .set("level", 2.into())
        .unwrap();
    sim.world.insert_resource(SceneChange {
        path: next.to_string_lossy().into_owned(),
    });
    sim.world.insert_resource(SceneAdd {
        list: vec![SceneAddRequest {
            path: part.to_string_lossy().into_owned(),
            tag: "part".into(),
        }],
    });
    assert_eq!(frame(&mut pace, &mut sim), (vec![0.0, 1.0, 2.0], 1));
    assert_eq!(sim.world.resource::<GameState>().data, r#"{"level":2}"#);
    std::fs::remove_dir_all(&dir).unwrap();
}

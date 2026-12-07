//! A folder laid over a game folder replaces one texture and adds one scene (decision 0563,
//! roadmap package AST-15). The game's loaders read through `engine_host::files`, so neither
//! the scene nor the texture loader knows about the second root.

use std::path::Path;

fn scene(x: f32) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"name":"marker","components":{{"Position":{{"x":{x},"y":0.0,"z":0.0}}}}}}]}}"#
    )
}

fn png(rgba: [u8; 4]) -> Vec<u8> {
    engine_assets::encode_png(2, 2, &rgba.repeat(4))
}

fn marker_x(sim: &mut engine_core::sim::Sim) -> Vec<f32> {
    let mut q = sim.world.query::<&engine_core::builtin::Position>();
    q.iter(&sim.world).map(|p| p.x).collect()
}

#[test]
fn a_laid_folder_replaces_a_texture_and_adds_a_scene() {
    let dir = engine_host::temp_dir("file-layer-agent").unwrap();
    let game = dir.path().join("game");
    let laid = dir.path().join("laid");
    std::fs::create_dir_all(&game).unwrap();
    std::fs::create_dir_all(laid.join("art")).unwrap();
    std::fs::create_dir_all(game.join("art")).unwrap();
    std::fs::write(game.join("main.scene.json"), scene(1.0)).unwrap();
    std::fs::write(game.join("art/tex.png"), png([255, 0, 0, 255])).unwrap();
    std::fs::write(laid.join("art/tex.png"), png([0, 0, 255, 255])).unwrap();
    std::fs::write(laid.join("extra.scene.json"), scene(7.0)).unwrap();

    let red = engine_assets::load_image("art/tex.png", &game).unwrap();
    assert_eq!(&red.rgba[..4], &[255, 0, 0, 255]);
    let extra = game.join("extra.scene.json");
    assert!(
        engine_agent::Engine::standard()
            .load_file(&extra, "extra.scene.json", 1)
            .is_err(),
        "not there yet"
    );

    engine_host::files::lay_over(&game, std::slice::from_ref(&laid)).unwrap();

    // The texture: same name, the laid folder's pixels.
    let blue = engine_assets::load_image("art/tex.png", &game).unwrap();
    assert_eq!(&blue.rgba[..4], &[0, 0, 255, 255]);
    assert_eq!(engine_host::files::which(&game.join("art/tex.png")).root, 1);
    // The scene: loaded by name from the game folder, and changed to from a running game.
    let mut sim = engine_agent::Engine::standard()
        .load_file(&extra, "extra.scene.json", 1)
        .unwrap();
    assert_eq!(marker_x(&mut sim), vec![7.0]);
    let mut sim = engine_agent::Engine::standard()
        .load_file(&game.join("main.scene.json"), "main.scene.json", 1)
        .unwrap();
    assert_eq!(marker_x(&mut sim), vec![1.0]);
    sim.world.insert_resource(engine_core::module::SceneChange {
        path: "extra.scene.json".into(),
    });
    sim.step();
    let failed = sim
        .events()
        .events
        .iter()
        .any(|e| e.kind == "scene_change_failed");
    assert!(!failed, "{:?}", sim.events().events);
    assert_eq!(marker_x(&mut sim), vec![7.0]);
    // What the game folder holds itself still comes from it.
    assert_eq!(engine_host::files::which(&game.join("main.scene.json")).root, 0);

    engine_host::files::lay_over(&game, &[]).unwrap();
    let red_again = engine_assets::load_image("art/tex.png", Path::new(&game)).unwrap();
    assert_eq!(&red_again.rgba[..4], &[255, 0, 0, 255]);
}

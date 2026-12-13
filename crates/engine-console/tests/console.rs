//! The development console (decision 0638): a scripted session opens it, runs three commands
//! and replays from its recording to the same hash; a game's own command reaches its script;
//! the closed console changes nothing.

use bevy_ecs::entity::Entity;
use engine_agent::Engine;
use engine_console::{Console, ConsoleModule};
use engine_core::Sim;
use engine_core::console::ConsoleLayers;
use engine_core::scene::{SceneId, SceneName};
use engine_core::spatial::Transform;
use engine_core::text_entry::Edit;
use engine_core::time::TimeControl;
use engine_input::InputEvent;
use std::path::{Path, PathBuf};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scenes")
}

/// A build with the agent's `console` feature on (any workspace test run unifies it) already
/// holds the module, and two would both run: add ours only when it is missing.
fn sim() -> Sim {
    let text = std::fs::read_to_string(dir().join("console.scene.json")).unwrap();
    let b = Engine::builder().replace(engine_ui3d::Ui3dModule);
    let has = Engine::standard().modules().iter().any(|m| m.name() == "console");
    let b = if has {
        b
    } else {
        b.module(ConsoleModule::new(engine_agent::engine::registry))
    };
    b.build().unwrap().load_text(&text, None, 1, &dir()).unwrap()
}

fn action(tick: u64, name: &str, value: f32) -> InputEvent {
    InputEvent {
        tick,
        action: Some(name.to_string()),
        value,
        ..InputEvent::default()
    }
}

/// The session: open at tick 2, type three commands (one per line, Enter after each), the
/// last one a command the game's script added.
fn script() -> Vec<InputEvent> {
    let mut ev = vec![action(2, "console", 1.0), action(3, "console", 0.0)];
    let mut t = 8;
    for line in [
        "speed 0.5",
        "tp 4 0 -2",
        "spawn prefabs/crate.prefab.json 1 2 3",
        "greet hello there",
    ] {
        ev.push(InputEvent::text(t, line));
        ev.push(InputEvent::edit(t + 1, Edit::Enter));
        t += 4;
    }
    ev
}

fn run_session() -> Sim {
    let mut s = sim();
    engine_input::feed(&mut s.world, &script()).unwrap();
    s.run(40);
    s
}

fn translation_of(s: &mut Sim, name: &str) -> Option<[f32; 3]> {
    let mut q = s.world.query::<(&SceneName, &Transform)>();
    q.iter(&s.world)
        .find(|(n, _)| n.0 == name)
        .map(|(_, t)| [t.translation.x, t.translation.y, t.translation.z])
}

#[test]
fn a_scripted_session_runs_commands_and_replays_to_the_same_hash() {
    let mut s = run_session();
    // The commands did their work.
    assert_eq!(s.world.resource::<TimeControl>().scale, 0.5);
    assert_eq!(translation_of(&mut s, "player"), Some([4.0, 0.0, -2.0]));
    assert_eq!(translation_of(&mut s, "crate"), Some([1.0, 2.0, 3.0]));
    let state = s.world.resource::<engine_core::compose::GameState>();
    assert!(
        format!("{state:?}").contains("hello there"),
        "the script heard its command: {state:?}"
    );
    // It printed what it did, and kept the panel open.
    let rows = s.world.resource::<Console>().rows.clone();
    assert!(rows.iter().any(|r| r.starts_with("> speed 0.5")), "{rows:?}");
    assert!(rows.iter().any(|r| r.contains("spawned 1 entities")), "{rows:?}");
    assert_ne!(s.world.resource::<Console>().panel, 0);

    // The recording holds the typed text, and replays to the same state.
    let recording = engine_input::recording(&s.world);
    assert!(recording.events.iter().filter(|e| e.typed()).count() >= 8);
    let events = engine_input::parse_events(&recording.to_text(), "recording").unwrap();
    let mut again = sim();
    engine_input::feed(&mut again.world, &events).unwrap();
    again.run(s.tick());
    assert_eq!(again.state_hash(), s.state_hash());
    assert_eq!(
        again.world.resource::<Console>().rows,
        s.world.resource::<Console>().rows
    );
}

#[test]
fn a_console_that_was_never_opened_adds_nothing_to_the_world() {
    let mut s = sim();
    s.run(30);
    assert_eq!(s.world.resource::<Console>().panel, 0);
    let mut q = s.world.query::<&SceneName>();
    assert!(q.iter(&s.world).all(|n| n.0 != engine_console::PANEL_NAME));
    assert!(s.world.get_resource::<engine_ui3d::UiTextEdit>().is_none());
    // The pinned scenes' hashes (drift, `scene-with-input`) are what show the module itself
    // changes nothing: `frozen_formats` and the drift command run with it in the build.
}

#[test]
fn close_removes_the_panel_and_errors_are_rows() {
    let mut s = sim();
    let mut ev = vec![action(2, "console", 1.0), action(3, "console", 0.0)];
    ev.push(InputEvent::text(8, "speed fast"));
    ev.push(InputEvent::edit(9, Edit::Enter));
    ev.push(InputEvent::text(12, "nonsense"));
    ev.push(InputEvent::edit(13, Edit::Enter));
    ev.push(action(16, "console_close", 1.0));
    ev.push(action(17, "console_close", 0.0));
    engine_input::feed(&mut s.world, &ev).unwrap();
    s.run(24);
    let rows = s.world.resource::<Console>().rows.clone();
    assert!(
        rows.iter().any(|r| r.starts_with("error: speed needs a number")),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|r| r.starts_with("error: no command `nonsense`")),
        "{rows:?}"
    );
    assert_eq!(s.world.resource::<Console>().panel, 0);
    let mut q = s.world.query::<(Entity, &SceneId, &SceneName)>();
    assert!(
        q.iter(&s.world)
            .all(|(_, _, n)| n.0 != engine_console::PANEL_NAME)
    );
}

#[test]
fn layers_go_to_the_window_and_leave_the_hash_alone() {
    let mut a = sim();
    let mut b = sim();
    let session = [
        action(2, "console", 1.0),
        action(3, "console", 0.0),
        InputEvent::text(8, "layer ids"),
        InputEvent::edit(9, Edit::Enter),
    ];
    for s in [&mut a, &mut b] {
        engine_input::feed(&mut s.world, &session).unwrap();
        s.run(16);
    }
    assert_eq!(
        a.world.resource::<ConsoleLayers>().layers,
        vec!["ids".to_string()]
    );
    // The same session with the layers taken away afterwards: only the window ever read them.
    b.world.insert_resource(ConsoleLayers::default());
    assert_eq!(a.state_hash(), b.state_hash());
}

//! Widget input runs in the input stage (decision 0535), on `examples/ui-focus.scene.json`:
//! a button's action is pressed when the game's own systems and scripts run in the same tick,
//! and focus still moves and buttons still press while `TimeControl` pauses the game.
//!
//! The probe below is a system in `Stage::Script`, where scripts run: what it sees is what a
//! script's `engine.justPressed` sees.

use bevy_ecs::prelude::*;
use marionette_agent::Engine;
use marionette_core::Sim;
use marionette_core::actions::ActionState;
use marionette_core::module::{Module, Stage};
use marionette_core::scene::SceneId;
use marionette_core::time::TimeControl;
use marionette_core::ui::UiNode;
use marionette_core::ui_screen::{POINTER_DOWN, POINTER_NODE, POINTER_X, POINTER_Y};
use marionette_input::InputEvent;
use marionette_ui3d::*;
use std::path::{Path, PathBuf};

const SETTINGS: u64 = 2;
/// Button actions of the settings panel: BACK (item 5) and QUIT (item 6).
const WATCHED: [&str; 2] = ["back", "ask_quit"];

/// Actions the probe saw just pressed, with the tick, in the script stage.
#[derive(Resource, Default)]
struct Seen(Vec<(u64, String)>);

fn probe(
    clock: Res<marionette_core::builtin::SimClock>,
    actions: Option<Res<ActionState>>,
    mut seen: ResMut<Seen>,
) {
    let Some(actions) = actions else { return };
    for a in WATCHED {
        if actions.just_pressed(a) {
            seen.0.push((clock.tick, a.to_string()));
        }
    }
}

struct Probe;

impl Module for Probe {
    fn name(&self) -> &'static str {
        "probe"
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(probe.in_set(Stage::Script));
    }
    fn init(&self, world: &mut World) -> marionette_core::Result<()> {
        world.insert_resource(Seen::default());
        Ok(())
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sim() -> Sim {
    let engine = Engine::builder()
        .replace(Ui3dModule)
        .module(Probe)
        .build()
        .unwrap();
    let text = std::fs::read_to_string(repo().join("examples/ui-focus.scene.json")).unwrap();
    engine
        .load_text(&text, None, 1, &repo().join("examples"))
        .unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    sim.world
        .query::<(Entity, &SceneId)>()
        .iter(&sim.world)
        .find(|(_, s)| s.0 == id)
        .unwrap()
        .0
}

fn focus(sim: &Sim) -> (u64, i32) {
    let f = &sim.world.resource::<UiFocus>().players[0];
    (f.panel, f.item)
}

fn feed(sim: &mut Sim, pairs: &[(&str, f32)]) {
    let tick = sim.tick();
    let events: Vec<InputEvent> = pairs
        .iter()
        .map(|(a, value)| InputEvent {
            tick,
            input: None,
            action: Some(a.to_string()),
            value: *value,
        })
        .collect();
    marionette_input::feed(&mut sim.world, &events).unwrap();
}

/// Presses `name` for one tick and lets it go on the next.
fn tap(sim: &mut Sim, name: &str) {
    feed(sim, &[(name, 1.0)]);
    sim.step();
    feed(sim, &[(name, 0.0)]);
    sim.step();
}

/// Queues the screen pointer over the middle of item `item` of `panel`, `down` or not.
fn point(sim: &mut Sim, panel: u64, item: usize, down: bool) {
    let e = entity(sim, panel);
    let p = sim.world.get::<UiPanel>(e).unwrap().clone();
    let content = sim.world.get::<UiContent>(e).unwrap().clone();
    let node = sim.world.get::<UiNode>(e).unwrap().size;
    let r = sim
        .world
        .resource::<UiRuntime>()
        .layout(panel, &p, &content)
        .rects[item];
    let (k, ox, oy) = marionette_core::ui_screen::fit(p.size, node.x, node.y);
    let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    feed(
        sim,
        &[
            (POINTER_NODE, panel as f32),
            (POINTER_X, (ox + x * k) / node.x),
            (POINTER_Y, (oy + y * k) / node.y),
            (POINTER_DOWN, if down { 1.0 } else { 0.0 }),
        ],
    );
}

/// Walks focus from the music slider down to QUIT (item 6).
fn walk_to_quit(s: &mut Sim) {
    for a in [
        "ui.down", "ui.down", "ui.down", "ui.down", "ui.down", "ui.down", "ui.down", "ui.down", "ui.right",
    ] {
        tap(s, a);
    }
    assert_eq!(focus(s), (SETTINGS, 6), "on QUIT");
}

fn seen(s: &Sim) -> Vec<(u64, String)> {
    s.world.resource::<Seen>().0.clone()
}

#[test]
fn accept_presses_the_button_action_before_scripts_run() {
    let mut s = sim();
    s.step();
    walk_to_quit(&mut s);
    feed(&mut s, &[("ui.accept", 1.0)]);
    let tick = s.tick();
    s.step();
    assert_eq!(
        seen(&s),
        vec![(tick, "ask_quit".to_string())],
        "seen in the accept tick"
    );
    feed(&mut s, &[("ui.accept", 0.0)]);
    s.step();
    assert!(
        !s.world.resource::<ActionState>().pressed("ask_quit"),
        "let go a tick later"
    );
    assert_eq!(seen(&s).len(), 1, "pressed once");
}

#[test]
fn a_mouse_click_presses_the_button_action_before_scripts_run() {
    let mut s = sim();
    s.step();
    point(&mut s, SETTINGS, 5, true);
    s.step();
    point(&mut s, SETTINGS, 5, false);
    let tick = s.tick();
    s.step();
    assert_eq!(
        seen(&s),
        vec![(tick, "back".to_string())],
        "seen in the release tick"
    );
}

#[test]
fn a_paused_game_still_moves_focus_and_presses_buttons() {
    let mut s = sim();
    s.step();
    s.world.insert_resource(TimeControl {
        paused: true,
        ..Default::default()
    });
    s.step();
    walk_to_quit(&mut s);
    feed(&mut s, &[("ui.accept", 1.0)]);
    let tick = s.tick();
    s.step();
    assert_eq!(seen(&s), vec![(tick, "ask_quit".to_string())]);
    let paused = s.world.resource::<TimeControl>().paused_ticks;
    assert!(paused >= 20, "every tick of the walk was paused: {paused}");
}

#[test]
fn two_runs_of_the_paused_walk_hash_the_same() {
    let run = || {
        let mut s = sim();
        s.step();
        s.world.insert_resource(TimeControl {
            paused: true,
            ..Default::default()
        });
        s.step();
        walk_to_quit(&mut s);
        tap(&mut s, "ui.accept");
        s.state_hash()
    };
    assert_eq!(run(), run());
}

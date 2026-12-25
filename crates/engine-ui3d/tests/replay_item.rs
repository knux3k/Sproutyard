//! A recorded screen press names the item it hit (decision 0888), so a replay in another
//! language, whose longer text moves the buttons, presses the same item. A recording made
//! before that (no `ui.screen.item`) plays as it always did: at the recorded place.

use engine_agent::Engine;
use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::strings::{Message, Translations};
use engine_core::ui::{Anchor, UiNode};
use engine_input::InputEvent;
use engine_render::screen_pointer::ScreenPress;
use engine_ui3d::*;
use std::path::{Path, PathBuf};

const SCREEN: u64 = 3;
/// `engine_core::ui_screen::POINTER_ITEM`, spelled out: old recordings must keep meaning this.
const POINTER_ITEM: &str = "ui.screen.item";
/// Window size in pixels; the 0.5 x 0.6 m panel fills its 250 x 300 px node at the top left.
const WINDOW: (f32, f32) = (800.0, 600.0);
const PX_PER_M: f32 = 500.0;
const SHORT: &str = "HI";
const LONG: &str = "WELCOME BACK TRAVELLER, PICK WHERE TO GO NEXT";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn entity(sim: &mut Sim, id: u64) -> bevy_ecs::entity::Entity {
    sim.world
        .query::<(bevy_ecs::entity::Entity, &SceneId)>()
        .iter(&sim.world)
        .find(|(_, s)| s.0 == id)
        .unwrap()
        .0
}

/// The example's screen panel as one column: a translated intro, then buttons `a` and `b`.
fn sim(intro: &str) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/ui-panels.scene.json")).unwrap();
    let e = Engine::builder().replace(Ui3dModule).build().unwrap();
    let mut s = e.load_text(&text, None, 1, &repo().join("examples")).unwrap();
    let p = entity(&mut s, SCREEN);
    let button = |id: &str| UiItem {
        id: id.into(),
        span: 1,
        height: 0.0,
        widget: UiWidget::Button {
            text: id.to_uppercase(),
            action: id.into(),
        },
    };
    let intro_item = UiItem {
        id: "intro".into(),
        span: 1,
        height: 0.0,
        widget: UiWidget::Label {
            text: "{t:intro}".into(),
            size: 0.03,
            align: UiAlign::Left,
        },
    };
    s.world.get_mut::<UiContent>(p).unwrap().items = vec![intro_item, button("a"), button("b")];
    s.world.get_mut::<UiPanel>(p).unwrap().columns = 1;
    let mut node = *s.world.get::<UiNode>(p).unwrap();
    node.anchor = Anchor::TopLeft;
    node.offset = engine_core::spatial::Vec2 { x: 0.0, y: 0.0 };
    s.world.entity_mut(p).insert(node);
    let mut t = Translations::default();
    t.messages.insert("intro".into(), Message::plain(intro));
    s.world.insert_resource(t);
    s.step();
    s
}

fn rect(sim: &mut Sim, item: usize) -> layout::Rect {
    let e = entity(sim, SCREEN);
    let panel = sim.world.get::<UiPanel>(e).unwrap().clone();
    let content = sim.world.get::<UiContent>(e).unwrap().clone();
    sim.world
        .resource::<UiRuntime>()
        .layout(SCREEN, &panel, &content)
        .rects[item]
}

fn feed(sim: &mut Sim, actions: &[(&'static str, f32)]) {
    let tick = sim.tick();
    let events: Vec<InputEvent> = actions
        .iter()
        .map(|(a, value)| InputEvent {
            tick,
            input: None,
            action: Some(a.to_string()),
            value: *value,
            ..InputEvent::default()
        })
        .collect();
    engine_input::feed(&mut sim.world, &events).unwrap();
}

/// Items clicked over `ticks` steps.
fn clicks(sim: &mut Sim, ticks: u32) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..ticks {
        sim.step();
        for e in &sim.world.resource::<UiEvents>().0 {
            if e.kind == UiEventKind::Click {
                out.push(e.item.clone());
            }
        }
    }
    out
}

/// Presses and releases the window's mouse on the centre of item `b`, as the window does,
/// and returns the recording.
fn record_press_on_b() -> Vec<InputEvent> {
    let mut s = sim(SHORT);
    let b = rect(&mut s, 2);
    let at = (
        (b.x + b.w / 2.0) * PX_PER_M,
        (b.y + b.h / 2.0) * PX_PER_M,
        WINDOW.0,
        WINDOW.1,
    );
    let mut press = ScreenPress::default();
    let down = press.press(&s.world, at, None).unwrap();
    feed(&mut s, &down);
    let mut seen = clicks(&mut s, 2);
    let up = press.release();
    feed(&mut s, &up);
    seen.extend(clicks(&mut s, 3));
    assert_eq!(seen, vec!["b"], "the run itself presses b");
    engine_input::recording(&s.world).events
}

fn replay(intro: &str, events: &[InputEvent]) -> Vec<String> {
    let mut s = sim(intro);
    engine_input::feed(&mut s.world, events).unwrap();
    clicks(&mut s, 8)
}

#[test]
fn the_long_text_moves_a_to_where_b_was() {
    let mut short = sim(SHORT);
    let mut long = sim(LONG);
    let b = rect(&mut short, 2);
    let a = rect(&mut long, 1);
    let centre = (b.x + b.w / 2.0, b.y + b.h / 2.0);
    assert!(
        a.contains(centre.0, centre.1),
        "a {a:?}, b's old centre {centre:?}"
    );
}

#[test]
fn a_replay_in_another_language_presses_the_recorded_item() {
    let events = record_press_on_b();
    assert!(
        events.iter().any(|e| e.action.as_deref() == Some(POINTER_ITEM)),
        "the press names its item: {events:?}"
    );
    assert_eq!(replay(SHORT, &events), vec!["b"]);
    assert_eq!(replay(LONG, &events), vec!["b"], "same item in a longer language");
}

/// A recording of the old format (no `ui.screen.item`): the press at the place `b` had in
/// the short language. It presses whatever is there now, as before decision 0888.
#[test]
fn an_old_recording_presses_at_the_recorded_place() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/press-without-item.inputs.json");
    let events = engine_input::load_events(&path, "press-without-item.inputs.json").unwrap();
    assert!(events.iter().all(|e| e.action.as_deref() != Some(POINTER_ITEM)));
    assert_eq!(replay(SHORT, &events), vec!["b"]);
    assert_eq!(
        replay(LONG, &events),
        vec!["a"],
        "the old way: the place, not the item"
    );
}

//! Focus and navigation without a mouse (decisions 0526, 0527) on `examples/ui-focus.scene.json`:
//! a settings screen walked with pad actions alone, focus kept across a save and restore, a
//! dialog that traps focus and gives it back, the pointer moving focus, and a reference image.

use engine_agent::Engine;
use engine_core::Sim;
use engine_core::active::Inactive;
use engine_core::scene::SceneId;
use engine_core::ui::UiNode;
use engine_core::ui_screen::{POINTER_DOWN, POINTER_NODE, POINTER_X, POINTER_Y};
use engine_input::InputEvent;
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Offscreen, extract};
use engine_ui3d::focus::focus_pointer;
use engine_ui3d::*;
use std::path::{Path, PathBuf};

const SETTINGS: u64 = 2;
const CONTROLS: u64 = 3;
const DIALOG: u64 = 4;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn engine() -> Engine {
    Engine::builder().replace(Ui3dModule).build().unwrap()
}

fn sim() -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/ui-focus.scene.json")).unwrap();
    engine()
        .load_text(&text, None, 1, &repo().join("examples"))
        .unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> bevy_ecs::entity::Entity {
    sim.world
        .query::<(bevy_ecs::entity::Entity, &SceneId)>()
        .iter(&sim.world)
        .find(|(_, s)| s.0 == id)
        .unwrap()
        .0
}

fn focus(sim: &Sim) -> (u64, i32) {
    let f = &sim.world.resource::<UiFocus>().players[0];
    (f.panel, f.item)
}

fn widget(sim: &mut Sim, id: u64, item: usize) -> UiWidget {
    let e = entity(sim, id);
    sim.world.get::<UiContent>(e).unwrap().items[item].widget.clone()
}

fn slider(sim: &mut Sim, id: u64, item: usize) -> f32 {
    match widget(sim, id, item) {
        UiWidget::Slider { value, .. } => value,
        w => panic!("not a slider: {w:?}"),
    }
}

/// Sets action `name` to `value` from the next tick on, as a pad press would (recorded).
fn set(sim: &mut Sim, name: &str, value: f32) {
    let tick = sim.tick();
    let e = InputEvent {
        tick,
        input: None,
        action: Some(name.to_string()),
        value,
        ..InputEvent::default()
    };
    engine_input::feed(&mut sim.world, &[e]).unwrap();
}

/// Presses `name` for one tick and lets it go for one, collecting the UI events.
fn tap(sim: &mut Sim, name: &str) -> Vec<UiEvent> {
    set(sim, name, 1.0);
    sim.step();
    let events = sim.world.resource::<UiEvents>().0.clone();
    set(sim, name, 0.0);
    sim.step();
    events
}

#[test]
fn a_pad_alone_walks_the_settings_screen_and_moves_a_slider() {
    walk_the_settings_screen(sim());
}

/// UI-9 (decision 0534): the same menu moved onto a world canvas, unchanged, walks the same
/// way with the pad alone.
#[test]
fn a_pad_alone_walks_the_same_menu_on_a_world_canvas() {
    let mut s = sim();
    s.world.spawn((
        SceneId(90),
        UiCanvas {
            pixels: engine_core::spatial::Vec2 { x: 1280.0, y: 720.0 },
            ..UiCanvas::default()
        },
        engine_core::spatial::Transform::default(),
    ));
    for id in [SETTINGS, CONTROLS, DIALOG] {
        let e = entity(&mut s, id);
        s.world
            .entity_mut(e)
            .insert(engine_core::ui::UiOnCanvas { canvas: 90 });
    }
    s.step();
    assert!(
        engine_core::ui_screen::ScreenDrawHooks::collect(&s.world, false).is_empty(),
        "no panel is left on the screen"
    );
    assert!(
        extract(&s.world)
            .quads
            .iter()
            .map(|q| q.vertices.len())
            .sum::<usize>()
            > 400,
        "the panels are drawn on the canvas"
    );
    walk_the_settings_screen(s);
}

fn walk_the_settings_screen(mut s: Sim) {
    s.step();
    // Focus starts on the panel's `first` item: the music slider.
    assert_eq!(focus(&s), (SETTINGS, 1));
    for _ in 0..3 {
        tap(&mut s, "ui.right");
    }
    let music = slider(&mut s, SETTINGS, 1);
    assert!(
        (music - 0.65).abs() < 1e-5,
        "three steps of 1/20 from 0.5: {music}"
    );
    let events = tap(&mut s, "ui.down");
    assert_eq!(focus(&s), (SETTINGS, 2), "effects is below music");
    assert!(
        events
            .iter()
            .any(|e| e.kind == UiEventKind::Focus && e.item == "effects" && e.pointer == focus_pointer(0)),
        "{events:?}"
    );
    tap(&mut s, "ui.down");
    assert_eq!(focus(&s), (SETTINGS, 3));
    let events = tap(&mut s, "ui.accept");
    assert_eq!(
        widget(&mut s, SETTINGS, 3),
        UiWidget::Toggle {
            text: "SUBTITLES".into(),
            on: true
        }
    );
    assert!(
        events
            .iter()
            .any(|e| e.kind == UiEventKind::Toggle && e.value == 1.0)
    );
    // Into the list: up and down move its selection, scrolling to keep it in view, and
    // leave it at the last row.
    tap(&mut s, "ui.down");
    assert_eq!(focus(&s), (SETTINGS, 4));
    for _ in 0..3 {
        tap(&mut s, "ui.down");
    }
    match widget(&mut s, SETTINGS, 4) {
        UiWidget::List { selected, scroll, .. } => assert_eq!((selected, scroll), (3, 1.0)),
        w => panic!("{w:?}"),
    }
    tap(&mut s, "ui.down");
    assert_eq!(
        focus(&s),
        (SETTINGS, 5),
        "below the list: BACK (a tie goes to the first item)"
    );
    tap(&mut s, "ui.right");
    assert_eq!(focus(&s), (SETTINGS, 6), "QUIT is right of BACK");
    // The next tab is the controls panel; a held direction repeats.
    tap(&mut s, "ui.next_tab");
    assert_eq!(focus(&s), (CONTROLS, 1));
    tap(&mut s, "ui.down");
    assert_eq!(focus(&s), (CONTROLS, 2));
    let before = slider(&mut s, CONTROLS, 2);
    set(&mut s, "ui.right", 1.0);
    s.run(60);
    set(&mut s, "ui.right", 0.0);
    s.step();
    let steps = ((slider(&mut s, CONTROLS, 2) - before) / 0.095).round();
    // One step on the press, then at 0.4 s and every 0.1 s after: 7 or 8 in one second.
    assert!((7.0..=8.0).contains(&steps), "{steps} steps in a held second");
    tap(&mut s, "ui.prev_tab");
    assert_eq!(
        focus(&s),
        (SETTINGS, 1),
        "back to the settings panel's first item"
    );
}

#[test]
fn focus_survives_save_and_restore() {
    let mut s = sim();
    s.step();
    tap(&mut s, "ui.down");
    tap(&mut s, "ui.next_tab");
    // Restored in the middle of a held repeat.
    set(&mut s, "ui.down", 1.0);
    s.run(20);
    let saved = s.save_state();
    let mut again = sim();
    again.restore(&saved).unwrap();
    assert!(
        saved.scene.contains("\"UiFocus\""),
        "the saved scene holds the focus"
    );
    assert_eq!(again.state_hash(), s.state_hash());
    assert_eq!(
        again.world.resource::<UiFocus>(),
        s.world.resource::<UiFocus>(),
        "restored as it was"
    );
    for sim in [&mut s, &mut again] {
        sim.run(30);
        set(sim, "ui.down", 0.0);
        sim.step();
        tap(sim, "ui.accept");
    }
    assert_eq!(focus(&again), focus(&s));
    assert_eq!(again.state_hash(), s.state_hash());
    assert_eq!(focus(&s), (CONTROLS, 3), "held down reached the last item");
}

#[test]
fn a_dialog_traps_focus_and_gives_it_back() {
    let mut s = sim();
    s.step();
    for a in [
        "ui.down", "ui.down", "ui.down", "ui.down", "ui.down", "ui.down", "ui.down", "ui.down", "ui.right",
    ] {
        tap(&mut s, a);
    }
    assert_eq!(focus(&s), (SETTINGS, 6), "on QUIT");
    // Accept presses the button's action for the tick, as a click does.
    set(&mut s, "ui.accept", 1.0);
    s.step();
    assert!(
        s.world
            .resource::<engine_core::actions::ActionState>()
            .pressed("ask_quit")
    );
    set(&mut s, "ui.accept", 0.0);
    s.step();
    // The game opens the dialog: focus moves into it and stays there.
    let d = entity(&mut s, DIALOG);
    s.world.entity_mut(d).remove::<Inactive>();
    s.step();
    assert_eq!(focus(&s), (DIALOG, 1), "YES");
    for a in ["ui.up", "ui.down", "ui.next_tab", "ui.left"] {
        tap(&mut s, a);
        assert_eq!(focus(&s).0, DIALOG, "{a} stays in the dialog");
    }
    tap(&mut s, "ui.right");
    assert_eq!(focus(&s), (DIALOG, 2), "NO");
    // Cancel presses the dialog's cancel action; the game closes it and focus goes back.
    set(&mut s, "ui.cancel", 1.0);
    s.step();
    assert!(
        s.world
            .resource::<engine_core::actions::ActionState>()
            .pressed("close_dialog")
    );
    set(&mut s, "ui.cancel", 0.0);
    s.world.entity_mut(d).insert(Inactive);
    s.step();
    assert_eq!(focus(&s), (SETTINGS, 6), "back on QUIT");
    assert!(s.world.resource::<UiFocus>().players[0].returns.is_empty());
}

/// Queues the screen pointer at panel point (`x`, `y`) of `panel` for the next tick.
fn point(sim: &mut Sim, panel: u64, x: f32, y: f32) {
    let e = entity(sim, panel);
    let size = sim.world.get::<UiPanel>(e).unwrap().size;
    let node = sim.world.get::<UiNode>(e).unwrap().size;
    let (k, ox, oy) = engine_core::ui_screen::fit(size, node.x, node.y);
    let tick = sim.tick();
    let events: Vec<InputEvent> = [
        (POINTER_NODE, panel as f32),
        (POINTER_X, (ox + x * k) / node.x),
        (POINTER_Y, (oy + y * k) / node.y),
        (POINTER_DOWN, 0.0),
    ]
    .into_iter()
    .map(|(a, value)| InputEvent {
        tick,
        input: None,
        action: Some(a.to_string()),
        value,
        ..InputEvent::default()
    })
    .collect();
    engine_input::feed(&mut sim.world, &events).unwrap();
}

#[test]
fn the_pointer_moves_focus_only_when_it_comes_onto_an_item() {
    let mut s = sim();
    s.step();
    let e = entity(&mut s, CONTROLS);
    let panel = s.world.get::<UiPanel>(e).unwrap().clone();
    let content = s.world.get::<UiContent>(e).unwrap().clone();
    let r = s
        .world
        .resource::<UiRuntime>()
        .layout(CONTROLS, &panel, &content)
        .rects[3];
    point(&mut s, CONTROLS, r.x + r.w / 2.0, r.y + r.h / 2.0);
    s.step();
    assert_eq!(focus(&s), (CONTROLS, 3), "hovered VIBRATION");
    // A resting pointer does not pull focus back after a pad move.
    tap(&mut s, "ui.up");
    s.run(5);
    assert_eq!(focus(&s), (CONTROLS, 2));
}

/// Focus on the settings screen's music slider, 640 x 360.
#[test]
fn focus_ring_matches_its_reference() {
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let mut s = sim();
    s.run(60);
    let size = (640, 360);
    let mut off = Offscreen::new(&gpu, size.0, size.1, 4, repo().join("examples"));
    off.render(&gpu, &extract(&s.world), None).unwrap();
    let pixels = off.read_pixels(&gpu).unwrap();
    let path = repo().join("examples/reference/ui-focus.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, engine_render::assets::encode_png(size.0, size.1, &pixels)).unwrap();
        return;
    }
    let reference =
        engine_render::assets::decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    assert_eq!((reference.width, reference.height), size);
    let d = diff(&pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("ui-focus on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "ui-focus: {d:?} on {}",
        gpu.describe()
    );
}

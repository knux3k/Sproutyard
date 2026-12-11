//! World canvases catch up with the screen (UI-9, decision 0534) on
//! `examples/ui-canvas.scene.json`: UI-3's screen panel moved onto a world canvas is laid out,
//! drawn and pressed by the screen's code. The same presses give the same events and values
//! as on the screen; a ray hovers without a press; the player's scale and turned nodes apply on
//! the canvas; a paused game's canvas still answers; and a reference image.

use engine_agent::Engine;
use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::ui::UiNode;
use engine_core::ui_screen::{POINTER_DOWN, POINTER_NODE, POINTER_X, POINTER_Y};
use engine_input::InputEvent;
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Offscreen, extract};
use engine_ui3d::*;
use std::path::{Path, PathBuf};

/// The panel's scene id, the same in `ui-panels` (on the screen) and `ui-canvas`.
const PANEL: u64 = 3;
const CANVAS: u64 = 20;
const BUTTON: u64 = 23;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(name: &str) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples").join(name)).unwrap();
    let e = Engine::builder().replace(Ui3dModule).build().unwrap();
    let mut sim = e.load_text(&text, None, 1, &repo().join("examples")).unwrap();
    // Buttons press actions; a game with an action map has this resource already.
    if !sim.world.contains_resource::<engine_core::actions::ActionState>() {
        sim.world
            .insert_resource(engine_core::actions::ActionState::default());
    }
    sim
}

fn entity(sim: &mut Sim, id: u64) -> bevy_ecs::entity::Entity {
    sim.world
        .query::<(bevy_ecs::entity::Entity, &SceneId)>()
        .iter(&sim.world)
        .find(|(_, s)| s.0 == id)
        .unwrap()
        .0
}

fn rects(sim: &mut Sim) -> Vec<layout::Rect> {
    let e = entity(sim, PANEL);
    let panel = sim.world.get::<UiPanel>(e).unwrap().clone();
    let content = sim.world.get::<UiContent>(e).unwrap().clone();
    sim.world
        .resource::<UiRuntime>()
        .layout(PANEL, &panel, &content)
        .rects
        .clone()
}

fn content(sim: &mut Sim) -> UiContent {
    let e = entity(sim, PANEL);
    sim.world.get::<UiContent>(e).unwrap().clone()
}

/// Queues the screen pointer at panel point (`x`, `y`) of `ui-panels`'s screen panel.
fn screen_at(sim: &mut Sim, x: f32, y: f32, down: bool) {
    let e = entity(sim, PANEL);
    let panel = sim.world.get::<UiPanel>(e).unwrap().size;
    let node = sim.world.get::<UiNode>(e).unwrap().size;
    let (s, ox, oy) = engine_core::ui_screen::fit(panel, node.x, node.y);
    let tick = sim.tick();
    let events: Vec<InputEvent> = [
        (POINTER_NODE, PANEL as f32),
        (POINTER_X, (ox + x * s) / node.x),
        (POINTER_Y, (oy + y * s) / node.y),
        (POINTER_DOWN, if down { 1.0 } else { 0.0 }),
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

/// A ray from the camera (0, 0, 1.2) to canvas pixel (`px`, `py`). The canvas is 1.6 x 0.9 m
/// for 640 x 360 px (400 px per meter), centred at the origin facing +Z.
fn ray_to_pixel(px: f32, py: f32, pressed: bool) -> UiPointer {
    let target = [px / 400.0 - 0.8, 0.45 - py / 400.0, 0.0];
    let origin = [0.0, 0.0, 1.2];
    UiPointer {
        id: 0,
        kind: PointerKind::Ray,
        origin,
        direction: [target[0], target[1], target[2] - origin[2]],
        pressed,
        scroll: 0.0,
    }
}

/// A ray to panel point (`x`, `y`) of the canvas panel at player scale `k`. Its node is
/// anchored left, 24 px in, 250 x 300 px, holding the 0.5 x 0.6 m panel at 500 px per meter;
/// the scale grows it about its anchor as on a screen.
fn ray_to_panel(x: f32, y: f32, pressed: bool, k: f32) -> UiPointer {
    ray_to_pixel(k * (24.0 + 500.0 * x), 180.0 - 150.0 * k + 500.0 * k * y, pressed)
}

fn point(sim: &mut Sim, p: UiPointer) {
    sim.world.resource_mut::<UiPointers>().0 = vec![p];
}

fn events(sim: &Sim) -> Vec<(u64, String, UiEventKind, f32)> {
    sim.world
        .resource::<UiEvents>()
        .0
        .iter()
        .map(|e| (e.panel, e.item.clone(), e.kind, e.value))
        .collect()
}

fn canvas_vertices(sim: &Sim) -> Vec<engine_core::spatial::QuadVertex> {
    extract(&sim.world)
        .quads
        .iter()
        .flat_map(|q| q.vertices.iter().copied())
        .collect()
}

#[test]
fn the_panel_on_a_canvas_gives_the_same_events_as_on_the_screen() {
    let (mut screen, mut canvas) = (load("ui-panels.scene.json"), load("ui-canvas.scene.json"));
    screen.step();
    canvas.step();
    let rs = rects(&mut canvas);
    assert_eq!(rs, rects(&mut screen), "laid out alike");
    // On the screen nothing of the canvas panel is drawn; on the canvas it is.
    assert!(engine_core::ui_screen::ScreenDrawHooks::collect(&canvas.world, false).is_empty());
    let (l, r, cy) = layout::slider_track(rs[4], 0.03);
    let list = rs[6];
    let toggle = rs[3];
    let play = rs[1];
    // Slider drag, a list row, a toggle released off the panel, a button click.
    let steps: Vec<(f32, f32, bool)> = vec![
        (l, cy, true),
        (l + (r - l) * 0.75, cy, true),
        (l + (r - l) * 0.75, cy, false),
        (list.x + 0.05, list.y + 0.045 * 2.5, true),
        (list.x + 0.05, list.y + 0.045 * 2.5, false),
        (toggle.x + 0.01, toggle.y + toggle.h / 2.0, true),
        (0.6, 0.55, false),
        (play.x + play.w / 2.0, play.y + play.h / 2.0, false),
        (play.x + play.w / 2.0, play.y + play.h / 2.0, true),
        (play.x + play.w / 2.0, play.y + play.h / 2.0, false),
    ];
    let mut seen = 0;
    for (x, y, down) in steps {
        screen_at(&mut screen, x, y, down);
        point(&mut canvas, ray_to_panel(x, y, down, 1.0));
        screen.step();
        canvas.step();
        let (a, b) = (events(&screen), events(&canvas));
        assert_eq!(a, b, "same events at panel point ({x}, {y}) down {down}");
        seen += a.len();
    }
    assert!(seen >= 4, "the steps gave events: {seen}");
    assert_eq!(content(&mut screen), content(&mut canvas), "same values");
    assert_ne!(
        content(&mut canvas),
        content(&mut load("ui-canvas.scene.json")),
        "the values changed"
    );
}

#[test]
fn a_ray_hovers_without_a_press() {
    let mut s = load("ui-canvas.scene.json");
    s.step();
    let rs = rects(&mut s);
    let still = canvas_vertices(&s);
    // Over the panel's PLAY button: its hover colour is drawn, nothing is pressed.
    let play = rs[1];
    point(
        &mut s,
        ray_to_panel(play.x + play.w / 2.0, play.y + play.h / 2.0, false, 1.0),
    );
    s.step();
    assert!(events(&s).is_empty(), "{:?}", events(&s));
    assert_ne!(canvas_vertices(&s), still, "hover changes what is drawn");
    // Onto the turned button node: one hover event naming it, then nothing while it stays.
    point(&mut s, ray_to_pixel(480.0, 220.0, false));
    s.step();
    assert_eq!(
        events(&s),
        vec![(CANVAS, "start".to_string(), UiEventKind::Hover, BUTTON as f32)]
    );
    s.step();
    assert!(events(&s).is_empty());
    let pressed = |s: &Sim| {
        s.world
            .resource::<engine_core::actions::ActionState>()
            .value("start")
    };
    assert_eq!(pressed(&s), 0.0, "hovering does not press");
    point(&mut s, ray_to_pixel(480.0, 220.0, true));
    s.step();
    s.step();
    assert_eq!(pressed(&s), 1.0, "a press clicks it");
}

#[test]
fn turned_nodes_and_the_player_scale_apply_on_a_canvas() {
    let mut s = load("ui-canvas.scene.json");
    s.step();
    let rs = rects(&mut s);
    let play = rs[1];
    // The button (360..580 x 188..252 px) is turned 8 degrees anticlockwise about its centre
    // (470, 220): its bottom-right corner rises, so a point just inside the unturned corner is
    // off it.
    let pressed = |s: &Sim| {
        s.world
            .resource::<engine_core::actions::ActionState>()
            .value("start")
    };
    let corner = (580.0 - 4.0, 252.0 - 4.0);
    point(&mut s, ray_to_pixel(corner.0, corner.1, true));
    s.step();
    s.step();
    assert_eq!(pressed(&s), 0.0, "the unturned corner is off the turned button");
    point(&mut s, ray_to_pixel(0.0, 0.0, false));
    s.step();
    s.step();

    // The player's scale grows the canvas UI as on a screen: PLAY is pressed where the scale
    // puts it, and what is drawn grows.
    let before = canvas_vertices(&s);
    s.world
        .insert_resource(engine_core::ui::UiPlayerScale { scale: 1.25 });
    s.step();
    let after = canvas_vertices(&s);
    let width = |v: &[engine_core::spatial::QuadVertex]| {
        let xs = v.iter().map(|v| v.position[0]);
        xs.clone().fold(f32::MIN, f32::max) - xs.fold(f32::MAX, f32::min)
    };
    assert_eq!(
        width(&before),
        width(&after),
        "the canvas edge cuts the background that grew past it"
    );
    assert_ne!(before, after);
    let (x, y) = (play.x + play.w / 2.0, play.y + play.h / 2.0);
    point(&mut s, ray_to_panel(x, y, false, 1.25));
    s.step();
    point(&mut s, ray_to_panel(x, y, true, 1.25));
    s.step();
    point(&mut s, ray_to_panel(x, y, false, 1.25));
    s.step();
    assert!(
        events(&s)
            .iter()
            .any(|e| e.1 == "play" && e.2 == UiEventKind::Click),
        "{:?}",
        events(&s)
    );
}

#[test]
fn a_paused_game_s_canvas_and_world_panels_answer_a_press() {
    let mut s = load("ui-canvas.scene.json");
    s.world.insert_resource(engine_core::time::TimeControl {
        paused: true,
        ..Default::default()
    });
    for id in [PANEL, CANVAS] {
        let e = entity(&mut s, id);
        s.world.entity_mut(e).insert(engine_core::time::WhilePaused);
    }
    s.run(3);
    let rs = rects(&mut s);
    let play = rs[1];
    let (x, y) = (play.x + play.w / 2.0, play.y + play.h / 2.0);
    point(&mut s, ray_to_panel(x, y, true, 1.0));
    s.step();
    point(&mut s, ray_to_panel(x, y, false, 1.0));
    s.step();
    assert!(
        events(&s)
            .iter()
            .any(|e| e.1 == "play" && e.2 == UiEventKind::Click),
        "{:?}",
        events(&s)
    );
    assert!(
        s.world
            .resource::<engine_core::actions::ActionState>()
            .just_pressed("play"),
        "the pause menu's script sees its button this tick"
    );
    // A `WhilePaused` world panel keeps following its anchor while paused (CORE-11's live
    // pass, decision 0357); one without the marker stays where the pause found it.
    use engine_core::spatial::{Transform, Vec3};
    let at = |x: f32| Transform {
        translation: Vec3::new(x, 0.0, -1.0),
        ..Default::default()
    };
    let anchor = UiAnchor {
        target: engine_core::builtin::SceneRef(40),
        offset: Vec3::new(0.0, 0.5, 0.0),
        relative: false,
        smoothing: 0.0,
    };
    s.world.spawn((SceneId(40), at(0.0)));
    let live = s
        .world
        .spawn((
            SceneId(41),
            UiPanel::default(),
            UiContent::default(),
            anchor.clone(),
            at(0.0),
            engine_core::time::WhilePaused,
        ))
        .id();
    let frozen = s
        .world
        .spawn((
            SceneId(42),
            UiPanel::default(),
            UiContent::default(),
            anchor,
            at(0.0),
        ))
        .id();
    let target = entity(&mut s, 40);
    s.world.get_mut::<Transform>(target).unwrap().translation.x = 0.3;
    s.step();
    let x = |s: &Sim, e| s.world.get::<Transform>(e).unwrap().translation.x;
    assert_eq!(x(&s, live), 0.3, "the live panel follows");
    assert_eq!(x(&s, frozen), 0.0, "the rest of the world stays paused");
}

/// UI-3's panel, a title and a turned button on a world canvas, 640 x 360.
#[test]
fn the_canvas_matches_its_reference() {
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let mut s = load("ui-canvas.scene.json");
    s.run(60);
    let size = (640, 360);
    let mut off = Offscreen::new(&gpu, size.0, size.1, 4, repo().join("examples"));
    off.render(&gpu, &extract(&s.world), None).unwrap();
    let pixels = off.read_pixels(&gpu).unwrap();
    let path = repo().join("examples/reference/ui-canvas.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, engine_render::assets::encode_png(size.0, size.1, &pixels)).unwrap();
        return;
    }
    let reference =
        engine_render::assets::decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    assert_eq!((reference.width, reference.height), size);
    let d = diff(&pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("ui-canvas on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "ui-canvas: {d:?} on {}",
        gpu.describe()
    );
}

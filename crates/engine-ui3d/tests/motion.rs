//! Motion and HUD helpers (decisions 0531, 0536, 0537, 0538): show and hide transitions, a bar
//! that follows a world entity, slots with drag and drop, tooltips, stick scrolling and a panel
//! turning about another up axis. The scene is `tests/scenes/ui-motion.scene.json`.

use bevy_ecs::entity::Entity;
use engine_agent::Engine;
use engine_core::Sim;
use engine_core::actions::ActionState;
use engine_core::active::Inactive;
use engine_core::builtin::SimClock;
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3 as CVec3};
use engine_core::time::TimeControl;
use engine_core::ui::UiNode;
use engine_core::ui_motion::{UiFollow, UiTransition};
use engine_core::ui_screen::{POINTER_DOWN, POINTER_NODE, POINTER_X, POINTER_Y};
use engine_input::InputEvent;
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Offscreen, extract};
use engine_ui3d::*;
use std::path::{Path, PathBuf};

const CAMERA: u64 = 1;
const BANNER: u64 = 7;
const PACK_A: u64 = 6;
const PACK_B: u64 = 8;

fn here() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn load(scene: &str, dir: &Path) -> Sim {
    let text = std::fs::read_to_string(dir.join(scene)).unwrap();
    let e = Engine::builder().replace(Ui3dModule).build().unwrap();
    e.load_text(&text, None, 1, dir).unwrap()
}

fn sim() -> Sim {
    load("scenes/ui-motion.scene.json", &here())
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    sim.world
        .query::<(Entity, &SceneId)>()
        .iter(&sim.world)
        .find(|(_, s)| s.0 == id)
        .unwrap()
        .0
}

// --- transitions ---------------------------------------------------------------------------

fn banner(s: &Sim) -> Option<engine_render::extract::UiDraw> {
    extract(&s.world).ui.into_iter().find(|u| u.entity == BANNER)
}

#[test]
fn a_node_fades_slides_and_grows_into_place() {
    let mut s = sim();
    // Authored hidden and going to shown: nothing is drawn until the first tick turns it.
    assert!(banner(&s).is_none(), "progress 0 draws nothing");
    s.step();
    let e = entity(&mut s, BANNER);
    assert_eq!(
        s.world.get::<UiNode>(e).unwrap().offset.y,
        24.0,
        "the node itself is never changed"
    );
    s.run(9);
    // Ten ticks of twenty, linear: half way.
    let half = banner(&s).expect("drawn half way");
    let p = {
        let e = entity(&mut s, BANNER);
        let tick = s.world.resource::<SimClock>().tick;
        s.world.get::<UiTransition>(e).unwrap().progress(tick)
    };
    assert!((0.3..0.7).contains(&p), "{p}");
    // Grown about its top edge anchor's centre, then slid.
    let grow = 0.5 + 0.5 * p;
    let y = 24.0 + 0.5 * (30.0 - 30.0 * grow) - 60.0 * (1.0 - p);
    assert!((half.node.offset.y - y).abs() < 1e-3, "{:?} want {y}", half.node);
    assert!((half.node.size.x - 200.0 * grow).abs() < 1e-3, "{:?}", half.node);
    match half.look {
        engine_render::extract::UiLook::Rect { color } => assert!((color[3] - p).abs() < 1e-5, "{color:?}"),
        other => panic!("{other:?}"),
    }
    // Shown: the node as authored.
    s.run(15);
    let shown = banner(&s).unwrap();
    assert_eq!(shown.node.offset.y, 24.0);
    assert_eq!(shown.node.size.x, 200.0);
}

#[test]
fn a_hidden_node_is_inactive_and_comes_back_when_shown() {
    let mut s = sim();
    s.run(25);
    let e = entity(&mut s, BANNER);
    assert!(s.world.get::<Inactive>(e).is_none());
    s.world.get_mut::<UiTransition>(e).unwrap().shown = false;
    s.run(5);
    assert!(s.world.get::<Inactive>(e).is_none(), "still fading out");
    assert!(banner(&s).is_some());
    s.run(20);
    assert!(s.world.get::<Inactive>(e).is_some(), "hidden for good");
    assert!(banner(&s).is_none(), "an inactive node is not drawn");
    s.world.get_mut::<UiTransition>(e).unwrap().shown = true;
    s.step();
    assert!(
        s.world.get::<Inactive>(e).is_none(),
        "taken off the tick it is shown"
    );
    s.run(25);
    assert_eq!(banner(&s).unwrap().node.size.x, 200.0);
}

#[test]
fn a_transition_keeps_running_while_the_game_is_paused() {
    let mut s = sim();
    s.world.insert_resource(TimeControl {
        paused: true,
        ..TimeControl::default()
    });
    s.run(30);
    let e = entity(&mut s, BANNER);
    let tick = s.world.resource::<SimClock>().tick;
    assert_eq!(s.world.get::<UiTransition>(e).unwrap().progress(tick), 1.0);
}

#[test]
fn turning_round_mid_way_does_not_jump() {
    let mut s = sim();
    s.run(11);
    let e = entity(&mut s, BANNER);
    let before = {
        let tick = s.world.resource::<SimClock>().tick;
        s.world.get::<UiTransition>(e).unwrap().progress(tick)
    };
    s.world.get_mut::<UiTransition>(e).unwrap().shown = false;
    s.step();
    let tick = s.world.resource::<SimClock>().tick;
    let after = s.world.get::<UiTransition>(e).unwrap().progress(tick);
    assert!(
        (before - after).abs() < 0.1 && after < before + 1e-6,
        "{before} {after}"
    );
}

// --- following a world entity --------------------------------------------------------------

fn gpu() -> Option<engine_render::Gpu> {
    match engine_render::Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

const SIZE: (u32, u32) = (640, 360);

fn render(gpu: &engine_render::Gpu, s: &Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, SIZE.0, SIZE.1, 4, here());
    off.render(gpu, &extract(&s.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

/// Centre of the magenta pixels, the health bar's colour, and how many there are.
fn bar_centre(pixels: &[u8]) -> (f32, f32, usize) {
    let (mut sx, mut sy, mut n) = (0.0f64, 0.0f64, 0usize);
    for (i, px) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if px[0] > 200 && px[1] < 60 && px[2] > 200 {
            sx += (i as u32 % SIZE.0) as f64 + 0.5;
            sy += (i as u32 / SIZE.0) as f64 + 0.5;
            n += 1;
        }
    }
    if n == 0 {
        return (f32::NAN, f32::NAN, 0);
    }
    ((sx / n as f64) as f32, (sy / n as f64) as f32, n)
}

/// Where the bar must be: the walker's point projected by the frame's own camera.
fn expected(s: &Sim) -> (f32, f32) {
    let frame = extract(&s.world);
    let v = frame.cameras[0].view(SIZE.0 as f32 / SIZE.1 as f32);
    let clip = v.proj * v.view * glam::Vec4::new(-1.5, 0.8 + 1.1, 0.0, 1.0);
    (
        (clip.x / clip.w * 0.5 + 0.5) * SIZE.0 as f32,
        (0.5 - clip.y / clip.w * 0.5) * SIZE.1 as f32 - 10.0,
    )
}

fn check_reference(name: &str, pixels: &[u8], gpu: &engine_render::Gpu) {
    let path = here().join("reference").join(name);
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, engine_render::assets::encode_png(SIZE.0, SIZE.1, pixels)).unwrap();
        return;
    }
    let reference =
        engine_render::assets::decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    assert_eq!((reference.width, reference.height), SIZE);
    let d = diff(pixels, &reference.rgba, REFERENCE_THRESHOLD);
    assert!(
        within_reference_tolerance(&d),
        "{name}: {d:?} on {}",
        gpu.describe()
    );
}

fn move_camera(s: &mut Sim, x: f32, z: f32) {
    let e = entity(s, CAMERA);
    s.world.get_mut::<Transform>(e).unwrap().translation = CVec3::new(x, 1.5, z);
}

#[test]
fn a_followed_bar_stays_over_its_entity_from_two_camera_positions() {
    let Some(gpu) = gpu() else { return };
    let mut centres = Vec::new();
    for (name, (cx, cz)) in [("ui-motion-a.png", (0.0, 6.0)), ("ui-motion-b.png", (2.5, 5.0))] {
        let mut s = sim();
        move_camera(&mut s, cx, cz);
        s.run(10);
        let pixels = render(&gpu, &s);
        let (x, y, n) = bar_centre(&pixels);
        // 80 x 8 pixels of bar, less where the banner or a tip might cover it: none do.
        assert!(n > 600, "{name}: only {n} bar pixels");
        let (ex, ey) = expected(&s);
        assert!(
            (x - ex).abs() < 1.5 && (y - ey).abs() < 1.5,
            "{name}: bar at ({x}, {y}), want ({ex}, {ey})"
        );
        centres.push((x, y));
        check_reference(name, &pixels, &gpu);
    }
    assert!(
        (centres[0].0 - centres[1].0).abs() > 20.0,
        "the camera moved, so the bar did: {centres:?}"
    );
}

#[test]
fn a_followed_bar_moves_with_its_entity_and_goes_with_it() {
    let mut s = sim();
    s.step();
    let at = |s: &Sim| {
        extract(&s.world)
            .ui
            .iter()
            .find(|u| u.entity == 5)
            .and_then(|u| u.follow)
    };
    let first = at(&s).expect("followed");
    assert_eq!(first.offset, [0.0, -10.0]);
    assert!(
        (first.world[1] - 1.9).abs() < 1e-5 && (first.world[0] + 1.5).abs() < 1e-5,
        "{first:?}"
    );
    let e = entity(&mut s, 4);
    s.world.get_mut::<Transform>(e).unwrap().translation = CVec3::new(0.5, 0.8, -2.0);
    let moved = at(&s).unwrap();
    assert!(
        moved
            .world
            .iter()
            .zip([0.5, 1.9, -2.0])
            .all(|(a, b)| (a - b).abs() < 1e-5),
        "{moved:?}"
    );
    // Off, or gone: the bar is not drawn.
    s.world.entity_mut(e).insert(engine_core::active::Off);
    assert!(at(&s).is_none());
    assert!(extract(&s.world).ui.iter().all(|u| u.entity != 5));
    s.world.entity_mut(e).remove::<engine_core::active::Off>();
    let bar = entity(&mut s, 5);
    s.world.get_mut::<UiFollow>(bar).unwrap().target = engine_core::builtin::SceneRef(999);
    assert!(
        extract(&s.world).ui.iter().all(|u| u.entity != 5),
        "a missing target hides the bar"
    );
}

// --- slots, drag and drop, tooltips ----------------------------------------------------------

/// Queues the screen pointer on panel `id` at panel point (`x`, `y`) for the next tick.
fn point(sim: &mut Sim, id: u64, x: f32, y: f32, down: bool) {
    let e = entity(sim, id);
    let panel = sim.world.get::<UiPanel>(e).unwrap().size;
    let node = sim.world.get::<UiNode>(e).unwrap().size;
    let (s, ox, oy) = engine_core::ui_screen::fit(panel, node.x, node.y);
    let tick = sim.tick();
    let events: Vec<InputEvent> = [
        (POINTER_NODE, id as f32),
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

/// Panel point of the middle of slot `n` of panel `id`.
fn slot_centre(sim: &mut Sim, id: u64, n: usize) -> (f32, f32) {
    let e = entity(sim, id);
    let panel = sim.world.get::<UiPanel>(e).unwrap().clone();
    let content = sim.world.get::<UiContent>(e).unwrap().clone();
    let lay = sim.world.resource::<UiRuntime>().layout(id, &panel, &content);
    let r = layout::slot_rect(lay.rects[0], panel.text_size, 3, n);
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

fn slots(sim: &mut Sim, id: u64) -> Vec<String> {
    let e = entity(sim, id);
    match &sim.world.get::<UiContent>(e).unwrap().items[0].widget {
        UiWidget::Slots { slots, .. } => slots.clone(),
        other => panic!("{other:?}"),
    }
}

fn selected(sim: &mut Sim, id: u64) -> i32 {
    let e = entity(sim, id);
    match &sim.world.get::<UiContent>(e).unwrap().items[0].widget {
        UiWidget::Slots { selected, .. } => *selected,
        other => panic!("{other:?}"),
    }
}

/// A drag: press on slot `from` of panel `a`, move over slot `to` of panel `b`, release.
fn drag(sim: &mut Sim, (a, from): (u64, usize), (b, to): (u64, usize)) {
    let (fx, fy) = slot_centre(sim, a, from);
    point(sim, a, fx, fy, true);
    sim.step();
    let (tx, ty) = slot_centre(sim, b, to);
    point(sim, b, tx, ty, true);
    sim.step();
    point(sim, b, tx, ty, false);
    sim.step();
}

#[test]
fn a_dragged_item_changes_slots_across_panels_and_swaps_within_one() {
    let mut s = sim();
    s.step();
    let start = s.state_hash();
    assert_eq!(slots(&mut s, PACK_A), ["AXE", "ROPE", "GEM", "", "", ""]);

    // To an empty slot of the other panel: moved.
    drag(&mut s, (PACK_A, 0), (PACK_B, 4));
    assert_eq!(slots(&mut s, PACK_A), ["", "ROPE", "GEM", "", "", ""]);
    assert_eq!(slots(&mut s, PACK_B), ["", "", "", "", "AXE", ""]);
    let events = s.world.resource::<UiEvents>().0.clone();
    let kinds: Vec<_> = events.iter().map(|e| (e.panel, e.kind, e.value)).collect();
    assert!(kinds.contains(&(PACK_A, UiEventKind::Drag, 0.0)), "{kinds:?}");
    assert!(kinds.contains(&(PACK_B, UiEventKind::Drop, 4.0)), "{kinds:?}");

    // Onto an occupied slot of the same panel: swapped.
    drag(&mut s, (PACK_A, 1), (PACK_A, 2));
    assert_eq!(slots(&mut s, PACK_A), ["", "GEM", "ROPE", "", "", ""]);

    // Dropped on nothing, on a gap or on an empty source: nothing moves.
    let (x, y) = slot_centre(&mut s, PACK_A, 1);
    point(&mut s, PACK_A, x, y, true);
    s.step();
    point(&mut s, PACK_A, 0.29, 0.19, true);
    s.step();
    point(&mut s, PACK_A, 0.29, 0.19, false);
    s.step();
    assert_eq!(slots(&mut s, PACK_A), ["", "GEM", "ROPE", "", "", ""]);
    drag(&mut s, (PACK_A, 3), (PACK_A, 1));
    assert_eq!(
        slots(&mut s, PACK_A),
        ["", "GEM", "ROPE", "", "", ""],
        "an empty slot carries nothing"
    );

    // A click selects.
    let (x, y) = slot_centre(&mut s, PACK_A, 2);
    point(&mut s, PACK_A, x, y, true);
    s.step();
    point(&mut s, PACK_A, x, y, false);
    s.step();
    assert_eq!(selected(&mut s, PACK_A), 2);

    // Saved and hashed, and the recorded pointer replays to the same state.
    let end = s.state_hash();
    assert_ne!(start, end);
    assert!(s.snapshot().to_text().contains("\"AXE\""));
    let recording = engine_input::recording(&s.world);
    let mut again = sim();
    again.step();
    engine_input::feed(&mut again.world, &recording.events).unwrap();
    while again.tick() < s.tick() {
        again.step();
    }
    assert_eq!(again.state_hash(), end, "the recorded drags replay");
}

#[test]
fn a_dragged_item_is_drawn_lifted_with_its_name_at_the_pointer() {
    let mut s = sim();
    s.step();
    let plain = s.world.resource::<UiRuntime>().cached_panels();
    let _ = plain;
    let quads = |s: &mut Sim, id: u64| {
        let e = entity(s, id);
        let panel = s.world.get::<UiPanel>(e).unwrap().clone();
        let content = s.world.get::<UiContent>(e).unwrap().clone();
        s.world
            .resource::<UiRuntime>()
            .quads(id, &panel, &content)
            .quads
            .len()
    };
    let before = quads(&mut s, PACK_B);
    let (x, y) = slot_centre(&mut s, PACK_A, 0);
    point(&mut s, PACK_A, x, y, true);
    s.step();
    let (tx, ty) = slot_centre(&mut s, PACK_B, 1);
    point(&mut s, PACK_B, tx, ty, true);
    s.step();
    // The name rides over panel B (a box and its letters), the source slot lost its label.
    assert!(
        quads(&mut s, PACK_B) > before + 3,
        "{} {before}",
        quads(&mut s, PACK_B)
    );
    let overlay = s.world.resource::<UiRuntime>();
    assert!(overlay.cached_panels() >= 2);
}

#[test]
fn a_tooltip_shows_after_a_rest_and_goes_when_the_pointer_moves() {
    let mut s = sim();
    s.step();
    let tip_quads = |s: &mut Sim| {
        let e = entity(s, PACK_A);
        let panel = s.world.get::<UiPanel>(e).unwrap().clone();
        let content = s.world.get::<UiContent>(e).unwrap().clone();
        s.world
            .resource::<UiRuntime>()
            .quads(PACK_A, &panel, &content)
            .quads
            .len()
    };
    let none = tip_quads(&mut s);
    let (x, y) = slot_centre(&mut s, PACK_A, 0);
    for _ in 0..3 {
        point(&mut s, PACK_A, x, y, false);
        s.step();
    }
    assert_eq!(tip_quads(&mut s), none, "not yet: the delay is five ticks");
    for _ in 0..4 {
        point(&mut s, PACK_A, x, y, false);
        s.step();
    }
    let shown = tip_quads(&mut s);
    // "AXE: CHOPS" is a box and ten characters, nine of them with a shape.
    assert!(shown >= none + 10, "{shown} {none}");
    // The slot's own tip, then the item's for another slot, then none on a gap.
    let (x2, y2) = slot_centre(&mut s, PACK_A, 1);
    for _ in 0..6 {
        point(&mut s, PACK_A, x2, y2, false);
        s.step();
    }
    let other = tip_quads(&mut s);
    assert!(
        other > none && other < shown,
        "BAG is shorter than AXE: CHOPS: {other}"
    );
    // A press ends it (an empty slot, so no drag starts and nothing else changes).
    let (x3, y3) = slot_centre(&mut s, PACK_A, 3);
    for _ in 0..6 {
        point(&mut s, PACK_A, x3, y3, false);
        s.step();
    }
    assert_eq!(tip_quads(&mut s), other, "the item's tip on an empty slot");
    point(&mut s, PACK_A, x3, y3, true);
    s.step();
    assert_eq!(tip_quads(&mut s), none, "no tip while pressing");
    point(&mut s, PACK_A, x3, y3, false);
    s.step();
    point(&mut s, PACK_A, 0.001, 0.001, false);
    s.step();
    assert_eq!(tip_quads(&mut s), none, "none off the items");
}

// --- scrolling -----------------------------------------------------------------------------

#[test]
fn a_stick_scrolls_the_list_under_the_pointer_and_the_dead_zone_holds() {
    let mut s = sim();
    let e = entity(&mut s, PACK_A);
    s.world.get_mut::<UiContent>(e).unwrap().items = vec![UiItem::new(
        "rows",
        UiWidget::List {
            rows: (0..10).map(|n| format!("ROW {n}")).collect(),
            visible: 3,
            scroll: 0.0,
            selected: -1,
        },
    )];
    s.world.insert_resource(UiScrollStick::default());
    let scroll = |s: &mut Sim| {
        let e = entity(s, PACK_A);
        match &s.world.get::<UiContent>(e).unwrap().items[0].widget {
            UiWidget::List { scroll, .. } => *scroll,
            other => panic!("{other:?}"),
        }
    };
    let axis = |s: &mut Sim, v: f32| {
        let tick = s.tick();
        engine_input::feed(
            &mut s.world,
            &[InputEvent {
                tick,
                input: None,
                action: Some("ui.scroll".into()),
                value: v,
                ..InputEvent::default()
            }],
        )
        .unwrap();
    };
    s.step();
    let panel = s.world.get::<UiPanel>(e).unwrap().size;
    let hover = |s: &mut Sim| point(s, PACK_A, panel.x / 2.0, 0.05, false);
    // Inside the dead zone: nothing.
    for _ in 0..10 {
        hover(&mut s);
        axis(&mut s, 0.1);
        s.step();
    }
    assert_eq!(scroll(&mut s), 0.0);
    // Full deflection: 12 rows a second at 60 ticks, 0.2 a tick.
    for _ in 0..10 {
        hover(&mut s);
        axis(&mut s, 1.0);
        s.step();
    }
    assert!((scroll(&mut s) - 2.0).abs() < 1e-3, "{}", scroll(&mut s));
    // Half way between the dead zone and full: half the rate. Up scrolls back, never past 0.
    for _ in 0..10 {
        hover(&mut s);
        axis(&mut s, -0.6);
        s.step();
    }
    assert!((scroll(&mut s) - 1.0).abs() < 1e-3, "{}", scroll(&mut s));
    for _ in 0..40 {
        hover(&mut s);
        axis(&mut s, -1.0);
        s.step();
    }
    assert_eq!(scroll(&mut s), 0.0);
    for _ in 0..200 {
        hover(&mut s);
        axis(&mut s, 1.0);
        s.step();
    }
    assert_eq!(scroll(&mut s), 7.0, "10 rows, 3 visible: the last position is 7");
    assert!(s.world.get_resource::<ActionState>().is_some());
}

// --- a panel turning about another up axis ---------------------------------------------------

fn panel_world() -> Sim {
    load("../../../examples/ui-panels.scene.json", &here())
}

fn turned(s: &mut Sim) -> (glam::Vec3, glam::Vec3) {
    let e = entity(s, 2);
    let q = s.world.get::<Transform>(e).unwrap().rotation;
    let q = glam::Quat::from_xyzw(q.x, q.y, q.z, q.w);
    (q * glam::Vec3::Y, q * glam::Vec3::Z)
}

fn close(a: glam::Vec3, b: glam::Vec3) -> bool {
    (a - b).length() < 1e-4
}

#[test]
fn a_yaw_panel_turns_about_the_axis_it_is_given() {
    let mut s = panel_world();
    let panel = entity(&mut s, 2);
    s.world.get_mut::<UiPanel>(panel).unwrap().face = UiFace::Yaw;
    let cam = entity(&mut s, CAMERA);
    s.world.get_mut::<Transform>(cam).unwrap().translation = CVec3::new(3.0, 0.0, 2.0);
    // World up: it stays upright and turns toward the camera's side only.
    s.step();
    let (up, front) = turned(&mut s);
    assert!(close(up, glam::Vec3::Y), "{up}");
    assert!(front.y.abs() < 1e-6 && front.x > 0.0 && front.z > 0.0, "{front}");

    // Up is +Z: it stands on that axis, and its front is toward the camera in the X-Y plane.
    s.world.entity_mut(panel).insert(UiFaceAxis {
        axis: CVec3::new(0.0, 0.0, 1.0),
        from: 0,
    });
    s.step();
    let (up, front) = turned(&mut s);
    assert!(close(up, glam::Vec3::Z), "{up}");
    assert!(close(front, glam::Vec3::X), "{front}");

    // Up is the camera entity's own +Y, which is world +Z once it is turned a quarter about X.
    let q = std::f32::consts::FRAC_PI_4;
    s.world.get_mut::<Transform>(cam).unwrap().rotation = engine_core::spatial::Quat {
        x: q.sin(),
        y: 0.0,
        z: 0.0,
        w: q.cos(),
    };
    s.world.entity_mut(panel).insert(UiFaceAxis {
        axis: CVec3::new(0.0, 1.0, 0.0),
        from: CAMERA,
    });
    s.step();
    let (up, front) = turned(&mut s);
    assert!(close(up, glam::Vec3::Z), "{up}");
    assert!(close(front, glam::Vec3::X), "{front}");

    // Full facing keeps the axis up as well.
    s.world.get_mut::<UiPanel>(panel).unwrap().face = UiFace::Camera;
    s.step();
    let (up, front) = turned(&mut s);
    assert!(up.z > 0.8 && up.y.abs() < 1e-5, "{up}");
    let want = (glam::Vec3::new(3.0, 0.0, 2.0) - glam::Vec3::new(-0.55, 0.0, 0.0)).normalize();
    assert!(close(front, want), "{front} {want}");
}

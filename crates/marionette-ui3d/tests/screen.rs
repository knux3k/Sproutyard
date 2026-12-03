//! Panels on the screen (decisions 0524, 0525): the same panel data as a world panel, placed
//! by a `UiNode`. Same layout, same values and events, presses as recorded input, and a
//! reference image of both side by side (`examples/ui-panels.scene.json`).

use marionette_agent::Engine;
use marionette_core::Sim;
use marionette_core::scene::SceneId;
use marionette_core::ui::UiNode;
use marionette_core::ui_screen::{POINTER_DOWN, POINTER_NODE, POINTER_X, POINTER_Y, ScreenDrawHooks};
use marionette_input::InputEvent;
use marionette_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use marionette_render::extract::UiLook;
use marionette_render::{Offscreen, extract};
use marionette_ui3d::screen::{SCREEN_POINTER, panel_point};
use marionette_ui3d::*;
use std::path::{Path, PathBuf};

const WORLD: u64 = 2;
const SCREEN: u64 = 3;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sim() -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/ui-panels.scene.json")).unwrap();
    let e = Engine::builder().replace(Ui3dModule).build().unwrap();
    e.load_text(&text, None, 1, &repo().join("examples")).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> bevy_ecs::entity::Entity {
    sim.world
        .query::<(bevy_ecs::entity::Entity, &SceneId)>()
        .iter(&sim.world)
        .find(|(_, s)| s.0 == id)
        .unwrap()
        .0
}

fn rects(sim: &mut Sim, id: u64) -> Vec<layout::Rect> {
    let e = entity(sim, id);
    let panel = sim.world.get::<UiPanel>(e).unwrap().clone();
    let content = sim.world.get::<UiContent>(e).unwrap().clone();
    sim.world
        .resource::<UiRuntime>()
        .layout(id, &panel, &content)
        .rects
        .clone()
}

fn value(sim: &mut Sim, id: u64, item: usize) -> f32 {
    let e = entity(sim, id);
    match &sim.world.get::<UiContent>(e).unwrap().items[item].widget {
        UiWidget::Slider { value, .. } => *value,
        UiWidget::List { selected, .. } => *selected as f32,
        UiWidget::Toggle { on, .. } => f32::from(u8::from(*on)),
        _ => f32::NAN,
    }
}

/// Queues the screen pointer at panel point (`x`, `y`) for the next tick, as the window does.
fn screen_at(sim: &mut Sim, x: f32, y: f32, down: bool) {
    let e = entity(sim, SCREEN);
    let panel = sim.world.get::<UiPanel>(e).unwrap().size;
    let node = sim.world.get::<UiNode>(e).unwrap().size;
    let (s, ox, oy) = marionette_core::ui_screen::fit(panel, node.x, node.y);
    let tick = sim.tick();
    let events: Vec<InputEvent> = [
        (POINTER_NODE, SCREEN as f32),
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
    })
    .collect();
    marionette_input::feed(&mut sim.world, &events).unwrap();
}

/// A ray from the camera (0, 0, 1.2) to world panel point (`x`, `y`).
fn ray_at(x: f32, y: f32, pressed: bool) -> UiPointer {
    // The world panel is 0.5 x 0.6 centred at (-0.55, 0, 0) facing +Z.
    let target = [-0.55 + x - 0.25, 0.3 - y, 0.0];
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

#[test]
fn the_same_panel_lays_out_alike_on_the_screen_and_in_the_world() {
    let mut s = sim();
    s.step();
    let world = rects(&mut s, WORLD);
    assert_eq!(world, rects(&mut s, SCREEN));
    // Pinned: two columns of 0.225 m, the title across both, buttons side by side.
    let r = |i: usize| {
        let r = world[i];
        [r.x, r.y, r.w, r.h].map(|v| (v * 1000.0).round() / 1000.0)
    };
    assert_eq!(r(0), [0.02, 0.02, 0.46, 0.05]);
    assert_eq!(r(1), [0.02, 0.08, 0.225, 0.06]);
    assert_eq!(r(2), [0.255, 0.08, 0.225, 0.06]);
    assert_eq!(r(6), [0.02, 0.348, 0.46, 0.135]);
    // On the screen the 0.5 x 0.6 m panel fills its 250 x 300 px node: 500 px per meter.
    let drawn = ScreenDrawHooks::collect(&s.world, true);
    assert_eq!(drawn.len(), 1, "only the screen panel is drawn on the screen");
    assert_eq!(drawn[0].entity, SCREEN);
    let (k, ox, oy) = marionette_core::ui_screen::fit(drawn[0].units, 250.0, 300.0);
    assert!(
        (k - 500.0).abs() < 1e-3 && ox.abs() < 1e-3 && oy.abs() < 1e-3,
        "{k} {ox} {oy}"
    );
    assert!(drawn[0].quads.len() > 50, "{}", drawn[0].quads.len());
    // The world draws only the world panel; the screen UI holds the screen panel.
    let frame = extract(&s.world);
    let world_quads: usize = frame.quads.iter().map(|q| q.vertices.len() / 4).sum();
    assert_eq!(world_quads, drawn[0].quads.len(), "same quads in both places");
    assert!(
        frame
            .ui
            .iter()
            .any(|u| u.entity == SCREEN && matches!(u.look, UiLook::Quads { .. }))
    );
    // A click at a node point maps back to the same panel meters.
    assert_eq!(
        panel_point(drawn[0].units, drawn[0].node.size, 0.5, 0.5),
        (0.25, 0.3)
    );
}

#[test]
fn values_change_alike_from_both_pointers_and_are_hashed_and_saved() {
    let mut s = sim();
    s.step();
    let rs = rects(&mut s, WORLD);
    let (l, r, cy) = layout::slider_track(rs[4], 0.03);
    let start = s.state_hash();

    // World: drag the volume slider from its left end to three quarters.
    s.world.resource_mut::<UiPointers>().0 = vec![ray_at(l, cy, true)];
    s.step();
    s.world.resource_mut::<UiPointers>().0 = vec![ray_at(l + (r - l) * 0.75, cy, true)];
    s.step();
    s.world.resource_mut::<UiPointers>().0 = vec![ray_at(l + (r - l) * 0.75, cy, false)];
    s.step();
    // Screen: the same drag through the recorded screen pointer.
    screen_at(&mut s, l, cy, true);
    s.step();
    screen_at(&mut s, l + (r - l) * 0.75, cy, true);
    s.step();
    let events = s.world.resource::<UiEvents>().0.clone();
    assert!(
        events
            .iter()
            .any(|e| e.panel == SCREEN && e.kind == UiEventKind::Slide && e.pointer == SCREEN_POINTER),
        "{events:?}"
    );
    screen_at(&mut s, l + (r - l) * 0.75, cy, false);
    s.step();
    let (w, sc) = (value(&mut s, WORLD, 4), value(&mut s, SCREEN, 4));
    assert!((w - 0.75).abs() < 0.01, "{w}");
    assert_eq!(w, sc, "same drag, same value");

    // A list row and a toggle on the screen; a dragged-off release does not click.
    let list = rs[6];
    screen_at(&mut s, list.x + 0.05, list.y + 0.045 * 2.5, true);
    s.step();
    screen_at(&mut s, list.x + 0.05, list.y + 0.045 * 2.5, false);
    s.step();
    assert_eq!(value(&mut s, SCREEN, 6), 2.0);
    let toggle = rs[3];
    screen_at(&mut s, toggle.x + 0.01, toggle.y + toggle.h / 2.0, true);
    s.step();
    screen_at(&mut s, 0.6, 0.7, false);
    s.step();
    assert_eq!(value(&mut s, SCREEN, 3), 1.0, "released off the panel: still on");

    // Hashed and saved: the values differ from the start, a scene save holds them, and the
    // input recording replays to the same hash.
    let end = s.state_hash();
    assert_ne!(start, end);
    let saved = s.snapshot().to_text();
    // Entities are saved in id order with their name last: the screen panel's components
    // lie between the two names.
    let screen_part = &saved[saved.find("world panel").unwrap()..saved.find("screen panel").unwrap()];
    let volume = screen_part.find("VOLUME").unwrap();
    assert!(
        screen_part[volume..].contains(&format!("\"value\": {sc}")),
        "the saved screen slider holds its value {sc}: {}",
        &screen_part[volume..volume + 120]
    );
    let recording = marionette_input::recording(&s.world);
    let mut again = sim();
    // World pointers are level state set by the test, not input: give the same ones.
    again.step();
    again.world.resource_mut::<UiPointers>().0 = vec![ray_at(l, cy, true)];
    again.step();
    again.world.resource_mut::<UiPointers>().0 = vec![ray_at(l + (r - l) * 0.75, cy, true)];
    again.step();
    again.world.resource_mut::<UiPointers>().0 = vec![ray_at(l + (r - l) * 0.75, cy, false)];
    marionette_input::feed(
        &mut again.world,
        &recording
            .events
            .iter()
            .filter(|e| e.tick >= 4)
            .cloned()
            .collect::<Vec<_>>(),
    )
    .unwrap();
    while again.tick() < s.tick() {
        again.step();
    }
    assert_eq!(again.state_hash(), end, "the recorded screen presses replay");
}

/// The world panel (left) and the same panel on the screen (right), 640 x 360.
#[test]
fn screen_and_world_panels_match_their_reference() {
    let gpu = match marionette_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("MARIONETTE_REQUIRE_GPU").as_deref() != Ok("1") => {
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
    let path = repo().join("examples/reference/ui-panels.png");
    if std::env::var("MARIONETTE_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(
            &path,
            marionette_render::assets::encode_png(size.0, size.1, &pixels),
        )
        .unwrap();
        return;
    }
    let reference =
        marionette_render::assets::decode_png(&std::fs::read(&path).expect("reference image exists"))
            .unwrap();
    assert_eq!((reference.width, reference.height), size);
    let d = diff(&pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("ui-panels on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "ui-panels: {d:?} on {}",
        gpu.describe()
    );
}

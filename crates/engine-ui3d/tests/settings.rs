//! Containers, more widgets and themes (UI-8, decisions 0532, 0533) on
//! `examples/ui-settings.scene.json`: a settings screen built only from containers (rows,
//! columns, tab pages, a scroll area) with a radio group, a dropdown, an icon and buttons. The
//! layout is pinned; pointer and pad presses change tabs, the radio group and the dropdown;
//! the wheel and focus scroll; values are saved and hashed; a changed `UiTheme` restyles the
//! screen in a second reference image; a 10,000-row list stays within its tick budget.

use engine_agent::Engine;
use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::Color;
use engine_core::ui::UiNode;
use engine_core::ui_screen::{POINTER_DOWN, POINTER_NODE, POINTER_SCROLL, POINTER_X, POINTER_Y};
use engine_input::InputEvent;
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Offscreen, extract};
use engine_ui3d::layout::Rect;
use engine_ui3d::*;
use std::path::{Path, PathBuf};

const PANEL: u64 = 2;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn engine() -> Engine {
    Engine::builder().replace(Ui3dModule).build().unwrap()
}

fn sim() -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/ui-settings.scene.json")).unwrap();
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

fn content(sim: &mut Sim) -> UiContent {
    let e = entity(sim, PANEL);
    sim.world.get::<UiContent>(e).unwrap().clone()
}

/// Index of the item named `id`.
fn at(sim: &mut Sim, id: &str) -> usize {
    content(sim).items.iter().position(|i| i.id == id).unwrap()
}

fn widget(sim: &mut Sim, id: &str) -> UiWidget {
    let i = at(sim, id);
    content(sim).items[i].widget.clone()
}

fn layout(sim: &mut Sim) -> std::sync::Arc<layout::Layout> {
    let e = entity(sim, PANEL);
    let panel = sim.world.get::<UiPanel>(e).unwrap().clone();
    let c = content(sim);
    sim.world.resource::<UiRuntime>().layout(PANEL, &panel, &c)
}

fn rect(sim: &mut Sim, id: &str) -> Rect {
    let i = at(sim, id);
    layout(sim).rects[i]
}

fn centre(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// Sets recorded actions from the next tick on.
fn feed(sim: &mut Sim, actions: &[(&str, f32)]) {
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

/// The screen pointer at panel point (`x`, `y`), pressed or not, for the next tick.
fn pointer(sim: &mut Sim, x: f32, y: f32, down: bool, scroll: f32) {
    let e = entity(sim, PANEL);
    let size = sim.world.get::<UiPanel>(e).unwrap().size;
    let node = sim.world.get::<UiNode>(e).unwrap().size;
    let (k, ox, oy) = engine_core::ui_screen::fit(size, node.x, node.y);
    feed(
        sim,
        &[
            (POINTER_NODE, PANEL as f32),
            (POINTER_X, (ox + x * k) / node.x),
            (POINTER_Y, (oy + y * k) / node.y),
            (POINTER_DOWN, if down { 1.0 } else { 0.0 }),
            (POINTER_SCROLL, scroll),
        ],
    );
}

/// A click at panel point (`x`, `y`): press for a tick, let go for a tick.
fn click(sim: &mut Sim, (x, y): (f32, f32)) -> Vec<UiEvent> {
    pointer(sim, x, y, true, 0.0);
    sim.step();
    let mut events = sim.world.resource::<UiEvents>().0.clone();
    pointer(sim, x, y, false, 0.0);
    sim.step();
    events.extend(sim.world.resource::<UiEvents>().0.iter().cloned());
    events
}

/// Presses navigation action `name` for one tick and lets it go for one.
fn tap(sim: &mut Sim, name: &str) -> Vec<UiEvent> {
    feed(sim, &[(name, 1.0)]);
    sim.step();
    let events = sim.world.resource::<UiEvents>().0.clone();
    feed(sim, &[(name, 0.0)]);
    sim.step();
    events
}

fn focus(sim: &mut Sim) -> String {
    let f = sim.world.resource::<UiFocus>().players[0].clone();
    if f.panel != PANEL || f.item < 0 {
        return String::new();
    }
    content(sim).items[f.item as usize].id.clone()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn containers_place_their_children() {
    let mut s = sim();
    s.step();
    let lay = layout(&mut s);
    assert!(!lay.overflow, "the settings screen fits its panel");
    // The header row: icon at its own width on the left, back button at its own width on
    // the right, the title taking the rest; all three centred on one line.
    let (logo, title, back) = (rect(&mut s, "logo"), rect(&mut s, "title"), rect(&mut s, "back"));
    let header = rect(&mut s, "header");
    assert!(near(logo.x, header.x) && near(logo.w, 0.04), "{logo:?}");
    assert!(near(back.x + back.w, header.x + header.w), "{back:?} {header:?}");
    assert!(near(title.x, logo.x + logo.w + 0.012), "{title:?}");
    assert!(near(centre(logo).1, centre(back).1) && near(centre(title).1, centre(back).1));
    // A row shares its width by span: label 1, radio group 3.
    let (ql, q) = (rect(&mut s, "quality_label"), rect(&mut s, "quality"));
    assert!(near(q.w, 3.0 * ql.w), "{ql:?} {q:?}");
    // The video page is stacked under the tab bar, the footer under the tabs.
    let (pages, video, footer) = (
        rect(&mut s, "pages"),
        rect(&mut s, "video"),
        rect(&mut s, "footer"),
    );
    assert!(video.y > pages.y && near(video.x, pages.x) && near(video.w, pages.w));
    assert!(footer.y >= pages.y + pages.h - 1e-4);
    // Pages that are not selected are not laid out, drawn or focusable.
    let (audio, music) = (at(&mut s, "audio"), at(&mut s, "music"));
    assert!(!lay.live[audio] && !lay.shown[music]);
    // Footer buttons sit at the right at their own width, after a flexible spacer.
    let (apply, reset) = (rect(&mut s, "apply"), rect(&mut s, "reset"));
    assert!(near(reset.x + reset.w, footer.x + footer.w) && apply.x + apply.w <= reset.x);
}

#[test]
fn tabs_radio_and_dropdown_answer_the_pointer() {
    let mut s = sim();
    s.step();
    // A tab: the audio page shows, the video page goes.
    let bar = rect(&mut s, "pages");
    let audio_tab = (bar.x + bar.w * 0.5, bar.y + 0.02);
    let events = click(&mut s, audio_tab);
    assert!(
        events
            .iter()
            .any(|e| e.item == "pages" && e.kind == UiEventKind::Select && e.value == 1.0)
    );
    let lay = layout(&mut s);
    let (music, quality) = (at(&mut s, "music"), at(&mut s, "quality"));
    assert!(lay.shown[music] && !lay.shown[quality]);
    // Back to video; the radio group takes a click on its third option.
    click(&mut s, (bar.x + bar.w / 6.0, bar.y + 0.02));
    let q = rect(&mut s, "quality");
    let events = click(&mut s, (q.x + q.w * 5.0 / 6.0, centre(q).1));
    assert!(
        events.iter().any(|e| e.item == "quality" && e.value == 2.0),
        "{events:?}"
    );
    assert!(matches!(
        widget(&mut s, "quality"),
        UiWidget::Radio { selected: 2, .. }
    ));
    // The dropdown opens over what is below it, and a row chooses and closes it.
    let w = rect(&mut s, "window");
    let events = click(&mut s, centre(w));
    assert!(
        events
            .iter()
            .any(|e| e.kind == UiEventKind::Open && e.value == 1.0)
    );
    assert!(matches!(
        widget(&mut s, "window"),
        UiWidget::Dropdown { open: true, .. }
    ));
    let third_row = (centre(w).0, w.y + w.h + 2.5 * layout::row_height(0.03));
    let events = click(&mut s, third_row);
    assert!(
        events
            .iter()
            .any(|e| e.item == "window" && e.kind == UiEventKind::Select && e.value == 2.0)
    );
    assert!(matches!(
        widget(&mut s, "window"),
        UiWidget::Dropdown {
            selected: 2,
            open: false,
            ..
        }
    ));
    // Open again, then a press elsewhere closes it without choosing.
    click(&mut s, centre(w));
    let title = centre(rect(&mut s, "title"));
    click(&mut s, title);
    assert!(matches!(
        widget(&mut s, "window"),
        UiWidget::Dropdown {
            selected: 2,
            open: false,
            ..
        }
    ));
}

#[test]
fn a_pad_alone_changes_pages_choices_and_the_dropdown() {
    let mut s = sim();
    s.step();
    assert_eq!(focus(&mut s), "quality", "UiFocusLinks::first");
    // Left and right move the radio choice; at the end focus stays put.
    tap(&mut s, "ui.right");
    assert!(matches!(
        widget(&mut s, "quality"),
        UiWidget::Radio { selected: 2, .. }
    ));
    // Down reaches the dropdown; accept opens it, down chooses, accept closes.
    tap(&mut s, "ui.down");
    assert_eq!(focus(&mut s), "window");
    tap(&mut s, "ui.accept");
    tap(&mut s, "ui.down");
    tap(&mut s, "ui.down");
    tap(&mut s, "ui.down");
    tap(&mut s, "ui.accept");
    assert!(matches!(
        widget(&mut s, "window"),
        UiWidget::Dropdown {
            selected: 2,
            open: false,
            ..
        }
    ));
    // Next tab inside a page turns the page and puts focus on the bar.
    let events = tap(&mut s, "ui.next_tab");
    assert!(
        events.iter().any(|e| e.item == "pages" && e.value == 1.0),
        "{events:?}"
    );
    assert_eq!(focus(&mut s), "pages");
    tap(&mut s, "ui.down");
    assert_eq!(focus(&mut s), "music");
}

#[test]
fn the_wheel_and_focus_scroll_the_controls_page() {
    let mut s = sim();
    s.step();
    let bar = rect(&mut s, "pages");
    click(&mut s, (bar.x + bar.w * 5.0 / 6.0, bar.y + 0.02));
    let lay = layout(&mut s);
    let (scroll, last) = (at(&mut s, "controls"), at(&mut s, "bind7_key"));
    assert!(lay.content[scroll] > lay.rects[scroll].h, "more rows than fit");
    assert!(!lay.shown[last], "the last row starts out of view");
    // The wheel over the area scrolls it, clamped to its contents.
    let c = centre(rect(&mut s, "controls"));
    for _ in 0..20 {
        pointer(&mut s, c.0, c.1, false, 1.0);
        s.step();
    }
    let lay = layout(&mut s);
    let UiWidget::Scroll { scroll: off, .. } = widget(&mut s, "controls") else {
        panic!()
    };
    assert!(near(off, lay.content[scroll] - lay.rects[scroll].h), "{off}");
    assert!(lay.shown[last]);
    // Rows cut by the edge are drawn cut: no quad of a widget crosses the area's top or bottom
    // edge (the panel's background, layer 0, does).
    let e = entity(&mut s, PANEL);
    let panel = s.world.get::<UiPanel>(e).unwrap().clone();
    let cn = content(&mut s);
    let view = lay.rects[scroll];
    let mesh = s.world.resource::<UiRuntime>().quads(PANEL, &panel, &cn);
    let crosses = |q: &layout::Quad, edge: f32| q.rect.y < edge - 1e-4 && q.rect.y + q.rect.h > edge + 1e-4;
    assert!(
        mesh.quads
            .iter()
            .filter(|q| q.layer > 0)
            .all(|q| !crosses(q, view.y) && !crosses(q, view.y + view.h)),
        "a widget quad crosses the scroll area's edge"
    );
    // Back to the top with the wheel, then pad focus walking down brings the last row in.
    for _ in 0..20 {
        pointer(&mut s, c.0, c.1, false, -1.0);
        s.step();
    }
    pointer(&mut s, -1.0, -1.0, false, 0.0);
    s.step();
    let first = at(&mut s, "bind0_key") as i32;
    s.world.resource_mut::<UiFocus>().players[0].item = first;
    for _ in 0..7 {
        tap(&mut s, "ui.down");
    }
    assert_eq!(focus(&mut s), "bind7_key");
    let lay = layout(&mut s);
    let r = lay.rects[last];
    assert!(
        r.y + r.h <= view.y + view.h + 1e-4,
        "focus scrolled the row into view"
    );
}

#[test]
fn widget_values_are_saved_and_hashed() {
    let mut s = sim();
    s.step();
    tap(&mut s, "ui.right");
    tap(&mut s, "ui.next_tab");
    let saved = s.save_state();
    let mut again = sim();
    again.restore(&saved).unwrap();
    assert_eq!(again.state_hash(), s.state_hash());
    assert!(matches!(
        widget(&mut again, "pages"),
        UiWidget::Tabs { selected: 1, .. }
    ));
    assert!(matches!(
        widget(&mut again, "quality"),
        UiWidget::Radio { selected: 2, .. }
    ));
    // Both run on alike.
    for sim in [&mut s, &mut again] {
        tap(sim, "ui.down");
        tap(sim, "ui.right");
    }
    assert_eq!(again.state_hash(), s.state_hash());
}

/// The look a test gives the screen: warm colours, rounded corners, larger text, a nine-slice
/// skin under widget fills.
fn warm_theme() -> UiTheme {
    let c = |r, g, b, a| Color { r, g, b, a };
    UiTheme {
        background: c(0.16, 0.09, 0.06, 0.95),
        text: c(1.0, 0.94, 0.86, 1.0),
        widget: c(0.42, 0.24, 0.14, 1.0),
        hover: c(0.58, 0.34, 0.2, 1.0),
        accent: c(0.95, 0.55, 0.15, 1.0),
        focus: c(1.0, 0.9, 0.5, 1.0),
        focus_width: 0.16,
        radius: 0.5,
        text_scale: 1.1,
        font: String::new(),
        panel_image: UiSkin::default(),
        widget_image: UiSkin {
            image: "ui-skin.png".into(),
            border: 0.25,
            thickness: 0.3,
        },
    }
}

fn render(s: &Sim, gpu: &engine_render::Gpu, name: &str) {
    let size = (640, 480);
    let mut off = Offscreen::new(gpu, size.0, size.1, 4, repo().join("examples"));
    off.render(gpu, &extract(&s.world), None).unwrap();
    let pixels = off.read_pixels(gpu).unwrap();
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, engine_render::assets::encode_png(size.0, size.1, &pixels)).unwrap();
        return;
    }
    let reference =
        engine_render::assets::decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    assert_eq!((reference.width, reference.height), size);
    let d = diff(&pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("{name} on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "{name}: {d:?} on {}",
        gpu.describe()
    );
}

/// The screen as the scene has it, and after one change of `UiTheme`: the same items in
/// another look, 640 x 480.
#[test]
fn a_changed_theme_restyles_the_screen() {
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
    render(&s, &gpu, "ui-settings");
    s.world.insert_resource(warm_theme());
    s.run(2);
    render(&s, &gpu, "ui-settings-theme");
}

/// A screen panel holding one widget: a 10,000-row list, or a scroll area of 10,000 labels.
fn long_list(scroll_area: bool) -> Sim {
    let rows: Vec<String> = (0..10_000).map(|n| format!("ROW {n:05}")).collect();
    let mut items = Vec::new();
    if scroll_area {
        items.push(serde_json::json!({"id": "area", "span": 1, "height": 0.4,
            "widget": {"Scroll": {"children": 10_000, "gap": 0.0, "padding": 0.0, "scroll": 0.0}}}));
        for r in &rows {
            items.push(serde_json::json!({"id": "", "span": 1, "height": 0.0,
                "widget": {"Label": {"text": r, "size": 0.0, "align": "Left"}}}));
        }
    } else {
        items.push(serde_json::json!({"id": "list", "span": 1, "height": 0.0,
            "widget": {"List": {"rows": rows, "visible": 8, "scroll": 0.0, "selected": -1}}}));
    }
    let scene = serde_json::json!({
        "format": "marionette.scene",
        "version": 1,
        "entities": [{"id": 2, "name": "list", "components": {
            "UiPanel": {
                "size": {"x": 0.6, "y": 0.5}, "columns": 1, "padding": 0.02, "gap": 0.01, "text_size": 0.03,
                "face": "Fixed", "max_distance": 0.0, "interactive": true,
                "background": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0}, "text_color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0},
                "widget": {"r": 0.2, "g": 0.2, "b": 0.2, "a": 1.0}, "hover": {"r": 0.3, "g": 0.3, "b": 0.3, "a": 1.0},
                "accent": {"r": 0.1, "g": 0.5, "b": 0.9, "a": 1.0}},
            "UiNode": {"anchor": "Center", "layer": 0, "offset": {"x": 0.0, "y": 0.0}, "size": {"x": 600.0, "y": 500.0}},
            "UiContent": {"items": items}}}],
        "resources": {"UiScrollStick": {"action": "ui.scroll", "rows_per_second": 30.0, "deadzone": 0.0}}
    });
    engine()
        .load_text(&scene.to_string(), None, 1, &repo().join("examples"))
        .unwrap()
}

/// Ticks of a long list scrolled by the stick every tick, each drawn: the mean time of a tick
/// and its mesh, and the quads drawn.
fn scroll_and_draw(s: &mut Sim, ticks: u32) -> (f64, usize) {
    let e = entity(s, PANEL);
    // A pointer over the panel, so the stick scrolls the list or area under it.
    let size = s.world.get::<UiPanel>(e).unwrap().size;
    pointer(s, size.x / 2.0, size.y / 2.0, false, 0.0);
    feed(s, &[("ui.scroll", 1.0)]);
    s.step();
    let mut quads = 0;
    let start = std::time::Instant::now();
    for _ in 0..ticks {
        s.step();
        let panel = s.world.get::<UiPanel>(e).unwrap();
        let c = s.world.get::<UiContent>(e).unwrap();
        quads = s.world.resource::<UiRuntime>().quads(PANEL, panel, c).quads.len();
    }
    (start.elapsed().as_secs_f64() * 1000.0 / f64::from(ticks), quads)
}

/// A list of 10,000 rows scrolled every tick stays within its budget and draws only its
/// visible rows (decision 0532): 4 ms a tick with its mesh in a debug build on a shared runner
/// (measured 1.6 to 2.1 ms in a cloud container). A scroll area of 10,000 labels lays out all
/// of them when it moves; its bound (60 ms, measured 19) only catches work that grows faster
/// than its children. Long lists belong in a `List`.
#[test]
fn ten_thousand_rows_stay_within_budget() {
    let mut list = long_list(false);
    let (ms, quads) = scroll_and_draw(&mut list, 60);
    let UiWidget::List { scroll, .. } = content(&mut list).items[0].widget.clone() else {
        panic!()
    };
    eprintln!("10,000-row list: {ms:.3} ms a tick with its mesh, {quads} quads, scroll {scroll}");
    assert!(scroll > 20.0, "the stick scrolled it ({scroll})");
    assert!(quads < 200, "only visible rows are drawn ({quads} quads)");
    assert!(ms < 4.0, "10,000-row list: {ms:.3} ms a tick");

    let mut area = long_list(true);
    let (ms, quads) = scroll_and_draw(&mut area, 20);
    let UiWidget::Scroll { scroll, .. } = content(&mut area).items[0].widget.clone() else {
        panic!()
    };
    eprintln!("10,000-label scroll area: {ms:.3} ms a tick with its mesh, {quads} quads, scroll {scroll}");
    assert!(scroll > 0.1, "the stick scrolled it ({scroll})");
    assert!(quads < 400, "only visible labels are drawn ({quads} quads)");
    assert!(ms < 60.0, "10,000-label scroll area: {ms:.3} ms a tick");
}

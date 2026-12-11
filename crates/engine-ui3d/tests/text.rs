//! Text entry (decisions 0513, 0514) on `examples/ui-text.scene.json`: a name typed with
//! composed characters is recorded and replays to the same hash, presses and focus choose the
//! edited field, copy asks the host, fields clip and wrap, and a reference image.

use engine_agent::Engine;
use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::text_entry::{ClipboardRequest, Edit, TextEntry};
use engine_core::ui::UiNode;
use engine_core::ui_screen::{POINTER_DOWN, POINTER_NODE, POINTER_X, POINTER_Y};
use engine_input::InputEvent;
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Offscreen, extract};
use engine_ui3d::*;
use std::path::{Path, PathBuf};

const FORM: u64 = 2;
const NAME: usize = 2;
const NOTES: usize = 4;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sim() -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/ui-text.scene.json")).unwrap();
    Engine::builder()
        .replace(Ui3dModule)
        .build()
        .unwrap()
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

/// Text, caret and anchor of a field.
fn field(sim: &mut Sim, item: usize) -> (String, u32, u32) {
    let e = entity(sim, FORM);
    match &sim.world.get::<UiContent>(e).unwrap().items[item].widget {
        UiWidget::TextField {
            text, caret, anchor, ..
        } => (text.clone(), *caret, *anchor),
        w => panic!("not a text field: {w:?}"),
    }
}

fn edited(sim: &Sim) -> (u64, i32) {
    let t = sim.world.resource::<UiTextEdit>();
    (t.panel, t.item)
}

fn type_at(sim: &mut Sim, tick: u64, text: &str) {
    engine_input::feed(&mut sim.world, &[InputEvent::text(tick, text)]).unwrap();
}

fn edit_at(sim: &mut Sim, tick: u64, e: Edit) {
    engine_input::feed(&mut sim.world, &[InputEvent::edit(tick, e)]).unwrap();
}

/// Screen pointer at panel point (`x`, `y`) of the form, pressed or not, from the next tick.
fn point(sim: &mut Sim, x: f32, y: f32, down: bool) {
    let e = entity(sim, FORM);
    let size = sim.world.get::<UiPanel>(e).unwrap().size;
    let node = sim.world.get::<UiNode>(e).unwrap().size;
    let (k, ox, oy) = engine_core::ui_screen::fit(size, node.x, node.y);
    let tick = sim.tick();
    let events: Vec<InputEvent> = [
        (POINTER_NODE, FORM as f32),
        (POINTER_X, (ox + x * k) / node.x),
        (POINTER_Y, (oy + y * k) / node.y),
        (POINTER_DOWN, f32::from(u8::from(down))),
    ]
    .into_iter()
    .map(|(a, value)| InputEvent {
        tick,
        action: Some(a.to_string()),
        value,
        ..InputEvent::default()
    })
    .collect();
    engine_input::feed(&mut sim.world, &events).unwrap();
}

fn rect(sim: &mut Sim, item: usize) -> engine_ui3d::layout::Rect {
    let e = entity(sim, FORM);
    let panel = sim.world.get::<UiPanel>(e).unwrap().clone();
    let content = sim.world.get::<UiContent>(e).unwrap().clone();
    sim.world
        .resource::<UiRuntime>()
        .layout(FORM, &panel, &content)
        .rects[item]
}

/// The script of the replay test: the name field is cleared, then a name is typed with a
/// letter and a combining diaeresis in two events, a precomposed letter from an input method,
/// a slip fixed with Backspace, a selection typed over and a paste.
fn type_a_name(s: &mut Sim) {
    let t = s.tick();
    edit_at(s, t, Edit::SelectAll);
    edit_at(s, t, Edit::Backspace);
    type_at(s, t + 1, "Zo");
    type_at(s, t + 2, "e");
    type_at(s, t + 2, "\u{0308}");
    type_at(s, t + 3, " Ch");
    type_at(s, t + 4, "â");
    type_at(s, t + 5, "q");
    edit_at(s, t + 6, Edit::Backspace);
    type_at(s, t + 6, "teau");
    edit_at(s, t + 7, Edit::SelectLeft);
    edit_at(s, t + 7, Edit::SelectLeft);
    type_at(s, t + 8, "AU");
    type_at(s, t + 9, " ✈ ok\nbye");
    s.run(12);
}

#[test]
fn a_typed_name_with_composed_characters_replays_to_the_same_hash() {
    let mut s = sim();
    s.step();
    assert_eq!(
        edited(&s),
        (FORM, NAME as i32),
        "the scene starts editing the name"
    );
    type_a_name(&mut s);
    let want = "Zoe\u{0308} ChâteAU ✈ ok bye";
    let (text, caret, anchor) = field(&mut s, NAME);
    assert_eq!(text, want, "the line break of the paste became a space");
    assert_eq!((caret, anchor), (20, 20), "Zoë counts as three characters");
    let events = &s.world.resource::<UiEvents>().0;
    assert!(events.is_empty(), "nothing typed in the last tick: {events:?}");

    let recording = engine_input::recording(&s.world);
    let typed = recording.events.iter().filter(|e| e.typed()).count();
    assert_eq!(typed, 14, "every text and edit event is in the recording");
    let file = recording.to_text();
    assert!(file.contains("\"text\":\"e\u{0308}\"") || file.contains("\"text\":\"\u{0308}\""));
    let events = engine_input::parse_events(&file, "recording").unwrap();

    let mut again = sim();
    engine_input::feed(&mut again.world, &events).unwrap();
    again.run(s.tick());
    assert_eq!(field(&mut again, NAME).0, want);
    assert_eq!(again.state_hash(), s.state_hash());
}

#[test]
fn old_event_files_load_and_text_events_are_checked() {
    let old = r#"{"format":"marionette.input-events","version":1,"events":[
        {"tick":0,"action":"jump","value":1.0},{"tick":2,"input":"key:Space","value":0.0}]}"#;
    let events = engine_input::parse_events(old, "old").unwrap();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|e| !e.typed()));
    let new = r#"{"format":"marionette.input-events","version":1,"events":[
        {"tick":1,"text":"é"},{"tick":1,"edit":"backspace"}]}"#;
    assert_eq!(engine_input::parse_events(new, "new").unwrap().len(), 2);
    for bad in [
        r#"{"tick":1,"text":"a","action":"jump","value":1.0}"#,
        r#"{"tick":1,"edit":"paste"}"#,
        r#"{"tick":1,"text":""}"#,
    ] {
        let file = format!(r#"{{"format":"marionette.input-events","version":1,"events":[{bad}]}}"#);
        let e = engine_input::parse_events(&file, "bad").unwrap_err();
        assert_eq!(e.0[0].code, "input.events", "{bad}");
    }
}

#[test]
fn a_press_places_the_caret_and_a_press_elsewhere_ends_editing() {
    let mut s = sim();
    s.step();
    let notes = rect(&mut s, NOTES);
    // Press and release at the left edge of the notes field's first row.
    point(&mut s, notes.x + 0.001, notes.y + notes.h * 0.3, true);
    s.step();
    point(&mut s, notes.x + 0.001, notes.y + notes.h * 0.3, false);
    s.step();
    assert_eq!(edited(&s), (FORM, NOTES as i32));
    assert_eq!(field(&mut s, NOTES).1, 0, "caret at the start");
    assert_eq!(
        *s.world.resource::<TextEntry>(),
        TextEntry {
            active: true,
            multiline: true
        }
    );
    let t = s.tick();
    type_at(&mut s, t, "Bold. ");
    edit_at(&mut s, t, Edit::Enter);
    s.step();
    assert!(field(&mut s, NOTES).0.starts_with("Bold. \nLikes"));
    let events = s.world.resource::<UiEvents>().0.clone();
    assert!(
        events
            .iter()
            .any(|e| e.kind == UiEventKind::Text && e.item == "notes"),
        "{events:?}"
    );
    // A press on the OK button ends editing; typing then changes nothing.
    let ok = rect(&mut s, 6);
    point(&mut s, ok.x + ok.w / 2.0, ok.y + ok.h / 2.0, true);
    s.step();
    point(&mut s, ok.x + ok.w / 2.0, ok.y + ok.h / 2.0, false);
    s.step();
    assert_eq!(edited(&s).0, 0);
    assert!(
        !s.world.resource::<TextEntry>().active,
        "the host stops sending text"
    );
    let before = field(&mut s, NOTES);
    let t = s.tick();
    type_at(&mut s, t, "lost");
    s.step();
    assert_eq!(field(&mut s, NOTES), before);
}

#[test]
fn enter_submits_a_one_line_field_and_copy_asks_the_host() {
    let mut s = sim();
    s.step();
    // The scene selects "Château" (characters 4 to 11).
    let t = s.tick();
    edit_at(&mut s, t, Edit::Copy);
    edit_at(&mut s, t, Edit::Enter);
    s.step();
    let clip = s.world.resource::<ClipboardRequest>().clone();
    assert_eq!((clip.serial, clip.text.as_str()), (1, "Château"));
    let events = s.world.resource::<UiEvents>().0.clone();
    let submit: Vec<_> = events.iter().filter(|e| e.kind == UiEventKind::Submit).collect();
    assert_eq!(submit.len(), 1, "{events:?}");
    assert_eq!((submit[0].item.as_str(), submit[0].value), ("name", 11.0));
    assert_eq!(field(&mut s, NAME).0, "Zoë Château", "submit leaves the text");
    let t = s.tick();
    edit_at(&mut s, t, Edit::Cut);
    s.step();
    assert_eq!(s.world.resource::<ClipboardRequest>().serial, 2);
    assert_eq!(field(&mut s, NAME).0, "Zoë ");
}

#[test]
fn focus_coming_onto_a_field_edits_it() {
    let mut s = sim();
    s.world.insert_resource(UiNavigation::default());
    s.world.insert_resource(UiFocus {
        players: vec![UiFocusSlot {
            panel: FORM,
            item: 6,
            ..UiFocusSlot::default()
        }],
    });
    s.step();
    let tick = s.tick();
    let press = |value| InputEvent {
        tick,
        action: Some("ui.up".into()),
        value,
        ..InputEvent::default()
    };
    engine_input::feed(&mut s.world, &[press(1.0)]).unwrap();
    s.step();
    assert_eq!(s.world.resource::<UiFocus>().players[0].item, NOTES as i32);
    assert_eq!(
        edited(&s),
        (FORM, NOTES as i32),
        "focus moved onto the notes field"
    );
}

/// Every glyph of a field stays inside its box: a one-line field scrolled to its caret clips
/// at both edges, and a wrapped field shows only its `lines` rows.
#[test]
fn fields_clip_their_text_and_wrap_to_their_rows() {
    let mut s = sim();
    s.step();
    let e = entity(&mut s, FORM);
    let panel = s.world.get::<UiPanel>(e).unwrap().clone();
    let mut content = s.world.get::<UiContent>(e).unwrap().clone();
    if let UiWidget::TextField {
        text, caret, anchor, ..
    } = &mut content.items[NAME].widget
    {
        *text = "A name far too long to fit in the box".into();
        (*caret, *anchor) = (37, 37);
    }
    s.world.entity_mut(e).insert(content.clone());
    s.step();
    let rt = s.world.resource::<UiRuntime>();
    let lay = rt.layout(FORM, &panel, &content);
    let quads = rt.quads(FORM, &panel, &content);
    let s0 = panel.text_size;
    for item in [NAME, NOTES] {
        let inner = engine_ui3d::text_field::inner(lay.rects[item], s0);
        let glyphs: Vec<_> = quads
            .quads
            .iter()
            .filter(|q| {
                q.layer == 3
                    && q.rect.y >= lay.rects[item].y
                    && q.rect.y < lay.rects[item].y + lay.rects[item].h
            })
            .collect();
        assert!(glyphs.len() > 10, "item {item} draws its text");
        for q in glyphs {
            assert!(
                q.rect.x >= inner.x - 1e-5 && q.rect.x + q.rect.w <= inner.x + inner.w + 1e-5,
                "item {item}: {q:?} outside {inner:?}"
            );
        }
    }
    let font = &rt.font;
    let notes = match &content.items[NOTES].widget {
        UiWidget::TextField { text, .. } => text.clone(),
        _ => unreachable!(),
    };
    let area = engine_ui3d::text_field::inner(lay.rects[NOTES], s0);
    let rows = engine_ui3d::text_field::rows(font, &notes, s0, area.w);
    assert!(
        rows.len() > 2,
        "the notes wrap to more rows than are shown: {rows:?}"
    );
    assert!((lay.rects[NOTES].h - engine_ui3d::text_field::height(font, s0, 2)).abs() < 1e-6);
}

/// The form at 640 x 360: the name with its selection and caret, wrapped notes.
#[test]
fn the_form_matches_its_reference() {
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
    let path = repo().join("examples/reference/ui-text.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, engine_render::assets::encode_png(size.0, size.1, &pixels)).unwrap();
        return;
    }
    let reference =
        engine_render::assets::decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    assert_eq!((reference.width, reference.height), size);
    let d = diff(&pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("ui-text on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "ui-text: {d:?} on {}",
        gpu.describe()
    );
}

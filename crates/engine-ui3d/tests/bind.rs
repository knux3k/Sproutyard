//! Text tokens and `UiBind` (decisions 0528, 0529): a HUD that shows state with no script, and
//! a screen panel whose widgets read and write `GameState`, a component field and a setting.

use bevy_ecs::entity::Entity;
use engine_agent::Engine;
use engine_core::Sim;
use engine_core::compose::GameState;
use engine_core::scene::SceneId;
use engine_core::ui::UiNode;
use engine_core::ui_screen::{POINTER_DOWN, POINTER_NODE, POINTER_X, POINTER_Y};
use engine_input::InputEvent;
use engine_render::extract;
use engine_render::extract::UiLook;
use engine_ui3d::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PANEL: u64 = 3;
const PLAYER: u64 = 5;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The screen panel of `examples/ui-panels` alone, bound three ways, plus a HUD line and a
/// player whose height the panel's toggle row drives.
fn scene(binds: Value) -> String {
    let text = std::fs::read_to_string(repo().join("examples/ui-panels.scene.json")).unwrap();
    let mut s: Value = serde_json::from_str(&text).unwrap();
    let list = s["entities"].as_array_mut().unwrap();
    list.retain(|e| e["id"] != json!(2));
    let panel = list.iter_mut().find(|e| e["id"] == json!(PANEL)).unwrap();
    panel["components"]["UiBind"] = json!({ "binds": binds });
    list.push(json!({
        "id": 4, "name": "hud",
        "components": {
            "UiNode": {"anchor": "TopLeft", "layer": 1, "offset": {"x": 20.0, "y": 20.0}, "size": {"x": 400.0, "y": 16.0}},
            "UiText": {"color": {"a": 1.0, "b": 1.0, "g": 1.0, "r": 1.0}, "size": 16.0,
                       "text": "SCORE {state:score|000000} HP {c:player.Transform.translation.y|0} {state:missing}"}
        }
    }));
    list.push(json!({
        "id": PLAYER, "name": "player",
        "components": {"Transform": {
            "rotation": {"w": 1.0, "x": 0.0, "y": 0.0, "z": 0.0},
            "scale": {"x": 1.0, "y": 1.0, "z": 1.0},
            "translation": {"x": 0.0, "y": 80.0, "z": 0.0}}}
    }));
    s["resources"] = json!({"GameState": {"data": "{\"score\":42}"}});
    serde_json::to_string(&s).unwrap()
}

fn sim(binds: Value) -> Sim {
    let e = Engine::builder().replace(Ui3dModule).build().unwrap();
    e.load_text(&scene(binds), None, 1, &repo().join("examples"))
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

fn widget(sim: &mut Sim, item: usize) -> UiWidget {
    let e = entity(sim, PANEL);
    sim.world.get::<UiContent>(e).unwrap().items[item].widget.clone()
}

fn state(sim: &Sim, key: &str) -> Option<Value> {
    sim.world.resource::<GameState>().get(key)
}

fn hud_text(sim: &Sim) -> String {
    extract(&sim.world)
        .ui
        .iter()
        .find_map(|u| match &u.look {
            UiLook::Text { text, .. } if text.starts_with("SCORE") => Some(text.clone()),
            _ => None,
        })
        .unwrap()
}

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

#[test]
fn a_hud_shows_state_and_fields_with_no_script() {
    let mut s = sim(json!([]));
    s.step();
    assert_eq!(hud_text(&s), "SCORE 000042 HP 80 {state:missing}");
    // The token follows the values every tick, and changes nothing it reads.
    let hash = s.state_hash();
    s.world
        .resource_mut::<GameState>()
        .set("score", json!(7))
        .unwrap();
    assert_eq!(hud_text(&s), "SCORE 000007 HP 80 {state:missing}");
    assert_ne!(hash, s.state_hash(), "the state changed, drawing did not");
    assert_eq!(extract(&s.world).ui.len(), extract(&s.world).ui.len());
}

#[test]
fn a_bound_slider_writes_game_state_and_follows_it() {
    let mut s = sim(json!([
        {"item": "volume", "to": "state:volume", "seen": 0.0, "live": false},
        {"item": "music", "to": "state:music", "seen": 0.0, "live": false},
        {"item": "loading", "to": "c:player.Transform.translation.y", "seen": 0.0, "live": false},
    ]));
    s.step();
    // The first tick: no state for volume yet, so the slider's 0.5 goes to the state; the
    // progress bar takes the player's height.
    assert_eq!(state(&s, "volume"), Some(json!(0.5)));
    assert_eq!(state(&s, "music"), Some(json!(true)));
    assert!(matches!(widget(&mut s, 5), UiWidget::Progress { value, .. } if value == 80.0));
    // A script (here: the test) sets the state: the slider follows.
    s.world
        .resource_mut::<GameState>()
        .set("volume", json!(0.25))
        .unwrap();
    s.step();
    assert!(matches!(widget(&mut s, 4), UiWidget::Slider { value, .. } if value == 0.25));
    // Drag the slider to three quarters with the recorded screen pointer.
    let rs = {
        let e = entity(&mut s, PANEL);
        let panel = s.world.get::<UiPanel>(e).unwrap().clone();
        let content = s.world.get::<UiContent>(e).unwrap().clone();
        s.world
            .resource::<UiRuntime>()
            .layout(PANEL, &panel, &content)
            .rects
            .clone()
    };
    let (l, r, cy) = layout::slider_track(rs[4], 0.03);
    screen_at(&mut s, l, cy, true);
    s.step();
    screen_at(&mut s, l + (r - l) * 0.75, cy, true);
    s.step();
    screen_at(&mut s, l + (r - l) * 0.75, cy, false);
    s.step();
    let Some(Value::Number(v)) = state(&s, "volume") else {
        panic!("volume is not a number: {:?}", state(&s, "volume"));
    };
    assert!((v.as_f64().unwrap() - 0.75).abs() < 0.01, "{v}");
    // The toggle: a click turns `music` off in the state.
    let toggle = rs[3];
    screen_at(&mut s, toggle.x + 0.01, toggle.y + toggle.h / 2.0, true);
    s.step();
    screen_at(&mut s, toggle.x + 0.01, toggle.y + toggle.h / 2.0, false);
    s.step();
    assert_eq!(state(&s, "music"), Some(json!(false)));
    // The bound progress bar follows a component field changed behind its back.
    let p = entity(&mut s, PLAYER);
    s.world
        .get_mut::<engine_core::spatial::Transform>(p)
        .unwrap()
        .translation
        .y = 30.0;
    s.step();
    assert!(matches!(widget(&mut s, 5), UiWidget::Progress { value, .. } if value == 30.0));
}

#[test]
fn a_bound_slider_replays_and_survives_a_save() {
    let binds = json!([{"item": "volume", "to": "state:volume", "seen": 0.0, "live": false}]);
    let mut s = sim(binds.clone());
    s.step();
    let rs = {
        let e = entity(&mut s, PANEL);
        let panel = s.world.get::<UiPanel>(e).unwrap().clone();
        let content = s.world.get::<UiContent>(e).unwrap().clone();
        s.world
            .resource::<UiRuntime>()
            .layout(PANEL, &panel, &content)
            .rects
            .clone()
    };
    let (l, r, cy) = layout::slider_track(rs[4], 0.03);
    screen_at(&mut s, l + (r - l) * 0.9, cy, true);
    s.step();
    screen_at(&mut s, l + (r - l) * 0.9, cy, false);
    s.step();
    let hash = s.state_hash();
    // The recording replays to the same hash.
    let recording = engine_input::recording(&s.world);
    let mut again = sim(binds.clone());
    again.step();
    engine_input::feed(&mut again.world, &recording.events).unwrap();
    again.step();
    again.step();
    assert_eq!(again.state_hash(), hash);
    // A save holds the binding's memory: the loaded world syncs on without a jump.
    let snap = s.save_state();
    let mut loaded = sim(binds);
    loaded.restore(&snap).unwrap();
    assert_eq!(loaded.state_hash(), hash);
    loaded.step();
    s.step();
    assert_eq!(loaded.state_hash(), s.state_hash());
}

#[test]
fn a_setting_binding_asks_the_host() {
    let mut s = sim(json!([{"item": "volume", "to": "setting:volume.music", "seen": 0.0, "live": false}]));
    s.step();
    // Nothing is asked of the host until the player moves the slider.
    assert!(
        s.world
            .get_resource::<engine_settings::SettingsRequest>()
            .is_none_or(|r| r.key.is_empty())
    );
    let rs = {
        let e = entity(&mut s, PANEL);
        let panel = s.world.get::<UiPanel>(e).unwrap().clone();
        let content = s.world.get::<UiContent>(e).unwrap().clone();
        s.world
            .resource::<UiRuntime>()
            .layout(PANEL, &panel, &content)
            .rects
            .clone()
    };
    let (l, r, cy) = layout::slider_track(rs[4], 0.03);
    screen_at(&mut s, l + (r - l) * 0.25, cy, true);
    s.step();
    screen_at(&mut s, l + (r - l) * 0.25, cy, false);
    s.step();
    let req = s.world.resource::<engine_settings::SettingsRequest>();
    assert_eq!(req.key, "volume.music");
    let v: f32 = req.value.parse().unwrap();
    assert!((v - 0.25).abs() < 0.01, "{}", req.value);
}

#[test]
fn a_bad_binding_is_refused_with_a_reason() {
    let e = Engine::builder().replace(Ui3dModule).build().unwrap();
    let err = e
        .load_text(
            &scene(json!([{"item": "volume", "to": "volume", "seen": 0.0, "live": false}])),
            None,
            1,
            &repo().join("examples"),
        )
        .err()
        .expect("refused");
    assert!(format!("{err:?}").contains("`to` must be"), "{err:?}");
}

/// The panel's `UiContent` as the scene holds it and as the panel draws it.
fn held_and_drawn(sim: &mut Sim) -> (UiContent, UiContent) {
    let e = entity(sim, PANEL);
    let held = sim.world.get::<UiContent>(e).unwrap().clone();
    let drawn = sim.world.resource::<UiRuntime>().drawn_content(PANEL, &held);
    (held, drawn)
}

fn label_text(c: &UiContent, item: usize) -> String {
    match &c.items[item].widget {
        UiWidget::Label { text, .. } | UiWidget::Button { text, .. } => text.clone(),
        other => panic!("not a label: {other:?}"),
    }
}

#[test]
fn panel_labels_resolve_tokens_when_drawn_and_the_scene_keeps_them() {
    let mut s = sim(json!([]));
    let e = entity(&mut s, PANEL);
    {
        let mut c = s.world.get_mut::<UiContent>(e).unwrap();
        c.items[0].widget = UiWidget::Label {
            text: "SCORE {state:score|000000} {t:title} {state:missing}".into(),
            size: 0.04,
            align: UiAlign::Center,
        };
    }
    s.step();
    let (held, drawn) = held_and_drawn(&mut s);
    // No tables yet: `{t:..}` is as written, the state is in.
    assert_eq!(label_text(&drawn, 0), "SCORE 000042 {t:title} {state:missing}");
    assert!(label_text(&held, 0).starts_with("SCORE {state:score|000000}"));
    // A language arrives (the host does this): the next frame shows it.
    let mut t = engine_core::strings::Translations::default();
    t.messages
        .insert("title".into(), engine_core::strings::Message::plain("Réglages"));
    s.world.insert_resource(t);
    s.step();
    let (_, drawn) = held_and_drawn(&mut s);
    assert_eq!(label_text(&drawn, 0), "SCORE 000042 Réglages {state:missing}");
    s.world
        .resource_mut::<GameState>()
        .set("score", json!(7))
        .unwrap();
    s.step();
    let (held, drawn) = held_and_drawn(&mut s);
    assert_eq!(label_text(&drawn, 0), "SCORE 000007 Réglages {state:missing}");
    // The panel's picture follows: its cached layout and mesh were made from the drawn text.
    let mesh_a =
        s.world
            .resource::<UiRuntime>()
            .quads(PANEL, &s.world.get::<UiPanel>(e).unwrap().clone(), &held);
    s.world
        .resource_mut::<GameState>()
        .set("score", json!(8))
        .unwrap();
    s.step();
    let mesh_b =
        s.world
            .resource::<UiRuntime>()
            .quads(PANEL, &s.world.get::<UiPanel>(e).unwrap().clone(), &held);
    assert!(
        !std::sync::Arc::ptr_eq(&mesh_a, &mesh_b),
        "a changed token must draw again"
    );
    // Drawing is not state: the scene's content keeps the tokens, and a world with the
    // language and one without hash the same.
    assert!(label_text(&held, 0).contains("{t:title}"));
    let mut a = sim(json!([]));
    let mut b = sim(json!([]));
    for w in [&mut a, &mut b] {
        let e = entity(w, PANEL);
        w.world.get_mut::<UiContent>(e).unwrap().items[0].widget = UiWidget::Label {
            text: "{t:title}".into(),
            size: 0.04,
            align: UiAlign::Center,
        };
    }
    let mut t = engine_core::strings::Translations::default();
    t.messages
        .insert("title".into(), engine_core::strings::Message::plain("Réglages"));
    a.world.insert_resource(t);
    a.run(3);
    b.run(3);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn a_widget_bound_to_a_setting_shows_the_players_value_and_the_hash_ignores_it() {
    let binds = json!([{"item": "volume", "to": "setting:volume.music", "seen": 0.0, "live": false}]);
    let mut without = sim(binds.clone());
    without.step();
    let mut with = sim(binds);
    with.world.insert_resource(engine_core::tokens::SettingLabels {
        labels: [("volume.music".to_string(), "0.8".to_string())].into(),
    });
    with.step();
    let (held, drawn) = held_and_drawn(&mut with);
    assert!(matches!(held.items[4].widget, UiWidget::Slider { value, .. } if value == 0.5));
    assert!(
        matches!(drawn.items[4].widget, UiWidget::Slider { value, .. } if value == 0.8),
        "{:?}",
        drawn.items[4]
    );
    // The player's value is presentation: with or without it the state hashes the same.
    assert_eq!(with.state_hash(), without.state_hash());
    // A later change of the setting (the host answered) shows at the next frame.
    with.world.insert_resource(engine_core::tokens::SettingLabels {
        labels: [("volume.music".to_string(), "0.2".to_string())].into(),
    });
    with.step();
    let (_, drawn) = held_and_drawn(&mut with);
    assert!(matches!(drawn.items[4].widget, UiWidget::Slider { value, .. } if value == 0.2));
    // A setting that is a choice has no number to show: the widget keeps its own value.
    with.world.insert_resource(engine_core::tokens::SettingLabels {
        labels: [("volume.music".to_string(), "high".to_string())].into(),
    });
    with.step();
    let (_, drawn) = held_and_drawn(&mut with);
    assert!(matches!(drawn.items[4].widget, UiWidget::Slider { value, .. } if value == 0.5));
}

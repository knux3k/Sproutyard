//! The menus kit in a made game (decision 0717): a title scene and a pause menu.
//!
//! A template that lists `"menus"` in `TemplateDef::kits` gets `scenes/title.scene.json` (the
//! title screen and its settings pages; New game loads the main scene) and, in the main
//! scene, the same controller started in play mode (Esc or Start opens the pause menu). This
//! file only builds JSON (scene operations, input bindings, the controls page); the kit's
//! files are copied by `game_make` through the kit installer. Every function is a plain
//! function over borrowed data: nothing here owns heap data beyond the `Vec` it returns.

use crate::template::{colors, rgba, transform};
use crate::{Brief, templates::TemplateDef};
use serde_json::{Value, json};

/// The kit's name, as in `TemplateDef::kits` and `kits/<name>/`.
pub const KIT: &str = "menus";
/// The title scene, the game's entry scene when the menus are on.
pub const TITLE_SCENE: &str = "scenes/title.scene.json";
/// Where the kit's controller script and prefabs live, relative to a scene's folder.
const HOME: &str = "kits/menus";
/// Scene paths the controller loads, relative to the scenes folder (`SceneChange` rule).
const MAIN_FROM_SCENES: &str = "main.scene.json";
const TITLE_FROM_SCENES: &str = "title.scene.json";

/// True when the template uses the menus kit.
pub fn enabled(def: &TemplateDef) -> bool {
    def.kits.contains(&KIT)
}

/// Screens a scene carries: the title scene has the title and credits, the game scene the pause menu.
fn screens(title: bool) -> Vec<&'static str> {
    let mut v = if title {
        vec!["title", "credits"]
    } else {
        vec!["pause"]
    };
    v.extend([
        "slots", "settings", "video", "sound", "controls", "language", "access", "confirm", "loading",
    ]);
    v
}

/// Input bindings the menus need beside the game's own (kit `menus.actions.json`).
pub fn actions() -> Vec<(&'static str, Vec<(&'static str, f64)>)> {
    vec![
        ("menu.pause", vec![("key:Escape", 1.0), ("pad:Start", 1.0)]),
        ("ui.accept", vec![("key:Enter", 1.0), ("pad:South", 1.0)]),
        ("ui.cancel", vec![("key:Backspace", 1.0), ("pad:East", 1.0)]),
        ("ui.down", vec![("key:ArrowDown", 1.0), ("pad:DPadDown", 1.0)]),
        ("ui.left", vec![("key:ArrowLeft", 1.0), ("pad:DPadLeft", 1.0)]),
        ("ui.next_tab", vec![("key:KeyE", 1.0), ("pad:RightTrigger", 1.0)]),
        ("ui.prev_tab", vec![("key:KeyQ", 1.0), ("pad:LeftTrigger", 1.0)]),
        ("ui.right", vec![("key:ArrowRight", 1.0), ("pad:DPadRight", 1.0)]),
        ("ui.up", vec![("key:ArrowUp", 1.0), ("pad:DPadUp", 1.0)]),
    ]
}

/// The save game name: the title as a file-safe word.
fn game_name(brief: &Brief) -> String {
    let s: String = brief
        .title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let s = s.trim_matches('-');
    if s.is_empty() { "game".into() } else { s.into() }
}

/// Resources the controller reads (the values of the kit's own demo scene).
fn resources(scene: &str, brief: &Brief) -> Vec<Value> {
    let set = |name: &str, value: Value| json!({"op": "resource_set", "input": {"scene": scene, "resource": name, "value": value}});
    vec![
        set(
            "ScreenUiScale",
            json!({"mode": "MatchWidthOrHeight", "reference": {"x": 1280.0, "y": 720.0}, "match_height": 1.0}),
        ),
        set(
            "TimeControl",
            json!({"paused": false, "paused_ticks": 0, "scale": 1.0}),
        ),
        set(
            "UiNavigation",
            json!({"players": [{"accept": "ui.accept", "cancel": "ui.cancel", "down": "ui.down", "left": "ui.left", "next_tab": "ui.next_tab", "prev_tab": "ui.prev_tab", "right": "ui.right", "up": "ui.up"}], "repeat_delay": 0.4, "repeat_interval": 0.1, "slider_steps": 20}),
        ),
        set(
            "SaveFormat",
            json!({"autosave_every": 0, "autosave_slots": 3, "game": game_name(brief), "migrations": "", "version": 1}),
        ),
    ]
}

/// The controller entity and the screens' prefabs, added to a scene that already exists.
fn menu_ops(scene: &str, brief: &Brief, title: bool) -> Vec<Value> {
    let start = if title { "title" } else { "play" };
    let data = json!({"menus": {"start": start, "play": MAIN_FROM_SCENES, "title_scene": TITLE_FROM_SCENES, "title": brief.title, "languages": ["en", "fr", "de", "es"]}});
    let mut ops = resources(scene, brief);
    ops.push(
        json!({"op": "entity_create", "input": {"scene": scene, "name": "menus", "components": {
            "Script": {"path": format!("{HOME}/menus.ts")},
            "ScriptInit": {"data": data.to_string()},
            "WhilePaused": {},
        }}}),
    );
    for s in screens(title) {
        ops.push(json!({"op": "prefab_instantiate", "input": {"scene": scene, "file": format!("{HOME}/{s}.prefab.json")}}));
    }
    ops
}

/// Operations for the main scene: resources, controller and the pause screens.
pub fn game_ops(scene: &str, brief: &Brief) -> Vec<Value> {
    menu_ops(scene, brief, false)
}

/// Operations that create the title scene: a camera, the input map and the title screens.
pub fn title_ops(brief: &Brief) -> Vec<Value> {
    let (bg, _) = colors(brief);
    let mut ops = vec![
        json!({"op": "scene_create", "input": {"scene": TITLE_SCENE}}),
        json!({"op": "resource_set", "input": {"scene": TITLE_SCENE, "resource": "FixedStep", "value": {"dt": 0.016666668}}}),
        json!({"op": "resource_set", "input": {"scene": TITLE_SCENE, "resource": "InputConfig", "value": {"action_map": "main.actions.json"}}}),
        json!({"op": "entity_create", "input": {"scene": TITLE_SCENE, "name": "camera", "components": {
            "Camera": {"clear_color": rgba(bg), "projection": {"Perspective": {"far": 50.0, "fov_y_degrees": 60.0, "near": 0.05}}},
            "Transform": transform(0.0, 0.0, 1.2),
        }}}),
    ];
    ops.extend(menu_ops(TITLE_SCENE, brief, true));
    ops.push(json!({"op": "scene_validate", "input": {"scene": TITLE_SCENE}}));
    ops
}

/// Rows of the controls page: a label and the action it rebinds. The kit's own page lists
/// `jump` and `action`, which a template may not have, so the page is rewritten from this.
pub fn rebind_rows(def: &TemplateDef) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = def
        .actions
        .iter()
        .filter(|(name, _)| !name.starts_with("move_"))
        .map(|(name, _)| (name.to_uppercase(), (*name).to_string()))
        .collect();
    rows.push(("RESTART".into(), "restart".into()));
    rows.push(("PAUSE".into(), "menu.pause".into()));
    rows
}

/// The kit's controls prefab with its rebind rows replaced by `rows`; the panel is resized
/// by the row count. `None` when the prefab does not have the expected shape.
pub fn controls_prefab(kit_prefab: &str, rows: &[(String, String)]) -> Option<String> {
    let mut v: Value = serde_json::from_str(kit_prefab).ok()?;
    let e = v["entities"].get_mut(0)?;
    let items = e["components"]["UiContent"]["items"].as_array()?.clone();
    let old_len = items.len();
    let keep = |id: &str| items.iter().find(|i| i["id"] == id).cloned();
    let (title, reset, back) = (keep("title")?, keep("reset")?, keep("back")?);
    let mut new = vec![title];
    for (label, action) in rows {
        new.push(json!({"height": 0.0, "id": format!("rebind_{action}"), "span": 1,
            "widget": {"Button": {"action": format!("menu.rebind.{action}"), "text": format!("{label}  {{bind:{action}}}")}}}));
    }
    new.extend([reset, back]);
    let scale = new.len() as f64 / old_len as f64;
    e["components"]["UiFocusLinks"]["first"] = json!(format!("rebind_{}", rows.first()?.1));
    let node = e["components"]["UiNode"]["size"].as_object_mut()?;
    let y = (node.get("y")?.as_f64()? * scale).round();
    node.insert("y".into(), json!(y));
    let size = e["components"]["UiPanel"]["size"].as_object_mut()?;
    let h = (size.get("y")?.as_f64()? * scale * 1000.0).round() / 1000.0;
    size.insert("y".into(), json!(h));
    e["components"]["UiContent"]["items"] = Value::Array(new);
    serde_json::to_string_pretty(&v).ok()
}

/// Files of the kit a made game does not take: its demo scene and its own tests (the game
/// has tests of its own, `title.test.json` and `pause.test.json`).
pub fn skip_kit_file(path: &str) -> bool {
    path.starts_with("tests/") || path.starts_with("scenes/kit-") || path.ends_with("demo_game.ts")
}

/// The title test inputs: Enter on the first tick after the title opens (New game).
pub fn title_inputs() -> Value {
    json!({"format": "marionette.input-events", "version": 1, "events": [
        {"tick": 3, "input": "key:Enter", "value": 1},
        {"tick": 4, "input": "key:Enter", "value": 0},
    ]})
}

/// The title test: New game is chosen and the game scene is loaded.
pub fn title_test() -> Value {
    json!({"scene": TITLE_SCENE, "seed": 1, "ticks": 30, "input": "tests/title.inputs.json", "assertions": [
        {"event": {"kind": "menu.new_game", "at_least": 1, "at_most": 1}},
        {"event": {"kind": "script_error", "at_most": 0}},
        {"event": {"kind": "scene_change_failed", "at_most": 0}},
        {"field": {"entity": crate::template::GAME_ENTITY, "path": "Script.path", "op": "eq", "value": "scripts/game.ts"}},
    ]})
}

/// The pause test inputs: the pause key opens the pause menu and closes it again.
pub fn pause_inputs() -> Value {
    json!({"format": "marionette.input-events", "version": 1, "events": [
        {"tick": 5, "input": "key:Escape", "value": 1},
        {"tick": 6, "input": "key:Escape", "value": 0},
        {"tick": 15, "input": "key:Escape", "value": 1},
        {"tick": 16, "input": "key:Escape", "value": 0},
    ]})
}

/// The pause test: the menu opens once and the game resumes once.
pub fn pause_test() -> Value {
    json!({"scene": crate::template::SCENE, "seed": 1, "ticks": 30, "input": "tests/pause.inputs.json", "assertions": [
        {"event": {"kind": "menu.opened", "at_least": 1, "at_most": 1}},
        {"event": {"kind": "menu.resumed", "at_least": 1, "at_most": 1}},
        {"event": {"kind": "script_error", "at_most": 0}},
    ]})
}

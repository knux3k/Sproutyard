//! UI-2 (decision 0522): `ui_layout` gives the same relative layout at every window size, with
//! and without a player's UI scale, reports planted problems, and answers in about 2 KB.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent.call(op, input).unwrap_or_else(|e| panic!("{op}: {e}"))
}

/// Rows of one window size, by node id: the rectangle.
fn rects(out: &Value, size: &str) -> Vec<(u64, Vec<f64>)> {
    out["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["size"] == size)
        .map(|r| {
            let rect = r["rect"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            (r["id"].as_u64().unwrap(), rect)
        })
        .collect()
}

#[test]
fn the_example_keeps_its_proportions_at_every_size_and_player_scale() {
    let mut agent = Agent::new(repo(), true);
    for player in [None, Some(1.25)] {
        let out = call(
            &mut agent,
            "ui_layout",
            json!({ "scene": "examples/ui-scale.scene.json", "sizes": ["320x180", "640x360", "960x540"],
                    "player_scale": player, "limit": 500 }),
        );
        assert_eq!(out["warning_count"], 0, "{}", out["warnings"]);
        let p = player.unwrap_or(1.0);
        let factors: Vec<f64> = out["sizes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["factor"].as_f64().unwrap())
            .collect();
        assert_eq!(factors, [0.5 * p, 1.0 * p, 1.5 * p]);
        let small = rects(&out, "320x180");
        assert_eq!(small.len(), out["node_count"].as_u64().unwrap() as usize);
        for (size, times) in [("640x360", 2.0), ("960x540", 3.0)] {
            for ((id, a), (id2, b)) in small.iter().zip(rects(&out, size)) {
                assert_eq!(*id, id2);
                for (x, y) in a.iter().zip(&b) {
                    assert!(
                        (x * times - y).abs() < 0.02,
                        "node {id} at {size}: {a:?} vs {b:?}"
                    );
                }
            }
        }
        // The badge is a turned button: its turned bounds are reported.
        let badge = out["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["button"] == "news")
            .unwrap();
        assert!(badge["turned_bounds"].is_array(), "{badge}");
    }
    // The default answer is small.
    let out = call(
        &mut agent,
        "ui_layout",
        json!({ "scene": "examples/ui-scale.scene.json" }),
    );
    assert!(out.to_string().len() < 2400, "{} bytes", out.to_string().len());
    assert_eq!(out["sizes"].as_array().unwrap().len(), 3);
}

/// UI-8 (decision 0532): a settings screen built only from containers lays out at three window
/// sizes with no warnings; planted problems in its panel are reported.
#[test]
fn the_container_settings_screen_fits_and_planted_panel_problems_are_reported() {
    let mut agent = Agent::new(repo(), true);
    let out = call(
        &mut agent,
        "ui_layout",
        json!({ "scene": "examples/ui-settings.scene.json", "sizes": ["1280x720", "1920x1080", "1024x768"] }),
    );
    assert_eq!(out["sizes"].as_array().unwrap().len(), 3);
    assert_eq!(out["warning_count"], 0, "{}", out["warnings"]);

    // The same screen with a panel too short for it and a button label too long for its row.
    let dir = std::env::temp_dir().join(format!("sproutyard-ui-panels-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text = std::fs::read_to_string(repo().join("examples/ui-settings.scene.json")).unwrap();
    let mut scene: Value = serde_json::from_str(&text).unwrap();
    let panel = scene["entities"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["name"] == "settings")
        .unwrap();
    panel["components"]["UiPanel"]["size"]["y"] = json!(0.3);
    let items = panel["components"]["UiContent"]["items"].as_array_mut().unwrap();
    // The header button takes its label's width; one of the radio options does not fit.
    let radio = items.iter_mut().find(|i| i["id"] == "quality").unwrap();
    radio["widget"]["Radio"]["options"][2] = json!("HIGHEST POSSIBLE");
    std::fs::write(dir.join("s.scene.json"), serde_json::to_string(&scene).unwrap()).unwrap();
    std::fs::copy(
        repo().join("examples/ui-focus.actions.json"),
        dir.join("ui-focus.actions.json"),
    )
    .unwrap();
    let mut agent = Agent::new(&dir, false);
    let out = call(&mut agent, "ui_layout", json!({ "scene": "s.scene.json" }));
    let codes: Vec<&str> = out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"ui.panel_overflow"), "{}", out["warnings"]);
    let text = out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["code"] == "ui.panel_text_overflow")
        .unwrap_or_else(|| panic!("{}", out["warnings"]));
    assert!(text["message"].as_str().unwrap().contains("quality"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn planted_overflow_overlap_and_cut_off_nodes_are_reported() {
    let dir = std::env::temp_dir().join(format!("sproutyard-ui-layout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut agent = Agent::new(&dir, false);
    let scene = "s.scene.json";
    call(
        &mut agent,
        "scene_create",
        json!({ "scene": scene, "template": "empty" }),
    );
    let node = |x: f32, y: f32, w: f32, h: f32| json!({ "anchor": "TopLeft", "offset": {"x": x, "y": y}, "size": {"x": w, "y": h}, "layer": 0 });
    let white = json!({"r": 1, "g": 1, "b": 1, "a": 1});
    let mut add = |name: &str, comps: Value| {
        call(
            &mut agent,
            "entity_create",
            json!({ "scene": scene, "name": name, "components": comps }),
        )["id"]
            .as_u64()
            .unwrap()
    };
    let a = add(
        "a",
        json!({ "UiNode": node(10.0, 10.0, 100.0, 40.0), "UiRect": {"color": white}, "UiButton": {"action": "a"} }),
    );
    let b = add(
        "b",
        json!({ "UiNode": node(90.0, 30.0, 100.0, 40.0), "UiRect": {"color": white}, "UiButton": {"action": "b"} }),
    );
    // Beside a: touching is fine.
    add(
        "c",
        json!({ "UiNode": node(110.0, 10.0, 50.0, 10.0), "UiButton": {"action": "c"} }),
    );
    let long = add(
        "long",
        json!({ "UiNode": node(10.0, 100.0, 40.0, 16.0),
        "UiText": {"text": "MUCH TOO LONG", "size": 16.0, "color": white} }),
    );
    let wide = add(
        "wide",
        json!({ "UiNode": node(600.0, 10.0, 100.0, 20.0), "UiRect": {"color": white} }),
    );
    let out = call(
        &mut agent,
        "ui_layout",
        json!({ "scene": scene, "sizes": ["640x360"] }),
    );
    let warnings = out["warnings"].as_array().unwrap();
    let has = |code: &str, ids: &[u64]| {
        warnings
            .iter()
            .any(|w| w["code"] == code && w["ids"] == json!(ids))
    };
    assert!(has("ui.buttons_overlap", &[a, b]), "{out}");
    assert!(has("ui.text_overflow", &[long]), "{out}");
    assert!(has("ui.outside_window", &[wide]), "{out}");
    assert_eq!(out["warning_count"], 3, "{out}");
    // On a wider window the cut-off node fits.
    let out = call(
        &mut agent,
        "ui_layout",
        json!({ "scene": scene, "sizes": ["800x600"], "id": wide }),
    );
    assert_eq!(out["warning_count"], 2, "{out}");
    assert_eq!(out["rows"].as_array().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

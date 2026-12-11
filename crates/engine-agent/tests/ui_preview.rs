//! UI-5 (decision 0529): `ui_preview` draws a UI prefab alone at window sizes. The same call
//! gives the same files and the same rectangles; a state shows through `{state:..}` text.
//! Needs a GPU; skips without one unless SPROUTYARD_REQUIRE_GPU=1.

use engine_agent::Agent;
use engine_core::prefab::{FORMAT, VERSION};
use serde_json::{Value, json};

fn project(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-ui-preview-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("ui")).unwrap();
    let hud = json!({
        "format": FORMAT, "version": VERSION,
        "entities": [
            {"id": 1, "name": "hud", "components": {
                "UiNode": {"anchor": "TopLeft", "layer": 0, "offset": {"x": 20.0, "y": 20.0}, "size": {"x": 300.0, "y": 24.0}},
                "UiText": {"color": {"a": 1.0, "b": 1.0, "g": 1.0, "r": 1.0}, "size": 20.0,
                           "text": "SCORE {state:score|000000}"}}},
            {"id": 2, "name": "wide", "components": {
                "UiNode": {"anchor": "BottomRight", "layer": 0, "offset": {"x": -10.0, "y": -10.0}, "size": {"x": 40.0, "y": 24.0}},
                "UiText": {"color": {"a": 1.0, "b": 1.0, "g": 1.0, "r": 1.0}, "size": 20.0,
                           "text": "THIS TEXT IS FAR TOO LONG FOR ITS NODE"}}}
        ]
    });
    std::fs::write(
        d.join("ui/hud.prefab.json"),
        serde_json::to_string_pretty(&hud).unwrap(),
    )
    .unwrap();
    d
}

fn preview(agent: &mut Agent, extra: Value) -> Result<Value, String> {
    let mut input = json!({"prefab": "ui/hud.prefab.json", "sizes": ["320x180", "640x360"]});
    for (k, v) in extra.as_object().unwrap() {
        input[k] = v.clone();
    }
    agent.call("ui_preview", input).map_err(|e| e.to_string())
}

#[test]
fn a_prefab_is_drawn_alone_and_the_same_every_time() {
    let dir = project("same");
    let mut agent = Agent::new(dir.clone(), false);
    let a = match preview(&mut agent, json!({"state": {"score": 42}})) {
        Ok(v) => v,
        Err(e) if e.contains("gpu") || e.contains("GPU") || e.contains("adapter") => {
            assert_ne!(
                std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref(),
                Ok("1"),
                "GPU required: {e}"
            );
            eprintln!("skipping: no GPU");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let b = preview(&mut agent, json!({"state": {"score": 42}})).unwrap();
    assert_eq!(a["images"], b["images"], "same call, same files");
    assert_eq!(a["layout"]["rows"], b["layout"]["rows"]);
    assert_eq!(a["entities"], 2);
    let images = a["images"].as_array().unwrap();
    assert_eq!(images.len(), 2);
    for i in images {
        assert!(dir.join(i["path"].as_str().unwrap()).exists(), "{i}");
    }
    assert_ne!(
        images[0]["sha256"], images[1]["sha256"],
        "two sizes, two pictures"
    );
    // The long text overflows its node: reported, with the node id.
    let warnings = a["layout"]["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w["code"] == "ui.text_overflow" && w["ids"] == json!([2])),
        "{warnings:?}"
    );
    // The state changes the picture, not the layout.
    let c = preview(&mut agent, json!({"state": {"score": 7}})).unwrap();
    assert_ne!(c["images"][0]["sha256"], a["images"][0]["sha256"]);
    assert_eq!(c["layout"]["rows"], a["layout"]["rows"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn bad_input_is_refused_with_a_code() {
    let dir = project("bad");
    let mut agent = Agent::new(dir.clone(), false);
    let e = preview(&mut agent, json!({"state": [1]})).unwrap_err();
    assert!(e.contains("ui.bad_state"), "{e}");
    let e = preview(&mut agent, json!({"sizes": ["1x1", "2x2", "3x3", "4x4", "5x5"]})).unwrap_err();
    assert!(e.contains("ui.too_many_sizes"), "{e}");
    let e = preview(&mut agent, json!({"prefab": "ui/none.prefab.json"})).unwrap_err();
    assert!(e.contains("prefab.missing_file"), "{e}");
    let _ = std::fs::remove_dir_all(dir);
}

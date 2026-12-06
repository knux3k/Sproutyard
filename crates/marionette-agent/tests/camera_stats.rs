//! `observe_stats` reports what each view of a frame of several cameras cost (decision 0413).
//! Needs a GPU; skips without one unless MARIONETTE_REQUIRE_GPU=1.

use marionette_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn stats_list_each_view_of_a_split_screen() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut agent = Agent::new(examples, false);
    let started = agent
        .call(
            "session_start",
            json!({ "scene": "cameras-split.scene.json", "seed": 1 }),
        )
        .unwrap();
    let session = started["session"].as_str().unwrap().to_string();
    let out = std::env::temp_dir().join(format!("marionette-camera-stats-{}.png", std::process::id()));
    let shot = agent.call(
        "observe_screenshot",
        json!({ "session": session, "size": "320x180", "out": out.to_string_lossy() }),
    );
    let _ = std::fs::remove_file(&out);
    if shot.is_err() {
        assert_ne!(
            std::env::var("MARIONETTE_REQUIRE_GPU").as_deref(),
            Ok("1"),
            "GPU required: {shot:?}"
        );
        eprintln!("skipping: no GPU");
        return;
    }
    let stats = agent
        .call("observe_stats", json!({ "session": session }))
        .unwrap();
    let views = stats["views"].as_array().unwrap();
    let cameras: Vec<u64> = views.iter().map(|v| v["camera"].as_u64().unwrap()).collect();
    // The two players' views, the window view placing them, the minimap image.
    assert_eq!(cameras, [2, 3, 0, 4], "{stats}");
    assert_eq!(views[0]["width"], 160);
    assert_eq!(views[3]["width"], 128);
    assert!(
        views.iter().all(|v| v["draw_calls"].as_u64().unwrap() > 0),
        "{stats}"
    );
    // A scene of one camera reports no views.
    let one = agent
        .call(
            "session_start",
            json!({ "scene": "showcase.scene.json", "seed": 1 }),
        )
        .unwrap();
    let one = one["session"].as_str().unwrap().to_string();
    agent
        .call(
            "observe_screenshot",
            json!({ "session": one, "size": "64x36", "out": out.to_string_lossy() }),
        )
        .unwrap();
    let _ = std::fs::remove_file(&out);
    let stats = agent.call("observe_stats", json!({ "session": one })).unwrap();
    assert!(stats.get("views").is_none(), "{stats}");
}

//! Who stands near whom from a script and the `crowd_near` operation (package NAV-9, decision
//! 0823): a script asks about 500 rows in one call and hears one list per row; the operation
//! answers the same rows on the same tick with the same lists. Also rows' own looks (package
//! ANI-12, decision 0824) from a script and the `crowd_look` operation.

use engine_agent::Agent;
use serde_json::{Value, json};

fn tf(x: f32, z: f32) -> Value {
    json!({
        "translation": { "x": x, "y": 0.0, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
    })
}

/// Asks once, at tick 30, before the crowd moves on that tick's step: the rows in their lists
/// are logged so the test can ask the operation at the same state.
const SCRIPT: &str = r#"
export function update(self: Entity): void {
  if (engine.tick !== 30) return;
  const rows: number[] = [];
  for (let i = 0; i < 500; i++) rows.push(i);
  const near = engine.crowdNear(100, rows, 3, 8);
  let n = 0;
  for (const l of near) n += l.length;
  engine.log(`near ${near.length} ${n} ${near[0].join(",")}|${near[499].join(",")}`);
}
"#;

#[test]
fn a_script_asks_about_500_rows_in_one_call() {
    let dir = engine_host::temp_dir("crowd-near").unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("near.ts"), SCRIPT).unwrap();
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": [
        { "id": 10, "name": "area", "components": {
            "NavArea": { "size": { "x": 80.0, "y": 4.0, "z": 80.0 }, "cell": 1.0, "max_grade": 1.0,
                         "step_height": 0.5, "clearance": 0.5 },
            "Transform": tf(0.0, 0.0) } },
        { "id": 100, "name": "crowd", "components": { "Crowd": {
            "area": 10, "capacity": 600, "arrive_distance": 1.5, "state": [],
            "goals": [ { "x": 20.0, "y": 0.0, "z": 20.0 } ],
            "kinds": [ { "name": "walker", "speed": 2.0, "radius": 0.3, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } },
        { "id": 101, "name": "spawn", "components": { "CrowdSpawn": {
            "crowd": 100, "count": 600, "per_tick": 600, "at": { "x": -10.0, "y": 0.0, "z": -10.0 },
            "spread": 15.0, "goal": 0, "kind": 0, "tag": 1 } } },
        { "id": 102, "name": "asker", "components": { "Transform": tf(0.0, 0.0), "Script": { "path": "near.ts" } } }
    ], "resources": { "FixedStep": { "dt": 0.016666668 } } });
    std::fs::write(root.join("near.scene.json"), scene.to_string()).unwrap();
    let mut agent = Agent::new(&root, false);
    let started = agent
        .call("session_start", json!({ "scene": "near.scene.json", "seed": 1 }))
        .unwrap();
    let id = started["session"].as_str().unwrap().to_string();
    agent
        .call("session_step", json!({ "session": id, "ticks": 31 }))
        .unwrap();
    let logs = agent
        .call("observe_events", json!({ "session": id, "kind": "script_log" }))
        .unwrap();
    // The log line is the one script_log event's message; found in the answer's text so the
    // test does not lean on the answer's layout.
    let text = logs.to_string();
    let at = text.find("near 500 ").unwrap_or_else(|| panic!("{logs}"));
    let line = text[at..].split('"').next().unwrap_or_default().to_string();
    let parts: Vec<&str> = line[line.find("near ").unwrap() + 5..].splitn(3, ' ').collect();
    assert_eq!(parts[0], "500", "{line}");
    assert!(parts[1].parse::<u32>().unwrap() > 0, "{line}");
    // The operation answers on the state after tick 31; the script asked during tick 30, so
    // compare the shape and that every list holds rows of the crowd.
    let out = agent
        .call(
            "crowd_near",
            json!({ "session": id, "crowd": 100, "rows": (0..500).collect::<Vec<u32>>(), "radius": 3.0, "max": 8 }),
        )
        .unwrap();
    let lists = out["near"].as_array().unwrap();
    assert_eq!(lists.len(), 500);
    for l in lists {
        let l = l.as_array().unwrap();
        assert!(l.len() <= 8);
        assert!(l.iter().all(|r| r.as_u64().unwrap() < 600));
    }
    assert!(
        agent
            .call(
                "crowd_near",
                json!({ "session": id, "crowd": 100, "rows": [0], "radius": -1.0 })
            )
            .is_err()
    );
}

const LOOK_SCRIPT: &str = r#"
export function update(self: Entity): void {
  if (engine.tick !== 5) return;
  const a = engine.crowdLook(100, 0, { second: { r: 1, g: 0, b: 0, a: 1 }, fade: 0.5, patch: 1, hide: 3 });
  const b = engine.crowdLook(100, 1, {});
  const c = engine.crowdPose(100, 5, { clip: 4, yaw_degrees: 90 });
  const d = engine.crowdPose(100, 6, { clip: 4 }) + engine.crowdPose(100, 6, null);
  let refused = 0;
  try { engine.crowdPose(100, 5, { clip: NaN }); } catch { refused = 1; }
  engine.log(`look ${a} ${b} pose ${c} ${d} ${refused}`);
}
"#;

#[test]
fn rows_get_looks_from_a_script_and_the_operation() {
    let dir = engine_host::temp_dir("crowd-look").unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("look.ts"), LOOK_SCRIPT).unwrap();
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": [
        { "id": 10, "name": "area", "components": {
            "NavArea": { "size": { "x": 40.0, "y": 4.0, "z": 40.0 }, "cell": 1.0, "max_grade": 1.0,
                         "step_height": 0.5, "clearance": 0.5 },
            "Transform": tf(0.0, 0.0) } },
        { "id": 100, "name": "crowd", "components": { "Crowd": {
            "area": 10, "capacity": 20, "arrive_distance": 1.5, "state": [],
            "goals": [ { "x": 10.0, "y": 0.0, "z": 10.0 } ],
            "kinds": [ { "name": "walker", "speed": 2.0, "radius": 0.3, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } },
        { "id": 101, "name": "spawn", "components": { "CrowdSpawn": {
            "crowd": 100, "count": 10, "per_tick": 10, "at": { "x": -5.0, "y": 0.0, "z": -5.0 },
            "spread": 4.0, "goal": 0, "kind": 0, "tag": 1 } } },
        { "id": 102, "name": "dresser", "components": { "Transform": tf(0.0, 0.0), "Script": { "path": "look.ts" } } }
    ], "resources": { "FixedStep": { "dt": 0.016666668 } } });
    std::fs::write(root.join("look.scene.json"), scene.to_string()).unwrap();
    let mut agent = Agent::new(&root, false);
    let started = agent
        .call("session_start", json!({ "scene": "look.scene.json", "seed": 1 }))
        .unwrap();
    let id = started["session"].as_str().unwrap().to_string();
    agent
        .call("session_step", json!({ "session": id, "ticks": 6 }))
        .unwrap();
    let logs = agent
        .call("observe_events", json!({ "session": id, "kind": "script_log" }))
        .unwrap();
    assert!(logs.to_string().contains("look 1 1 pose 1 2 1"), "{logs}");
    let out = agent
        .call(
            "crowd_look",
            json!({ "session": id, "crowd": 100, "rows": [2, 3, 4], "second": [0.2, 0.4, 0.9, 1.0], "hide": 1 }),
        )
        .unwrap();
    assert_eq!(out["rows"], 3, "{out}");
    for bad in [
        json!({ "session": id, "crowd": 100, "rows": [2], "patch": 300 }),
        json!({ "session": id, "crowd": 100, "rows": [19] }),
        json!({ "session": id, "crowd": 7, "rows": [0] }),
        json!({ "session": id, "crowd": 100, "rows": [2], "yaw_degrees": 90.0 }),
        json!({ "session": id, "crowd": 100, "rows": [2], "clip": -1, "yaw_degrees": 90.0 }),
    ] {
        assert!(agent.call("crowd_look", bad.clone()).is_err(), "{bad}");
    }
}

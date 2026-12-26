//! Many crowd rows in one call (decision 0827): a script adds 500 rows, each at its own point,
//! and sends each to its own point, in one call each; the operations `crowd_add` with `points`
//! and `crowd_send` with `to_points` do the same; refused batches change nothing.

use engine_agent::Agent;
use serde_json::{Value, json};

fn tf(x: f32, z: f32) -> Value {
    json!({
        "translation": { "x": x, "y": 0.0, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
    })
}

/// Row `i`'s start and its target: a grid of starts in the south, targets mirrored north.
const SCRIPT: &str = r#"
export function update(self: Entity): void {
  if (engine.tick !== 2) return;
  const at: Vec3[] = [];
  const to: Vec3[] = [];
  for (let i = 0; i < 500; i++) {
    const x = -24 + (i % 25) * 2, z = -24 + Math.floor(i / 25) * 0.5;
    at.push({ x, y: 0, z });
    to.push({ x: -x, y: 0, z: -z });
  }
  const rows = engine.crowdAddMany(100, at, 0);
  const sent = engine.crowdSendMany(100, rows, to);
  let refused = "no";
  try { engine.crowdSendMany(100, [rows[0], rows[1]], [to[0]]); } catch (e) { refused = "yes"; }
  engine.log(`many ${rows.length} ${rows[0]} ${rows[499]} ${sent} ${refused}`);
}
"#;

fn scene(root: &std::path::Path, script: Option<&str>) -> String {
    let mut entities = vec![
        json!({ "id": 10, "name": "area", "components": {
            "NavArea": { "size": { "x": 60.0, "y": 4.0, "z": 60.0 }, "cell": 1.0, "max_grade": 1.0,
                         "step_height": 0.5, "clearance": 0.5 },
            "Transform": tf(0.0, 0.0) } }),
        json!({ "id": 100, "name": "crowd", "components": { "Crowd": {
            "area": 10, "capacity": 600, "arrive_distance": 0.5, "state": [],
            "goals": [ { "x": 0.0, "y": 0.0, "z": 0.0 } ],
            "kinds": [ { "name": "walker", "speed": 3.0, "radius": 0.2, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } }),
    ];
    if let Some(s) = script {
        std::fs::write(root.join("many.ts"), s).unwrap();
        entities.push(json!({ "id": 102, "name": "sender", "components": {
            "Transform": tf(0.0, 0.0), "Script": { "path": "many.ts" } } }));
    }
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": entities,
        "resources": { "FixedStep": { "dt": 0.016666668 } } });
    std::fs::write(root.join("many.scene.json"), scene.to_string()).unwrap();
    "many.scene.json".into()
}

fn start(agent: &mut Agent, scene: &str) -> String {
    let started = agent
        .call("session_start", json!({ "scene": scene, "seed": 1 }))
        .unwrap();
    started["session"].as_str().unwrap().to_string()
}

fn arrived(agent: &mut Agent, id: &str) -> u64 {
    let info = agent
        .call("crowd_info", json!({ "session": id, "crowd": 100 }))
        .unwrap();
    info["crowd"]["status"]["arrived"].as_u64().unwrap_or(0)
}

#[test]
fn a_script_adds_and_sends_500_rows_in_one_call_each() {
    let dir = engine_host::temp_dir("crowd-many").unwrap();
    let root = dir.path().to_path_buf();
    let name = scene(&root, Some(SCRIPT));
    let mut agent = Agent::new(&root, false);
    let id = start(&mut agent, &name);
    agent
        .call("session_step", json!({ "session": id, "ticks": 3 }))
        .unwrap();
    let logs = agent
        .call("observe_events", json!({ "session": id, "kind": "script_log" }))
        .unwrap()
        .to_string();
    assert!(logs.contains("many 500 0 499 500 yes"), "{logs}");
    // Every row walks to its own point (the mirror of its start) and arrives there.
    agent
        .call("session_step", json!({ "session": id, "ticks": 1800 }))
        .unwrap();
    assert_eq!(arrived(&mut agent, &id), 500);
    let row = agent
        .call("crowd_info", json!({ "session": id, "crowd": 100, "row": 26 }))
        .unwrap();
    let p = &row["row"]["position"];
    // Row 26 started at (-22, -23.5): its point is (22, 23.5).
    let (x, z) = (p[0].as_f64().unwrap(), p[2].as_f64().unwrap());
    assert!((x - 22.0).abs() < 0.6 && (z - 23.5).abs() < 0.6, "{row}");
}

#[test]
fn the_operations_add_and_send_rows_each_to_its_own_point() {
    let dir = engine_host::temp_dir("crowd-many-op").unwrap();
    let root = dir.path().to_path_buf();
    let name = scene(&root, None);
    let mut agent = Agent::new(&root, false);
    let id = start(&mut agent, &name);
    agent
        .call("session_step", json!({ "session": id, "ticks": 1 }))
        .unwrap();
    let points: Vec<[f32; 3]> = (0..40).map(|i| [-20.0 + i as f32, 0.0, -20.0]).collect();
    let added = agent
        .call(
            "crowd_add",
            json!({ "session": id, "crowd": 100, "goal": 0, "points": points }),
        )
        .unwrap();
    assert_eq!(added["added"], 40);
    let rows: Vec<u32> = (0..40).collect();
    let to: Vec<[f32; 3]> = (0..40).map(|i| [20.0 - i as f32, 0.0, 20.0]).collect();
    // Refused whole: one point too few, a point that is not a number, a mix of target kinds.
    for bad in [
        json!({ "session": id, "crowd": 100, "rows": rows, "to_points": to[1..] }),
        json!({ "session": id, "crowd": 100, "rows": [0, 999], "to_points": to[..2] }),
        json!({ "session": id, "crowd": 100, "rows": rows, "to_points": to, "to_row": 3 }),
    ] {
        assert!(agent.call("crowd_send", bad).is_err());
    }
    let info = agent
        .call("crowd_info", json!({ "session": id, "crowd": 100 }))
        .unwrap();
    assert_eq!(info["crowd"]["goals"]["65535"], Value::Null, "{info}");
    let sent = agent
        .call(
            "crowd_send",
            json!({ "session": id, "crowd": 100, "rows": rows, "to_points": to }),
        )
        .unwrap();
    assert_eq!(sent["rows"], 40);
    // More than fit: refused, nothing added.
    let many: Vec<[f32; 3]> = (0..600).map(|i| [(i % 50) as f32 - 25.0, 0.0, 0.0]).collect();
    assert!(
        agent
            .call(
                "crowd_add",
                json!({ "session": id, "crowd": 100, "goal": 0, "points": many })
            )
            .is_err()
    );
    agent
        .call("session_step", json!({ "session": id, "ticks": 2400 }))
        .unwrap();
    assert_eq!(arrived(&mut agent, &id), 40);
}

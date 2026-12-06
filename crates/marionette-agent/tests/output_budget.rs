//! Output budgets (AI-2, decision 0657): what an agent reads back stays small. Every read
//! operation (one that does not change files or sessions) is called on the showcase scene and
//! on a 10,000-entity scene and must answer in at most 2 KB, unless [`EXEMPT`] says why not;
//! a failed call is capped the same way. The listing an MCP client reads (tool descriptions,
//! bytes per preset) is pinned too.
//!
//! An operation with no entry in [`INPUTS`] is called with the scene (or session) when its
//! input has one, else with `{}`, so a new operation is covered the day it is added. An
//! operation that needs more input gets a line in [`INPUTS`]; one that cannot stay under 2 KB
//! gets a line in [`EXEMPT`] with its limit and why.

use marionette_agent::Agent;
use marionette_agent::mcp::{McpOptions, McpServer};
use serde_json::{Value, json};

const LIMIT: usize = 2048;

/// Operations that need more than a scene: their input. `$scene` and `$session` are replaced.
const INPUTS: &[(&str, &str)] = &[
    ("scene_measure", r#"{"scene":"$scene","measure":{"kind":"hash"}}"#),
    ("scene_find", r#"{"scene":"$scene","name":"*"}"#),
    ("observe_entity", r#"{"scene":"$scene","id":1}"#),
    ("observe_text", r#"{"scene":"$scene","id":1}"#),
    ("observe_logs", r#"{"session":"$session"}"#),
    ("observe_stats", r#"{"session":"$session"}"#),
    (
        "observe_raycast",
        r#"{"scene":"$scene","origin":{"x":0,"y":5,"z":0},"direction":{"x":0,"y":-1,"z":0}}"#,
    ),
    ("observe_events", r#"{"session":"$session"}"#),
    ("observe_tree", r#"{"session":"$session"}"#),
    ("observe_query", r#"{"session":"$session"}"#),
    ("anim_pose", r#"{"scene":"$scene","id":1}"#),
];

/// Operations allowed over [`LIMIT`] with the bytes they may use and why.
const EXEMPT: &[(&str, usize, &str)] = &[(
    "project_schema",
    3072,
    "one name per registered component and resource type, so it grows with every module; \
     `types` narrows the schemas, not the names (it passed 2 KB with UI-4's four types)",
)];

fn call(agent: &mut Agent, op: &str, input: Value) -> Result<Value, Value> {
    agent
        .call(op, input)
        .map_err(|e| serde_json::to_value(e).unwrap_or(Value::Null))
}

fn size(v: &Value) -> usize {
    serde_json::to_string(v).map(|s| s.len()).unwrap_or(0)
}

fn project(tag: &str, scene: &Value) -> (marionette_host::TempDir, Agent) {
    let dir = marionette_host::temp_dir(tag).unwrap();
    std::fs::write(
        dir.path().join("marionette.json"),
        r#"{ "format": "marionette.project", "version": 1, "name": "fixture" }"#,
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("scenes")).unwrap();
    std::fs::write(
        dir.path().join("scenes/a.scene.json"),
        serde_json::to_string(scene).unwrap(),
    )
    .unwrap();
    let agent = Agent::new(dir.path(), false);
    (dir, agent)
}

fn showcase() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/showcase.scene.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn big_scene() -> Value {
    let mut doc = showcase();
    let entities = doc["entities"].as_array_mut().unwrap();
    for i in 0..10_000u64 {
        let (x, z) = ((i % 100) as f64 * 3.0 - 150.0, (i / 100) as f64 * 3.0 - 150.0);
        entities.push(
            json!({ "id": 1000 + i, "name": format!("tile_{i:05}"), "components": {
            "Transform": { "translation": { "x": x, "y": 0.0, "z": z },
                           "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                           "scale": { "x": 1, "y": 1, "z": 1 } },
            "Model": { "asset": "primitive:cube" } } }),
        );
    }
    doc
}

/// Calls every read operation and returns `(operation, bytes, ok)` for each.
fn sizes(agent: &mut Agent) -> Vec<(String, usize, bool)> {
    let started = agent
        .call("session_start", json!({ "scene": "scenes/a.scene.json" }))
        .unwrap_or_else(|e| panic!("session_start: {e:?}"));
    let session = started["session"].as_str().unwrap_or("").to_string();
    let reads: Vec<(String, Value)> = agent
        .operations()
        .filter(|o| !o.mutating)
        .map(|o| {
            let props = o.input_schema["properties"].as_object();
            let has = |k: &str| props.is_some_and(|p| p.contains_key(k));
            let input = match INPUTS.iter().find(|(n, _)| *n == o.name) {
                Some((_, text)) => text
                    .replace("$scene", "scenes/a.scene.json")
                    .replace("$session", &session),
                None if has("session") && !has("scene") => json!({ "session": session }).to_string(),
                None if has("scene") => json!({ "scene": "scenes/a.scene.json" }).to_string(),
                None => "{}".to_string(),
            };
            (
                o.name.to_string(),
                serde_json::from_str(&input).unwrap_or(Value::Null),
            )
        })
        .collect();
    reads
        .into_iter()
        .map(|(name, input)| {
            let r = call(agent, &name, input);
            let (ok, bytes) = match &r {
                Ok(v) => (true, size(v)),
                Err(e) => (false, size(e)),
            };
            (name, bytes, ok)
        })
        .collect()
}

fn check(tag: &str, scene: &Value) {
    let (_dir, mut agent) = project(tag, scene);
    let mut over = Vec::new();
    for (name, bytes, ok) in sizes(&mut agent) {
        eprintln!("{tag} {name} {bytes} {ok}");
        let limit = EXEMPT
            .iter()
            .find(|(n, _, _)| *n == name)
            .map_or(LIMIT, |(_, l, _)| *l);
        if bytes > limit {
            over.push(format!("{name}: {bytes} bytes (limit {limit}, ok={ok})"));
        }
    }
    assert!(over.is_empty(), "{tag}: over budget:\n{}", over.join("\n"));
}

#[test]
fn every_read_operation_answers_in_2kb_on_the_showcase_scene() {
    check("showcase", &showcase());
}

#[test]
fn every_read_operation_answers_in_2kb_on_a_10000_entity_scene() {
    check("big", &big_scene());
}

fn listing(tools: &[&str], lean: bool) -> Vec<rmcp::model::Tool> {
    let options = McpOptions {
        tools: tools.iter().map(|s| s.to_string()).collect(),
        lean,
    };
    McpServer::with_options(Agent::new(".", false), &options)
        .unwrap()
        .tools()
        .to_vec()
}

/// Bytes of the whole tool listing per preset (tools/list). Measured 2026-12-03: all 337,120,
/// all lean 172,470, core 102,337, core lean 58,438. The limits leave room for about two
/// dozen new operations; raising one needs a decision record (decision 0657), because every
/// listed byte is read on every request of a client that does not cache it. "all" went from
/// 360,000 to 365,000 on 2026-12-06 (decision 0506): main stood at 359,110 and `sfx_make` is 2,005.
const LISTING_LIMITS: &[(&str, usize)] = &[
    ("all", 365_000),
    ("all lean", 185_000),
    ("core", 110_000),
    ("core lean", 63_000),
];
/// Longest tool description, and biggest single tool (description and both schemas).
const DESCRIPTION_LIMIT: usize = 700;
const TOOL_LIMIT: usize = 10_500;

#[test]
fn the_tool_listing_stays_inside_its_pinned_sizes() {
    for (label, tools, lean) in [
        ("all", vec!["all"], false),
        ("all lean", vec!["all"], true),
        ("core", vec!["core"], false),
        ("core lean", vec!["core"], true),
    ] {
        let list = listing(&tools, lean);
        let sizes: Vec<(usize, &str)> = list
            .iter()
            .map(|t| (serde_json::to_string(t).map_or(0, |s| s.len()), t.name.as_ref()))
            .collect();
        let total: usize = sizes.iter().map(|(n, _)| n).sum();
        let limit = LISTING_LIMITS
            .iter()
            .find(|(l, _)| *l == label)
            .map_or(0, |(_, n)| *n);
        assert!(total <= limit, "{label} listing is {total} bytes, limit {limit}");
        let biggest = sizes.iter().max().copied().unwrap_or((0, ""));
        assert!(
            biggest.0 <= TOOL_LIMIT,
            "{label}: tool {} is {} bytes, limit {TOOL_LIMIT}",
            biggest.1,
            biggest.0
        );
        for t in &list {
            let len = t.description.as_deref().map_or(0, str::len);
            assert!(
                len <= DESCRIPTION_LIMIT,
                "{label}: {} has a {len} byte description, limit {DESCRIPTION_LIMIT}",
                t.name
            );
        }
    }
}

#[test]
fn the_default_listing_is_core_and_core_is_much_smaller() {
    let default = listing(&[], false);
    let core = listing(&["core"], false);
    let all = listing(&["all"], false);
    assert_eq!(default.len(), core.len(), "the default listing is `core`");
    assert!(
        core.len() * 2 < all.len(),
        "core {} of {} tools",
        core.len(),
        all.len()
    );
    for needed in ["ops_find", "ops_call", "ops_stats"] {
        assert!(
            core.iter().any(|t| t.name == needed),
            "{needed} is in the core listing"
        );
    }
    assert!(!core.iter().any(|t| t.name == "anim_pose"));
}

#[test]
fn a_core_client_finds_and_calls_anim_pose_without_restarting() {
    let (_dir, agent) = project("discover", &showcase());
    let server = McpServer::with_options(agent, &McpOptions::default()).unwrap();
    assert!(!server.tools().iter().any(|t| t.name == "anim_pose"));
    let refused = server.call("anim_pose", json!({ "scene": "scenes/a.scene.json", "id": 1 }));
    assert_eq!(refused.is_error, Some(true));
    assert!(
        serde_json::to_string(&refused.structured_content)
            .unwrap()
            .contains("ops_call"),
        "the refusal names the way in: {refused:?}"
    );

    let found = server.call("ops_find", json!({ "query": "pose animation" }));
    assert_ne!(found.is_error, Some(true), "{found:?}");
    let found = found.structured_content.unwrap();
    assert_eq!(found["operations"][0]["name"], "anim_pose", "{found}");
    assert!(size(&found) < LIMIT);

    let described = server
        .call("ops_find", json!({ "name": "anim_pose" }))
        .structured_content
        .unwrap();
    assert!(
        described["input_schema"]["properties"]["id"].is_object(),
        "{described}"
    );

    // The call reaches the operation itself: its own answer comes back, not a refusal.
    let called = server.call(
        "ops_call",
        json!({ "name": "anim_pose", "input": { "scene": "scenes/a.scene.json", "id": 1 } }),
    );
    let text = serde_json::to_string(&called.structured_content).unwrap();
    assert!(
        !text.contains("not_enabled") && !text.contains("unknown_operation"),
        "{text}"
    );

    // The record names the operation that ran, not the wrapper.
    let stats = server.call("ops_stats", json!({})).structured_content.unwrap();
    let rows = stats["ops"].as_array().unwrap();
    assert!(rows.iter().any(|r| r["op"] == "anim_pose"), "{stats}");
    assert!(rows.iter().all(|r| r["op"] != "ops_call"), "{stats}");
    assert!(stats["recording"].as_bool().unwrap());
}

#[test]
fn ops_stats_counts_calls_errors_by_code_and_bytes_and_stays_bounded() {
    let (_dir, agent) = project("stats", &showcase());
    let server = McpServer::with_options(agent, &McpOptions::default()).unwrap();
    for _ in 0..3 {
        server.call("project_overview", json!({}));
    }
    server.call("scene_validate", json!({ "scene": "scenes/missing.scene.json" }));
    for i in 0..200 {
        // A name outside the table never makes a row of its own.
        server.call("ops_call", json!({ "name": format!("nope_{i}") }));
    }
    let stats = server
        .call("ops_stats", json!({ "limit": 30 }))
        .structured_content
        .unwrap();
    let rows = stats["ops"].as_array().unwrap();
    let row = |name: &str| rows.iter().find(|r| r["op"] == name).cloned().unwrap_or_default();
    assert_eq!(row("project_overview")["calls"], 3, "{stats}");
    assert!(row("project_overview")["bytes"].as_u64().unwrap() > 0);
    assert!(
        !row("scene_validate")["errors"].as_object().unwrap().is_empty(),
        "{stats}"
    );
    assert_eq!(row("(unknown)")["calls"], 200, "{stats}");
    assert!(rows.len() <= 6, "rows stay few: {stats}");
    assert!(size(&stats) < LIMIT, "{} bytes", size(&stats));
}

#[test]
fn errors_are_capped_with_a_count() {
    let mut doc = showcase();
    let entities = doc["entities"].as_array_mut().unwrap();
    for i in 0..2_000u64 {
        entities.push(json!({ "id": 5000 + i, "name": format!("bad_{i}"),
            "components": { "NoSuchComponent": { "x": i } } }));
    }
    let (_dir, mut agent) = project("broken", &doc);
    for op in [
        "scene_validate",
        "scene_run",
        "project_validate",
        "observe_tree",
        "scene_summary",
    ] {
        let r = call(&mut agent, op, json!({ "scene": "scenes/a.scene.json" }));
        let bytes = match &r {
            Ok(v) => size(v),
            Err(e) => size(e),
        };
        eprintln!("broken {op} {bytes}");
        assert!(
            bytes <= LIMIT,
            "{op}: {bytes} bytes for a scene with 2,000 errors: {r:?}"
        );
    }
}

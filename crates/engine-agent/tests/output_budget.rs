//! Output budgets (AI-2, decision 0657): what an agent reads back stays small. Every read
//! operation (one that does not change files or sessions) is called on the showcase scene and
//! on a 10,000-entity scene and must answer in at most 2 KB, unless [`EXEMPT`] says why not;
//! a failed call is capped the same way. The listing an MCP client reads (tool descriptions,
//! bytes per preset) is pinned too.
//!
//! An operation with no entry in [`INPUTS`] is called with the scene (or session) when its
//! input has one, else with `{}`, so a new operation is covered the day it is added. An
//! operation that needs more input gets a line in [`INPUTS`]; one that cannot stay under 2 KB
//! gets a line in [`EXEMPT`] with its limit and why. A listing never does: it pages instead
//! (package AI-11, decision 0670), and a test lists twice today's operations to hold that.

use engine_agent::engine::Engine;
use engine_agent::mcp::{McpOptions, McpServer};
use engine_agent::{Agent, listing, op};
use engine_core::Errors;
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
    ("observe_profile", r#"{"scene":"$scene","ticks":20}"#),
    (
        "observe_raycast",
        r#"{"scene":"$scene","origin":{"x":0,"y":5,"z":0},"direction":{"x":0,"y":-1,"z":0}}"#,
    ),
    ("observe_events", r#"{"session":"$session"}"#),
    ("observe_tree", r#"{"session":"$session"}"#),
    ("observe_query", r#"{"session":"$session"}"#),
    ("anim_pose", r#"{"scene":"$scene","id":1}"#),
    (
        "observe_explain",
        r#"{"scene":"$scene","id":1,"question":"visible"}"#,
    ),
];

/// Operations allowed over [`LIMIT`] with the bytes they may use and why. Empty since AI-11
/// paged `project_schema`, the last listing here; a new entry needs a decision record.
const EXEMPT: &[(&str, usize, &str)] = &[];

fn call(agent: &mut Agent, op: &str, input: Value) -> Result<Value, Value> {
    agent
        .call(op, input)
        .map_err(|e| serde_json::to_value(e).unwrap_or(Value::Null))
}

fn size(v: &Value) -> usize {
    serde_json::to_string(v).map(|s| s.len()).unwrap_or(0)
}

fn project(tag: &str, scene: &Value) -> (engine_host::TempDir, Agent) {
    let dir = engine_host::temp_dir(tag).unwrap();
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

fn twin(_: &mut Agent, _: Value) -> Result<Value, Errors> {
    Ok(Value::Null)
}

/// The listings keep their limits with twice today's operations (package AI-11): every
/// operation gets a twin `<name>_twin` in the same group. Twice today's types and kits are
/// held by the unit tests in `listing.rs` and `kits.rs` (types need Rust types to register).
#[test]
fn twice_todays_operations_keep_the_listings_small() {
    let today: Vec<(String, String, bool)> = Agent::new(".", false)
        .operations()
        .map(|o| (o.name.to_string(), o.description.to_string(), o.mutating))
        .collect();
    let mut builder = Engine::builder();
    for (name, description, mutating) in &today {
        // `op` takes static text, as a game's operation table is; leaked once per test.
        let name: &'static str = Box::leak(format!("{name}_twin").into_boxed_str());
        let description: &'static str = Box::leak(description.clone().into_boxed_str());
        builder = builder.op(op(name, description, *mutating, twin));
    }
    let (dir, _) = project("twins", &showcase());
    let mut agent = Agent::with_engine(dir.path(), false, builder.build().unwrap());
    assert_eq!(agent.operations().count(), today.len() * 2);

    let summary = listing::brief(&agent, &[], 0).unwrap();
    let bytes = size(&json!(summary));
    eprintln!("twins brief summary {bytes}");
    assert!(bytes <= listing::SUMMARY_BYTES, "summary {bytes} bytes");
    assert_eq!(summary.total, today.len() * 2);

    // Every group, and the whole table, page in 2 KB and reach every operation.
    let mut specs: Vec<String> = summary.groups.keys().cloned().collect();
    specs.push("all".into());
    for spec in specs {
        let tools = vec![spec.clone()];
        let (mut seen, mut offset, mut total) = (0, Some(0), 0);
        while let Some(o) = offset {
            let page = listing::brief(&agent, &tools, o).unwrap();
            let bytes = size(&json!(page));
            assert!(bytes <= LIMIT, "--tools {spec} page at {o}: {bytes} bytes");
            seen += page.operations.len();
            total = page.total;
            offset = page.next_offset;
        }
        assert_eq!(seen, total, "--tools {spec}");
    }

    for (name, input) in [
        ("project_schema", json!({})),
        ("kit_list", json!({})),
        ("ops_find", json!({})),
        ("ops_find", json!({ "query": "scene" })),
    ] {
        let bytes = size(&agent.call(name, input).unwrap());
        assert!(bytes <= LIMIT, "{name} with twins: {bytes} bytes");
    }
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
/// listed byte is read on every request of a client that does not cache it. Core was raised
/// by 1,000 to 111,000 on 2026-12-06 (decision 0670): main stood at 109,978, and paging
/// `project_schema` adds 262 bytes of inputs and outputs that keep its answer small. All went
/// from 360,000 to 375,000 and all lean from 185,000 to 190,000 the same day (decision 0453):
/// the animation graph's two operations put them at 362,000 and 185,263. Core went to 112,500
/// with `observe_explain` (decision 0636): 110,379 before it, 112,206 with its 1,827 bytes;
/// core lean went from 63,000 to 64,500 with it (63,266). All went to 380,000 and all lean to
/// 194,500 with generated-asset placement (decision 0554): `generate_run`'s `place` and the new
/// recipe fields add about 5,050 and 2,050 bytes (367,684 and 188,297 before them, measured
/// with `--all-features`; the workspace build lists about 1,150 more; all lean stood at
/// 191,963 with `--all-features` when it merged). All went to 382,500 with the hands
/// operations (decision 0519): 380,133 with them on main 46fddd7. All went to 386,500 and all lean
/// to 197,500 with the world cell operations (decision 0374): 383,895 and 196,160 with them on
/// main 1b149f6. All went to 394,000 and all lean to 203,500 with the optional fluid
/// module's three operations (decision 0477): about 7,600 bytes, 391,490 and 200,930 with
/// them on main 5787c97 (`--all-features`); seven operations had listed 13,900. All went to
/// 398,000 and all lean to 207,500 with the replay and ghost operations and the watcher
/// fields of net_simulate (decision 0573), then to 403,000 and 212,500 together with the three
/// terrain operations (decision 0428; schemas cut from 8.3 to 6.1 KB first, inputs and
/// descriptions about 4,200 bytes). All went to 406,000 with `anim_bake_crowd` (decision
/// 0466): 2,443 bytes, 405,381 with it on main 3036e57. Then to 407,000 with fluid mixing's
/// answers in `fluid_read` (decision 0480): meetings and dissolved shares, about 600 bytes,
/// 405,973 with both (`--all-features`). Core went to 113,000 with the `slow_systems` rows of
/// `observe_stats` (decision 0355): seven fields, 112,824 with them (`--all-features`).
/// All went to 413,000 and all lean to 214,000 with `playtest_run` (decision 0641): 412,263
/// and 213,491 with it on main 1fc0b20, about 6.3 KB of schemas after cutting their field
/// notes (the goal file is explained in a skill page); it stays out of the core preset.
/// All went to 413,500 with the open fine tiles in `fluid_read` (decision 0481): 413,062.
/// All went to 418,000 and all lean to 217,000 with the optional weather module's two
/// operations (decision 0424): about 4,000 bytes after folding samples into `weather_read`,
/// 417,073 and 216,321 with them (`--all-features`).
/// Core went to 115,000, all to 421,000 and all lean to 218,500 with `project_upgrade` and
/// `engine_changes` (decision 0697; only the first is in core, as a `project_` operation):
/// about 3,100 bytes after cutting their field notes; 114,484 core (`-p engine-agent`),
/// 420,115 all and 217,617 all lean (`-p engine-agent -p engine-cli`, weather included).
/// All went to 427,500 and all lean to 223,500 with the five `crowd_*` operations
/// (decision 0492): about 7 KB and 5.5 KB (the row view of `crowd_info` is listed as a plain
/// object); 427,080 and 223,135 with them; they stay out of the core preset.
/// Then with desync reports (decision 0575): `desync_compare` and two `net_simulate` fields,
/// after cutting the report schema's notes (the skill page `desync.md` explains the fields)
/// and listing `net_simulate`'s reports without a schema: 430,955 and 224,250 on main 9f72500.
/// Then with the fourth starter template (decision 0679): its name and one line in the
/// `Template` choices of `game_interview`, `game_brief` and `game_make` (input and answer
/// schemas): 431,915 with it (all lean 224,833).
/// Then `physics_blast` (decision 0479): about 1,100 bytes.
/// All went to 438,000, all lean to 228,000, core to 119,500 and core lean to 66,000 with
/// `observe_profile` and the `trace` field of `scene_run` (decision 0634): 4,161 and 1,713
/// bytes for the operation (its output fields are explained in a skill instead); 437,450,
/// 227,644, 118,754 and 65,655 with all four packages on main 55e5db5 (`--all-features`).
/// Then the three `asset_*` operations (decision 0551), field notes cut to the bone: all to
/// 442,500 and all lean to 233,000 (about 4.7 KB); they stay out of the core preset.
/// All went to 445,500 with `replay_seek`, `report_capture` and the snapshot fields of
/// `replay_record` (decision 0578): about 3.3 KB after cutting field notes, 444,765 with them
/// (all lean 231,634 stays inside; `--all-features`).
const LISTING_LIMITS: &[(&str, usize)] = &[
    ("all", 445_500),
    ("all lean", 233_000),
    ("core", 119_500),
    ("core lean", 66_000),
];
/// Longest tool description, and biggest single tool (description and both schemas). The
/// biggest went to 10,750 with the fourth starter template (decision 0679): `game_brief`
/// lists the templates in its input and its answer, 10,631 bytes with it.
const DESCRIPTION_LIMIT: usize = 700;
const TOOL_LIMIT: usize = 10_750;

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

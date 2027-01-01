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
    ("observe_physics", r#"{"scene":"$scene","ticks":20}"#),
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

/// The listing a client reads is pinned per group in its own file (decision 0725), so
/// packages that add tools to different groups never edit the same line. Before it, one
/// number per preset stood here and every merge put every other open pull request into
/// conflict; its history (decisions 0657 to 0679) is in git and in decision 0725.
///
/// `tests/budgets/tools/<group>.txt` holds, for the tools whose name starts with `<group>_`,
/// one `<preset> <bytes>` line per preset they are listed in (`all`, `all_lean`, `core`,
/// `core_lean`), and `tests/budgets/resources/<name>.txt` one `resources <bytes>` line for
/// a skill and its pages in `resources/list`. A budget is the measured size rounded up to the
/// next 500, and a raise adds a `#` line saying what grew and why. `SPROUTYARD_BLESS=1` writes
/// the rounded sizes of the groups that are over or have no line yet (it never lowers one);
/// measure with `cargo test -p engine-agent -p engine-cli --all-features --test
/// output_budget` so a group of an optional module is not measured without it. A group the
/// build does not list (its feature is off) is skipped.
const BUDGETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/budgets");
const ROUND: usize = 500;
const PRESETS: [&str; 4] = ["all", "all_lean", "core", "core_lean"];

/// The default listing as a whole: every client that does not choose reads it on every
/// request. These stay one number on purpose, and raising one needs a decision record. Core
/// stood at 118,754 and core lean at 65,655 when the groups took over (decision 0725); core went
/// to 128,000 with `observe_physics` (decision 0478: 2,700 bytes with schemas, 1,000 lean).
const CORE_CEILING: usize = 128_000;
const CORE_LEAN_CEILING: usize = 70_000;
/// `resources/list` as a whole: 12,296 bytes of entries when the skills took over (decision 0725);
/// 16,000 until the rollback page took main past it at 16,133 (decision 0566); 17,000 until the
/// retargeting page took it to 17,080 (decision 0459); 18,000 until the sessions page took it to
/// 18,124 (decision 0817).
const RESOURCES_CEILING: usize = 19_000;

/// Longest tool description, and biggest single tool (description and both schemas). The
/// biggest went to 10,750 with the fourth starter template (decision 0679): `game_brief`
/// lists the templates in its input and its answer, 10,631 bytes with it. Then 10,900 with the
/// fifth (decision 0691): 10,849. Then 11,250 with the sixth (decision 0690): 11,171. Then 11,500 with the seventh (decision 0739): 11,449. Then 11,800 with the eighth (decision 0741): 11,785. Then 12,200 with the ninth (decision 0742): 12,099.
/// Then 12,500 with the tenth (decision 0744): 12,381. Then 12,800 with the eleventh (decision 0748): 12,729. Then 13,500 with the twelfth (decision 0747): 12,999.
const DESCRIPTION_LIMIT: usize = 700;
const TOOL_LIMIT: usize = 13_500;

/// One budget file: its `#` lines as written, then `<key> <bytes>` lines.
struct Budget {
    notes: Vec<String>,
    limits: Vec<(String, usize)>,
}

fn read_budget(path: &std::path::Path) -> Result<Option<Budget>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut budget = Budget {
        notes: Vec::new(),
        limits: Vec::new(),
    };
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('#') {
            budget.notes.push(line.to_string());
            continue;
        }
        let parsed = line
            .split_once(' ')
            .and_then(|(k, n)| Some((k.to_string(), n.trim().parse::<usize>().ok()?)));
        match parsed {
            Some(entry) => budget.limits.push(entry),
            None => return Err(format!("{}: `{line}` is not `<key> <bytes>`", path.display())),
        }
    }
    Ok(Some(budget))
}

fn write_budget(path: &std::path::Path, budget: &Budget) {
    let mut text = String::new();
    for note in &budget.notes {
        text.push_str(note);
        text.push('\n');
    }
    for (key, n) in &budget.limits {
        text.push_str(&format!("{key} {n}\n"));
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Checks measured bytes per `group -> key` against `budgets/<kind>/<group>.txt`, returns
/// what is over. `keys` are the keys a file may hold, in the order they are written.
fn check_budgets(
    kind: &str,
    keys: &[&str],
    header: &dyn Fn(&str) -> String,
    measured: &std::collections::BTreeMap<String, Vec<(&'static str, usize)>>,
) -> Vec<String> {
    let bless = std::env::var_os("SPROUTYARD_BLESS").is_some();
    let dir = std::path::Path::new(BUDGETS).join(kind);
    let mut over = Vec::new();
    for (group, sizes) in measured {
        let path = dir.join(format!("{group}.txt"));
        let file = format!("tests/budgets/{kind}/{group}.txt");
        let mut budget = match read_budget(&path) {
            Ok(Some(b)) => b,
            Ok(None) => Budget {
                notes: vec![header(group)],
                limits: Vec::new(),
            },
            Err(e) => {
                over.push(e);
                continue;
            }
        };
        if let Some((key, _)) = budget.limits.iter().find(|(k, _)| !keys.contains(&k.as_str())) {
            over.push(format!("{file}: unknown key `{key}` (keys: {})", keys.join(", ")));
        }
        let mut changed = false;
        for &(key, bytes) in sizes {
            let rounded = bytes.div_ceil(ROUND) * ROUND;
            match budget.limits.iter_mut().find(|(k, _)| k == key) {
                Some((_, limit)) if bytes <= *limit => {}
                Some((_, limit)) if bless => {
                    *limit = rounded;
                    changed = true;
                }
                None if bless => {
                    budget.limits.push((key.to_string(), rounded));
                    changed = true;
                }
                Some((_, limit)) => over.push(format!(
                    "{file}: `{key}` is {bytes} bytes, budget {limit}; set it to {rounded} with a \
                     `#` line saying what grew and why (or run with SPROUTYARD_BLESS=1)"
                )),
                None => over.push(format!(
                    "{file}: no `{key}` line for {bytes} bytes; add `{key} {rounded}` (or run \
                     with SPROUTYARD_BLESS=1)"
                )),
            }
        }
        if changed {
            budget
                .limits
                .sort_by_key(|(k, _)| keys.iter().position(|x| x == k).unwrap_or(keys.len()));
            write_budget(&path, &budget);
        }
    }
    over
}

/// Serialized bytes of one listed item.
fn bytes_of<T: serde::Serialize>(item: &T) -> usize {
    serde_json::to_string(item).map_or(0, |s| s.len())
}

#[test]
fn the_tool_listing_stays_inside_its_pinned_sizes() {
    use std::collections::BTreeMap;
    let mut measured: BTreeMap<String, Vec<(&'static str, usize)>> = BTreeMap::new();
    let mut totals = Vec::new();
    for (preset, tools, lean) in [
        ("all", vec!["all"], false),
        ("all_lean", vec!["all"], true),
        ("core", vec!["core"], false),
        ("core_lean", vec!["core"], true),
    ] {
        let list = listing(&tools, lean);
        let mut per_group: BTreeMap<&str, usize> = BTreeMap::new();
        for t in &list {
            let bytes = bytes_of(t);
            *per_group.entry(engine_agent::mcp::group_of(&t.name)).or_default() += bytes;
            assert!(
                bytes <= TOOL_LIMIT,
                "{preset}: tool {} is {bytes} bytes, limit {TOOL_LIMIT}",
                t.name
            );
            let len = t.description.as_deref().map_or(0, str::len);
            assert!(
                len <= DESCRIPTION_LIMIT,
                "{preset}: {} has a {len} byte description, limit {DESCRIPTION_LIMIT}",
                t.name
            );
        }
        for (group, bytes) in per_group {
            measured
                .entry(group.to_string())
                .or_default()
                .push((preset, bytes));
        }
        let total: usize = list.iter().map(bytes_of).sum();
        eprintln!("{preset} listing {total} bytes, {} tools", list.len());
        totals.push((preset, total));
    }
    let header = |g: &str| {
        format!(
            "# Listing bytes of the `{g}_*` tools per preset (decision 0725). A `#` line per raise says why."
        )
    };
    let over = check_budgets("tools", &PRESETS, &header, &measured);
    assert!(over.is_empty(), "over budget:\n{}", over.join("\n"));
    for (preset, ceiling) in [("core", CORE_CEILING), ("core_lean", CORE_LEAN_CEILING)] {
        let total = totals.iter().find(|(p, _)| *p == preset).map_or(0, |(_, n)| *n);
        assert!(
            total <= ceiling,
            "the {preset} listing is {total} bytes, ceiling {ceiling} (a raise needs a decision)"
        );
    }
}

/// `resources/list` per skill (its entry and its pages) and the scene schema's entry, against
/// `tests/budgets/resources/` (decision 0725).
#[test]
fn the_resource_listing_stays_inside_its_pinned_sizes() {
    use std::collections::BTreeMap;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let server = McpServer::new(Agent::new(root, true));
    let mut per_skill: BTreeMap<String, Vec<(&'static str, usize)>> = BTreeMap::new();
    let mut total = 0;
    for r in server.resources() {
        let bytes = bytes_of(&r);
        total += bytes;
        let skill = r.name.split('/').next().unwrap_or(&r.name).to_string();
        let row = per_skill.entry(skill).or_insert_with(|| vec![("resources", 0)]);
        row[0].1 += bytes;
    }
    eprintln!("resources {total} bytes");
    let header = |s: &str| {
        format!(
            "# resources/list bytes of `{s}` and its pages (decision 0725). A `#` line per raise says why."
        )
    };
    let over = check_budgets("resources", &["resources"], &header, &per_skill);
    assert!(over.is_empty(), "over budget:\n{}", over.join("\n"));
    assert!(
        total <= RESOURCES_CEILING,
        "resources/list entries are {total} bytes, ceiling {RESOURCES_CEILING} (a raise needs a decision)"
    );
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

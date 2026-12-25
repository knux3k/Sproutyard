//! Decision 0772: an operation cannot step over the limits its caller set. A read-only agent
//! writes nothing in the project, a client of the MCP server cannot name a program to start,
//! diagnostics inside an answer are capped, and a second bake does not empty the first one's
//! cells.

use engine_agent::Agent;
use engine_core::Errors;
use serde_json::{Value, json};

fn project(tag: &str, read_only: bool) -> (engine_host::TempDir, Agent) {
    let dir = engine_host::temp_dir(tag).unwrap();
    std::fs::write(
        dir.path().join("marionette.json"),
        r#"{ "format": "marionette.project", "version": 1, "name": "fixture" }"#,
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("scenes")).unwrap();
    let agent = Agent::new(dir.path(), read_only);
    (dir, agent)
}

fn code(r: Result<Value, Errors>) -> &'static str {
    r.unwrap_err().0[0].code
}

fn scene(entities: Value) -> String {
    json!({ "format": "marionette.scene", "version": 1, "entities": entities, "resources": {} }).to_string()
}

#[test]
fn a_read_only_agent_writes_nothing_in_the_project() {
    let (dir, mut agent) = project("safe-ro", true);
    let file = dir.path().join("scenes/a.scene.json");
    let text = scene(json!([]));
    std::fs::write(&file, &text).unwrap();
    let s = "scenes/a.scene.json";
    let absolute = file.to_string_lossy().into_owned();
    for (op, input) in [
        ("scene_run", json!({ "scene": s, "ticks": 1, "record": s })),
        ("scene_run", json!({ "scene": s, "ticks": 1, "record": absolute })),
        ("scene_run", json!({ "scene": s, "ticks": 1, "saves": "saves" })),
        (
            "scene_run",
            json!({ "scene": s, "ticks": 1, "record": "new/deep/a.json" }),
        ),
        (
            "scene_run",
            json!({ "scene": s, "ticks": 1, "record": ".sproutyard/spend.jsonl" }),
        ),
        (
            "stability_run",
            json!({ "ticks": 1, "progress_file": "new/p.json" }),
        ),
        ("mods_pack", json!({ "mod": "x", "out": "dist" })),
        ("audio_render", json!({ "scene": s, "ticks": 6, "wav": s })),
    ] {
        assert_eq!(code(agent.call(op, input)), "agent.read_only", "{op}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "{op}");
    }
    // A scenario's failure is its result, not the call's.
    let scenario =
        json!({ "scene": s, "ticks": 1, "saves": "saves", "assertions": [{ "count": { "equals": 0 } }] });
    let v = agent.call("test_run", json!({ "scenario": scenario })).unwrap();
    assert_eq!(v["results"][0]["errors"][0]["code"], "agent.read_only", "{v}");
    let names: Vec<_> = std::fs::read_dir(dir.path().join("scenes")).unwrap().collect();
    assert_eq!(names.len(), 1, "{names:?}");
    for made in ["new", "saves", "dist", ".sproutyard/spend.jsonl"] {
        assert!(!dir.path().join(made).exists(), "{made}");
    }
}

#[test]
fn a_page_of_diagnostics_keeps_every_row() {
    let (dir, mut agent) = project("safe-page", false);
    for i in 0..40 {
        std::fs::write(
            dir.path().join(format!("scenes/s{i:02}.ts")),
            format!("export function update(self: Entity): void {{ engine.gone{i}(); }}\n"),
        )
        .unwrap();
    }
    let files: Vec<String> = (0..40).map(|i| format!("scenes/s{i:02}.ts")).collect();
    let (mut seen, mut at) = (0, json!(0));
    let total = loop {
        let v = agent
            .call("script_check", json!({ "files": files, "offset": at }))
            .unwrap();
        let page = v["diagnostics"].as_array().unwrap();
        assert!(page.iter().all(|d| d["code"] != "agent.errors_truncated"), "{v}");
        seen += page.len();
        if v["next_offset"].is_null() {
            break v["total"].as_u64().unwrap() as usize;
        }
        at = v["next_offset"].clone();
    };
    assert!(total >= 40, "{total}");
    assert_eq!(seen, total);
}

#[test]
fn an_answer_recorded_in_the_input_is_accepted() {
    let (dir, mut agent) = project("safe-answer", false);
    std::fs::write(dir.path().join("scenes/a.scene.json"), scene(json!([]))).unwrap();
    let run = |event: Value| json!({ "scene": "scenes/a.scene.json", "ticks": 1, "events": [event] });
    let stray = agent.call("scene_run", run(json!({ "tick": 0, "actoin": "jump" })));
    assert!(stray.unwrap_err().to_string().contains("actoin"));
    agent
        .call("scene_run", run(json!({ "tick": 0, "answer": "{}" })))
        .unwrap();
}

#[test]
fn a_remote_client_cannot_name_a_program() {
    let (dir, mut agent) = project("safe-remote", false);
    std::fs::write(dir.path().join("t.task.json"), "{}").unwrap();
    agent.serve_remote();
    let input = json!({ "tasks": "t.task.json", "command": ["true"] });
    assert_eq!(code(agent.call("agent_bench", input.clone())), "agent.bad_input");
    let through = json!({ "name": "agent_bench", "input": input });
    let e = agent.call("ops_call", through).unwrap_err();
    assert!(e.0[0].message.contains("start a program"), "{e}");
}

#[test]
fn diagnostics_inside_an_answer_are_capped_and_counted() {
    let (dir, mut agent) = project("safe-cap", false);
    let bad: Vec<Value> = (1..=2000)
        .map(|i| json!({ "id": i, "components": { format!("Nope{i}"): {} } }))
        .collect();
    std::fs::write(dir.path().join("scenes/z.scene.json"), scene(json!(bad))).unwrap();
    for i in 0..60 {
        std::fs::write(
            dir.path().join(format!("scenes/a{i}.scene.json")),
            scene(json!([])),
        )
        .unwrap();
    }
    let v = agent.call("project_validate", json!({})).unwrap();
    assert!(v.to_string().len() < 4096, "{} bytes", v.to_string().len());
    assert_eq!(v["ok"], false);
    assert_eq!(v["total"], 61);
    assert_eq!(v["failed"], 1);
    assert_eq!(v["files"][0]["path"], "scenes/z.scene.json");
    let d = v["files"][0]["diagnostics"].as_array().unwrap();
    assert_eq!(d.last().unwrap()["code"], "agent.errors_truncated");
    assert!(d.last().unwrap()["message"].as_str().unwrap().contains("in all"));
}

#[test]
fn a_second_bake_does_not_empty_the_cells() {
    let (dir, mut agent) = project("safe-bake", false);
    let at = |id: u64, name: &str| json!({ "id": id, "name": name, "components": { "Position": { "x": 5.0, "y": 0.0, "z": 5.0 } } });
    let path = dir.path().join("scenes/w.scene.json");
    std::fs::write(&path, scene(json!([at(1, "house")]))).unwrap();
    let bake = json!({ "scene": "scenes/w.scene.json", "cell_m": 32.0 });
    agent.call("world_cells_bake", bake.clone()).unwrap();
    let cell = dir.path().join("scenes/cells/0_0.cell.json");
    assert!(std::fs::read_to_string(&cell).unwrap().contains("house"));

    let tree = json!({ "scene": "scenes/w.scene.json", "id": 9, "name": "tree",
        "components": at(9, "tree")["components"] });
    agent.call("entity_create", tree).unwrap();
    let e = agent.call("world_cells_bake", bake).unwrap_err();
    assert!(e.to_string().contains("would be replaced"), "{e}");
    assert!(std::fs::read_to_string(&cell).unwrap().contains("house"));
    assert!(std::fs::read_to_string(&path).unwrap().contains("tree"));
    // Another cell size writes other files and would move this one.
    let other = json!({ "scene": "scenes/w.scene.json", "cell_m": 2.0 });
    assert!(agent.call("world_cells_bake", other).is_err());
}

/// Decision 0885: a scenario that cannot fail is refused. Events are counted as they happen
/// (decision 0886), so the capped event log dropping early ones does not hide them.
#[test]
fn scenarios_that_cannot_fail_are_not_passed() {
    let (dir, mut agent) = project("safe-scenario", false);
    std::fs::create_dir_all(dir.path().join("scenes/scripts")).unwrap();
    std::fs::write(
        dir.path().join("scenes/scripts/chatty.ts"),
        "export function update(self: Entity): void {\n  for (let i = 0; i < 200; i++) engine.emit(\"chat\", { i });\n  if (engine.tick == 1) engine.emit(\"rare\", {});\n}\n",
    )
    .unwrap();
    let talker =
        json!([{ "id": 1, "name": "talker", "components": { "Script": { "path": "scripts/chatty.ts" } } }]);
    std::fs::write(dir.path().join("scenes/a.scene.json"), scene(talker)).unwrap();
    let s = "scenes/a.scene.json";
    let first_error = |agent: &mut Agent, scenario: Value| -> String {
        let v = agent.call("test_run", json!({ "scenario": scenario })).unwrap();
        assert_eq!(v["failed"], 1, "{v}");
        v["results"][0]["errors"][0]["code"]
            .as_str()
            .unwrap_or("")
            .to_string()
    };
    let none = json!({ "scene": s, "ticks": 1, "assertions": [] });
    assert_eq!(first_error(&mut agent, none), "agent.bad_input");
    let typo =
        json!({ "scene": s, "ticks": 1, "assertions": [{ "count": { "with": ["Trnsform"], "equals": 0 } }] });
    assert_eq!(first_error(&mut agent, typo), "agent.not_found");
    // 200 events a tick for 100 ticks: the log has dropped the early ones, `rare` among them.
    let never =
        json!({ "scene": s, "ticks": 100, "assertions": [{ "event": { "kind": "rare", "at_most": 0 } }] });
    let v = agent.call("test_run", json!({ "scenario": never })).unwrap();
    assert_eq!(v["failed"], 1, "{v}");
    let message = v["results"][0]["assertions"][0]["message"].as_str().unwrap();
    assert!(message.starts_with("1 matching `rare` events"), "{message}");
    let once = json!({ "scene": s, "ticks": 100,
        "assertions": [{ "event": { "kind": "rare", "at_least": 1, "at_most": 1 } }] });
    let v = agent.call("test_run", json!({ "scenario": once })).unwrap();
    assert_eq!(v["failed"], 0, "{v}");
}

/// Two processes claiming at once in one checkout: never both get the work, whether they
/// name the same topic or overlapping areas.
#[test]
fn two_claims_at_once_do_not_both_succeed() {
    for round in 0..30 {
        let (dir, _) = project(&format!("claims-{round}"), false);
        for topics in [("same", "same"), ("one", "two")] {
            let _ = std::fs::remove_dir_all(dir.path().join("docs/ai/claims"));
            let gate = std::sync::Arc::new(std::sync::Barrier::new(2));
            let run = |topic: &'static str| {
                let (root, gate) = (dir.path().to_path_buf(), std::sync::Arc::clone(&gate));
                std::thread::spawn(move || {
                    let mut agent = Agent::new(&root, false);
                    gate.wait();
                    agent
                        .call(
                            "handoff_claim",
                            json!({ "topic": topic, "date": "2026-12-24", "summary": "work",
                                    "areas": ["scenes"] }),
                        )
                        .is_ok()
                })
            };
            let (a, b) = (run(topics.0), run(topics.1));
            let (a, b) = (a.join().unwrap(), b.join().unwrap());
            assert!(!(a && b), "round {round}, {topics:?}: both claims succeeded");
        }
    }
}

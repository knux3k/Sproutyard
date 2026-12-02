//! Proofs for the agent benchmark (package AI-1, decisions 0655 and 0656), with no model:
//!
//! 1. The scripted stand-in solves every task in `bench/`, and doing nothing fails every task.
//! 2. Wrong work fails where it should: editing a protected test, half a change, too many
//!    calls, too much time.
//! 3. A real agent command is started through `marionette_host::spawn` in the task's folder,
//!    and the calls it makes through `marionette op` are counted from the call log.
//! 4. A task whose held-back seed appears in its starting project's tests is refused.

use marionette_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bench(input: Value) -> Value {
    let mut agent = Agent::new(repo(), false);
    agent.call("agent_bench", input).unwrap()
}

fn task(v: &Value, id: &str) -> Value {
    v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == json!(id))
        .unwrap_or_else(|| panic!("no task {id} in {v}"))
        .clone()
}

/// A copy of one task folder in a temporary folder, with `edit` applied to its task file.
fn task_copy(id: &str, edit: impl Fn(&mut Value)) -> (marionette_host::TempDir, PathBuf) {
    let tmp = marionette_host::temp_dir(&format!("bench-test-{id}")).unwrap();
    let dir = tmp.path().join(id);
    copy(&repo().join("bench").join(id), &dir);
    let file = dir.join(format!("{id}.task.json"));
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    edit(&mut v);
    std::fs::write(&file, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    (tmp, file)
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        let target = to.join(p.file_name().unwrap());
        if p.is_dir() {
            copy(&p, &target);
        } else {
            std::fs::copy(&p, &target).unwrap();
        }
    }
}

#[test]
fn the_stand_in_solves_every_task_and_nothing_fails_every_task() {
    let solved = bench(json!({ "standin": "standin/solve.standin.json" }));
    let total = solved["total"].as_u64().unwrap();
    assert!(total >= 8, "eight first tasks: {solved}");
    assert_eq!(solved["passed"], json!(total), "{solved}");
    for t in solved["tasks"].as_array().unwrap() {
        assert!(t["calls"].as_u64().unwrap() > 0, "calls are counted: {t}");
        assert!(t["bytes"].as_u64().unwrap() > 0, "bytes are counted: {t}");
        assert!(t["files_changed"].as_u64().unwrap() > 0, "{t}");
    }
    let idle = bench(json!({}));
    assert_eq!(idle["agent"], json!("none"));
    assert_eq!(
        idle["passed"],
        json!(0),
        "every check bites on the starting project: {idle}"
    );
    for t in idle["tasks"].as_array().unwrap() {
        assert_eq!(t["calls"], json!(0));
        assert!(!t["failed"].as_array().unwrap().is_empty(), "{t}");
    }
}

#[test]
fn wrong_work_fails() {
    // Changing the test instead of the code.
    let v = bench(json!({ "standin": "standin/edit-test.standin.json", "only": ["spawn-bug"] }));
    let t = task(&v, "spawn-bug");
    assert_eq!(t["passed"], json!(false));
    assert!(t["failed"].to_string().contains("protected:tests"), "{t}");

    // Half the request: five lives, ghosts as before.
    let v = bench(json!({ "standin": "standin/lives-only.standin.json", "only": ["lantern-lives"] }));
    let t = task(&v, "lantern-lives");
    assert_eq!(t["passed"], json!(false));
    assert!(t["failed"].to_string().contains("release.test.json"), "{t}");

    // The right fix with too many calls.
    let (_tmp, file) = task_copy("spawn-bug", |v| v["limits"]["calls"] = json!(1));
    let v = bench(json!({ "tasks": file.to_string_lossy(), "standin": "standin/solve.standin.json" }));
    let t = task(&v, "spawn-bug");
    assert_eq!(t["passed"], json!(false));
    assert!(t["failed"][0].as_str().unwrap().starts_with("limit:calls"), "{t}");
}

#[test]
fn a_command_runs_in_the_task_folder_and_its_calls_are_counted() {
    let marionette = env!("CARGO_BIN_EXE_marionette");
    let report = marionette_host::temp_dir("bench-report").unwrap();
    let report_file = report.path().join("report.json");
    let v = bench(json!({
        "only": ["invisible"],
        "command": ["{marionette}", "op", "project_validate", "{}"],
        "marionette": marionette,
        "report": report_file.to_string_lossy(),
    }));
    let t = task(&v, "invisible");
    assert_eq!(v["agent"], json!("command"));
    assert_eq!(t["calls"], json!(1), "one `marionette op` call recorded: {t}");
    assert_eq!(t["errors"], json!(0));
    assert_eq!(t["passed"], json!(false), "validating changes nothing");
    let full: Value = serde_json::from_str(&std::fs::read_to_string(&report_file).unwrap()).unwrap();
    let r = &full["tasks"][0];
    assert_eq!(r["exit_code"], json!(0), "{r}");
    assert!(
        r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["label"] == json!("op:observe_describe#1") && c["passed"] == json!(false)),
        "{r}"
    );
}

#[cfg(unix)]
#[test]
fn an_agent_over_its_time_is_stopped_and_fails() {
    let (_tmp, file) = task_copy("invisible", |v| v["limits"]["seconds"] = json!(1));
    let began = std::time::Instant::now();
    let v = bench(json!({ "tasks": file.to_string_lossy(), "command": ["sleep", "30"] }));
    assert!(began.elapsed().as_secs() < 20, "the agent was stopped");
    let t = task(&v, "invisible");
    assert_eq!(t["passed"], json!(false));
    assert!(
        t["failed"][0].as_str().unwrap().starts_with("limit:seconds"),
        "{t}"
    );
}

#[test]
fn a_held_back_seed_in_the_starting_tests_is_refused() {
    let (_tmp, file) = task_copy("chase", |v| v["held_back_seeds"] = json!([1, 7]));
    let mut agent = Agent::new(repo(), false);
    let err = agent
        .call("agent_bench", json!({ "tasks": file.to_string_lossy() }))
        .unwrap_err();
    let text = serde_json::to_string(&err).unwrap();
    assert!(
        text.contains("bench.bad_task") && text.contains("held-back seed 1"),
        "{text}"
    );
}

//! Stability suite (decision 0031, docs/ai/STABILITY.md): the fast suite passes for every game
//! mode, the harness catches each kind of failure it promises to catch, crash reports replay,
//! and every scene in the repository has a stability mode.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sproutyard(args: &[&str]) -> (bool, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(root())
        .arg("--json")
        .args(args)
        .output()
        .expect("run sproutyard");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "not JSON ({e}): {stdout}\nstderr: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (out.status.success(), value)
}

fn out_dir(tag: &str) -> String {
    let dir = std::env::temp_dir().join(format!("sproutyard-stability-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.to_string_lossy().replace('\\', "/")
}

fn require_gpu() -> bool {
    std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() == Ok("1")
}

fn suite() -> Value {
    let text = std::fs::read_to_string(root().join("stability/suite.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn failures(result: &Value) -> Vec<String> {
    result["failures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn fast_suite_passes_for_every_mode() {
    let out = out_dir("fast");
    // Decision 0746: CI cuts this test across its test runners. With
    // SPROUTYARD_STABILITY_SHARD=k/n it runs share k of n (the same cut as the soak's
    // `--shard`), and the n runners together run every mode once. Unset, it runs them all.
    let shard = std::env::var("SPROUTYARD_STABILITY_SHARD")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let mut args = vec!["stability", "--out", out.as_str()];
    let modes: Vec<String> = match shard.as_deref() {
        None => suite()["modes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["name"].as_str().unwrap().to_string())
            .collect(),
        Some(s) => {
            args.extend(["--shard", s]);
            // A zero time limit starts nothing and lists the share's runs as skipped.
            let input = json!({ "length": "fast", "shard": s, "time_limit_s": 0.0 });
            let (_, v) = sproutyard(&["op", "stability_run", &input.to_string()]);
            v["result"]["skipped"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["mode"].as_str().unwrap().to_string())
                .collect()
        }
    };
    let (ok, v) = sproutyard(&args);
    let ran: Vec<String> = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["mode"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ran, modes, "every mode of the share runs once in the fast suite");
    for r in v["results"].as_array().unwrap() {
        assert!(
            r["passed"] == true,
            "mode {} failed: {}",
            r["mode"],
            serde_json::to_string_pretty(&r["failures"]).unwrap()
        );
        if r["skipped"].is_string() {
            assert!(
                !require_gpu(),
                "{} skipped with SPROUTYARD_REQUIRE_GPU=1",
                r["mode"]
            );
            continue;
        }
        assert_eq!(r["ticks_done"], r["ticks"], "{}", r["mode"]);
        assert_eq!(r["state_hash"].as_str().unwrap().len(), 64, "{}", r["mode"]);
    }
    assert!(ok && v["passed"] == true);
    assert!(Path::new(&out).join("report.json").is_file());
}

#[test]
fn drift_mode_reaches_the_pinned_drift_hash() {
    // The stability runner steps the same simulation as `sproutyard run`: the core-headless
    // mode at 1,000 ticks and seed 1 must land on the drift hash in CLAUDE.md.
    let (_, v) = sproutyard(&[
        "op",
        "stability_run",
        r#"{"modes":["core-headless"],"ticks":1000,"seed":1}"#,
    ]);
    assert_eq!(
        v["result"]["results"][0]["state_hash"],
        "7441258fdf64141911d44e0608c48498897564168684fdd86cd244e149926558"
    );
}

#[test]
fn injected_panic_is_reported_with_tick_and_backtrace() {
    let input = json!({ "modes": ["physics-3d"], "ticks": 60, "inject": { "panic_at": 20 } }).to_string();
    let (_, v) = sproutyard(&["op", "stability_run", &input]);
    let r = &v["result"]["results"][0];
    assert_eq!(v["result"]["passed"], false);
    assert_eq!(failures(r), ["panic"]);
    let f = &r["failures"][0];
    assert_eq!(f["tick"], 20);
    assert!(
        f["message"]
            .as_str()
            .unwrap()
            .contains("injected panic at tick 20")
    );
    assert!(
        f["backtrace"].as_str().unwrap().contains("stability"),
        "{}",
        f["backtrace"]
    );
    assert!(
        r["reproduce"]
            .as_str()
            .unwrap()
            .contains("--mode physics-3d --seed 1 --ticks 60")
    );
}

#[test]
fn injected_hang_is_detected() {
    let input = json!({ "modes": ["core-headless"], "ticks": 100, "hang_s": 1.0,
                        "inject": { "hang_at": 40 } })
    .to_string();
    let (_, v) = sproutyard(&["op", "stability_run", &input]);
    let r = &v["result"]["results"][0];
    assert_eq!(failures(r), ["hang"]);
    assert_eq!(r["failures"][0]["tick"], 40);
}

#[test]
fn nondeterminism_is_caught_and_the_crash_report_replays() {
    let out = out_dir("nondet");
    // The injected fault only touches the replay run, so the first run's hash must be what
    // `sproutyard run` gives with the crash report's input file.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sproutyard"));
    let status = cmd
        .current_dir(root())
        .args(["--json", "op", "stability_run"])
        .arg(
            json!({ "modes": ["physics-3d"], "ticks": 120, "seed": 7,
                     "inject": { "nondeterminism": true } })
            .to_string(),
        )
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&status.stdout).unwrap();
    let r = &v["result"]["results"][0];
    assert_eq!(failures(r), ["nondeterminism"]);
    let events = r["input_events"]
        .as_array()
        .expect("failed runs carry their input");
    assert!(!events.is_empty(), "physics-3d gets random input");
    std::fs::create_dir_all(&out).unwrap();
    let file = Path::new(&out).join("replay.inputs.json");
    std::fs::write(
        &file,
        json!({ "format": "marionette.input-events", "version": 1, "events": events }).to_string(),
    )
    .unwrap();
    let (ok, run) = sproutyard(&[
        "run",
        "examples/playground3d.scene.json",
        "--headless",
        "--ticks",
        "120",
        "--seed",
        "7",
        "--input",
        file.to_str().unwrap(),
    ]);
    assert!(ok, "{run}");
    assert_eq!(
        run["state_hash"], r["state_hash"],
        "the crash report reproduces the run"
    );
}

#[test]
fn budget_miss_is_caught() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sproutyard"));
    let o = cmd
        .current_dir(root())
        .args(["--json", "op", "stability_run"])
        .arg(
            json!({ "modes": ["core-headless"], "ticks": 30, "enforce_timing": true,
                     "budget_scale": 1.0, "inject": { "slow_ms": 5.0 } })
            .to_string(),
        )
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let r = &v["result"]["results"][0];
    assert_eq!(failures(r), ["budget"]);
    assert!(
        r["failures"][0]["message"]
            .as_str()
            .unwrap()
            .contains("over the budget")
    );
}

#[test]
fn the_cli_writes_crash_reports_and_exits_1() {
    // A project of its own whose only mode cannot meet its budget.
    let project = PathBuf::from(out_dir("project"));
    std::fs::create_dir_all(project.join("stability")).unwrap();
    std::fs::copy(
        root().join("examples/drift.scene.json"),
        project.join("drift.scene.json"),
    )
    .unwrap();
    let suite = json!({ "format": "marionette.stability-suite", "version": 1, "seed": 3, "modes": [
        { "name": "tight", "kind": "sim", "scene": "drift.scene.json", "random_input": true,
          "fast_ticks": 20, "long_ticks": 20, "tick_budget_ms": 0.000001 } ] });
    std::fs::write(project.join("stability/suite.json"), suite.to_string()).unwrap();
    let out = project.join("reports");
    let o = Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(&project)
        .args(["--json", "stability", "--enforce-timing", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["passed"], false);
    let crash: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("tight-seed3.crash.json")).unwrap()).unwrap();
    assert_eq!(crash["format"], "marionette.stability-report");
    assert_eq!(crash["mode"], "tight");
    assert_eq!(crash["seed"], 3);
    assert_eq!(crash["failures"][0]["kind"], "budget");
    assert!(
        crash["reproduce"]
            .as_str()
            .unwrap()
            .contains("--mode tight --seed 3 --ticks 20")
    );
    assert!(out.join("tight-seed3.inputs.json").is_file());
    let report: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("report.json")).unwrap()).unwrap();
    assert!(
        report["results"][0].get("input_events").is_none(),
        "the summary leaves inputs out"
    );
}

/// A project of its own with the drift scene and these modes in its suite.
fn project_with(tag: &str, modes: Value) -> PathBuf {
    let project = PathBuf::from(out_dir(tag));
    std::fs::create_dir_all(project.join("stability")).unwrap();
    std::fs::copy(
        root().join("examples/drift.scene.json"),
        project.join("drift.scene.json"),
    )
    .unwrap();
    let suite = json!({ "format": "marionette.stability-suite", "version": 1, "seed": 3,
                        "modes": modes });
    std::fs::write(project.join("stability/suite.json"), suite.to_string()).unwrap();
    project
}

fn op_in(project: &Path, input: Value) -> (bool, Value) {
    let o = Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(project)
        .args(["--json", "op", "stability_run"])
        .arg(input.to_string())
        .output()
        .unwrap();
    (o.status.success(), serde_json::from_slice(&o.stdout).unwrap())
}

#[test]
fn timing_runs_play_the_measured_run_again_and_one_run_is_as_before() {
    // Decision 0900. A budget no run can miss: nothing here depends on how fast it runs.
    let mode = |name: &str, runs: Option<u32>| {
        let mut m = json!({ "name": name, "kind": "sim", "scene": "drift.scene.json",
                            "random_input": true, "fast_ticks": 40, "long_ticks": 40,
                            "tick_budget_ms": 100000.0 });
        if let Some(n) = runs {
            m["timing_runs"] = json!(n);
        }
        m
    };
    let project = project_with(
        "timing-runs",
        json!([mode("plain", None), mode("one", Some(1)), mode("three", Some(3))]),
    );
    let (ok, v) = op_in(&project, json!({ "enforce_timing": true }));
    assert!(ok, "{v}");
    let results = v["result"]["results"].as_array().unwrap();
    let [plain, one, three] = [&results[0], &results[1], &results[2]];
    for r in [plain, one, three] {
        assert_eq!(r["passed"], true, "{r}");
        assert_eq!(r["state_hash"], plain["state_hash"]);
        assert_eq!(r["tick"]["count"], plain["tick"]["count"]);
    }
    // One timing run reports exactly the fields it did before.
    let keys = |r: &Value| r.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(one), keys(plain));
    assert!(plain.get("timing_runs").is_none());
    let runs = three["timing_runs"].as_array().unwrap();
    assert_eq!(runs.len(), 3, "{three}");
    assert!(
        runs.iter()
            .all(|r| r["tick_p99_ms"].is_number() && r["tick_max_ms"].is_number())
    );
    // Without timing checks the further runs would measure nothing, so they are not played.
    let (ok, v) = op_in(&project, json!({ "modes": ["three"], "enforce_timing": false }));
    assert!(ok, "{v}");
    assert!(v["result"]["results"][0].get("timing_runs").is_none());
}

#[test]
fn timing_runs_out_of_range_are_refused() {
    for n in [0, 10] {
        let project = project_with(
            &format!("timing-runs-{n}"),
            json!([{ "name": "bad", "kind": "sim", "scene": "drift.scene.json",
                     "fast_ticks": 10, "long_ticks": 10, "timing_runs": n }]),
        );
        let (ok, v) = op_in(&project, json!({}));
        assert!(!ok);
        assert_eq!(v["diagnostics"][0]["code"], "stability.suite");
        let message = v["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains("timing_runs must be 1 to 9"), "{message}");
    }
}

#[test]
fn memory_growth_is_caught() {
    let input = json!({ "modes": ["core-headless"], "ticks": 100,
                        "inject": { "leak_kib": 1024 } })
    .to_string();
    let (_, v) = sproutyard(&["op", "stability_run", &input]);
    let r = &v["result"]["results"][0];
    if r["memory"].is_null() {
        // No memory probe on this platform (resident size is read on Linux).
        return;
    }
    assert_eq!(failures(r), ["memory"], "{r}");
}

#[test]
fn every_scene_has_a_stability_mode() {
    // Rule (docs/ai/STABILITY.md): a new game mode, example or proof scene registers a mode in
    // stability/suite.json, or an `exempt` entry with the reason.
    let suite = suite();
    let modes = suite["modes"].as_array().unwrap();
    let covered: Vec<&str> = modes.iter().map(|m| m["scene"].as_str().unwrap()).collect();
    let exempt = suite["exempt"].as_object().unwrap();
    let dirs: Vec<String> = std::fs::read_dir(root())
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !matches!(n.as_str(), "crates" | "spikes" | "target" | "docs") && !n.starts_with('.'))
        .collect();
    let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    let scenes = engine_agent::stability::scene_files(&root(), &dirs);
    assert!(scenes.contains(&"examples/drift.scene.json".to_string()));
    let missing: Vec<&String> = scenes
        .iter()
        .filter(|s| !covered.contains(&s.as_str()) && !exempt.contains_key(s.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "scenes without a stability mode (add one to stability/suite.json, see docs/ai/STABILITY.md): {missing:?}"
    );
    for m in modes {
        let scene = m["scene"].as_str().unwrap();
        let generated = m.get("setup").is_some_and(|s| !s.as_array().unwrap().is_empty());
        assert!(
            generated || root().join(scene).is_file(),
            "mode {} names a missing scene {scene}",
            m["name"]
        );
    }
    for (scene, reason) in exempt {
        assert!(
            root().join(scene).is_file(),
            "exempt scene {scene} does not exist"
        );
        assert!(
            reason.as_str().is_some_and(|r| r.len() > 10),
            "exempt {scene} needs a reason"
        );
    }
    for kind in ["sim", "render", "agent"] {
        assert!(
            modes.iter().any(|m| m["kind"] == kind),
            "no `{kind}` mode in the suite"
        );
    }
}

#[test]
fn bad_suites_and_modes_are_refused_as_data() {
    let (ok, v) = sproutyard(&["op", "stability_run", r#"{"modes":["nope"]}"#]);
    assert!(!ok);
    assert_eq!(v["diagnostics"][0]["code"], "stability.unknown_mode");
    let (ok, v) = sproutyard(&["op", "stability_run", r#"{"suite":"examples/drift.scene.json"}"#]);
    assert!(!ok);
    assert_eq!(v["diagnostics"][0]["code"], "stability.suite");
}

// ---- Shards, time limit, rotation and the join (decision 0630) ----

fn names(v: &Value) -> Vec<String> {
    v["result"]["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["mode"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn shards_cover_every_mode_once_and_rotation_moves_the_start() {
    let all: Vec<String> = suite()["modes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap().to_string())
        .collect();
    let mut seen = Vec::new();
    for k in 1..=4 {
        let input = json!({ "ticks": 1, "shard": format!("{k}/4"), "modes": ["core-headless", "physics-3d", "physics-2d", "scripted", "animation"] });
        let (_, v) = sproutyard(&["op", "stability_run", &input.to_string()]);
        seen.extend(names(&v));
    }
    seen.sort();
    let mut want: Vec<String> = [
        "core-headless",
        "physics-3d",
        "physics-2d",
        "scripted",
        "animation",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    want.sort();
    assert_eq!(seen, want, "four shards run each chosen mode exactly once");
    assert!(all.len() > 5);
    // Rotation starts the shard's list further on, wrapping.
    let input = json!({ "ticks": 1, "shard": "1/1", "rotate": 1, "modes": ["core-headless", "physics-3d", "physics-2d"] });
    let (_, v) = sproutyard(&["op", "stability_run", &input.to_string()]);
    assert_eq!(names(&v), ["physics-3d", "physics-2d", "core-headless"]);
    let (ok, v) = sproutyard(&["op", "stability_run", r#"{"shard":"7/6"}"#]);
    assert!(!ok);
    assert_eq!(v["diagnostics"][0]["code"], "stability.shard");
}

#[test]
fn a_time_limit_lists_what_was_not_started() {
    let out = out_dir("limit");
    std::fs::create_dir_all(&out).unwrap();
    let progress = format!("{out}/report.json");
    let input = json!({ "modes": ["core-headless", "physics-3d"], "ticks": 20, "seeds": 2,
                        "time_limit_s": 0.0, "progress_file": progress });
    let (_, v) = sproutyard(&["op", "stability_run", &input.to_string()]);
    let r = &v["result"];
    assert_eq!(r["complete"], false);
    assert_eq!(r["finished"], true);
    assert_eq!(r["results"].as_array().unwrap().len(), 0);
    assert_eq!(r["skipped"].as_array().unwrap().len(), 4, "2 modes x 2 seeds");
    assert!(
        r["skipped"][0]["reproduce"]
            .as_str()
            .unwrap()
            .contains("--mode core-headless")
    );
}

#[test]
fn the_report_is_on_disk_after_every_run() {
    let out = out_dir("progress");
    std::fs::create_dir_all(&out).unwrap();
    let progress = format!("{out}/report.json");
    let input = json!({ "modes": ["core-headless", "physics-3d"], "ticks": 20,
                        "progress_file": progress });
    let (_, v) = sproutyard(&["op", "stability_run", &input.to_string()]);
    assert_eq!(v["result"]["results"].as_array().unwrap().len(), 2);
    // The last write is the finished report.
    let disk: Value = serde_json::from_str(&std::fs::read_to_string(&progress).unwrap()).unwrap();
    assert_eq!(disk["finished"], true);
    assert_eq!(disk["results"].as_array().unwrap().len(), 2);
    assert_eq!(disk["complete"], true);
}

#[test]
fn the_join_is_green_for_good_shards_and_red_with_issue_text_for_a_planted_fault() {
    let dir = out_dir("join");
    let good = format!("{dir}/stability-long-test-1");
    let bad = format!("{dir}/stability-long-test-2");
    let (ok, _) = sproutyard(&[
        "stability",
        "--mode",
        "core-headless",
        "--ticks",
        "30",
        "--shard",
        "1/1",
        "--out",
        &good,
    ]);
    assert!(ok);
    // A planted fault through `inject`: the shard fails and its report holds the command.
    let (ok, _) = sproutyard(&[
        "stability",
        "--mode",
        "core-headless",
        "--ticks",
        "30",
        "--inject",
        r#"{"panic_at":5}"#,
        "--out",
        &bad,
    ]);
    assert!(!ok, "a planted panic fails the run");
    let (summary, issue) = (format!("{dir}/summary.md"), format!("{dir}/issue.md"));
    let (ok, v) = sproutyard(&[
        "stability-join",
        "--in",
        &good,
        "--summary",
        &summary,
        "--issue",
        &issue,
    ]);
    assert!(ok, "{v}");
    assert!(!Path::new(&issue).exists(), "green nights make no issue text");
    let (ok, v) = sproutyard(&[
        "stability-join",
        "--in",
        &dir,
        "--expect",
        "2",
        "--summary",
        &summary,
        "--issue",
        &issue,
    ]);
    assert!(!ok, "{v}");
    assert_eq!(v["red"], true);
    let text = std::fs::read_to_string(&issue).unwrap();
    assert!(text.contains("core-headless"), "{text}");
    assert!(
        text.contains("stability --mode core-headless --seed"),
        "reproduce command: {text}"
    );
    // A shard that never uploaded is red too.
    let (ok, _) = sproutyard(&[
        "stability-join",
        "--in",
        &good,
        "--expect",
        "2",
        "--issue",
        &issue,
    ]);
    assert!(!ok);
    // A job cut off mid-run leaves finished:false, which is red.
    let cut = format!("{dir}/stability-long-test-3");
    std::fs::create_dir_all(&cut).unwrap();
    std::fs::write(
        format!("{cut}/report.json"),
        r#"{"finished":false,"results":[],"skipped":[]}"#,
    )
    .unwrap();
    let (ok, _) = sproutyard(&["stability-join", "--in", &cut, "--issue", &issue]);
    assert!(!ok);
    assert!(
        std::fs::read_to_string(&issue)
            .unwrap()
            .contains("did not finish")
    );
}

#[test]
fn the_workflow_shard_count_matches_its_matrix() {
    let text = std::fs::read_to_string(root().join(".github/workflows/stability-soak.yml")).unwrap();
    let shards: usize = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("SHARDS: "))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let matrix = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("shard: ["))
        .unwrap();
    assert_eq!(matrix.trim_end_matches(']').split(',').count(), shards);
    assert!(
        text.contains(&format!("{{{{ matrix.shard }}}}/{shards}")),
        "job name carries the shard count"
    );
}

#[test]
fn six_shards_cover_the_whole_suite_with_the_heavy_modes_apart() {
    // A zero time limit starts nothing and lists every selected run as skipped: a cheap way
    // to see what each shard would run.
    let mut count = 0;
    let mut loads = Vec::new();
    let suite = suite();
    let cost = |name: &str| -> u64 {
        let m = suite["modes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .unwrap();
        let weight = match m["kind"].as_str().unwrap() {
            "render" => 30,
            "agent" => 5,
            _ => 1,
        };
        m["long_ticks"].as_u64().unwrap() * weight
    };
    for k in 1..=6 {
        let input = json!({ "length": "long", "seeds": 1, "shard": format!("{k}/6"), "time_limit_s": 0.0 });
        let (_, v) = sproutyard(&["op", "stability_run", &input.to_string()]);
        let skipped = v["result"]["skipped"].as_array().unwrap();
        count += skipped.len();
        loads.push(
            skipped
                .iter()
                .map(|s| cost(s["mode"].as_str().unwrap()))
                .sum::<u64>(),
        );
    }
    assert_eq!(
        count,
        suite["modes"].as_array().unwrap().len(),
        "every mode in exactly one shard"
    );
    let (max, min) = (loads.iter().max().unwrap(), loads.iter().min().unwrap());
    let biggest = suite["modes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| cost(m["name"].as_str().unwrap()))
        .max()
        .unwrap();
    assert!(
        max - min <= biggest,
        "shard loads {loads:?} differ by more than the biggest mode"
    );
}

#[test]
fn a_run_still_going_at_the_hard_stop_is_cut_and_listed_not_failed() {
    // 100,000 ticks at 5 ms would take over eight minutes; the stop comes after one second.
    let input = json!({ "modes": ["core-headless"], "ticks": 100000, "time_limit_s": 1.0,
                        "cut_grace_s": 0.0, "inject": { "slow_ms": 5.0 } });
    let (_, v) = sproutyard(&["op", "stability_run", &input.to_string()]);
    let r = &v["result"];
    assert_eq!(
        r["results"].as_array().unwrap().len(),
        0,
        "a cut run is not judged"
    );
    assert_eq!(r["complete"], false);
    let note = r["skipped"][0]["note"].as_str().unwrap();
    assert!(note.starts_with("cut by the time limit at tick"), "{note}");
}

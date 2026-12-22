//! `sproutyard device-check` (PLT-4, decision 0594): one command on a real device that checks a
//! package folder and writes one report file a person can send back. The packaged binary is
//! the full CLI, so `./<game> device-check` on a handheld PC or a headset computer runs it.
//!
//! Checks, in order: the files the manifest lists are all there with their sizes; the entry
//! scene run headless twice gives one state hash (determinism on this machine); a scenario
//! test of the entry scene agrees with that hash; a short seeded stability run (a headless
//! mode and a render mode; the render mode is skipped, not failed, when no GPU answers).
//! The report holds no host name, user name or path outside the package.

use engine_agent::Agent;
use engine_core::{Diagnostic, Errors};
use serde_json::{Value, json};
use std::path::Path;

/// Report format tag (stable).
pub(crate) const FORMAT: &str = "sproutyard.device-report";
/// Default report file name, written in the current folder.
pub(crate) const REPORT: &str = "device-report.json";

/// What the caller chose.
pub(crate) struct Options<'a> {
    /// The package folder (a game folder works too; the file check then has nothing to read).
    pub dir: &'a Path,
    /// Ticks of the determinism and scenario runs.
    pub ticks: u64,
    /// Report file.
    pub out: &'a Path,
}

fn fail(message: String) -> Errors {
    Errors::from(Diagnostic::error(engine_core::error::codes::IO_WRITE, message))
}

fn check(name: &str, passed: bool, detail: Value) -> Value {
    json!({ "name": name, "passed": passed, "detail": detail })
}

/// Folder of the running executable when it holds a package manifest.
pub(crate) fn exe_package_dir() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join(crate::packaged::MANIFEST)
        .is_file()
        .then(|| dir.to_path_buf())
}

/// Missing or wrong-sized files of the manifest's list, at most five named (bounded output).
fn files_check(dir: &Path, manifest: &Value) -> Value {
    let list = manifest["files"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut bad = Vec::new();
    for f in list {
        let (Some(path), Some(bytes)) = (f["path"].as_str(), f["bytes"].as_u64()) else {
            continue;
        };
        match std::fs::metadata(dir.join(path)) {
            Ok(m) if m.len() == bytes => {}
            Ok(_) => bad.push(format!("{path}: size differs")),
            Err(_) => bad.push(format!("{path}: missing")),
        }
    }
    let count = bad.len();
    bad.truncate(5);
    check(
        "files",
        count == 0,
        json!({ "listed": list.len(), "problems": count, "first": bad }),
    )
}

/// The one `state_hash` of a headless run, or the error text.
fn run_hash(agent: &mut Agent, scene: &str, ticks: u64) -> Result<String, String> {
    agent
        .call("scene_run", json!({ "scene": scene, "seed": 1, "ticks": ticks }))
        .map_err(|e| e.to_string())
        .and_then(|v| {
            v["state_hash"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "no state_hash in the result".to_string())
        })
}

fn run_checks(agent: &mut Agent, scene: &str, ticks: u64) -> Vec<Value> {
    let mut out = Vec::new();
    let first = run_hash(&mut *agent, scene, ticks);
    let second = run_hash(&mut *agent, scene, ticks);
    let hash = match (&first, &second) {
        (Ok(a), Ok(b)) => {
            out.push(check(
                "run",
                a == b,
                json!({ "scene": scene, "seed": 1, "ticks": ticks, "state_hash": a, "second_run": b }),
            ));
            Some(a.clone())
        }
        (a, b) => {
            let why = a.as_ref().err().or(b.as_ref().err()).cloned().unwrap_or_default();
            out.push(check("run", false, json!({ "error": why })));
            None
        }
    };
    // The scenario runner must agree with the plain run on this machine.
    let scenario = hash.map(|h| {
        agent.call(
            "test_run",
            json!({ "scenario": { "scene": scene, "seed": 1, "ticks": ticks,
                                  "assertions": [ { "state_hash": h } ] } }),
        )
    });
    out.push(match scenario {
        Some(Ok(v)) => check(
            "scenario",
            v["failed"] == 0 && v["passed"] == 1,
            json!({ "failed": v["failed"], "passed": v["passed"] }),
        ),
        Some(Err(e)) => check("scenario", false, json!({ "error": e.to_string() })),
        None => check("scenario", false, json!({ "error": "skipped: the run failed" })),
    });
    out
}

/// A short suite of the entry scene: seeded random input, headless and, when the scene has a
/// camera and the package is not a server, rendered.
fn suite(scene: &str, render: bool) -> Value {
    let mode = |name: &str, kind: &str| {
        json!({ "name": name, "kind": kind, "scene": scene, "random_input": true,
                "fast_ticks": 300, "long_ticks": 300, "memory_growth_mib": 64.0 })
    };
    json!({ "format": "marionette.stability-suite", "version": 1, "seed": 1,
            "modes": if render { vec![mode("entry-sim", "sim"), mode("entry-render", "render")] }
                     else { vec![mode("entry-sim", "sim")] } })
}

/// Kind, tick and message of each failure; backtraces stay out (they carry build paths).
fn failures(list: &Value) -> Vec<Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|f| json!({ "kind": f["kind"], "tick": f["tick"], "message": f["message"] }))
        .collect()
}

/// `render` says whether a picture is drawn, or why not; the answer goes in the report.
fn stability_check(agent: &mut Agent, scene: &str, render: Result<(), &str>) -> Value {
    let dir = match engine_host::temp_dir("device-check") {
        Ok(d) => d,
        Err(e) => return check("stability", false, json!({ "error": e.to_string() })),
    };
    let file = dir.path().join("suite.json");
    let text = serde_json::to_string(&suite(scene, render.is_ok())).unwrap_or_default();
    if let Err(e) = std::fs::write(&file, text) {
        return check("stability", false, json!({ "error": e.to_string() }));
    }
    match agent.call("stability_run", json!({ "suite": file.display().to_string() })) {
        Ok(v) => {
            // The per-mode outcome without the long input lists, so the file stays small.
            let modes: Vec<Value> = v["results"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| {
                    json!({ "mode": r["mode"], "passed": r["passed"], "skipped": r["skipped"],
                            "gpu": r["gpu"], "ticks_done": r["ticks_done"],
                            "state_hash": r["state_hash"], "failures": failures(&r["failures"]) })
                })
                .collect();
            check(
                "stability",
                v["passed"] == true,
                json!({ "modes": modes, "render": render.map_or_else(|why| format!("skipped: {why}"), |()| "ran".into()) }),
            )
        }
        Err(e) => check("stability", false, json!({ "error": e.to_string() })),
    }
}

/// Runs every check and writes the report. The result is the report (`passed` says all green).
pub(crate) fn run(agent: &mut Agent, opts: &Options<'_>) -> Result<Value, Errors> {
    let text = std::fs::read_to_string(opts.dir.join(crate::packaged::MANIFEST)).ok();
    let manifest: Option<Value> = text.as_deref().and_then(|t| serde_json::from_str(t).ok());
    // A game folder has no manifest: its `marionette.json` names the entry.
    let entry = manifest
        .as_ref()
        .and_then(|m| m["entry"].as_str().map(str::to_string))
        .or_else(|| {
            let t = std::fs::read_to_string(opts.dir.join("marionette.json")).ok()?;
            let v: Value = serde_json::from_str(&t).ok()?;
            v["package"]["entry"].as_str().map(str::to_string)
        })
        // The default entry of a game folder (as `sproutyard package` picks it).
        .or_else(|| {
            let default = "scenes/main.scene.json";
            opts.dir.join(default).is_file().then(|| default.to_string())
        })
        .ok_or_else(|| {
            fail(format!(
                "{} holds neither {} nor scenes/main.scene.json (or an entry named in marionette.json)",
                opts.dir.display(),
                crate::packaged::MANIFEST
            ))
        })?;
    let mut checks = Vec::new();
    if let Some(m) = &manifest {
        checks.push(files_check(opts.dir, m));
    }
    checks.extend(run_checks(agent, &entry, opts.ticks));
    // A scene with no camera (a server's world) has nothing to draw.
    let server = manifest.as_ref().is_some_and(|m| m["server"] == true);
    // Through the file layer: a package keeps its scenes in its pack (decision 0776).
    match engine_host::files::read_to_string(&opts.dir.join(&entry)) {
        Ok(t) => {
            let render = match (server, t.contains("\"Camera\"")) {
                (true, _) => Err("a server's package"),
                (false, false) => Err("the entry scene has no Camera"),
                (false, true) => Ok(()),
            };
            checks.push(stability_check(agent, &entry, render));
        }
        Err(e) => checks.push(check(
            "stability",
            false,
            json!({ "error": format!("cannot read {entry}: {e}") }),
        )),
    }
    let passed = checks.iter().all(|c| c["passed"] == true);
    let m = manifest.as_ref();
    let report = json!({
        "format": FORMAT,
        "version": 1,
        "engine_version": env!("CARGO_PKG_VERSION"),
        "package": { "game": m.map(|m| m["game"].clone()), "target": m.map(|m| m["target"].clone()),
                     "triple": m.map(|m| m["triple"].clone()), "entry": entry },
        "machine": { "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
                     "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0) },
        "checks": checks,
        "passed": passed,
    });
    let body = serde_json::to_string_pretty(&report).unwrap_or_default() + "\n";
    // Crash-safe, so a device that dies in the next step still leaves a whole file earlier runs made.
    engine_host::write_replacing(opts.out, body.as_bytes(), None)
        .map_err(|e| fail(format!("cannot write {}: {e}", opts.out.display())))?;
    let mut out = json!({ "ok": true, "command": "device_check", "report": opts.out.display().to_string() });
    if let (Value::Object(o), Value::Object(r)) = (&mut out, report) {
        o.extend(r);
    }
    Ok(out)
}

/// Short human text: one line per check.
pub(crate) fn human(v: &Value) -> String {
    let mut s = String::new();
    for c in v["checks"].as_array().into_iter().flatten() {
        let mark = if c["passed"] == true { "pass" } else { "FAIL" };
        s.push_str(&format!("{mark}  {}\n", c["name"].as_str().unwrap_or("?")));
    }
    s.push_str(&format!(
        "{} - report: {}\nsend that file back",
        if v["passed"] == true {
            "all checks passed"
        } else {
            "some checks failed"
        },
        v["report"].as_str().unwrap_or("")
    ));
    s
}

//! Job TypeScript through the operation table (the code the CLI and MCP server run): check a
//! file, run a function on JSON data with any thread count, report errors as data.
#![cfg(feature = "jobs-ts")]

use engine_agent::Agent;
use serde_json::{Value, json};

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn repo() -> Agent {
    Agent::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."), true)
}

#[test]
fn jobs_check_lists_functions() {
    let r = call(
        &mut repo(),
        "jobs_check",
        json!({"path": "examples/jobs/particles.job.ts"}),
    );
    assert_eq!(r["ok"], true);
    let names: Vec<&str> = r["functions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["drag", "step", "energy"]);
    assert_eq!(r["functions"][1]["params"][0]["type"], "Float32Array");
}

#[test]
fn jobs_check_reports_errors_as_data() {
    let d = std::env::temp_dir().join(format!("sproutyard-jobs-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("bad.job.ts"),
        "export function f(a: Float32Array): void {\n  a[0] = {x: 1};\n}\n",
    )
    .unwrap();
    let r = call(
        &mut Agent::new(&d, true),
        "jobs_check",
        json!({"path": "bad.job.ts"}),
    );
    assert_eq!(r["ok"], false);
    let d0 = &r["diagnostics"][0];
    assert_eq!(
        (d0["code"].as_str(), d0["line"].as_u64(), d0["column"].as_u64()),
        (Some("jobts.unsupported"), Some(2), Some(10))
    );
    assert!(d0["fix"].as_str().unwrap().contains("typed array"));
    std::fs::remove_dir_all(&d).ok();
}

/// `jobs_check` reads imported job files from the project (SCR-6, decision 0369): the
/// helper's functions are compiled in, only the job's own are listed, and a missing file is
/// reported as data with SCR-2's code.
#[test]
fn jobs_check_reads_imported_files() {
    let d = std::env::temp_dir().join(format!("sproutyard-jobs-e2e-imports-{}", std::process::id()));
    std::fs::create_dir_all(d.join("jobs/lib")).unwrap();
    std::fs::write(
        d.join("jobs/lib/math.ts"),
        "export function clamp(x: number): number { return Math.min(Math.max(x, 0.0), 1.0); }\n",
    )
    .unwrap();
    std::fs::write(
        d.join("jobs/a.job.ts"),
        "import { clamp } from \"./lib/math\";\nexport function f(a: Float32Array): void { a[0] = clamp(a[0]); }\n",
    )
    .unwrap();
    std::fs::write(
        d.join("jobs/b.job.ts"),
        "import { clamp } from \"./lib/gone\";\nexport function f(a: Float32Array): void {}\n",
    )
    .unwrap();
    let mut agent = Agent::new(&d, true);
    let r = call(&mut agent, "jobs_check", json!({"path": "jobs/a.job.ts"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["functions"].as_array().unwrap().len(), 1);
    let r = call(&mut agent, "jobs_check", json!({"path": "jobs/b.job.ts"}));
    assert_eq!(r["ok"], false);
    assert_eq!(r["diagnostics"][0]["code"], "script.import_missing");
    assert_eq!(r["diagnostics"][0]["file"], "jobs/b.job.ts");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn jobs_run_is_the_same_on_any_thread_count() {
    let input = |threads: usize| {
        let v: Vec<f64> = (0..100_000).map(|i| (i % 97) as f64 * 0.25 - 12.0).collect();
        json!({
            "path": "examples/jobs/particles.job.ts",
            "function": "step",
            "args": [{"f32": v}, {"f32": v}, {"f32": v}, {"f32": v}, {"f32": v}, {"f32": v}, {"number": 0.016}, {"number": 0.001}],
            "chunk": 1000,
            "threads": threads,
        })
    };
    let one = call(&mut repo(), "jobs_run", input(1));
    let four = call(&mut repo(), "jobs_run", input(4));
    assert_eq!(one["chunks"], 100);
    assert_eq!(one["arrays"], four["arrays"]);
    assert_eq!(one["arrays"].as_object().unwrap().len(), 6);
}

#[test]
fn jobs_run_names_the_exported_functions_when_one_is_missing() {
    let e = repo()
        .call(
            "jobs_run",
            json!({"path": "examples/jobs/particles.job.ts", "function": "nope", "args": []}),
        )
        .unwrap_err();
    assert_eq!(e.0[0].code, "jobts.no_function");
}

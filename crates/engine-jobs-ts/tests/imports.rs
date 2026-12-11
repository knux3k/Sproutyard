//! Imports between job files (package SCR-6, decision 0369): a shared helper gives the same
//! results as the helper pasted in, a job stays one module with the same exports, reload
//! follows imports, a cycle compiles, and every refusal has SCR-2's code and names the file.

use engine_jobs_ts::{Arg, JobLibrary, JobProgram, Project, Safety, codes};
use std::path::{Path, PathBuf};

/// A fresh folder for one test.
fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-jobts-imports-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write(dir: &Path, name: &str, text: &str) {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn compile(dir: &Path, path: &str) -> Result<JobProgram, Vec<engine_core::Diagnostic>> {
    let source = std::fs::read_to_string(dir.join(path)).unwrap();
    JobProgram::compile_in(&source, path, Safety::Checked, &Project::find(dir))
}

const HELPER: &str = "\
// A shared helper: a hash, a clamp and a constant.
export const SCALE = 0.25;

export function hash(i: i32): i32 {
  let h = Math.imul(i, 374761393) + 668265263;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return h ^ (h >>> 16);
}

export function clamp(x: number, lo: number, hi: number): number {
  return Math.min(Math.max(x, lo), hi);
}

function unused(x: number): number {
  return x;
}
";

const JOB_A: &str = "\
import { hash, clamp, SCALE } from \"./lib/shared\";
import type { Unused } from \"./types-that-do-not-exist\";

export function noise(out: Float32Array, seed: i32): void {
  for (let i = 0; i < out.length; i++) {
    out[i] = clamp(((hash(i + seed) & 1023) / 512.0 - 1.0) * SCALE * 8.0, -1.5, 1.5);
  }
}
";

const JOB_B: &str = "\
import { hash as h, SCALE } from \"./lib/shared.ts\";

function unused(x: number): number {
  return x * 2.0;
}

export function sum(a: Int32Array): number {
  let s = 0.0;
  for (let i = 0; i < a.length; i++) {
    s += (h(a[i]) & 255) * SCALE;
  }
  return s;
}
";

/// The job with the helper pasted in, for the same results.
fn pasted(job: &str, rename_hash: bool) -> String {
    let body: String = job
        .lines()
        .filter(|l| !l.starts_with("import"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut helper = HELPER
        .replace("export const", "const")
        .replace("export function", "function");
    // Job B has its own `unused`; the pasted copy drops the helper's.
    helper = helper.replace("function unused(x: number): number {\n  return x;\n}\n", "");
    if rename_hash {
        helper = helper.replace("function hash(", "function h(");
    }
    format!("{helper}\n{body}")
}

fn run_a(p: &JobProgram) -> Vec<f32> {
    let mut out = vec![0f32; 4096];
    p.call("noise", out.len(), &mut [Arg::F32(&mut out), Arg::Int(7)])
        .unwrap();
    out
}

fn run_b(p: &JobProgram) -> f64 {
    let a: Vec<i32> = (0..5000).map(|i| i * 31 - 777).collect();
    p.call("sum", a.len(), &mut [Arg::I32In(&a)]).unwrap().unwrap()
}

fn exported(p: &JobProgram) -> Vec<(String, bool)> {
    p.functions()
        .iter()
        .map(|f| (f.name.clone(), f.exported))
        .collect()
}

#[test]
fn two_jobs_share_a_helper_and_match_the_pasted_copy() {
    let d = folder("shared");
    write(&d, "lib/shared.ts", HELPER);
    write(&d, "a.job.ts", JOB_A);
    write(&d, "b.job.ts", JOB_B);
    let a = compile(&d, "a.job.ts").unwrap();
    let b = compile(&d, "b.job.ts").unwrap();
    let a_pasted = JobProgram::compile(&pasted(JOB_A, false), "a.job.ts").unwrap();
    let b_pasted = JobProgram::compile(&pasted(JOB_B, true), "b.job.ts").unwrap();

    let (ra, rb) = (run_a(&a), run_b(&b));
    assert_eq!(
        ra.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
        run_a(&a_pasted).iter().map(|x| x.to_bits()).collect::<Vec<_>>()
    );
    assert!(ra.iter().any(|x| *x != 0.0));
    assert_eq!(rb.to_bits(), run_b(&b_pasted).to_bits());

    // One module, the job's own exports: imported functions are not exported.
    assert_eq!(exported(&a), [("noise".to_string(), true)]);
    assert_eq!(
        exported(&b),
        [("unused".to_string(), false), ("sum".to_string(), true)]
    );
    assert!(a.exported("hash").is_err());
    assert_eq!(a.imported().len(), 1);
    assert_eq!(a.imported()[0].name, "lib/shared.ts");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn editing_the_helper_recompiles_every_job_that_reaches_it() {
    let d = folder("reload");
    write(&d, "lib/shared.ts", HELPER);
    write(&d, "a.job.ts", JOB_A);
    write(&d, "b.job.ts", JOB_B);
    write(
        &d,
        "alone.job.ts",
        "export function one(a: Int32Array): void { for (let i = 0; i < a.length; i++) { a[i] = 1; } }",
    );
    let mut lib = JobLibrary::new(&d);
    let a1 = run_a(&lib.get("a.job.ts").unwrap());
    let b1 = run_b(&lib.get("b.job.ts").unwrap());
    lib.get("alone.job.ts").unwrap();
    let status = |lib: &mut JobLibrary| -> Vec<(String, &'static str)> {
        lib.reload().into_iter().map(|r| (r.path, r.status)).collect()
    };
    assert!(status(&mut lib).iter().all(|(_, s)| *s == "unchanged"));

    write(&d, "lib/shared.ts", &HELPER.replace("0.25", "0.5"));
    assert_eq!(
        status(&mut lib),
        [
            ("a.job.ts".to_string(), "reloaded"),
            ("alone.job.ts".to_string(), "unchanged"),
            ("b.job.ts".to_string(), "reloaded"),
        ]
    );
    assert_ne!(run_a(&lib.get("a.job.ts").unwrap()), a1);
    assert_eq!(run_b(&lib.get("b.job.ts").unwrap()), b1 * 2.0);

    // A helper that leaves the subset fails both; the last good versions keep running.
    write(&d, "lib/shared.ts", &HELPER.replace("return x;", "return \"x\";"));
    let r = lib.reload();
    for job in ["a.job.ts", "b.job.ts"] {
        let f = r.iter().find(|f| f.path == job).unwrap();
        assert_eq!(f.status, "failed");
        assert_eq!(f.errors[0].code, codes::UNSUPPORTED);
        assert_eq!(f.errors[0].file.as_deref(), Some("lib/shared.ts"));
    }
    assert_eq!(run_b(&lib.get("b.job.ts").unwrap()), b1 * 2.0);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_cycle_compiles_and_works() {
    let d = folder("cycle");
    write(
        &d,
        "a.job.ts",
        "import { twice } from \"./b\";\n\
         export function half(x: number): number { return x * 0.5; }\n\
         export function f(a: Float64Array): void {\n  for (let i = 0; i < a.length; i++) { a[i] = twice(a[i]); }\n}\n",
    );
    write(
        &d,
        "b.ts",
        "import { half } from \"./a.job\";\n\
         export function twice(x: number): number { return half(x) * 4.0; }\n",
    );
    let p = compile(&d, "a.job.ts").unwrap();
    let mut a = vec![1.0, 2.5, -3.0];
    p.call("f", 3, &mut [Arg::F64(&mut a)]).unwrap();
    assert_eq!(a, [2.0, 5.0, -6.0]);
    assert_eq!(p.imported().len(), 1, "each file is merged once");
    std::fs::remove_dir_all(&d).ok();
}

/// (code, file, line) of the first diagnostic.
fn first(r: Result<JobProgram, Vec<engine_core::Diagnostic>>) -> (String, String, usize) {
    let Err(e) = r else { panic!("expected a refusal") };
    (
        e[0].code.to_string(),
        e[0].file.clone().unwrap_or_default(),
        e[0].line.unwrap_or(0),
    )
}

#[test]
fn refusals_use_the_script_import_codes_and_name_the_file() {
    let d = folder("refusals");
    let f = "export function f(a: Float32Array): void {}\n";
    write(
        &d,
        "missing.job.ts",
        &format!("{f}import {{ x }} from \"./nope\";\n"),
    );
    write(
        &d,
        "lib/h.ts",
        "import { y } from \"./gone\";\nexport const X = 1;\n",
    );
    write(
        &d,
        "deep.job.ts",
        &format!("import {{ X }} from \"./lib/h\";\n{f}"),
    );
    write(
        &d,
        "outside.job.ts",
        &format!("import {{ x }} from \"../../x\";\n{f}"),
    );
    write(
        &d,
        "bare.job.ts",
        &format!("import {{ x }} from \"lodash\";\n{f}"),
    );
    write(
        &d,
        "dynamic.job.ts",
        "export function f(a: Float32Array): void {\n  import(\"./lib/h\");\n}\n",
    );
    let c = |p: &str| first(compile(&d, p));
    assert_eq!(
        c("missing.job.ts"),
        (codes::IMPORT_MISSING.into(), "missing.job.ts".into(), 2)
    );
    assert_eq!(
        c("deep.job.ts"),
        (codes::IMPORT_MISSING.into(), "lib/h.ts".into(), 1)
    );
    assert_eq!(
        c("outside.job.ts"),
        (codes::IMPORT_OUTSIDE.into(), "outside.job.ts".into(), 1)
    );
    assert_eq!(
        c("bare.job.ts"),
        (codes::IMPORT_BARE.into(), "bare.job.ts".into(), 1)
    );
    assert_eq!(
        c("dynamic.job.ts"),
        (codes::IMPORT_DYNAMIC.into(), "dynamic.job.ts".into(), 2)
    );
    // The codes are SCR-2's own strings.
    assert_eq!(codes::IMPORT_MISSING, "script.import_missing");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn an_imported_file_stays_inside_the_subset_and_errors_name_it() {
    let d = folder("subset");
    write(
        &d,
        "lib/bad.ts",
        "\nexport function g(x: number): number {\n  const s = \"no\";\n  return x;\n}\n",
    );
    write(&d, "lib/syntax.ts", "export function g(x: number: number {}\n");
    write(&d, "lib/state.ts", "export let counter = 0;\n");
    write(
        &d,
        "lib/ok.ts",
        "export function g(x: number): number { return x; }\nfunction hidden(): number { return 1.0; }\n",
    );
    let job = |from: &str, names: &str| {
        format!(
            "import {{ {names} }} from \"./lib/{from}\";\nexport function f(a: Float64Array): void {{ a[0] = g(a[0]); }}\n"
        )
    };
    for (path, from, names) in [
        ("bad.job.ts", "bad", "g"),
        ("syntax.job.ts", "syntax", "g"),
        ("state.job.ts", "state", "g"),
        ("hidden.job.ts", "ok", "g, hidden"),
        ("clash.job.ts", "ok", "g as f"),
    ] {
        write(&d, path, &job(from, names));
    }
    let c = |p: &str| first(compile(&d, p));
    assert_eq!(
        c("bad.job.ts"),
        (codes::UNSUPPORTED.into(), "lib/bad.ts".into(), 3)
    );
    assert_eq!(c("syntax.job.ts").0, codes::SYNTAX);
    assert_eq!(c("syntax.job.ts").1, "lib/syntax.ts");
    assert_eq!(
        c("state.job.ts"),
        (codes::TOP_LEVEL.into(), "lib/state.ts".into(), 1)
    );
    assert_eq!(
        c("hidden.job.ts"),
        (codes::UNKNOWN_NAME.into(), "hidden.job.ts".into(), 1)
    );
    assert_eq!(
        c("clash.job.ts"),
        (codes::TOP_LEVEL.into(), "clash.job.ts".into(), 1)
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_trap_in_a_helper_names_the_helper_and_its_line() {
    let d = folder("trap");
    write(
        &d,
        "lib/at.ts",
        "// line 1\n// line 2\nexport function at(a: Float32Array, i: i32): number {\n  return a[i];\n}\n",
    );
    write(
        &d,
        "t.job.ts",
        "import { at } from \"./lib/at\";\nexport function f(a: Float32Array): number {\n  return at(a, a.length);\n}\n",
    );
    let p = compile(&d, "t.job.ts").unwrap();
    let mut a = vec![0f32; 4];
    let e = p.call("f", 4, &mut [Arg::F32(&mut a)]).unwrap_err();
    assert_eq!(e.code, codes::TRAP);
    assert_eq!((e.file.as_deref(), e.line), (Some("lib/at.ts"), Some(4)));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_job_without_imports_compiles_to_the_same_bytes_from_text_and_from_its_folder() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/jobs"));
    for name in ["particles.job.ts", "swarm.job.ts"] {
        let text = std::fs::read_to_string(root.join(name)).unwrap();
        let from_text = engine_jobs_ts::compile(&text, name).unwrap();
        let from_folder =
            engine_jobs_ts::compile_in(&text, name, Safety::Checked, &Project::find(root)).unwrap();
        assert_eq!(from_text.wasm, from_folder.wasm, "{name}");
        assert!(from_folder.imported.is_empty());
    }
}

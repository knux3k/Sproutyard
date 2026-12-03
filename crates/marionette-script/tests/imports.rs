//! Imports between script files (decision 0361): shared helpers, helpers importing helpers,
//! cycles, one module instance per file, refusals with stable codes, hot reload that follows
//! imports, and errors that name the helper's TypeScript line.

use marionette_core::module::{Modules, registry_with};
use marionette_core::{Errors, Registry, Sim};
use marionette_script::{ScriptModule, codes};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

fn modules() -> Modules {
    static M: OnceLock<Modules> = OnceLock::new();
    M.get_or_init(|| Arc::new(vec![Box::new(ScriptModule::new(registry))]))
        .clone()
}

fn registry() -> Registry {
    registry_with(&modules())
}

/// A fresh directory with `files` (path, text) in it.
fn dir(tag: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-imports-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for (name, text) in files {
        let p = d.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    d
}

/// Entities 1.. with the given scripts, each with a Position.
fn scene(scripts: &[&str]) -> String {
    let entities: Vec<String> = scripts
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                r#"{{"id":{},"name":"e{}","components":{{"Position":{{"x":0,"y":0,"z":0}},"Script":{{"path":"{s}"}}}}}}"#,
                i + 1,
                i + 1
            )
        })
        .collect();
    format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{}},"entities":[{}]}}"#,
        entities.join(",")
    )
}

fn load(scene_dir: &Path, scripts: &[&str]) -> Result<Sim, Errors> {
    Sim::with_modules(
        &scene(scripts),
        Some("test.scene.json"),
        1,
        modules(),
        scene_dir.to_path_buf(),
    )
}

fn events(sim: &Sim, kind: &str) -> Vec<serde_json::Value> {
    sim.events()
        .events
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| e.detail.clone())
        .collect()
}

fn state(sim: &mut Sim, id: usize) -> serde_json::Value {
    let v: serde_json::Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    serde_json::from_str(
        v["entities"][id - 1]["components"]["ScriptState"]["data"]
            .as_str()
            .unwrap(),
    )
    .unwrap()
}

const VEC: &str =
    "export function len(x: number, y: number): number {\n  return Math.sqrt(x * x + y * y);\n}\n";
const MATH: &str = "import { len } from \"./vec\";\nexport function step(x: number): number {\n  return x + len(3, 4) * 0.1;\n}\n";
const COUNTER: &str = "let n = 0;\nexport function next(): number {\n  n += 1;\n  return n;\n}\n";
// A cycle: each file imports the other; functions are hoisted, so both work.
const EVEN: &str = "import { odd } from \"./odd.ts\";\nexport function even(n: number): boolean {\n  return n === 0 ? true : odd(n - 1);\n}\n";
const ODD: &str = "import { even } from \"./even\";\nexport function odd(n: number): boolean {\n  return n === 0 ? false : even(n - 1);\n}\n";
const A: &str = r#"import { step } from "../lib/math";
import { next } from "../lib/counter";
import { even } from "../lib/even";
export function update(self: Entity): void {
  const p = self.get("Position")!;
  p.x = step(p.x);
  self.set("Position", p);
  self.state.ticket = next();
  self.state.even = even(engine.tick);
}
"#;
const B: &str = r#"import { step } from "../lib/math.ts";
import { next } from "../lib/counter.ts";
export function update(self: Entity): void {
  const p = self.get("Position")!;
  p.y = step(p.y);
  self.set("Position", p);
  self.state.ticket = next();
}
"#;

fn shared_project(tag: &str) -> PathBuf {
    dir(
        tag,
        &[
            ("marionette.json", "{\"name\":\"t\"}"),
            ("scenes/a.ts", A),
            ("scenes/b.ts", B),
            ("lib/math.ts", MATH),
            ("lib/vec.ts", VEC),
            ("lib/counter.ts", COUNTER),
            ("lib/even.ts", EVEN),
            ("lib/odd.ts", ODD),
        ],
    )
}

#[test]
fn scripts_share_helpers_through_chains_and_cycles_with_one_instance_per_file() {
    let d = shared_project("shared");
    let mut s = load(&d.join("scenes"), &["a.ts", "b.ts"]).unwrap();
    s.run(3);
    assert!(
        events(&s, "script_error").is_empty(),
        "{:?}",
        events(&s, "script_error")
    );
    let a = state(&mut s, 1);
    let b = state(&mut s, 2);
    // One counter module for both scripts: tickets 1..6 are handed out in id order.
    assert_eq!((a["ticket"].as_i64(), b["ticket"].as_i64()), (Some(5), Some(6)));
    assert_eq!(a["even"], serde_json::json!(true), "the last turn ran at tick 2");
    let v: serde_json::Value = serde_json::from_str(&s.snapshot().to_text()).unwrap();
    let x = v["entities"][0]["components"]["Position"]["x"].as_f64().unwrap();
    assert!((x - 1.5).abs() < 1e-6, "{x}");
    // The counter's `let` is reported, once, with its file and line.
    let w = marionette_script::warnings(&s.world);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(w[0].code, codes::MODULE_STATE);
    assert_eq!(w[0].file.as_deref(), Some("../lib/counter.ts"));
    assert_eq!(w[0].line, Some(1));
    assert_eq!(events(&s, "script_warning").len(), 1);
}

#[test]
fn inlined_and_imported_logic_give_the_same_hash() {
    let inline = format!(
        "{}\n{}\nexport function update(self: Entity): void {{\n  const p = self.get(\"Position\")!;\n  p.x = step(p.x + engine.rand());\n  self.set(\"Position\", p);\n  self.state.n = (self.state.n ?? 0) + 1;\n}}\n",
        VEC,
        MATH.replace("import { len } from \"./vec\";\n", "")
    );
    let imported = "import { step } from \"./math\";\nexport function update(self: Entity): void {\n  const p = self.get(\"Position\")!;\n  p.x = step(p.x + engine.rand());\n  self.set(\"Position\", p);\n  self.state.n = (self.state.n ?? 0) + 1;\n}\n";
    let one = dir("inline", &[("a.ts", &inline)]);
    let two = dir(
        "imported",
        &[("a.ts", imported), ("math.ts", MATH), ("vec.ts", VEC)],
    );
    let hash = |d: &Path| {
        let mut s = load(d, &["a.ts"]).unwrap();
        s.run(120);
        assert!(events(&s, "script_error").is_empty());
        s.state_hash()
    };
    assert_eq!(hash(&one), hash(&two));
}

fn first(e: Errors) -> marionette_core::Diagnostic {
    e.0.into_iter().next().unwrap()
}

#[test]
fn bad_imports_are_refused_with_stable_codes_naming_the_importing_file() {
    let update = "export function update(self: Entity): void { f(); }\n";
    let cases: [(&str, &str, &str, &str); 5] = [
        (
            "missing",
            "import { f } from \"./nope\";\n",
            codes::IMPORT_MISSING,
            "a.ts",
        ),
        (
            "outside",
            "import { f } from \"../../x\";\n",
            codes::IMPORT_OUTSIDE,
            "a.ts",
        ),
        (
            "bare",
            "import { f } from \"lodash\";\n",
            codes::IMPORT_BARE,
            "a.ts",
        ),
        (
            "syntax",
            "import { f } from \"./bad\";\n",
            codes::SYNTAX,
            "bad.ts",
        ),
        (
            "dynamic",
            "const m = import(\"./bad\");\nfunction f() {}\n",
            codes::IMPORT_DYNAMIC,
            "a.ts",
        ),
    ];
    for (tag, head, code, file) in cases {
        let d = dir(
            &format!("bad-{tag}"),
            &[
                ("marionette.json", "{}"),
                ("a.ts", &format!("{head}{update}")),
                ("bad.ts", "export function f( {\n"),
            ],
        );
        let e = first(
            load(&d, &["a.ts"])
                .err()
                .unwrap_or_else(|| panic!("{tag} loaded")),
        );
        assert_eq!(e.code, code, "{tag}: {e:?}");
        assert_eq!(e.file.as_deref(), Some(file), "{tag}: {e:?}");
        assert!(e.line.is_some(), "{tag}: {e:?}");
        if tag == "syntax" {
            assert!(e.message.contains("imported by `a.ts` line 1"), "{e:?}");
        }
    }
}

#[test]
fn an_import_cannot_leave_the_scene_folder_without_a_project() {
    let d = dir(
        "noproject",
        &[
            (
                "game/a.ts",
                "import { f } from \"../lib/f\";\nexport function update(): void { f(); }\n",
            ),
            ("lib/f.ts", "export function f() {}\n"),
        ],
    );
    let e = first(load(&d.join("game"), &["a.ts"]).err().unwrap());
    assert_eq!(e.code, codes::IMPORT_OUTSIDE, "{e:?}");
}

#[test]
fn errors_inside_a_helper_name_its_file_and_typescript_line() {
    let helper = "// a comment\n\ninterface Pair {\n  a: number;\n}\n\nexport function boom(p: Pair): number {\n  if (p.a > 1) {\n    throw new Error(\"too big\");\n  }\n  return p.a;\n}\n";
    let d = dir(
        "where",
        &[
            (
                "a.ts",
                "import { boom } from \"./lib/h\";\nexport function update(self: Entity): void {\n  boom({ a: engine.tick });\n}\n",
            ),
            ("lib/h.ts", helper),
        ],
    );
    let mut s = load(&d, &["a.ts"]).unwrap();
    s.run(3);
    let errs = events(&s, "script_error");
    assert_eq!(errs.len(), 1, "ticks 0 to 2; only tick 2 throws: {errs:?}");
    let msg = errs[0]["message"].as_str().unwrap();
    assert!(msg.contains("(lib/h.ts:9:"), "{msg}");
    assert!(msg.contains("(a.ts:3:"), "{msg}");
}

#[test]
fn an_endless_loop_in_a_helper_top_level_is_stopped_at_load() {
    let d = dir(
        "loop",
        &[
            (
                "a.ts",
                "import { x } from \"./h\";\nexport function update(): void { x(); }\n",
            ),
            ("h.ts", "while (true) {}\nexport function x() {}\n"),
        ],
    );
    let e = first(load(&d, &["a.ts"]).err().unwrap());
    assert_eq!(e.code, codes::LOAD);
    assert!(e.message.contains(codes::BUDGET), "{e:?}");
}

#[test]
fn reload_follows_imports_and_lists_the_scripts_a_change_reaches() {
    let d = shared_project("reload");
    std::fs::write(
        d.join("scenes/c.ts"),
        "export function update(self: Entity): void { self.state.c = 1; }\n",
    )
    .unwrap();
    let mut s = load(&d.join("scenes"), &["a.ts", "b.ts", "c.ts"]).unwrap();
    s.run(2);
    let same = marionette_script::reload(&mut s.world).unwrap();
    assert!(same.changed.is_empty() && same.reached.is_empty(), "{same:?}");

    std::fs::write(
        d.join("lib/vec.ts"),
        VEC.replace("Math.sqrt(x * x + y * y)", "10"),
    )
    .unwrap();
    let r = marionette_script::reload(&mut s.world).unwrap();
    assert_eq!(r.changed, vec!["../lib/vec.ts".to_string()]);
    assert_eq!(r.reached, vec!["a.ts".to_string(), "b.ts".to_string()]);
    assert_eq!(r.scripts.len(), 3);
    assert_eq!(r.warnings.len(), 1, "the counter's `let`");
    s.step();
    let v: serde_json::Value = serde_json::from_str(&s.snapshot().to_text()).unwrap();
    let x = v["entities"][0]["components"]["Position"]["x"].as_f64().unwrap();
    assert!((x - 2.0).abs() < 1e-6, "0.5 per tick twice, then 1.0: {x}");

    // A broken helper keeps the old scripts running.
    std::fs::write(d.join("lib/vec.ts"), "export function len( {").unwrap();
    let e = first(marionette_script::reload(&mut s.world).unwrap_err());
    assert_eq!(e.code, codes::SYNTAX);
    assert_eq!(e.file.as_deref(), Some("../lib/vec.ts"));
    s.step();
    assert!(events(&s, "script_error").is_empty());
}

#[test]
fn a_spawned_script_shares_loaded_helpers() {
    let spawner = r#"import { next } from "./counter";
export function update(self: Entity): void {
  self.state.ticket = next();
  if (engine.tick === 1) engine.spawn({ Script: { path: "child.ts" } }, "child");
}
"#;
    let child = "import { next } from \"./counter\";\nexport function update(self: Entity): void {\n  self.state.ticket = next();\n}\n";
    let d = dir(
        "spawn",
        &[("a.ts", spawner), ("child.ts", child), ("counter.ts", COUNTER)],
    );
    let mut s = load(&d, &["a.ts"]).unwrap();
    s.run(3);
    assert!(
        events(&s, "script_error").is_empty(),
        "{:?}",
        events(&s, "script_error")
    );
    let v: serde_json::Value = serde_json::from_str(&s.snapshot().to_text()).unwrap();
    let tickets: Vec<i64> = v["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let st: serde_json::Value =
                serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap();
            st["ticket"].as_i64().unwrap()
        })
        .collect();
    // Tick 0: a=1. Tick 1: a=2 (spawns). Tick 2: a=3, child=4.
    assert_eq!(tickets, vec![3, 4]);
}

/// Scripts with imports type-check with `tsc --strict` against the generated typings.
/// Skipped when `tsc` is not installed.
#[test]
fn imports_type_check_with_tsc() {
    // The pull request job sets this (decision 0649): a missing `tsc` then fails the test.
    let required = std::env::var_os("MARIONETTE_REQUIRE_TSC").is_some_and(|v| !v.is_empty());
    let usable = std::process::Command::new("tsc")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(
        usable || !required,
        "MARIONETTE_REQUIRE_TSC is set but `tsc` is missing or unusable"
    );
    if !usable {
        eprintln!("tsc not installed or not usable; skipping");
        return;
    }
    let d = shared_project("tsc");
    std::fs::write(
        d.join("marionette.d.ts"),
        marionette_script::typings::typings(&registry()),
    )
    .unwrap();
    let out = std::process::Command::new("tsc")
        .current_dir(&d)
        .args([
            "--strict",
            "--noEmit",
            "--target",
            "es2022",
            "--module",
            "es2022",
            "--moduleResolution",
            "bundler",
            "--allowImportingTsExtensions",
            "--skipLibCheck",
            "marionette.d.ts",
            "scenes/a.ts",
            "scenes/b.ts",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "tsc failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

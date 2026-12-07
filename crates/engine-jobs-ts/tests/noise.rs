//! Decision 0353: noise is one function in Rust (`engine_core::noise`), called from scripts
//! (`engine.noise2`) and from job TypeScript (`noise2`). A table of inputs gives the same bits
//! in all three, and a job fills a 1,024 by 1,024 height field within its budget.

use engine_core::module::{Modules, registry_with};
use engine_core::noise::{self, Kind};
use engine_core::{Registry, Sim};
use engine_jobs::Jobs;
use engine_jobs_ts::{Arg, JobProgram};
use engine_script::ScriptModule;
use std::sync::{Arc, OnceLock};

const JOB: &str = include_str!("jobs/noise.job.ts");
const SEED: f64 = 5.0;

/// 64 inputs over several cells, negative coordinates and lattice points included.
fn table() -> Vec<[f64; 3]> {
    let mut v: Vec<[f64; 3]> = (0..60u32)
        .map(|i| {
            let h = |k: u32| {
                let mut s = i.wrapping_mul(2_654_435_761) ^ k.wrapping_mul(40_503);
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                f64::from(s % 40_000) / 1000.0 - 20.0
            };
            [h(1), h(2), h(3)]
        })
        .collect();
    v.extend([
        [0.0, 0.0, 0.0],
        [1.0, -2.0, 3.0],
        [0.5, 0.5, 0.5],
        [-0.25, 7.75, -9.125],
    ]);
    v
}

/// Rust results per kind: `[noise2, noise3, fbm2]` of every table row.
fn rust(kind: f64) -> Vec<[f64; 3]> {
    let (k, s) = (Kind::from_number(kind), noise::seed_of(SEED));
    table()
        .iter()
        .map(|&[x, y, z]| {
            [
                noise::noise2(k, s, x, y),
                noise::noise3(k, s, x, y, z),
                noise::fbm2(k, s, x, y, 4.0, 2.0, 0.5),
            ]
        })
        .collect()
}

fn job(kind: f64) -> Vec<[f64; 3]> {
    let program = JobProgram::compile(JOB, "noise.job.ts").unwrap();
    let t = table();
    let col = |c: usize| t.iter().map(|r| r[c]).collect::<Vec<_>>();
    let (xs, ys, zs) = (col(0), col(1), col(2));
    let n = t.len();
    let (mut a, mut b, mut c) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    program
        .run(
            &Jobs::with_threads(3),
            "sample",
            n,
            10,
            &mut [
                Arg::F64(&mut a),
                Arg::F64(&mut b),
                Arg::F64(&mut c),
                Arg::F64In(&xs),
                Arg::F64In(&ys),
                Arg::F64In(&zs),
                Arg::Number(SEED),
                Arg::Number(kind),
            ],
        )
        .unwrap();
    (0..n).map(|i| [a[i], b[i], c[i]]).collect()
}

fn modules() -> Modules {
    static M: OnceLock<Modules> = OnceLock::new();
    M.get_or_init(|| Arc::new(vec![Box::new(ScriptModule::new(registry))]))
        .clone()
}

fn registry() -> Registry {
    registry_with(&modules())
}

/// Script results per kind, read back from an event as text: serde_json's number parser is
/// not exact to the last bit, `str::parse` is.
fn script(kind: f64) -> Vec<[f64; 3]> {
    let rows = serde_json::to_string(&table()).unwrap();
    let src = format!(
        "const ROWS: number[][] = {rows};
         // String(-0) is \"0\": keep the sign bit.
         const t = (v: number): string => (v === 0 && 1 / v < 0 ? \"-0\" : String(v));
         export function update(self: Entity) {{
           if (engine.tick !== 1) return;
           // Defaults and explicit arguments must agree: seed 5, the kind, 4 octaves.
           engine.emit(\"noise\", ROWS.map((r) => [
             t(engine.noise2(r[0], r[1], {SEED}, {kind})),
             t(engine.noise3(r[0], r[1], r[2], {SEED}, {kind})),
             t(engine.fbm2(r[0], r[1], {SEED}, {kind}, 4, 2, 0.5)),
           ]));
         }}"
    );
    let dir = std::env::temp_dir().join(format!("sproutyard-noise-script-{}-{kind}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("n.ts"), src).unwrap();
    let text = r#"{"format":"marionette.scene","version":1,"entities":[
        {"id":1,"name":"n","components":{"Script":{"path":"n.ts"}}}]}"#;
    let mut sim = Sim::with_modules(text, Some("t.scene.json"), 1, modules(), dir.clone()).unwrap();
    sim.run(2);
    let ev = sim
        .events()
        .events
        .iter()
        .find(|e| e.kind == "noise")
        .expect("noise event")
        .detail
        .clone();
    let _ = std::fs::remove_dir_all(&dir);
    let rows: Vec<[String; 3]> = serde_json::from_value(ev).unwrap();
    rows.iter()
        .map(|r| r.clone().map(|v| v.parse::<f64>().unwrap()))
        .collect()
}

fn bits(v: &[[f64; 3]]) -> Vec<[u64; 3]> {
    v.iter().map(|r| r.map(f64::to_bits)).collect()
}

#[test]
fn a_table_of_64_inputs_is_bit_equal_in_rust_a_script_and_a_job() {
    assert_eq!(table().len(), 64);
    for kind in [0.0, 1.0, 2.0] {
        let want = bits(&rust(kind));
        assert_eq!(bits(&job(kind)), want, "job, kind {kind}");
        assert_eq!(bits(&script(kind)), want, "script, kind {kind}");
    }
}

#[test]
fn script_defaults_are_seed_0_gradient_and_four_octaves() {
    let dir = std::env::temp_dir().join(format!("sproutyard-noise-defaults-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = "export function update(self: Entity) {
      if (engine.tick !== 1) return;
      engine.emit(\"d\", [engine.noise2(1.3, 2.7), engine.noise3(1.3, 2.7, 0.4), engine.fbm2(1.3, 2.7)]);
    }";
    std::fs::write(dir.join("n.ts"), src).unwrap();
    let text = r#"{"format":"marionette.scene","version":1,"entities":[
        {"id":1,"name":"n","components":{"Script":{"path":"n.ts"}}}]}"#;
    let mut sim = Sim::with_modules(text, Some("t.scene.json"), 1, modules(), dir.clone()).unwrap();
    sim.run(2);
    let got: Vec<f64> = serde_json::from_value(
        sim.events()
            .events
            .iter()
            .find(|e| e.kind == "d")
            .unwrap()
            .detail
            .clone(),
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let k = Kind::Gradient;
    let want = [
        noise::noise2(k, 0, 1.3, 2.7),
        noise::noise3(k, 0, 1.3, 2.7, 0.4),
        noise::fbm2(k, 0, 1.3, 2.7, 4.0, 2.0, 0.5),
    ];
    assert_eq!(
        got.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        want.map(f64::to_bits).to_vec()
    );
}

#[test]
fn a_job_fills_a_1024_square_height_field_within_budget_and_the_same_on_any_thread_count() {
    const W: usize = 1024;
    let program = JobProgram::compile(JOB, "noise.job.ts").unwrap();
    let run = |jobs: &Jobs| {
        let mut h = vec![0f32; W * W];
        let t = std::time::Instant::now();
        program
            .run(
                jobs,
                "heights",
                W * W,
                16_384,
                &mut [
                    Arg::F32(&mut h),
                    Arg::Int(W as i32),
                    Arg::Number(3.0),
                    Arg::ChunkStart,
                ],
            )
            .unwrap();
        (h, t.elapsed())
    };
    let (a, took) = run(&Jobs::with_threads(4));
    let (b, _) = run(&Jobs::inline());
    assert_eq!(a, b, "thread count changed the field");
    assert!(a.iter().all(|v| v.abs() <= 1.0) && a.iter().any(|v| v.abs() > 0.3));
    // One sample against Rust, in f32 as stored.
    let (x, y) = (700usize, 300usize);
    let want = noise::fbm2(Kind::Gradient, 3, x as f64 * 0.01, y as f64 * 0.01, 5.0, 2.0, 0.5);
    assert_eq!(a[y * W + x], want as f32);
    // Debug build on a shared machine: a generous bound (5 million samples). The release
    // number is in the decision record.
    assert!(took.as_secs_f64() < 5.0, "{took:?}");
    eprintln!("1024 x 1024 fbm2 x5 octaves: {took:?}");
}

#[test]
fn a_file_function_of_the_same_name_wins_and_wrong_arity_is_explained() {
    let own =
        "export function f(o: Float64Array): void { for (let i = 0; i < o.length; i++) o[i] = noise2(1, 2); }
               function noise2(a: number, b: number): number { return a + b; }";
    let p = JobProgram::compile(own, "own.job.ts").unwrap();
    let mut o = vec![0.0; 3];
    p.run(&Jobs::inline(), "f", 3, 3, &mut [Arg::F64(&mut o)])
        .unwrap();
    assert_eq!(o, [3.0, 3.0, 3.0]);

    let bad = "export function f(o: Float64Array): void { o[0] = noise2(1, 2); }";
    let Err(err) = JobProgram::compile(bad, "bad.job.ts") else {
        panic!("a call with too few arguments compiled");
    };
    let text = format!("{err:?}");
    assert!(text.contains("takes 4 arguments"), "{text}");
}

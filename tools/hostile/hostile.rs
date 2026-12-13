//! Shared harness for hostile-input tests (TLS-8, decision 0642). Included into a test file
//! with `#[path = "../../../tools/hostile/hostile.rs"] mod hostile;`; it is safe Rust and has
//! no dependency, so a failing case is a seed and nothing else.
//!
//! A target is a function from bytes to nothing. [`run`] feeds it mutations of a seed corpus:
//! the same base seed always gives the same cases. A case fails when the target panics or
//! takes longer than the per-case limit; the message names the seed, the case number and the
//! start of the input, and `HOSTILE_ONLY=<case>` runs that one case again.
//!
//! Environment (gate defaults first): `HOSTILE_CASES` 10000 per target, `HOSTILE_SEED` 1,
//! `HOSTILE_BUDGET_SECS` 60 for one target (longer runs at night raise it), `HOSTILE_CASE_SECS`
//! 5 for one case, `HOSTILE_ONLY` one case number, `HOSTILE_FAIL_DIR` a folder where a failing
//! input is written (turn it into a fixture and fix the reader).
//!
//! C comparison: this is a mutation fuzzer loop without the coverage feedback; the `Vec<u8>`
//! is a heap buffer owned by the loop, the target borrows it as `&[u8]` for the call only.
#![allow(dead_code)]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

/// SplitMix64: a small generator whose output depends only on its seed.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `0..n` (0 when `n` is 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

/// Values that sit on the edges of integer fields.
const EDGES: [&[u8]; 8] = [
    &[0x00],
    &[0xFF],
    &[0x7F],
    &[0x80],
    &[0xFF, 0xFF, 0xFF, 0xFF],
    &[0xFF, 0xFF, 0xFF, 0x7F],
    &[0x00, 0x00, 0x00, 0x80],
    &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
];

/// One random change to `buf`. Never grows it past `cap` bytes.
pub fn mutate_once(rng: &mut Rng, buf: &mut Vec<u8>, cap: usize) {
    let len = buf.len();
    match rng.below(9) {
        0 if len > 0 => {
            let i = rng.below(len);
            buf[i] ^= 1 << rng.below(8);
        }
        1 if len > 0 => {
            let i = rng.below(len);
            buf[i] = rng.next() as u8;
        }
        2 if len > 0 => {
            let n = rng.below(len);
            buf.truncate(n);
        }
        3 if len > 0 => {
            let i = rng.below(len);
            let n = (1 + rng.below(8)).min(len - i);
            buf.drain(i..i + n);
        }
        4 if len < cap => {
            let i = rng.below(len + 1);
            let b = rng.next() as u8;
            buf.insert(i, b);
        }
        5 if len > 0 => {
            // An edge value over the bytes at a random place.
            let e = EDGES[rng.below(EDGES.len())];
            let i = rng.below(len);
            for (k, b) in e.iter().enumerate() {
                if let Some(slot) = buf.get_mut(i + k) {
                    *slot = *b;
                }
            }
        }
        6 if len > 1 && len < cap => {
            // Repeat a slice of the input (nesting, long runs).
            let i = rng.below(len);
            let n = (1 + rng.below(32)).min(len - i);
            let at = rng.below(len + 1);
            let part: Vec<u8> = buf[i..i + n].to_vec(); // copy: the insert below borrows buf mutably
            for (k, b) in part.into_iter().enumerate() {
                if buf.len() >= cap {
                    break;
                }
                buf.insert(at + k, b);
            }
        }
        7 if len > 1 => {
            let a = rng.below(len);
            let b = rng.below(len);
            buf.swap(a, b);
        }
        _ if len < cap => {
            // A run of one byte: long strings and runs of digits.
            let n = 1 + rng.below(64);
            let b = [b'0', b'9', b'[', b'{', b'"', b'\\', 0xFF, 0][rng.below(8)];
            let at = rng.below(len + 1);
            for k in 0..n.min(cap - len) {
                buf.insert(at + k, b);
            }
        }
        _ => {}
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn hex_head(bytes: &[u8]) -> String {
    let head: String = bytes.iter().take(64).map(|b| format!("{b:02x}")).collect();
    if bytes.len() > 64 {
        format!("{head}... ({} bytes)", bytes.len())
    } else {
        head
    }
}

/// The input of one case: the corpus entry picked by the case's own generator, then one to
/// four mutations. Public so a failing case can be rebuilt from its seed and number.
pub fn case_input(seed: u64, case: u64, corpus: &[Vec<u8>], cap: usize) -> Vec<u8> {
    let mut rng = Rng(seed ^ case.wrapping_mul(0xD1B5_4A32_D192_ED03));
    let mut buf = if corpus.is_empty() {
        Vec::new()
    } else {
        corpus[rng.below(corpus.len())].clone()
    };
    // A case in eight is the untouched entry's cousin: pure random bytes.
    if rng.below(8) == 0 {
        buf = (0..rng.below(256)).map(|_| rng.next() as u8).collect();
    }
    for _ in 0..1 + rng.below(4) {
        mutate_once(&mut rng, &mut buf, cap);
    }
    buf
}

/// What a run covered, for a test to print.
pub struct Report {
    pub cases: u64,
    pub elapsed: Duration,
}

fn rss_kib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    s.lines()
        .find(|l| l.starts_with("VmRSS:"))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// Runs `target` over the mutated corpus. Panics (so the test fails) with the seed on the
/// first bad case, or when the run takes longer than its time budget or grows the process by
/// more than 512 MiB (where the platform tells us; measured at the end, so a leak shows).
pub fn run(name: &str, corpus: &[Vec<u8>], cap: usize, target: impl FnMut(&[u8])) -> Report {
    run_with(name, |seed, case| case_input(seed, case, corpus, cap), target)
}

/// [`run`] with the input of each case made by `make(seed, case)`.
pub fn run_with(name: &str, make: impl Fn(u64, u64) -> Vec<u8>, mut target: impl FnMut(&[u8])) -> Report {
    let seed = env_u64("HOSTILE_SEED", 1);
    let cases = env_u64("HOSTILE_CASES", 10_000);
    let budget = Duration::from_secs(env_u64("HOSTILE_BUDGET_SECS", 60));
    let case_limit = Duration::from_secs(env_u64("HOSTILE_CASE_SECS", 5));
    let only = std::env::var("HOSTILE_ONLY")
        .ok()
        .and_then(|v| v.parse::<u64>().ok());
    let rss0 = rss_kib();
    let start = Instant::now();
    let mut done: u64 = 0;
    for case in 0..cases {
        if only.is_some_and(|o| o != case) {
            continue;
        }
        let input = make(seed, case);
        let t = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| target(&input)));
        let took = t.elapsed();
        let problem = match &result {
            Err(_) => Some("panicked".to_string()),
            Ok(()) if took > case_limit => Some(format!("took {took:?}, over the {case_limit:?} limit")),
            Ok(()) => None,
        };
        if let Some(p) = problem {
            if let Ok(dir) = std::env::var("HOSTILE_FAIL_DIR") {
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(format!("{dir}/{name}-{seed}-{case}.bin"), &input);
            }
            panic!(
                "hostile input `{name}`: case {case} {p}. Repeat: HOSTILE_SEED={seed} HOSTILE_ONLY={case}. Input: {}",
                hex_head(&input)
            );
        }
        done += 1;
        if done.is_multiple_of(256) && start.elapsed() > budget {
            panic!(
                "hostile input `{name}`: {done} cases took over {budget:?}; the budget is HOSTILE_BUDGET_SECS"
            );
        }
    }
    let elapsed = start.elapsed();
    if let (Some(a), Some(b)) = (rss0, rss_kib())
        && b > a + 512 * 1024
    {
        panic!(
            "hostile input `{name}`: the process grew {} MiB over {done} cases",
            (b - a) / 1024
        );
    }
    eprintln!("hostile input `{name}`: {done} cases, seed {seed}, {elapsed:?}");
    Report { cases: done, elapsed }
}

/// [`run`] for readers that take text: the bytes are read as UTF-8 with bad bytes replaced,
/// so JSON and source text parsers still see the structure a mutation kept.
pub fn run_text(name: &str, corpus: &[Vec<u8>], cap: usize, mut target: impl FnMut(&str)) -> Report {
    run(name, corpus, cap, |b| target(&String::from_utf8_lossy(b)))
}

/// Replaces one random node of a JSON value with a hostile one: the shape stays valid JSON, so
/// the reader gets past the parser into its own checks.
fn hostile_node(rng: &mut Rng, v: &mut serde_json::Value) {
    use serde_json::{Value, json};
    // Walk down a random path; stop at a leaf or at a random depth.
    let mut node = v;
    // The root is never replaced (a document that is not an object tests only the parser);
    // below it, each step down is taken two times in three.
    let mut depth = 0;
    loop {
        let more = depth == 0 || rng.below(3) != 0;
        depth += 1;
        let pick = match node {
            Value::Array(a) if !a.is_empty() && more => Some(rng.below(a.len())),
            Value::Object(m) if !m.is_empty() && more => Some(rng.below(m.len())),
            _ => None,
        };
        let Some(i) = pick else { break };
        node = match node {
            Value::Array(a) => &mut a[i],
            Value::Object(m) => match m.values_mut().nth(i) {
                Some(x) => x,
                None => return,
            },
            _ => return,
        };
    }
    *node = match rng.below(14) {
        0 => json!(0),
        1 => json!(-1),
        2 => json!(u64::MAX),
        3 => json!(i64::MIN),
        4 => json!(1.0e308),
        5 => json!(-0.0),
        6 => json!(1.0e-320),
        7 => json!(""),
        8 => json!("x".repeat(1 + rng.below(70_000))),
        9 => json!("../../etc/passwd"),
        10 => Value::Null,
        11 => json!([]),
        12 => {
            let mut deep = json!(1);
            for _ in 0..rng.below(300) {
                deep = json!([deep]);
            }
            deep
        }
        _ => json!({}),
    };
}

/// The input of one JSON case: one to three hostile nodes in a corpus document. Falls back to
/// byte mutation when the entry is not JSON.
pub fn json_case_input(seed: u64, case: u64, corpus: &[Vec<u8>], cap: usize) -> Vec<u8> {
    let mut rng = Rng(seed ^ case.wrapping_mul(0xA24B_AED4_963E_E407));
    let Some(entry) = corpus.get(rng.below(corpus.len().max(1))) else {
        return Vec::new();
    };
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(entry) else {
        return case_input(seed, case, corpus, cap);
    };
    for _ in 0..1 + rng.below(3) {
        hostile_node(&mut rng, &mut v);
    }
    let mut out = serde_json::to_vec(&v).unwrap_or_default();
    out.truncate(cap);
    out
}

/// [`run_text`] where even cases change JSON nodes (the document stays valid JSON, so the
/// reader's own checks run) and odd cases change bytes. Corpus entries are JSON.
pub fn run_json(name: &str, corpus: &[Vec<u8>], cap: usize, mut target: impl FnMut(&str)) -> Report {
    run_with(
        name,
        |seed, case| {
            if case.is_multiple_of(2) {
                json_case_input(seed, case, corpus, cap)
            } else {
                case_input(seed, case, corpus, cap)
            }
        },
        |b| target(&String::from_utf8_lossy(b)),
    )
}

//! Every crate linked into the workspace (any platform, any feature) must have a licence the
//! project can ship (decision 0648). Runs without network: `cargo metadata --locked
//! --offline` reads `Cargo.lock` and the local registry. The check is a plain function over
//! the metadata JSON, so the tests below plant a bad dependency without touching Cargo.lock.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

/// Licences that ship without conditions beyond keeping the notice (THIRD-PARTY.txt does).
const ALLOWED: &[&str] = &[
    "0BSD",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "ISC",
    "MIT",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
];

/// Exceptions: one crate (name prefix) allowed one extra licence, with the reason.
const EXCEPTIONS: &[(&str, &str, &str)] = &[
    // MPL-2.0 is file-level: it binds changes to the crate's own files, not our code. We use
    // these crates unmodified and list them in THIRD-PARTY.txt.
    ("symphonia", "MPL-2.0", "sound decoding, used unmodified"),
    (
        "triple_buffer",
        "MPL-2.0",
        "render hand-off buffer, used unmodified",
    ),
];

/// Crate and licence, for each non-workspace package in the metadata.
fn licenses(meta: &Value) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for p in meta["packages"].as_array().into_iter().flatten() {
        // `source` is null for the workspace's own crates: their licence is the project's.
        if p["source"].is_null() {
            continue;
        }
        let name = p["name"].as_str().unwrap_or("?").to_string();
        let version = p["version"].as_str().unwrap_or("?").to_string();
        let license = p["license"].as_str().unwrap_or("").to_string();
        out.push((format!("{name} {version}"), name, license));
    }
    out
}

/// True when the SPDX expression can be satisfied with only acceptable licences. `AND` binds
/// tighter than `OR` (and the old `/`), parentheses group, `WITH` stays attached to its
/// licence. An empty or malformed expression is refused.
fn accepted(expr: &str, crate_name: &str) -> bool {
    let spaced = expr.replace('/', " OR ").replace('(', " ( ").replace(')', " ) ");
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let mut at = 0;
    let ok = or_expr(&words, &mut at, crate_name);
    // Leftover words (an unmatched `)`) make the expression malformed.
    ok == Some(true) && at == words.len()
}

/// `or := and ("OR" and)*`. `None` means malformed. Every side is read, even after a
/// side already passed, so a malformed tail is still caught.
fn or_expr(w: &[&str], at: &mut usize, crate_name: &str) -> Option<bool> {
    let mut ok = and_expr(w, at, crate_name)?;
    while w.get(*at) == Some(&"OR") {
        *at += 1;
        ok |= and_expr(w, at, crate_name)?;
    }
    Some(ok)
}

/// `and := term ("AND" term)*`.
fn and_expr(w: &[&str], at: &mut usize, crate_name: &str) -> Option<bool> {
    let mut ok = term(w, at, crate_name)?;
    while w.get(*at) == Some(&"AND") {
        *at += 1;
        ok &= term(w, at, crate_name)?;
    }
    Some(ok)
}

/// `term := "(" or ")" | ID ["WITH" ID]`.
fn term(w: &[&str], at: &mut usize, crate_name: &str) -> Option<bool> {
    let first = *w.get(*at)?;
    *at += 1;
    if first == "(" {
        let ok = or_expr(w, at, crate_name)?;
        if w.get(*at) != Some(&")") {
            return None;
        }
        *at += 1;
        return Some(ok);
    }
    if matches!(first, ")" | "OR" | "AND" | "WITH") {
        return None;
    }
    // "ID WITH EXCEPTION" is one licence on the allow list ("Apache-2.0 WITH LLVM-exception").
    let id = if w.get(*at) == Some(&"WITH") {
        let ex = *w.get(*at + 1)?;
        *at += 2;
        format!("{first} WITH {ex}")
    } else {
        first.to_string()
    };
    Some(
        ALLOWED.contains(&id.as_str())
            || EXCEPTIONS
                .iter()
                .any(|(c, l, _)| *l == id && crate_name.starts_with(c)),
    )
}

/// Problems found in the metadata, one line per refused crate.
fn problems(meta: &Value) -> Vec<String> {
    licenses(meta)
        .into_iter()
        .filter(|(_, name, lic)| !accepted(lic, name))
        .map(|(id, _, lic)| format!("{id}: licence `{lic}` is not on the allow list"))
        .collect()
}

/// The workspace's metadata, every platform and feature, read from Cargo.lock without network.
fn workspace_metadata() -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new(env!("CARGO"))
        .current_dir(&root)
        .args(["metadata", "--locked", "--offline", "--format-version", "1"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "cargo metadata failed (a missing crate of another platform: run `cargo fetch --locked` \
         once, CI does): {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn every_linked_crate_has_a_shippable_licence() {
    let meta = workspace_metadata();
    let found = problems(&meta);
    assert!(
        found.is_empty(),
        "refused licences (decision 0648, docs/ai/CODE-RULES.md):\n{}",
        found.join("\n")
    );
    // The check must have looked at something.
    assert!(licenses(&meta).len() > 100);
}

#[test]
fn every_exception_is_still_used() {
    // An exception for a crate that left the tree is dead text: remove it.
    let meta = workspace_metadata();
    let all = licenses(&meta);
    for (prefix, lic, why) in EXCEPTIONS {
        assert!(!why.is_empty());
        assert!(
            all.iter()
                .any(|(_, n, l)| n.starts_with(prefix) && l.contains(lic)),
            "exception {prefix} {lic} matches no crate"
        );
    }
}

#[test]
fn expressions_are_read_correctly() {
    assert!(accepted("MIT OR Apache-2.0", "a"));
    assert!(accepted("MIT/Apache-2.0", "a"));
    assert!(accepted("Apache-2.0 OR GPL-2.0-only", "a"));
    assert!(accepted("MIT OR Apache-2.0 OR LGPL-2.1-or-later", "a"));
    assert!(accepted("(MIT OR Apache-2.0) AND Unicode-3.0", "a"));
    assert!(accepted("Apache-2.0 WITH LLVM-exception", "a"));
    assert!(!accepted("GPL-3.0-only", "a"));
    assert!(!accepted("MIT AND GPL-3.0-only", "a"));
    // AND binds tighter than OR; parentheses must not be flattened away.
    assert!(!accepted("(MIT OR GPL-3.0-only) AND GPL-2.0-only", "a"));
    assert!(accepted("GPL-3.0-only AND GPL-2.0-only OR MIT", "a"));
    assert!(!accepted("(MIT OR Apache-2.0", "a"), "unbalanced is refused");
    assert!(!accepted("MIT OR", "a"), "a dangling OR is refused");
    assert!(!accepted("", "a"), "a crate with no licence field is refused");
    assert!(!accepted("MPL-2.0", "other"), "an exception names its crate");
    assert!(accepted("MPL-2.0", "symphonia-core"));
}

#[test]
fn a_planted_dependency_with_a_refused_licence_fails() {
    let meta = serde_json::json!({ "packages": [
        { "name": "ours", "version": "0.1.0", "source": null, "license": "GPL-3.0-only" },
        { "name": "fine", "version": "1.0.0", "source": "registry+x", "license": "MIT" },
        { "name": "planted", "version": "2.0.0", "source": "registry+x", "license": "GPL-3.0-only" },
        { "name": "blank", "version": "1.0.0", "source": "registry+x", "license": null },
    ]});
    let found = problems(&meta);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with("planted 2.0.0"));
    assert!(found[1].starts_with("blank 1.0.0"));
}

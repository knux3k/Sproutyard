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

/// True when the SPDX expression can be satisfied with only acceptable licences. `OR` (and
/// the old `/`) needs one side, `AND` needs both, `WITH` stays attached to its licence.
fn accepted(expr: &str, crate_name: &str) -> bool {
    let norm = expr.replace('/', " OR ").replace(['(', ')'], " ");
    let words: Vec<&str> = norm.split_whitespace().collect();
    // Split into OR-groups of AND-terms; a term is "ID" or "ID WITH EXCEPTION".
    let mut any = false;
    let mut group_ok = true;
    let mut i = 0;
    let mut empty = true;
    while i < words.len() {
        let mut term = words[i].to_string();
        if words.get(i + 1) == Some(&"WITH")
            && let Some(ex) = words.get(i + 2)
        {
            term = format!("{} WITH {}", words[i], ex);
            i += 2;
        }
        i += 1;
        match term.as_str() {
            "OR" => {
                any |= group_ok && !empty;
                group_ok = true;
                empty = true;
            }
            "AND" => {}
            id => {
                empty = false;
                let ok = ALLOWED.contains(&id)
                    || EXCEPTIONS
                        .iter()
                        .any(|(c, l, _)| *l == id && crate_name.starts_with(c));
                group_ok &= ok;
            }
        }
    }
    any | (group_ok && !empty)
}

/// Problems found in the metadata, one line per refused crate.
fn problems(meta: &Value) -> Vec<String> {
    licenses(meta)
        .into_iter()
        .filter(|(_, name, lic)| !accepted(lic, name))
        .map(|(id, _, lic)| format!("{id}: licence `{lic}` is not on the allow list"))
        .collect()
}

#[test]
fn every_linked_crate_has_a_shippable_licence() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new(env!("CARGO"))
        .current_dir(&root)
        .args(["metadata", "--locked", "--offline", "--format-version", "1"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new(env!("CARGO"))
        .current_dir(&root)
        .args(["metadata", "--locked", "--offline", "--format-version", "1"])
        .output()
        .unwrap();
    let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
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

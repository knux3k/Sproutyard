//! The engine's names live in `brand.toml` (decision 0720). After a rename the old name may
//! stay only in the frozen files (history, frozen fixtures), as a frozen format tag
//! (`<old>.scene`), as the author name and as the repository URL. This test finds every other
//! spot, in file contents and in file paths, so a stray old name cannot slip back in.

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The value of `key = "value"` in brand.toml, with TOML's `\\` unescaped.
fn brand(key: &str) -> String {
    let text = std::fs::read_to_string(repo().join("brand.toml")).unwrap();
    text.lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().trim_matches('"').replace("\\\\", "\\"))
        .unwrap_or_default()
}

fn tracked() -> Vec<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo())
        .args(["ls-files", "-z"])
        .output()
        .unwrap();
    assert!(out.status.success(), "git ls-files failed");
    out.stdout
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

/// `text` with every allowed spelling of `old` removed (all compared in lower case).
fn without_allowed(
    text: &str,
    old: &str,
    authors: &str,
    repo_name: &str,
    tags: &[String],
    exact: &[String],
) -> String {
    let mut t = text.to_lowercase();
    for allowed in [authors.to_lowercase(), repo_name.to_lowercase()] {
        if !allowed.is_empty() {
            t = t.replace(&allowed, "");
        }
    }
    for x in exact {
        t = t.replace(&x.to_lowercase(), "");
    }
    for tag in tags {
        t = t.replace(&format!("{old}.{}", tag.to_lowercase()), "");
    }
    t
}

#[test]
fn brand_file_is_consistent() {
    let (name, slug, prefix) = (brand("name"), brand("slug"), brand("env_prefix"));
    assert!(
        !name.is_empty() && !slug.is_empty(),
        "brand.toml needs name and slug"
    );
    assert_eq!(prefix, slug.to_uppercase(), "env_prefix is the slug in capitals");
    let cli = std::fs::read_to_string(repo().join("crates/marionette-cli/Cargo.toml")).unwrap();
    assert!(
        cli.contains(&format!("[[bin]]\nname = \"{slug}\"")),
        "the CLI binary is named {slug}"
    );
}

#[test]
fn old_name_stays_only_where_allowed() {
    let old = brand("legacy_slug").to_lowercase();
    if old.is_empty() {
        return; // never renamed
    }
    let frozen = brand("frozen_paths");
    let (authors, repo_name) = (brand("authors"), brand("repo"));
    let words = |key: &str| -> Vec<String> { brand(key).split_whitespace().map(String::from).collect() };
    let tags = words("format_tags");
    let ids: Vec<String> = brand("format_exact").split('|').map(String::from).collect();
    // A tiny matcher for the frozen_paths alternation: `^(a|b|...)`, with `$` ends and `\.`.
    let alts: Vec<String> = frozen
        .trim_start_matches("^(")
        .trim_end_matches(')')
        .split('|')
        .map(|a| a.replace("\\.", ".").replace("[^/]+", "*"))
        .collect();
    let is_frozen = |path: &str| {
        alts.iter().any(|a| {
            let (a, exact) = a.strip_suffix('$').map_or((a.as_str(), false), |s| (s, true));
            let parts: Vec<&str> = a.split('*').collect();
            let mut rest = path;
            for (i, p) in parts.iter().enumerate() {
                match rest.find(p) {
                    Some(at) if i > 0 || at == 0 => rest = &rest[at + p.len()..],
                    _ => return false,
                }
            }
            !exact || rest.is_empty()
        })
    };
    let mut stray = Vec::new();
    for path in tracked() {
        if is_frozen(&path) {
            continue;
        }
        let name_ok = !without_allowed(&path, &old, &authors, &repo_name, &tags, &ids).contains(&old)
            || Path::new(&path)
                .file_name()
                .is_some_and(|f| f == format!("{old}.json").as_str());
        if !name_ok {
            stray.push(format!("{path} (path)"));
        }
        let Ok(text) = std::fs::read_to_string(repo().join(&path)) else {
            continue;
        };
        if without_allowed(&text, &old, &authors, &repo_name, &tags, &ids).contains(&old) {
            stray.push(path);
        }
    }
    assert!(
        stray.is_empty(),
        "old name `{old}` outside the allowed spots; run tools/rename-brand.sh or add the file to \
         frozen_paths in brand.toml:\n{}",
        stray.join("\n")
    );
}

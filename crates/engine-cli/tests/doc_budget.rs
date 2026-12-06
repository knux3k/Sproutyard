//! Focus 2 (decision 0061): an agent should load as little as a task needs. The docs every
//! session reads stay under a fixed size, and no hand-written doc grows without bound. When a
//! limit fails, split the doc by task or move old detail out (proofs to PROOFS.md, history to
//! SESSION-LOG.md or git); do not raise the limit without a decision record.

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn size(rel: &str) -> usize {
    std::fs::read_to_string(repo().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
        .len()
}

/// What START-HERE.md tells every session to read, plus the rules file the client loads.
const ALWAYS_READ: &[&str] = &[
    "CLAUDE.md",
    "docs/ai/START-HERE.md",
    "docs/ai/RULES.md",
    "docs/ai/FOCUSES.md",
    "docs/ai/STATE.md",
];

/// Bytes for the whole always-read set (about 6,000 tokens).
const ALWAYS_READ_LIMIT: usize = 24 * 1024;
/// Bytes for STATE.md alone: status per plan line and the short unchecked list.
const STATE_LIMIT: usize = 12 * 1024;
/// Bytes for any other hand-written doc in `docs/ai/` (read one section at a time).
const DOC_LIMIT: usize = 32 * 1024;

#[test]
fn always_read_docs_fit_the_budget() {
    let sizes: Vec<(&str, usize)> = ALWAYS_READ.iter().map(|f| (*f, size(f))).collect();
    let total: usize = sizes.iter().map(|(_, s)| s).sum();
    assert!(
        total <= ALWAYS_READ_LIMIT,
        "always-read docs are {total} bytes, limit {ALWAYS_READ_LIMIT}: {sizes:?}"
    );
    let state = size("docs/ai/STATE.md");
    assert!(
        state <= STATE_LIMIT,
        "docs/ai/STATE.md is {state} bytes, limit {STATE_LIMIT}: move proofs to PROOFS.md, \
         history to SESSION-LOG.md, and what is unchecked to UNVERIFIED.md"
    );
}

#[test]
fn every_hand_written_doc_stays_splittable() {
    let mut over = Vec::new();
    // `docs/ai/proofs/` holds one proof file per area (index: PROOFS.md); `docs/ai/roadmap/`
    // one page of packages per area (index: ROADMAP.md).
    for folder in ["docs/ai", "docs/ai/proofs", "docs/ai/roadmap"] {
        for entry in std::fs::read_dir(repo().join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "md") {
                let rel = format!("{folder}/{}", path.file_name().unwrap().to_string_lossy());
                let s = size(&rel);
                if s > DOC_LIMIT {
                    over.push((rel, s));
                }
            }
        }
    }
    assert!(
        over.is_empty(),
        "docs over {DOC_LIMIT} bytes (split them by task): {over:?}"
    );
}

#[test]
fn start_here_names_every_always_read_doc() {
    let text = std::fs::read_to_string(repo().join("docs/ai/START-HERE.md")).unwrap();
    for f in ["RULES.md", "FOCUSES.md", "STATE.md"] {
        assert!(text.contains(&format!("]({f})")), "START-HERE.md must link {f}");
    }
}

/// Decision 0274: every feature row of STATUS.md has one of the three levels and names its
/// evidence; a row below "proven" says what the next level needs.
#[test]
fn status_rows_have_a_level_and_evidence() {
    let text = std::fs::read_to_string(repo().join("docs/ai/STATUS.md")).unwrap();
    let mut rows = 0;
    let mut in_features = false;
    for line in text.lines() {
        if line.starts_with("| Feature |") {
            in_features = true;
            continue;
        }
        if !line.starts_with('|') {
            in_features = false;
            continue;
        }
        if !in_features || line.starts_with("| ---") {
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        assert_eq!(cells.len(), 4, "feature, level, evidence, next: {line}");
        let (feature, level, evidence, next) = (cells[0], cells[1], cells[2], cells[3]);
        assert!(
            ["slice", "usable", "proven"].contains(&level),
            "`{feature}` has level `{level}`"
        );
        assert!(evidence.len() > 10, "`{feature}` names no evidence");
        if level != "proven" {
            assert!(
                next.len() > 3,
                "`{feature}` does not say what the next level needs"
            );
        }
        rows += 1;
    }
    assert!(rows >= 30, "only {rows} feature rows found");
}

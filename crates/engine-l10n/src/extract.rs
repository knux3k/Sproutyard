//! `l10n_extract` (decision 0681): every `{t:<key>}` written in a game's scenes, prefabs,
//! scripts, dialogue and kit files, so the base table can be kept complete.
//!
//! The scan reads `.json` and `.ts` files under the project (string tables, hidden folders and
//! `target` left out) and finds keys as written. A key put together at run time
//! (`"{t:item." + name + "}"`) cannot be found this way; such keys are kept in the base table
//! by hand and show as unused.

use crate::table::{MAX_KEY, SUFFIX, key_name};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Most files read in one scan.
pub const MAX_FILES: usize = 20_000;
/// Files larger than this are left out (generated data, not text a person wrote).
pub const MAX_FILE: u64 = 4 * 1024 * 1024;

/// What a scan found: each key with the first file (relative to the project) that uses it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub keys: BTreeMap<String, String>,
    pub files_read: usize,
    /// More files were there than [`MAX_FILES`].
    pub cut_short: bool,
}

/// Every key in `text`, in order, repeats kept.
pub fn keys_in(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(engine_core::strings::OPEN) {
        let after = &rest[start + engine_core::strings::OPEN.len()..];
        let end = after
            .find(|c: char| c == '|' || c == '}' || c == '"' || c == '\'' || c.is_whitespace())
            .unwrap_or(after.len());
        let key = &after[..end.min(MAX_KEY + 1)];
        if key_name(key) && after[end..].starts_with(['|', '}']) {
            out.push(key);
        }
        rest = after;
    }
    out
}

fn wanted(name: &str) -> bool {
    (name.ends_with(".json") || name.ends_with(".ts")) && !name.ends_with(SUFFIX)
}

/// Scans the game in `project`, leaving out the tables folder `skip` (relative).
pub fn scan(project: &Path, skip: &str) -> Found {
    let skip = project.join(skip);
    let mut files: Vec<PathBuf> = Vec::new();
    let mut stack = vec![project.to_path_buf()];
    let mut cut_short = false;
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "target" || p == skip {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if wanted(&name) {
                if files.len() == MAX_FILES {
                    cut_short = true;
                    break;
                }
                files.push(p);
            }
        }
    }
    // Sorted, so the file named for a key is the same on every machine.
    files.sort();
    let mut found = Found {
        cut_short,
        ..Found::default()
    };
    for p in &files {
        if std::fs::metadata(p).map_or(true, |m| m.len() > MAX_FILE) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(p) else {
            continue;
        };
        found.files_read += 1;
        let rel = p
            .strip_prefix(project)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/");
        for key in keys_in(&text) {
            found.keys.entry(key.to_string()).or_insert_with(|| rel.clone());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_found_as_written() {
        let text =
            r#"{"text": "{t:menu.start} {t:hud.coins|n={state:coins}}"} '{t:x}' "{t:" + k + "}" {t:bad key}"#;
        assert_eq!(keys_in(text), ["menu.start", "hud.coins", "x"]);
    }
}

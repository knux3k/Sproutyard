//! A mod's manifest, `mod.json` in the mod's folder:
//! `{"format": "sproutyard.mod", "version": 1, "id": "night-garden", "title": "Night garden",
//! "mod_version": "1.0"}`. The id is the folder's name. Keys this version does not know are
//! ignored, so a later version (SHP-11: the game versions a mod fits, the mods it needs and
//! loads after) can add its own.

use crate::codes;
use engine_core::Diagnostic;
use serde_json::Value;
use std::path::Path;

pub const MANIFEST: &str = "mod.json";
pub const FORMAT: &str = "sproutyard.mod";
/// Largest manifest read.
const MAX_BYTES: u64 = 64 * 1024;
/// Longest id, title or version text.
pub const MAX_TEXT: usize = 64;

/// What `mod.json` says.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Manifest {
    /// Letters, digits, `_`, `-` and `.`; equal to the mod's folder name.
    pub id: String,
    /// Shown to players; the id when not given.
    pub title: String,
    /// The mod's own version text (empty when not given).
    pub version: String,
}

/// Whether `id` may name a mod (and its folder).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_TEXT
        && !id.starts_with('.')
        && id.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
}

impl Manifest {
    /// Reads `<folder>/mod.json` for the mod `id`.
    pub fn read(folder: &Path, id: &str) -> Result<Self, Diagnostic> {
        let bad = |m: String| {
            Diagnostic::error(codes::MANIFEST, format!("mod `{id}`: {m}"))
                .file(format!("{id}/{MANIFEST}"))
                .fix("write {\"format\": \"sproutyard.mod\", \"version\": 1, \"id\": \"<folder name>\"}")
        };
        let file = folder.join(MANIFEST);
        match std::fs::symlink_metadata(&file) {
            Ok(m) if m.file_type().is_file() && m.len() <= MAX_BYTES => {}
            Ok(m) if m.file_type().is_file() => {
                return Err(bad(format!("{MANIFEST} is over {MAX_BYTES} bytes")));
            }
            Ok(_) => return Err(bad(format!("{MANIFEST} is not a plain file"))),
            Err(e) => return Err(bad(format!("cannot read {MANIFEST}: {e}"))),
        }
        let text = std::fs::read_to_string(&file).map_err(|e| bad(format!("cannot read {MANIFEST}: {e}")))?;
        let v: Value =
            serde_json::from_str(&text).map_err(|e| bad(format!("{MANIFEST} is not JSON: {e}")))?;
        if v["format"] != FORMAT || v["version"] != 1 {
            return Err(bad(format!("{MANIFEST} is not a version 1 `{FORMAT}` file")));
        }
        let text_of = |key: &str| -> Result<String, Diagnostic> {
            match &v[key] {
                Value::Null => Ok(String::new()),
                Value::String(s) if s.len() <= MAX_TEXT => Ok(s.clone()),
                _ => Err(bad(format!("`{key}` must be text of at most {MAX_TEXT} bytes"))),
            }
        };
        let declared = text_of("id")?;
        if declared != id {
            return Err(bad(format!("its id `{declared}` is not its folder's name")));
        }
        let title = text_of("title")?;
        Ok(Self {
            id: declared,
            title: if title.is_empty() { id.to_string() } else { title },
            version: text_of("mod_version")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_plain_names() {
        assert!(valid_id("night-garden_2.1"));
        for bad in ["", ".hidden", "a/b", "a b", "../x", &"x".repeat(65)] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_manifest_is_read_and_checked() {
        let dir = engine_host::temp_dir("mod-manifest").unwrap();
        let f = dir.path().join("one");
        std::fs::create_dir_all(&f).unwrap();
        let write = |t: &str| std::fs::write(f.join(MANIFEST), t).unwrap();
        write(
            r#"{"format":"sproutyard.mod","version":1,"id":"one","title":"One","mod_version":"2","later":true}"#,
        );
        let m = Manifest::read(&f, "one").unwrap();
        assert_eq!(
            (m.id.as_str(), m.title.as_str(), m.version.as_str()),
            ("one", "One", "2")
        );
        write(r#"{"format":"sproutyard.mod","version":1,"id":"one"}"#);
        assert_eq!(Manifest::read(&f, "one").unwrap().title, "one");
        for bad in [
            r#"{"format":"sproutyard.mod","version":1,"id":"two"}"#,
            r#"{"format":"sproutyard.mod","version":2,"id":"one"}"#,
            r#"{"format":"sproutyard.mod","version":1,"id":"one","title":5}"#,
            "not json",
        ] {
            write(bad);
            assert_eq!(
                Manifest::read(&f, "one").unwrap_err().code,
                codes::MANIFEST,
                "{bad}"
            );
        }
    }
}

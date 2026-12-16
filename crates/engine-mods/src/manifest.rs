//! A mod's manifest, `mod.json` in the mod's folder:
//! `{"format": "sproutyard.mod", "version": 1, "id": "night-garden", "title": "Night garden",
//! "mod_version": "1.0", "game_versions": ["1"], "needs": ["base-pack"], "after": ["other"]}`.
//! The id is the folder's name. `game_versions` (version prefixes the game's version must
//! start with), `needs` (packs that must be active) and `after` (packs that load first when
//! active) are decision 0625's load-order rules; each is optional. Keys this version does not
//! know are ignored, so older engines read newer manifests.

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
/// Most entries in each of `game_versions`, `needs` and `after`.
pub const MAX_RULES: usize = 32;

/// What `mod.json` says.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Manifest {
    /// Letters, digits, `_`, `-` and `.`; equal to the mod's folder name.
    pub id: String,
    /// Shown to players; the id when not given.
    pub title: String,
    /// The mod's own version text (empty when not given).
    pub version: String,
    /// Game versions it fits, as dotted prefixes (`1` fits `1.4.0`); empty: every version.
    pub game_versions: Vec<String>,
    /// Packs that must be active for this one to load; each loads before it.
    pub needs: Vec<String>,
    /// Packs that load before this one when they are active (a soft order).
    pub after: Vec<String>,
}

/// Whether the game version `version` (`1.4.0`) starts with the dotted prefix `prefix`
/// (`1`, `1.4`, `1.4.0`), comparing whole parts so `1` does not fit `10.0.0`.
pub fn version_fits(version: &str, prefix: &str) -> bool {
    let mut have = version.split('.');
    prefix.split('.').all(|p| have.next() == Some(p))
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
        let bytes = std::fs::read(&file).map_err(|e| bad(format!("cannot read {MANIFEST}: {e}")))?;
        Self::parse(&bytes, id)
    }

    /// Reads the bytes of `mod.json` for the mod `id` (a pack's own copy, decision 0629).
    pub fn parse(bytes: &[u8], id: &str) -> Result<Self, Diagnostic> {
        let bad = |m: String| {
            Diagnostic::error(codes::MANIFEST, format!("mod `{id}`: {m}"))
                .file(format!("{id}/{MANIFEST}"))
                .fix("write {\"format\": \"sproutyard.mod\", \"version\": 1, \"id\": \"<folder name>\"}")
        };
        if bytes.len() as u64 > MAX_BYTES {
            return Err(bad(format!("{MANIFEST} is over {MAX_BYTES} bytes")));
        }
        let v: Value =
            serde_json::from_slice(bytes).map_err(|e| bad(format!("{MANIFEST} is not JSON: {e}")))?;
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
            return Err(bad(format!(
                "its id `{declared}` is not the name of its folder or pack file"
            )));
        }
        let title = text_of("title")?;
        // A list of short texts; ids for `needs` and `after`.
        let list_of = |key: &str, ids: bool| -> Result<Vec<String>, Diagnostic> {
            let items = match &v[key] {
                Value::Null => return Ok(Vec::new()),
                Value::Array(items) if items.len() <= MAX_RULES => items,
                _ => {
                    return Err(bad(format!(
                        "`{key}` must be a list of at most {MAX_RULES} texts"
                    )));
                }
            };
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item.as_str() {
                    Some(s) if ids && valid_id(s) && s != id => out.push(s.to_string()),
                    Some(s) if !ids && !s.is_empty() && s.len() <= MAX_TEXT => out.push(s.to_string()),
                    _ => {
                        return Err(bad(format!(
                            "`{key}` holds {}",
                            if ids {
                                "pack ids other than its own"
                            } else {
                                "version prefixes such as \"1.2\""
                            }
                        )));
                    }
                }
            }
            Ok(out)
        };
        Ok(Self {
            id: declared,
            title: if title.is_empty() { id.to_string() } else { title },
            version: text_of("mod_version")?,
            game_versions: list_of("game_versions", false)?,
            needs: list_of("needs", true)?,
            after: list_of("after", true)?,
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
    fn versions_fit_by_whole_parts() {
        assert!(version_fits("1.4.0", "1"));
        assert!(version_fits("1.4.0", "1.4"));
        assert!(version_fits("1.4.0", "1.4.0"));
        assert!(!version_fits("10.0.0", "1"));
        assert!(!version_fits("1.4.0", "1.4.0.1"));
        assert!(!version_fits("2.0.0", "1"));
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
        write(
            r#"{"format":"sproutyard.mod","version":1,"id":"one","game_versions":["1.2"],"needs":["two"],"after":["three"]}"#,
        );
        let m = Manifest::read(&f, "one").unwrap();
        assert_eq!(
            (m.game_versions, m.needs, m.after),
            (
                vec!["1.2".to_string()],
                vec!["two".to_string()],
                vec!["three".to_string()]
            )
        );
        for bad in [
            r#"{"format":"sproutyard.mod","version":1,"id":"two"}"#,
            r#"{"format":"sproutyard.mod","version":2,"id":"one"}"#,
            r#"{"format":"sproutyard.mod","version":1,"id":"one","title":5}"#,
            r#"{"format":"sproutyard.mod","version":1,"id":"one","needs":["one"]}"#,
            r#"{"format":"sproutyard.mod","version":1,"id":"one","after":["../x"]}"#,
            r#"{"format":"sproutyard.mod","version":1,"id":"one","game_versions":"1"}"#,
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

//! The player's settings file (`marionette.settings`, version 1; decision 0610):
//! `{"format", "version", "values": {key: value}}`. Only values that differ from their default
//! are written, so a game that changes a default reaches players who never touched it. A key
//! the file has but the game does not know is kept as written and not used (a later game
//! version may know it). A value that does not fit its key is replaced by the default, with
//! one note.

use crate::codes;
use crate::keys::{self, Key};
use engine_core::{Diagnostic, Errors};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

pub const FORMAT: &str = "marionette.settings";
/// File name of the player's settings in a packaged game's data folder.
pub const FILE_NAME: &str = "settings.json";
/// Largest settings file read (a hand-edited file stays far below it).
const MAX_BYTES: u64 = 64 * 1024;
/// Most notes kept from reading one file.
const MAX_NOTES: usize = 20;

/// Every key's value for one player: the file laid over the defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Built-in keys, then the game's.
    keys: Vec<Key>,
    /// The value of every key in `keys` and of each game bus volume set so far.
    values: BTreeMap<String, Value>,
    /// Keys in the file that no key here takes: written back unchanged.
    kept: Map<String, Value>,
}

impl Settings {
    /// Defaults for the built-in keys and `game` keys.
    pub fn new(game: Vec<Key>) -> Self {
        let mut keys = keys::builtin();
        keys.extend(game);
        let values = keys.iter().map(|k| (k.name.clone(), k.default.clone())).collect();
        Self {
            keys,
            values,
            kept: Map::new(),
        }
    }

    /// Reads the file at `path` over the defaults. A missing file changes nothing; a file that
    /// cannot be read or is not a settings file is ignored with one note; each value that does
    /// not fit its key keeps the default with one note. The notes go to the game's log.
    pub fn read(game: Vec<Key>, path: &Path, shown: &str) -> (Self, Vec<String>) {
        let mut s = Self::new(game);
        let mut notes = Vec::new();
        let v = match load(path, shown) {
            Ok(Some(v)) => v,
            Ok(None) => return (s, notes),
            Err(note) => {
                notes.push(note);
                return (s, notes);
            }
        };
        let Some(values) = v["values"].as_object() else {
            return (s, notes);
        };
        for (name, value) in values {
            match keys::find(&s.keys, name) {
                Some(key) => match key.check(value) {
                    Ok(v) => {
                        s.values.insert(key.name, v);
                    }
                    Err(m) => {
                        if notes.len() < MAX_NOTES {
                            notes.push(format!(
                                "settings: `{name}` in {shown}: {m}; using {}",
                                key.default
                            ));
                        }
                        s.values.insert(key.name, key.default);
                    }
                },
                None => {
                    s.kept.insert(name.clone(), value.clone());
                }
            }
        }
        (s, notes)
    }

    /// The key named `name`, if this game has it.
    pub fn key(&self, name: &str) -> Option<Key> {
        keys::find(&self.keys, name)
    }

    /// The built-in and game keys, in order (game bus volumes not listed).
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// The value of `name` (the default for a bus volume never set; `None` for no such key).
    pub fn get(&self, name: &str) -> Option<Value> {
        self.values
            .get(name)
            .cloned()
            .or_else(|| self.key(name).map(|k| k.default))
    }

    /// Every value, set or default.
    pub fn values(&self) -> &BTreeMap<String, Value> {
        &self.values
    }

    /// A number value (`f64` of the JSON number), or the fallback.
    pub fn number(&self, name: &str, or: f64) -> f64 {
        self.values.get(name).and_then(Value::as_f64).unwrap_or(or)
    }

    /// A text value, or empty.
    pub fn text(&self, name: &str) -> &str {
        self.values.get(name).and_then(Value::as_str).unwrap_or_default()
    }

    /// Sets `name` to `value` in memory. Refused with `settings.unknown_key` or
    /// `settings.bad_value`; returns the key for its number and label.
    pub fn set(&mut self, name: &str, value: &Value) -> Result<Key, Errors> {
        let key = self.key(name).ok_or_else(|| unknown(name))?;
        let v = key.check(value).map_err(|m| bad_value(name, m))?;
        self.values.insert(key.name.clone(), v);
        Ok(key)
    }

    /// [`Settings::set`] from a request's text (`low`, `0.5`, `true`).
    pub fn set_text(&mut self, name: &str, text: &str) -> Result<Key, Errors> {
        let key = self.key(name).ok_or_else(|| unknown(name))?;
        let v = key.parse(text).map_err(|m| bad_value(name, m))?;
        self.values.insert(key.name.clone(), v);
        Ok(key)
    }

    /// The file's text: values that differ from their default, then the kept unknown keys.
    pub fn to_text(&self) -> String {
        let mut values = Map::new();
        for (name, v) in &self.values {
            if self.key(name).is_some_and(|k| &k.default != v) {
                values.insert(name.clone(), v.clone());
            }
        }
        for (name, v) in &self.kept {
            values.entry(name.clone()).or_insert_with(|| v.clone());
        }
        let file = json!({ "format": FORMAT, "version": 1, "values": values });
        serde_json::to_string_pretty(&file).unwrap_or_default() + "\n"
    }

    /// Writes the file whole; the old file is replaced only once the new one is on disk
    /// (decision 0077).
    pub fn write(&self, path: &Path, shown: &str) -> Result<(), Errors> {
        let fail = |e: std::io::Error| -> Errors {
            Diagnostic::error(codes::FILE, format!("cannot write {shown}: {e}"))
                .file(shown)
                .fix("check the folder is writable")
                .into()
        };
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(fail)?;
        }
        // A file this version cannot read (damaged, or from a newer game) is the player's
        // only copy: keep it beside the new one instead of replacing it.
        let keep = load(path, shown).is_err().then(|| damaged_copy(path));
        engine_host::write_replacing(path, self.to_text().as_bytes(), keep.as_deref())
            .map(|_| ())
            .map_err(fail)
    }

    /// The `{setting:<key>}` labels of every value.
    pub fn labels(&self) -> BTreeMap<String, String> {
        self.values
            .iter()
            .map(|(k, v)| (k.clone(), Key::label(v)))
            .collect()
    }
}

/// The settings file at `path` as JSON: `None` when there is no file, `Err` (one note) when
/// it cannot be read or is not a version 1 settings file.
fn load(path: &Path, shown: &str) -> Result<Option<Value>, String> {
    let text = match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(m) if m.len() > MAX_BYTES => {
            return Err(format!(
                "settings: {shown} is over {MAX_BYTES} bytes; using the defaults"
            ));
        }
        _ => std::fs::read_to_string(path)
            .map_err(|e| format!("settings: cannot read {shown} ({e}); using the defaults"))?,
    };
    let mut v: Value = serde_json::from_str(&text)
        .map_err(|e| format!("settings: {shown} is not JSON ({e}); using the defaults"))?;
    // The engine's migration steps for settings files (decision 0696); none exist yet.
    engine_core::migrate::apply(
        engine_core::migrate::FileKind::Settings,
        &mut v,
        engine_core::migrate::ENGINE,
        false,
    );
    if v["format"] != FORMAT || v["version"] != 1 {
        return Err(format!(
            "settings: {shown} is not a version 1 settings file; using the defaults"
        ));
    }
    Ok(Some(v))
}

/// Where a write keeps a file it could not read: `<name>.damaged` beside it.
fn damaged_copy(path: &Path) -> std::path::PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".damaged");
    path.with_file_name(name)
}

fn unknown(name: &str) -> Errors {
    Diagnostic::error(codes::UNKNOWN_KEY, format!("no setting `{name}`"))
        .fix("built-in keys are listed by settings_get; a game's own keys start with `game.` and are declared in marionette.json")
        .into()
}

fn bad_value(name: &str, m: String) -> Errors {
    Diagnostic::error(codes::BAD_VALUE, format!("setting `{name}`: {m}")).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sproutyard-settings-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// A file this version cannot read is kept beside the new one, not overwritten.
    #[test]
    fn a_damaged_file_is_kept_when_settings_are_written() {
        let tmp = engine_host::temp_dir("settings-damaged").expect("temp dir");
        let path = tmp.path().join(FILE_NAME);
        let newer = r#"{"format":"marionette.settings","version":2,"values":{"quality":"low"}}"#;
        std::fs::write(&path, newer).expect("write");
        let (mut s, notes) = Settings::read(Vec::new(), &path, "settings.json");
        assert_eq!(notes.len(), 1, "{notes:?}");
        s.set("quality", &json!("low")).expect("set");
        s.write(&path, "settings.json").expect("first write");
        s.write(&path, "settings.json").expect("second write");
        let kept = std::fs::read_to_string(tmp.path().join("settings.json.damaged")).expect("copy kept");
        assert_eq!(kept, newer);
        assert!(Settings::read(Vec::new(), &path, "settings.json").1.is_empty());
    }

    #[test]
    fn a_bad_value_falls_back_to_its_default_with_one_note() {
        let dir = tmp("bad");
        let path = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            r#"{"format":"marionette.settings","version":1,"values":{
                "quality":"ultra","volume.music":7,"brightness":1.5,"game.later":3}}"#,
        )
        .unwrap();
        let (s, notes) = Settings::read(Vec::new(), &path, "settings.json");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].contains("quality") || notes[1].contains("quality"));
        assert_eq!(s.get("quality").unwrap(), "high");
        assert_eq!(s.get("volume.music").unwrap(), 1.0);
        assert_eq!(s.get("brightness").unwrap(), 1.5);
        // The unknown game key is kept, the bad values are not written back.
        let text = s.to_text();
        assert!(text.contains("game.later") && text.contains("brightness"));
        assert!(!text.contains("ultra") && !text.contains("volume.music"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_write_and_read_back() {
        let dir = tmp("rw");
        let path = dir.join("p").join("settings.json");
        let mut s = Settings::new(Vec::new());
        s.set_text("quality", "low").unwrap();
        s.set("volume.ambience", &json!(0.25)).unwrap();
        assert_eq!(
            s.set("nope", &json!(1)).unwrap_err().0[0].code,
            codes::UNKNOWN_KEY
        );
        assert_eq!(
            s.set_text("render_scale", "9").unwrap_err().0[0].code,
            codes::BAD_VALUE
        );
        s.write(&path, "settings.json").unwrap();
        let (back, notes) = Settings::read(Vec::new(), &path, "settings.json");
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(back, s);
        // A missing file is the defaults, silently; a broken one the defaults with a note.
        let (none, notes) = Settings::read(Vec::new(), &dir.join("missing.json"), "m");
        assert!(notes.is_empty() && none.get("quality").unwrap() == "high");
        std::fs::write(&path, "{ not json").unwrap();
        let (_, notes) = Settings::read(Vec::new(), &path, "settings.json");
        assert_eq!(notes.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

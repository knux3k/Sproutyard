//! The person's studio choices kept between runs: theme and live edits. They live in their
//! own small file beside the engine's per-user config (`%APPDATA%\marionette\studio.json` on
//! Windows, `~/.config/marionette/studio.json` elsewhere), so the studio never rewrites the
//! engine config that holds approvals and key locations.
//!
//! Ownership: [`Settings`] is two plain flags, copied by value.

use marionette_core::{Diagnostic, Errors};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub dark: bool,
    pub live: bool,
}

impl Default for Settings {
    /// Dark theme and live edits (the owner's choices).
    fn default() -> Self {
        Self {
            dark: true,
            live: true,
        }
    }
}

/// Where the settings file goes; `None` when the machine has no config folder.
pub fn path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }?;
    Some(marionette_core::brand::user_dir(&base).join("studio.json"))
}

/// Reads the file; a missing, unreadable or broken file gives the defaults, and a missing
/// key keeps its default (a settings file must never stop the studio from opening).
pub fn load(file: &Path) -> Settings {
    let d = Settings::default();
    let Ok(text) = std::fs::read_to_string(file) else {
        return d;
    };
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    Settings {
        dark: v["dark"].as_bool().unwrap_or(d.dark),
        live: v["live"].as_bool().unwrap_or(d.live),
    }
}

/// Writes the file whole (replaced in one step, so a crash leaves the old or the new one).
pub fn save(file: &Path, s: Settings) -> Result<(), Errors> {
    let err = |e: String| Errors::from(Diagnostic::error("E_IO", format!("{}: {e}", file.display())));
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| err(e.to_string()))?;
    }
    let text = json!({ "dark": s.dark, "live": s.live }).to_string() + "\n";
    marionette_host::write_replacing(file, text.as_bytes(), None)
        .map(|_| ())
        .map_err(|e| err(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_broken_files_give_the_defaults_and_saved_choices_come_back() {
        let dir = marionette_host::temp_dir("studio-settings").unwrap();
        let file = dir.path().join("marionette").join("studio.json");
        assert_eq!(load(&file), Settings::default());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{not json").unwrap();
        assert_eq!(load(&file), Settings::default());
        std::fs::write(&file, r#"{"live": false}"#).unwrap();
        assert_eq!(
            load(&file),
            Settings {
                dark: true,
                live: false
            }
        );
        save(
            &file,
            Settings {
                dark: false,
                live: true,
            },
        )
        .unwrap();
        assert_eq!(
            load(&file),
            Settings {
                dark: false,
                live: true
            }
        );
    }
}

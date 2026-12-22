//! A game's string tables (decision 0680): the folder and base language from `marionette.json`
//! (`"strings": {"dir": "strings", "base": "en"}`, both optional), every
//! `<dir>/*.strings.json` in it, and the [`Translations`] a player's language draws with.
//!
//! Ownership: [`Library`] owns every parsed [`Table`]; [`Library::translations`] copies the
//! texts of two of them (the player's language over the base) into a new [`Translations`],
//! which the host hands to the world. The copy is made once per language change, never per
//! frame.

use crate::codes;
use crate::table::{SUFFIX, Table, language_tag};
use engine_core::strings::{Message, PluralRule, Translations};
use engine_core::{Diagnostic, Errors};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The folder of the tables when `marionette.json` names none.
pub const DEFAULT_DIR: &str = "strings";
/// The base language when `marionette.json` names none.
pub const DEFAULT_BASE: &str = "en";
/// Most tables (languages) a game has.
pub const MAX_TABLES: usize = 64;
/// Largest table file read, in bytes.
pub const MAX_FILE: u64 = 8 * 1024 * 1024;

/// Where a game keeps its tables.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// The folder, relative to the project.
    pub dir: String,
    /// The language every key is written in first.
    pub base: String,
    /// Whether screen UI mirrors for a language written right to left (decision 0682);
    /// `"mirror": false` keeps every node where the scene puts it.
    pub mirror: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            dir: DEFAULT_DIR.into(),
            base: DEFAULT_BASE.into(),
            mirror: true,
        }
    }
}

impl Config {
    /// The `strings` object of the `marionette.json` in `project` (defaults without one).
    pub fn of_project(project: &Path) -> Result<Config, Errors> {
        let mut c = Config::default();
        let Ok(text) = engine_host::files::read_to_string(&project.join("marionette.json")) else {
            return Ok(c);
        };
        // A broken project file is reported where the game itself is read.
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            return Ok(c);
        };
        let Some(s) = v.get("strings") else { return Ok(c) };
        let bad = |m: String| -> Errors {
            Diagnostic::error(codes::BAD_CONFIG, m)
                .file("marionette.json")
                .fix("\"strings\": {\"dir\": \"strings\", \"base\": \"en\"}")
                .into()
        };
        let Some(o) = s.as_object() else {
            return Err(bad("`strings` is not an object".into()));
        };
        for (k, v) in o {
            match (k.as_str(), v.as_str()) {
                ("dir", Some(d)) if safe_dir(d) => c.dir = d.to_string(),
                ("base", Some(b)) if language_tag(b) => c.base = b.to_string(),
                ("mirror", None) if v.is_boolean() => c.mirror = v.as_bool().unwrap_or(true),
                _ => {
                    return Err(bad(format!(
                        "`strings.{k}` is not a folder in the project, a language tag or (mirror) true or false"
                    )));
                }
            }
        }
        Ok(c)
    }
}

/// A relative folder inside the project: no `..`, no root, no drive.
fn safe_dir(d: &str) -> bool {
    !d.is_empty()
        && !d.starts_with('/')
        && !d.starts_with('\\')
        && !d.contains(':')
        && d.split(['/', '\\']).all(|p| p != "..")
}

/// Every table of a game.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    pub config: Config,
    /// Sorted by language.
    pub tables: Vec<Table>,
    /// The file of each table, relative to the project, in the same order.
    pub files: Vec<String>,
}

impl Library {
    /// The tables of the game in `project`. No folder: an empty library (the game has none).
    pub fn open(project: &Path) -> Result<Library, Errors> {
        let config = Config::of_project(project)?;
        let dir = project.join(&config.dir);
        // Sorted, and also from a packed game's pack and the mods laid over it.
        let paths: Vec<PathBuf> = engine_host::files::list(&dir)
            .into_iter()
            .filter(|n| n.ends_with(SUFFIX))
            .map(|n| dir.join(n))
            .collect();
        if paths.len() > MAX_TABLES {
            return Err(Diagnostic::error(
                codes::BAD_FILE,
                format!("{} tables in {}; at most {MAX_TABLES}", paths.len(), config.dir),
            )
            .into());
        }
        let mut lib = Library {
            config,
            ..Library::default()
        };
        for p in paths {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let shown = format!("{}/{name}", lib.config.dir);
            let read = engine_host::files::size(&p)
                .ok()
                .filter(|n| *n <= MAX_FILE)
                .and_then(|_| engine_host::files::read_to_string(&p).ok());
            let Some(text) = read else {
                return Err(Diagnostic::error(
                    codes::BAD_FILE,
                    format!("cannot read {shown}, or it is larger than {MAX_FILE} bytes"),
                )
                .file(shown)
                .into());
            };
            let table = Table::parse(&text, &shown)?;
            if name != format!("{}{SUFFIX}", table.language) {
                return Err(Diagnostic::error(
                    codes::BAD_FILE,
                    format!("{shown} holds language `{}`", table.language),
                )
                .file(shown)
                .fix(format!("name the file {}{SUFFIX}", table.language))
                .into());
            }
            lib.files.push(shown);
            lib.tables.push(table);
        }
        Ok(lib)
    }

    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    pub fn table(&self, language: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.language == language)
    }

    pub fn base(&self) -> Option<&Table> {
        self.table(&self.config.base)
    }

    /// The table drawn for a player's language: the exact tag, else its primary subtag
    /// (`fr-CA` draws `fr`), else the base. `None` for the empty language and when nothing
    /// matches.
    pub fn pick(&self, language: &str) -> Option<&Table> {
        if language.is_empty() {
            return None;
        }
        self.table(language).or_else(|| {
            let primary = language.split('-').next().unwrap_or(language);
            self.table(primary)
        })
    }

    /// The texts for a player's `language` (empty: the base language): its own entries over the
    /// base's, each with its language's plural rule. A key in neither table is drawn as
    /// `[key]` by the resolver.
    pub fn translations(&self, language: &str) -> Translations {
        let base = self.base();
        let own = self.pick(language);
        let language = own.or(base).map_or_else(String::new, |t| t.language.clone());
        let mut t = Translations {
            mirror: self.config.mirror && engine_core::strings::right_to_left(&language),
            language,
            ..Translations::default()
        };
        for table in [base, own].into_iter().flatten() {
            let rule = PluralRule::of(&table.language);
            for (key, e) in &table.entries {
                // An empty text (a key `l10n_extract` added and nobody wrote) falls back.
                if e.text.is_empty() && e.forms.is_empty() {
                    continue;
                }
                t.messages.insert(
                    key.clone(),
                    Message {
                        text: e.text.clone(),
                        count: e.count.clone(),
                        forms: e.forms.clone(),
                        rule,
                    },
                );
            }
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }

    #[test]
    fn a_packed_games_tables_are_found() {
        let dir = engine_host::temp_dir("l10n-packed").unwrap();
        let table = |lang: &str| {
            format!(
                r#"{{"format":"marionette.strings","version":1,"language":"{lang}","strings":{{"a":"{lang}"}}}}"#
            )
        };
        let mut pack = engine_host::pack::Writer::new();
        for lang in ["fr", "en"] {
            pack.file(&format!("strings/{lang}.strings.json"), table(lang).into_bytes())
                .unwrap();
        }
        assert!(Library::open(dir.path()).unwrap().tables.is_empty());
        engine_host::files::mount_memory(dir.path(), "l10n-packed", pack.to_bytes(false)).unwrap();
        let lib = Library::open(dir.path()).unwrap();
        engine_host::files::unmount(dir.path());
        assert_eq!(lib.files, ["strings/en.strings.json", "strings/fr.strings.json"]);
    }

    #[test]
    fn the_players_language_falls_back_to_the_base_then_the_key() {
        let p = std::env::temp_dir().join(format!("sproutyard-l10n-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        write(&p, "marionette.json", r#"{"strings":{"dir":"text","base":"en"}}"#);
        let t = |lang: &str, body: &str| {
            format!(r#"{{"format":"marionette.strings","version":1,"language":"{lang}","strings":{body}}}"#)
        };
        write(
            &p.join("text"),
            "en.strings.json",
            &t("en", r#"{"a":"Start","b":"Quit","c":"Back"}"#),
        );
        write(
            &p.join("text"),
            "fr.strings.json",
            &t("fr", r#"{"a":"Commencer","c":""}"#),
        );
        let lib = Library::open(&p).unwrap();
        assert_eq!(lib.files, ["text/en.strings.json", "text/fr.strings.json"]);
        let fr = lib.translations("fr-CA");
        assert_eq!(fr.language, "fr");
        assert_eq!(fr.messages["a"].text, "Commencer");
        assert_eq!(fr.messages["b"].text, "Quit", "missing: the base");
        assert_eq!(fr.messages["c"].text, "Back", "empty: the base");
        assert_eq!(fr.messages["a"].rule, PluralRule::ZeroOneIsOne);
        assert_eq!(fr.messages["b"].rule, PluralRule::OneOther);
        assert_eq!(lib.translations("").language, "en");
        assert_eq!(lib.translations("de").messages["a"].text, "Start");

        // A table whose language does not match its name is refused with its file.
        write(&p.join("text"), "de.strings.json", &t("fr", "{}"));
        let e = Library::open(&p).unwrap_err();
        assert_eq!(e.0[0].file.as_deref(), Some("text/de.strings.json"));
        // A folder outside the project is refused.
        write(&p, "marionette.json", r#"{"strings":{"dir":"../x"}}"#);
        assert_eq!(Library::open(&p).unwrap_err().0[0].code, codes::BAD_CONFIG);
        let _ = std::fs::remove_dir_all(&p);
    }
}

//! One string table file (`<language>.strings.json`, format `marionette.strings`, version 1;
//! decision 0680): key to text for one language.
//!
//! ```json
//! { "format": "marionette.strings", "version": 1, "language": "fr",
//!   "strings": {
//!     "menu.start": "Commencer",
//!     "hud.coins": { "count": "n", "forms": { "one": "{n} pièce", "other": "{n} pièces" },
//!                    "note": "coins held, top left", "max_chars": 14 } } }
//! ```
//!
//! An entry is a text, or an object with `text` or `forms` (by plural category, `other`
//! required), the placeholder `count` that picks the form, a `note` for the translator, a
//! length hint `max_chars` and `draft` (a machine draft no person has read). Ownership: a
//! [`Table`] owns its entries in one ordered map, so a file written back is in key order and
//! a diff shows only what changed.

use crate::codes;
use engine_core::strings::{Plural, placeholder_name};
use engine_core::{Diagnostic, Errors};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const FORMAT: &str = "marionette.strings";
pub const VERSION: u64 = 1;
/// The file name ending of a table.
pub const SUFFIX: &str = ".strings.json";
/// Most entries in one table.
pub const MAX_ENTRIES: usize = 20_000;
/// Most bytes of one text, a note or a key.
pub const MAX_TEXT: usize = 4096;
pub const MAX_KEY: usize = 128;

/// One entry of a table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    /// The text, or the `other` form of a counted text.
    pub text: String,
    /// The placeholder that picks the form; empty for one form.
    pub count: String,
    /// Every form by category, `other` among them, for a counted text.
    pub forms: Vec<(Plural, String)>,
    pub note: String,
    /// Most characters the text should take (0: no hint). Read from the base table.
    pub max_chars: u32,
    /// Drafted by a machine and not yet read by a person.
    pub draft: bool,
}

impl Entry {
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.to_string(),
            ..Self::default()
        }
    }

    /// Every text of the entry: the forms of a counted one, else the one text.
    pub fn texts(&self) -> Vec<&str> {
        if self.forms.is_empty() {
            vec![self.text.as_str()]
        } else {
            self.forms.iter().map(|(_, t)| t.as_str()).collect()
        }
    }
}

/// The object form of an entry as written in the file.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct EntryFile {
    #[serde(default)]
    text: String,
    #[serde(default)]
    count: String,
    #[serde(default)]
    forms: BTreeMap<String, String>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    max_chars: u32,
    #[serde(default)]
    draft: bool,
}

/// One language's table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub language: String,
    pub entries: BTreeMap<String, Entry>,
}

/// True for a key: letters, digits, `.`, `_` and `-`, at most [`MAX_KEY`] bytes.
pub fn key_name(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_KEY
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// True for a language tag: letters, digits and `-`, starting with a letter, 2 to 16 bytes.
pub fn language_tag(tag: &str) -> bool {
    (2..=16).contains(&tag.len())
        && tag.as_bytes()[0].is_ascii_alphabetic()
        && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl Table {
    pub fn new(language: &str) -> Self {
        Self {
            language: language.to_string(),
            entries: BTreeMap::new(),
        }
    }

    /// Reads a table from its text; `shown` names the file in errors.
    pub fn parse(text: &str, shown: &str) -> Result<Table, Errors> {
        let bad = |msg: String| -> Errors {
            Diagnostic::error(codes::BAD_FILE, msg)
                .file(shown)
                .fix(format!(
                    "a table is {{\"format\": \"{FORMAT}\", \"version\": 1, \"language\": \"fr\", \"strings\": {{\"key\": \"text\"}}}}"
                ))
                .into()
        };
        let v: Value = serde_json::from_str(text).map_err(|e| bad(format!("not JSON: {e}")))?;
        if v.get("format").and_then(Value::as_str) != Some(FORMAT) {
            return Err(bad(format!("`format` is not \"{FORMAT}\"")));
        }
        if v.get("version").and_then(Value::as_u64) != Some(VERSION) {
            return Err(bad(format!("`version` is not {VERSION}")));
        }
        let language = v.get("language").and_then(Value::as_str).unwrap_or("");
        if !language_tag(language) {
            return Err(bad(format!(
                "`language` \"{language}\" is not a language tag such as en, fr or pt-BR"
            )));
        }
        if let Value::Object(o) = &v
            && let Some(k) = o
                .keys()
                .find(|k| !["format", "version", "language", "strings"].contains(&k.as_str()))
        {
            return Err(bad(format!("unknown field `{k}`")));
        }
        let Some(strings) = v.get("strings").and_then(Value::as_object) else {
            return Err(bad("`strings` is not an object of key to text".into()));
        };
        if strings.len() > MAX_ENTRIES {
            return Err(bad(format!("{} entries; at most {MAX_ENTRIES}", strings.len())));
        }
        let mut table = Table::new(language);
        for (key, value) in strings {
            let entry = parse_entry(key, value).map_err(|m| bad(format!("`{key}`: {m}")))?;
            table.entries.insert(key.clone(), entry);
        }
        Ok(table)
    }

    /// The file's text: fields in a fixed order, keys sorted, forms in category order,
    /// two-space indents, a final line break. A table read and written back is the same bytes.
    pub fn to_text(&self) -> String {
        let file = FileOut {
            format: FORMAT,
            version: VERSION,
            language: &self.language,
            strings: self
                .entries
                .iter()
                .map(|(k, e)| (k.as_str(), EntryOut(e)))
                .collect(),
        };
        // Serialising strings, numbers and maps of them cannot fail.
        let mut text = serde_json::to_string_pretty(&file).unwrap_or_default();
        text.push('\n');
        text
    }
}

/// The file as written: borrowed from the [`Table`], so writing copies no text.
#[derive(Serialize)]
struct FileOut<'a> {
    format: &'static str,
    version: u64,
    language: &'a str,
    strings: BTreeMap<&'a str, EntryOut<'a>>,
}

/// An entry as written: a plain text when it has nothing else, else an object.
struct EntryOut<'a>(&'a Entry);

impl Serialize for EntryOut<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let e = self.0;
        if e.forms.is_empty() && e.note.is_empty() && e.max_chars == 0 && !e.draft {
            return s.serialize_str(&e.text);
        }
        let mut m = s.serialize_map(None)?;
        if e.forms.is_empty() {
            m.serialize_entry("text", &e.text)?;
        } else {
            m.serialize_entry("count", &e.count)?;
            m.serialize_entry("forms", &FormsOut(&e.forms))?;
        }
        if !e.note.is_empty() {
            m.serialize_entry("note", &e.note)?;
        }
        if e.max_chars > 0 {
            m.serialize_entry("max_chars", &e.max_chars)?;
        }
        if e.draft {
            m.serialize_entry("draft", &true)?;
        }
        m.end()
    }
}

/// Plural forms in category order (one before few before other), as a person reads them.
struct FormsOut<'a>(&'a [(Plural, String)]);

impl Serialize for FormsOut<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(Some(self.0.len()))?;
        for (p, t) in self.0 {
            m.serialize_entry(p.name(), t)?;
        }
        m.end()
    }
}

fn parse_entry(key: &str, value: &Value) -> Result<Entry, String> {
    if !key_name(key) {
        return Err("keys are letters, digits, `.`, `_` and `-`, at most 128 bytes".into());
    }
    let e = match value {
        Value::String(s) => Entry::plain(s),
        Value::Object(_) => {
            let f = EntryFile::deserialize(value).map_err(|e| e.to_string())?;
            let mut forms = Vec::with_capacity(f.forms.len());
            for (name, text) in f.forms {
                let p = Plural::parse(&name)
                    .ok_or_else(|| format!("form `{name}` is not zero, one, two, few, many or other"))?;
                forms.push((p, text));
            }
            forms.sort_by_key(|(p, _)| *p);
            let text = if forms.is_empty() {
                f.text
            } else {
                if !f.text.is_empty() {
                    return Err("give `text` or `forms`, not both".into());
                }
                forms
                    .iter()
                    .find(|(p, _)| *p == Plural::Other)
                    .map(|(_, t)| t.clone())
                    .ok_or("`forms` needs an `other` form")?
            };
            if forms.is_empty() != f.count.is_empty() {
                return Err(
                    "`count` names the placeholder that picks one of `forms`: give both or neither".into(),
                );
            }
            if !f.count.is_empty() && !placeholder_name(&f.count) {
                return Err(format!("`count` \"{}\" is not a placeholder name", f.count));
            }
            Entry {
                text,
                count: f.count,
                forms,
                note: f.note,
                max_chars: f.max_chars,
                draft: f.draft,
            }
        }
        _ => return Err("an entry is a text or an object with `text` or `forms`".into()),
    };
    let long = e
        .texts()
        .into_iter()
        .chain([e.note.as_str()])
        .any(|t| t.len() > MAX_TEXT);
    if long {
        return Err(format!("a text or note is longer than {MAX_TEXT} bytes"));
    }
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FR: &str = r#"{
  "format": "marionette.strings",
  "version": 1,
  "language": "fr",
  "strings": {
    "hud.coins": {
      "count": "n",
      "forms": {
        "one": "{n} pièce",
        "other": "{n} pièces"
      },
      "note": "coins held",
      "max_chars": 14
    },
    "menu.start": "Commencer"
  }
}
"#;

    #[test]
    fn a_table_reads_and_writes_back_the_same_bytes() {
        let t = Table::parse(FR, "fr.strings.json").unwrap();
        assert_eq!(t.language, "fr");
        let c = &t.entries["hud.coins"];
        assert_eq!(
            (c.text.as_str(), c.count.as_str(), c.max_chars),
            ("{n} pièces", "n", 14)
        );
        assert_eq!(c.forms[0], (Plural::One, "{n} pièce".to_string()));
        assert_eq!(t.to_text(), FR);
    }

    #[test]
    fn bad_tables_name_their_file_and_problem() {
        for (text, needle) in [
            ("{", "not JSON"),
            (
                r#"{"format":"x","version":1,"language":"fr","strings":{}}"#,
                "format",
            ),
            (
                r#"{"format":"marionette.strings","version":2,"language":"fr","strings":{}}"#,
                "version",
            ),
            (
                r#"{"format":"marionette.strings","version":1,"language":"f r","strings":{}}"#,
                "language",
            ),
            (
                r#"{"format":"marionette.strings","version":1,"language":"fr","strings":{"a b":"x"}}"#,
                "keys are",
            ),
            (
                r#"{"format":"marionette.strings","version":1,"language":"fr","strings":{"a":{"forms":{"one":"x"},"count":"n"}}}"#,
                "other",
            ),
            (
                r#"{"format":"marionette.strings","version":1,"language":"fr","strings":{"a":{"forms":{"other":"x"}}}}"#,
                "count",
            ),
            (
                r#"{"format":"marionette.strings","version":1,"language":"fr","strings":{"a":{"txt":"x"}}}"#,
                "unknown field",
            ),
            (
                r#"{"format":"marionette.strings","version":1,"language":"fr","strings":{},"extra":1}"#,
                "unknown field",
            ),
        ] {
            let e = Table::parse(text, "fr.strings.json").unwrap_err();
            assert_eq!(e.0[0].code, codes::BAD_FILE);
            assert_eq!(e.0[0].file.as_deref(), Some("fr.strings.json"));
            assert!(e.0[0].message.contains(needle), "{text}: {}", e.0[0].message);
        }
    }
}

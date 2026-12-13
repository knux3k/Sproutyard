//! The table half of `l10n_check` (decision 0681): what can be told from the tables alone.
//! The half that needs the scenes (does each text fit its node, does every character exist in
//! the fonts) is in the agent operation, which lays the scenes out.
//!
//! Each finding has a stable code:
//! - `l10n.no_base`: the base language has no table.
//! - `l10n.missing_key`: a language lacks a key of the base.
//! - `l10n.extra_key`: a language has a key the base does not (a warning).
//! - `l10n.empty`: a text is empty.
//! - `l10n.placeholder`: a text's placeholders differ from the base's.
//! - `l10n.plural_forms`: a counted text lacks a form its language needs, or is counted where
//!   the base is not (or the other way round).
//! - `l10n.length_hint`: a text is longer than the base entry's `max_chars`.

use crate::library::Library;
use crate::table::Entry;
use engine_core::strings::{PluralRule, placeholders};
use serde::Serialize;
use std::collections::BTreeSet;

pub const NO_BASE: &str = "l10n.no_base";
pub const MISSING_KEY: &str = "l10n.missing_key";
pub const EXTRA_KEY: &str = "l10n.extra_key";
pub const EMPTY: &str = "l10n.empty";
pub const PLACEHOLDER: &str = "l10n.placeholder";
pub const PLURAL_FORMS: &str = "l10n.plural_forms";
pub const LENGTH_HINT: &str = "l10n.length_hint";

/// One problem in the tables.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    pub code: &'static str,
    /// True for a warning: the game still draws something sensible.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub warning: bool,
    pub language: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    pub message: String,
}

impl Finding {
    pub fn error(code: &'static str, language: &str, key: &str, message: String) -> Self {
        Self {
            code,
            warning: false,
            language: language.to_string(),
            key: key.to_string(),
            message,
        }
    }
}

/// The set of placeholder names across every text of an entry.
fn names(e: &Entry) -> BTreeSet<&str> {
    e.texts().into_iter().flat_map(placeholders).collect()
}

/// Every table problem of `lib`, base first, then each language in order.
pub fn check_tables(lib: &Library) -> Vec<Finding> {
    let mut out = Vec::new();
    let Some(base) = lib.base() else {
        if !lib.is_empty() {
            out.push(Finding::error(
                NO_BASE,
                &lib.config.base,
                "",
                format!("no table for the base language `{}`", lib.config.base),
            ));
        }
        return out;
    };
    for table in &lib.tables {
        let lang = table.language.as_str();
        let rule = PluralRule::of(lang);
        for (key, e) in &table.entries {
            if e.texts().iter().any(|t| t.is_empty()) {
                out.push(Finding::error(
                    EMPTY,
                    lang,
                    key,
                    format!("`{key}` has an empty text"),
                ));
            }
            if !e.forms.is_empty() {
                let lacking: Vec<&str> = rule
                    .categories()
                    .iter()
                    .filter(|c| !e.forms.iter().any(|(p, _)| p == *c))
                    .map(|c| c.name())
                    .collect();
                if !lacking.is_empty() {
                    out.push(Finding::error(
                        PLURAL_FORMS,
                        lang,
                        key,
                        format!("`{key}` needs the forms {} in `{lang}`", lacking.join(", ")),
                    ));
                }
            }
            let Some(b) = base.entries.get(key) else {
                out.push(Finding {
                    warning: true,
                    ..Finding::error(
                        EXTRA_KEY,
                        lang,
                        key,
                        format!("`{key}` is not in the base table `{}`", base.language),
                    )
                });
                continue;
            };
            if table.language == base.language {
                continue;
            }
            if b.count != e.count {
                out.push(Finding::error(
                    PLURAL_FORMS,
                    lang,
                    key,
                    format!(
                        "`{key}` is counted by `{}` in the base and by `{}` here",
                        b.count, e.count
                    ),
                ));
            }
            let (want, got) = (names(b), names(e));
            if want != got {
                let list =
                    |s: &BTreeSet<&str>| s.iter().map(|n| format!("{{{n}}}")).collect::<Vec<_>>().join(" ");
                out.push(Finding::error(
                    PLACEHOLDER,
                    lang,
                    key,
                    format!(
                        "`{key}` has placeholders [{}]; the base has [{}]",
                        list(&got),
                        list(&want)
                    ),
                ));
            }
            if b.max_chars > 0
                && let Some(long) = e
                    .texts()
                    .into_iter()
                    .find(|t| t.chars().count() > b.max_chars as usize)
            {
                out.push(Finding::error(
                    LENGTH_HINT,
                    lang,
                    key,
                    format!(
                        "`{key}` is {} characters (\"{long}\"); the hint is {}",
                        long.chars().count(),
                        b.max_chars
                    ),
                ));
            }
        }
        if table.language != base.language {
            for key in base.entries.keys().filter(|k| !table.entries.contains_key(*k)) {
                out.push(Finding::error(
                    MISSING_KEY,
                    lang,
                    key,
                    format!("`{key}` has no `{lang}` text; the base text is drawn"),
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::Table;
    use engine_core::strings::Plural;

    #[test]
    fn each_planted_fault_gives_its_code() {
        let mut en = Table::new("en");
        en.entries.insert("a".into(), Entry::plain("Hello {name}"));
        en.entries.insert(
            "b".into(),
            Entry {
                max_chars: 5,
                ..Entry::plain("Start")
            },
        );
        en.entries.insert(
            "c".into(),
            Entry {
                text: "{n} coins".into(),
                count: "n".into(),
                forms: vec![
                    (Plural::One, "{n} coin".into()),
                    (Plural::Other, "{n} coins".into()),
                ],
                ..Entry::default()
            },
        );
        let mut ru = Table::new("ru");
        ru.entries.insert("a".into(), Entry::plain("Привет {nmae}"));
        ru.entries.insert("b".into(), Entry::plain("Начать игру"));
        ru.entries.insert(
            "c".into(),
            Entry {
                text: "{n} монеты".into(),
                count: "n".into(),
                forms: vec![
                    (Plural::One, "{n} монета".into()),
                    (Plural::Other, "{n} монеты".into()),
                ],
                ..Entry::default()
            },
        );
        ru.entries.insert("z".into(), Entry::plain(""));
        let lib = Library {
            tables: vec![en.clone(), ru],
            ..Library::default()
        };
        let codes: Vec<(&str, String)> = check_tables(&lib).into_iter().map(|f| (f.code, f.key)).collect();
        assert_eq!(
            codes,
            [
                (PLACEHOLDER, "a".to_string()),
                (LENGTH_HINT, "b".into()),
                (PLURAL_FORMS, "c".into()),
                (EMPTY, "z".into()),
                (EXTRA_KEY, "z".into()),
            ]
        );
        // A clean pair has nothing; a language without a key says so.
        let mut fr = Table::new("fr");
        fr.entries.insert("a".into(), Entry::plain("Bonjour {name}"));
        let lib = Library {
            tables: vec![en, fr],
            ..Library::default()
        };
        let codes: Vec<(&str, String)> = check_tables(&lib).into_iter().map(|f| (f.code, f.key)).collect();
        assert_eq!(codes, [(MISSING_KEY, "b".to_string()), (MISSING_KEY, "c".into())]);
    }
}

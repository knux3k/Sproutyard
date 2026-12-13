//! `l10n_translate` (decision 0681): drafts the texts a language lacks through the project's
//! language provider, a batch of entries per request, and marks each as a machine draft.
//!
//! This module builds the requests and reads the replies; the caller makes the call through
//! the provider layer (spend caps, the ledger, keys set up by a person) and passes it in as
//! `ask`. A plain closure, not a trait object: there is one caller and one test double.
//!
//! A reply is a JSON object of key to text (or to `{"forms": {...}}` for a counted text). A
//! drafted text whose placeholders differ from the base is not taken: it is listed as
//! refused and the key stays without a text, so `l10n_check` keeps reporting it.

use crate::table::{Entry, Table};
use engine_core::Errors;
use engine_core::strings::{Plural, PluralRule, placeholders};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// Entries per request.
pub const BATCH: usize = 40;
/// Reply length limit per request, in tokens.
pub const MAX_TOKENS: u32 = 4096;

pub const SYSTEM: &str = "You translate the text of a video game. Reply with one JSON object and nothing else: \
each key of the input mapped to its translation, a string, or for an entry with \"forms\" an object \
{\"forms\": {...}} with exactly the plural categories asked for. Keep every {placeholder} and every \
{token:...} exactly as written. Follow each note and stay within max_chars when one is given.";

/// What a draft run did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drafted {
    /// Keys given a machine draft.
    pub drafted: Vec<String>,
    /// Keys whose draft was not taken, with why.
    pub refused: Vec<(String, String)>,
    pub requests: usize,
}

/// The prompt of one batch: the target language, its plural categories, and each entry.
pub fn prompt(language: &str, base: &Table, keys: &[&str]) -> String {
    let rule = PluralRule::of(language);
    let mut items = Map::new();
    for key in keys {
        let Some(e) = base.entries.get(*key) else { continue };
        let mut o = Map::new();
        if e.forms.is_empty() {
            o.insert("text".into(), Value::from(e.text.as_str()));
        } else {
            let forms: Map<String, Value> = e
                .forms
                .iter()
                .map(|(p, t)| (p.name().to_string(), Value::from(t.as_str())))
                .collect();
            o.insert("forms".into(), Value::Object(forms));
            let want: Vec<Value> = rule.categories().iter().map(|c| Value::from(c.name())).collect();
            o.insert("answer_forms".into(), Value::Array(want));
        }
        if !e.note.is_empty() {
            o.insert("note".into(), Value::from(e.note.as_str()));
        }
        if e.max_chars > 0 {
            o.insert("max_chars".into(), Value::from(e.max_chars));
        }
        items.insert((*key).to_string(), Value::Object(o));
    }
    format!(
        "Translate from `{}` to `{language}`.\n{}",
        base.language,
        Value::Object(items)
    )
}

fn names(texts: &[&str]) -> BTreeSet<String> {
    texts
        .iter()
        .flat_map(|t| placeholders(t))
        .map(str::to_string)
        .collect()
}

/// The JSON object inside a reply (a model may wrap it in a code fence or a sentence).
fn object_in(reply: &str) -> Option<Map<String, Value>> {
    let (start, end) = (reply.find('{')?, reply.rfind('}')?);
    match serde_json::from_str(reply.get(start..=end)?) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    }
}

/// Reads one reply into `target`: each answered key of `keys` becomes a draft entry.
pub fn take_reply(reply: &str, base: &Table, keys: &[&str], target: &mut Table, out: &mut Drafted) {
    let rule = PluralRule::of(&target.language);
    let Some(answers) = object_in(reply) else {
        for k in keys {
            out.refused
                .push(((*k).to_string(), "the reply held no JSON object".into()));
        }
        return;
    };
    for key in keys {
        let Some(src) = base.entries.get(*key) else {
            continue;
        };
        let refuse = |why: &str| ((*key).to_string(), why.to_string());
        let entry = match (answers.get(*key), src.forms.is_empty()) {
            (Some(Value::String(t)), true) => Entry::plain(t),
            (Some(Value::Object(o)), false) => {
                let mut forms = Vec::new();
                for c in rule.categories() {
                    match o
                        .get("forms")
                        .and_then(|f| f.get(c.name()))
                        .and_then(Value::as_str)
                    {
                        Some(t) => forms.push((*c, t.to_string())),
                        None => break,
                    }
                }
                if forms.len() != rule.categories().len() {
                    out.refused.push(refuse("a plural form is missing"));
                    continue;
                }
                let other = forms
                    .iter()
                    .find(|(p, _)| *p == Plural::Other)
                    .map(|(_, t)| t.clone())
                    .unwrap_or_default();
                Entry {
                    text: other,
                    count: src.count.clone(),
                    forms,
                    ..Entry::default()
                }
            }
            (None, _) => {
                out.refused.push(refuse("not in the reply"));
                continue;
            }
            _ => {
                out.refused.push(refuse("the answer has the wrong shape"));
                continue;
            }
        };
        if names(&entry.texts()) != names(&src.texts()) {
            out.refused.push(refuse("its placeholders differ from the base"));
            continue;
        }
        target
            .entries
            .insert((*key).to_string(), Entry { draft: true, ..entry });
        out.drafted.push((*key).to_string());
    }
}

/// Drafts every base key `target` lacks (or has empty), [`BATCH`] at a time, at most `limit`
/// keys. `ask(system, prompt)` makes one provider call and returns the reply text.
pub fn draft(
    base: &Table,
    target: &mut Table,
    limit: usize,
    mut ask: impl FnMut(&str, &str) -> Result<String, Errors>,
) -> Result<Drafted, Errors> {
    let todo: Vec<&str> = base
        .entries
        .iter()
        .filter(|(k, e)| !e.text.is_empty() && target.entries.get(*k).is_none_or(|t| t.text.is_empty()))
        .map(|(k, _)| k.as_str())
        .take(limit)
        .collect();
    let mut out = Drafted::default();
    for batch in todo.chunks(BATCH) {
        let reply = ask(SYSTEM, &prompt(&target.language, base, batch))?;
        out.requests += 1;
        take_reply(&reply, base, batch, target, &mut out);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Table {
        let mut en = Table::new("en");
        en.entries.insert("a".into(), Entry::plain("Start"));
        en.entries.insert("b".into(), Entry::plain("Hello {name}"));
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
        en
    }

    #[test]
    fn a_reply_becomes_drafts_and_bad_answers_are_refused() {
        let en = base();
        let mut ru = Table::new("ru");
        let mut prompts = Vec::new();
        let got = draft(&en, &mut ru, 100, |system, p| {
            assert!(system.contains("JSON"));
            prompts.push(p.to_string());
            Ok("Here you are:\n```json\n{\"a\": \"Начать\", \"b\": \"Привет {nmae}\", \
                \"c\": {\"forms\": {\"one\": \"{n} монета\", \"few\": \"{n} монеты\", \"many\": \"{n} монет\", \"other\": \"{n} монеты\"}}}\n```"
                .into())
        })
        .unwrap();
        assert_eq!(got.requests, 1);
        assert!(
            prompts[0].contains("\"answer_forms\":[\"one\",\"few\",\"many\",\"other\"]"),
            "{}",
            prompts[0]
        );
        assert_eq!(got.drafted, ["a", "c"]);
        assert_eq!(got.refused[0].0, "b");
        assert!(ru.entries["a"].draft);
        assert_eq!(ru.entries["c"].forms.len(), 4);
        // A second run asks only for what is still missing.
        let again = draft(&en, &mut ru, 100, |_, p| {
            assert!(p.contains("\"b\"") && !p.contains("\"a\""), "{p}");
            Ok("no".into())
        })
        .unwrap();
        assert_eq!(
            again.refused,
            [("b".to_string(), "the reply held no JSON object".to_string())]
        );
    }
}

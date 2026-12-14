//! Translated text at draw time (decision 0680, roadmap L10N-1): `{t:<key>}` in any UI text is
//! drawn as the player's language's text for that key. Arguments follow the key after `|`:
//! `{t:hud.coins|n={state:coins}}` fills the `{n}` placeholder and picks the plural form by
//! `n`. The text of a translation may itself hold other tokens (`{bind:jump}`), which are
//! resolved after it. A placeholder may name a format, `{n,number}`, `{day,date}` or
//! `{at,time}`, to write its value the way the language does (decision 0683,
//! [`crate::local_format`]).
//!
//! [`Translations`] is filled by the settings host from the game's string tables (crate
//! `engine-l10n`) for the language the player picked. Like the other label sets it differs per
//! machine, so it is never registered, saved or hashed and no system reads it: a scene or
//! script keeps the key, never the text. Without the resource a `{t:..}` token is drawn as
//! written, so a game with no tables draws exactly what it drew before.
//!
//! Ownership: [`Translations`] owns every message as plain `String`s in one ordered map; the
//! resolver borrows it and returns a new `String` for each text it changes.

use bevy_ecs::prelude::*;
use std::collections::BTreeMap;

/// Whether `language` is written right to left (decision 0682): Arabic, Hebrew, Persian,
/// Urdu, Pashto, Sindhi, Uyghur, Yiddish, Dhivehi, Central Kurdish and Syriac, by primary
/// subtag.
pub fn right_to_left(language: &str) -> bool {
    let lower = language.to_ascii_lowercase();
    let primary = lower.split(['-', '_']).next().unwrap_or("");
    matches!(
        primary,
        "ar" | "he" | "iw" | "fa" | "ur" | "ps" | "sd" | "ug" | "yi" | "dv" | "ckb" | "syr"
    )
}

/// The token that opens a translated text.
pub const OPEN: &str = "{t:";
/// Most bytes of resolved text one token may give: a bound for a table entry gone wrong.
const MAX_TEXT: usize = 4096;

/// A plural category (the CLDR names). Integers only: the counts a game shows are whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Plural {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl Plural {
    pub const ALL: [Plural; 6] = [
        Plural::Zero,
        Plural::One,
        Plural::Two,
        Plural::Few,
        Plural::Many,
        Plural::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Plural::Zero => "zero",
            Plural::One => "one",
            Plural::Two => "two",
            Plural::Few => "few",
            Plural::Many => "many",
            Plural::Other => "other",
        }
    }

    pub fn parse(name: &str) -> Option<Plural> {
        Plural::ALL.into_iter().find(|p| p.name() == name)
    }
}

/// How a language picks a plural form for a whole number (decision 0680 names the languages
/// each covers). A plain enum rather than a table of closures: six rules cover the languages
/// named, and a match is what a reviewer can check line by line against CLDR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PluralRule {
    /// 1 is `one`, the rest `other` (English, German, Dutch, Spanish, Italian, ...). Also the
    /// rule for a language the table does not know.
    #[default]
    OneOther,
    /// 0 and 1 are `one` (French, Brazilian Portuguese).
    ZeroOneIsOne,
    /// Russian, Ukrainian, Belarusian: `one` (21, 31, not 11), `few` (2-4, 22-24, not 12-14),
    /// `many` (the rest).
    EastSlavic,
    /// Polish: `one` only for 1, `few` as East Slavic, `many` the rest.
    Polish,
    /// Czech and Slovak: `one` 1, `few` 2 to 4, `other` the rest.
    Czech,
    /// No plural forms (Japanese, Chinese, Korean, Thai, Vietnamese, Indonesian).
    OtherOnly,
}

impl PluralRule {
    /// The rule of a language tag (`fr`, `pt-BR`, `ru`); the primary subtag decides, but for
    /// Portuguese the region does.
    pub fn of(language: &str) -> PluralRule {
        let lower = language.to_ascii_lowercase();
        let primary = lower.split(['-', '_']).next().unwrap_or("");
        match primary {
            "fr" => PluralRule::ZeroOneIsOne,
            "pt" if lower == "pt-br" || lower == "pt_br" || lower == "pt" => PluralRule::ZeroOneIsOne,
            "ru" | "uk" | "be" => PluralRule::EastSlavic,
            "pl" => PluralRule::Polish,
            "cs" | "sk" => PluralRule::Czech,
            "ja" | "zh" | "ko" | "th" | "vi" | "id" | "ms" => PluralRule::OtherOnly,
            _ => PluralRule::OneOther,
        }
    }

    /// The categories a counted text in this language needs, in [`Plural::ALL`] order.
    pub fn categories(self) -> &'static [Plural] {
        match self {
            PluralRule::OneOther | PluralRule::ZeroOneIsOne => &[Plural::One, Plural::Other],
            PluralRule::EastSlavic | PluralRule::Polish => {
                &[Plural::One, Plural::Few, Plural::Many, Plural::Other]
            }
            PluralRule::Czech => &[Plural::One, Plural::Few, Plural::Other],
            PluralRule::OtherOnly => &[Plural::Other],
        }
    }

    /// The category of `n`. A number that is not whole is `other` in every rule here.
    pub fn select(self, n: f64) -> Plural {
        if n.fract() != 0.0 || !n.is_finite() {
            return Plural::Other;
        }
        // Whole and finite: the magnitude as an integer is exact up to 2^53, far past a count.
        let i = n.abs().min(9.0e15) as u64;
        let (m10, m100) = (i % 10, i % 100);
        let few = (2..=4).contains(&m10) && !(12..=14).contains(&m100);
        match self {
            PluralRule::OneOther => {
                if i == 1 {
                    Plural::One
                } else {
                    Plural::Other
                }
            }
            PluralRule::ZeroOneIsOne => {
                if i <= 1 {
                    Plural::One
                } else {
                    Plural::Other
                }
            }
            PluralRule::EastSlavic => {
                if m10 == 1 && m100 != 11 {
                    Plural::One
                } else if few {
                    Plural::Few
                } else {
                    Plural::Many
                }
            }
            PluralRule::Polish => {
                if i == 1 {
                    Plural::One
                } else if few {
                    Plural::Few
                } else {
                    Plural::Many
                }
            }
            PluralRule::Czech => match i {
                1 => Plural::One,
                2..=4 => Plural::Few,
                _ => Plural::Other,
            },
            PluralRule::OtherOnly => Plural::Other,
        }
    }
}

/// One translated text.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Message {
    /// The text, or the `other` form of a counted text.
    pub text: String,
    /// The placeholder whose number picks the form; empty for a text with one form.
    pub count: String,
    /// The forms of a counted text by category.
    pub forms: Vec<(Plural, String)>,
    /// The rule of the language this message came from (the base language's for a fallback).
    pub rule: PluralRule,
}

impl Message {
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.to_string(),
            ..Self::default()
        }
    }

    /// The text for the arguments: the form `count` picks, else `text`.
    fn form(&self, args: &[(&str, String)]) -> &str {
        if self.count.is_empty() {
            return &self.text;
        }
        let n = args
            .iter()
            .find(|(name, _)| *name == self.count)
            .and_then(|(_, v)| v.trim().parse::<f64>().ok());
        let Some(n) = n else { return &self.text };
        let want = self.rule.select(n);
        self.forms
            .iter()
            .find(|(p, _)| *p == want)
            .map_or(self.text.as_str(), |(_, t)| t.as_str())
    }
}

/// The player's language's texts with the base language filled in where it has none
/// (decision 0680). Presentation: filled by the host, never registered, saved or hashed.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Translations {
    /// The language drawn (a tag such as `fr`), for reports.
    pub language: String,
    pub messages: BTreeMap<String, Message>,
    /// Whether screen UI is drawn and hit mirrored left to right (decision 0682): set for a
    /// language written right to left unless the game turned it off.
    pub mirror: bool,
}

impl Translations {
    /// `text` with every `{t:..}` replaced; `rest` resolves the other tokens inside argument
    /// values (`{state:coins}`). `None` when `text` has no `{t:` token.
    pub fn resolve(&self, text: &str, rest: impl Fn(&str) -> String) -> Option<String> {
        if !text.contains(OPEN) {
            return None;
        }
        let mut out = String::with_capacity(text.len());
        let mut tail = text;
        while let Some(start) = tail.find(OPEN) {
            out.push_str(&tail[..start]);
            let after = &tail[start + OPEN.len()..];
            let Some(end) = closing(after) else {
                // No closing brace: the rest is drawn as written.
                out.push_str(&tail[start..]);
                return Some(out);
            };
            self.one(&after[..end], &rest, &mut out);
            tail = &after[end + 1..];
        }
        out.push_str(tail);
        Some(out)
    }

    /// Appends the text of one token body (`key|name=value|...`) to `out`.
    fn one(&self, body: &str, rest: &impl Fn(&str) -> String, out: &mut String) {
        let mut parts = split_top(body);
        let key = parts.next().unwrap_or("").trim();
        let Some(message) = self.messages.get(key) else {
            out.push('[');
            out.push_str(key);
            out.push(']');
            return;
        };
        let args: Vec<(&str, String)> = parts
            .filter_map(|p| p.split_once('='))
            .map(|(n, v)| (n.trim(), rest(v)))
            .collect();
        let before = out.len();
        fill(message.form(&args), &args, &self.language, out);
        if out.len() - before > MAX_TEXT {
            let mut cut = before + MAX_TEXT;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
        }
    }
}

/// Byte index of the `}` that closes a token whose body starts at `s[0]`, counting nested
/// braces.
pub fn closing(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The parts of a token body split at `|` outside nested braces.
pub fn split_top(body: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut cuts = Vec::new();
    for (i, b) in body.bytes().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'|' if depth == 0 => {
                cuts.push(&body[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    cuts.push(&body[start..]);
    cuts.into_iter()
}

/// True for a placeholder name: letters, digits and `_`, not empty.
pub fn placeholder_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A placeholder body: `name`, or `name,format` with a format of [`crate::local_format`].
/// Returns the name and the format (empty for none).
pub fn placeholder(body: &str) -> Option<(&str, &str)> {
    let (name, kind) = match body.split_once(',') {
        Some((n, k)) => (n, k.trim()),
        None => (body, ""),
    };
    (placeholder_name(name) && (kind.is_empty() || crate::local_format::known(kind))).then_some((name, kind))
}

/// The placeholder names in `text` (`{n}`, `{name}`, `{n,number}`), in order, repeats kept.
/// Tokens with a colon (`{bind:jump}`) are not placeholders.
pub fn placeholders(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut tail = text;
    while let Some(start) = tail.find('{') {
        let after = &tail[start + 1..];
        match after
            .find('}')
            .and_then(|end| placeholder(&after[..end]).map(|(n, _)| (n, end)))
        {
            Some((name, end)) => {
                out.push(name);
                tail = &after[end + 1..];
            }
            _ => tail = after,
        }
    }
    out
}

/// Appends `text` to `out` with each `{name}` that has an argument replaced by its value,
/// written as its format asks in `language`.
fn fill(text: &str, args: &[(&str, String)], language: &str, out: &mut String) {
    let mut tail = text;
    while let Some(start) = tail.find('{') {
        out.push_str(&tail[..start]);
        let after = &tail[start + 1..];
        let value = after.find('}').and_then(|end| {
            let (name, kind) = placeholder(&after[..end])?;
            let (_, v) = args.iter().find(|(n, _)| *n == name)?;
            Some((v, kind, end))
        });
        match value {
            Some((v, kind, end)) => {
                match crate::local_format::format(language, kind, v) {
                    Some(formatted) => out.push_str(&formatted),
                    None => out.push_str(v),
                }
                tail = &after[end + 1..];
            }
            None => {
                out.push('{');
                tail = after;
            }
        }
    }
    out.push_str(tail);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Translations {
        let mut t = Translations {
            language: "ru".into(),
            ..Default::default()
        };
        t.messages.insert("menu.start".into(), Message::plain("Начать"));
        t.messages
            .insert("hint".into(), Message::plain("Нажмите {bind:jump}, {name}"));
        t.messages.insert(
            "coins".into(),
            Message {
                text: "{n} монеты".into(),
                count: "n".into(),
                forms: vec![
                    (Plural::One, "{n} монета".into()),
                    (Plural::Few, "{n} монеты".into()),
                    (Plural::Many, "{n} монет".into()),
                    (Plural::Other, "{n} монеты".into()),
                ],
                rule: PluralRule::EastSlavic,
            },
        );
        t
    }

    #[test]
    fn keys_arguments_and_plural_forms_resolve() {
        let t = table();
        let rest = |v: &str| v.replace("{state:coins}", "22");
        assert_eq!(t.resolve("plain", rest), None);
        assert_eq!(t.resolve("> {t:menu.start} <", rest).unwrap(), "> Начать <");
        assert_eq!(t.resolve("{t:coins|n={state:coins}}", rest).unwrap(), "22 монеты");
        for (n, want) in [
            ("1", "1 монета"),
            ("5", "5 монет"),
            ("11", "11 монет"),
            ("21", "21 монета"),
            ("1.5", "1.5 монеты"),
        ] {
            assert_eq!(t.resolve(&format!("{{t:coins|n={n}}}"), rest).unwrap(), want);
        }
        // Other tokens in the text are left for the later passes; an unknown key is bracketed;
        // an unknown placeholder stays as written; an unclosed token is drawn as written.
        assert_eq!(
            t.resolve("{t:hint|name=Ада} {t:gone}", rest).unwrap(),
            "Нажмите {bind:jump}, Ада [gone]"
        );
        assert_eq!(
            t.resolve("{t:hint}", rest).unwrap(),
            "Нажмите {bind:jump}, {name}"
        );
        assert_eq!(t.resolve("a {t:coins|n=2", rest).unwrap(), "a {t:coins|n=2");
    }

    #[test]
    fn plural_rules_follow_cldr_for_whole_numbers() {
        use Plural::*;
        let pick = |r: PluralRule, ns: &[u64]| ns.iter().map(|n| r.select(*n as f64)).collect::<Vec<_>>();
        assert_eq!(pick(PluralRule::OneOther, &[0, 1, 2]), [Other, One, Other]);
        assert_eq!(pick(PluralRule::ZeroOneIsOne, &[0, 1, 2]), [One, One, Other]);
        assert_eq!(
            pick(PluralRule::EastSlavic, &[1, 2, 5, 11, 12, 21, 22, 25, 111, 104]),
            [One, Few, Many, Many, Many, One, Few, Many, Many, Few]
        );
        assert_eq!(
            pick(PluralRule::Polish, &[1, 2, 5, 21, 22]),
            [One, Few, Many, Many, Few]
        );
        assert_eq!(pick(PluralRule::Czech, &[1, 3, 5]), [One, Few, Other]);
        assert_eq!(pick(PluralRule::OtherOnly, &[1]), [Other]);
        assert_eq!(PluralRule::of("ru-RU"), PluralRule::EastSlavic);
        assert_eq!(PluralRule::of("pt-BR"), PluralRule::ZeroOneIsOne);
        assert_eq!(PluralRule::of("pt-PT"), PluralRule::OneOther);
        assert_eq!(PluralRule::of("xx"), PluralRule::OneOther);
    }

    #[test]
    fn placeholders_may_name_a_format_of_the_language() {
        let mut t = table();
        t.messages.insert(
            "score".into(),
            Message::plain("{n,number} очков к {day,date}, {at,time}"),
        );
        assert_eq!(
            t.resolve("{t:score|n=1234567.5|day=2026-12-04|at=21:07}", |v| v.to_string())
                .unwrap(),
            "1\u{a0}234\u{a0}567,5 очков к 04.12.2026, 21:07"
        );
        t.language = "ar".into();
        assert_eq!(
            t.resolve("{t:score|n=12|day=2026-12-04|at=21:07}", |v| v.to_string())
                .unwrap(),
            "١٢ очков к ٤/١٢/٢٠٢٦, ٢١:٠٧"
        );
        assert_eq!(placeholders("{n,number} {d,date} {x,money}"), ["n", "d"]);
        assert!(right_to_left("ar-EG") && right_to_left("he") && !right_to_left("en"));
    }

    #[test]
    fn placeholders_skip_tokens() {
        assert_eq!(
            placeholders("{n} of {total} {bind:jump} {x y} {n}"),
            ["n", "total", "n"]
        );
        assert_eq!(
            split_top("k|n={state:a|00}|m=b").collect::<Vec<_>>(),
            ["k", "n={state:a|00}", "m=b"]
        );
    }
}

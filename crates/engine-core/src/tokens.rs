//! Text tokens resolved at draw time (decision 0510): `{bind:<action>}` in any `UiText` is
//! drawn as the action's current binding, `{setting:<key>}` as a player setting's value
//! (decision 0611) and `{save:<slot>}` or `{save:<slot>.<field>}` as a save slot's entry
//! (decision 0370). The labels come from the host (the player's bindings, the device used last,
//! the player's settings file, the save folder), so they differ per machine: [`BindingLabels`],
//! [`SettingLabels`] and [`SaveLabels`] are never registered, saved or hashed, and no system
//! reads them. [`TextLabels`] draws all three.
//!
//! Two more tokens read the simulation itself, at draw time and never into the state (decision
//! 0528): `{state:<key>}` is a [`GameState`] value and `{c:<entity>.<Component>.<field>}` a number
//! of a component (see [`crate::fields`]). Either takes a number format after `|`:
//! `{state:score|000000}` pads to six digits, `{c:7.Health.value|0.0}` shows one decimal.
//!
//! `{captions}` draws the caption lines that show now (decision 0687, [`crate::captions`]).
//!
//! `{reveal:<permille>|<text>}` as a whole text draws the first part of `<text>` once its own
//! tokens are resolved (a token that stays unresolved is shown whole, never cut): `permille` thousandths of its characters, rounded up. A script types a
//! line out by counting up `permille` in the state, so the count (the simulation) stays the same
//! in every language while the characters shown (the drawing) follow the player's text.
//!
//! `{t:<key>}` draws the player's language's text for a key (decision 0680, [`crate::strings`]).
//! It is resolved first, so a translation may hold the other tokens and its arguments may too:
//! `{t:hud.coins|n={state:coins}}`.

use crate::compose::GameState;
use crate::strings::Translations;
use bevy_ecs::prelude::*;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Prompt text per action, filled by the host when bindings or the device kind change.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct BindingLabels {
    pub labels: BTreeMap<String, String>,
}

/// Each player setting's value as text, filled by the settings host (decision 0611).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct SettingLabels {
    pub labels: BTreeMap<String, String>,
}

/// Each save slot's menu text by `<slot>` and `<slot>.<field>` (`label`, `tick`, `time`,
/// `state`), filled by the save host (decision 0370).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct SaveLabels {
    pub labels: BTreeMap<String, String>,
}

/// The label sets of a world, looked up once for drawing many texts.
#[derive(Clone, Copy, Default)]
pub struct TextLabels<'w> {
    /// The world itself, for `{state:..}` and `{c:..}`.
    pub world: Option<&'w World>,
    pub bind: Option<&'w BindingLabels>,
    pub settings: Option<&'w SettingLabels>,
    pub saves: Option<&'w SaveLabels>,
    /// The player's language's texts for `{t:..}`.
    pub strings: Option<&'w Translations>,
    /// The lines of `{captions}` (decision 0687).
    pub captions: Option<&'w crate::captions::CaptionBoard>,
}

impl<'w> TextLabels<'w> {
    pub fn of(world: &'w World) -> Self {
        Self {
            world: Some(world),
            bind: world.get_resource::<BindingLabels>(),
            settings: world.get_resource::<SettingLabels>(),
            saves: world.get_resource::<SaveLabels>(),
            strings: world.get_resource::<Translations>(),
            captions: world.get_resource::<crate::captions::CaptionBoard>(),
        }
    }

    /// Every `{t:..}` (its arguments resolved by the passes below), then [`resolve_all`], then
    /// every `{save:<slot>}` and `{save:<slot>.<field>}`, then the simulation's `{state:..}` and
    /// `{c:..}`. Borrows when `text` has no token at all.
    pub fn resolve<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if !text.contains('{') {
            return Cow::Borrowed(text);
        }
        let all = self.resolve_tokens(text);
        match reveal(&all) {
            Some(part) => Cow::Owned(part),
            None => all,
        }
    }

    /// [`TextLabels::resolve`] without `{reveal:..}`.
    fn resolve_tokens<'a>(&self, text: &'a str) -> Cow<'a, str> {
        // The caption lines first: they hold `{t:..}` keys of their own.
        if text.contains("{captions}") {
            let text = crate::captions::expand(text, self.captions).into_owned();
            return Cow::Owned(self.resolve_tokens(&text).into_owned());
        }
        let translated = self
            .strings
            .and_then(|s| s.resolve(text, |v| self.resolve_rest(v).into_owned()));
        match translated {
            Some(t) => Cow::Owned(self.resolve_rest(&t).into_owned()),
            None => self.resolve_rest(text),
        }
    }

    /// [`TextLabels::resolve`] without `{t:..}`.
    fn resolve_rest<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if !text.contains('{') {
            return Cow::Borrowed(text);
        }
        let saves = self.saves.map(|l| &l.labels);
        let text = match resolve_all(text, self.bind, self.settings) {
            Cow::Borrowed(t) => replace(t, "{save:", saves),
            Cow::Owned(t) => Cow::Owned(replace(&t, "{save:", saves).into_owned()),
        };
        let Some(world) = self.world else { return text };
        if !text.contains("{state:") && !text.contains("{c:") {
            return text;
        }
        let text = replace_with(&text, "{state:", |key| state_text(world, key));
        let text = replace_with(&text, "{c:", |key| field_text(world, key));
        Cow::Owned(text.into_owned())
    }
}

/// The part `{reveal:<permille>|<text>}` shows: the first `permille` thousandths of `<text>`'s
/// characters, rounded up (1000 or more shows all of it). `None` when `text` is not one whole
/// `{reveal:..}` token. A character is a Unicode scalar, so a mark that joins a letter can
/// show a frame after it.
fn reveal(text: &str) -> Option<String> {
    let body = text.strip_prefix("{reveal:")?.strip_suffix('}')?;
    let (permille, words) = body.split_once('|')?;
    let permille: u64 = permille.parse().ok()?;
    if permille >= 1000 {
        return Some(words.to_string());
    }
    let n = words.chars().count() as u64;
    let shown = usize::try_from((n * permille).div_ceil(1000)).ok()?;
    let mut end = words.char_indices().nth(shown).map_or(words.len(), |(i, _)| i);
    // A token that is still unresolved is shown whole or not at all, never cut in two.
    if let Some(open) = words[..end].rfind('{')
        && !words[open..end].contains('}')
        && let Some(close) = words[end..].find('}')
    {
        end += close + 1;
    }
    Some(words[..end].to_string())
}

/// `text` with every `{bind:<action>}` replaced by that action's label. A token without a
/// label, and any other `{...}`, is drawn as written. Borrows when there is nothing to do.
pub fn resolve<'a>(text: &'a str, labels: Option<&BindingLabels>) -> Cow<'a, str> {
    replace(text, "{bind:", labels.map(|l| &l.labels))
}

/// [`resolve`], then every `{setting:<key>}` replaced by the setting's value.
pub fn resolve_all<'a>(
    text: &'a str,
    bind: Option<&BindingLabels>,
    settings: Option<&SettingLabels>,
) -> Cow<'a, str> {
    match resolve(text, bind) {
        Cow::Borrowed(t) => replace(t, "{setting:", settings.map(|l| &l.labels)),
        Cow::Owned(t) => Cow::Owned(replace(&t, "{setting:", settings.map(|l| &l.labels)).into_owned()),
    }
}

fn replace<'a>(text: &'a str, open: &str, labels: Option<&BTreeMap<String, String>>) -> Cow<'a, str> {
    let Some(labels) = labels else {
        return Cow::Borrowed(text);
    };
    if !text.contains(open) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(open) {
        out.push_str(&rest[..start]);
        let after = &rest[start + open.len()..];
        match after
            .find('}')
            .and_then(|end| Some((labels.get(&after[..end])?, end)))
        {
            Some((label, end)) => {
                out.push_str(label);
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(open);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Like [`replace`], but each token's text comes from `text_of(<between the name and })`.
fn replace_with<'a>(text: &'a str, open: &str, text_of: impl Fn(&str) -> Option<String>) -> Cow<'a, str> {
    if !text.contains(open) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(open) {
        out.push_str(&rest[..start]);
        let after = &rest[start + open.len()..];
        match after
            .find('}')
            .and_then(|end| Some((text_of(&after[..end])?, end)))
        {
            Some((label, end)) => {
                out.push_str(&label);
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(open);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// A `GameState` value as text (`<key>` or `<key>|<format>`); `None` when the key is unset.
fn state_text(world: &World, token: &str) -> Option<String> {
    let (key, fmt) = token.split_once('|').map_or((token, ""), |(k, f)| (k, f));
    let value = world.get_resource::<GameState>()?.get(key)?;
    Some(match value {
        serde_json::Value::Number(n) => number_text(n.as_f64()?, fmt),
        serde_json::Value::String(s) => s,
        serde_json::Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    })
}

/// A component number as text (`<entity>.<Component>.<field>` or the same `|<format>`).
fn field_text(world: &World, token: &str) -> Option<String> {
    let (path, fmt) = token.split_once('|').map_or((token, ""), |(p, f)| (p, f));
    Some(number_text(crate::fields::read_number(world, path)?, fmt))
}

/// `value` as text. `fmt` is zeros with at most one point: the zeros before it are the least
/// digits (`000000` pads to six) and those after it the places kept (`0.00`). Anything else,
/// or no format, draws a whole number plain and others with the shortest `f32` text.
pub fn number_text(value: f64, fmt: &str) -> String {
    let (whole, places) = match fmt.split_once('.') {
        Some((w, p)) => (w, Some(p)),
        None => (fmt, None),
    };
    let zeros = |s: &str| s.bytes().all(|b| b == b'0');
    if fmt.is_empty() || !zeros(whole) || places.is_some_and(|p| p.is_empty() || !zeros(p)) {
        return if value.fract() == 0.0 && value.abs() < 1e15 {
            format!("{value:.0}")
        } else {
            (value as f32).to_string()
        };
    }
    let places = places.map_or(0, str::len);
    let digits = format!("{:.places$}", value.abs());
    // The width counts the whole part's digits only: `0.00` is at least one digit then two.
    let have = digits.find('.').unwrap_or(digits.len());
    let pad = whole.len().saturating_sub(have);
    let sign = if value < 0.0 && digits.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
        "-"
    } else {
        ""
    };
    format!("{sign}{}{digits}", "0".repeat(pad))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_take_the_label_and_unknown_ones_stay() {
        let mut l = BindingLabels::default();
        l.labels.insert("jump".into(), "SPACE".into());
        assert_eq!(
            resolve("PRESS {bind:jump} TO JUMP", Some(&l)),
            "PRESS SPACE TO JUMP"
        );
        assert_eq!(resolve("{bind:jump}{bind:jump}", Some(&l)), "SPACESPACE");
        assert_eq!(
            resolve("{bind:fly} {t:x} {bind:jump", Some(&l)),
            "{bind:fly} {t:x} {bind:jump"
        );
        assert!(matches!(resolve("plain", Some(&l)), Cow::Borrowed(_)));
        assert_eq!(resolve("{bind:jump}", None), "{bind:jump}");
    }

    #[test]
    fn setting_tokens_follow_binding_tokens() {
        let mut b = BindingLabels::default();
        b.labels.insert("jump".into(), "SPACE".into());
        let mut s = SettingLabels::default();
        s.labels.insert("quality".into(), "low".into());
        assert_eq!(
            resolve_all("{bind:jump} {setting:quality} {setting:x}", Some(&b), Some(&s)),
            "SPACE low {setting:x}"
        );
        assert_eq!(resolve_all("{setting:quality}", None, Some(&s)), "low");
        assert!(matches!(
            resolve_all("plain", Some(&b), Some(&s)),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn save_tokens_follow_the_others() {
        let mut v = SaveLabels::default();
        v.labels.insert("slot-1".into(), "Gate".into());
        v.labels.insert("slot-1.tick".into(), "600".into());
        let mut w = World::new();
        w.insert_resource(v);
        let l = TextLabels::of(&w);
        assert_eq!(
            l.resolve("{save:slot-1} at {save:slot-1.tick} {save:slot-2}"),
            "Gate at 600 {save:slot-2}"
        );
        assert!(matches!(l.resolve("plain"), Cow::Borrowed(_)));
    }

    #[test]
    fn translated_text_is_resolved_first_and_its_tokens_after() {
        use crate::strings::Message;
        let mut w = World::new();
        let mut g = GameState::default();
        g.set("coins", serde_json::json!(3)).unwrap();
        w.insert_resource(g);
        let mut b = BindingLabels::default();
        b.labels.insert("jump".into(), "SPACE".into());
        w.insert_resource(b);
        assert_eq!(
            TextLabels::of(&w).resolve("{t:hint}"),
            "{t:hint}",
            "no tables: as written"
        );
        let mut t = Translations::default();
        t.messages
            .insert("hint".into(), Message::plain("Appuyez sur {bind:jump} ({n})"));
        w.insert_resource(t);
        assert_eq!(
            TextLabels::of(&w).resolve("{t:hint|n={state:coins|00}}!"),
            "Appuyez sur SPACE (03)!"
        );
    }

    #[test]
    fn a_reveal_shows_the_first_part_of_the_resolved_text() {
        use crate::strings::Message;
        let mut w = World::new();
        let mut t = Translations::default();
        t.messages.insert("hi".into(), Message::plain("Bonjour à tous"));
        w.insert_resource(t);
        let l = TextLabels::of(&w);
        // 14 characters: 500 permille is 7, rounded up; 0 is none; 1000 is all.
        assert_eq!(l.resolve("{reveal:500|{t:hi}}"), "Bonjour");
        assert_eq!(l.resolve("{reveal:0|{t:hi}}"), "");
        assert_eq!(l.resolve("{reveal:1|{t:hi}}"), "B");
        assert_eq!(l.resolve("{reveal:1000|{t:hi}}"), "Bonjour à tous");
        assert_eq!(l.resolve("{reveal:300|abc}"), "a");
        // A key the table lacks draws `[key]` and is cut like any text.
        assert_eq!(l.resolve("{reveal:500|{t:nope}}"), "[no");
        // No table at all: the key stays as written and is not cut through its middle.
        let bare = World::new();
        let l = TextLabels::of(&bare);
        assert_eq!(l.resolve("{reveal:300|{t:nope}}"), "{t:nope}");
        assert_eq!(l.resolve("{reveal:0|{t:nope}}"), "");
        assert_eq!(l.resolve("{reveal:700|ab {t:nope} cd}"), "ab {t:nope}");
        // Not one whole token: as written.
        assert_eq!(l.resolve("x {reveal:5|abc}"), "x {reveal:5|abc}");
        assert_eq!(l.resolve("{reveal:x|abc}"), "{reveal:x|abc}");
    }

    #[test]
    fn numbers_take_a_format() {
        assert_eq!(number_text(42.0, "000000"), "000042");
        assert_eq!(number_text(1.23456, "0.00"), "1.23");
        assert_eq!(number_text(0.5, "0.0"), "0.5");
        assert_eq!(number_text(-7.0, "000"), "-007");
        assert_eq!(number_text(12.0, ""), "12");
        assert_eq!(number_text(0.25, ""), "0.25");
        assert_eq!(number_text(5.0, "x"), "5");
    }

    #[test]
    fn state_tokens_read_the_game_state() {
        let mut w = World::new();
        let mut g = GameState::default();
        g.set("score", serde_json::json!(42)).unwrap();
        g.set("name", serde_json::json!("Ada")).unwrap();
        g.set("ratio", serde_json::json!(0.5)).unwrap();
        w.insert_resource(g);
        let l = TextLabels::of(&w);
        assert_eq!(
            l.resolve("{state:name}: {state:score|000000} {state:ratio|0.00} {state:gone}"),
            "Ada: 000042 0.50 {state:gone}"
        );
        assert!(matches!(l.resolve("plain"), Cow::Borrowed(_)));
    }
}

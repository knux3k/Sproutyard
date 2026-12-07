//! Text tokens resolved at draw time (decision 0510): `{bind:<action>}` in any `UiText` is
//! drawn as the action's current binding, `{setting:<key>}` as a player setting's value
//! (decision 0611) and `{save:<slot>}` or `{save:<slot>.<field>}` as a save slot's entry
//! (decision 0370). The labels come from the host (the player's bindings, the device used last,
//! the player's settings file, the save folder), so they differ per machine: [`BindingLabels`],
//! [`SettingLabels`] and [`SaveLabels`] are never registered, saved or hashed, and no system
//! reads them. [`TextLabels`] draws all three.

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

/// The three label sets of a world, looked up once for drawing many texts.
#[derive(Clone, Copy, Default)]
pub struct TextLabels<'w> {
    pub bind: Option<&'w BindingLabels>,
    pub settings: Option<&'w SettingLabels>,
    pub saves: Option<&'w SaveLabels>,
}

impl<'w> TextLabels<'w> {
    pub fn of(world: &'w World) -> Self {
        Self {
            bind: world.get_resource::<BindingLabels>(),
            settings: world.get_resource::<SettingLabels>(),
            saves: world.get_resource::<SaveLabels>(),
        }
    }

    /// [`resolve_all`], then every `{save:<slot>}` and `{save:<slot>.<field>}`.
    pub fn resolve<'a>(&self, text: &'a str) -> Cow<'a, str> {
        match resolve_all(text, self.bind, self.settings) {
            Cow::Borrowed(t) => replace(t, "{save:", self.saves.map(|l| &l.labels)),
            Cow::Owned(t) => Cow::Owned(replace(&t, "{save:", self.saves.map(|l| &l.labels)).into_owned()),
        }
    }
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
}

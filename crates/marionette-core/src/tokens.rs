//! Text tokens resolved at draw time (decision 0510): `{bind:<action>}` in any `UiText` is
//! drawn as the action's current binding. The labels come from the host (the player's
//! bindings and the device used last), so they differ per machine: [`BindingLabels`] is never
//! registered, saved or hashed, and no system reads it.

use bevy_ecs::prelude::*;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Prompt text per action, filled by the host when bindings or the device kind change.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct BindingLabels {
    pub labels: BTreeMap<String, String>,
}

/// `text` with every `{bind:<action>}` replaced by that action's label. A token without a
/// label, and any other `{...}`, is drawn as written. Borrows when there is nothing to do.
pub fn resolve<'a>(text: &'a str, labels: Option<&BindingLabels>) -> Cow<'a, str> {
    const OPEN: &str = "{bind:";
    let Some(labels) = labels else {
        return Cow::Borrowed(text);
    };
    if !text.contains(OPEN) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        out.push_str(&rest[..start]);
        let after = &rest[start + OPEN.len()..];
        match after
            .find('}')
            .and_then(|end| Some((labels.labels.get(&after[..end])?, end)))
        {
            Some((label, end)) => {
                out.push_str(label);
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(OPEN);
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
}

//! What a panel shows that its scene does not hold (decisions 0528, 0529 and the pending part of
//! UI-5): label texts with their tokens resolved, and the value of a widget bound to a player
//! setting. Both differ per machine or per frame, so they are worked out when the panel is
//! drawn, kept in the runtime and never written back to `UiContent` (which is saved and hashed).
//!
//! Ownership: [`Shown`] owns plain `String`s and numbers, one entry per changed item of one
//! panel. [`UiRuntime`](crate::runtime::UiRuntime) holds one in an `Arc` per panel; [`apply`]
//! borrows the live content and returns a copy with the entries laid over it.

use crate::components::{UiBind, UiContent, UiWidget};
use engine_core::tokens::{SettingLabels, TextLabels};

/// One changed text: its place in the order of [`for_each_text`], the text as the scene has it
/// (to see that the scene changed it since) and the text as drawn.
#[derive(Debug, Clone, PartialEq)]
struct Text {
    at: usize,
    written: String,
    drawn: String,
}

/// What one panel shows instead of what its content holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Shown {
    texts: Vec<Text>,
    /// Widget value per item index, for items bound to a player setting.
    values: Vec<(usize, f32)>,
}

/// Calls `f` with every text a panel draws, in a fixed order: labels, button, toggle, slider and
/// progress texts, list rows, tab names, options and a text field's hint. What a player typed
/// into a field and the names in slots are data, not words of the game, and are left out.
fn for_each_text(content: &UiContent, f: &mut dyn FnMut(&str)) {
    for item in &content.items {
        match &item.widget {
            UiWidget::Label { text, .. }
            | UiWidget::Button { text, .. }
            | UiWidget::Toggle { text, .. }
            | UiWidget::Slider { text, .. }
            | UiWidget::Progress { text, .. } => f(text),
            UiWidget::TextField { hint, .. } => f(hint),
            UiWidget::List { rows: all, .. } => all.iter().for_each(|s| f(s)),
            UiWidget::Tabs { tabs: all, .. }
            | UiWidget::Dropdown { options: all, .. }
            | UiWidget::Radio { options: all, .. } => all.iter().for_each(|s| f(s)),
            _ => {}
        }
    }
}

/// [`for_each_text`] with the texts open to change.
fn for_each_text_mut(content: &mut UiContent, f: &mut dyn FnMut(&mut String)) {
    for item in &mut content.items {
        match &mut item.widget {
            UiWidget::Label { text, .. }
            | UiWidget::Button { text, .. }
            | UiWidget::Toggle { text, .. }
            | UiWidget::Slider { text, .. }
            | UiWidget::Progress { text, .. } => f(text),
            UiWidget::TextField { hint, .. } => f(hint),
            UiWidget::List { rows: all, .. } => all.iter_mut().for_each(&mut *f),
            UiWidget::Tabs { tabs: all, .. }
            | UiWidget::Dropdown { options: all, .. }
            | UiWidget::Radio { options: all, .. } => all.iter_mut().for_each(&mut *f),
            _ => {}
        }
    }
}

/// True when some text of the panel may hold a token. Allocates nothing.
fn has_token(content: &UiContent) -> bool {
    let mut any = false;
    for_each_text(content, &mut |s| any |= s.contains('{'));
    any
}

/// A player setting's text as a widget value: a number, or a switch written `on`/`off` or
/// `true`/`false`. `None` for anything else (a choice or a name has no value to show).
fn setting_value(text: &str) -> Option<f32> {
    match text {
        "on" | "true" => Some(1.0),
        "off" | "false" => Some(0.0),
        _ => text.parse::<f32>().ok().filter(|v| v.is_finite()),
    }
}

/// The value of a widget that carries one and may show a setting.
fn settable(w: &UiWidget) -> bool {
    matches!(
        w,
        UiWidget::Slider { .. } | UiWidget::Progress { .. } | UiWidget::Toggle { .. }
    )
}

fn set_value(w: &mut UiWidget, v: f32) {
    match w {
        UiWidget::Slider { value, .. } | UiWidget::Progress { value, .. } => *value = v,
        UiWidget::Toggle { on, .. } => *on = v >= 0.5,
        _ => {}
    }
}

/// What `content` shows now, or `None` when it shows what it holds. `bind` is the panel's
/// `UiBind`: a binding to `setting:<key>` makes its item show the player's value for that
/// key (decision 0529 keeps the value out of the widget itself, because settings differ per
/// machine and the widget is hashed).
pub(crate) fn compute(
    content: &UiContent,
    bind: Option<&UiBind>,
    labels: &TextLabels,
    settings: Option<&SettingLabels>,
) -> Option<Shown> {
    let mut shown = Shown::default();
    if has_token(content) {
        let mut at = 0;
        for_each_text(content, &mut |s| {
            if s.contains('{') {
                let drawn = labels.resolve(s);
                if drawn != s {
                    shown.texts.push(Text {
                        at,
                        written: s.to_string(),
                        drawn: drawn.into_owned(),
                    });
                }
            }
            at += 1;
        });
    }
    if let (Some(bind), Some(settings)) = (bind, settings) {
        for b in &bind.binds {
            let Some(key) = b.to.strip_prefix("setting:") else {
                continue;
            };
            let Some(item) = content.items.iter().position(|i| i.id == b.item) else {
                continue;
            };
            if !settable(&content.items[item].widget) {
                continue;
            }
            if let Some(v) = settings.labels.get(key).and_then(|t| setting_value(t)) {
                shown.values.push((item, v));
            }
        }
    }
    (shown != Shown::default()).then_some(shown)
}

/// `content` with `shown` laid over it. A text the scene changed since `shown` was made is
/// left as the scene has it, so a late script write is never covered by an older drawing.
/// The copy is what the panel is laid out and meshed from, so it changes the cache key
/// exactly when a drawn text or value changes.
pub(crate) fn apply(content: &UiContent, shown: &Shown) -> UiContent {
    // A copy: the live content stays the scene's, which saves and hashes read.
    let mut out = content.clone();
    let mut next = shown.texts.iter().peekable();
    let mut at = 0;
    for_each_text_mut(&mut out, &mut |s| {
        while next.next_if(|t| t.at < at).is_some() {}
        if let Some(t) = next.next_if(|t| t.at == at)
            && *s == t.written
        {
            s.clone_from(&t.drawn);
        }
        at += 1;
    });
    for (item, v) in &shown.values {
        if let Some(i) = out.items.get_mut(*item) {
            set_value(&mut i.widget, *v);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::UiItem;

    fn label(text: &str) -> UiItem {
        UiItem::new(
            "l",
            UiWidget::Label {
                text: text.into(),
                size: 0.0,
                align: crate::components::UiAlign::default(),
            },
        )
    }

    fn first(c: &UiContent) -> String {
        match &c.items[0].widget {
            UiWidget::Label { text, .. } => text.clone(),
            _ => String::new(),
        }
    }

    #[test]
    fn a_text_without_a_token_shows_what_it_holds() {
        let c = UiContent {
            items: vec![label("plain")],
        };
        assert!(!has_token(&c));
        assert!(compute(&c, None, &TextLabels::default(), None).is_none());
    }

    #[test]
    fn a_setting_text_is_a_number_or_a_switch() {
        assert_eq!(setting_value("0.75"), Some(0.75));
        assert_eq!(setting_value("on"), Some(1.0));
        assert_eq!(setting_value("false"), Some(0.0));
        assert_eq!(setting_value("high"), None);
        assert_eq!(setting_value("NaN"), None);
    }

    #[test]
    fn a_text_the_scene_changed_since_is_not_covered() {
        let c = UiContent {
            items: vec![label("a {x}"), label("b")],
        };
        let shown = Shown {
            texts: vec![Text {
                at: 0,
                written: "a {x}".into(),
                drawn: "a 1".into(),
            }],
            values: Vec::new(),
        };
        assert_eq!(first(&apply(&c, &shown)), "a 1");
        let moved = UiContent {
            items: vec![label("a {y}"), label("b")],
        };
        assert_eq!(first(&apply(&moved, &shown)), "a {y}");
    }
}

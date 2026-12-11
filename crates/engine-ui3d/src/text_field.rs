//! Text fields (decision 0513): editing a `UiWidget::TextField` with the text and edit events
//! of the tick (`engine_core::text_entry::TypedText`), and the view the panel mesh, the
//! pointer and the tests share (which lines show, how far a one-line field is scrolled).
//!
//! Caret and selection are counted in user-perceived characters (extended grapheme clusters),
//! so a letter with a combining accent or a flag is one step of the caret and one Backspace,
//! and the length limit counts what a person sees. The text itself is kept exactly as typed
//! (not normalised): a replay rebuilds it byte for byte.

use crate::components::{UiContent, UiFocus, UiNavigation, UiTextEdit, UiWidget};
use crate::font::FontData;
use crate::layout::Rect;
use crate::module::TickOut;
use crate::runtime::{MAX_EVENTS, UiEvent, UiEventKind};
use bevy_ecs::prelude::*;
use engine_core::text_entry::{ClipboardRequest, Edit, TextEntry, Typed, TypedText};
use unicode_segmentation::UnicodeSegmentation;

/// The most characters a field holds when its `max_chars` is 0 (every per-entity buffer is
/// bounded).
pub const MAX_FIELD_CHARS: u32 = 4096;

/// The editable part of a `TextField`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Field {
    pub text: String,
    /// Caret and the other end of the selection, in characters (clusters).
    pub caret: u32,
    pub anchor: u32,
}

/// What one typed thing did to a field.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Effect {
    /// The text, caret or selection changed.
    pub changed: bool,
    /// Enter in a one-line field.
    pub submit: bool,
    /// Text for the clipboard (copy or cut of a selection).
    pub copy: Option<String>,
}

/// Number of characters (clusters) in `text`.
pub fn count(text: &str) -> u32 {
    u32::try_from(text.graphemes(true).count()).unwrap_or(u32::MAX)
}

/// Byte offset of character `index` (the end of the text past the last one).
pub fn byte_at(text: &str, index: u32) -> usize {
    text.grapheme_indices(true)
        .nth(index as usize)
        .map_or(text.len(), |(b, _)| b)
}

/// Character index of the caret placed at byte `byte`: the clusters that start before it. A
/// byte inside a cluster (a combining mark that joined the letter before it) is after it.
pub fn index_at(text: &str, byte: usize) -> u32 {
    let n = text.grapheme_indices(true).take_while(|(b, _)| *b < byte).count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The limit of a field: `max_chars`, or [`MAX_FIELD_CHARS`] for 0 and anything above it.
pub fn limit(max_chars: u32) -> u32 {
    if max_chars == 0 {
        MAX_FIELD_CHARS
    } else {
        max_chars.min(MAX_FIELD_CHARS)
    }
}

/// Typed text made fit for a field: control characters dropped, tabs as spaces, line breaks
/// as `\n` in a field of several lines and as spaces in a one-line field.
fn clean(text: &str, multiline: bool) -> String {
    let text = text.replace("\r\n", "\n");
    text.chars()
        .filter_map(|c| match c {
            '\n' | '\r' if multiline => Some('\n'),
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

impl Field {
    fn clamp(&mut self) {
        let n = count(&self.text);
        self.caret = self.caret.min(n);
        self.anchor = self.anchor.min(n);
    }

    /// The selection as character indexes `(start, end)`, empty when caret and anchor meet.
    pub fn selection(&self) -> (u32, u32) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn selected(&self) -> &str {
        let (a, b) = self.selection();
        &self.text[byte_at(&self.text, a)..byte_at(&self.text, b)]
    }

    /// Takes the selection out; the caret goes where it began.
    fn delete_selection(&mut self) -> bool {
        let (a, b) = self.selection();
        if a == b {
            return false;
        }
        let (ba, bb) = (byte_at(&self.text, a), byte_at(&self.text, b));
        self.text.replace_range(ba..bb, "");
        self.caret = a;
        self.anchor = a;
        true
    }

    /// Puts `text` at the caret in place of the selection, as much as fits in `max` characters.
    fn insert(&mut self, text: &str, max: u32) -> bool {
        let deleted = self.delete_selection();
        let room = max.saturating_sub(count(&self.text)) as usize;
        let end = text
            .grapheme_indices(true)
            .nth(room)
            .map_or(text.len(), |(b, _)| b);
        let add = &text[..end];
        if add.is_empty() {
            return deleted;
        }
        let at = byte_at(&self.text, self.caret);
        self.text.insert_str(at, add);
        // A combining mark may join the character before it: the caret goes after whatever
        // the inserted bytes became part of.
        self.caret = index_at(&self.text, at + add.len());
        self.anchor = self.caret;
        true
    }

    /// Applies one typed thing. `max` is the field's limit ([`limit`]).
    pub fn apply(&mut self, typed: &Typed, max: u32, multiline: bool) -> Effect {
        self.clamp();
        let before = self.clone();
        let n = count(&self.text);
        let mut effect = Effect::default();
        match typed {
            Typed::Text(t) => {
                self.insert(&clean(t, multiline), max);
            }
            Typed::Edit(e) => match e {
                Edit::Backspace => {
                    if !self.delete_selection() && self.caret > 0 {
                        self.anchor = self.caret - 1;
                        self.delete_selection();
                    }
                }
                Edit::Delete => {
                    if !self.delete_selection() && self.caret < n {
                        self.anchor = self.caret + 1;
                        self.delete_selection();
                    }
                }
                Edit::Left => {
                    let (a, b) = self.selection();
                    self.caret = if a != b { a } else { self.caret.saturating_sub(1) };
                    self.anchor = self.caret;
                }
                Edit::Right => {
                    let (a, b) = self.selection();
                    self.caret = if a != b { b } else { (self.caret + 1).min(n) };
                    self.anchor = self.caret;
                }
                Edit::Home => (self.caret, self.anchor) = (0, 0),
                Edit::End => (self.caret, self.anchor) = (n, n),
                Edit::SelectLeft => self.caret = self.caret.saturating_sub(1),
                Edit::SelectRight => self.caret = (self.caret + 1).min(n),
                Edit::SelectHome => self.caret = 0,
                Edit::SelectEnd => self.caret = n,
                Edit::SelectAll => (self.anchor, self.caret) = (0, n),
                Edit::Copy | Edit::Cut => {
                    let s = self.selected();
                    if !s.is_empty() {
                        effect.copy = Some(s.to_string());
                    }
                    if *e == Edit::Cut {
                        self.delete_selection();
                    }
                }
                Edit::Enter => {
                    if multiline {
                        self.insert("\n", max);
                    } else {
                        effect.submit = true;
                    }
                }
            },
        }
        effect.changed = *self != before;
        effect
    }
}

/// Inner padding of a field box, for text size `s`.
pub fn inset(s: f32) -> f32 {
    0.3 * s
}

/// Height of a field showing `lines` lines.
pub fn height(font: &FontData, s: f32, lines: u32) -> f32 {
    lines.max(1) as f32 * font.line_height * s + 2.0 * inset(s)
}

/// The text area inside a field's rectangle.
pub fn inner(r: Rect, s: f32) -> Rect {
    let p = inset(s);
    Rect {
        x: r.x + p,
        y: r.y + p,
        w: (r.w - 2.0 * p).max(0.0),
        h: (r.h - 2.0 * p).max(0.0),
    }
}

fn width(font: &FontData, text: &str, s: f32) -> f32 {
    text.chars().map(|c| font.glyph(c).advance).sum::<f32>() * s
}

/// What a field shows: rows as byte ranges of its text, the first row shown, and how far a
/// one-line field is scrolled to the left (meters). Computed from the text and the caret only,
/// so the mesh, the pointer and the tests agree, and nothing more is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub rows: Vec<(usize, usize)>,
    pub first: usize,
    pub shift: f32,
}

/// Rows of `text` at most `max_w` wide: breaks after a space where the next word would not
/// fit (a word wider than the row is broken where it overflows) and at `\n`. Byte ranges
/// exclude the `\n` but keep spaces, so every byte but the breaks is in a row.
pub fn rows(font: &FontData, text: &str, s: f32, max_w: f32) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for line in text.split('\n') {
        let end = start + line.len();
        let (mut row, mut w, mut space) = (start, 0.0f32, None::<usize>);
        for (b, c) in line.char_indices() {
            let at = start + b;
            let adv = font.glyph(c).advance * s;
            if w + adv > max_w && at > row && c != ' ' {
                // Break after the last space of this row, else here.
                let cut = space.filter(|sp| *sp > row).unwrap_or(at);
                out.push((row, cut));
                row = cut;
                w = width(font, &text[row..at], s);
                space = None;
            }
            w += adv;
            if c == ' ' {
                space = Some(at + 1);
            }
        }
        out.push((row, end));
        start = end + 1;
    }
    out
}

/// The view of a field `lines` lines high in text area `area` with the caret at byte `caret`.
pub fn view(font: &FontData, text: &str, s: f32, area: Rect, lines: u32, caret: usize) -> View {
    if lines <= 1 {
        let x = width(font, &text[..caret.min(text.len())], s);
        return View {
            rows: vec![(0, text.len())],
            first: 0,
            shift: (x - area.w).max(0.0),
        };
    }
    let rows = rows(font, text, s, area.w);
    let at = caret_row(&rows, caret);
    View {
        first: (at + 1).saturating_sub(lines as usize),
        rows,
        shift: 0.0,
    }
}

/// The row the caret at byte `caret` is drawn on: the last row that starts at or before it.
pub fn caret_row(rows: &[(usize, usize)], caret: usize) -> usize {
    rows.iter().rposition(|(a, _)| *a <= caret).unwrap_or(0)
}

/// Left edge of byte `byte` of row `row` in panel meters, before clipping.
pub fn x_of(
    font: &FontData,
    text: &str,
    s: f32,
    area: Rect,
    v: &View,
    row: (usize, usize),
    byte: usize,
) -> f32 {
    area.x + width(font, &text[row.0..byte.clamp(row.0, row.1)], s) - v.shift
}

/// The caret index a press at panel point (`x`, `y`) puts the caret at: the nearest
/// character boundary on the row under it.
pub fn caret_at(font: &FontData, field: &Field, s: f32, r: Rect, lines: u32, x: f32, y: f32) -> u32 {
    let text = &field.text;
    let area = inner(r, s);
    let v = view(font, text, s, area, lines, byte_at(text, field.caret));
    let lh = font.line_height * s;
    let k = if lh > 0.0 {
        ((y - area.y) / lh).max(0.0) as usize
    } else {
        0
    };
    let row = (v.first + k).min(v.rows.len().saturating_sub(1));
    let Some(&(a, b)) = v.rows.get(row) else {
        return 0;
    };
    let mut best = (f32::INFINITY, a);
    let mut boundaries: Vec<usize> = text[a..b].grapheme_indices(true).map(|(i, _)| a + i).collect();
    boundaries.push(b);
    for at in boundaries {
        let d = (x_of(font, text, s, area, &v, (a, b), at) - x).abs();
        if d < best.0 {
            best = (d, at);
        }
    }
    index_at(text, best.1)
}

/// Player 0's focus when `UiNavigation` is on: `(panel, item)`.
pub(crate) fn focus_of(world: &World) -> Option<(u64, i32)> {
    if !world.contains_resource::<UiNavigation>() {
        return None;
    }
    let f = world.get_resource::<UiFocus>()?.players.first()?;
    Some((f.panel, f.item))
}

/// The `TextField` of item `item` of a panel's content, if it is one.
fn field_of(content: &UiContent, item: i32) -> Option<&UiWidget> {
    let w = &content.items.get(usize::try_from(item).ok()?)?.widget;
    matches!(w, UiWidget::TextField { .. }).then_some(w)
}

/// One tick of text entry (decision 0513), after pointers and focus: which field is edited,
/// what this tick's typed text does to it, its events, and the two host resources. Scenes
/// that never had a text field return before touching anything.
pub(crate) fn step(
    world: &mut World,
    out: &mut TickOut,
    entity_of: impl Fn(u64) -> Option<Entity>,
    focus_was: Option<(u64, i32)>,
) {
    let stored = world.get_resource::<UiTextEdit>().copied();
    let focus_now = focus_of(world);
    let focus_moved = focus_now.is_some() && focus_now != focus_was;
    if stored.is_none() && out.field_press.is_none() && !focus_moved {
        return;
    }
    let is_field = |world: &World, (panel, item): (u64, i32)| {
        entity_of(panel)
            .and_then(|e| world.get::<UiContent>(e))
            .is_some_and(|c| field_of(c, item).is_some())
    };
    let mut target = stored.filter(|t| t.panel != 0).map(|t| (t.panel, t.item));
    let mut placed: Option<u32> = None;
    if let Some((panel, item, caret)) = out.field_press {
        target = Some((panel, item as i32));
        placed = Some(caret);
    } else if out.press_off {
        target = None;
    }
    if focus_moved && let Some(f) = focus_now {
        // Focus coming onto a field edits it; focus moving off ends editing, unless this
        // tick's press chose the field focus came onto.
        target = (f.0 != 0 && is_field(world, f)).then_some(f);
    }
    let target = target.filter(|t| is_field(world, *t));
    let mut multiline = false;
    if let Some((panel, item)) = target
        && let Some(e) = entity_of(panel)
    {
        let typed = world
            .get_resource::<TypedText>()
            .map(|t| t.0.clone())
            .unwrap_or_default();
        let content = world.get::<UiContent>(e).cloned();
        if let Some(mut content) = content
            && let Some(it) = content.items.get_mut(item as usize)
            && let UiWidget::TextField {
                text,
                max_chars,
                lines,
                caret,
                anchor,
                ..
            } = &mut it.widget
        {
            multiline = *lines > 1;
            let mut field = Field {
                text: std::mem::take(text),
                caret: *caret,
                anchor: *anchor,
            };
            let start = field.clone();
            if let Some(c) = placed {
                (field.caret, field.anchor) = (c, c);
            }
            let max = limit(*max_chars);
            let mut submits = 0u32;
            for t in &typed {
                let fx = field.apply(t, max, multiline);
                submits += u32::from(fx.submit);
                if let Some(copy) = fx.copy {
                    let mut clip = world.get_resource_or_insert_with(ClipboardRequest::default);
                    clip.serial += 1;
                    clip.text = copy;
                }
            }
            let text_changed = field.text != start.text;
            let changed = field != start;
            let n = count(&field.text) as f32;
            (*text, *caret, *anchor) = (field.text, field.caret, field.anchor);
            let id = it.id.clone();
            let mut event = |kind| {
                if out.events.len() < MAX_EVENTS {
                    out.events.push(UiEvent {
                        panel,
                        item: id.clone(),
                        kind,
                        value: n,
                        pointer: 0,
                    });
                }
            };
            if text_changed {
                event(UiEventKind::Text);
            }
            for _ in 0..submits {
                event(UiEventKind::Submit);
            }
            if changed && let Some(mut c) = world.get_mut::<UiContent>(e) {
                *c = content;
            }
        }
        out.states.entry(panel).or_default().editing = Some(item as usize);
    }
    let now = target.map_or(UiTextEdit { panel: 0, item: -1 }, |(panel, item)| UiTextEdit {
        panel,
        item,
    });
    // Only a scene that had a text field edited holds the (hashed) resource: focus moving in a
    // menu without fields must not add it.
    if stored.is_some_and(|s| s != now) || (stored.is_none() && target.is_some()) {
        world.insert_resource(now);
    }
    let entry = TextEntry {
        active: target.is_some(),
        multiline,
    };
    match world.get_resource_mut::<TextEntry>() {
        Some(mut t) if *t != entry => *t = entry,
        None if entry.active => world.insert_resource(entry),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(f: &mut Field, list: &[Typed], max: u32, multi: bool) -> Vec<Effect> {
        list.iter().map(|t| f.apply(t, limit(max), multi)).collect()
    }

    fn t(s: &str) -> Typed {
        Typed::Text(s.into())
    }

    fn e(e: Edit) -> Typed {
        Typed::Edit(e)
    }

    #[test]
    fn a_combining_accent_joins_its_letter_and_backspace_takes_both() {
        let mut f = Field::default();
        typed(&mut f, &[t("Zoe"), t("\u{0308}"), t("!")], 0, false);
        assert_eq!(f.text, "Zoe\u{0308}!");
        assert_eq!((count(&f.text), f.caret), (4, 4));
        typed(&mut f, &[e(Edit::Left), e(Edit::Backspace)], 0, false);
        assert_eq!(f.text, "Zo!", "one Backspace removes the letter and its accent");
        assert_eq!(f.caret, 2);
    }

    #[test]
    fn selection_copy_cut_and_typing_over_it() {
        let mut f = Field::default();
        typed(
            &mut f,
            &[t("hello world"), e(Edit::SelectLeft), e(Edit::SelectLeft)],
            0,
            false,
        );
        assert_eq!(f.selection(), (9, 11));
        let fx = typed(&mut f, &[e(Edit::Copy), e(Edit::Cut)], 0, false);
        assert_eq!(fx[0].copy.as_deref(), Some("ld"));
        assert_eq!(f.text, "hello wor");
        typed(&mut f, &[e(Edit::SelectAll), t("é")], 0, false);
        assert_eq!((f.text.as_str(), f.caret, f.anchor), ("é", 1, 1));
        assert!(
            f.apply(&e(Edit::Copy), limit(0), false).copy.is_none(),
            "nothing selected, nothing copied"
        );
    }

    #[test]
    fn the_limit_counts_characters_and_cuts_a_paste() {
        let mut f = Field::default();
        typed(&mut f, &[t("ab"), t("🇫🇷🇩🇪xyz")], 4, false);
        assert_eq!(f.text, "ab🇫🇷🇩🇪", "flags are one character each");
        assert!(!f.apply(&t("q"), limit(4), false).changed, "full");
        assert_eq!(limit(0), MAX_FIELD_CHARS);
        assert_eq!(limit(u32::MAX), MAX_FIELD_CHARS);
    }

    #[test]
    fn line_breaks_and_control_characters() {
        let mut one = Field::default();
        let fx = typed(&mut one, &[t("a\r\nb\tc\u{7}"), e(Edit::Enter)], 0, false);
        assert_eq!(one.text, "a b c");
        assert!(fx[1].submit && !fx[1].changed);
        let mut many = Field::default();
        let fx = typed(&mut many, &[t("a\r\nb"), e(Edit::Enter)], 0, true);
        assert_eq!(many.text, "a\nb\n");
        assert!(!fx[1].submit);
    }

    #[test]
    fn caret_keys_stop_at_the_ends_and_collapse_a_selection() {
        let mut f = Field::default();
        typed(
            &mut f,
            &[t("abc"), e(Edit::Right), e(Edit::Home), e(Edit::Left)],
            0,
            false,
        );
        assert_eq!(f.caret, 0);
        typed(&mut f, &[e(Edit::SelectEnd), e(Edit::Left)], 0, false);
        assert_eq!((f.caret, f.anchor), (0, 0), "left goes to the selection's start");
        typed(&mut f, &[e(Edit::SelectRight), e(Edit::Right)], 0, false);
        assert_eq!((f.caret, f.anchor), (1, 1));
        typed(&mut f, &[e(Edit::End), e(Edit::Delete)], 0, false);
        assert_eq!(f.text, "abc");
    }

    #[test]
    fn rows_wrap_at_spaces_and_keep_every_byte() {
        let font = FontData::builtin();
        let s = 1.0;
        let w = width(&font, "abcd ", s);
        let text = "ab cd efgh\nij";
        let r = rows(&font, text, s, w);
        let shown: Vec<&str> = r.iter().map(|(a, b)| &text[*a..*b]).collect();
        assert_eq!(shown, ["ab cd ", "efgh", "ij"]);
        let long = rows(&font, "abcdefghij", s, w);
        assert!(long.len() > 1, "a word wider than the row is broken: {long:?}");
        assert_eq!(long.first().map(|r| r.0), Some(0));
        assert_eq!(long.last().map(|r| r.1), Some(10));
    }

    #[test]
    fn a_one_line_view_scrolls_to_keep_the_caret_inside() {
        let font = FontData::builtin();
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: width(&font, "abc", 1.0),
            h: 1.0,
        };
        let text = "abcdefgh";
        assert_eq!(view(&font, text, 1.0, area, 1, 2).shift, 0.0);
        let v = view(&font, text, 1.0, area, 1, text.len());
        let caret = x_of(&font, text, 1.0, area, &v, v.rows[0], text.len());
        assert!((caret - area.w).abs() < 1e-5, "caret at the right edge: {caret}");
        let many = view(&font, "a\nb\nc\nd", 1.0, area, 2, 6);
        assert_eq!(many.first, 2, "the caret's row is the last one shown");
    }

    #[test]
    fn a_press_puts_the_caret_at_the_nearest_boundary() {
        let font = FontData::builtin();
        let f = Field {
            text: "abcd".into(),
            caret: 0,
            anchor: 0,
        };
        let r = Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: height(&font, 1.0, 1),
        };
        let area = inner(r, 1.0);
        let two = area.x + width(&font, "ab", 1.0);
        assert_eq!(caret_at(&font, &f, 1.0, r, 1, two + 0.01, r.h / 2.0), 2);
        assert_eq!(caret_at(&font, &f, 1.0, r, 1, -5.0, r.h / 2.0), 0);
        assert_eq!(caret_at(&font, &f, 1.0, r, 1, 50.0, r.h / 2.0), 4);
    }
}

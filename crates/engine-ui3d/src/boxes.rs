//! Containers inside a panel (decision 0532): `Row`, `Column`, `Grid`, `Scroll` and `Tabs`
//! items hold the items after them, so a whole screen is one flat item list and one entity.
//!
//! A container's subtree is contiguous: item `i` holds items `i + 1 .. end[i]`, and its direct
//! children are found by hopping from one child's end to the next. Widths flow down (a
//! container gives each child its width), heights flow up (a child's height is measured at that
//! width), then rectangles are placed top-down. Coordinates are panel meters, y down.
//!
//! Ownership: [`lay_out`] borrows the items and the font for one call and returns plain vectors
//! (one entry per item) that [`crate::layout::Layout`] owns. Nothing here keeps state between
//! calls; the layout cache of the runtime holds the result.

use crate::components::{UiCross, UiItem, UiWidget};
use crate::font::FontData;
use crate::layout::{Rect, default_height, row_height};

/// Containers nest at most this deep; a deeper one holds nothing (its `children` are ignored),
/// so a malformed list cannot recurse without bound.
pub const MAX_DEPTH: usize = 32;

/// Height of a tab bar for text size `s`, and the space under it.
pub fn tab_bar(s: f32) -> (f32, f32) {
    (2.0 * s, 0.3 * s)
}

/// The containers' shape of an item list: the end of each item's subtree and its parent.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tree {
    /// Item `i` holds items `i + 1 .. end[i]` (`end[i] == i + 1` for a widget).
    pub end: Vec<usize>,
    /// The container an item is directly in (`None` at the top: it flows in the panel).
    pub parent: Vec<Option<usize>>,
}

/// How many children a container item declares (0 for widgets).
pub fn declared(w: &UiWidget) -> u32 {
    match w {
        UiWidget::Row { children, .. }
        | UiWidget::Column { children, .. }
        | UiWidget::Grid { children, .. }
        | UiWidget::Scroll { children, .. }
        | UiWidget::Tabs { children, .. } => *children,
        _ => 0,
    }
}

/// True for the containers that only arrange (pointers and focus pass through them).
pub fn is_box(w: &UiWidget) -> bool {
    matches!(
        w,
        UiWidget::Row { .. } | UiWidget::Column { .. } | UiWidget::Grid { .. } | UiWidget::Scroll { .. }
    )
}

impl Tree {
    pub fn of(items: &[UiItem]) -> Self {
        let n = items.len();
        let mut t = Tree {
            end: (1..=n).collect(),
            parent: vec![None; n],
        };
        let mut i = 0;
        while i < n {
            i = t.subtree(items, i, None, 0);
        }
        t
    }

    /// Fills the subtree of item `i` (whose container is `parent`, `depth` deep) and returns
    /// its end.
    fn subtree(&mut self, items: &[UiItem], i: usize, parent: Option<usize>, depth: usize) -> usize {
        self.parent[i] = parent;
        let mut next = i + 1;
        if depth < MAX_DEPTH {
            for _ in 0..declared(&items[i].widget) {
                if next >= items.len() {
                    break;
                }
                next = self.subtree(items, next, Some(i), depth + 1);
            }
        }
        self.end[i] = next;
        next
    }

    /// The direct children of item `i`, in order.
    pub fn kids(&self, i: usize) -> Kids<'_> {
        Kids {
            tree: self,
            at: i + 1,
            end: self.end.get(i).copied().unwrap_or(i + 1),
        }
    }
}

/// Iterator over a container's direct children.
pub struct Kids<'a> {
    tree: &'a Tree,
    at: usize,
    end: usize,
}

impl Iterator for Kids<'_> {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        if self.at >= self.end {
            return None;
        }
        let c = self.at;
        self.at = self.tree.end[c].max(c + 1);
        Some(c)
    }
}

/// What [`lay_out`] fills for the items inside containers.
pub struct Placed {
    /// Item rectangles; entries of top-level items are given by the caller and kept.
    pub rects: Vec<Rect>,
    /// False for items not laid out: pages of `Tabs` that are not selected.
    pub placed: Vec<bool>,
    /// Height of a `Scroll` item's contents (0 for the rest), for clamping its scroll.
    pub content: Vec<f32>,
    /// A child reaches past the box of a container that does not scroll.
    pub overflow: bool,
}

/// Lays out containers. `top` lists the top-level items with the rectangles the panel's flow
/// gave them; every container among them places its subtree inside its rectangle.
pub struct Boxes<'a> {
    pub items: &'a [UiItem],
    pub tree: &'a Tree,
    pub font: &'a FontData,
    /// Text size of the panel (meters).
    pub s: f32,
}

impl Boxes<'_> {
    /// Width an item needs for its content, or `None` when it fills what it is given.
    pub fn natural(&self, i: usize) -> Option<f32> {
        let s = self.s;
        let text = |t: &str, size: f32| t.chars().map(|c| self.font.glyph(c).advance).sum::<f32>() * size;
        let widest = |opts: &[String]| opts.iter().map(|o| text(o, s)).fold(0.0f32, f32::max);
        Some(match &self.items[i].widget {
            UiWidget::Label { text: t, size, .. } => {
                let size = if *size > 0.0 { *size } else { s };
                t.split('\n').map(|l| text(l, size)).fold(0.0f32, f32::max)
            }
            UiWidget::Button { text: t, .. } => text(t, s) + 2.0 * s,
            UiWidget::Toggle { text: t, .. } => text(t, s) + 3.0 * s,
            UiWidget::Dropdown { options, .. } => widest(options) + 2.6 * s,
            UiWidget::Radio { options, columns, .. } => {
                let c = (*columns).max(1) as f32;
                (widest(options) + 1.8 * s) * c + 0.4 * s * (c - 1.0)
            }
            UiWidget::Icon { size, .. } => icon_size(*size, s),
            UiWidget::Spacer => 0.0,
            UiWidget::Row { padding, gap, .. } => {
                let mut w = 2.0 * padding;
                let mut n = 0;
                for c in self.tree.kids(i) {
                    w += self.natural(c)?;
                    n += 1;
                }
                w + gap * (n.max(1) - 1) as f32
            }
            UiWidget::Column { padding, .. } => {
                let mut w = 0.0f32;
                for c in self.tree.kids(i) {
                    w = w.max(self.natural(c)?);
                }
                w + 2.0 * padding
            }
            _ => return None,
        })
    }

    /// Height of item `i` laid out `w` wide: its own `height` when set.
    pub fn height(&self, i: usize, w: f32) -> f32 {
        let item = &self.items[i];
        if item.height > 0.0 {
            return item.height;
        }
        self.content_height(i, w)
    }

    /// Height item `i` needs `w` wide, ignoring its own `height`.
    fn content_height(&self, i: usize, w: f32) -> f32 {
        let s = self.s;
        match &self.items[i].widget {
            UiWidget::Row { gap, padding, .. } => {
                let widths = self.row_widths(i, (w - 2.0 * padding).max(0.0), *gap);
                let h = self
                    .tree
                    .kids(i)
                    .zip(widths)
                    .map(|(c, cw)| self.height(c, cw))
                    .fold(0.0f32, f32::max);
                h + 2.0 * padding
            }
            UiWidget::Column {
                gap, padding, align, ..
            } => self.stack_height(i, w, *gap, *padding, *align),
            UiWidget::Scroll { gap, padding, .. } => {
                self.stack_height(i, w, *gap, *padding, UiCross::Stretch)
            }
            UiWidget::Grid {
                columns,
                gap,
                padding,
                ..
            } => {
                let inner = (w - 2.0 * padding).max(0.0);
                let kids: Vec<usize> = self.tree.kids(i).collect();
                let (_, h) = self.flow(&kids, inner, *columns, *gap);
                h + 2.0 * padding
            }
            UiWidget::Tabs { .. } => {
                let (bar, under) = tab_bar(s);
                let page = self
                    .tree
                    .kids(i)
                    .map(|c| self.height(c, w))
                    .fold(0.0f32, f32::max);
                if self.tree.kids(i).next().is_some() {
                    bar + under + page
                } else {
                    bar
                }
            }
            widget => default_height(widget, s, self.font, w),
        }
    }

    fn stack_height(&self, i: usize, w: f32, gap: f32, padding: f32, align: UiCross) -> f32 {
        let inner = (w - 2.0 * padding).max(0.0);
        let mut h = 0.0;
        let mut n = 0;
        for c in self.tree.kids(i) {
            h += self.height(c, self.cross_width(c, inner, align));
            n += 1;
        }
        h + gap * (n.max(1) - 1) as f32 + 2.0 * padding
    }

    /// The width a column gives child `c` of `inner`.
    fn cross_width(&self, c: usize, inner: f32, align: UiCross) -> f32 {
        match align {
            UiCross::Stretch => inner,
            _ => self.natural(c).map_or(inner, |n| n.min(inner)),
        }
    }

    /// Widths of a row's children in `inner`: span 0 takes its natural width, the rest share
    /// what is left by span.
    fn row_widths(&self, i: usize, inner: f32, gap: f32) -> Vec<f32> {
        let kids: Vec<usize> = self.tree.kids(i).collect();
        let gaps = gap * (kids.len().max(1) - 1) as f32;
        let mut fixed = 0.0;
        let mut weight = 0u32;
        let natural: Vec<Option<f32>> = kids
            .iter()
            .map(|&c| {
                let n = if self.items[c].span == 0 {
                    self.natural(c)
                } else {
                    None
                };
                match n {
                    Some(v) => fixed += v,
                    None => weight += self.items[c].span.max(1),
                }
                n
            })
            .collect();
        let rest = (inner - gaps - fixed).max(0.0);
        kids.iter()
            .zip(natural)
            .map(|(&c, n)| {
                n.unwrap_or_else(|| rest * self.items[c].span.max(1) as f32 / weight.max(1) as f32)
            })
            .collect()
    }

    /// Grid flow of `kids` in `inner` width: their rectangles relative to the top-left corner,
    /// and the total height.
    fn flow(&self, kids: &[usize], inner: f32, columns: u32, gap: f32) -> (Vec<Rect>, f32) {
        let cols = columns.max(1) as usize;
        let col_w = ((inner - gap * (cols - 1) as f32) / cols as f32).max(0.0);
        let mut out = vec![Rect::default(); kids.len()];
        let (mut col, mut y, mut row_h) = (0usize, 0.0f32, 0.0f32);
        let mut started = false;
        for (k, &c) in kids.iter().enumerate() {
            let span = (self.items[c].span.max(1) as usize).min(cols);
            if col + span > cols {
                y += row_h + gap;
                col = 0;
                row_h = 0.0;
            }
            let w = span as f32 * col_w + (span - 1) as f32 * gap;
            let h = self.height(c, w);
            out[k] = Rect {
                x: col as f32 * (col_w + gap),
                y,
                w,
                h,
            };
            row_h = row_h.max(h);
            col += span;
            started = true;
        }
        (out, if started { y + row_h } else { 0.0 })
    }

    /// Places the subtree of every container among `top` into `p`.
    pub fn place_all(&self, top: &[usize], p: &mut Placed) {
        for &i in top {
            p.placed[i] = true;
            self.place(i, p, 0);
        }
    }

    /// Places the children of item `i` inside `p.rects[i]`.
    fn place(&self, i: usize, p: &mut Placed, depth: usize) {
        if depth >= MAX_DEPTH || self.tree.end[i] == i + 1 {
            return;
        }
        let r = p.rects[i];
        let s = self.s;
        let mut kids: Vec<(usize, Rect)> = Vec::new();
        let mut clamp_to: Option<Rect> = Some(r);
        match &self.items[i].widget {
            UiWidget::Row {
                gap, padding, align, ..
            } => {
                let inner = inset(r, *padding);
                let widths = self.row_widths(i, inner.w, *gap);
                let mut x = inner.x;
                for (c, w) in self.tree.kids(i).zip(widths) {
                    let own = self.height(c, w);
                    let stretch = *align == UiCross::Stretch && self.items[c].height <= 0.0;
                    let h = if stretch { inner.h } else { own };
                    let y = match align {
                        UiCross::Stretch | UiCross::Start => inner.y,
                        UiCross::Center => inner.y + (inner.h - h) / 2.0,
                        UiCross::End => inner.y + inner.h - h,
                    };
                    kids.push((c, Rect { x, y, w, h }));
                    x += w + gap;
                }
            }
            UiWidget::Column {
                gap, padding, align, ..
            } => {
                let inner = inset(r, *padding);
                self.stack(i, inner, 0.0, *gap, *align, &mut kids);
            }
            UiWidget::Scroll {
                gap, padding, scroll, ..
            } => {
                // Stacked from the top once, measuring each child once, then moved up by the
                // scroll clamped to the stack's height.
                let inner = inset(r, *padding);
                let bottom = self.stack(i, inner, 0.0, *gap, UiCross::Stretch, &mut kids);
                let content = (bottom - inner.y).max(0.0) + 2.0 * padding;
                p.content[i] = content;
                let shift = scroll.clamp(0.0, (content - r.h).max(0.0));
                for (_, cr) in &mut kids {
                    cr.y -= shift;
                }
                clamp_to = None;
            }
            UiWidget::Grid {
                columns,
                gap,
                padding,
                ..
            } => {
                let inner = inset(r, *padding);
                let list: Vec<usize> = self.tree.kids(i).collect();
                let (rects, _) = self.flow(&list, inner.w, *columns, *gap);
                for (c, cr) in list.into_iter().zip(rects) {
                    kids.push((
                        c,
                        Rect {
                            x: inner.x + cr.x,
                            y: inner.y + cr.y,
                            ..cr
                        },
                    ));
                }
            }
            UiWidget::Tabs { selected, .. } => {
                let (bar, under) = tab_bar(s);
                if let Some(c) = self
                    .tree
                    .kids(i)
                    .nth(usize::try_from(*selected).unwrap_or(usize::MAX))
                {
                    let y = r.y + bar + under;
                    let h = if self.items[c].height > 0.0 {
                        self.items[c].height
                    } else {
                        (r.y + r.h - y).max(self.height(c, r.w))
                    };
                    kids.push((c, Rect { x: r.x, y, w: r.w, h }));
                }
            }
            _ => {}
        }
        for (c, cr) in kids {
            if let Some(b) = clamp_to
                && (cr.x < b.x - 1e-4
                    || cr.y < b.y - 1e-4
                    || cr.x + cr.w > b.x + b.w + 1e-4
                    || cr.y + cr.h > b.y + b.h + 1e-4)
            {
                p.overflow = true;
            }
            p.rects[c] = cr;
            p.placed[c] = true;
            self.place(c, p, depth + 1);
        }
    }

    /// Children of `i` stacked in `inner` from `shift` meters above its top; returns the bottom
    /// of the last one (`inner.y - shift` with none).
    fn stack(
        &self,
        i: usize,
        inner: Rect,
        shift: f32,
        gap: f32,
        align: UiCross,
        out: &mut Vec<(usize, Rect)>,
    ) -> f32 {
        let mut y = inner.y - shift;
        let mut bottom = y;
        for c in self.tree.kids(i) {
            let w = self.cross_width(c, inner.w, align);
            let h = self.height(c, w);
            let x = match align {
                UiCross::Stretch | UiCross::Start => inner.x,
                UiCross::Center => inner.x + (inner.w - w) / 2.0,
                UiCross::End => inner.x + inner.w - w,
            };
            out.push((c, Rect { x, y, w, h }));
            bottom = y + h;
            y += h + gap;
        }
        bottom
    }
}

/// Side of an icon `size` meters (0: the text size `s`).
pub fn icon_size(size: f32, s: f32) -> f32 {
    if size > 0.0 { size } else { s }
}

fn inset(r: Rect, p: f32) -> Rect {
    Rect {
        x: r.x + p,
        y: r.y + p,
        w: (r.w - 2.0 * p).max(0.0),
        h: (r.h - 2.0 * p).max(0.0),
    }
}

/// The part of `a` inside `b`, or `None`.
pub fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    (x1 > x0 && y1 > y0).then_some(Rect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    })
}

/// The innermost `Scroll` shown under panel point (`x`, `y`): the one a wheel there moves.
pub fn scroll_under(items: &[UiItem], lay: &crate::layout::Layout, x: f32, y: f32) -> Option<usize> {
    (0..items.len()).rev().find(|&k| {
        matches!(items[k].widget, UiWidget::Scroll { .. })
            && lay.shown[k]
            && lay.rects[k].contains(x, y)
            && lay.clip[k].is_none_or(|c| c.contains(x, y))
    })
}

/// Rows of a radio group of `n` options `columns` across.
pub fn radio_rows(n: usize, columns: u32) -> usize {
    n.div_ceil(columns.max(1) as usize)
}

/// The rectangle of option `k` of a radio group in item rectangle `r`.
pub fn radio_rect(r: Rect, s: f32, columns: u32, k: usize) -> Rect {
    let c = columns.max(1) as usize;
    let gap = 0.4 * s;
    let w = ((r.w - gap * (c - 1) as f32) / c as f32).max(0.0);
    let rh = row_height(s);
    Rect {
        x: r.x + (k % c) as f32 * (w + gap),
        y: r.y + (k / c) as f32 * rh,
        w,
        h: rh,
    }
}

/// The tab of a `Tabs` bar under panel point (`x`, `y`), for `n` tabs in item rectangle `r`.
pub fn tab_at(r: Rect, s: f32, n: usize, x: f32, y: f32) -> Option<usize> {
    let (bar, _) = tab_bar(s);
    if n == 0 || y < r.y || y > r.y + bar || x < r.x || x > r.x + r.w {
        return None;
    }
    Some((((x - r.x) / (r.w / n as f32)) as usize).min(n - 1))
}

/// Where an open dropdown in item rectangle `r` shows its `n` rows: below the item, or above
/// it when there is no room below the panel's `bottom`.
pub fn dropdown_list(r: Rect, s: f32, n: usize, bottom: f32) -> Rect {
    let h = n as f32 * row_height(s);
    let below = r.y + r.h;
    let y = if below + h > bottom && r.y - h >= 0.0 {
        r.y - h
    } else {
        below
    };
    Rect { x: r.x, y, w: r.w, h }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::UiItem;

    fn label(id: &str) -> UiItem {
        UiItem::new(
            id,
            UiWidget::Label {
                text: id.into(),
                size: 0.0,
                align: crate::components::UiAlign::Left,
            },
        )
    }

    fn row(children: u32) -> UiItem {
        UiItem::new(
            "row",
            UiWidget::Row {
                children,
                gap: 0.0,
                padding: 0.0,
                align: UiCross::Stretch,
            },
        )
    }

    #[test]
    fn subtrees_are_contiguous_and_nest() {
        // row(a, row(b, c), d) e
        let items = vec![
            row(3),
            label("a"),
            row(2),
            label("b"),
            label("c"),
            label("d"),
            label("e"),
        ];
        let t = Tree::of(&items);
        assert_eq!(t.end, vec![6, 2, 5, 4, 5, 6, 7]);
        assert_eq!(
            t.parent,
            vec![None, Some(0), Some(0), Some(2), Some(2), Some(0), None]
        );
        assert_eq!(t.kids(0).collect::<Vec<_>>(), vec![1, 2, 5]);
        assert_eq!(t.kids(2).collect::<Vec<_>>(), vec![3, 4]);
    }

    #[test]
    fn a_container_past_the_end_takes_what_is_there() {
        let items = vec![row(5), label("a")];
        let t = Tree::of(&items);
        assert_eq!(t.end, vec![2, 2]);
    }

    #[test]
    fn nesting_is_bounded() {
        let mut items: Vec<UiItem> = (0..100).map(|_| row(1)).collect();
        items.push(label("deep"));
        let t = Tree::of(&items);
        // The 33rd container holds nothing, so the rest flow at the top.
        assert_eq!(t.end[0], MAX_DEPTH + 1);
        assert_eq!(t.parent[MAX_DEPTH + 1], None);
    }

    #[test]
    fn dropdowns_open_upward_when_there_is_no_room_below() {
        let r = Rect {
            x: 0.0,
            y: 0.5,
            w: 0.2,
            h: 0.05,
        };
        assert_eq!(dropdown_list(r, 0.02, 3, 1.0).y, 0.55);
        assert!((dropdown_list(r, 0.02, 3, 0.6).y - (0.5 - 0.09)).abs() < 1e-6);
    }
}

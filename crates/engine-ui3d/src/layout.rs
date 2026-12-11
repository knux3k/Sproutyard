//! Layout and mesh of one panel. Coordinates here are meters with the origin at the panel's
//! top-left corner and y pointing down; [`crate::module`] moves them into the world.

use crate::components::{UiAlign, UiContent, UiPanel, UiWidget};
use crate::font::FontData;
use engine_core::spatial::Color;

/// A rectangle (top-left corner, size) in panel meters.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    /// One rectangle per item, in item order.
    pub rects: Vec<Rect>,
    /// Some item ends below the panel (it is not drawn).
    pub overflow: bool,
}

/// A coloured, textured rectangle of the panel mesh. `layer` orders coplanar quads (0 is the
/// back); `uv` is `[u0, v0, u1, v1]` with v0 at the bottom edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub rect: Rect,
    pub uv: [f32; 4],
    pub color: [f32; 4],
    pub layer: u8,
}

/// What a pointer is doing to a panel's items (changes colours only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PanelState {
    pub hover: Option<usize>,
    pub hover_row: Option<usize>,
    pub pressed: Option<usize>,
    /// The item a player's focus is on (decision 0526): drawn with a ring.
    pub focus: Option<usize>,
    /// The slot a pointer is on, as (item, slot) (decision 0536).
    pub hover_slot: Option<(usize, usize)>,
    /// The slot being dragged, as (item, slot): drawn lifted.
    pub drag: Option<(usize, usize)>,
    /// Hash of the tooltip or drag ghost drawn over the panel (0: none), so a changed one
    /// builds a new mesh (decision 0537).
    pub overlay: u64,
    /// The text field being edited (decision 0513): drawn with its caret.
    pub editing: Option<usize>,
}

fn default_height(w: &UiWidget, s: f32, font: &FontData, width: f32) -> f32 {
    match w {
        UiWidget::Label { text, size, .. } => {
            let s = if *size > 0.0 { *size } else { s };
            wrap(font, text, s, width).len().max(1) as f32 * font.line_height * s
        }
        UiWidget::Button { .. } => 2.0 * s,
        UiWidget::Toggle { .. } => 1.6 * s,
        UiWidget::Slider { .. } => 2.4 * s,
        UiWidget::Progress { .. } => 1.6 * s,
        UiWidget::List { visible, .. } => (*visible).max(1) as f32 * row_height(s),
        UiWidget::Slots { slots, columns, .. } => {
            let (cell, gap) = slot_grid(width, s, *columns);
            let rows = slots.len().div_ceil((*columns).max(1) as usize);
            if rows == 0 {
                s
            } else {
                rows as f32 * cell + (rows - 1) as f32 * gap
            }
        }
        UiWidget::TextField { lines, .. } => crate::text_field::height(font, s, *lines),
        UiWidget::Spacer => s,
    }
}

/// Cell size and gap of a slot grid `width` wide with `columns` across, for text size `s`.
pub fn slot_grid(width: f32, s: f32, columns: u32) -> (f32, f32) {
    let c = columns.max(1) as f32;
    let gap = 0.2 * s;
    (((width - gap * (c - 1.0)) / c).max(0.0), gap)
}

/// The rectangle of slot `i` of a grid inside item rectangle `r`.
pub fn slot_rect(r: Rect, s: f32, columns: u32, i: usize) -> Rect {
    let (cell, gap) = slot_grid(r.w, s, columns);
    let c = columns.max(1) as usize;
    Rect {
        x: r.x + (i % c) as f32 * (cell + gap),
        y: r.y + (i / c) as f32 * (cell + gap),
        w: cell,
        h: cell,
    }
}

/// The slot of an `n`-slot grid at panel point (`x`, `y`); None in a gap or outside.
pub fn slot_at(r: Rect, s: f32, columns: u32, n: usize, x: f32, y: f32) -> Option<usize> {
    let (cell, gap) = slot_grid(r.w, s, columns);
    let step = cell + gap;
    if step <= 0.0 || x < r.x || y < r.y {
        return None;
    }
    let (col, row) = (((x - r.x) / step) as usize, ((y - r.y) / step) as usize);
    let i = row * columns.max(1) as usize + col;
    (col < columns.max(1) as usize && i < n && slot_rect(r, s, columns, i).contains(x, y)).then_some(i)
}

/// Height of one list row for text size `s`.
pub fn row_height(s: f32) -> f32 {
    1.5 * s
}

/// The slider track of an item rectangle: `(left, right, centre y)`; the knob travels
/// between left and right.
pub fn slider_track(r: Rect, s: f32) -> (f32, f32, f32) {
    (r.x + 0.5 * s, r.x + r.w - 0.5 * s, r.y + r.h - 0.7 * s)
}

pub fn compute(panel: &UiPanel, content: &UiContent, font: &FontData) -> Layout {
    let cols = panel.columns.max(1) as usize;
    let inner_w = (panel.size.x - 2.0 * panel.padding).max(0.0);
    let col_w = ((inner_w - panel.gap * (cols - 1) as f32) / cols as f32).max(0.0);
    let mut rects = vec![Rect::default(); content.items.len()];
    let (mut col, mut y, mut row_h) = (0usize, panel.padding, 0.0f32);
    let mut row: Vec<usize> = Vec::new();
    let mut overflow = false;
    let finish_row = |row: &mut Vec<usize>, rects: &mut [Rect], y: &mut f32, row_h: &mut f32| {
        for &i in row.iter() {
            rects[i].y = *y;
            // Items in a row share its height.
            rects[i].h = rects[i].h.max(0.0);
        }
        *y += *row_h + panel.gap;
        *row_h = 0.0;
        row.clear();
    };
    for (i, item) in content.items.iter().enumerate() {
        let span = (item.span.max(1) as usize).min(cols);
        if col + span > cols {
            finish_row(&mut row, &mut rects, &mut y, &mut row_h);
            col = 0;
        }
        let w = span as f32 * col_w + (span - 1) as f32 * panel.gap;
        let h = if item.height > 0.0 {
            item.height
        } else {
            default_height(&item.widget, panel.text_size, font, w)
        };
        rects[i] = Rect {
            x: panel.padding + col as f32 * (col_w + panel.gap),
            y: 0.0,
            w,
            h,
        };
        row.push(i);
        row_h = row_h.max(h);
        col += span;
    }
    finish_row(&mut row, &mut rects, &mut y, &mut row_h);
    let bottom = panel.size.y - panel.padding;
    for r in &rects {
        if r.y + r.h > bottom + 1e-4 {
            overflow = true;
        }
    }
    Layout { rects, overflow }
}

/// Splits `text` into lines of at most `max_w` meters at size `s` (words are not broken
/// unless one is wider than the line). `\n` starts a new line.
pub fn wrap(font: &FontData, text: &str, s: f32, max_w: f32) -> Vec<String> {
    let width = |t: &str| t.chars().map(|c| font.glyph(c).advance).sum::<f32>() * s;
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if width(&candidate) <= max_w || line.is_empty() {
                line = candidate;
            } else {
                lines.push(std::mem::take(&mut line));
                line = word.to_string();
            }
        }
        lines.push(line);
    }
    lines
}

fn rgba(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

struct Builder<'a> {
    font: &'a FontData,
    out: Vec<Quad>,
}

impl Builder<'_> {
    fn rect(&mut self, rect: Rect, color: [f32; 4], layer: u8) {
        if color[3] <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let [u, v] = self.font.white_uv;
        self.out.push(Quad {
            rect,
            uv: [u, v, u, v],
            color,
            layer,
        });
    }

    /// Draws one line of text; returns its width. `y` is the top of the line.
    fn line(&mut self, text: &str, s: f32, x: f32, y: f32, color: [f32; 4], layer: u8) -> f32 {
        let baseline = y + self.font.ascent * s;
        let mut pen = x;
        for c in text.chars() {
            let g = *self.font.glyph(c);
            if c != ' ' {
                self.out.push(Quad {
                    rect: Rect {
                        x: pen + g.rect[0] * s,
                        y: baseline - g.rect[3] * s,
                        w: (g.rect[2] - g.rect[0]) * s,
                        h: (g.rect[3] - g.rect[1]) * s,
                    },
                    uv: [g.uv[0], g.uv[1], g.uv[2], g.uv[3]],
                    color,
                    layer,
                });
            }
            pen += g.advance * s;
        }
        pen - x
    }

    /// One line of text whose glyphs are cut to `x0..x1` (a text field's box): glyphs outside
    /// are dropped and glyphs across an edge are cropped, texture coordinates with them.
    #[allow(clippy::too_many_arguments)]
    fn clipped(
        &mut self,
        text: &str,
        s: f32,
        x: f32,
        y: f32,
        (x0, x1): (f32, f32),
        color: [f32; 4],
        layer: u8,
    ) {
        let baseline = y + self.font.ascent * s;
        let mut pen = x;
        for c in text.chars() {
            let g = *self.font.glyph(c);
            let (gx0, gx1) = (pen + g.rect[0] * s, pen + g.rect[2] * s);
            pen += g.advance * s;
            if c == ' ' || gx1 <= x0 || gx0 >= x1 || gx1 <= gx0 {
                continue;
            }
            let (cx0, cx1) = (gx0.max(x0), gx1.min(x1));
            let du = g.uv[2] - g.uv[0];
            let (f0, f1) = ((cx0 - gx0) / (gx1 - gx0), (cx1 - gx0) / (gx1 - gx0));
            self.out.push(Quad {
                rect: Rect {
                    x: cx0,
                    y: baseline - g.rect[3] * s,
                    w: cx1 - cx0,
                    h: (g.rect[3] - g.rect[1]) * s,
                },
                uv: [g.uv[0] + du * f0, g.uv[1], g.uv[0] + du * f1, g.uv[3]],
                color,
                layer,
            });
        }
    }

    fn width(&self, text: &str, s: f32) -> f32 {
        text.chars().map(|c| self.font.glyph(c).advance).sum::<f32>() * s
    }

    /// Text on one line, placed inside `r` by `align`, centred vertically.
    fn aligned(&mut self, text: &str, s: f32, r: Rect, align: UiAlign, color: [f32; 4], layer: u8) {
        let w = self.width(text, s);
        let x = match align {
            UiAlign::Left => r.x,
            UiAlign::Center => r.x + (r.w - w) / 2.0,
            UiAlign::Right => r.x + r.w - w,
        };
        let y = r.y + (r.h - self.font.line_height * s) / 2.0;
        self.line(text, s, x, y, color, layer);
    }
}

/// A frame of thickness `t` just outside `r` (the focus ring, decision 0526). Layer 1, beside
/// widget fills, which it never covers.
fn focus_ring(b: &mut Builder, r: Rect, t: f32, color: [f32; 4]) {
    let (x0, y0, x1, y1) = (r.x - t, r.y - t, r.x + r.w + t, r.y + r.h + t);
    for side in [
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: t,
        },
        Rect {
            x: x0,
            y: y1 - t,
            w: x1 - x0,
            h: t,
        },
        Rect {
            x: x0,
            y: r.y,
            w: t,
            h: r.h,
        },
        Rect {
            x: x1 - t,
            y: r.y,
            w: t,
            h: r.h,
        },
    ] {
        b.rect(side, color, 1);
    }
}

/// The quads of a panel, back to front.
pub fn mesh(
    panel: &UiPanel,
    content: &UiContent,
    layout: &Layout,
    font: &FontData,
    state: PanelState,
) -> Vec<Quad> {
    let mut b = Builder {
        font,
        out: Vec::new(),
    };
    let full = Rect {
        x: 0.0,
        y: 0.0,
        w: panel.size.x,
        h: panel.size.y,
    };
    b.rect(full, rgba(panel.background), 0);
    let s0 = panel.text_size;
    let (text, widget, hover, accent) = (
        rgba(panel.text_color),
        rgba(panel.widget),
        rgba(panel.hover),
        rgba(panel.accent),
    );
    let bottom = panel.size.y - panel.padding;
    for (i, item) in content.items.iter().enumerate() {
        let r = layout.rects[i];
        if r.y + r.h > bottom + 1e-4 {
            continue;
        }
        let focused = state.focus == Some(i);
        let hot = state.hover == Some(i) || focused;
        let down = state.pressed == Some(i);
        if focused {
            focus_ring(&mut b, r, 0.12 * s0, accent);
        }
        let fill = if down {
            accent
        } else if hot {
            hover
        } else {
            widget
        };
        match &item.widget {
            UiWidget::Label { text: t, size, align } => {
                let s = if *size > 0.0 { *size } else { s0 };
                for (n, line) in wrap(font, t, s, r.w).iter().enumerate() {
                    let lr = Rect {
                        x: r.x,
                        y: r.y + n as f32 * font.line_height * s,
                        w: r.w,
                        h: font.line_height * s,
                    };
                    b.aligned(line, s, lr, *align, text, 2);
                }
            }
            UiWidget::Button { text: t, .. } => {
                b.rect(r, fill, 1);
                b.aligned(t, s0, r, UiAlign::Center, text, 2);
            }
            UiWidget::Toggle { text: t, on } => {
                b.aligned(t, s0, r, UiAlign::Left, text, 2);
                let track = Rect {
                    x: r.x + r.w - 2.0 * s0,
                    y: r.y + r.h / 2.0 - 0.5 * s0,
                    w: 2.0 * s0,
                    h: s0,
                };
                b.rect(
                    track,
                    if *on {
                        accent
                    } else if hot {
                        hover
                    } else {
                        widget
                    },
                    1,
                );
                let knob = Rect {
                    x: if *on {
                        track.x + track.w - s0 + 0.12 * s0
                    } else {
                        track.x + 0.12 * s0
                    },
                    y: track.y + 0.12 * s0,
                    w: 0.76 * s0,
                    h: 0.76 * s0,
                };
                b.rect(knob, text, 2);
            }
            UiWidget::Slider {
                text: t,
                min,
                max,
                value,
            } => {
                let top = Rect {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: 1.2 * s0,
                };
                b.aligned(t, s0, top, UiAlign::Left, text, 2);
                b.aligned(&format!("{value:.2}"), s0, top, UiAlign::Right, text, 2);
                let (l, rt, cy) = slider_track(r, s0);
                let track = Rect {
                    x: l,
                    y: cy - 0.15 * s0,
                    w: rt - l,
                    h: 0.3 * s0,
                };
                b.rect(track, fill, 1);
                let f = if max > min {
                    ((value - min) / (max - min)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                b.rect(
                    Rect {
                        w: track.w * f,
                        ..track
                    },
                    accent,
                    2,
                );
                let kx = l + (rt - l) * f;
                b.rect(
                    Rect {
                        x: kx - 0.4 * s0,
                        y: cy - 0.4 * s0,
                        w: 0.8 * s0,
                        h: 0.8 * s0,
                    },
                    text,
                    3,
                );
            }
            UiWidget::Progress { text: t, value } => {
                b.rect(r, widget, 1);
                b.rect(
                    Rect {
                        w: r.w * value.clamp(0.0, 1.0),
                        ..r
                    },
                    accent,
                    2,
                );
                b.aligned(t, s0, r, UiAlign::Center, text, 3);
            }
            UiWidget::List {
                rows,
                visible,
                scroll,
                selected,
            } => {
                let rh = row_height(s0);
                let first = scroll.max(0.0) as usize;
                for n in 0..(*visible).max(1) as usize {
                    let Some(row) = rows.get(first + n) else { break };
                    let rr = Rect {
                        x: r.x,
                        y: r.y + n as f32 * rh,
                        w: r.w,
                        h: rh,
                    };
                    let idx = (first + n) as i32;
                    let color = if *selected == idx {
                        accent
                    } else if hot && state.hover_row == Some(first + n) {
                        hover
                    } else {
                        widget
                    };
                    b.rect(
                        Rect {
                            h: rh - 0.1 * s0,
                            ..rr
                        },
                        color,
                        1,
                    );
                    let tr = Rect {
                        x: rr.x + 0.4 * s0,
                        w: rr.w - 0.8 * s0,
                        ..rr
                    };
                    b.aligned(row, s0, tr, UiAlign::Left, text, 2);
                }
            }
            UiWidget::Slots {
                slots,
                columns,
                selected,
            } => {
                for (n, name) in slots.iter().enumerate() {
                    let cr = slot_rect(r, s0, *columns, n);
                    let lifted = state.drag == Some((i, n));
                    let color = if lifted {
                        [widget[0] * 0.5, widget[1] * 0.5, widget[2] * 0.5, widget[3]]
                    } else if *selected == n as i32 {
                        accent
                    } else if state.hover_slot == Some((i, n)) {
                        hover
                    } else {
                        widget
                    };
                    b.rect(cr, color, 1);
                    if !name.is_empty() && !lifted {
                        // The name must fit its cell: smaller text for a narrow one.
                        let w = b.width(name, s0);
                        let s = if w > cr.w * 0.9 { s0 * cr.w * 0.9 / w } else { s0 };
                        b.aligned(name, s, cr, UiAlign::Center, text, 2);
                    }
                }
            }
            UiWidget::TextField {
                text: t,
                hint,
                lines,
                caret,
                anchor,
                ..
            } => {
                let field = crate::text_field::Field {
                    text: t.clone(),
                    caret: *caret,
                    anchor: *anchor,
                };
                let editing = state.editing == Some(i);
                text_field(&mut b, r, s0, &field, hint, *lines, editing, [fill, text, accent]);
            }
            UiWidget::Spacer => {}
        }
    }
    b.out
}

/// A text field (decision 0513): its box, the selection, the visible rows cut to the box, the
/// hint while empty and the caret while it is edited. `colors` is `[box, text, accent]`.
#[allow(clippy::too_many_arguments)]
fn text_field(
    b: &mut Builder,
    r: Rect,
    s: f32,
    f: &crate::text_field::Field,
    hint: &str,
    lines: u32,
    editing: bool,
    [fill, text, accent]: [[f32; 4]; 3],
) {
    use crate::text_field::{byte_at, inner, view, x_of};
    b.rect(r, fill, 1);
    let area = inner(r, s);
    let lh = b.font.line_height * s;
    let clip = (area.x, area.x + area.w);
    if f.text.is_empty() && !hint.is_empty() {
        let dim = [text[0], text[1], text[2], text[3] * 0.45];
        b.clipped(hint, s, area.x, area.y, clip, dim, 2);
    }
    let caret = byte_at(&f.text, f.caret);
    let v = view(b.font, &f.text, s, area, lines, caret);
    let (sa, sb) = f.selection();
    let (sa, sb) = (byte_at(&f.text, sa), byte_at(&f.text, sb));
    let shown = v
        .rows
        .iter()
        .enumerate()
        .skip(v.first)
        .take(lines.max(1) as usize);
    for (n, &(a, e)) in shown {
        let y = area.y + (n - v.first) as f32 * lh;
        if sa < sb && sa <= e && sb > a {
            let x0 = x_of(b.font, &f.text, s, area, &v, (a, e), sa).max(clip.0);
            let x1 = x_of(b.font, &f.text, s, area, &v, (a, e), sb).min(clip.1);
            let sel = [accent[0], accent[1], accent[2], accent[3] * 0.5];
            b.rect(
                Rect {
                    x: x0,
                    y,
                    w: x1 - x0,
                    h: lh,
                },
                sel,
                2,
            );
        }
        let x = x_of(b.font, &f.text, s, area, &v, (a, e), a);
        b.clipped(&f.text[a..e], s, x, y, clip, text, 3);
    }
    if editing {
        let row = crate::text_field::caret_row(&v.rows, caret);
        if let Some(&rr) = v.rows.get(row) {
            let x = x_of(b.font, &f.text, s, area, &v, rr, caret);
            let w = 0.08 * s;
            b.rect(
                Rect {
                    x: x.min(clip.1 - w).max(clip.0),
                    y: area.y + (row.saturating_sub(v.first)) as f32 * lh,
                    w,
                    h: lh,
                },
                text,
                3,
            );
        }
    }
}

/// What is drawn over a panel besides its items (decision 0537).
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    /// A dragged slot's name at the pointer, else a tooltip.
    pub ghost: bool,
    pub text: String,
    /// The pointer for a ghost; the left edge and the top of a tooltip.
    pub x: f32,
    pub y: f32,
}

impl Overlay {
    /// A number that changes with what is drawn (positions to a tenth of a millimetre), never 0.
    pub fn key(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ u64::from(self.ghost);
        let mut feed = |b: u8| {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        self.text.bytes().for_each(&mut feed);
        for v in [(self.x * 10_000.0) as i32, (self.y * 10_000.0) as i32] {
            v.to_le_bytes().into_iter().for_each(&mut feed);
        }
        h | 1
    }
}

/// The quads of an [`Overlay`], layers above every widget.
pub fn overlay_quads(panel: &UiPanel, font: &FontData, o: &Overlay) -> Vec<Quad> {
    let s = panel.text_size * 0.8;
    let mut b = Builder {
        font,
        out: Vec::new(),
    };
    let pad = 0.4 * s;
    let w = b.width(&o.text, s) + 2.0 * pad;
    let h = font.line_height * s + 2.0 * pad;
    let (x, y, fill) = if o.ghost {
        (o.x - w / 2.0, o.y - h / 2.0, rgba(panel.accent))
    } else {
        // Inside the panel's width, so a tip at the right edge does not leave it.
        let x = o.x.min(panel.size.x - w).max(0.0);
        (x, o.y, rgba(panel.hover))
    };
    let r = Rect { x, y, w, h };
    b.rect(r, fill, 4);
    b.aligned(&o.text, s, r, UiAlign::Center, rgba(panel.text_color), 5);
    b.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::UiItem;

    /// The focus ring (decision 0526) adds four quads around the focused item and nothing
    /// else: without focus the mesh is what it was.
    #[test]
    fn focus_adds_a_ring_and_nothing_else() {
        let font = FontData::builtin();
        let panel = UiPanel::default();
        let content = UiContent {
            items: vec![UiItem::new(
                "ok",
                UiWidget::Button {
                    text: "OK".into(),
                    action: String::new(),
                },
            )],
        };
        let lay = compute(&panel, &content, &font);
        let plain = mesh(&panel, &content, &lay, &font, PanelState::default());
        let hovered = PanelState {
            hover: Some(0),
            ..Default::default()
        };
        let focused = PanelState {
            focus: Some(0),
            ..Default::default()
        };
        let ring = mesh(&panel, &content, &lay, &font, focused);
        assert_eq!(ring.len(), plain.len() + 4);
        let r = lay.rects[0];
        let sides: Vec<&Quad> = ring
            .iter()
            .filter(|q| !mesh(&panel, &content, &lay, &font, hovered).contains(q))
            .collect();
        assert_eq!(sides.len(), 4, "{sides:?}");
        for q in sides {
            assert_eq!(q.color, rgba(panel.accent));
            // Outside the item, never over it.
            let inside = q.rect.x >= r.x
                && q.rect.x + q.rect.w <= r.x + r.w
                && q.rect.y >= r.y
                && q.rect.y + q.rect.h <= r.y + r.h;
            assert!(!inside, "{q:?} {r:?}");
        }
    }
}

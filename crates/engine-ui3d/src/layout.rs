//! Layout and mesh of one panel. Coordinates here are meters with the origin at the panel's
//! top-left corner and y pointing down; [`crate::module`] moves them into the world.

use crate::boxes::{self, Boxes, Placed, Tree};
use crate::components::{UiAlign, UiContent, UiPanel, UiSkin, UiTheme, UiWidget};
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
    /// Some item ends below the panel (it is not drawn), or a child reaches past the box of a
    /// container that does not scroll (decision 0532).
    pub overflow: bool,
    /// Laid out and inside the panel: focus can visit it (decision 0532). False below the
    /// bottom padding and on pages of `Tabs` that are not selected.
    pub live: Vec<bool>,
    /// Live and at least partly visible: it is drawn and pointers find it.
    pub shown: Vec<bool>,
    /// The visible area of an item inside a `Scroll` (`None` elsewhere): drawing is cut to it
    /// and pointers outside it miss.
    pub clip: Vec<Option<Rect>>,
    /// Which items each container holds.
    pub tree: Tree,
    /// Height of a `Scroll` item's contents (0 for the rest).
    pub content: Vec<f32>,
}

/// A coloured, textured rectangle of the panel mesh. `layer` orders coplanar quads (0 is the
/// back); `uv` is `[u0, v0, u1, v1]` with v0 at the bottom edge. `image` indexes
/// [`Mesh::images`] (0: the font atlas). A negative `color` alpha draws the image's own colours
/// tinted by `color` instead of reading it as a distance field (decision 0533).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub rect: Rect,
    pub uv: [f32; 4],
    pub color: [f32; 4],
    pub layer: u8,
    pub image: u8,
}

/// The quads of a panel and the images they use: `images[0]` is the font atlas.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    pub quads: Vec<Quad>,
    pub images: Vec<String>,
}

impl Mesh {
    /// True when every quad reads the font atlas (every panel without the new looks).
    pub fn one_image(&self) -> bool {
        self.images.len() <= 1
    }
}

/// The image of rounded corners and round marks: a disc as a distance field.
pub const ROUND_IMAGE: &str = "builtin:round";
/// Half the disc of [`ROUND_IMAGE`] in texture coordinates.
const ROUND_UV: f32 = engine_assets::ROUND_RADIUS / 64.0;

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

/// Height of a widget `width` wide whose item gives none, for text size `s`. Containers are
/// measured by [`crate::boxes`].
pub(crate) fn default_height(w: &UiWidget, s: f32, font: &FontData, width: f32) -> f32 {
    match w {
        UiWidget::Label { text, size, .. } => {
            let s = if *size > 0.0 { *size } else { s };
            line_count(font, text, s, width).max(1) as f32 * font.line_height * s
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
        UiWidget::Dropdown { .. } => 2.0 * s,
        UiWidget::Radio { options, columns, .. } => {
            boxes::radio_rows(options.len(), *columns).max(1) as f32 * row_height(s)
        }
        UiWidget::Image { .. } => width,
        UiWidget::Icon { size, .. } => boxes::icon_size(*size, s),
        UiWidget::Tabs { .. } => boxes::tab_bar(s).0,
        UiWidget::Row { .. } | UiWidget::Column { .. } | UiWidget::Grid { .. } | UiWidget::Scroll { .. } => {
            0.0
        }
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
    let items = &content.items;
    let n = items.len();
    let tree = Tree::of(items);
    let bx = Boxes {
        items,
        tree: &tree,
        font,
        s: panel.text_size,
    };
    // Top-level items flow across the panel's columns; containers among them place their own
    // children afterwards. Without containers every item is top-level, as before them.
    let top: Vec<usize> = (0..n).filter(|&i| tree.parent[i].is_none()).collect();
    let cols = panel.columns.max(1) as usize;
    let inner_w = (panel.size.x - 2.0 * panel.padding).max(0.0);
    let col_w = ((inner_w - panel.gap * (cols - 1) as f32) / cols as f32).max(0.0);
    let mut rects = vec![Rect::default(); n];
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
    for &i in &top {
        let item = &items[i];
        let span = (item.span.max(1) as usize).min(cols);
        if col + span > cols {
            finish_row(&mut row, &mut rects, &mut y, &mut row_h);
            col = 0;
        }
        let w = span as f32 * col_w + (span - 1) as f32 * panel.gap;
        let h = bx.height(i, w);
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
    let mut placed = Placed {
        rects,
        placed: vec![false; n],
        content: vec![0.0; n],
        overflow: false,
    };
    bx.place_all(&top, &mut placed);
    let Placed {
        rects,
        placed,
        content: heights,
        overflow: boxed,
    } = placed;
    let bottom = panel.size.y - panel.padding;
    let (mut live, mut shown) = (vec![false; n], vec![false; n]);
    // Laid out at all: not on a page of `Tabs` that is not selected, nor inside one.
    let mut reach = vec![false; n];
    let mut clip: Vec<Option<Rect>> = vec![None; n];
    // What a `Scroll` shows of its children: its rectangle, never below the bottom padding.
    let area = Rect {
        x: 0.0,
        y: 0.0,
        w: panel.size.x,
        h: bottom.max(0.0),
    };
    // Parents come before their children, so one pass in item order sees each parent first.
    for i in 0..n {
        let r = rects[i];
        let (parent_reach, inherited) = match tree.parent[i] {
            None => (true, None),
            Some(p) => {
                let c = if matches!(items[p].widget, UiWidget::Scroll { .. }) {
                    let own = boxes::intersect(rects[p], area).unwrap_or_default();
                    Some(match clip[p] {
                        Some(pc) => boxes::intersect(own, pc).unwrap_or_default(),
                        None => own,
                    })
                } else {
                    clip[p]
                };
                (reach[p], c)
            }
        };
        let below = r.y + r.h > bottom + 1e-4;
        if below && placed[i] && inherited.is_none() {
            overflow = true;
        }
        reach[i] = placed[i] && parent_reach;
        clip[i] = inherited;
        // Each item is judged by its own rectangle: a tall container past the bottom still lets
        // the children that fit be drawn and used.
        live[i] = reach[i] && (inherited.is_some() || !below);
        shown[i] = live[i] && inherited.is_none_or(|c| boxes::intersect(r, c).is_some());
    }
    Layout {
        rects,
        overflow: overflow || boxed,
        live,
        shown,
        clip,
        tree,
        content: heights,
    }
}

/// The item a pointer at panel point (`x`, `y`) is on: an open dropdown's list first, then the
/// last drawn item under it (spacers and containers do not count; items cut off by a `Scroll`
/// count only inside it).
pub fn item_at(panel: &UiPanel, content: &UiContent, lay: &Layout, x: f32, y: f32) -> Option<usize> {
    let bottom = panel.size.y - panel.padding;
    let s = panel.text_size;
    let open = (0..content.items.len()).rev().find(|&i| {
        matches!(&content.items[i].widget, UiWidget::Dropdown { open: true, options, .. }
            if lay.shown[i] && boxes::dropdown_list(lay.rects[i], s, options.len(), bottom).contains(x, y))
    });
    if open.is_some() {
        return open;
    }
    (0..content.items.len()).rev().find(|&i| {
        let w = &content.items[i].widget;
        lay.shown[i]
            && !matches!(w, UiWidget::Spacer)
            && !boxes::is_box(w)
            && lay.rects[i].contains(x, y)
            && lay.clip[i].is_none_or(|c| c.contains(x, y))
    })
}

/// Which row of a multi-row widget a pointer at panel `y` (and `x`) is on: a list's row, an
/// open dropdown's row, a radio option or a tab. `None` for other widgets.
pub fn row_at(
    panel: &UiPanel,
    item: &crate::components::UiItem,
    lay: &Layout,
    i: usize,
    x: f32,
    y: f32,
) -> Option<usize> {
    let s = panel.text_size;
    let r = lay.rects[i];
    match &item.widget {
        UiWidget::List {
            rows,
            visible,
            scroll,
            ..
        } => {
            let row = ((y - r.y) / row_height(s)).max(0.0) as usize;
            let _ = rows;
            Some(scroll.max(0.0) as usize + row.min((*visible).max(1) as usize - 1))
        }
        UiWidget::Dropdown {
            options, open: true, ..
        } => {
            let l = boxes::dropdown_list(r, s, options.len(), panel.size.y - panel.padding);
            l.contains(x, y)
                .then(|| (((y - l.y) / row_height(s)) as usize).min(options.len().saturating_sub(1)))
        }
        UiWidget::Radio { options, columns, .. } => {
            (0..options.len()).find(|&k| boxes::radio_rect(r, s, *columns, k).contains(x, y))
        }
        UiWidget::Tabs { tabs, .. } => boxes::tab_at(r, s, tabs.len(), x, y),
        _ => None,
    }
}

/// A problem `ui_layout` reports for a widget panel (decision 0532): the item's index, a code
/// and a message.
#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub item: usize,
    /// `ui.panel_overflow` or `ui.panel_text_overflow`.
    pub code: &'static str,
    pub message: String,
}

/// What does not fit in a panel laid out as `lay` (`panel` as drawn): items past its bottom or
/// past a container's box (one issue, item 0), and text wider than the room its widget gives
/// it. Panel meters; the panel is scaled as a whole, so the answer holds at every window size.
pub fn issues(panel: &UiPanel, content: &UiContent, lay: &Layout, font: &FontData) -> Vec<Issue> {
    let s = panel.text_size;
    let width = |t: &str| t.chars().map(|c| font.glyph(c).advance).sum::<f32>() * s;
    let widest = |all: &[String]| all.iter().map(|t| width(t)).fold(0.0f32, f32::max);
    let mut out = Vec::new();
    if lay.overflow {
        out.push(Issue {
            item: 0,
            code: "ui.panel_overflow",
            message: "items reach past the panel's bottom padding or past their container".into(),
        });
    }
    for (i, item) in content.items.iter().enumerate() {
        if !lay.live.get(i).copied().unwrap_or(false) {
            continue;
        }
        let r = lay.rects[i];
        // The text width needed and the width there is.
        let (need, room) = match &item.widget {
            UiWidget::Button { text, .. } => (width(text), r.w),
            UiWidget::Toggle { text, .. } => (width(text), r.w - 2.2 * s),
            UiWidget::Slider { text, .. } => (width(text) + width("0.00") + 0.4 * s, r.w),
            UiWidget::Dropdown { options, .. } => (widest(options), r.w - 2.6 * s),
            UiWidget::List { rows, .. } => (widest(rows), r.w - 0.8 * s),
            UiWidget::Radio { options, columns, .. } => {
                let w = boxes::radio_rect(r, s, *columns, 0).w;
                (widest(options), w - 1.3 * s)
            }
            UiWidget::Tabs { tabs, .. } => (widest(tabs), r.w / tabs.len().max(1) as f32 - 0.1 * s),
            UiWidget::Label { text, size, .. } => {
                // Lines wrap at spaces; only a word wider than the item sticks out.
                let k = if *size > 0.0 { *size / s } else { 1.0 };
                let word = text
                    .split(['\n', ' '])
                    .map(|w| width(w) * k)
                    .fold(0.0f32, f32::max);
                (word, r.w)
            }
            _ => continue,
        };
        if need > room + 1e-4 {
            out.push(Issue {
                item: i,
                code: "ui.panel_text_overflow",
                message: format!(
                    "text of item `{}` needs {:.3} m; it has {:.3} m",
                    item.id,
                    need,
                    room.max(0.0)
                ),
            });
        }
    }
    out
}

/// The part of item rectangle `r` that focus rings and focus moves use: a `Tabs` item's bar,
/// else all of it.
pub fn focus_rect(w: &UiWidget, r: Rect, s: f32) -> Rect {
    match w {
        UiWidget::Tabs { .. } => Rect {
            h: boxes::tab_bar(s).0.min(r.h),
            ..r
        },
        _ => r,
    }
}

/// `panel` as drawn under `theme` (decision 0533): the theme's colours and its text scale.
/// Without a theme, the panel itself.
pub fn themed(panel: &UiPanel, theme: Option<&UiTheme>) -> UiPanel {
    let Some(t) = theme else {
        return panel.clone();
    };
    UiPanel {
        background: t.background,
        text_color: t.text,
        widget: t.widget,
        hover: t.hover,
        accent: t.accent,
        text_size: panel.text_size * if t.text_scale > 0.0 { t.text_scale } else { 1.0 },
        ..panel.clone()
    }
}

/// How many lines [`wrap`] makes of `text`, without making them (layout measures every label
/// of a long scroll area).
pub fn line_count(font: &FontData, text: &str, s: f32, max_w: f32) -> usize {
    let width = |t: &str| t.chars().map(|c| font.glyph(c).advance).sum::<f32>() * s;
    let space = width(" ");
    let mut lines = 0;
    for para in text.split('\n') {
        // Width of the line so far; `None` while it is empty.
        let mut line: Option<f32> = None;
        for word in para.split(' ') {
            let w = width(word);
            line = match line {
                None => Some(w),
                Some(l) if l + space + w <= max_w => Some(l + space + w),
                Some(_) => {
                    lines += 1;
                    Some(w)
                }
            };
        }
        lines += 1;
    }
    lines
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
    /// Images the quads use; `images[0]` is the font atlas.
    images: Vec<String>,
    /// Corner radius of fills in meters (0: square).
    radius: f32,
    /// Nine-slice images under the panel and under widget fills.
    panel_skin: Option<&'a UiSkin>,
    widget_skin: Option<&'a UiSkin>,
    /// Text size, which skin thicknesses are measured in.
    s: f32,
}

/// What a fill is under, for its theme image.
#[derive(Clone, Copy, PartialEq)]
enum Under {
    Panel,
    Widget,
}

impl<'a> Builder<'a> {
    fn new(font: &'a FontData) -> Self {
        Self {
            font,
            out: Vec::new(),
            images: vec![font.image_name.clone()],
            radius: 0.0,
            panel_skin: None,
            widget_skin: None,
            s: 0.0,
        }
    }

    /// Index of image `name` in this mesh (added on first use); `None` past 255 images.
    fn image(&mut self, name: &str) -> Option<u8> {
        let at = match self.images.iter().position(|n| n == name) {
            Some(k) => k,
            None => {
                self.images.push(name.to_string());
                self.images.len() - 1
            }
        };
        u8::try_from(at).ok()
    }

    /// A rectangle with corners of radius `radius` (at most half its shorter side), from the
    /// round distance-field image: four corner quads, four edges and the middle.
    fn round(&mut self, r: Rect, radius: f32, color: [f32; 4], layer: u8) {
        let rad = radius.min(r.w / 2.0).min(r.h / 2.0);
        if rad <= 1e-6 {
            self.rect(r, color, layer);
            return;
        }
        if color[3] <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let Some(image) = self.image(ROUND_IMAGE) else {
            return;
        };
        let (c, e) = (0.5, 0.5 - ROUND_UV);
        let xs = [r.x, r.x + rad, r.x + r.w - rad, r.x + r.w];
        let ys = [r.y, r.y + rad, r.y + r.h - rad, r.y + r.h];
        // Texture coordinates across each column and down each row: the outer columns and rows
        // run from the disc's edge to its centre, the middle ones sit on the centre line.
        let us = [(e, c), (c, c), (c, e)];
        let vs = [(e, c), (c, c), (c, e)];
        for row in 0..3 {
            for col in 0..3 {
                let q = Rect {
                    x: xs[col],
                    y: ys[row],
                    w: xs[col + 1] - xs[col],
                    h: ys[row + 1] - ys[row],
                };
                if q.w <= 0.0 || q.h <= 0.0 {
                    continue;
                }
                let ((u0, u1), (vt, vb)) = (us[col], vs[row]);
                self.out.push(Quad {
                    rect: q,
                    uv: [u0, vb, u1, vt],
                    color,
                    layer,
                    image,
                });
            }
        }
    }

    /// A nine-slice image over `r` tinted by `color` (decision 0533).
    fn skin(&mut self, r: Rect, skin: &UiSkin, color: [f32; 4], layer: u8) {
        if color[3] <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let Some(image) = self.image(&skin.image) else {
            return;
        };
        let t = (skin.thickness * self.s).clamp(0.0, r.w.min(r.h) / 2.0);
        let b = skin.border.clamp(0.0, 0.499);
        let xs = [r.x, r.x + t, r.x + r.w - t, r.x + r.w];
        let ys = [r.y, r.y + t, r.y + r.h - t, r.y + r.h];
        let us = [0.0, b, 1.0 - b, 1.0];
        let tint = [color[0], color[1], color[2], -color[3]];
        for row in 0..3 {
            for col in 0..3 {
                let q = Rect {
                    x: xs[col],
                    y: ys[row],
                    w: xs[col + 1] - xs[col],
                    h: ys[row + 1] - ys[row],
                };
                if q.w <= 0.0 || q.h <= 0.0 {
                    continue;
                }
                // Image rows run down from v 0 at its top; v0 of a quad is its bottom edge.
                self.out.push(Quad {
                    rect: q,
                    uv: [us[col], us[row + 1], us[col + 1], us[row]],
                    color: tint,
                    layer,
                    image,
                });
            }
        }
    }

    /// A fill in the theme's look: its nine-slice image, else rounded corners, else a plain
    /// rectangle (every panel without a theme).
    fn fill(&mut self, r: Rect, color: [f32; 4], layer: u8, under: Under) {
        let skin = match under {
            Under::Panel => self.panel_skin,
            Under::Widget => self.widget_skin,
        };
        match skin {
            Some(k) if !k.image.is_empty() => self.skin(r, k, color, layer),
            _ => self.round(r, self.radius, color, layer),
        }
    }

    /// A colour image stretched over `r`, tinted by `color`.
    fn picture(&mut self, r: Rect, name: &str, color: [f32; 4], layer: u8) {
        if name.is_empty() || color[3] <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let Some(image) = self.image(name) else {
            return;
        };
        self.out.push(Quad {
            rect: r,
            uv: [0.0, 1.0, 1.0, 0.0],
            color: [color[0], color[1], color[2], -color[3]],
            layer,
            image,
        });
    }

    /// Cuts the quads from `from` on to `c` (a `Scroll`'s visible area), texture coordinates
    /// with them; quads wholly outside go.
    fn cut(&mut self, from: usize, c: Rect) {
        let mut k = from;
        while k < self.out.len() {
            let q = self.out[k];
            match crate::boxes::intersect(q.rect, c) {
                None => {
                    self.out.remove(k);
                }
                Some(n) => {
                    let [u0, v0, u1, v1] = q.uv;
                    let fx = |x: f32| (x - q.rect.x) / q.rect.w;
                    let fy = |y: f32| (y - q.rect.y) / q.rect.h;
                    // v1 is at the top edge, v0 at the bottom.
                    let v_at = |f: f32| v1 + (v0 - v1) * f;
                    self.out[k] = Quad {
                        rect: n,
                        uv: [
                            u0 + (u1 - u0) * fx(n.x),
                            v_at(fy(n.y + n.h)),
                            u0 + (u1 - u0) * fx(n.x + n.w),
                            v_at(fy(n.y)),
                        ],
                        ..q
                    };
                    k += 1;
                }
            }
        }
    }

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
            image: 0,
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
                    image: 0,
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
                image: 0,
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

/// The quads of a panel, back to front. `panel` is the panel as drawn ([`themed`]); `theme`
/// adds rounded corners, nine-slice images and its focus look (decision 0533).
pub fn mesh(
    panel: &UiPanel,
    content: &UiContent,
    layout: &Layout,
    font: &FontData,
    state: PanelState,
    theme: Option<&UiTheme>,
) -> Mesh {
    let s0 = panel.text_size;
    let mut b = Builder::new(font);
    b.s = s0;
    let (mut ring, mut ring_w) = (rgba(panel.accent), 0.12 * s0);
    if let Some(t) = theme {
        b.radius = t.radius.max(0.0) * s0;
        b.panel_skin = Some(&t.panel_image);
        b.widget_skin = Some(&t.widget_image);
        ring = rgba(t.focus);
        ring_w = t.focus_width.max(0.0) * s0;
    }
    let full = Rect {
        x: 0.0,
        y: 0.0,
        w: panel.size.x,
        h: panel.size.y,
    };
    b.fill(full, rgba(panel.background), 0, Under::Panel);
    let (text, widget, hover, accent) = (
        rgba(panel.text_color),
        rgba(panel.widget),
        rgba(panel.hover),
        rgba(panel.accent),
    );
    let bottom = panel.size.y - panel.padding;
    let knob = |b: &mut Builder, r: Rect, color: [f32; 4], layer: u8| {
        if b.radius > 0.0 {
            b.round(r, r.w.max(r.h), color, layer);
        } else {
            b.rect(r, color, layer);
        }
    };
    for (i, item) in content.items.iter().enumerate() {
        let r = layout.rects[i];
        if !layout.shown.get(i).copied().unwrap_or(false) {
            continue;
        }
        let first = b.out.len();
        let focused = state.focus == Some(i);
        let hot = state.hover == Some(i) || focused;
        let down = state.pressed == Some(i);
        if focused {
            focus_ring(&mut b, focus_rect(&item.widget, r, s0), ring_w, ring);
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
                b.fill(r, fill, 1, Under::Widget);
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
                b.fill(
                    track,
                    if *on {
                        accent
                    } else if hot {
                        hover
                    } else {
                        widget
                    },
                    1,
                    Under::Widget,
                );
                let k = Rect {
                    x: if *on {
                        track.x + track.w - s0 + 0.12 * s0
                    } else {
                        track.x + 0.12 * s0
                    },
                    y: track.y + 0.12 * s0,
                    w: 0.76 * s0,
                    h: 0.76 * s0,
                };
                knob(&mut b, k, text, 2);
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
                b.fill(track, fill, 1, Under::Widget);
                let f = if max > min {
                    ((value - min) / (max - min)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                b.fill(
                    Rect {
                        w: track.w * f,
                        ..track
                    },
                    accent,
                    2,
                    Under::Widget,
                );
                let kx = l + (rt - l) * f;
                knob(
                    &mut b,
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
                b.fill(r, widget, 1, Under::Widget);
                b.fill(
                    Rect {
                        w: r.w * value.clamp(0.0, 1.0),
                        ..r
                    },
                    accent,
                    2,
                    Under::Widget,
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
                    b.fill(
                        Rect {
                            h: rh - 0.1 * s0,
                            ..rr
                        },
                        color,
                        1,
                        Under::Widget,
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
                    b.fill(cr, color, 1, Under::Widget);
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
            UiWidget::Row { .. } | UiWidget::Column { .. } | UiWidget::Grid { .. } => {}
            UiWidget::Scroll { scroll, .. } => {
                // A thumb at the right edge when the contents are taller than the view.
                let total = layout.content.get(i).copied().unwrap_or(0.0);
                if total > r.h + 1e-4 {
                    let shift = scroll.clamp(0.0, total - r.h);
                    let w = 0.18 * s0;
                    let h = (r.h * r.h / total).max(w);
                    let y = r.y + (r.h - h) * shift / (total - r.h);
                    let c = [accent[0], accent[1], accent[2], accent[3] * 0.6];
                    knob(
                        &mut b,
                        Rect {
                            x: r.x + r.w - w,
                            y,
                            w,
                            h,
                        },
                        c,
                        3,
                    );
                }
            }
            UiWidget::Tabs { tabs, selected, .. } => {
                let (bar, _) = crate::boxes::tab_bar(s0);
                let n = tabs.len().max(1) as f32;
                let tw = r.w / n;
                for (k, name) in tabs.iter().enumerate() {
                    let tr = Rect {
                        x: r.x + k as f32 * tw,
                        y: r.y,
                        w: tw - 0.1 * s0,
                        h: bar,
                    };
                    let color = if *selected == k as i32 {
                        accent
                    } else if state.hover == Some(i) && state.hover_row == Some(k) {
                        hover
                    } else {
                        widget
                    };
                    b.fill(tr, color, 1, Under::Widget);
                    b.aligned(name, s0, tr, UiAlign::Center, text, 2);
                }
            }
            UiWidget::Dropdown {
                options,
                selected,
                open,
                ..
            } => {
                b.fill(r, if *open { hover } else { fill }, 1, Under::Widget);
                let pad = 0.4 * s0;
                let tr = Rect {
                    x: r.x + pad,
                    w: (r.w - 2.6 * s0).max(0.0),
                    ..r
                };
                if let Some(t) = usize::try_from(*selected).ok().and_then(|k| options.get(k)) {
                    b.aligned(t, s0, tr, UiAlign::Left, text, 2);
                }
                // The mark at the right: a short bar, under the box's middle when open.
                let m = Rect {
                    x: r.x + r.w - 1.6 * s0,
                    y: r.y + r.h / 2.0 - 0.1 * s0,
                    w: 0.9 * s0,
                    h: 0.2 * s0,
                };
                b.rect(m, if *open { accent } else { text }, 2);
            }
            UiWidget::Radio {
                options,
                selected,
                columns,
            } => {
                for (k, name) in options.iter().enumerate() {
                    let or = crate::boxes::radio_rect(r, s0, *columns, k);
                    let d = 0.9 * s0;
                    let ring_r = Rect {
                        x: or.x,
                        y: or.y + (or.h - d) / 2.0,
                        w: d,
                        h: d,
                    };
                    let lit = state.hover == Some(i) && state.hover_row == Some(k);
                    b.round(ring_r, d, if lit { hover } else { widget }, 1);
                    if *selected == k as i32 {
                        let dot = 0.5 * s0;
                        b.round(
                            Rect {
                                x: ring_r.x + (d - dot) / 2.0,
                                y: ring_r.y + (d - dot) / 2.0,
                                w: dot,
                                h: dot,
                            },
                            dot,
                            accent,
                            2,
                        );
                    }
                    let tr = Rect {
                        x: or.x + d + 0.4 * s0,
                        w: (or.w - d - 0.4 * s0).max(0.0),
                        ..or
                    };
                    b.aligned(name, s0, tr, UiAlign::Left, text, 2);
                }
            }
            UiWidget::Image { image, color } => b.picture(r, image, rgba(*color), 1),
            UiWidget::Icon { image, size, color } => {
                let side = crate::boxes::icon_size(*size, s0).min(r.w).min(r.h);
                let ir = Rect {
                    x: r.x + (r.w - side) / 2.0,
                    y: r.y + (r.h - side) / 2.0,
                    w: side,
                    h: side,
                };
                b.picture(ir, image, rgba(*color), 1);
            }
        }
        if let Some(c) = layout.clip.get(i).copied().flatten() {
            b.cut(first, c);
        }
    }
    // Open dropdowns draw their rows over everything else of the panel, uncut.
    for (i, item) in content.items.iter().enumerate() {
        let UiWidget::Dropdown {
            options,
            selected,
            open: true,
        } = &item.widget
        else {
            continue;
        };
        if !layout.shown.get(i).copied().unwrap_or(false) {
            continue;
        }
        let l = crate::boxes::dropdown_list(layout.rects[i], s0, options.len(), bottom);
        b.fill(l, widget, 4, Under::Widget);
        let rh = row_height(s0);
        for (k, name) in options.iter().enumerate() {
            let rr = Rect {
                x: l.x,
                y: l.y + k as f32 * rh,
                w: l.w,
                h: rh,
            };
            if *selected == k as i32 {
                b.fill(rr, accent, 4, Under::Widget);
            } else if state.hover == Some(i) && state.hover_row == Some(k) {
                b.fill(rr, hover, 4, Under::Widget);
            }
            let tr = Rect {
                x: rr.x + 0.4 * s0,
                w: (rr.w - 0.8 * s0).max(0.0),
                ..rr
            };
            b.aligned(name, s0, tr, UiAlign::Left, text, 5);
        }
    }
    Mesh {
        quads: b.out,
        images: b.images,
    }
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
    b.fill(r, fill, 1, Under::Widget);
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
    let mut b = Builder::new(font);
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
        let plain = mesh(&panel, &content, &lay, &font, PanelState::default(), None).quads;
        let hovered = PanelState {
            hover: Some(0),
            ..Default::default()
        };
        let focused = PanelState {
            focus: Some(0),
            ..Default::default()
        };
        let ring = mesh(&panel, &content, &lay, &font, focused, None).quads;
        assert_eq!(ring.len(), plain.len() + 4);
        let r = lay.rects[0];
        let sides: Vec<&Quad> = ring
            .iter()
            .filter(|q| {
                !mesh(&panel, &content, &lay, &font, hovered, None)
                    .quads
                    .contains(q)
            })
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

    fn one(widget: UiWidget) -> UiContent {
        UiContent {
            items: vec![UiItem::new("w", widget)],
        }
    }

    /// Without a theme every quad reads the font atlas (decision 0533); a theme's radius turns
    /// fills into the round image, a skin into nine tinted image quads, and an image widget
    /// draws its image's own colours (negative alpha).
    #[test]
    fn themes_round_and_skin_fills_and_images_keep_their_colours() {
        let font = FontData::builtin();
        let panel = UiPanel::default();
        let button = one(UiWidget::Button {
            text: "OK".into(),
            action: String::new(),
        });
        let lay = compute(&panel, &button, &font);
        let plain = mesh(&panel, &button, &lay, &font, PanelState::default(), None);
        assert!(plain.one_image() && plain.quads.iter().all(|q| q.image == 0));

        let round = UiTheme {
            radius: 0.4,
            ..UiTheme::default()
        };
        let drawn = themed(&panel, Some(&round));
        let m = mesh(&drawn, &button, &lay, &font, PanelState::default(), Some(&round));
        assert_eq!(m.images, vec![font.image_name.clone(), ROUND_IMAGE.to_string()]);
        // Panel background and button fill: nine quads each from the round image.
        assert_eq!(m.quads.iter().filter(|q| q.image == 1).count(), 18);

        let skinned = UiTheme {
            widget_image: UiSkin {
                image: "skin.png".into(),
                border: 0.25,
                thickness: 0.3,
            },
            ..UiTheme::default()
        };
        let m = mesh(
            &drawn,
            &button,
            &lay,
            &font,
            PanelState::default(),
            Some(&skinned),
        );
        let skin: Vec<&Quad> = m
            .quads
            .iter()
            .filter(|q| m.images[q.image as usize] == "skin.png")
            .collect();
        assert_eq!(skin.len(), 9);
        assert!(
            skin.iter().all(|q| q.color[3] < 0.0),
            "skins draw their own colours"
        );
        // The corners keep their drawn size: thickness times the text size.
        let t = 0.3 * panel.text_size;
        assert!(
            skin.iter()
                .any(|q| (q.rect.w - t).abs() < 1e-6 && (q.rect.h - t).abs() < 1e-6)
        );

        let image = one(UiWidget::Image {
            image: "picture.png".into(),
            color: Color {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.5,
            },
        });
        // Tall enough for a square as wide as the panel.
        let panel = UiPanel {
            size: engine_core::spatial::Vec2 { x: 0.3, y: 0.4 },
            ..UiPanel::default()
        };
        let lay = compute(&panel, &image, &font);
        let m = mesh(&panel, &image, &lay, &font, PanelState::default(), None);
        let q = m.quads.iter().find(|q| q.image == 1).unwrap();
        assert_eq!(m.images[1], "picture.png");
        assert_eq!(
            (q.rect, q.color[3], q.uv),
            (lay.rects[0], -0.5, [0.0, 1.0, 1.0, 0.0])
        );
        // Square without a height.
        assert!((lay.rects[0].w - lay.rects[0].h).abs() < 1e-6);
    }

    /// Cutting a quad to a scroll area keeps its texture where it was: the visible half of a
    /// glyph shows the same half of its texture.
    #[test]
    fn cutting_keeps_texture_coordinates_in_place() {
        let font = FontData::builtin();
        let mut b = Builder::new(&font);
        b.out.push(Quad {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                w: 2.0,
                h: 2.0,
            },
            uv: [0.2, 0.6, 0.4, 0.2],
            color: [1.0; 4],
            layer: 2,
            image: 0,
        });
        b.cut(
            0,
            Rect {
                x: 1.0,
                y: 1.0,
                w: 5.0,
                h: 5.0,
            },
        );
        let q = b.out[0];
        assert_eq!(
            q.rect,
            Rect {
                x: 1.0,
                y: 1.0,
                w: 1.0,
                h: 1.0
            }
        );
        // Right half across (u 0.3 to 0.4), bottom half down (v from 0.4 at the top to 0.6).
        let want = [0.3, 0.6, 0.4, 0.4];
        assert!(
            q.uv.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6),
            "{:?}",
            q.uv
        );
        b.cut(
            0,
            Rect {
                x: 9.0,
                y: 9.0,
                w: 1.0,
                h: 1.0,
            },
        );
        assert!(b.out.is_empty());
    }

    #[test]
    fn line_count_agrees_with_wrap() {
        let font = FontData::builtin();
        for text in [
            "",
            "ONE",
            "A LONG LINE OF WORDS THAT WRAPS",
            "TWO\nPARAS HERE",
            "X  Y",
        ] {
            for w in [0.05, 0.2, 1.0] {
                assert_eq!(
                    line_count(&font, text, 0.03, w),
                    wrap(&font, text, 0.03, w).len(),
                    "{text} {w}"
                );
            }
        }
    }
}

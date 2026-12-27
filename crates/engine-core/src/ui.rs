//! Minimal UI for HUDs and menus, as plain components. Each UI entity has a [`UiNode`]
//! (where it sits on screen) plus one look: [`UiRect`], [`UiText`] or [`UiImage`].
//! A [`UiButton`] sets an input action while it is clicked. The renderer draws UI in
//! screen pixels on top of the world.

use crate::spatial::{Color, Vec2};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// The screen point a node is placed relative to.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anchor {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    /// Fractions of the screen size: (0, 0) is top-left, (1, 1) bottom-right.
    pub fn fraction(self) -> (f32, f32) {
        match self {
            Anchor::TopLeft => (0.0, 0.0),
            Anchor::Top => (0.5, 0.0),
            Anchor::TopRight => (1.0, 0.0),
            Anchor::Left => (0.0, 0.5),
            Anchor::Center => (0.5, 0.5),
            Anchor::Right => (1.0, 0.5),
            Anchor::BottomLeft => (0.0, 1.0),
            Anchor::Bottom => (0.5, 1.0),
            Anchor::BottomRight => (1.0, 1.0),
        }
    }

    /// The anchor on the other side, left for right (decision 0682).
    pub fn mirrored(self) -> Anchor {
        match self {
            Anchor::TopLeft => Anchor::TopRight,
            Anchor::TopRight => Anchor::TopLeft,
            Anchor::Left => Anchor::Right,
            Anchor::Right => Anchor::Left,
            Anchor::BottomLeft => Anchor::BottomRight,
            Anchor::BottomRight => Anchor::BottomLeft,
            same => same,
        }
    }
}

/// Placement in screen pixels. The node's own anchor point (same `anchor`) is put at the
/// screen's anchor point plus `offset` (+x right, +y down). Higher `layer` draws on top.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct UiNode {
    pub anchor: Anchor,
    pub offset: Vec2,
    pub size: Vec2,
    pub layer: i32,
}

impl UiNode {
    /// The node as a layout for a language written right to left draws it (decision 0682):
    /// the anchor on the other side and the offset turned, so its rectangle is the mirror image
    /// of its own across the screen's middle. Applied by the host at draw and hit only.
    pub fn mirrored(&self) -> UiNode {
        UiNode {
            anchor: self.anchor.mirrored(),
            offset: Vec2 {
                x: -self.offset.x,
                y: self.offset.y,
            },
            ..*self
        }
    }
}

/// A filled rectangle.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct UiRect {
    pub color: Color,
}

/// Text in the built-in bitmap font, `size` pixels per character row (multiples of 8 are
/// crisp), starting at the node's top-left corner. Letters are shown in upper case.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiText {
    pub text: String,
    pub size: f32,
    pub color: Color,
}

/// An image (PNG relative to the scene, or a `builtin:` image) stretched over the node.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiImage {
    pub image: String,
    pub color: Color,
}

/// Clips a node to a screen rectangle placed like a [`UiNode`] (decision 0175): the parts of
/// the node outside it are not drawn and take no clicks. A scrolling list or a panned map
/// puts the same clip on every node inside its view.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct UiClip {
    pub anchor: Anchor,
    pub offset: Vec2,
    pub size: Vec2,
}

impl UiClip {
    /// Screen rectangle (x, y, width, height in pixels, y down) on a `w` x `h` screen.
    pub fn rect(&self, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let node = UiNode {
            anchor: self.anchor,
            offset: self.offset,
            size: self.size,
            layer: 0,
        };
        layout(&node, w, h)
    }

    /// The clip mirrored like [`UiNode::mirrored`].
    pub fn mirrored(&self) -> UiClip {
        UiClip {
            anchor: self.anchor.mirrored(),
            offset: Vec2 {
                x: -self.offset.x,
                y: self.offset.y,
            },
            size: self.size,
        }
    }

    /// [`UiClip::rect`] on a `w` x `h` window drawn `k` window pixels per layout pixel.
    pub fn rect_scaled(&self, w: f32, h: f32, k: f32) -> (f32, f32, f32, f32) {
        let (x, y, cw, ch) = self.rect(w / k, h / k);
        (x * k, y * k, cw * k, ch * k)
    }
}

/// Cuts the quad `x0..x1` by `y0..y1` (y down) with texture corners `uv0`, `uv1` down to the
/// clip rectangle `(cx, cy, cw, ch)`, moving the texture corners in step so nothing stretches.
/// None when nothing of it is left.
pub fn clip_quad(
    quad: [f32; 4],
    uv0: [f32; 2],
    uv1: [f32; 2],
    clip: (f32, f32, f32, f32),
) -> Option<([f32; 4], [f32; 2], [f32; 2])> {
    let [x0, y0, x1, y1] = quad;
    let (cx, cy, cw, ch) = clip;
    let (nx0, ny0) = (x0.max(cx), y0.max(cy));
    let (nx1, ny1) = (x1.min(cx + cw), y1.min(cy + ch));
    if nx1 <= nx0 || ny1 <= ny0 {
        return None;
    }
    // Texture coordinate at a point along each side, as a fraction of the quad.
    let u = |x: f32| uv0[0] + (uv1[0] - uv0[0]) * if x1 > x0 { (x - x0) / (x1 - x0) } else { 0.0 };
    let v = |y: f32| uv0[1] + (uv1[1] - uv0[1]) * if y1 > y0 { (y - y0) / (y1 - y0) } else { 0.0 };
    Some(([nx0, ny0, nx1, ny1], [u(nx0), v(ny0)], [u(nx1), v(ny1)]))
}

/// Clicking the node sets input `action` to 1 for one tick.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiButton {
    pub action: String,
}

/// Draws the node on a world canvas instead of the screen (decision 0202): the canvas entity
/// with scene id `canvas` (a `UiCanvas` of the `ui3d` module) gives the pixel size the node's
/// anchor and offset are measured in, and a world pointer on the canvas presses its
/// [`UiButton`]. The screen renderer and the window's mouse leave such nodes alone, so the same
/// HUD or menu code can draw on a screen or, unchanged, in the world (a VR menu).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiOnCanvas {
    pub canvas: u64,
}

/// Draws the node only in the window view of the camera with scene id `camera` (decision
/// 0413), laid out in that view's rectangle: one HUD per player in split screen. Without it a
/// node is drawn over the whole window. While the window shows one camera (no `CameraView`),
/// it is drawn as if it had none.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiView {
    pub camera: u64,
}

/// What a game asks of the window it runs in (decision 0174). The window reads it after every
/// frame's ticks; without it the window's own options decide. Headless runs ignore it, so it
/// never changes what a tick computes.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct WindowControl {
    /// Hide and lock the cursor while the window has focus (mouse look). False frees it, for
    /// example while a pause menu is open.
    pub lock_cursor: bool,
    /// Close the window after this frame (a menu's Quit); in a headset, end the session
    /// (decision 0915).
    pub close: bool,
}

/// Whether the game stops while its window cannot be seen (minimized, fully covered where
/// the system says so, or zero size). By default it plays on without drawing (decision 0970);
/// a game that wants to stop there sets `pause`. Losing focus alone never stops a game. Read
/// by the desktop window only: it changes no tick's result, and headless runs ignore it.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct WindowBackground {
    /// No ticks while the window cannot be seen; the time away is not caught up.
    pub pause: bool,
}

/// The game hears the window's close button (or the headset runtime ending the session)
/// before the run ends, so it can save first (decision 0917). Without it, or with `wait_ms`
/// 0, the window closes at once, as before. With it the window sets the directly set action
/// [`CLOSE_ACTION`] to 1, which is recorded, and waits for the game to set
/// [`WindowControl::close`]. When `wait_ms` passes first (or the player asks to close a
/// second time), it closes anyway. Headless runs ignore it.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CloseNotice {
    /// How long to wait for the game, in milliseconds: 0 is off; other values are held to
    /// [`CloseNotice::MIN_MS`] ..= [`CloseNotice::MAX_MS`].
    pub wait_ms: u32,
}

/// Directly set action that is 1 from the moment a close was asked for (decision 0917).
pub const CLOSE_ACTION: &str = "window.close";

impl CloseNotice {
    pub const MIN_MS: u32 = 100;
    pub const MAX_MS: u32 = 10_000;

    /// How long a host waits for the game after telling it of a close; `None`: close at once.
    pub fn wait(notice: Option<&Self>) -> Option<std::time::Duration> {
        notice
            .filter(|n| n.wait_ms > 0)
            .map(|n| std::time::Duration::from_millis(u64::from(n.wait_ms.clamp(Self::MIN_MS, Self::MAX_MS))))
    }
}

/// A game asks the shipped game's host for a problem report (decision 0578): each new value
/// of `serial` is one request. The host notices the number rise after a frame's ticks and
/// writes a report folder (the crash folder's shape, kind `report`); it never writes this
/// resource, so a replay of the run makes the same requests. Headless runs ignore it.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct ReportRequest {
    /// Raised by one for every request (`engine.reportProblem`).
    pub serial: u64,
    /// What the player or the game said about the problem (cut at 200 characters).
    pub note: String,
}

/// Hides screen UI under a layer (decision 0287): with `on`, screen nodes whose `layer` is below
/// `min_layer` are neither drawn nor clicked. A photo mode hides the game's interface while its
/// own overlay (a higher layer) stays; nodes on world canvases are not affected.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct ScreenUiCutoff {
    pub on: bool,
    pub min_layer: i32,
}

impl ScreenUiCutoff {
    /// True when a screen node on `layer` is shown.
    pub fn shows(cutoff: Option<&Self>, layer: i32) -> bool {
        cutoff.is_none_or(|c| !c.on || layer >= c.min_layer)
    }
}

/// How [`ScreenUiScale`] turns the window size into a scale factor (Unity's CanvasScaler
/// "Scale With Screen Size" match modes).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiScaleMode {
    /// Blend the width ratio and the height ratio by `match_height` (0 follows the width,
    /// 1 the height), averaged on a log scale.
    #[default]
    MatchWidthOrHeight,
    /// The smaller ratio: the whole reference area always fits on screen and the screen shows
    /// more room along the longer side.
    Expand,
    /// The larger ratio: the reference area always covers the screen and is cut along one side.
    Shrink,
}

/// Scales screen UI with the window (decision 0322). Without it, a node's offset and size are
/// window pixels. With it, they are pixels of a reference screen of size `reference`: every
/// screen node, clip and text size is multiplied by [`ScreenUiScale::factor`], and anchors
/// measure from the edges of the scaled screen, so a layout made for one window size keeps its
/// proportions at any size. Mouse clicks are mapped the same way. Nodes on world canvases are
/// not affected, and headless runs ignore it, so it never changes what a tick computes.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ScreenUiScale {
    /// The screen size, in pixels, the layout was made for.
    pub reference: Vec2,
    pub mode: UiScaleMode,
    /// Used by `MatchWidthOrHeight`: 0 follows the width, 1 the height, in between blends.
    pub match_height: f32,
}

impl ScreenUiScale {
    /// Window pixels per layout pixel on a `w` x `h` screen; 1 without the resource or with a
    /// reference or screen that has no area.
    pub fn factor(scale: Option<&Self>, w: f32, h: f32) -> f32 {
        let Some(s) = scale else {
            return 1.0;
        };
        if !(s.reference.x > 0.0 && s.reference.y > 0.0 && w > 0.0 && h > 0.0) {
            return 1.0;
        }
        let (rx, ry) = (w / s.reference.x, h / s.reference.y);
        let k = match s.mode {
            UiScaleMode::MatchWidthOrHeight => {
                let m = s.match_height.clamp(0.0, 1.0);
                (rx.log2() * (1.0 - m) + ry.log2() * m).exp2()
            }
            UiScaleMode::Expand => rx.min(ry),
            UiScaleMode::Shrink => rx.max(ry),
        };
        if k.is_finite() && k > 0.0 { k } else { 1.0 }
    }
}

/// A player's own size for screen UI (decision 0522), on top of [`ScreenUiScale`]: every
/// screen node, clip and text size is multiplied by `scale` as well, kept between
/// [`UiPlayerScale::MIN`] and [`UiPlayerScale::MAX`] so text stays readable. Presentation only:
/// the host fills it (a window's `--ui-scale`, later the game's settings), and it is never
/// registered, saved or hashed, and no system reads it, so it never changes what a tick
/// computes. Without it the scale is 1.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct UiPlayerScale {
    pub scale: f32,
}

impl UiPlayerScale {
    /// Smallest player scale: 16 px text stays 12 px.
    pub const MIN: f32 = 0.75;
    /// Largest player scale: twice the size (the usual 200 % of text-size settings).
    pub const MAX: f32 = 2.0;

    /// The scale in effect: 1 without the resource or for a value that is not a number,
    /// otherwise the value kept between the limits.
    pub fn effective(player: Option<&Self>) -> f32 {
        match player {
            Some(p) if p.scale.is_finite() => p.scale.clamp(Self::MIN, Self::MAX),
            _ => 1.0,
        }
    }
}

/// Window pixels per layout pixel for screen UI on a `w` x `h` target: the factor of
/// [`ScreenUiScale`] times the player's [`UiPlayerScale`]. Exactly 1 with neither resource, so
/// such scenes draw and click as before. The renderer, the window's clicks and the
/// `ui_layout` operation all use this one function.
pub fn screen_factor(scale: Option<&ScreenUiScale>, player: Option<&UiPlayerScale>, w: f32, h: f32) -> f32 {
    let k = ScreenUiScale::factor(scale, w, h);
    match player {
        Some(_) => k * UiPlayerScale::effective(player),
        None => k,
    }
}

/// Turns a screen node by `degrees` (positive is clockwise on screen) about `pivot`, a point
/// given as a fraction of the node's size: (0.5, 0.5) is its centre, (0, 0) its top-left
/// corner (decision 0523). Drawing and clicks both turn; the node's [`UiClip`] turns with it,
/// since the clip is applied in the node's own unturned frame. Layout (anchor, offset, size)
/// is unchanged, so neighbours do not move.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct UiRotate {
    pub degrees: f32,
    pub pivot: Vec2,
}

/// A turn about a point on the screen, worked out once per node from a [`UiRotate`] and the
/// node's laid-out rectangle. Plain numbers so the renderer can apply it to every vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    pub cx: f32,
    pub cy: f32,
    pub cos: f32,
    pub sin: f32,
}

impl UiRotate {
    /// The turn for a node laid out at `rect` (x, y, width, height); None when it does not turn
    /// (zero or not a number), so unturned nodes take the exact old path.
    pub fn turn(&self, rect: (f32, f32, f32, f32)) -> Option<Turn> {
        let r = (self.degrees % 360.0).to_radians();
        if !r.is_finite() || r == 0.0 {
            return None;
        }
        let (x, y, w, h) = rect;
        Some(Turn {
            cx: x + self.pivot.x * w,
            cy: y + self.pivot.y * h,
            cos: r.cos(),
            sin: r.sin(),
        })
    }
}

impl Turn {
    /// Where point (`x`, `y`) of the unturned node lands on screen. Screen y points down, so
    /// a positive angle turns clockwise as seen.
    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let (dx, dy) = (x - self.cx, y - self.cy);
        (
            self.cx + dx * self.cos - dy * self.sin,
            self.cy + dx * self.sin + dy * self.cos,
        )
    }

    /// The point of the unturned node that lands on screen point (`x`, `y`).
    pub fn undo(&self, x: f32, y: f32) -> (f32, f32) {
        let (dx, dy) = (x - self.cx, y - self.cy);
        (
            self.cx + dx * self.cos + dy * self.sin,
            self.cy - dx * self.sin + dy * self.cos,
        )
    }

    /// The four corners of `rect` turned, clockwise from the top-left one.
    pub fn corners(&self, rect: (f32, f32, f32, f32)) -> [(f32, f32); 4] {
        let (x, y, w, h) = rect;
        [
            self.apply(x, y),
            self.apply(x + w, y),
            self.apply(x + w, y + h),
            self.apply(x, y + h),
        ]
    }
}

/// [`hit`] for a node that may be turned: the point is turned back into the node's own frame
/// first, where its rectangle and clip are tested.
pub fn hit_turned(
    node: &UiNode,
    clip: Option<&UiClip>,
    rotate: Option<&UiRotate>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> bool {
    let (x, y) = match rotate.and_then(|r| r.turn(layout(node, w, h))) {
        Some(t) => t.undo(x, y),
        None => (x, y),
    };
    hit(node, clip, x, y, w, h)
}

/// Screen rectangle of `node` on a `w` x `h` window when the UI is drawn `k` window pixels per
/// layout pixel ([`ScreenUiScale::factor`]): laid out on the `w / k` x `h / k` screen, then
/// scaled up.
pub fn layout_scaled(node: &UiNode, w: f32, h: f32, k: f32) -> (f32, f32, f32, f32) {
    let (x, y, nw, nh) = layout(node, w / k, h / k);
    (x * k, y * k, nw * k, nh * k)
}

/// Whether screen point (`x`, `y`) is on `node`, and inside `clip` when it has one.
pub fn hit(node: &UiNode, clip: Option<&UiClip>, x: f32, y: f32, w: f32, h: f32) -> bool {
    let inside = |(bx, by, bw, bh): (f32, f32, f32, f32)| x >= bx && x < bx + bw && y >= by && y < by + bh;
    inside(layout(node, w, h)) && clip.is_none_or(|c| inside(c.rect(w, h)))
}

/// Screen rectangle (x, y, width, height in pixels, y down) of a node on a `w` x `h` screen.
pub fn layout(node: &UiNode, w: f32, h: f32) -> (f32, f32, f32, f32) {
    let (fx, fy) = node.anchor.fraction();
    let x = fx * w + node.offset.x - fx * node.size.x;
    let y = fy * h + node.offset.y - fy * node.size.y;
    (x, y, node.size.x, node.size.y)
}

/// How lines of text sit inside their node.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// An outline around each letter: `width` in pixels (0: none, at most an eighth of the text
/// size), drawn in `color`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct UiTextOutline {
    pub width: f32,
    pub color: Color,
}

/// A copy of the text drawn `offset` pixels away (+x right, +y down) in `color`, under it.
/// A zero offset draws none.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct UiTextShadow {
    pub offset: Vec2,
    pub color: Color,
}

/// Draws a [`UiText`] in a real font instead of the bitmap font (decision 0521). `font` is a
/// TrueType or OpenType file relative to the scene, `builtin:sans` or `builtin:mono`; several
/// names separated by commas are tried in order for each character, then the scene's
/// [`UiFontDefault`], then `builtin:sans`, then a box. Text keeps its case. `size` becomes
/// pixels per em; lines align inside the node's width and, with `wrap`, break at it.
/// `line_height` multiplies the font's own line spacing (0 means 1). Presentation only: no
/// system reads it, so it never changes what a tick computes.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiTextStyle {
    pub font: String,
    pub align: TextAlign,
    pub wrap: bool,
    pub line_height: f32,
    pub outline: UiTextOutline,
    pub shadow: UiTextShadow,
}

impl UiTextStyle {
    /// The style a [`UiFontDefault`] gives text without its own: that font, left aligned,
    /// not wrapped (lines break only at `\n`, as with the bitmap font), no outline or shadow.
    pub fn plain(font: &str) -> Self {
        let clear = Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        Self {
            font: font.to_string(),
            align: TextAlign::Left,
            wrap: false,
            line_height: 1.0,
            outline: UiTextOutline {
                width: 0.0,
                color: clear,
            },
            shadow: UiTextShadow {
                offset: Vec2 { x: 0.0, y: 0.0 },
                color: clear,
            },
        }
    }
}

/// Every screen [`UiText`] without a [`UiTextStyle`] is drawn in `font` (same names as
/// `UiTextStyle::font`) with [`UiTextStyle::plain`]. Without this resource such text keeps
/// the bitmap font.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiFontDefault {
    pub font: String,
}

/// Fonts the renderer loads, with their Basic Latin letters baked, while the scene's first
/// frame is prepared (decision 0713), instead of on the first frame that draws text in them.
/// Same names as [`UiTextStyle::font`]; commas separate several. The [`UiFontDefault`] font is
/// always made ready. Presentation only: no system reads it.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct UiFontsReady {
    pub fonts: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_close_notice_waits_only_when_asked_and_within_its_limits() {
        use std::time::Duration;
        assert_eq!(CloseNotice::wait(None), None);
        assert_eq!(CloseNotice::wait(Some(&CloseNotice { wait_ms: 0 })), None);
        let ms = |wait_ms| CloseNotice::wait(Some(&CloseNotice { wait_ms }));
        assert_eq!(ms(1), Some(Duration::from_millis(100)));
        assert_eq!(ms(2_500), Some(Duration::from_millis(2_500)));
        assert_eq!(ms(u32::MAX), Some(Duration::from_millis(10_000)));
    }

    fn clip(x: f32, y: f32, w: f32, h: f32) -> UiClip {
        UiClip {
            anchor: Anchor::TopLeft,
            offset: Vec2 { x, y },
            size: Vec2 { x: w, y: h },
        }
    }

    #[test]
    fn a_quad_is_cut_to_the_clip_and_its_texture_follows() {
        let c = clip(10.0, 0.0, 100.0, 50.0).rect(800.0, 600.0);
        // Half of it hangs out to the left: the left half of the texture goes with it.
        let (q, uv0, uv1) = clip_quad([0.0, 0.0, 20.0, 20.0], [0.0, 0.0], [1.0, 1.0], c).unwrap();
        assert_eq!(q, [10.0, 0.0, 20.0, 20.0]);
        assert_eq!(uv0, [0.5, 0.0]);
        assert_eq!(uv1, [1.0, 1.0]);
        // Wholly inside: unchanged.
        let inside = clip_quad([20.0, 10.0, 30.0, 20.0], [0.2, 0.2], [0.4, 0.4], c).unwrap();
        assert_eq!(inside, ([20.0, 10.0, 30.0, 20.0], [0.2, 0.2], [0.4, 0.4]));
        // Wholly outside: gone.
        assert!(clip_quad([200.0, 0.0, 220.0, 20.0], [0.0, 0.0], [1.0, 1.0], c).is_none());
    }

    #[test]
    fn the_ui_scale_follows_unity_match_modes() {
        let s = |mode, match_height| ScreenUiScale {
            reference: Vec2 { x: 1000.0, y: 500.0 },
            mode,
            match_height,
        };
        let f = |sc: ScreenUiScale, w, h| ScreenUiScale::factor(Some(&sc), w, h);
        assert_eq!(ScreenUiScale::factor(None, 2000.0, 2000.0), 1.0);
        // Width ratio 2, height ratio 4.
        assert_eq!(f(s(UiScaleMode::MatchWidthOrHeight, 0.0), 2000.0, 2000.0), 2.0);
        assert_eq!(f(s(UiScaleMode::MatchWidthOrHeight, 1.0), 2000.0, 2000.0), 4.0);
        // Halfway on a log scale: the geometric mean.
        let mid = f(s(UiScaleMode::MatchWidthOrHeight, 0.5), 2000.0, 2000.0);
        assert!((mid - 8f32.sqrt()).abs() < 1e-5, "{mid}");
        assert_eq!(f(s(UiScaleMode::Expand, 0.0), 2000.0, 2000.0), 2.0);
        assert_eq!(f(s(UiScaleMode::Shrink, 0.0), 2000.0, 2000.0), 4.0);
        // No area: unscaled.
        assert_eq!(f(s(UiScaleMode::Expand, 0.0), 0.0, 600.0), 1.0);
        let bad = ScreenUiScale {
            reference: Vec2 { x: 0.0, y: 500.0 },
            ..s(UiScaleMode::Expand, 0.0)
        };
        assert_eq!(f(bad, 800.0, 600.0), 1.0);
    }

    #[test]
    fn a_scaled_layout_keeps_its_place_and_proportions() {
        // A node made for 800 x 600, bottom-right with a 10 px margin, on a window twice as big.
        let node = UiNode {
            anchor: Anchor::BottomRight,
            offset: Vec2 { x: -10.0, y: -10.0 },
            size: Vec2 { x: 100.0, y: 50.0 },
            layer: 0,
        };
        assert_eq!(
            layout_scaled(&node, 800.0, 600.0, 1.0),
            layout(&node, 800.0, 600.0)
        );
        assert_eq!(
            layout_scaled(&node, 1600.0, 1200.0, 2.0),
            (1380.0, 1080.0, 200.0, 100.0)
        );
        let c = clip(10.0, 20.0, 30.0, 40.0);
        assert_eq!(c.rect_scaled(1600.0, 1200.0, 2.0), (20.0, 40.0, 60.0, 80.0));
    }

    #[test]
    fn the_player_scale_multiplies_and_stays_within_its_limits() {
        let s = ScreenUiScale {
            reference: Vec2 { x: 800.0, y: 600.0 },
            mode: UiScaleMode::Expand,
            match_height: 0.0,
        };
        let p = |scale| UiPlayerScale { scale };
        // Neither resource: exactly 1; no player: exactly the scene's factor.
        assert_eq!(screen_factor(None, None, 1600.0, 1200.0), 1.0);
        assert_eq!(screen_factor(Some(&s), None, 1600.0, 1200.0), 2.0);
        assert_eq!(screen_factor(Some(&s), Some(&p(1.5)), 1600.0, 1200.0), 3.0);
        assert_eq!(screen_factor(None, Some(&p(1.25)), 1600.0, 1200.0), 1.25);
        assert_eq!(
            screen_factor(None, Some(&p(0.1)), 800.0, 600.0),
            UiPlayerScale::MIN
        );
        assert_eq!(
            screen_factor(None, Some(&p(9.0)), 800.0, 600.0),
            UiPlayerScale::MAX
        );
        assert_eq!(screen_factor(None, Some(&p(f32::NAN)), 800.0, 600.0), 1.0);
    }

    #[test]
    fn a_turned_node_is_hit_where_it_is_drawn() {
        // A 100 x 20 bar turned a quarter about its centre (50, 10) stands 20 x 100.
        let node = UiNode {
            anchor: Anchor::TopLeft,
            offset: Vec2 { x: 0.0, y: 0.0 },
            size: Vec2 { x: 100.0, y: 20.0 },
            layer: 0,
        };
        let r = UiRotate {
            degrees: 90.0,
            pivot: Vec2 { x: 0.5, y: 0.5 },
        };
        assert!(hit(&node, None, 90.0, 10.0, 800.0, 600.0));
        assert!(!hit_turned(&node, None, Some(&r), 90.0, 10.0, 800.0, 600.0));
        assert!(hit_turned(&node, None, Some(&r), 50.0, 50.0, 800.0, 600.0));
        assert!(hit_turned(&node, None, Some(&r), 50.0, -30.0, 800.0, 600.0));
        // Clockwise: the bar's right end goes down.
        let t = r.turn(layout(&node, 800.0, 600.0)).unwrap();
        let (x, y) = t.apply(100.0, 10.0);
        assert!((x - 50.0).abs() < 1e-4 && (y - 60.0).abs() < 1e-4, "{x} {y}");
        let (ux, uy) = t.undo(x, y);
        assert!((ux - 100.0).abs() < 1e-4 && (uy - 10.0).abs() < 1e-4);
        // No turn: the old path.
        let none = UiRotate { degrees: 0.0, ..r };
        assert!(none.turn((0.0, 0.0, 1.0, 1.0)).is_none());
        assert!(hit_turned(&node, None, Some(&none), 90.0, 10.0, 800.0, 600.0));
    }

    #[test]
    fn clicks_outside_the_clip_miss() {
        let node = UiNode {
            anchor: Anchor::TopLeft,
            offset: Vec2 { x: 0.0, y: 0.0 },
            size: Vec2 { x: 100.0, y: 100.0 },
            layer: 0,
        };
        let c = clip(50.0, 0.0, 100.0, 100.0);
        assert!(hit(&node, None, 10.0, 10.0, 800.0, 600.0));
        assert!(!hit(&node, Some(&c), 10.0, 10.0, 800.0, 600.0));
        assert!(hit(&node, Some(&c), 60.0, 10.0, 800.0, 600.0));
    }
}

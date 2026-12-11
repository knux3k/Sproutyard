//! World canvases (decisions 0202, 0534): screen UI nodes (`UiNode` with `UiRect`, `UiText`,
//! `UiClip`, `UiRotate`, `UiButton`) and widget panels (`UiPanel` with a `UiNode`) marked
//! `UiOnCanvas` are laid out in a `UiCanvas`'s pixels as on a screen of that size, with the
//! screen's scale (`ScreenUiScale`, `UiPlayerScale`), and drawn as world quads; a world pointer
//! picks what is under it as the window picks under the mouse. Panels are placed and picked by
//! the screen's own functions (`engine_core::ui_screen::{place_quad, pick, fraction_on}`). Pure
//! functions over plain data, so the drawing and the hit test can be checked without a world.

use crate::components::UiCanvas;
use crate::font::FontData;
use engine_core::spatial::Color;
use engine_core::ui::{Turn, UiClip, UiNode, UiRotate, clip_quad, hit_turned, layout_scaled};
use engine_core::ui_screen::{Corner, ScreenQuads, fit, pick, place_quad};

/// What one node on a canvas shows.
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasLook {
    Rect(Color),
    /// Bitmap-font text as on the screen: `size` pixels per row, upper case.
    Text {
        text: String,
        size: f32,
        color: Color,
    },
    /// Shows nothing (only a button).
    None,
}

/// One node of a canvas, as the module reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasNode {
    pub id: u64,
    pub node: UiNode,
    pub look: CanvasLook,
    pub clip: Option<UiClip>,
    pub rotate: Option<UiRotate>,
    /// Its `UiButton` action ("" for none).
    pub action: String,
}

/// One quad of a canvas: corners clockwise from the top-left one, in canvas meters with the
/// origin at the canvas's top-left corner and y down, each with its texture coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasQuad {
    pub corners: [Corner; 4],
    pub color: [f32; 4],
    /// The image it reads: 0 the font atlas, `p + 1` the image of panel drawing `p` (decision
    /// 0533: a panel's runs that use other images).
    pub image: usize,
}

/// What a pointer at a canvas point is on.
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasTarget {
    /// A `UiButton` node: its scene id and action.
    Button { id: u64, action: String },
    /// A widget panel: its scene id and the point as fractions of its unturned node.
    Panel { id: u64, u: f32, v: f32 },
}

fn rgba(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

/// Draw order on the screen: by layer, then by scene id.
pub fn sort(nodes: &mut [CanvasNode]) {
    nodes.sort_by_key(|n| (n.node.layer, n.id));
}

/// Pixel size of a canvas (at least 1 x 1).
pub fn pixels(canvas: &UiCanvas) -> (f32, f32) {
    (canvas.pixels.x.max(1.0), canvas.pixels.y.max(1.0))
}

/// The quads of a canvas's nodes and panels (each list in draw order), merged in screen draw
/// order (layer, then scene id). `k` is canvas pixels per layout pixel, as
/// `engine_core::ui::screen_factor` gives for a screen of the canvas's pixel size: exactly 1
/// without `ScreenUiScale` and `UiPlayerScale`.
pub fn quads(
    canvas: &UiCanvas,
    nodes: &[CanvasNode],
    panels: &[ScreenQuads],
    font: &FontData,
    k: f32,
) -> Vec<CanvasQuad> {
    let (pw, ph) = pixels(canvas);
    let (kx, ky) = (canvas.size.x / pw, canvas.size.y / ph);
    let mut out = Vec::new();
    let mut push = |corners: [Corner; 4], color: [f32; 4], image: usize| {
        out.push(CanvasQuad {
            corners: corners.map(|([x, y], uv)| ([x * kx, y * ky], uv)),
            color,
            image,
        });
    };
    let (mut n, mut p) = (0, 0);
    while n < nodes.len() || p < panels.len() {
        let node_first = match (nodes.get(n), panels.get(p)) {
            (Some(a), Some(b)) => (a.node.layer, a.id) <= (b.node.layer, b.entity),
            (Some(_), None) => true,
            _ => false,
        };
        if node_first {
            node_quads(&nodes[n], (pw, ph), k, font, &mut |c, color| push(c, color, 0));
            n += 1;
        } else {
            let d = &panels[p];
            let rect = layout_scaled(&d.node, pw, ph, k);
            let (x, y, w, h) = rect;
            let turn = d.rotate.and_then(|r| r.turn(rect));
            let clip = edge(d.clip.map(|c| c.rect_scaled(pw, ph, k)), turn.is_some(), (pw, ph));
            let (s, ox, oy) = fit(d.units, w, h);
            let image = if d.image == font.image_name { 0 } else { p + 1 };
            for q in &d.quads {
                if let Some(c) = place_quad(q, [x + ox, y + oy], s, clip, turn.as_ref()) {
                    push(c, q.color, image);
                }
            }
            p += 1;
        }
    }
    out
}

/// One node's quads in canvas pixels, laid out, clipped and turned as the screen renderer does.
fn node_quads(
    n: &CanvasNode,
    (pw, ph): (f32, f32),
    k: f32,
    font: &FontData,
    push: &mut impl FnMut([Corner; 4], [f32; 4]),
) {
    let rect = layout_scaled(&n.node, pw, ph, k);
    let (x, y, w, h) = rect;
    let turn = n.rotate.and_then(|r| r.turn(rect));
    let clip = edge(n.clip.map(|c| c.rect_scaled(pw, ph, k)), turn.is_some(), (pw, ph));
    // One quad given in pixels with its texture corners at top-left and bottom-right, cut to
    // the node's clip in its unturned frame, then turned.
    let mut quad = |q: [f32; 4], uv_tl: [f32; 2], uv_br: [f32; 2], color: [f32; 4]| {
        let cut = match clip {
            Some(c) => clip_quad(q, uv_tl, uv_br, c),
            None => Some((q, uv_tl, uv_br)),
        };
        if let Some(([x0, y0, x1, y1], tl, br)) = cut {
            push(corners([x0, y0, x1, y1], tl, br, turn.as_ref()), color);
        }
    };
    match &n.look {
        CanvasLook::Rect(c) => {
            if c.a > 0.0 && w > 0.0 && h > 0.0 {
                let [u, v] = font.white_uv;
                quad([x, y, x + w, y + h], [u, v], [u, v], rgba(*c));
            }
        }
        CanvasLook::Text { text, size, color } => {
            let s = *size * k;
            let baseline = y + font.ascent * s;
            let mut pen = x;
            for ch in text.chars().flat_map(char::to_uppercase) {
                let g = *font.glyph(ch);
                if ch != ' ' {
                    let q = [
                        pen + g.rect[0] * s,
                        baseline - g.rect[3] * s,
                        pen + g.rect[2] * s,
                        baseline - g.rect[1] * s,
                    ];
                    // Glyph uv: v0 is the bottom edge, so the top-left corner is (u0, v1).
                    quad(q, [g.uv[0], g.uv[3]], [g.uv[2], g.uv[1]], rgba(*color));
                }
                pen += g.advance * s;
            }
        }
        CanvasLook::None => {}
    }
}

/// A node's clip cut to the canvas, as a window's edge cuts the screen: what grows past the
/// canvas (a scaled-up node) is not drawn in the world beside it. A turned node keeps only its
/// own clip, which is applied in its unturned frame.
fn edge(
    clip: Option<(f32, f32, f32, f32)>,
    turned: bool,
    (pw, ph): (f32, f32),
) -> Option<(f32, f32, f32, f32)> {
    if turned {
        return clip;
    }
    let (x, y, w, h) = clip.unwrap_or((0.0, 0.0, pw, ph));
    let (x0, y0) = (x.max(0.0), y.max(0.0));
    let (x1, y1) = ((x + w).min(pw), (y + h).min(ph));
    Some((x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)))
}

/// Corners of pixel rectangle `r` (clockwise from top-left) with texture corners `tl` and
/// `br`, turned by `turn`.
fn corners(r: [f32; 4], tl: [f32; 2], br: [f32; 2], turn: Option<&Turn>) -> [Corner; 4] {
    let [x0, y0, x1, y1] = r;
    let c = |x: f32, y: f32, u: f32, v: f32| {
        let (x, y) = match turn {
            Some(t) => t.apply(x, y),
            None => (x, y),
        };
        ([x, y], [u, v])
    };
    [
        c(x0, y0, tl[0], tl[1]),
        c(x1, y0, br[0], tl[1]),
        c(x1, y1, br[0], br[1]),
        c(x0, y1, tl[0], br[1]),
    ]
}

/// What is under canvas point (`x`, `y`) in canvas pixels, as the window picks under the
/// mouse: the top-most of the buttons and the panels that take presses (layer, then scene
/// id), with turns, clips and the scale `k` (see [`quads`]).
pub fn target_at(
    canvas: &UiCanvas,
    nodes: &[CanvasNode],
    panels: &[ScreenQuads],
    x: f32,
    y: f32,
    k: f32,
) -> Option<CanvasTarget> {
    let (pw, ph) = pixels(canvas);
    let k = if k > 0.0 { k } else { 1.0 };
    let (x, y, w, h) = (x / k, y / k, pw / k, ph / k);
    let button = nodes
        .iter()
        .filter(|n| {
            !n.action.is_empty() && hit_turned(&n.node, n.clip.as_ref(), n.rotate.as_ref(), x, y, w, h)
        })
        .max_by_key(|n| (n.node.layer, n.id));
    let panel = pick(panels, x, y, w, h);
    match (button, panel) {
        (Some(b), Some((id, _, _, layer))) if (b.node.layer, b.id) > (layer, id) => {
            Some(CanvasTarget::Button {
                id: b.id,
                action: b.action.clone(),
            })
        }
        (_, Some((id, u, v, _))) => Some(CanvasTarget::Panel { id, u, v }),
        (Some(b), None) => Some(CanvasTarget::Button {
            id: b.id,
            action: b.action.clone(),
        }),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::spatial::Vec2;
    use engine_core::ui::Anchor;
    use engine_core::ui_screen::ScreenQuad;

    fn node(id: u64, x: f32, y: f32, w: f32, h: f32, layer: i32, action: &str) -> CanvasNode {
        CanvasNode {
            id,
            node: UiNode {
                anchor: Anchor::TopLeft,
                offset: Vec2 { x, y },
                size: Vec2 { x: w, y: h },
                layer,
            },
            look: CanvasLook::Rect(Color {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            }),
            clip: None,
            rotate: None,
            action: action.to_string(),
        }
    }

    fn panel(id: u64, x: f32, y: f32, layer: i32) -> ScreenQuads {
        ScreenQuads {
            entity: id,
            node: UiNode {
                anchor: Anchor::TopLeft,
                offset: Vec2 { x, y },
                size: Vec2 { x: 200.0, y: 100.0 },
                layer,
            },
            clip: None,
            rotate: None,
            image: String::new(),
            units: Vec2 { x: 2.0, y: 1.0 },
            quads: vec![ScreenQuad {
                rect: [0.0, 0.0, 1.0, 1.0],
                uv: [0.0, 0.0, 1.0, 1.0],
                color: [1.0; 4],
            }],
            pointer: true,
        }
    }

    fn rect_of(q: &CanvasQuad) -> [f32; 4] {
        let [(tl, _), _, (br, _), _] = q.corners;
        [tl[0], tl[1], br[0] - tl[0], br[1] - tl[1]]
    }

    fn near(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn nodes_are_laid_out_in_the_canvas_pixels_and_scaled_to_meters() {
        let canvas = UiCanvas {
            size: Vec2 { x: 1.0, y: 0.5 },
            pixels: Vec2 { x: 1000.0, y: 500.0 },
            ..UiCanvas::default()
        };
        let font = FontData::builtin();
        let q = quads(
            &canvas,
            &[node(1, 100.0, 50.0, 200.0, 100.0, 0, "")],
            &[],
            &font,
            1.0,
        );
        assert_eq!(q.len(), 1);
        assert!(
            near(rect_of(&q[0]), [0.1, 0.05, 0.2, 0.1]),
            "{:?}",
            rect_of(&q[0])
        );
        // The player's scale doubles the node about its anchor, as on a screen.
        let q = quads(
            &canvas,
            &[node(1, 100.0, 50.0, 200.0, 100.0, 0, "")],
            &[],
            &font,
            2.0,
        );
        assert!(near(rect_of(&q[0]), [0.2, 0.1, 0.4, 0.2]), "{:?}", rect_of(&q[0]));
    }

    #[test]
    fn a_turned_node_turns_its_corners_and_its_hit_test() {
        let canvas = UiCanvas {
            size: Vec2 { x: 1.0, y: 1.0 },
            pixels: Vec2 { x: 1000.0, y: 1000.0 },
            ..UiCanvas::default()
        };
        let font = FontData::builtin();
        // A 400 x 100 bar at (300, 450), turned a quarter about its centre (500, 500).
        let mut n = node(1, 300.0, 450.0, 400.0, 100.0, 0, "go");
        n.rotate = Some(UiRotate {
            degrees: 90.0,
            pivot: Vec2 { x: 0.5, y: 0.5 },
        });
        let q = quads(&canvas, std::slice::from_ref(&n), &[], &font, 1.0);
        // Its top-left corner (300, 450) lands at (550, 300).
        let ([x, y], _) = q[0].corners[0];
        assert!((x - 0.55).abs() < 1e-4 && (y - 0.3).abs() < 1e-4, "{x} {y}");
        let at = |x, y| target_at(&canvas, std::slice::from_ref(&n), &[], x, y, 1.0);
        assert_eq!(at(320.0, 500.0), None, "the unturned end is empty now");
        assert!(matches!(
            at(500.0, 320.0),
            Some(CanvasTarget::Button { id: 1, .. })
        ));
    }

    #[test]
    fn the_top_most_of_buttons_and_panels_takes_the_pointer_and_clips_cut_it() {
        let canvas = UiCanvas::default();
        let mut nodes = vec![
            node(2, 0.0, 0.0, 100.0, 100.0, 5, "top"),
            node(1, 0.0, 0.0, 100.0, 100.0, 1, "below"),
        ];
        sort(&mut nodes);
        assert_eq!(nodes[0].id, 1);
        let button = |t: Option<CanvasTarget>| match t {
            Some(CanvasTarget::Button { action, .. }) => Some(action),
            _ => None,
        };
        assert_eq!(
            button(target_at(&canvas, &nodes, &[], 50.0, 50.0, 1.0)).as_deref(),
            Some("top")
        );
        assert_eq!(target_at(&canvas, &nodes, &[], 150.0, 50.0, 1.0), None);
        nodes[1].clip = Some(UiClip {
            anchor: Anchor::TopLeft,
            offset: Vec2 { x: 60.0, y: 0.0 },
            size: Vec2 { x: 40.0, y: 100.0 },
        });
        assert_eq!(
            button(target_at(&canvas, &nodes, &[], 50.0, 50.0, 1.0)).as_deref(),
            Some("below")
        );
        // A panel above both takes the pointer, at fractions of its node; below them it does not.
        let up = [panel(9, 0.0, 0.0, 6)];
        assert_eq!(
            target_at(&canvas, &nodes, &up, 50.0, 25.0, 1.0),
            Some(CanvasTarget::Panel {
                id: 9,
                u: 0.25,
                v: 0.25
            })
        );
        let down = [panel(9, 0.0, 0.0, 0)];
        assert_eq!(
            button(target_at(&canvas, &nodes, &down, 50.0, 25.0, 1.0)).as_deref(),
            Some("below")
        );
        // With the scale doubled, the same fractions at twice the canvas pixels.
        assert_eq!(
            target_at(&canvas, &[], &up, 100.0, 50.0, 2.0),
            Some(CanvasTarget::Panel {
                id: 9,
                u: 0.25,
                v: 0.25
            })
        );
    }

    #[test]
    fn panels_and_nodes_draw_in_screen_order_and_panels_fit_their_node() {
        let canvas = UiCanvas {
            size: Vec2 { x: 1.0, y: 1.0 },
            pixels: Vec2 { x: 1000.0, y: 1000.0 },
            ..UiCanvas::default()
        };
        let font = FontData::builtin();
        let nodes = [
            node(1, 0.0, 0.0, 10.0, 10.0, 0, ""),
            node(3, 0.0, 0.0, 10.0, 10.0, 2, ""),
        ];
        let q = quads(&canvas, &nodes, &[panel(2, 100.0, 100.0, 1)], &font, 1.0);
        assert_eq!(q.len(), 3);
        // The middle quad is the panel's one unit square: 100 px per unit, so 0.1 m.
        assert!(near(rect_of(&q[1]), [0.1, 0.1, 0.1, 0.1]), "{:?}", rect_of(&q[1]));
        assert!(near(rect_of(&q[2]), [0.0, 0.0, 0.01, 0.01]));
    }

    #[test]
    fn text_draws_one_quad_per_letter_inside_its_clip() {
        let canvas = UiCanvas::default();
        let font = FontData::builtin();
        let mut n = node(1, 10.0, 10.0, 200.0, 16.0, 0, "");
        n.look = CanvasLook::Text {
            text: "ab c".into(),
            size: 16.0,
            color: Color {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
        };
        assert_eq!(quads(&canvas, std::slice::from_ref(&n), &[], &font, 1.0).len(), 3);
        n.clip = Some(UiClip {
            anchor: Anchor::TopLeft,
            offset: Vec2 { x: 500.0, y: 0.0 },
            size: Vec2 { x: 10.0, y: 10.0 },
        });
        assert!(quads(&canvas, &[n], &[], &font, 1.0).is_empty());
    }
}

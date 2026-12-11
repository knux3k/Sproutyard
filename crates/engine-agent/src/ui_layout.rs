//! `ui_layout` (decision 0522): where every screen UI node lands at a list of window sizes,
//! with warnings an agent can act on without looking: text that overflows its node, a node
//! cut off by the window edge, two buttons that overlap.
//!
//! It lays out with the same public helpers the renderer and the window's clicks use
//! (`screen_factor`, `layout_scaled`, `UiClip::rect_scaled`, `UiRotate::turn`), so the
//! rectangles are what is drawn and clicked. Nothing here changes the world; rows and warnings
//! live in plain vectors owned by this call and are paged before they leave it.

use crate::observe::{WorldTarget, parse_size, text_extent, with_player_scale, with_world};
use crate::{Agent, Op, op, page};
use engine_core::active::Off;
use engine_core::scene::SceneId;
use engine_core::ui::{
    ScreenUiCutoff, ScreenUiScale, Turn, UiButton, UiClip, UiNode, UiOnCanvas, UiPlayerScale, UiRotate,
    layout_scaled, screen_factor,
};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Window sizes laid out when none are given: a common laptop, a large screen, an old 4:3.
const DEFAULT_SIZES: [&str; 3] = ["1280x720", "1920x1080", "1024x768"];
/// Most window sizes in one call.
const MAX_SIZES: usize = 8;
/// Rows per page by default: about 2 KB of output.
const DEFAULT_ROWS: usize = 12;
/// Warnings returned in full; the rest are only counted.
const MAX_WARNINGS: usize = 12;
/// A node may stick out of the window, and buttons may touch, by this many window pixels
/// before it is a warning (rounding of fractional layouts).
const SLACK: f32 = 0.5;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "ui_layout",
        "Lay out screen UI at window sizes as the renderer does (ScreenUiScale, a player's \
         `player_scale`, UiClip, UiRotate): each node's rectangle per size (paged) and warnings \
         ui.text_overflow, ui.outside_window, ui.buttons_overlap, ui.panel_overflow, \
         ui.item_text_overflow (decisions 0522, 0532).",
        false,
        ui_layout,
    )]
}

#[derive(Deserialize, JsonSchema)]
pub struct UiLayoutInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Window sizes `WIDTHxHEIGHT`, at most 8 (default 1280x720, 1920x1080, 1024x768).
    #[serde(default)]
    pub sizes: Vec<String>,
    /// A player's own UI scale (0.75 to 2) to lay out with; default: what the world has, or 1.
    pub player_scale: Option<f32>,
    /// Only this node (its rows; warnings still cover every node).
    pub id: Option<u64>,
    #[serde(default)]
    pub offset: usize,
    /// Rows per page (default 12).
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema, Clone)]
pub struct SizeOutput {
    pub size: String,
    /// Window pixels per layout pixel at this size (scene scale times player scale).
    pub factor: f64,
}

/// One node at one window size, in window pixels (y down), rounded to 0.01.
#[derive(Serialize, JsonSchema, Clone)]
pub struct NodeRow {
    pub size: String,
    pub id: u64,
    pub layer: i32,
    /// Unturned rectangle: x, y, width, height.
    pub rect: [f64; 4],
    /// The part left by its `UiClip` (unturned), when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible: Option<[f64; 4]>,
    /// Bounding box of the turned node, when it has a `UiRotate`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turned_bounds: Option<[f64; 4]>,
    /// The `UiButton` action, for buttons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<String>,
}

#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct LayoutWarning {
    /// `ui.text_overflow`, `ui.outside_window`, `ui.buttons_overlap`, or for widget panels
    /// `ui.panel_overflow` and `ui.item_text_overflow`.
    pub code: String,
    /// The window size, for warnings that depend on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    pub ids: Vec<u64>,
    pub message: String,
}

#[derive(Serialize, JsonSchema)]
pub struct UiLayoutOutput {
    pub tick: u64,
    pub sizes: Vec<SizeOutput>,
    /// Screen nodes laid out (drawn or clickable, not off, not under a `ScreenUiCutoff`).
    pub node_count: usize,
    pub rows: Vec<NodeRow>,
    pub next_offset: Option<usize>,
    pub warning_count: usize,
    pub warnings: Vec<LayoutWarning>,
}

/// One screen node as the layout needs it: copied out of the world (all `Copy` but the
/// button's action), so the world is free while the text is measured.
struct Node {
    id: u64,
    node: UiNode,
    clip: Option<UiClip>,
    rotate: Option<UiRotate>,
    button: Option<String>,
}

/// A node placed at one size: its quad on screen (turned when it turns) and its visible box.
struct Placed {
    rect: (f32, f32, f32, f32),
    /// None when its clip hides all of it.
    visible: Option<(f32, f32, f32, f32)>,
    turn: Option<Turn>,
}

fn ui_layout(agent: &mut Agent, input: UiLayoutInput) -> Result<UiLayoutOutput, Errors> {
    let sizes = parse_sizes(&input.sizes)?;
    with_world(agent, &input.target, |agent, sim, scene| {
        let base = agent
            .resolve(scene)?
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        Ok(lay_out(
            sim,
            &base,
            &sizes,
            input.player_scale,
            input.id,
            input.offset,
            input.limit,
        ))
    })
}

/// The window sizes of a call, `DEFAULT_SIZES` when none are given: name, width, height.
pub(crate) fn parse_sizes(given: &[String]) -> Result<Vec<(String, f32, f32)>, Errors> {
    let names: Vec<&str> = if given.is_empty() {
        DEFAULT_SIZES.to_vec()
    } else {
        given.iter().map(String::as_str).collect()
    };
    if names.len() > MAX_SIZES {
        return Err(Diagnostic::error(
            "ui.too_many_sizes",
            format!("{} window sizes given; at most {MAX_SIZES}", names.len()),
        )
        .fix("split the sizes over several calls")
        .into());
    }
    let mut sizes = Vec::with_capacity(names.len());
    for n in &names {
        let (w, h) = parse_size(n)?;
        sizes.push((format!("{w}x{h}"), w as f32, h as f32));
    }
    Ok(sizes)
}

/// Lays out the screen UI of `sim` at `sizes` (`base`: the folder fonts are read from).
pub(crate) fn lay_out(
    sim: &mut engine_core::Sim,
    base: &Path,
    sizes: &[(String, f32, f32)],
    player_scale: Option<f32>,
    only: Option<u64>,
    offset: usize,
    limit: Option<usize>,
) -> UiLayoutOutput {
    with_player_scale(sim, player_scale, |sim| {
        let world = &mut sim.world;
        let scale = world.get_resource::<ScreenUiScale>().copied();
        let player = world.get_resource::<UiPlayerScale>().copied();
        let cutoff = world.get_resource::<ScreenUiCutoff>().copied();
        let mut nodes: Vec<Node> = Vec::new();
        if let Some(mut q) = world.try_query_filtered::<(
            &SceneId,
            &UiNode,
            Option<&UiClip>,
            Option<&UiRotate>,
            Option<&UiButton>,
        ), (
            bevy_ecs::query::Without<UiOnCanvas>,
            bevy_ecs::query::Without<Off>,
        )>() {
            for (id, n, clip, rotate, button) in q.iter(world) {
                if !ScreenUiCutoff::shows(cutoff.as_ref(), n.layer) {
                    continue;
                }
                nodes.push(Node {
                    id: id.0,
                    node: *n,
                    clip: clip.copied(),
                    rotate: rotate.copied(),
                    button: button.map(|b| b.action.clone()),
                });
            }
        }
        // Draw order: what is drawn later is on top.
        nodes.sort_by_key(|n| (n.node.layer, n.id));

        let mut warnings = overflow_warnings(world, base);
        #[cfg(feature = "ui3d")]
        warnings.extend(panel_warnings(world, cutoff.as_ref()));
        let mut rows = Vec::new();
        let mut size_out = Vec::with_capacity(sizes.len());
        for (name, w, h) in sizes {
            let k = screen_factor(scale.as_ref(), player.as_ref(), *w, *h);
            size_out.push(SizeOutput {
                size: name.clone(),
                // Four places: a factor of 0.625 must not read as 0.63.
                factor: (f64::from(k) * 1e4).round() / 1e4,
            });
            let placed: Vec<Placed> = nodes.iter().map(|n| place(n, *w, *h, k)).collect();
            for (n, p) in nodes.iter().zip(&placed) {
                if only.is_none_or(|id| id == n.id) {
                    rows.push(row(name, n, p));
                }
                if let Some(out) = outside(p, *w, *h) {
                    warnings.push(LayoutWarning {
                        code: "ui.outside_window".into(),
                        size: Some(name.clone()),
                        ids: vec![n.id],
                        message: format!("node {} reaches {out:.1} px past the window edge", n.id),
                    });
                }
            }
            overlap_warnings(name, &nodes, &placed, &mut warnings);
        }
        let warning_count = warnings.len();
        warnings.truncate(MAX_WARNINGS);
        let (rows_page, next_offset) = page(&rows, offset, Some(limit.unwrap_or(DEFAULT_ROWS)));
        UiLayoutOutput {
            tick: sim.tick(),
            sizes: size_out,
            node_count: nodes.len(),
            rows: rows_page,
            next_offset,
            warning_count,
            warnings,
        }
    })
}

/// Text that does not fit its node. Measured in layout pixels: the renderer scales text and
/// node by the same factor, so the answer is the same at every window size.
fn overflow_warnings(world: &bevy_ecs::world::World, base: &Path) -> Vec<LayoutWarning> {
    let frame = engine_render::extract(world);
    let mut fonts = engine_render::assets::text::Fonts::new();
    let mut out = Vec::new();
    for u in &frame.ui {
        let size = (u.node.size.x, u.node.size.y);
        if let Some((tw, th, true)) = text_extent(&u.look, size, base, &mut fonts) {
            out.push(LayoutWarning {
                code: "ui.text_overflow".into(),
                size: None,
                ids: vec![u.entity],
                message: format!(
                    "text of node {} needs {:.1} x {:.1} px; its node is {:.1} x {:.1}",
                    u.entity, tw, th, size.0, size.1
                ),
            });
        }
    }
    out
}

/// Widget panels on the screen whose items do not fit (decision 0532): `ui.panel_overflow` and
/// `ui.item_text_overflow`, from the layout the widget module draws and clicks with. A panel is
/// scaled as a whole to its node, so these hold at every window size.
#[cfg(feature = "ui3d")]
fn panel_warnings(world: &mut bevy_ecs::world::World, cutoff: Option<&ScreenUiCutoff>) -> Vec<LayoutWarning> {
    use engine_ui3d::{UiContent, UiPanel, UiRuntime};
    let mut found: Vec<(u64, UiPanel, UiContent)> = Vec::new();
    if let Some(mut q) = world.try_query_filtered::<(&SceneId, &UiNode, &UiPanel, &UiContent), (
        bevy_ecs::query::Without<UiOnCanvas>,
        bevy_ecs::query::Without<Off>,
    )>() {
        // Cloned so the runtime's layout cache can be read beside them.
        found.extend(
            q.iter(world)
                .filter(|(_, n, ..)| ScreenUiCutoff::shows(cutoff, n.layer))
                .map(|(id, _, p, c)| (id.0, p.clone(), c.clone())),
        );
    }
    found.sort_by_key(|f| f.0);
    let Some(rt) = world.get_resource::<UiRuntime>() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, panel, content) in &found {
        let lay = rt.layout(*id, panel, content);
        for issue in engine_ui3d::layout::issues(&rt.drawn(panel), content, &lay, &rt.font) {
            out.push(LayoutWarning {
                code: issue.code.into(),
                size: None,
                ids: vec![*id],
                message: format!("panel {id}: {}", issue.message),
            });
        }
    }
    out
}

fn place(n: &Node, w: f32, h: f32, k: f32) -> Placed {
    let rect = layout_scaled(&n.node, w, h, k);
    let visible = match n.clip {
        Some(c) => intersect(rect, c.rect_scaled(w, h, k)),
        None => Some(rect),
    };
    Placed {
        rect,
        visible,
        turn: n.rotate.and_then(|r| r.turn(rect)),
    }
}

/// The visible part's corners on screen: turned when the node turns (its clip turns with it).
fn corners(p: &Placed) -> Option<[(f32, f32); 4]> {
    let v = p.visible?;
    Some(match &p.turn {
        Some(t) => t.corners(v),
        None => {
            let (x, y, w, h) = v;
            [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
        }
    })
}

fn bounds(c: &[(f32, f32); 4]) -> (f32, f32, f32, f32) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in c {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    (x0, y0, x1 - x0, y1 - y0)
}

fn row(size: &str, n: &Node, p: &Placed) -> NodeRow {
    let r4 = |(x, y, w, h): (f32, f32, f32, f32)| [round(x), round(y), round(w), round(h)];
    NodeRow {
        size: size.to_string(),
        id: n.id,
        layer: n.node.layer,
        rect: r4(p.rect),
        visible: match (n.clip, p.visible) {
            (None, _) => None,
            (Some(_), Some(v)) => Some(r4(v)),
            (Some(_), None) => Some([0.0; 4]),
        },
        turned_bounds: p.turn.and_then(|_| Some(r4(bounds(&corners(p)?)))),
        button: n.button.clone(),
    }
}

/// How far the visible node reaches past the window edge, when more than [`SLACK`].
fn outside(p: &Placed, w: f32, h: f32) -> Option<f32> {
    let (x, y, bw, bh) = bounds(&corners(p)?);
    let out = (-x).max(-y).max(x + bw - w).max(y + bh - h);
    (out > SLACK).then_some(out)
}

/// Every pair of buttons whose visible parts overlap by more than [`SLACK`] at this size.
fn overlap_warnings(size: &str, nodes: &[Node], placed: &[Placed], out: &mut Vec<LayoutWarning>) {
    let buttons: Vec<(u64, [(f32, f32); 4])> = nodes
        .iter()
        .zip(placed)
        .filter(|(n, _)| n.button.is_some())
        .filter_map(|(n, p)| Some((n.id, corners(p)?)))
        .collect();
    for (i, (a, qa)) in buttons.iter().enumerate() {
        for (b, qb) in &buttons[i + 1..] {
            let depth = overlap_depth(qa, qb);
            if depth > SLACK {
                out.push(LayoutWarning {
                    code: "ui.buttons_overlap".into(),
                    size: Some(size.to_string()),
                    ids: vec![*a, *b],
                    message: format!(
                        "buttons {a} and {b} overlap by {depth:.1} px; a click there takes the upper one"
                    ),
                });
            }
        }
    }
}

/// How deep two convex quads overlap: the smallest overlap of their shadows on the edge
/// normals of both (separating axis test). Zero or less: they do not overlap.
fn overlap_depth(a: &[(f32, f32); 4], b: &[(f32, f32); 4]) -> f32 {
    let mut least = f32::MAX;
    for q in [a, b] {
        for i in 0..4 {
            let (x0, y0) = q[i];
            let (x1, y1) = q[(i + 1) % 4];
            let (nx, ny) = (y0 - y1, x1 - x0);
            let len = (nx * nx + ny * ny).sqrt();
            if len == 0.0 {
                continue;
            }
            let (nx, ny) = (nx / len, ny / len);
            let span = |q: &[(f32, f32); 4]| {
                q.iter()
                    .map(|&(x, y)| x * nx + y * ny)
                    .fold((f32::MAX, f32::MIN), |(lo, hi), d| (lo.min(d), hi.max(d)))
            };
            let ((alo, ahi), (blo, bhi)) = (span(a), span(b));
            least = least.min(ahi.min(bhi) - alo.max(blo));
        }
    }
    least
}

fn intersect(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> Option<(f32, f32, f32, f32)> {
    let (x0, y0) = (a.0.max(b.0), a.1.max(b.1));
    let (x1, y1) = ((a.0 + a.2).min(b.0 + b.2), (a.1 + a.3).min(b.1 + b.3));
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// To 0.01 pixel, as f64 so the JSON shows the short decimal (an f32 widens to 1.600000023).
fn round(v: f32) -> f64 {
    (f64::from(v) * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f32, y: f32, s: f32) -> [(f32, f32); 4] {
        [(x, y), (x + s, y), (x + s, y + s), (x, y + s)]
    }

    #[test]
    fn overlap_depth_separates_touching_and_overlapping_quads() {
        assert!(overlap_depth(&square(0.0, 0.0, 10.0), &square(10.0, 0.0, 10.0)) <= 0.0);
        assert!(overlap_depth(&square(0.0, 0.0, 10.0), &square(30.0, 0.0, 10.0)) < 0.0);
        assert_eq!(
            overlap_depth(&square(0.0, 0.0, 10.0), &square(7.0, 2.0, 10.0)),
            3.0
        );
        // A diamond beside a square: their boxes overlap, the shapes do not.
        let diamond = [(13.0, 8.0), (18.0, 13.0), (13.0, 18.0), (8.0, 13.0)];
        assert!(overlap_depth(&square(0.0, 0.0, 10.0), &diamond) < 0.0);
    }

    #[test]
    fn intersect_keeps_the_shared_part() {
        assert_eq!(
            intersect((0.0, 0.0, 10.0, 10.0), (5.0, 5.0, 10.0, 10.0)),
            Some((5.0, 5.0, 5.0, 5.0))
        );
        assert_eq!(intersect((0.0, 0.0, 10.0, 10.0), (10.0, 0.0, 5.0, 5.0)), None);
    }
}

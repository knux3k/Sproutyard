//! Panels on the screen (decision 0524): an entity with `UiPanel` + `UiContent` and a core
//! `UiNode` is a screen panel. It is laid out by the same [`crate::layout::compute`] in the
//! same panel units as a world panel, then scaled by one factor to fit its node and centred
//! there ([`engine_core::ui_screen::fit`]), so the same panel data gives the same layout
//! in both places. Its values change through the same interaction code, so they are saved and
//! hashed alike.
//!
//! Presses come from the `ui.screen.*` actions (decision 0525), which the window sets from
//! its click test and recordings replay; [`screen_pointer`] reads them.

use crate::components::{UiContent, UiPanel};
use crate::layout::{Mesh, Quad};
use crate::runtime::UiRuntime;
use bevy_ecs::prelude::*;
use engine_core::actions::ActionState;
use engine_core::active::Off;
use engine_core::scene::SceneId;
use engine_core::spatial::Vec2;
use engine_core::ui::{UiClip, UiNode, UiOnCanvas, UiRotate};
use engine_core::ui_screen::{
    self, POINTER_DOWN, POINTER_ITEM, POINTER_NODE, POINTER_SCROLL, POINTER_X, POINTER_Y, ScreenQuad,
    ScreenQuads,
};

/// Pointer id of the screen pointer in `UiEvent::pointer` (world pointers count from 0).
pub const SCREEN_POINTER: u32 = u32::MAX;

/// The screen pointer of this tick, read from the `ui.screen.*` actions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenPointer {
    /// Scene id of the node it is on (0: none).
    pub node: u64,
    /// Fractions of the node's rectangle.
    pub x: f32,
    pub y: f32,
    pub down: bool,
    pub scroll: f32,
    /// Index of the item the press hit, when the recording names one (decision 0888).
    pub item: Option<usize>,
}

/// The screen pointer, or None when no `ui.screen.*` action was ever set (most scenes).
pub fn screen_pointer(actions: Option<&ActionState>) -> Option<ScreenPointer> {
    let a = actions?;
    let v = |name: &str| a.values.get(name).copied();
    let node = v(POINTER_NODE)?;
    Some(ScreenPointer {
        node: if node.is_finite() && node >= 1.0 {
            node as u64
        } else {
            0
        },
        x: v(POINTER_X).unwrap_or(0.0),
        y: v(POINTER_Y).unwrap_or(0.0),
        down: v(POINTER_DOWN).unwrap_or(0.0) > 0.5,
        scroll: v(POINTER_SCROLL).unwrap_or(0.0),
        item: v(POINTER_ITEM)
            .filter(|i| i.is_finite() && *i >= 1.0)
            .map(|i| i as usize - 1),
    })
}

/// The item of screen panel `node` at fractions (`x`, `y`) of its node, for the window's
/// press ([`engine_core::ui_screen::ScreenItemHook`], decision 0888): the same panel point and
/// item lookup as the widget tick's.
pub(crate) fn item_hook(world: &World, node: u64, x: f32, y: f32) -> Option<usize> {
    let rt = world.get_resource::<UiRuntime>()?;
    let mut q = world
        .try_query_filtered::<(&SceneId, &UiPanel, &UiContent, &UiNode), (Without<UiOnCanvas>, Without<Off>)>(
        )?;
    let (_, panel, content, n) = q.iter(world).find(|(id, ..)| id.0 == node)?;
    rt.sync_labels(world);
    let (px, py) = panel_point(panel.size, n.size, x, y);
    let lay = rt.layout(node, panel, content);
    crate::layout::item_at(&rt.drawn(panel), content, &lay, px, py)
}

/// Panel coordinates (meters from the top-left corner, y down, as world hits give) of the
/// point at fractions (`fx`, `fy`) of a node `node_size` holding a panel `panel_size`.
pub fn panel_point(panel_size: Vec2, node_size: Vec2, fx: f32, fy: f32) -> (f32, f32) {
    let (s, ox, oy) = ui_screen::fit(panel_size, node_size.x, node_size.y);
    if s <= 0.0 {
        return (-1.0, -1.0);
    }
    ((fx * node_size.x - ox) / s, (fy * node_size.y - oy) / s)
}

/// The quads of `mesh` back to front, cut into runs that share an image: `(image, quads)`.
/// A panel without images is one run, as before images (decision 0533).
fn to_screen(mesh: &Mesh) -> Vec<(&str, Vec<ScreenQuad>)> {
    // World panels lift each layer toward the viewer; on the screen the order does it, so
    // the quads go back to front by layer (a stable sort keeps item order within a layer).
    // With several images, quads of one layer are grouped by image so the runs stay few.
    let mut order: Vec<&Quad> = mesh.quads.iter().collect();
    if mesh.one_image() {
        order.sort_by_key(|q| q.layer);
    } else {
        order.sort_by_key(|q| (q.layer, q.image));
    }
    let mut runs: Vec<(&str, Vec<ScreenQuad>)> = Vec::new();
    for q in order {
        let Some(name) = mesh.images.get(q.image as usize) else {
            continue;
        };
        let quad = ScreenQuad {
            rect: [q.rect.x, q.rect.y, q.rect.w, q.rect.h],
            uv: q.uv,
            color: q.color,
        };
        match runs.last_mut() {
            Some((image, quads)) if *image == name.as_str() => quads.push(quad),
            _ => runs.push((name.as_str(), vec![quad])),
        }
    }
    runs
}

/// What one panel shows as screen drawings: one per run of quads that share an image, the
/// first taking the pointer. The screen hook and world canvases both build their panels here
/// (decision 0534), so a panel draws the same quads in both places.
#[allow(clippy::too_many_arguments)]
fn drawing(
    rt: &UiRuntime,
    id: u64,
    panel: &UiPanel,
    content: &UiContent,
    node: &UiNode,
    clip: Option<&UiClip>,
    rotate: Option<&UiRotate>,
    quads: bool,
    out: &mut Vec<ScreenQuads>,
) {
    let one = |image: String, quads: Vec<ScreenQuad>, pointer: bool| ScreenQuads {
        entity: id,
        node: *node,
        clip: clip.copied(),
        rotate: rotate.copied(),
        image,
        units: panel.size,
        quads,
        pointer,
    };
    if !quads {
        out.push(one(rt.font.image_name.clone(), Vec::new(), panel.interactive));
        return;
    }
    let mesh = rt.quads(id, panel, content);
    let runs = to_screen(&mesh);
    if runs.is_empty() {
        out.push(one(rt.font.image_name.clone(), Vec::new(), panel.interactive));
    }
    for (k, (image, quads)) in runs.into_iter().enumerate() {
        out.push(one(image.to_string(), quads, k == 0 && panel.interactive));
    }
}

/// The `ScreenDrawHook`: every screen panel, with its quads when asked.
pub(crate) fn screen_hook(world: &World, quads: bool, out: &mut Vec<ScreenQuads>) {
    let Some(rt) = world.get_resource::<UiRuntime>() else {
        return;
    };
    if quads {
        rt.sync_labels(world);
    }
    let Some(mut q) = world.try_query_filtered::<(
        &SceneId,
        &UiPanel,
        &UiContent,
        &UiNode,
        Option<&UiClip>,
        Option<&UiRotate>,
    ), (Without<UiOnCanvas>, Without<Off>)>() else {
        return;
    };
    for (id, panel, content, node, clip, rotate) in q.iter(world) {
        drawing(rt, id.0, panel, content, node, clip, rotate, quads, out);
    }
}

/// The panels on world canvas `canvas` as screen drawings (decision 0534), in screen draw order
/// (layer, then scene id). Empty for a scene without such panels. The runtime is passed in
/// because the widget tick holds it outside the world while it runs.
pub(crate) fn canvas_drawings(world: &World, rt: &UiRuntime, canvas: u64, quads: bool) -> Vec<ScreenQuads> {
    let mut out = Vec::new();
    let Some(mut q) = world.try_query_filtered::<(
        &SceneId,
        &UiOnCanvas,
        &UiPanel,
        &UiContent,
        &UiNode,
        Option<&UiClip>,
        Option<&UiRotate>,
    ), Without<Off>>() else {
        return out;
    };
    for (id, on, panel, content, node, clip, rotate) in q.iter(world) {
        if on.canvas == canvas {
            drawing(rt, id.0, panel, content, node, clip, rotate, quads, &mut out);
        }
    }
    // Stable: the runs of one panel keep their order.
    out.sort_by_key(|d| (d.node.layer, d.entity));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_fractions_map_to_panel_meters() {
        let panel = Vec2 { x: 0.5, y: 0.25 };
        // Same aspect: the corners map to the panel's corners.
        assert_eq!(
            panel_point(panel, Vec2 { x: 500.0, y: 250.0 }, 0.0, 0.0),
            (0.0, 0.0)
        );
        assert_eq!(
            panel_point(panel, Vec2 { x: 500.0, y: 250.0 }, 1.0, 1.0),
            (0.5, 0.25)
        );
        // A taller node: the panel sits in the middle, 100 px down.
        let (x, y) = panel_point(panel, Vec2 { x: 500.0, y: 450.0 }, 0.5, 100.0 / 450.0);
        assert!((x - 0.25).abs() < 1e-6 && y.abs() < 1e-6, "{x} {y}");
    }

    #[test]
    fn the_pointer_is_absent_until_an_action_names_a_node() {
        let mut a = ActionState::default();
        assert_eq!(screen_pointer(Some(&a)), None);
        a.values.insert(POINTER_NODE.into(), 7.0);
        a.values.insert(POINTER_X.into(), 0.25);
        a.values.insert(POINTER_DOWN.into(), 1.0);
        let p = screen_pointer(Some(&a)).unwrap();
        assert_eq!((p.node, p.x, p.y, p.down, p.scroll), (7, 0.25, 0.0, true, 0.0));
        a.values.insert(POINTER_NODE.into(), 0.0);
        assert_eq!(screen_pointer(Some(&a)).unwrap().node, 0);
    }
}

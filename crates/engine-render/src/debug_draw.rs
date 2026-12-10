//! Draws debug layers and entity labels onto a copy of a frame (package TLS-2, decisions
//! 0631 and 0632). Presentation only: it reads the world, adds quads and screen text to the
//! `FrameData` it is given and returns what it drew as data. The renderer needs nothing new.
//!
//! Ownership: the caller owns the frame copy and the world; this borrows both. Text is
//! kept as owned `String`s inside the UI draws it appends.

use crate::extract::{FrameData, UiDraw, UiLook, View};
use bevy_ecs::world::World;
use engine_core::debug::{self, Shape};
use engine_core::scene::SceneName;
use engine_core::spatial::{QuadVertex, Vec2 as CVec2, WorldQuads};
use engine_core::ui::{Anchor, UiNode};
use glam::{Vec2, Vec3, Vec4};

/// UI layer of debug text: above game UI.
const LAYER: i32 = 1_000_000;
/// Text entries one frame considers; the rest count as skipped.
const MAX_TEXTS: usize = 600;
const COLOR_ID: [f32; 4] = [1.0, 0.95, 0.4, 1.0];

/// What to draw.
#[derive(Debug, Clone, Default)]
pub struct DebugRequest {
    /// Layer names (`engine_core::debug::layers`).
    pub layers: Vec<String>,
    /// Write the scene id at each visible entity.
    pub labels: bool,
}

/// One label that was drawn: the entity and the pixel rectangle of its text.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub id: u64,
    pub name: Option<String>,
    /// `[x0, y0, x1, y1]` in pixels, y down.
    pub rect: [f32; 4],
}

/// What was drawn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DebugReport {
    /// Entity labels drawn (`labels: true`), by entity id.
    pub labels: Vec<Label>,
    /// Texts (labels and layer texts) not drawn because they would overlap one drawn.
    pub skipped: usize,
    /// Shapes the layers dropped past their limit.
    pub dropped: usize,
    /// Shapes drawn.
    pub shapes: usize,
}

/// Pixel position (y down) of a world point in `view`, `None` behind the camera or outside
/// the depth range.
pub fn project(view: &View, p: Vec3, w: f32, h: f32) -> Option<Vec2> {
    let clip = view.proj * view.view * Vec4::new(p.x, p.y, p.z, 1.0);
    if clip.w <= 1e-6 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if !(0.0..=1.0).contains(&ndc.z) {
        return None;
    }
    Some(Vec2::new((ndc.x + 1.0) * 0.5 * w, (1.0 - ndc.y) * 0.5 * h))
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Adds the layers' lines and texts and the entity labels to `frame`, seen through `view`
/// on a `w` x `h` image. An unknown layer name is an error that lists the known names.
pub fn apply(
    frame: &mut FrameData,
    world: &World,
    view: &View,
    (w, h): (u32, u32),
    req: &DebugRequest,
) -> Result<DebugReport, String> {
    let (wf, hf) = (w as f32, h as f32);
    let list = debug::collect(world, &req.layers)?;
    let mut report = DebugReport {
        dropped: list.dropped,
        ..DebugReport::default()
    };
    let eye = [view.eye.x, view.eye.y, view.eye.z];
    let vertices: Vec<QuadVertex> = debug::lines(&list, eye);
    report.shapes = list.shapes.len();
    if !vertices.is_empty() {
        frame.quads.push(WorldQuads {
            image: "builtin:white".to_string(),
            vertices,
        });
    }
    // Text: first the entity labels (so they win a tie), then the layers' texts, each in
    // order; one that overlaps an earlier one is skipped and counted.
    let size = if hf >= 720.0 { 16.0 } else { 8.0 };
    let char_w = size * 0.75;
    let mut taken: Vec<[f32; 4]> = Vec::new();
    let mut texts: Vec<(Vec2, String, [f32; 4], Option<u64>)> = Vec::new();
    if req.labels {
        let mut seen: Vec<(u64, Vec3)> = Vec::new();
        for m in &frame.meshes {
            seen.push((m.entity, m.world.w_axis.truncate()));
        }
        for s in &frame.sprites {
            seen.push((s.entity, s.world.w_axis.truncate()));
        }
        seen.sort_by_key(|s| s.0);
        seen.dedup_by_key(|s| s.0);
        for (id, at) in seen {
            if let Some(p) = project(view, at, wf, hf)
                && p.x >= 0.0
                && p.y >= 0.0
                && p.x < wf
                && p.y < hf
            {
                texts.push((p, id.to_string(), COLOR_ID, Some(id)));
            }
        }
    }
    for s in &list.shapes {
        if let Shape::Text { at, text } = &s.shape
            && let Some(p) = project(view, Vec3::from_array(*at), wf, hf)
            && p.x >= 0.0
            && p.y >= 0.0
            && p.x < wf
            && p.y < hf
        {
            texts.push((p, text.clone(), s.color, None));
        }
    }
    report.skipped += texts.len().saturating_sub(MAX_TEXTS);
    texts.truncate(MAX_TEXTS);
    let names: Vec<(u64, String)> = if req.labels && !texts.is_empty() {
        let mut v = Vec::new();
        if let Some(mut q) = world.try_query::<(&engine_core::scene::SceneId, &SceneName)>() {
            v.extend(q.iter(world).map(|(i, n)| (i.0, n.0.clone())));
        }
        v.sort_by_key(|n| n.0);
        v
    } else {
        Vec::new()
    };
    let base = u64::MAX - 2_000_000;
    for (p, text, color, id) in texts {
        let (tw, th) = (text.chars().count() as f32 * char_w, size);
        let rect = [p.x, p.y, p.x + tw, p.y + th];
        if taken.iter().any(|t| overlaps(*t, rect)) {
            report.skipped += 1;
            continue;
        }
        taken.push(rect);
        if let Some(id) = id {
            let name = names
                .binary_search_by_key(&id, |n| n.0)
                .ok()
                .map(|i| names[i].1.clone());
            report.labels.push(Label { id, name, rect });
        }
        // A dark backing keeps the text readable on any picture.
        let node = |x: f32, y: f32, w: f32, h: f32| UiNode {
            anchor: Anchor::TopLeft,
            offset: CVec2 { x, y },
            size: CVec2 { x: w, y: h },
            layer: LAYER,
        };
        let n = frame.ui.len() as u64;
        frame.ui.push(UiDraw {
            entity: base + n,
            node: node(rect[0] - 1.0, rect[1] - 1.0, tw + 2.0, th + 2.0),
            look: UiLook::Rect {
                color: [0.0, 0.0, 0.0, 0.6],
            },
            clip: None,
            rotate: None,
            view: None,
            follow: None,
        });
        frame.ui.push(UiDraw {
            entity: base + n + 1,
            node: node(rect[0], rect[1], tw, th),
            look: UiLook::Text { text, size, color },
            clip: None,
            rotate: None,
            view: None,
            follow: None,
        });
    }
    // The frame's UI order is by layer then entity (the extractor sorted it): keep that.
    frame.ui.sort_by_key(|u| (u.node.layer, u.entity));
    Ok(report)
}

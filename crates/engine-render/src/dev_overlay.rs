//! The development overlay (TLS-3, decision 0634): a frame time graph, tick time, draw calls
//! and heap size in the window's top-left corner, toggled with F3 in `sproutyard run`.
//!
//! It is screen UI added to the extracted frame after extraction, so it never enters the
//! world, the state hash or a screenshot. Its numbers come from the simulation's profile
//! (`engine_core::profile`), which the overlay turns on while it is shown.

use crate::extract::{UiDraw, UiLook};
use engine_core::profile::Profiler;
use engine_core::spatial::Vec2;
use engine_core::ui::{Anchor, UiNode};

/// Above any game layer.
const LAYER: i32 = i32::MAX - 8;
/// Bars of the frame graph (one per frame, newest on the right).
pub const BARS: usize = 120;
const BAR_W: f32 = 2.0;
const GRAPH_H: f32 = 40.0;
/// The graph's top is this many milliseconds (two 60 Hz frames).
const GRAPH_MS: f64 = 1000.0 / 30.0;
const PAD: f32 = 6.0;
const TEXT: f32 = 8.0;
const WIDTH: f32 = BARS as f32 * BAR_W + 2.0 * PAD;
/// Not a scene entity: overlay draws use ids no scene uses.
const ENTITY: u64 = u64::MAX - 64;

/// What the overlay shows besides the profile.
#[derive(Debug, Clone, Copy, Default)]
pub struct OverlayNumbers {
    pub draw_calls: u32,
    /// Live heap bytes of the process (0 when the binary does not count them).
    pub heap_bytes: u64,
}

fn node(x: f32, y: f32, w: f32, h: f32, layer: i32) -> UiNode {
    UiNode {
        anchor: Anchor::TopLeft,
        offset: Vec2 { x, y },
        size: Vec2 { x: w, y: h },
        layer,
    }
}

fn draw(n: u64, node: UiNode, look: UiLook) -> UiDraw {
    UiDraw {
        entity: ENTITY + n,
        node,
        look,
        clip: None,
        rotate: None,
        view: None,
        follow: None,
    }
}

/// The overlay's draws: a panel, four lines of text and the frame graph. Appended to
/// `FrameData::ui`, which is sorted by layer before drawing.
pub fn draws(profile: Option<&Profiler>, numbers: OverlayNumbers) -> Vec<UiDraw> {
    let frames: Vec<f64> = profile.map_or_else(Vec::new, |p| p.frames().map(|f| f.ms).collect());
    let frame_ms = frames.last().copied().unwrap_or(0.0);
    let frame_max = frames.iter().copied().fold(0.0, f64::max);
    let tick_ms = profile
        .and_then(Profiler::last)
        .map_or(0.0, |r| r.total_ns as f64 / 1e6);
    let budget = profile.map_or(1000.0 / 60.0, |p| p.settings().frame_budget_ms);
    let lines = [
        format!("frame {frame_ms:.1} ms  max {frame_max:.1}"),
        format!("tick {tick_ms:.2} ms"),
        format!("draws {}", numbers.draw_calls),
        format!("heap {:.1} MB", numbers.heap_bytes as f64 / (1024.0 * 1024.0)),
    ];
    let text_h = lines.len() as f32 * (TEXT + 2.0);
    let height = PAD * 3.0 + text_h + GRAPH_H;
    let mut out = Vec::with_capacity(2 + lines.len() + BARS);
    out.push(draw(
        0,
        node(4.0, 4.0, WIDTH, height, LAYER),
        UiLook::Rect {
            color: [0.0, 0.0, 0.0, 0.6],
        },
    ));
    for (i, line) in lines.into_iter().enumerate() {
        out.push(draw(
            1 + i as u64,
            node(
                4.0 + PAD,
                4.0 + PAD + i as f32 * (TEXT + 2.0),
                WIDTH - 2.0 * PAD,
                TEXT,
                LAYER + 1,
            ),
            UiLook::Text {
                text: line,
                size: TEXT,
                color: [1.0, 1.0, 1.0, 1.0],
            },
        ));
    }
    let base = 4.0 + 2.0 * PAD + text_h + GRAPH_H;
    let first = BARS.saturating_sub(frames.len());
    for (i, ms) in frames.iter().rev().take(BARS).rev().enumerate() {
        let h = ((ms / GRAPH_MS).min(1.0) as f32 * GRAPH_H).max(1.0);
        let color = if *ms > budget {
            [1.0, 0.3, 0.2, 1.0]
        } else {
            [0.3, 0.9, 0.4, 1.0]
        };
        out.push(draw(
            16 + i as u64,
            node(
                4.0 + PAD + (first + i) as f32 * BAR_W,
                base - h,
                BAR_W,
                h,
                LAYER + 1,
            ),
            UiLook::Rect { color },
        ));
    }
    // The budget line across the graph.
    let line_y = base - ((budget / GRAPH_MS).min(1.0) as f32 * GRAPH_H);
    out.push(draw(
        15,
        node(4.0 + PAD, line_y, BARS as f32 * BAR_W, 1.0, LAYER + 2),
        UiLook::Rect {
            color: [1.0, 1.0, 0.3, 0.8],
        },
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_without_a_profile_is_a_panel_and_text() {
        let d = draws(
            None,
            OverlayNumbers {
                draw_calls: 12,
                heap_bytes: 3 << 20,
            },
        );
        assert_eq!(d.len(), 6);
        assert!(d.iter().all(|u| u.node.layer >= LAYER));
        let texts: Vec<&str> = d
            .iter()
            .filter_map(|u| match &u.look {
                UiLook::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts[2], "draws 12");
        assert_eq!(texts[3], "heap 3.0 MB");
    }
}

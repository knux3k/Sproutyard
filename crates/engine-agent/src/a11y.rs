//! `a11y_check` and `a11y_view` (decision 0688, roadmap A11Y-2).
//!
//! `a11y_check` reads a game's screen UI and, when asked, a run of it, and reports what a
//! player with less sight, a pad or a small screen would run into, as warnings with stable
//! codes: low text contrast, small text, small pointer targets, states told apart by colour
//! alone, flashes, and controls a pad cannot reach. `a11y_view` draws a scene as a player
//! with one kind of colour blindness would see it.
//!
//! Ownership: each call loads or borrows one world, copies what it measures into plain
//! vectors it owns, and drops them on return; nothing is kept between calls and the world is
//! not changed (a run for the flash check steps a scene the call loaded itself). Warnings
//! and rows are cut to a fixed length before they leave the call.

use crate::observe::{ScreenshotInput, ScreenshotOutput, WorldTarget, parse_size, with_kept, with_world};
use crate::ui_layout::parse_sizes;
use crate::{Agent, Op, op};
use engine_core::access::{self, ColorFilter};
use engine_core::active::Off;
use engine_core::scene::SceneId;
use engine_core::ui::{ScreenUiCutoff, UiButton, UiNode, UiOnCanvas, layout_scaled, screen_factor};
use engine_core::{Diagnostic, Errors};
use engine_render::extract::{UiDraw, UiLook};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Text contrast under 4.5 to 1 (3 to 1 for large text).
pub const LOW_CONTRAST: &str = "a11y.low_contrast";
/// Text shorter than the least a window of that size allows.
pub const TEXT_SMALL: &str = "a11y.text_small";
/// A button or control smaller than the least a pointer can hit.
pub const TARGET_SMALL: &str = "a11y.target_small";
/// Two fills told apart by colour alone.
pub const COLOUR_ONLY: &str = "a11y.colour_only";
/// More than three flashes in one second of a run.
pub const FLASH: &str = "a11y.flash";
/// A control a pad cannot reach.
pub const PAD_UNREACHABLE: &str = "a11y.pad_unreachable";
/// A focus link that goes against its direction.
pub const PAD_ORDER: &str = "a11y.pad_order";

/// The smallest window the engine supports (half of 1080p, as its own examples use), and a
/// handheld screen (7 inch, 1280x800).
const DEFAULT_SIZES: [&str; 2] = ["960x540", "1280x800"];
/// Text is at least this share of the window height, and never under `MIN_TEXT_PX`.
const TEXT_SHARE: f32 = 0.02;
const MIN_TEXT_PX: f32 = 12.0;
/// A pointer target is at least this many window pixels on each side (WCAG 2.2, 2.5.8).
const TARGET_PX: f32 = 24.0;
/// Warnings returned in full; the rest are only counted.
const MAX_WARNINGS: usize = 12;
/// Fills compared for colour alone (pairs grow with the square).
const MAX_FILLS: usize = 64;
/// Most ticks a run for the flash check may have, and the size its frames are drawn at.
const MAX_RUN: u64 = 1800;
const RUN_SIZE: (u32, u32) = (96, 54);
/// Ticks a second of a run (the fixed step).
const TICKS_PER_SECOND: f32 = 60.0;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "a11y_check",
            "Check a game for players with less sight, a pad or a small screen: text contrast and \
             size, pointer targets, states told apart by colour alone, flashes in a run, controls \
             a pad cannot reach. Warnings a11y.* (0688).",
            false,
            check,
        ),
        op(
            "a11y_view",
            "Draw a scene as a player with protanopia, deuteranopia, tritanopia or no colour at \
             all sees it (the filters a player can turn on), to a PNG (0688).",
            false,
            view,
        ),
    ]
}

// ---------------------------------------------------------------- inputs and outputs

#[derive(Deserialize, JsonSchema)]
pub struct CheckInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Window sizes `WIDTHxHEIGHT` to check text and targets at (default 960x540, 1280x800).
    #[serde(default)]
    pub sizes: Vec<String>,
    /// Also play this many more ticks of a `scene` target (at most 1800) and check for flashes.
    #[serde(default)]
    pub run_ticks: u64,
}

#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct A11yWarning {
    /// `a11y.low_contrast`, `a11y.text_small`, `a11y.target_small`, `a11y.colour_only`,
    /// `a11y.flash`, `a11y.pad_unreachable`, `a11y.pad_order`.
    pub code: String,
    /// The window size, for warnings that depend on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// Scene ids of the nodes or panels concerned.
    pub ids: Vec<u64>,
    pub message: String,
}

#[derive(Serialize, JsonSchema, Default, Debug, PartialEq)]
pub struct Checked {
    pub texts: usize,
    pub fills: usize,
    pub buttons: usize,
    pub panels: usize,
    pub controls: usize,
    pub frames: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct CheckOutput {
    pub tick: u64,
    pub sizes: Vec<String>,
    pub checked: Checked,
    /// The most flashes in one second of the run (absent without `run_ticks`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flashes_per_second: Option<u32>,
    pub warning_count: usize,
    pub warnings: Vec<A11yWarning>,
}

// ---------------------------------------------------------------- the check

fn warn(out: &mut Vec<A11yWarning>, code: &str, size: Option<&str>, ids: Vec<u64>, message: String) {
    // One warning per code, size and nodes: the same text at two sizes is two rows, a second
    // pass over the same node is not.
    let size = size.map(str::to_string);
    if !out
        .iter()
        .any(|w| w.code == code && w.size == size && w.ids == ids)
    {
        out.push(A11yWarning {
            code: code.to_string(),
            size,
            ids,
            message,
        });
    }
}

/// The least a text may be tall at a window `h` pixels high.
fn least_text_px(h: f32) -> f32 {
    (h * TEXT_SHARE).max(MIN_TEXT_PX)
}

fn lin(c: [f32; 4]) -> [f32; 3] {
    [c[0], c[1], c[2]]
}

/// A drawn fill: its scene id, draw order key, colour (linear) and placed rectangle.
struct Fill {
    id: u64,
    key: (i32, u64),
    colour: [f32; 4],
    rect: [f32; 4],
}

/// The screen nodes of `ui` placed at one window size: fills, and texts with their pixel height.
fn place(ui: &[UiDraw], w: f32, h: f32, k: f32) -> (Vec<Fill>, Vec<(Fill, f32)>) {
    let (mut fills, mut texts) = (Vec::new(), Vec::new());
    for u in ui {
        let (x, y, nw, nh) = layout_scaled(&u.node, w, h, k);
        let f = |colour: [f32; 4]| Fill {
            id: u.entity,
            key: (u.node.layer, u.entity),
            colour,
            rect: [x, y, nw, nh],
        };
        match &u.look {
            UiLook::Rect { color } => fills.push(f(*color)),
            UiLook::Text { size, color, .. } | UiLook::FontText { size, color, .. } => {
                texts.push((f(*color), size * k));
            }
            _ => {}
        }
    }
    (fills, texts)
}

fn contains(r: [f32; 4], x: f32, y: f32) -> bool {
    x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3]
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn check(agent: &mut Agent, input: CheckInput) -> Result<CheckOutput, Errors> {
    let sizes = parse_sizes(&if input.sizes.is_empty() {
        DEFAULT_SIZES.map(String::from).to_vec()
    } else {
        input.sizes.clone()
    })?;
    if input.run_ticks > MAX_RUN {
        return Err(Diagnostic::error(
            crate::codes::BAD_INPUT,
            format!("`run_ticks` {} is over {MAX_RUN}", input.run_ticks),
        )
        .fix("check a run in parts, each at most 1800 ticks (30 seconds)")
        .into());
    }
    if input.run_ticks > 0 && input.target.scene.is_none() {
        return Err(Diagnostic::error(
            crate::codes::BAD_INPUT,
            "a run for the flash check needs a `scene` target",
        )
        .fix("pass `scene` (with `input` for a recorded run) instead of `session`")
        .into());
    }
    let mut kept = None;
    with_world(agent, &input.target, |agent, sim, scene| {
        let mut warnings = Vec::new();
        let mut checked = Checked::default();
        screen_checks(&mut sim.world, &sizes, &mut warnings, &mut checked);
        #[cfg(feature = "ui3d")]
        panel_checks(&mut sim.world, &sizes, &mut warnings, &mut checked);
        let mut flashes = None;
        if input.run_ticks > 0 {
            let mut lums = Vec::with_capacity(input.run_ticks as usize);
            for _ in 0..input.run_ticks {
                sim.run(1);
                let (lum, _, _) = with_kept(
                    agent,
                    sim,
                    scene,
                    None,
                    (RUN_SIZE, 1),
                    &mut kept,
                    |gpu, off, frame| {
                        off.render(gpu, &frame, None)?;
                        off.read_pixels(gpu)
                    },
                )
                .map_err(|e| e.with_file(scene))?;
                lums.push(mean_luminance(&lum));
            }
            checked.frames = lums.len();
            let n = access::max_flashes_per_second(&lums, TICKS_PER_SECOND, 0.1);
            flashes = Some(n);
            if n > 3 {
                warn(
                    &mut warnings,
                    FLASH,
                    None,
                    Vec::new(),
                    format!("{n} flashes in one second of the run; more than 3 can trigger seizures"),
                );
            }
        }
        warnings.sort_by(|a, b| {
            a.code
                .cmp(&b.code)
                .then(a.ids.cmp(&b.ids))
                .then(a.size.cmp(&b.size))
        });
        let warning_count = warnings.len();
        warnings.truncate(MAX_WARNINGS);
        Ok(CheckOutput {
            tick: sim.tick(),
            sizes: sizes.iter().map(|s| s.0.clone()).collect(),
            checked,
            flashes_per_second: flashes,
            warning_count,
            warnings,
        })
    })
}

/// Mean relative luminance (0 to 1) of an RGBA8 sRGB picture.
fn mean_luminance(rgba: &[u8]) -> f32 {
    let mut sum = 0.0f64;
    let n = (rgba.len() / 4).max(1);
    // Table of the sRGB decode: one lookup per channel instead of a power per pixel.
    let table: Vec<f32> = (0..=255u32)
        .map(|b| {
            let s = b as f32 / 255.0;
            if s <= 0.040_45 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        })
        .collect();
    for px in rgba.as_chunks::<4>().0 {
        sum += f64::from(access::luminance([
            table[usize::from(px[0])],
            table[usize::from(px[1])],
            table[usize::from(px[2])],
        ]));
    }
    (sum / n as f64) as f32
}

/// Screen nodes (`UiNode` with text, fills and buttons): contrast over their fill, text size,
/// button size and fills told apart by colour alone.
fn screen_checks(
    world: &mut bevy_ecs::world::World,
    sizes: &[(String, f32, f32)],
    out: &mut Vec<A11yWarning>,
    checked: &mut Checked,
) {
    let frame = engine_render::extract(world);
    let cutoff = world.get_resource::<ScreenUiCutoff>().copied();
    let mut buttons: Vec<(u64, UiNode)> = Vec::new();
    if let Some(mut q) = world.try_query_filtered::<(&SceneId, &UiNode, &UiButton), (
        bevy_ecs::query::Without<UiOnCanvas>,
        bevy_ecs::query::Without<Off>,
    )>() {
        buttons.extend(
            q.iter(world)
                .filter(|(_, n, _)| ScreenUiCutoff::shows(cutoff.as_ref(), n.layer))
                .map(|(id, n, _)| (id.0, *n)),
        );
    }
    buttons.sort_by_key(|b| b.0);
    checked.buttons = buttons.len();
    for (name, w, h) in sizes {
        let k = screen_factor(frame.ui_scale.as_ref(), frame.ui_player.as_ref(), *w, *h);
        let (mut fills, texts) = place(&frame.ui, *w, *h, k);
        fills.sort_by_key(|f| f.key);
        checked.texts = checked.texts.max(texts.len());
        checked.fills = checked.fills.max(fills.len());
        for (t, px) in &texts {
            let least = least_text_px(*h);
            if *px < least {
                warn(
                    out,
                    TEXT_SMALL,
                    Some(name),
                    vec![t.id],
                    format!(
                        "text {} is {px:.1} px tall at {name}; at least {least:.0} px",
                        t.id
                    ),
                );
            }
            // What the text sits on: the topmost fill drawn before it and under its middle.
            let mid = (t.rect[0] + t.rect[2] / 2.0, t.rect[1] + t.rect[3] / 2.0);
            let behind = fills
                .iter()
                .rfind(|f| f.key < t.key && f.colour[3] >= 0.5 && contains(f.rect, mid.0, mid.1));
            if let Some(f) = behind {
                let ratio = access::contrast_ratio(
                    access::luminance(lin(t.colour)),
                    access::luminance(lin(f.colour)),
                );
                let needed = access::text_contrast_needed(*px);
                if ratio < needed {
                    warn(
                        out,
                        LOW_CONTRAST,
                        None,
                        vec![t.id],
                        format!(
                            "text {} is {ratio:.1} to 1 on node {}; needs {needed}",
                            t.id, f.id
                        ),
                    );
                }
            }
        }
        for (id, node) in &buttons {
            let (_, _, bw, bh) = layout_scaled(node, *w, *h, k);
            if bw.min(bh) < TARGET_PX {
                warn(
                    out,
                    TARGET_SMALL,
                    Some(name),
                    vec![*id],
                    format!(
                        "button {id} is {bw:.0} x {bh:.0} px at {name}; at least {TARGET_PX} on each side"
                    ),
                );
            }
        }
        // Fills of one size, side by side, with no text on them: lamps, bars, swatches.
        let bare: Vec<&Fill> = fills
            .iter()
            .filter(|f| f.colour[3] >= 0.5)
            .filter(|f| {
                !texts
                    .iter()
                    .any(|(t, _)| contains(f.rect, t.rect[0] + t.rect[2] / 2.0, t.rect[1] + t.rect[3] / 2.0))
            })
            .take(MAX_FILLS)
            .collect();
        for (i, a) in bare.iter().enumerate() {
            for b in &bare[i + 1..] {
                let same = (a.rect[2] - b.rect[2]).abs() < 1.0 && (a.rect[3] - b.rect[3]).abs() < 1.0;
                if !same || overlap(a.rect, b.rect) {
                    continue;
                }
                let filter = [
                    ColorFilter::Protanopia,
                    ColorFilter::Deuteranopia,
                    ColorFilter::Tritanopia,
                ]
                .into_iter()
                .find(|f| access::told_apart_by_colour_only(lin(a.colour), lin(b.colour), *f));
                if let Some(f) = filter {
                    warn(
                        out,
                        COLOUR_ONLY,
                        None,
                        vec![a.id, b.id],
                        format!(
                            "nodes {} and {} differ only in hue; with {} they look the same",
                            a.id,
                            b.id,
                            f.name()
                        ),
                    );
                }
            }
        }
    }
}

/// Widget panels on the screen: text on each fill of the panel, text and control sizes as
/// drawn in the node, and what a pad reaches.
#[cfg(feature = "ui3d")]
fn panel_checks(
    world: &mut bevy_ecs::world::World,
    sizes: &[(String, f32, f32)],
    out: &mut Vec<A11yWarning>,
    checked: &mut Checked,
) {
    use engine_ui3d::focus_walk::{self, PadIssue};
    use engine_ui3d::{UiContent, UiPanel, UiRuntime, UiWidget};
    let frame_scale = (
        world.get_resource::<engine_core::ui::ScreenUiScale>().copied(),
        world.get_resource::<engine_core::ui::UiPlayerScale>().copied(),
    );
    let cutoff = world.get_resource::<ScreenUiCutoff>().copied();
    let mut found: Vec<(u64, UiNode, UiPanel, UiContent)> = Vec::new();
    // Pages switched off count too: a menu is checked before it is ever shown.
    if let Some(mut q) = world.try_query_filtered::<(&SceneId, &UiNode, &UiPanel, &UiContent), bevy_ecs::query::Without<UiOnCanvas>>() {
        found.extend(
            q.iter(world)
                .filter(|(_, n, ..)| ScreenUiCutoff::shows(cutoff.as_ref(), n.layer))
                .map(|(id, n, p, c)| (id.0, *n, p.clone(), c.clone())),
        );
    }
    found.sort_by_key(|f| f.0);
    checked.panels = found.len();
    let issues: Vec<PadIssue> = focus_walk::pad_issues(world);
    for i in &issues {
        let code = if i.code == focus_walk::ORDER {
            PAD_ORDER
        } else {
            PAD_UNREACHABLE
        };
        warn(out, code, None, vec![i.panel], i.message.clone());
    }
    let Some(rt) = world.get_resource::<UiRuntime>() else {
        return;
    };
    rt.sync_labels(world);
    for (id, node, panel, content) in &found {
        let drawn = rt.drawn(panel);
        let text = access::luminance([drawn.text_color.r, drawn.text_color.g, drawn.text_color.b]);
        // The fills text sits on: at rest, under a pointer or focus, and pressed.
        let needed = access::text_contrast_needed(0.0);
        let weak: Vec<String> = [
            ("background", &drawn.background),
            ("widget", &drawn.widget),
            ("hover", &drawn.hover),
            ("pressed", &drawn.accent),
        ]
        .iter()
        .filter_map(|(what, fill)| {
            let ratio = access::contrast_ratio(text, access::luminance([fill.r, fill.g, fill.b]));
            (ratio < needed).then(|| format!("{ratio:.1} to 1 on {what}"))
        })
        .collect();
        if !weak.is_empty() {
            warn(
                out,
                LOW_CONTRAST,
                None,
                vec![*id],
                format!("panel {id}: text is {}; needs {needed}", weak.join(", ")),
            );
        }
        let controls = engine_ui3d::focus_walk::controls(panel, content, rt, *id);
        checked.controls += controls.len();
        let lay = rt.layout(*id, panel, content);
        for (name, w, h) in sizes {
            let k = screen_factor(frame_scale.0.as_ref(), frame_scale.1.as_ref(), *w, *h);
            let (_, _, nw, nh) = layout_scaled(node, *w, *h, k);
            let (s, _, _) = engine_core::ui_screen::fit(panel.size, nw, nh);
            let least = least_text_px(*h);
            let px = drawn.text_size * s;
            if px > 0.0 && px < least {
                warn(
                    out,
                    TEXT_SMALL,
                    Some(name),
                    vec![*id],
                    format!("panel {id}: text is {px:.1} px tall at {name}; at least {least:.0} px"),
                );
            }
            for &i in &controls {
                let r = lay.rects[i];
                let (cw, ch) = (r.w * s, r.h * s);
                if cw.min(ch) < TARGET_PX {
                    let item = &content.items[i];
                    let label = if item.id.is_empty() {
                        format!("#{i}")
                    } else {
                        item.id.clone()
                    };
                    // A text-less kind of widget is still a target; name it by its kind.
                    let kind = if matches!(item.widget, UiWidget::Slider { .. }) {
                        "slider"
                    } else {
                        "control"
                    };
                    warn(
                        out,
                        TARGET_SMALL,
                        Some(name),
                        vec![*id],
                        format!(
                            "panel {id}: {kind} `{label}` is {cw:.0} x {ch:.0} px at {name}; at least {TARGET_PX}"
                        ),
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the debug view

#[derive(Deserialize, JsonSchema)]
pub struct ViewInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// `protanopia`, `deuteranopia`, `tritanopia` or `greyscale`.
    pub filter: String,
    /// Camera entity id (default: the lowest-id camera).
    pub camera: Option<u64>,
    /// Image size `WIDTHxHEIGHT` (default 640x360).
    pub size: Option<String>,
    /// Output PNG path (default `.sproutyard/screenshots/<name>-<filter>-t<tick>.png`).
    pub out: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ViewOutput {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub filter: String,
    pub tick: u64,
    pub sha256: String,
    /// State hash of the world that was drawn (a filter never changes it).
    pub state_hash: String,
}

fn view(agent: &mut Agent, input: ViewInput) -> Result<ViewOutput, Errors> {
    let filter = ColorFilter::from_name(&input.filter)
        .filter(|f| *f != ColorFilter::Off)
        .ok_or_else(|| {
            Errors::from(
                Diagnostic::error(
                    crate::codes::BAD_INPUT,
                    format!("unknown filter `{}`", input.filter),
                )
                .fix("use protanopia, deuteranopia, tritanopia or greyscale"),
            )
        })?;
    let size = input.size.clone().unwrap_or_else(|| "640x360".into());
    parse_size(&size)?;
    let label = crate::observe::shot_label(&input.target);
    // Drawn as an ordinary screenshot, then every pixel through the simulation matrix: the
    // screen UI is in the picture too, which a pass inside the renderer would not reach.
    let shot: ScreenshotOutput = crate::observe::screenshot(
        agent,
        ScreenshotInput {
            target: input.target,
            camera: input.camera,
            size: Some(size),
            msaa: None,
            out: input
                .out
                .or_else(|| Some(format!(".sproutyard/screenshots/{label}-{}.png", filter.name()))),
            ui_scale: None,
            view: Default::default(),
            debug: Vec::new(),
            labels: false,
            labels_cursor: 0,
            labels_limit: None,
            views: Vec::new(),
            columns: None,
        },
    )?;
    let path = agent.resolve(&shot.path)?;
    let bytes = std::fs::read(&path).map_err(|e| {
        Errors::from(Diagnostic::error(
            crate::codes::NOT_FOUND,
            format!("cannot read {}: {e}", shot.path),
        ))
    })?;
    let mut image = engine_render::assets::decode_png(&bytes).map_err(|e| {
        Errors::from(Diagnostic::error(
            crate::codes::BAD_INPUT,
            format!("bad PNG {}: {e}", shot.path),
        ))
    })?;
    access::apply_filter(&mut image.rgba, &filter.matrix(true));
    let png = engine_render::assets::encode_png(image.width, image.height, &image.rgba);
    crate::write_atomic(&path, &shot.path, &png)?;
    Ok(ViewOutput {
        path: shot.path,
        width: image.width,
        height: image.height,
        filter: filter.name().to_string(),
        tick: shot.tick,
        sha256: crate::sha256_hex(&png),
        state_hash: shot.state_hash,
    })
}

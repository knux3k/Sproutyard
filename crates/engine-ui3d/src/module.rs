//! The module: scene types, the tick systems (placement in `Stage::Logic`; pointers, clicks
//! and focus in `Stage::Input`) and the draw hook that turns panels into world-space quads.

use crate::canvas;
use crate::components::*;
use crate::font::FontData;
use crate::layout;
use crate::runtime::*;
use bevy_ecs::prelude::*;
use engine_core::actions::ActionState;
use engine_core::active::Off;
use engine_core::builtin::{DEFAULT_DT, FixedStep, Position};
use engine_core::module::{Module, SceneDir};
use engine_core::scene::SceneId;
use engine_core::spatial::{Camera, QuadContext, QuadDrawHooks, QuadVertex, Transform, WorldQuads};
use engine_core::ui::{
    ScreenUiScale, UiButton, UiClip, UiNode, UiOnCanvas, UiPlayerScale, UiRect, UiRotate, UiText,
};
use engine_core::{Diagnostic, Errors, Registry, Result};
use glam::{Mat3, Quat, Vec3};
use std::collections::{BTreeMap, BTreeSet};

pub mod codes {
    pub const FONT: &str = "ui3d.font";
    /// `ui3d_point` named a scene id that is not a screen panel (decision 0525).
    pub const NO_SCREEN_PANEL: &str = "ui3d.no_screen_panel";
}

/// Offset in meters between coplanar layers of a panel, toward the viewer.
const LAYER_STEP: f32 = 0.0004;
/// A touch hovers up to this far in front of a panel and pushes through to press.
const TOUCH_HOVER: f32 = 0.08;
const TOUCH_BEHIND: f32 = 0.05;
const TOUCH_PRESS: f32 = 0.01;

pub struct Ui3dModule;

/// The pointer, click, focus and text systems of `Stage::Input`. A system that reads this
/// tick's `UiEvents` runs `.after(UiInputSet)` (the development console does, decision 0638).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UiInputSet;

impl Module for Ui3dModule {
    fn name(&self) -> &'static str {
        "ui3d"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<UiPanel>();
        r.register_component::<UiContent>();
        r.register_component::<UiAnchor>();
        r.register_component::<UiRay>();
        r.register_component::<UiCanvas>();
        r.register_resource::<UiFontConfig>();
        r.register_resource::<UiNavigation>();
        r.register_resource::<UiFocus>();
        r.register_component::<UiFocusTrap>();
        r.register_component::<UiFocusLinks>();
        r.register_component::<UiTooltips>();
        r.register_component::<UiFaceAxis>();
        r.register_resource::<UiScrollStick>();
        r.register_component::<UiBind>();
        r.register_resource::<UiTextEdit>();
        r.register_resource::<UiTheme>();
        r.set_check("UiBind", crate::bind::check);
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // Placement follows the game, so it stops with it while paused (decision 0535).
        schedule.add_systems(ui_place.in_set(engine_core::sets::LogicSet::Ui));
        // ...except panels on `WhilePaused` entities, which keep following (decision 0357).
        schedule.add_systems(ui_place.in_set(engine_core::sets::LiveEffectsSet::Ui));
        // Pointers and focus run right after this tick's input is applied: a button's action
        // is then pressed before scripts run, and a pause menu still takes input while
        // `Stage::Logic` is stopped (decision 0535). Chained so the order of the two
        // `ActionState` writers is fixed.
        schedule.add_systems(
            (ui_rays, canvas_taps, ui_step, crate::bind::ui_bind)
                .chain()
                .in_set(UiInputSet)
                .in_set(engine_core::sets::InputSet::Ui)
                .after(engine_input::InputApplied)
                // A setting-bound widget may ask on the tick the last answer arrives.
                .after(engine_settings::AnswerCleared),
        );
    }

    /// The font file `UiFontConfig` (or `UiTheme`, decision 0533) names is read when the world
    /// is built (decision 0351).
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["UiFontConfig", "UiTheme"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        let mut errors = Vec::new();
        let mut config = world.get_resource::<UiFontConfig>().cloned().unwrap_or_default();
        // The theme's font wins over `UiFontConfig` (decision 0533).
        let theme = world.get_resource::<UiTheme>().cloned();
        let themed_font = theme.as_ref().is_some_and(|t| !t.font.is_empty());
        if let Some(t) = theme.as_ref().filter(|_| themed_font) {
            config.font = t.font.clone();
        }
        let font = if config.font.is_empty() {
            FontData::builtin()
        } else {
            let dir = world
                .get_resource::<SceneDir>()
                .map(|d| d.0.clone())
                .unwrap_or_default();
            let loaded = font_bytes(&dir, &config.font).and_then(|bytes| FontData::from_ttf(&bytes));
            match loaded {
                Ok(f) => f,
                Err(msg) => {
                    errors.push(
                        Diagnostic::error(codes::FONT, msg)
                            .component(if themed_font { "UiTheme" } else { "UiFontConfig" })
                            .field("font")
                            .fix("give a TrueType or OpenType file relative to the scene, or \"\" for the built-in font"),
                    );
                    FontData::builtin()
                }
            }
        };
        let mut rt = UiRuntime::new(font);
        rt.set_theme(theme.as_ref());
        world.insert_resource(rt);
        if world.get_resource::<UiPointers>().is_none() {
            world.insert_resource(UiPointers::default());
        }
        world.insert_resource(UiEvents::default());
        QuadDrawHooks::add(world, quad_hook);
        engine_core::ui_screen::ScreenDrawHooks::add(world, crate::screen::screen_hook);
        world.insert_resource(engine_core::ui_screen::ScreenItemAt(crate::screen::item_hook));
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    /// The panel font file is read again when it changed (decision 0540); a file that fails
    /// keeps the old font.
    fn reload_assets(&self, world: &mut World, changed: &engine_core::reload::AssetChanges) -> Result<()> {
        let Some(font) = world.get_resource::<UiFontConfig>().map(|c| c.font.clone()) else {
            return Ok(());
        };
        if font.is_empty() || !changed.touches(&font) {
            return Ok(());
        }
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        let loaded = font_bytes(&dir, &font).and_then(|bytes| FontData::from_ttf(&bytes));
        match loaded {
            Ok(f) => {
                if let Some(mut rt) = world.get_resource_mut::<UiRuntime>() {
                    rt.set_font(f);
                }
                Ok(())
            }
            Err(msg) => Err(Diagnostic::error(codes::FONT, msg)
                .component("UiFontConfig")
                .field("font")
                .fix("fix the font file; the old font stays in use")
                .into()),
        }
    }
}

/// The bytes of panel font `name`: `builtin:sans` and `builtin:mono` are the embedded fonts
/// of screen text (decision 0513 lets panels use them, for lower case and accents); anything
/// else is a file relative to the scene.
fn font_bytes(
    dir: &std::path::Path,
    name: &str,
) -> std::result::Result<std::borrow::Cow<'static, [u8]>, String> {
    if let Some(bytes) = engine_assets::text::builtin_font(name) {
        return Ok(std::borrow::Cow::Borrowed(bytes));
    }
    engine_host::files::read(&dir.join(name))
        .map(std::borrow::Cow::Owned)
        .map_err(|e| format!("cannot read {name}: {e}"))
}

/// A panel's world pose: centre and rotation (its +Z faces the front).
fn pose(t: Option<&Transform>, p: Option<&Position>) -> (Vec3, Quat) {
    let t = t.copied().unwrap_or_default();
    let pos = p.map_or(
        Vec3::new(t.translation.x, t.translation.y, t.translation.z),
        |p| Vec3::new(p.x, p.y, p.z),
    );
    (
        pos,
        Quat::from_xyzw(t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w).normalize(),
    )
}

fn to_quat(q: Quat) -> engine_core::spatial::Quat {
    engine_core::spatial::Quat {
        x: q.x,
        y: q.y,
        z: q.z,
        w: q.w,
    }
}

/// Rotation whose +Z points along `toward`, keeping `up` up as far as possible (turning about
/// `up` only when `yaw_only`). Only additions, multiplications and square roots, so results
/// match on every platform; with `up` = +Y the numbers are those of a world-up panel.
fn facing(toward: Vec3, up: Vec3, yaw_only: bool) -> Option<Quat> {
    let mut z = toward;
    if yaw_only {
        z -= up * z.dot(up);
    }
    if z.length_squared() < 1e-10 {
        return None;
    }
    let z = z.normalize();
    let mut x = up.cross(z);
    if x.length_squared() < 1e-10 {
        // Looking along `up`: any side direction will do.
        let side = if up.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
        x = side - up * side.dot(up);
    }
    let x = x.normalize();
    let y = z.cross(x);
    Some(Quat::from_mat3(&Mat3::from_cols(x, y, z)))
}

/// The up axis of panel `e` (decision 0538): `UiFaceAxis`, in the axes of the entity it names,
/// else the world's +Y.
fn up_of(world: &mut World, e: Entity) -> Vec3 {
    let Some(a) = world.get::<UiFaceAxis>(e).copied() else {
        return Vec3::Y;
    };
    let axis = Vec3::new(a.axis.x, a.axis.y, a.axis.z);
    let axis = if axis.length_squared() < 1e-10 {
        Vec3::Y
    } else {
        axis.normalize()
    };
    if a.from == 0 {
        return axis;
    }
    let mut q = world.query::<(&SceneId, Option<&Transform>, Option<&Position>)>();
    let from = q
        .iter(world)
        .find(|(id, ..)| id.0 == a.from)
        .map(|(_, t, p)| pose(t, p).1);
    from.map_or(axis, |rot| rot * axis)
}

fn viewer(world: &mut World) -> Option<Vec3> {
    let mut q = world.query::<(&SceneId, &Camera, Option<&Transform>, Option<&Position>)>();
    q.iter(world)
        .min_by_key(|(id, ..)| id.0)
        .map(|(_, _, t, p)| pose(t, p).0)
}

fn set_translation(world: &mut World, e: Entity, v: Vec3) {
    if let Some(mut p) = world.get_mut::<Position>(e) {
        p.x = v.x;
        p.y = v.y;
        p.z = v.z;
    } else if let Some(mut t) = world.get_mut::<Transform>(e) {
        t.translation = engine_core::spatial::Vec3::new(v.x, v.y, v.z);
    } else {
        world.entity_mut(e).insert(Transform {
            translation: engine_core::spatial::Vec3::new(v.x, v.y, v.z),
            ..Default::default()
        });
    }
}

fn anchors_and_facing(world: &mut World, dt: f32) {
    // In a paused tick only `WhilePaused` panels follow and turn (decision 0357).
    let live = engine_core::time::LiveOnly::of(world);
    let mut anchored: Vec<(Entity, UiAnchor)> = Vec::new();
    let mut q = world.query_filtered::<(Entity, &UiAnchor, &UiPanel), (Without<Off>, Without<UiNode>)>();
    anchored.extend(q.iter(world).map(|(e, a, _)| (e, a.clone())));
    if live.0 {
        anchored.retain(|(e, _)| !live.skips(world, *e));
    }
    if !anchored.is_empty() {
        let needed: BTreeSet<u64> = anchored.iter().map(|(_, a)| a.target.0).collect();
        let mut targets: BTreeMap<u64, (Vec3, Quat)> = BTreeMap::new();
        let mut q = world.query::<(&SceneId, Option<&Transform>, Option<&Position>)>();
        for (id, t, p) in q.iter(world) {
            if needed.contains(&id.0) {
                targets.insert(id.0, pose(t, p));
            }
        }
        for (e, a) in anchored {
            let Some((tp, tr)) = targets.get(&a.target.0).copied() else {
                continue;
            };
            let off = Vec3::new(a.offset.x, a.offset.y, a.offset.z);
            let want = tp + if a.relative { tr * off } else { off };
            let (now, _) = pose(world.get::<Transform>(e), world.get::<Position>(e));
            let k = if a.smoothing > 0.0 {
                dt / (a.smoothing + dt)
            } else {
                1.0
            };
            set_translation(world, e, now + (want - now) * k);
        }
    }
    let mut turning: Vec<(Entity, UiFace)> = Vec::new();
    // Screen panels (a `UiNode`) are placed by their node, never turned (decision 0524).
    let mut q = world.query_filtered::<(Entity, &UiPanel), (Without<Off>, Without<UiNode>)>();
    turning.extend(
        q.iter(world)
            .filter(|(_, p)| p.face != UiFace::Fixed)
            .map(|(e, p)| (e, p.face)),
    );
    if live.0 {
        turning.retain(|(e, _)| !live.skips(world, *e));
    }
    if turning.is_empty() {
        return;
    }
    let Some(eye) = viewer(world) else { return };
    for (e, face) in turning {
        let (pos, _) = pose(world.get::<Transform>(e), world.get::<Position>(e));
        let up = up_of(world, e);
        if let Some(rot) = facing(eye - pos, up, face == UiFace::Yaw) {
            if let Some(mut t) = world.get_mut::<Transform>(e) {
                t.rotation = to_quat(rot);
            } else {
                world.entity_mut(e).insert(Transform {
                    rotation: to_quat(rot),
                    ..Default::default()
                });
            }
        }
    }
}

pub(crate) struct PanelInfo {
    pub(crate) entity: Entity,
    pub(crate) id: u64,
    centre: Vec3,
    rot: Quat,
    pub(crate) panel: UiPanel,
}

struct Hit {
    /// Distance used to pick the nearest panel.
    dist: f32,
    /// Panel coordinates with the origin at the top-left corner, y down.
    x: f32,
    y: f32,
    inside: bool,
}

fn hit(info: &PanelInfo, p: &UiPointer) -> Option<Hit> {
    plane_hit(info.centre, info.rot, info.panel.size.x, info.panel.size.y, p)
}

/// Where pointer `p` meets a `w` x `h` rectangle centred at `centre` facing `rot * +Z`.
fn plane_hit(centre: Vec3, rot: Quat, w: f32, h: f32, p: &UiPointer) -> Option<Hit> {
    let n = rot * Vec3::Z;
    let o = Vec3::from(p.origin);
    let (point, dist) = match p.kind {
        PointerKind::Ray => {
            let d = Vec3::from(p.direction);
            let denom = d.dot(n);
            if denom >= -1e-6 {
                return None;
            }
            let t = (centre - o).dot(n) / denom;
            if t < 0.0 {
                return None;
            }
            (o + d * t, t * d.length())
        }
        PointerKind::Touch => {
            let d = (o - centre).dot(n);
            if !(-TOUCH_BEHIND..=TOUCH_HOVER).contains(&d) {
                return None;
            }
            (o - n * d, d.abs())
        }
    };
    let local = rot.inverse() * (point - centre);
    let (x, y) = (local.x + w / 2.0, h / 2.0 - local.y);
    Some(Hit {
        dist,
        x,
        y,
        inside: x >= 0.0 && x <= w && y >= 0.0 && y <= h,
    })
}

fn pressed(p: &UiPointer, h: Option<&Hit>, info: Option<&PanelInfo>) -> bool {
    pressed_at(p, h, info.map(|i| (i.centre, i.rot)))
}

fn pressed_at(p: &UiPointer, h: Option<&Hit>, plane: Option<(Vec3, Quat)>) -> bool {
    match p.kind {
        PointerKind::Ray => p.pressed,
        PointerKind::Touch => plane.is_some_and(|(centre, rot)| {
            let n = rot * Vec3::Z;
            (Vec3::from(p.origin) - centre).dot(n) <= TOUCH_PRESS && h.is_some()
        }),
    }
}

struct CanvasInfo {
    id: u64,
    centre: Vec3,
    rot: Quat,
    canvas: UiCanvas,
}

fn canvases(world: &World) -> Vec<CanvasInfo> {
    // Off canvases and panels are not drawn and take no clicks (decision 0342).
    let Some(mut q) = world
        .try_query_filtered::<(&SceneId, &UiCanvas, Option<&Transform>, Option<&Position>), Without<Off>>()
    else {
        return Vec::new();
    };
    let mut out: Vec<CanvasInfo> = q
        .iter(world)
        .map(|(id, c, t, p)| {
            let (centre, rot) = pose(t, p);
            CanvasInfo {
                id: id.0,
                centre,
                rot,
                canvas: *c,
            }
        })
        .collect();
    out.sort_by_key(|c| c.id);
    out
}

/// The nodes on canvas `id`, in draw order. Widget panels on it are drawings
/// ([`crate::screen::canvas_drawings`]), not nodes.
fn canvas_nodes(world: &World, id: u64) -> Vec<canvas::CanvasNode> {
    let Some(mut q) = world.try_query_filtered::<(
        &SceneId,
        &UiOnCanvas,
        &UiNode,
        Option<&UiRect>,
        Option<&UiText>,
        Option<&UiClip>,
        Option<&UiRotate>,
        Option<&UiButton>,
    ), (Without<Off>, Without<UiPanel>)>() else {
        return Vec::new();
    };
    // Presentation only: `{bind:}`, `{setting:}` and `{save:}` labels differ per player and
    // never reach a system.
    let labels = engine_core::tokens::TextLabels::of(world);
    let mut out: Vec<canvas::CanvasNode> = q
        .iter(world)
        .filter(|(_, on, ..)| on.canvas == id)
        .map(|(sid, _, node, r, t, clip, rotate, b)| canvas::CanvasNode {
            id: sid.0,
            node: *node,
            look: match (r, t) {
                (Some(r), _) => canvas::CanvasLook::Rect(r.color),
                (None, Some(t)) => canvas::CanvasLook::Text {
                    text: labels.resolve(&t.text).into_owned(),
                    size: t.size,
                    color: t.color,
                },
                (None, None) => canvas::CanvasLook::None,
            },
            clip: clip.copied(),
            rotate: rotate.copied(),
            action: b.map(|b| b.action.clone()).unwrap_or_default(),
        })
        .collect();
    canvas::sort(&mut out);
    out
}

/// Canvas pixels per layout pixel (decision 0534): the screen's factor for a screen of the
/// canvas's pixel size, so `ScreenUiScale` and the player's `UiPlayerScale` apply on a canvas
/// as on the screen. Exactly 1 with neither resource.
fn canvas_scale(world: &World, canvas: &UiCanvas) -> f32 {
    let (pw, ph) = canvas::pixels(canvas);
    engine_core::ui::screen_factor(
        world.get_resource::<ScreenUiScale>(),
        world.get_resource::<UiPlayerScale>(),
        pw,
        ph,
    )
}

/// A widget panel on a world canvas (decision 0534).
struct CanvasPanel {
    info: PanelInfo,
    canvas: u64,
}

/// Canvas point of world hit `h` on canvas `c`, in canvas pixels.
fn canvas_point(c: &CanvasInfo, h: &Hit) -> (f32, f32) {
    let (pw, ph) = canvas::pixels(&c.canvas);
    (
        h.x / c.canvas.size.x.max(1e-6) * pw,
        h.y / c.canvas.size.y.max(1e-6) * ph,
    )
}

/// Panel hit for canvas panel `cp` drawn as `d`, from fractions (`u`, `v`) of its node, as the
/// screen pointer's: the same panel point for the same place on the node.
fn canvas_panel_hit(
    cp: &CanvasPanel,
    d: &engine_core::ui_screen::ScreenQuads,
    u: f32,
    v: f32,
    dist: f32,
    on: bool,
) -> Hit {
    let (x, y) = crate::screen::panel_point(cp.info.panel.size, d.node.size, u, v);
    Hit {
        dist,
        x,
        y,
        inside: on && (0.0..=cp.info.panel.size.x).contains(&x) && (0.0..=cp.info.panel.size.y).contains(&y),
    }
}

/// Item under (x, y), if any (an open dropdown's rows first, then the last drawn item; spacers,
/// containers and hidden items do not count).
fn item_at(
    rt: &UiRuntime,
    info: &PanelInfo,
    content: &UiContent,
    lay: &layout::Layout,
    x: f32,
    y: f32,
) -> Option<usize> {
    layout::item_at(&rt.drawn(&info.panel), content, lay, x, y)
}

/// True when no entity has a panel or a canvas, no world pointer is set and no screen pointer
/// action exists: the tick has nothing to do. Reads archetypes only, so it allocates nothing.
fn idle(world: &World) -> bool {
    use engine_core::present::any;
    !any::<UiPanel>(world)
        && !any::<UiCanvas>(world)
        && world.get_resource::<UiPointers>().is_none_or(|p| p.0.is_empty())
        && crate::screen::screen_pointer(world.get_resource::<ActionState>()).is_none()
}

/// The screen pointer's panel point moved onto the item its press named (decision 0888). On
/// the press tick, when the point is not on that item (another language or UI scale moved
/// it), the shift to the nearest point of the item is kept and applied until the release
/// tick, so a drag and its release stay on the item too. Without a named item (recordings
/// made before) the point is as recorded.
fn recorded_item(
    world: &World,
    rt: &mut UiRuntime,
    info: &PanelInfo,
    sp: crate::screen::ScreenPointer,
    was_down: bool,
    (x, y): (f32, f32),
) -> (f32, f32) {
    if sp.down && !was_down {
        rt.screen_shift = None;
        if let (Some(k), Some(content)) = (sp.item, world.get::<UiContent>(info.entity)) {
            let lay = rt.layout(info.id, &info.panel, content);
            let drawn = rt.drawn(&info.panel);
            let under = layout::item_at(&drawn, content, &lay, x, y);
            if under != Some(k)
                && lay.shown.get(k).copied().unwrap_or(false)
                && let Some(r) = lay.rects.get(k)
            {
                // Just inside the item, so its own edge test takes it.
                let inset = (r.w.min(r.h) * 0.01).min(0.001);
                let nx = x.clamp(r.x + inset, r.x + r.w - inset);
                let ny = y.clamp(r.y + inset, r.y + r.h - inset);
                rt.screen_shift = Some((nx - x, ny - y));
            }
        }
    }
    let shifted = match rt.screen_shift {
        Some((dx, dy)) if sp.down || was_down => (x + dx, y + dy),
        _ => (x, y),
    };
    if !sp.down {
        rt.screen_shift = None;
    }
    shifted
}

/// One pointer's step for [`interact`]: its id, whether it is pressed now and was on the
/// last tick, and its scroll this tick.
#[derive(Clone, Copy)]
struct Step {
    id: u32,
    down: bool,
    was_down: bool,
    scroll: f32,
}

/// What a tick's pointers produce.
#[derive(Default)]
pub(crate) struct TickOut {
    pub(crate) states: BTreeMap<u64, layout::PanelState>,
    pub(crate) events: Vec<UiEvent>,
    pub(crate) clicks: Vec<String>,
    /// Tooltips and drag ghosts to draw, by panel.
    pub(crate) overlays: BTreeMap<u64, layout::Overlay>,
    /// Pointers that rest on an item this tick.
    pub(crate) rested: Vec<u32>,
    /// A press on a text field this tick: panel, item and the caret it puts (decision 0513).
    pub(crate) field_press: Option<(u64, usize, u32)>,
    /// A press on anything else this tick: it ends editing.
    pub(crate) press_off: bool,
}

/// Anchors and facing, in `Stage::Logic` after scripts moved what panels follow.
fn ui_place(world: &mut World) {
    if world.get_resource::<UiRuntime>().is_none() || idle(world) {
        return;
    }
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |f| f.dt);
    anchors_and_facing(world, dt);
}

/// `UiRay` entities into `UiPointers` (decision 0729): each ray replaces the pointer with its
/// id; ids a ray wrote last tick and no ray writes now are taken out. Scenes without rays
/// return before any query (no allocation).
fn ui_rays(world: &mut World) {
    let had = world
        .get_resource::<UiRuntime>()
        .is_some_and(|rt| !rt.rays.is_empty());
    let present = world
        .components()
        .component_id::<UiRay>()
        .is_some_and(|id| world.archetypes().iter().any(|a| !a.is_empty() && a.contains(id)));
    if !had && !present {
        return;
    }
    let mut rays: Vec<UiPointer> = Vec::new();
    if present {
        let mut q = world.query_filtered::<(&UiRay, Option<&Transform>, Option<&Position>), Without<Off>>();
        let actions = world.get_resource::<ActionState>();
        let value = |name: &str| match actions {
            Some(a) if !name.is_empty() => a.value(name),
            _ => 0.0,
        };
        for (ray, t, p) in q.iter(world) {
            let (origin, rot) = pose(t, p);
            rays.push(UiPointer {
                id: ray.pointer,
                kind: PointerKind::Ray,
                origin: origin.to_array(),
                direction: (rot * Vec3::NEG_Z).to_array(),
                pressed: value(&ray.press) > engine_core::actions::PRESSED,
                scroll: value(&ray.scroll),
            });
        }
    }
    let ids: Vec<u32> = rays.iter().map(|r| r.id).collect();
    let stale = world
        .get_resource_mut::<UiRuntime>()
        .map(|mut rt| std::mem::replace(&mut rt.rays, ids))
        .unwrap_or_default();
    let mut pointers = world.get_resource_or_insert_with(UiPointers::default);
    pointers
        .0
        .retain(|p| !stale.contains(&p.id) && !rays.iter().any(|r| r.id == p.id));
    pointers.0.extend(rays);
}

/// Pointers, clicks and focus, in `Stage::Input` after `InputApplied` (decision 0535). Panels
/// are hit where the last tick left them, which is where they were drawn.
fn ui_step(world: &mut World) {
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |f| f.dt);
    if world.get_resource::<UiRuntime>().is_none() {
        return;
    }
    // Most scenes have no panels now that the module is in the default build (decision 0524).
    // Checked before any query: building a query's state allocates, and script scenes have a
    // per-tick allocation budget.
    if idle(world) {
        if let Some(mut rt) = world.get_resource_mut::<UiRuntime>()
            && (rt.cached_panels() > 0 || !rt.states.is_empty() || !rt.grabs.is_empty())
        {
            rt.retain(&BTreeSet::new());
            rt.states.clear();
        }
        if let Some(mut e) = world.get_resource_mut::<UiEvents>()
            && !e.0.is_empty()
        {
            e.0.clear();
        }
        return;
    }
    if let Some(rt) = world.get_resource::<UiRuntime>() {
        rt.sync_labels(world);
    }

    let mut infos: Vec<PanelInfo> = Vec::new();
    {
        // Panels with a `UiNode` are on the screen (decision 0524), not in the world.
        let mut q = world.query_filtered::<(Entity, &SceneId, &UiPanel, Option<&Transform>, Option<&Position>), (
            Without<Off>,
            Without<UiNode>,
        )>();
        for (e, id, panel, t, p) in q.iter(world) {
            let (centre, rot) = pose(t, p);
            infos.push(PanelInfo {
                entity: e,
                id: id.0,
                centre,
                rot,
                panel: panel.clone(),
            });
        }
    }
    infos.sort_by_key(|i| i.id);
    let mut screen: Vec<(PanelInfo, UiNode)> = Vec::new();
    {
        let mut q = world
            .query_filtered::<(Entity, &SceneId, &UiPanel, &UiNode), (Without<Off>, Without<UiOnCanvas>)>();
        for (e, id, panel, node) in q.iter(world) {
            screen.push((
                PanelInfo {
                    entity: e,
                    id: id.0,
                    centre: Vec3::ZERO,
                    rot: Quat::IDENTITY,
                    panel: panel.clone(),
                },
                *node,
            ));
        }
    }
    screen.sort_by_key(|(i, _)| i.id);
    // Panels on world canvases (decision 0534): laid out, drawn and pressed as screen panels.
    let mut on_canvas: Vec<CanvasPanel> = Vec::new();
    {
        let mut q =
            world.query_filtered::<(Entity, &SceneId, &UiPanel, &UiOnCanvas), (Without<Off>, With<UiNode>)>();
        for (e, id, panel, on) in q.iter(world) {
            on_canvas.push(CanvasPanel {
                info: PanelInfo {
                    entity: e,
                    id: id.0,
                    centre: Vec3::ZERO,
                    rot: Quat::IDENTITY,
                    panel: panel.clone(),
                },
                canvas: on.canvas,
            });
        }
    }
    on_canvas.sort_by_key(|c| c.info.id);
    let live: BTreeSet<u64> = infos
        .iter()
        .chain(screen.iter().map(|(i, _)| i))
        .chain(on_canvas.iter().map(|c| &c.info))
        .map(|i| i.id)
        .collect();
    let mut pointers = world.get_resource::<UiPointers>().cloned().unwrap_or_default().0;
    pointers.sort_by_key(|p| p.id);
    let screen_pointer = crate::screen::screen_pointer(world.get_resource::<ActionState>());
    let Some(mut rt) = world.remove_resource::<UiRuntime>() else {
        return;
    };
    // The player's high-contrast option lays its colours over the scene's theme (A11Y-2).
    let high = world
        .get_resource::<engine_core::access::AccessOptions>()
        .is_some_and(|a| a.high_contrast);
    if high {
        rt.set_theme(Some(&UiTheme::high_contrast(world.get_resource::<UiTheme>())));
    } else {
        rt.set_theme(world.get_resource::<UiTheme>());
    }
    rt.retain(&live);
    let mut out = TickOut::default();
    let boards = canvases(world);
    let mut hovered: BTreeMap<u32, u64> = BTreeMap::new();

    for p in &pointers {
        let was_down = rt.down.get(&p.id).copied().unwrap_or(false);
        let grab = rt.grabs.get(&p.id).map(|g| (g.panel, g.item));
        // A world canvas nearer than every panel takes the pointer (no panel grab running):
        // a press there clicks the top-most button under it, as the mouse does on a screen.
        if grab.is_none() {
            let board = boards
                .iter()
                .filter(|c| c.canvas.interactive)
                .filter_map(|c| {
                    plane_hit(c.centre, c.rot, c.canvas.size.x, c.canvas.size.y, p).map(|h| (c, h))
                })
                .filter(|(_, h)| h.inside)
                .min_by(|a, b| a.1.dist.total_cmp(&b.1.dist));
            let panel_dist = infos
                .iter()
                .filter(|i| i.panel.interactive)
                .filter_map(|i| hit(i, p))
                .filter(|h| h.inside)
                .map(|h| h.dist)
                .fold(f32::INFINITY, f32::min);
            if let Some((c, h)) = board
                && h.dist < panel_dist
            {
                let down = pressed_at(p, Some(&h), Some((c.centre, c.rot)));
                let (px, py) = canvas_point(c, &h);
                let k = canvas_scale(world, &c.canvas);
                let nodes = canvas_nodes(world, c.id);
                let drawings = crate::screen::canvas_drawings(world, &rt, c.id, false);
                match canvas::target_at(&c.canvas, &nodes, &drawings, px, py, k) {
                    Some(canvas::CanvasTarget::Panel { id, u, v }) => {
                        let cp = on_canvas.iter().find(|cp| cp.info.id == id);
                        let d = drawings.iter().find(|d| d.entity == id);
                        if let (Some(cp), Some(d)) = (cp, d) {
                            let hit = canvas_panel_hit(cp, d, u, v, h.dist, true);
                            let step = Step {
                                id: p.id,
                                down,
                                was_down,
                                scroll: p.scroll,
                            };
                            interact(world, &mut rt, &mut out, step, &cp.info, &hit);
                            continue;
                        }
                    }
                    Some(canvas::CanvasTarget::Button { id, action }) => {
                        if down && !was_down && rt.taps.len() < MAX_EVENTS {
                            // Like a mouse click on a screen button: pressed for the whole
                            // next tick, from its input stage on.
                            rt.taps.push(action.clone());
                        }
                        // A pointer coming onto a canvas button says so (decision 0534), as
                        // `pointer.hover` does for the mouse on a screen button.
                        if rt.hovers.get(&p.id) != Some(&id) && out.events.len() < MAX_EVENTS {
                            out.events.push(UiEvent {
                                panel: c.id,
                                item: action,
                                kind: UiEventKind::Hover,
                                value: id as f32,
                                pointer: p.id,
                            });
                        }
                        hovered.insert(p.id, id);
                    }
                    None => {}
                }
                rt.grabs.remove(&p.id);
                rt.down.insert(p.id, down);
                continue;
            }
        }
        // A canvas panel it grabbed keeps the pointer while it slides off (slider drags).
        if let Some((panel, _)) = grab
            && let Some(cp) = on_canvas.iter().find(|cp| cp.info.id == panel)
        {
            let board = boards.iter().find(|c| c.id == cp.canvas);
            let seen = board.and_then(|c| {
                let h = plane_hit(c.centre, c.rot, c.canvas.size.x, c.canvas.size.y, p)?;
                let d = crate::screen::canvas_drawings(world, &rt, c.id, false)
                    .into_iter()
                    .find(|d| d.entity == panel)?;
                let (px, py) = canvas_point(c, &h);
                let k = canvas_scale(world, &c.canvas).max(1e-6);
                let (pw, ph) = canvas::pixels(&c.canvas);
                let (u, v) = engine_core::ui_screen::fraction_on(&d, px / k, py / k, pw / k, ph / k);
                let on = h.inside
                    && matches!(
                        canvas::target_at(&c.canvas, &[], std::slice::from_ref(&d), px, py, k),
                        Some(canvas::CanvasTarget::Panel { .. })
                    );
                let down = pressed_at(p, Some(&h), Some((c.centre, c.rot)));
                Some((canvas_panel_hit(cp, &d, u, v, h.dist, on), down))
            });
            match seen {
                Some((hit, down)) => {
                    let step = Step {
                        id: p.id,
                        down,
                        was_down,
                        scroll: p.scroll,
                    };
                    interact(world, &mut rt, &mut out, step, &cp.info, &hit);
                }
                None => {
                    rt.grabs.remove(&p.id);
                    rt.down.insert(p.id, false);
                }
            }
            continue;
        }
        // The grabbed panel keeps the pointer even when it slides off it (slider drags).
        let target = match grab {
            Some((panel, _)) => infos
                .iter()
                .find(|i| i.id == panel)
                .and_then(|i| hit(i, p).map(|h| (i, h))),
            None => infos
                .iter()
                .filter(|i| i.panel.interactive)
                .filter_map(|i| hit(i, p).map(|h| (i, h)))
                .filter(|(_, h)| h.inside)
                .min_by(|a, b| a.1.dist.total_cmp(&b.1.dist)),
        };
        let down = pressed(p, target.as_ref().map(|t| &t.1), target.as_ref().map(|t| t.0));
        let step = Step {
            id: p.id,
            down,
            was_down,
            scroll: p.scroll,
        };
        match target {
            Some((info, h)) => interact(world, &mut rt, &mut out, step, info, &h),
            None => {
                out.press_off |= down && !was_down;
                rt.grabs.remove(&p.id);
                rt.down.insert(p.id, down);
            }
        }
    }

    // The screen pointer (decision 0525): the node named by the recorded `ui.screen.*`
    // actions, or the panel it grabbed, which keeps it while a drag leaves the node.
    if let Some(sp) = screen_pointer {
        let id = crate::screen::SCREEN_POINTER;
        let was_down = rt.down.get(&id).copied().unwrap_or(false);
        let grabbed = rt.grabs.get(&id).map(|g| g.panel);
        let target = screen.iter().find(|(i, _)| match grabbed {
            Some(panel) => i.id == panel,
            None => i.id == sp.node && i.panel.interactive,
        });
        let step = Step {
            id,
            down: sp.down,
            was_down,
            scroll: sp.scroll,
        };
        match target {
            Some((info, node)) => {
                let (x, y) = crate::screen::panel_point(info.panel.size, node.size, sp.x, sp.y);
                let (x, y) = recorded_item(world, &mut rt, info, sp, was_down, (x, y));
                let inside = sp.node == info.id
                    && (0.0..=info.panel.size.x).contains(&x)
                    && (0.0..=info.panel.size.y).contains(&y);
                let h = Hit {
                    dist: 0.0,
                    x,
                    y,
                    inside,
                };
                interact(world, &mut rt, &mut out, step, info, &h);
            }
            None => {
                rt.grabs.remove(&id);
                rt.down.insert(id, sp.down);
            }
        }
    }

    // Held slots land (decision 0536).
    if !rt.drags.is_empty() {
        drag_pass(
            world,
            &mut rt,
            &mut out,
            (&infos, &screen),
            (&pointers, screen_pointer),
        );
    }

    // Focus and navigation (decision 0526), after the pointers so hover can move focus.
    let focus_was = crate::text_field::focus_of(world);
    if world.contains_resource::<UiNavigation>() {
        let all: Vec<&PanelInfo> = infos
            .iter()
            .chain(screen.iter().map(|(i, _)| i))
            .chain(on_canvas.iter().map(|c| &c.info))
            .collect();
        crate::focus::step(world, &rt, &mut out, &all, dt);
    }
    // Text entry (decision 0513), after focus so focus coming onto a field starts editing it.
    let entity_of = |id: u64| {
        infos
            .iter()
            .chain(screen.iter().map(|(i, _)| i))
            .chain(on_canvas.iter().map(|c| &c.info))
            .find(|i| i.id == id)
            .map(|i| i.entity)
    };
    crate::text_field::step(world, &mut out, entity_of, focus_was);

    scroll_stick(world, &rt, &mut out, dt);
    rt.down
        .retain(|id, _| *id == crate::screen::SCREEN_POINTER || pointers.iter().any(|p| p.id == *id));
    rt.rests.retain(|id, _| out.rested.contains(id));
    rt.hovers = hovered;
    rt.overlays = std::mem::take(&mut out.overlays);
    rt.states = out.states;
    let mut events = out.events;
    events.truncate(MAX_EVENTS);
    world.insert_resource(rt);
    if !out.clicks.is_empty()
        && let Some(mut actions) = world.get_resource_mut::<ActionState>()
    {
        for a in out.clicks {
            actions.values.insert(a, 1.0);
        }
    }
    // Most scenes have no panels: leave the empty event list alone instead of replacing it.
    match world.get_resource_mut::<UiEvents>() {
        Some(e) if e.0.is_empty() && events.is_empty() => {}
        Some(mut e) => e.0 = events,
        None => world.insert_resource(UiEvents(events)),
    }
}

/// One pointer on one panel at panel point `h`: hover, presses, drags, clicks, scrolls.
/// World pointers and the screen pointer both come through here, so a panel behaves the same
/// in the world and on the screen.
fn interact(world: &mut World, rt: &mut UiRuntime, out: &mut TickOut, p: Step, info: &PanelInfo, h: &Hit) {
    let (down, was_down) = (p.down, p.was_down);
    let grab = rt.grabs.get(&p.id).map(|g| (g.panel, g.item));
    let Some(content) = world.get::<UiContent>(info.entity).cloned() else {
        rt.grabs.remove(&p.id);
        rt.down.insert(p.id, down);
        return;
    };
    let lay = rt.layout(info.id, &info.panel, &content);
    let drawn = rt.drawn(&info.panel);
    let under = if h.inside {
        layout::item_at(&drawn, &content, &lay, h.x, h.y)
    } else {
        None
    };
    let s0 = drawn.text_size;
    let st = out.states.entry(info.id).or_default();
    st.hover = under;
    if let Some(i) = under {
        st.hover_row = layout::row_at(&drawn, &content.items[i], &lay, i, h.x, h.y);
    }
    // The slot of a slot grid under the pointer (decision 0536).
    let mut hover_slot: Option<usize> = None;
    if let Some(i) = under
        && let UiWidget::Slots { slots, columns, .. } = &content.items[i].widget
    {
        hover_slot = layout::slot_at(lay.rects[i], s0, *columns, slots.len(), h.x, h.y);
        st.hover_slot = hover_slot.map(|n| (i, n));
    }
    let mut changed: Option<UiContent> = None;
    let set = |changed: &mut Option<UiContent>| -> usize {
        if changed.is_none() {
            *changed = Some(content.clone());
        }
        0
    };
    // A press on a text field puts its caret and edits it; a press anywhere else ends editing
    // (decision 0513).
    if down && !was_down && grab.is_none() {
        match under.map(|i| (i, &content.items[i].widget)) {
            Some((
                i,
                UiWidget::TextField {
                    text,
                    caret,
                    anchor,
                    lines,
                    ..
                },
            )) => {
                let field = crate::text_field::Field {
                    text: text.clone(),
                    caret: *caret,
                    anchor: *anchor,
                };
                let at = crate::text_field::caret_at(&rt.font, &field, s0, lay.rects[i], *lines, h.x, h.y);
                out.field_press = Some((info.id, i, at));
            }
            _ => out.press_off = true,
        }
    }
    // A press anywhere but on an open dropdown closes it (decision 0532).
    if down && !was_down && grab.is_none() {
        for (k, item) in content.items.iter().enumerate() {
            if Some(k) != under
                && let UiWidget::Dropdown { open: true, .. } = item.widget
            {
                set(&mut changed);
                if let Some(UiWidget::Dropdown { open, .. }) =
                    changed.as_mut().map(|c| &mut c.items[k].widget)
                {
                    *open = false;
                }
                out.events.push(UiEvent {
                    panel: info.id,
                    item: item.id.clone(),
                    kind: UiEventKind::Open,
                    value: 0.0,
                    pointer: p.id,
                });
            }
        }
    }
    let st = out.states.entry(info.id).or_default();
    // Press: start a grab; sliders react at once.
    if down
        && !was_down
        && grab.is_none()
        && let Some(item) = under
    {
        rt.grabs.insert(p.id, Grab { panel: info.id, item });
        // A press on a slot picks it up; where it ends decides what happens (decision 0536).
        if let (UiWidget::Slots { slots, .. }, Some(n)) = (&content.items[item].widget, hover_slot) {
            rt.drags.insert(
                p.id,
                Drag {
                    panel: info.id,
                    item,
                    slot: n,
                    name: slots[n].clone(),
                },
            );
        }
    }
    let events = &mut out.events;
    let clicks = &mut out.clicks;
    let grab = rt.grabs.get(&p.id).map(|g| g.item);
    if let Some(i) = grab {
        st.pressed = Some(i);
        let item = &content.items[i];
        if down && let UiWidget::Slider { min, max, value, .. } = &item.widget {
            let (l, r, _) = layout::slider_track(lay.rects[i], s0);
            let f = if r > l {
                ((h.x - l) / (r - l)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let v = min + f * (max - min);
            if v != *value {
                set(&mut changed);
                if let Some(UiWidget::Slider { value, .. }) = changed.as_mut().map(|c| &mut c.items[i].widget)
                {
                    *value = v;
                }
                events.push(UiEvent {
                    panel: info.id,
                    item: item.id.clone(),
                    kind: UiEventKind::Slide,
                    value: v,
                    pointer: p.id,
                });
            }
        }
        if !down && was_down {
            if under == Some(i) {
                match &item.widget {
                    UiWidget::Button { action, .. } => {
                        events.push(UiEvent {
                            panel: info.id,
                            item: item.id.clone(),
                            kind: UiEventKind::Click,
                            value: 1.0,
                            pointer: p.id,
                        });
                        if !action.is_empty() {
                            clicks.push(action.clone());
                        }
                    }
                    UiWidget::Toggle { on, .. } => {
                        set(&mut changed);
                        if let Some(UiWidget::Toggle { on: o, .. }) =
                            changed.as_mut().map(|c| &mut c.items[i].widget)
                        {
                            *o = !*on;
                        }
                        events.push(UiEvent {
                            panel: info.id,
                            item: item.id.clone(),
                            kind: UiEventKind::Toggle,
                            value: if *on { 0.0 } else { 1.0 },
                            pointer: p.id,
                        });
                    }
                    UiWidget::Dropdown {
                        options,
                        selected,
                        open,
                    } => {
                        // Closed: it opens. Open: a row chooses and closes it; the box closes it.
                        let row = if *open {
                            st.hover_row.filter(|r| *r < options.len())
                        } else {
                            None
                        };
                        set(&mut changed);
                        if let Some(UiWidget::Dropdown {
                            selected: sel,
                            open: o,
                            ..
                        }) = changed.as_mut().map(|c| &mut c.items[i].widget)
                        {
                            *o = !*open;
                            if let Some(r) = row {
                                *sel = r as i32;
                            }
                        }
                        if let Some(r) = row
                            && r as i32 != *selected
                        {
                            events.push(UiEvent {
                                panel: info.id,
                                item: item.id.clone(),
                                kind: UiEventKind::Select,
                                value: r as f32,
                                pointer: p.id,
                            });
                        }
                        events.push(UiEvent {
                            panel: info.id,
                            item: item.id.clone(),
                            kind: UiEventKind::Open,
                            value: if *open { 0.0 } else { 1.0 },
                            pointer: p.id,
                        });
                    }
                    UiWidget::Radio {
                        options, selected, ..
                    }
                    | UiWidget::Tabs {
                        tabs: options,
                        selected,
                        ..
                    } => {
                        if let Some(row) = st
                            .hover_row
                            .filter(|r| *r < options.len() && *r as i32 != *selected)
                        {
                            set(&mut changed);
                            if let Some(
                                UiWidget::Radio { selected: sel, .. } | UiWidget::Tabs { selected: sel, .. },
                            ) = changed.as_mut().map(|c| &mut c.items[i].widget)
                            {
                                *sel = row as i32;
                            }
                            events.push(UiEvent {
                                panel: info.id,
                                item: item.id.clone(),
                                kind: UiEventKind::Select,
                                value: row as f32,
                                pointer: p.id,
                            });
                        }
                    }
                    UiWidget::List { rows, scroll, .. } => {
                        if let Some(row) = st.hover_row.filter(|r| *r < rows.len()) {
                            let _ = scroll;
                            set(&mut changed);
                            if let Some(UiWidget::List { selected, .. }) =
                                changed.as_mut().map(|c| &mut c.items[i].widget)
                            {
                                *selected = row as i32;
                            }
                            events.push(UiEvent {
                                panel: info.id,
                                item: item.id.clone(),
                                kind: UiEventKind::Select,
                                value: row as f32,
                                pointer: p.id,
                            });
                        }
                    }
                    _ => {}
                }
            }
            rt.grabs.remove(&p.id);
        }
    } else if p.scroll != 0.0
        && let Some(i) = under
        && let UiWidget::List {
            rows,
            visible,
            scroll,
            ..
        } = &content.items[i].widget
    {
        let max = rows.len().saturating_sub((*visible).max(1) as usize) as f32;
        let v = (scroll + p.scroll).clamp(0.0, max);
        if v != *scroll {
            set(&mut changed);
            if let Some(UiWidget::List { scroll: s, .. }) = changed.as_mut().map(|c| &mut c.items[i].widget) {
                *s = v;
            }
            events.push(UiEvent {
                panel: info.id,
                item: content.items[i].id.clone(),
                kind: UiEventKind::Scroll,
                value: v,
                pointer: p.id,
            });
        }
    } else if p.scroll != 0.0
        && h.inside
        && let Some(k) = crate::boxes::scroll_under(&content.items, &lay, h.x, h.y)
        && let UiWidget::Scroll { scroll, .. } = &content.items[k].widget
    {
        // The wheel over a scroll area (decision 0532): a list row's height per step.
        let max = (lay.content[k] - lay.rects[k].h).max(0.0);
        let v = (scroll + p.scroll * layout::row_height(s0)).clamp(0.0, max);
        if v != *scroll {
            set(&mut changed);
            if let Some(UiWidget::Scroll { scroll: s, .. }) = changed.as_mut().map(|c| &mut c.items[k].widget)
            {
                *s = v;
            }
            events.push(UiEvent {
                panel: info.id,
                item: content.items[k].id.clone(),
                kind: UiEventKind::Scroll,
                value: v,
                pointer: p.id,
            });
        }
    }
    // A tooltip once the pointer has rested on an item long enough (decision 0537).
    if let (Some(i), Some(t)) = (under, world.get::<UiTooltips>(info.entity))
        && !down
    {
        let slot = hover_slot.map_or(-1, |n| n as i32);
        let ticks = match rt.rests.get_mut(&p.id) {
            Some(r) if r.panel == info.id && r.item == i && r.slot == slot => {
                r.ticks = r.ticks.saturating_add(1);
                r.ticks
            }
            _ => {
                rt.rests.insert(
                    p.id,
                    Rest {
                        panel: info.id,
                        item: i,
                        slot,
                        ticks: 1,
                    },
                );
                1
            }
        };
        out.rested.push(p.id);
        let id = &content.items[i].id;
        let tip = t
            .tips
            .iter()
            .find(|x| x.item == *id && x.slot == slot)
            .or_else(|| t.tips.iter().find(|x| x.item == *id && x.slot < 0));
        if ticks >= t.delay.max(1)
            && let Some(tip) = tip
        {
            let anchor = match (&content.items[i].widget, hover_slot) {
                (UiWidget::Slots { columns, .. }, Some(n)) => {
                    layout::slot_rect(lay.rects[i], s0, *columns, n)
                }
                _ => lay.rects[i],
            };
            out.overlays.insert(
                info.id,
                layout::Overlay {
                    ghost: false,
                    text: tip.text.clone(),
                    x: anchor.x,
                    y: anchor.y + anchor.h + 0.2 * s0,
                },
            );
        }
    }
    rt.down.insert(p.id, down);
    if let Some(c) = changed
        && let Some(mut slot) = world.get_mut::<UiContent>(info.entity)
    {
        *slot = c;
    }
}

/// What a pointer that holds a slot is over: panel, item, slot and the point in panel meters,
/// among every panel (the grab of `interact` keeps a drag's pointer on the panel it started on,
/// but a drop may land on another one).
fn drag_target<'a>(
    world: &World,
    rt: &UiRuntime,
    id: u32,
    (infos, screen): (&'a [PanelInfo], &'a [(PanelInfo, UiNode)]),
    (pointers, screen_pointer): (&[UiPointer], Option<crate::screen::ScreenPointer>),
) -> Option<(&'a PanelInfo, f32, f32)> {
    let _ = (world, rt);
    if id == crate::screen::SCREEN_POINTER {
        let sp = screen_pointer?;
        let (info, node) = screen
            .iter()
            .find(|(i, _)| i.id == sp.node && i.panel.interactive)?;
        let (x, y) = crate::screen::panel_point(info.panel.size, node.size, sp.x, sp.y);
        return Some((info, x, y));
    }
    let p = pointers.iter().find(|p| p.id == id)?;
    infos
        .iter()
        .filter(|i| i.panel.interactive)
        .filter_map(|i| hit(i, p).map(|h| (i, h)))
        .filter(|(_, h)| h.inside)
        .min_by(|a, b| a.1.dist.total_cmp(&b.1.dist))
        .map(|(i, h)| (i, h.x, h.y))
}

/// Held slots (decision 0536): while the pointer is down the dragged slot is drawn lifted, the
/// slot under the pointer lit and the name carried at the pointer; on release over a slot the
/// contents move there (a swap when it holds something), over the slot it came from it is a
/// click, anywhere else the drag is dropped.
fn drag_pass(
    world: &mut World,
    rt: &mut UiRuntime,
    out: &mut TickOut,
    panels: (&[PanelInfo], &[(PanelInfo, UiNode)]),
    pointers: (&[UiPointer], Option<crate::screen::ScreenPointer>),
) {
    let ids: Vec<u32> = rt.drags.keys().copied().collect();
    for id in ids {
        let Some(drag) = rt.drags.get(&id).cloned() else {
            continue;
        };
        let down = rt.down.get(&id).copied().unwrap_or(false);
        let alive = id == crate::screen::SCREEN_POINTER || pointers.0.iter().any(|p| p.id == id);
        if !alive {
            rt.drags.remove(&id);
            continue;
        }
        let over = drag_target(world, rt, id, panels, pointers);
        let landed = over.and_then(|(info, x, y)| {
            let content = world.get::<UiContent>(info.entity)?;
            let lay = rt.layout(info.id, &info.panel, content);
            let it = item_at(rt, info, content, &lay, x, y)?;
            let UiWidget::Slots { slots, columns, .. } = &content.items[it].widget else {
                return None;
            };
            let n = layout::slot_at(
                lay.rects[it],
                rt.text_size(&info.panel),
                *columns,
                slots.len(),
                x,
                y,
            )?;
            Some((info.id, it, n))
        });
        if down {
            if !drag.name.is_empty() {
                out.states.entry(drag.panel).or_default().drag = Some((drag.item, drag.slot));
                if let Some((info, x, y)) = over {
                    out.overlays.insert(
                        info.id,
                        layout::Overlay {
                            ghost: true,
                            text: drag.name.clone(),
                            x,
                            y,
                        },
                    );
                }
            }
            if let Some((panel, it, n)) = landed {
                out.states.entry(panel).or_default().hover_slot = Some((it, n));
            }
            continue;
        }
        rt.drags.remove(&id);
        let from = (drag.panel, drag.item, drag.slot);
        match landed {
            Some(to) if to == from => select_slot(world, rt, out, &drag, id),
            Some(to) if !drag.name.is_empty() => move_slot(world, panels, out, from, to, id),
            _ => {}
        }
    }
}

/// The entity of panel `id`.
fn panel_entity(panels: (&[PanelInfo], &[(PanelInfo, UiNode)]), id: u64) -> Option<Entity> {
    panels
        .0
        .iter()
        .chain(panels.1.iter().map(|(i, _)| i))
        .find(|i| i.id == id)
        .map(|i| i.entity)
}

/// A click on a slot selects it.
fn select_slot(world: &mut World, _rt: &UiRuntime, out: &mut TickOut, drag: &Drag, pointer: u32) {
    // The entity is found from the panel's scene id.
    let mut q = world.query::<(Entity, &SceneId, &UiContent)>();
    let Some(e) = q.iter(world).find(|(_, s, _)| s.0 == drag.panel).map(|(e, ..)| e) else {
        return;
    };
    let Some(mut content) = world.get_mut::<UiContent>(e) else {
        return;
    };
    let Some(item) = content.items.get_mut(drag.item) else {
        return;
    };
    let id = item.id.clone();
    if let UiWidget::Slots { selected, .. } = &mut item.widget {
        *selected = drag.slot as i32;
        out.events.push(UiEvent {
            panel: drag.panel,
            item: id,
            kind: UiEventKind::Select,
            value: drag.slot as f32,
            pointer,
        });
    }
}

/// Moves the contents of slot `from` to slot `to`, swapping when `to` holds something.
fn move_slot(
    world: &mut World,
    panels: (&[PanelInfo], &[(PanelInfo, UiNode)]),
    out: &mut TickOut,
    from: (u64, usize, usize),
    to: (u64, usize, usize),
    pointer: u32,
) {
    let (Some(ea), Some(eb)) = (panel_entity(panels, from.0), panel_entity(panels, to.0)) else {
        return;
    };
    let name_at = |world: &World, e: Entity, (_, it, n): (u64, usize, usize)| -> Option<String> {
        match &world.get::<UiContent>(e)?.items.get(it)?.widget {
            UiWidget::Slots { slots, .. } => slots.get(n).cloned(),
            _ => None,
        }
    };
    let (Some(a), Some(b)) = (name_at(world, ea, from), name_at(world, eb, to)) else {
        return;
    };
    let mut put = |e: Entity, (_, it, n): (u64, usize, usize), name: String| -> Option<String> {
        let mut content = world.get_mut::<UiContent>(e)?;
        let item = content.items.get_mut(it)?;
        let id = item.id.clone();
        if let UiWidget::Slots { slots, .. } = &mut item.widget {
            slots[n] = name;
            Some(id)
        } else {
            None
        }
    };
    let (Some(from_id), Some(to_id)) = (put(ea, from, b), put(eb, to, a)) else {
        return;
    };
    out.events.push(UiEvent {
        panel: from.0,
        item: from_id,
        kind: UiEventKind::Drag,
        value: from.2 as f32,
        pointer,
    });
    out.events.push(UiEvent {
        panel: to.0,
        item: to_id,
        kind: UiEventKind::Drop,
        value: to.2 as f32,
        pointer,
    });
}

/// Pointer id of the scroll stick in `UiEvent::pointer` (decision 0537).
pub const STICK_POINTER: u32 = u32::MAX - 1;

/// Scrolls a list by `UiScrollStick`'s axis action (decision 0537): the list of player 0's
/// focus, else the first list a pointer is over.
fn scroll_stick(world: &mut World, rt: &UiRuntime, out: &mut TickOut, dt: f32) {
    let Some(cfg) = world.get_resource::<UiScrollStick>().cloned() else {
        return;
    };
    let v = world
        .get_resource::<ActionState>()
        .map_or(0.0, |a| a.value(&cfg.action));
    let dz = cfg.deadzone.clamp(0.0, 0.99);
    if !v.is_finite() || v.abs() <= dz {
        return;
    }
    let amount = v.signum() * (v.abs() - dz) / (1.0 - dz) * cfg.rows_per_second * dt;
    let focus = world
        .get_resource::<UiFocus>()
        .and_then(|f| f.players.first())
        .filter(|s| s.panel != 0 && s.item >= 0)
        .map(|s| (s.panel, s.item as usize));
    let mut q = world.query::<(Entity, &SceneId, &UiPanel, &mut UiContent)>();
    let mut hovered: Option<(u64, usize)> = None;
    for (&panel, st) in &out.states {
        if let Some(i) = st.hover {
            hovered = Some((panel, i));
            break;
        }
    }
    for (panel, item) in focus.into_iter().chain(hovered) {
        let Some((_, _, ui, mut content)) = q.iter_mut(world).find(|(_, s, ..)| s.0 == panel) else {
            continue;
        };
        let Some(it) = content.items.get_mut(item) else {
            continue;
        };
        let id = it.id.clone();
        if let UiWidget::List {
            rows,
            visible,
            scroll,
            ..
        } = &mut it.widget
        {
            let max = rows.len().saturating_sub((*visible).max(1) as usize) as f32;
            let next = (*scroll + amount).clamp(0.0, max);
            if next != *scroll {
                *scroll = next;
                out.events.push(UiEvent {
                    panel,
                    item: id,
                    kind: UiEventKind::Scroll,
                    value: next,
                    pointer: STICK_POINTER,
                });
            }
            return;
        }
        // Any other item inside a `Scroll` moves that scroll area (decision 0532).
        let lay = rt.layout(panel, ui, &content);
        let mut at = lay.tree.parent.get(item).copied().flatten();
        while let Some(k) = at {
            if let UiWidget::Scroll { scroll, .. } = &mut content.items[k].widget {
                let max = (lay.content[k] - lay.rects[k].h).max(0.0);
                let step = layout::row_height(rt.text_size(ui));
                let next = (*scroll + amount * step).clamp(0.0, max);
                if next != *scroll {
                    *scroll = next;
                    let id = content.items[k].id.clone();
                    out.events.push(UiEvent {
                        panel,
                        item: id,
                        kind: UiEventKind::Scroll,
                        value: next,
                        pointer: STICK_POINTER,
                    });
                }
                return;
            }
            at = lay.tree.parent.get(k).copied().flatten();
        }
    }
}

/// Presses the canvas buttons clicked last tick, after the input module set this tick's
/// actions; the input module lets them go again on the following tick.
fn canvas_taps(world: &mut World) {
    let taps = match world.get_resource_mut::<UiRuntime>() {
        Some(mut rt) if !rt.taps.is_empty() => std::mem::take(&mut rt.taps),
        _ => return,
    };
    if let Some(mut actions) = world.get_resource_mut::<ActionState>() {
        for a in taps {
            actions.values.insert(a, 1.0);
        }
    }
}

/// Turns every visible panel into quads, far panels first so blending stacks correctly.
fn quad_hook(world: &World, ctx: &QuadContext, out: &mut Vec<WorldQuads>) {
    let Some(rt) = world.get_resource::<UiRuntime>() else {
        return;
    };
    rt.sync_labels(world);
    let Some(mut q) = world.try_query_filtered::<(
        &SceneId,
        &UiPanel,
        &UiContent,
        Option<&Transform>,
        Option<&Position>,
    ), (Without<Off>, Without<UiNode>)>() else {
        return;
    };
    let eye = Vec3::from(ctx.eye);
    let mut visible: Vec<(f32, u64, &UiPanel, &UiContent, Vec3, Quat)> = Vec::new();
    for (id, panel, content, t, p) in q.iter(world) {
        let (centre, rot) = pose(t, p);
        let dist = eye.distance(centre);
        if panel.max_distance > 0.0 && dist > panel.max_distance {
            continue;
        }
        if (eye - centre).dot(rot * Vec3::Z) <= 0.0 {
            continue; // seen from behind
        }
        visible.push((dist, id.0, panel, content, centre, rot));
    }
    let boards: Vec<(f32, CanvasInfo)> = canvases(world)
        .into_iter()
        .map(|c| (eye.distance(c.centre), c))
        .filter(|(d, c)| c.canvas.max_distance <= 0.0 || *d <= c.canvas.max_distance)
        .filter(|(_, c)| (eye - c.centre).dot(c.rot * Vec3::Z) > 0.0)
        .collect();
    if visible.is_empty() && boards.is_empty() {
        return;
    }
    visible.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    // One `WorldQuads` per run of quads that share an image (the renderer merges neighbours):
    // a scene whose panels use only the font atlas gives one, as before images (decision 0533).
    let atlas = rt.font.image_name.as_str();
    let mut runs = Runs { out, open: None };
    for (_, id, panel, content, centre, rot) in visible {
        let mesh = rt.quads(id, panel, content);
        let (hw, hh) = (panel.size.x / 2.0, panel.size.y / 2.0);
        let mut order: Vec<&layout::Quad> = mesh.quads.iter().collect();
        if !mesh.one_image() {
            // Grouped by image within each layer so the runs stay few; layers still go back
            // to front.
            order.sort_by_key(|q| (q.layer, q.image));
        }
        for quad in order {
            let Some(image) = mesh.images.get(quad.image as usize) else {
                continue;
            };
            let r = quad.rect;
            let (x0, x1) = (r.x - hw, r.x + r.w - hw);
            let (yt, yb) = (hh - r.y, hh - r.y - r.h);
            let z = quad.layer as f32 * LAYER_STEP;
            let [u0, v0, u1, v1] = quad.uv;
            let v = runs.to(image);
            for (x, y, u, w) in [
                (x0, yb, u0, v0),
                (x1, yb, u1, v0),
                (x1, yt, u1, v1),
                (x0, yt, u0, v1),
            ] {
                let p = centre + rot * Vec3::new(x, y, z);
                v.push(QuadVertex {
                    position: p.to_array(),
                    uv: [u, w],
                    color: quad.color,
                });
            }
        }
    }
    // Canvases after panels, far ones first; their nodes in screen draw order.
    let mut boards = boards;
    boards.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
    for (_, c) in boards {
        let nodes = canvas_nodes(world, c.id);
        let panels = crate::screen::canvas_drawings(world, rt, c.id, true);
        let k = canvas_scale(world, &c.canvas);
        let mesh = canvas::quads(&c.canvas, &nodes, &panels, &rt.font, k);
        let (hw, hh) = (c.canvas.size.x / 2.0, c.canvas.size.y / 2.0);
        for quad in &mesh {
            let image = match quad.image {
                0 => atlas,
                p => panels.get(p - 1).map_or(atlas, |d| d.image.as_str()),
            };
            let v = runs.to(image);
            // Corners come clockwise from the top-left in canvas meters (y down); the world
            // takes them from the bottom-left, counter-clockwise seen from the front.
            for i in [3, 2, 1, 0] {
                let ([x, y], uv) = quad.corners[i];
                let w = c.centre + c.rot * Vec3::new(x - hw, hh - y, 0.0);
                v.push(QuadVertex {
                    position: w.to_array(),
                    uv,
                    color: quad.color,
                });
            }
        }
    }
    runs.close();
}

/// World quads cut into runs by image, in drawing order.
struct Runs<'a> {
    out: &'a mut Vec<WorldQuads>,
    open: Option<WorldQuads>,
}

impl Runs<'_> {
    /// The vertex list of the run for `image`: the open one when it uses that image, else a
    /// new one.
    fn to(&mut self, image: &str) -> &mut Vec<QuadVertex> {
        if self.open.as_ref().is_some_and(|q| q.image != image) {
            self.close();
        }
        &mut self
            .open
            .get_or_insert_with(|| WorldQuads {
                image: image.to_string(),
                vertices: Vec::with_capacity(256),
            })
            .vertices
    }

    fn close(&mut self) {
        if let Some(q) = self.open.take() {
            self.out.push(q);
        }
    }
}

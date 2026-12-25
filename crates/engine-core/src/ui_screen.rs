//! Screen drawing that a module makes from its own data (decision 0524): widget panels of the
//! `ui3d` module placed on the screen by a [`UiNode`]. The module registers a
//! [`ScreenDrawHook`]; the renderer draws what it returns in screen UI order (layer, then
//! scene id), and the window asks the same hooks where a click lands. Not simulation state:
//! nothing here is in the scene, the schema or the state hash.
//!
//! Presses on such a node enter the simulation as directly set actions (decision 0525), so they
//! are recorded and replayed like every other input: [`POINTER_NODE`] names the node, and
//! [`POINTER_X`] and [`POINTER_Y`] say where on it as fractions of its unturned rectangle, which
//! do not depend on the window size.

use crate::spatial::Vec2;
use crate::ui::{ScreenUiCutoff, UiClip, UiNode, UiRotate, hit, layout, screen_factor};
use bevy_ecs::prelude::*;

/// Scene id of the node a screen pointer is on (0: none). Ids above 2^24 cannot be named
/// exactly by an action value and take no screen presses.
pub const POINTER_NODE: &str = "ui.screen.node";
/// Across the node, 0 at its left edge and 1 at its right edge (outside 0..1 while a drag
/// leaves it).
pub const POINTER_X: &str = "ui.screen.x";
/// Down the node, 0 at its top edge and 1 at its bottom edge.
pub const POINTER_Y: &str = "ui.screen.y";
/// 1 while the pointer is pressed, 0 when it is let go.
pub const POINTER_DOWN: &str = "ui.screen.down";
/// Scroll this tick in list rows (positive moves down), for one tick.
pub const POINTER_SCROLL: &str = "ui.screen.scroll";

/// The item a press hit, as its index on the node's panel plus 1 (0: none), set by the window
/// with the press (decision 0888). A replay presses that item even where another language or
/// UI scale moved it; a recording without it presses at the recorded place, as before.
pub const POINTER_ITEM: &str = "ui.screen.item";

/// Largest scene id an action value names exactly (f32 has a 24-bit mantissa).
pub const MAX_POINTER_NODE: u64 = 1 << 24;

/// Which item of node `node` is at fractions (`x`, `y`) of it, by index (decision 0888).
pub type ScreenItemHook = fn(&World, u64, f32, f32) -> Option<usize>;

/// The module that draws screen panels answers [`ScreenItemHook`] through this. Not
/// simulation state.
#[derive(Resource, Clone, Copy)]
pub struct ScreenItemAt(pub ScreenItemHook);

/// The item under fractions (`x`, `y`) of node `node`, for [`POINTER_ITEM`]. None without a
/// module that answers or when no item is there.
pub fn item_at(world: &World, node: u64, x: f32, y: f32) -> Option<usize> {
    let hook = world.get_resource::<ScreenItemAt>()?;
    (hook.0)(world, node, x, y)
}

/// One textured rectangle of a [`ScreenQuads`], in the drawing's own units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenQuad {
    /// `[x, y, width, height]` from the top-left corner of the drawing, y down.
    pub rect: [f32; 4],
    /// `[u0, v0, u1, v1]` in the image; v0 is the bottom edge, as in world panel quads.
    pub uv: [f32; 4],
    /// Linear RGBA.
    pub color: [f32; 4],
}

/// What one node shows on the screen, made by a module. The drawing is `units` wide and high;
/// it is scaled by one factor to fit the node's rectangle and centred in it ([`fit`]). The red
/// channel of `image` is a signed distance field (0.5 on the edge, 1.0 solid), as for
/// `WorldQuads`, so text stays crisp at every size. Quads draw in list order.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenQuads {
    /// Scene id of the entity, for draw order and clicks.
    pub entity: u64,
    pub node: UiNode,
    pub clip: Option<UiClip>,
    pub rotate: Option<UiRotate>,
    /// Image name, or `generated:<key>` for an image a module made.
    pub image: String,
    pub units: Vec2,
    /// Empty when the hook was asked for placement only.
    pub quads: Vec<ScreenQuad>,
    /// Takes presses (the window sends them as the `ui.screen.*` actions).
    pub pointer: bool,
}

/// A function that adds screen drawings for the current world. With `quads` false only the
/// placement is wanted (a click test), so the quads may be left empty.
pub type ScreenDrawHook = fn(&World, bool, &mut Vec<ScreenQuads>);

/// Screen draw hooks registered by modules in `Module::init`. Not simulation state.
#[derive(Resource, Default, Clone)]
pub struct ScreenDrawHooks(pub Vec<ScreenDrawHook>);

impl ScreenDrawHooks {
    /// Adds `hook` to the world's hooks (once).
    pub fn add(world: &mut World, hook: ScreenDrawHook) {
        let mut hooks = world.get_resource_or_insert_with(ScreenDrawHooks::default);
        if !hooks.0.iter().any(|h| std::ptr::fn_addr_eq(*h, hook)) {
            hooks.0.push(hook);
        }
    }

    /// Every hook's drawings that [`ScreenUiCutoff`] shows, in draw order (layer, then scene
    /// id). Empty without hooks.
    pub fn collect(world: &World, quads: bool) -> Vec<ScreenQuads> {
        let Some(hooks) = world.get_resource::<ScreenDrawHooks>() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for hook in &hooks.0 {
            hook(world, quads, &mut out);
        }
        // Transitions (decision 0531) move, scale and fade a drawing where clicks and the
        // renderer both read it.
        let motions = crate::ui_motion::motions(world);
        if !motions.is_empty() {
            for d in &mut out {
                let m = crate::ui_motion::motion_of(&motions, d.entity);
                if m != crate::ui_motion::UiMotion::NONE {
                    d.node = m.node(&d.node);
                    for q in &mut d.quads {
                        q.color = m.color(q.color);
                    }
                }
            }
            out.retain(|d| !crate::ui_motion::motion_of(&motions, d.entity).gone());
        }
        let cutoff = world.get_resource::<ScreenUiCutoff>();
        out.retain(|d| ScreenUiCutoff::shows(cutoff, d.node.layer));
        out.sort_by_key(|d| (d.node.layer, d.entity));
        out
    }
}

/// How a drawing `units` wide and high sits in a node `w` x `h`: node pixels per unit and the
/// offset of its top-left corner from the node's, so that it fits whole and is centred. One
/// factor for both axes, so text keeps its shape in a node of another aspect.
pub fn fit(units: Vec2, w: f32, h: f32) -> (f32, f32, f32) {
    if !(units.x > 0.0 && units.y > 0.0) {
        return (0.0, 0.0, 0.0);
    }
    let s = (w / units.x).min(h / units.y).max(0.0);
    (s, (w - units.x * s) / 2.0, (h - units.y * s) / 2.0)
}

/// Where a click at window point (`x`, `y`) on a `w` x `h` window lands on a drawing that
/// takes presses: its scene id, the point as fractions of the node's unturned rectangle and
/// the node's layer. The top-most drawing wins (layer, then scene id). Scales and turns as the
/// renderer draws (decisions 0322, 0522, 0523).
pub fn pointer_at(world: &World, x: f32, y: f32, w: f32, h: f32) -> Option<(u64, f32, f32, i32)> {
    let drawings = ScreenDrawHooks::collect(world, false);
    if drawings.is_empty() {
        return None;
    }
    let k = screen_factor(
        world.get_resource::<crate::ui::ScreenUiScale>(),
        world.get_resource::<crate::ui::UiPlayerScale>(),
        w,
        h,
    );
    pick(&drawings, x / k, y / k, w / k, h / k)
}

/// [`pointer_at`] over given drawings (in draw order), with the point and the screen already
/// in layout pixels (divided by the scale). World canvases use it for the drawings they hold
/// (decision 0534), so a canvas picks exactly as the window does.
pub fn pick(drawings: &[ScreenQuads], x: f32, y: f32, w: f32, h: f32) -> Option<(u64, f32, f32, i32)> {
    drawings
        .iter()
        .rev()
        .filter(|d| d.pointer && d.entity <= MAX_POINTER_NODE)
        .find_map(|d| {
            let (px, py) = unturn(d, x, y, w, h);
            if !hit(&d.node, d.clip.as_ref(), px, py, w, h) {
                return None;
            }
            let (u, v) = fractions(d, px, py, w, h);
            Some((d.entity, u, v, d.node.layer))
        })
}

/// The point of `d`'s unturned node under layout point (`x`, `y`).
fn unturn(d: &ScreenQuads, x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
    match d.rotate.and_then(|r| r.turn(layout(&d.node, w, h))) {
        Some(t) => t.undo(x, y),
        None => (x, y),
    }
}

/// Unturned layout point (`px`, `py`) as fractions of `d`'s node rectangle.
fn fractions(d: &ScreenQuads, px: f32, py: f32, w: f32, h: f32) -> (f32, f32) {
    let (nx, ny, nw, nh) = layout(&d.node, w, h);
    (
        if nw > 0.0 { (px - nx) / nw } else { 0.0 },
        if nh > 0.0 { (py - ny) / nh } else { 0.0 },
    )
}

/// The fractions of a node's unturned rectangle under window point (`x`, `y`) for node
/// `entity`, also outside it (a drag that leaves the node). None when no drawing has that id.
pub fn pointer_on(world: &World, entity: u64, x: f32, y: f32, w: f32, h: f32) -> Option<(f32, f32)> {
    let d = ScreenDrawHooks::collect(world, false)
        .into_iter()
        .find(|d| d.entity == entity)?;
    let k = screen_factor(
        world.get_resource::<crate::ui::ScreenUiScale>(),
        world.get_resource::<crate::ui::UiPlayerScale>(),
        w,
        h,
    );
    Some(fraction_on(&d, x / k, y / k, w / k, h / k))
}

/// [`pointer_on`] for one drawing, with the point and the screen in layout pixels.
pub fn fraction_on(d: &ScreenQuads, x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
    let (px, py) = unturn(d, x, y, w, h);
    fractions(d, px, py, w, h)
}

/// One corner of a placed quad: target pixels (y down) and texture coordinates.
pub type Corner = ([f32; 2], [f32; 2]);

/// Where quad `q` of a drawing lands on the target, as the renderer draws it (decision 0534
/// shares it with world canvases): its units scaled by `scale` from `origin` (target pixels),
/// cut to `clip` (x, y, w, h in target pixels) and turned by `turn`. Corners clockwise from
/// the top-left one; None when the clip leaves nothing.
pub fn place_quad(
    q: &ScreenQuad,
    origin: [f32; 2],
    scale: f32,
    clip: Option<(f32, f32, f32, f32)>,
    turn: Option<&crate::ui::Turn>,
) -> Option<[Corner; 4]> {
    let [ox, oy] = origin;
    let [x, y, w, h] = q.rect;
    let (x0, y0) = (ox + x * scale, oy + y * scale);
    let (x1, y1) = (x0 + w * scale, y0 + h * scale);
    let [u0, v0, u1, v1] = q.uv;
    // Texture corners at the top-left and bottom-right: v0 is the bottom edge.
    let (tl, br) = ([u0, v1], [u1, v0]);
    let ([x0, y0, x1, y1], tl, br) = match clip {
        Some(c) => crate::ui::clip_quad([x0, y0, x1, y1], tl, br, c)?,
        None => ([x0, y0, x1, y1], tl, br),
    };
    let corner = |px: f32, py: f32, u: f32, v: f32| {
        let (px, py) = match turn {
            Some(t) => t.apply(px, py),
            None => (px, py),
        };
        ([px, py], [u, v])
    };
    Some([
        corner(x0, y0, tl[0], tl[1]),
        corner(x1, y0, br[0], tl[1]),
        corner(x1, y1, br[0], br[1]),
        corner(x0, y1, tl[0], br[1]),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Anchor;

    #[test]
    fn a_drawing_fits_whole_and_centred() {
        let units = Vec2 { x: 0.5, y: 0.25 };
        assert_eq!(fit(units, 500.0, 250.0), (1000.0, 0.0, 0.0));
        // A taller node: the width decides and the drawing sits in the middle.
        assert_eq!(fit(units, 500.0, 450.0), (1000.0, 0.0, 100.0));
        assert_eq!(fit(Vec2 { x: 0.0, y: 1.0 }, 10.0, 10.0), (0.0, 0.0, 0.0));
    }

    fn panels(_: &World, _: bool, out: &mut Vec<ScreenQuads>) {
        for (entity, layer) in [(3, 0), (4, 2)] {
            out.push(ScreenQuads {
                entity,
                node: UiNode {
                    anchor: Anchor::TopLeft,
                    offset: Vec2 { x: 100.0, y: 100.0 },
                    size: Vec2 { x: 200.0, y: 100.0 },
                    layer,
                },
                clip: None,
                rotate: None,
                image: String::new(),
                units: Vec2 { x: 2.0, y: 1.0 },
                quads: Vec::new(),
                pointer: true,
            });
        }
    }

    #[test]
    fn the_top_most_drawing_takes_the_click_as_fractions_of_its_node() {
        let mut world = World::new();
        assert_eq!(pointer_at(&world, 150.0, 150.0, 800.0, 600.0), None);
        ScreenDrawHooks::add(&mut world, panels);
        ScreenDrawHooks::add(&mut world, panels);
        assert_eq!(world.resource::<ScreenDrawHooks>().0.len(), 1);
        assert_eq!(
            pointer_at(&world, 150.0, 125.0, 800.0, 600.0),
            Some((4, 0.25, 0.25, 2))
        );
        assert_eq!(pointer_at(&world, 50.0, 125.0, 800.0, 600.0), None);
        // Window twice as big with the scale doubled: the same fractions.
        world.insert_resource(crate::ui::UiPlayerScale { scale: 2.0 });
        assert_eq!(
            pointer_at(&world, 300.0, 250.0, 1600.0, 1200.0),
            Some((4, 0.25, 0.25, 2))
        );
        assert_eq!(
            pointer_on(&world, 3, 0.0, 200.0, 1600.0, 1200.0),
            Some((-0.5, 0.0))
        );
        // A cutoff above both hides them from clicks too.
        world.insert_resource(ScreenUiCutoff {
            on: true,
            min_layer: 5,
        });
        assert_eq!(pointer_at(&world, 300.0, 250.0, 1600.0, 1200.0), None);
    }
}

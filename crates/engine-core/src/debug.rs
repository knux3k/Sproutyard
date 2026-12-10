//! Debug shapes and named layers (package TLS-2, decisions 0631 and 0632).
//!
//! An agent that sees a picture cannot tell which box is entity 41 or where a collider
//! really is. This module holds what is needed to say so, outside the hashed world:
//!
//! - [`DebugList`]: shapes (line, box, sphere, capsule, arrow, text) at world points, as
//!   plain data. At most [`MAX_SHAPES`]; more are counted in `dropped`.
//! - [`DebugLayers`]: the registry. A module adds a layer in `Module::init` with
//!   [`DebugLayers::add`], the way `QuadDrawHooks::add` works. A layer is a function
//!   `fn(&World, &mut DebugList)`: it reads the world and cannot change it, and nothing is
//!   stored for a layer that is off.
//! - [`DebugShapes`]: shapes that scripts ask for (`engine.debug.*`), each with a lifetime
//!   in ticks. A resource that is never registered, so never saved or hashed. Only hosts
//!   that observe a world insert it; without it a script's call does nothing (a packaged
//!   game has none).
//! - [`lines`]: shapes as camera-facing ribbons (`crate::ribbon`) that the renderer draws
//!   through the world quad pass. Text is not built here (it needs the screen); callers
//!   read the `Shape::Text` entries.
//!
//! Ownership: a [`DebugList`] owns its shapes; layers borrow the world and append. The
//! registry stores plain function pointers (no boxes).

use crate::builtin::{Position, SimClock};
use crate::ribbon::{self, Ribbon};
use crate::scene::{SceneId, SceneName};
use crate::spatial::{Camera, DirectionalLight, PointLight, QuadVertex, SpotLight, Transform};
use crate::vmath::{add, cross, len, norm, qrot, scale, sub};
use bevy_ecs::prelude::*;

/// The most shapes one collection holds.
pub const MAX_SHAPES: usize = 20_000;
/// The most shapes scripts keep at once.
pub const MAX_SCRIPT_SHAPES: usize = 4096;
/// The longest a script shape lives, in ticks.
pub const MAX_FRAMES: u64 = 36_000;
/// The longest text kept, in characters.
pub const MAX_TEXT: usize = 48;
/// Name of the layer of script shapes.
pub const SCRIPT_LAYER: &str = "script";
/// Most entities one of the core layers draws.
const MAX_ENTITIES: usize = 512;
/// A ribbon is this wide per meter of distance to the eye: about two pixels at 640x360.
const PIXEL: f32 = 0.006;
/// Shapes are drawn this fraction of the eye distance closer than they are, so a shape that
/// lies on a surface (a collider of a model) is not hidden by it.
const BIAS: f32 = 0.01;

/// Colours (linear RGBA) the layers use.
pub mod colors {
    pub const WHITE: [f32; 4] = [0.9, 0.9, 0.9, 1.0];
    pub const GREEN: [f32; 4] = [0.1, 0.9, 0.2, 1.0];
    pub const CYAN: [f32; 4] = [0.0, 0.8, 0.9, 1.0];
    pub const YELLOW: [f32; 4] = [0.95, 0.85, 0.1, 1.0];
    pub const ORANGE: [f32; 4] = [1.0, 0.45, 0.05, 1.0];
    pub const RED: [f32; 4] = [0.95, 0.1, 0.1, 1.0];
    pub const MAGENTA: [f32; 4] = [0.9, 0.2, 0.8, 1.0];
}

/// One shape at world points (meters).
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Line {
        a: [f32; 3],
        b: [f32; 3],
    },
    /// A box of half sizes `half` turned by the unit quaternion `rot` (x, y, z, w).
    Box {
        center: [f32; 3],
        half: [f32; 3],
        rot: [f32; 4],
    },
    Sphere {
        center: [f32; 3],
        radius: f32,
    },
    /// `a` and `b` are the centres of the two end caps.
    Capsule {
        a: [f32; 3],
        b: [f32; 3],
        radius: f32,
    },
    Arrow {
        from: [f32; 3],
        to: [f32; 3],
    },
    /// A label at a world point, drawn in screen pixels.
    Text {
        at: [f32; 3],
        text: String,
    },
}

/// A shape and its colour (linear RGBA).
#[derive(Debug, Clone, PartialEq)]
pub struct DebugShape {
    pub shape: Shape,
    pub color: [f32; 4],
}

/// What layers fill: bounded, in the order they were added.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DebugList {
    pub shapes: Vec<DebugShape>,
    /// Shapes refused after [`MAX_SHAPES`].
    pub dropped: usize,
}

impl DebugList {
    /// Adds a shape (or counts it as dropped when the list is full).
    pub fn add(&mut self, shape: Shape, color: [f32; 4]) {
        if self.shapes.len() >= MAX_SHAPES {
            self.dropped += 1;
        } else {
            self.shapes.push(DebugShape { shape, color });
        }
    }
    pub fn line(&mut self, a: [f32; 3], b: [f32; 3], color: [f32; 4]) {
        self.add(Shape::Line { a, b }, color);
    }
    pub fn boxed(&mut self, center: [f32; 3], half: [f32; 3], rot: [f32; 4], color: [f32; 4]) {
        self.add(Shape::Box { center, half, rot }, color);
    }
    pub fn sphere(&mut self, center: [f32; 3], radius: f32, color: [f32; 4]) {
        self.add(Shape::Sphere { center, radius }, color);
    }
    pub fn capsule(&mut self, a: [f32; 3], b: [f32; 3], radius: f32, color: [f32; 4]) {
        self.add(Shape::Capsule { a, b, radius }, color);
    }
    pub fn arrow(&mut self, from: [f32; 3], to: [f32; 3], color: [f32; 4]) {
        self.add(Shape::Arrow { from, to }, color);
    }
    pub fn text(&mut self, at: [f32; 3], text: &str, color: [f32; 4]) {
        let text: String = text.chars().take(MAX_TEXT).collect();
        self.add(Shape::Text { at, text }, color);
    }
}

/// A layer: reads the world, appends shapes. Never changes the world.
pub type LayerFn = fn(&World, &mut DebugList);

#[derive(Clone, Copy)]
struct Layer {
    name: &'static str,
    about: &'static str,
    draw: LayerFn,
}

/// The layers modules registered in `Module::init`. Not simulation state.
#[derive(Resource, Default, Clone)]
pub struct DebugLayers(Vec<Layer>);

impl DebugLayers {
    /// Adds a layer to the world's registry (once per name).
    pub fn add(world: &mut World, name: &'static str, about: &'static str, draw: LayerFn) {
        let mut layers = world.get_resource_or_insert_with(DebugLayers::default);
        if !layers.0.iter().any(|l| l.name == name) {
            layers.0.push(Layer { name, about, draw });
        }
    }
}

/// The registered layers, by name, with what each shows (the layer of script shapes last).
pub fn layers(world: &World) -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<_> = world
        .get_resource::<DebugLayers>()
        .map(|l| l.0.iter().map(|l| (l.name, l.about)).collect())
        .unwrap_or_default();
    v.sort_unstable_by_key(|l| l.0);
    v.push((SCRIPT_LAYER, "shapes scripts asked for with engine.debug.*"));
    v
}

/// Shapes scripts ask for, with the tick each stops showing. Bounded; the oldest go first.
#[derive(Resource, Default, Debug, Clone)]
pub struct DebugShapes {
    items: Vec<(DebugShape, u64)>,
}

impl DebugShapes {
    /// Keeps `shape` for `frames` ticks (at least one) counted from `now`. A script that
    /// draws every tick passes 1 and sees the shape after that tick.
    pub fn push(&mut self, now: u64, frames: u64, shape: DebugShape) {
        self.items.retain(|(_, until)| *until >= now);
        if self.items.len() >= MAX_SCRIPT_SHAPES {
            self.items.remove(0);
        }
        self.items.push((shape, now + frames.clamp(1, MAX_FRAMES)));
    }
    /// How many shapes are kept (some may have expired).
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Fills a list from the named layers (the layer of script shapes is [`SCRIPT_LAYER`]). A
/// name nobody registered is an error that lists the known ones. Names repeat harmlessly.
pub fn collect(world: &World, names: &[String]) -> Result<DebugList, String> {
    let known = layers(world);
    let mut list = DebugList::default();
    let mut done: Vec<&str> = Vec::new();
    for n in names {
        if done.contains(&n.as_str()) {
            continue;
        }
        done.push(n);
        if n == SCRIPT_LAYER {
            let now = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
            if let Some(s) = world.get_resource::<DebugShapes>() {
                for (shape, until) in &s.items {
                    if *until >= now {
                        list.add(shape.shape.clone(), shape.color);
                    }
                }
            }
            continue;
        }
        let Some(layer) = world
            .get_resource::<DebugLayers>()
            .and_then(|l| l.0.iter().find(|l| l.name == n))
        else {
            let list: Vec<&str> = known.iter().map(|k| k.0).collect();
            return Err(format!("no debug layer `{n}`; known: {}", list.join(", ")));
        };
        (layer.draw)(world, &mut list);
    }
    Ok(list)
}

/// Registers the layers of the core: `names`, `ids`, `cameras`, `lights`, `bounds`.
/// Call once per world (a host that observes it does).
pub fn install(world: &mut World) {
    DebugLayers::add(world, "names", "the name of each named entity", names_layer);
    DebugLayers::add(world, "ids", "the scene id of each entity", ids_layer);
    DebugLayers::add(
        world,
        "cameras",
        "each camera: a box and an arrow along its view",
        cameras_layer,
    );
    DebugLayers::add(
        world,
        "lights",
        "each light: its range, its direction",
        lights_layer,
    );
    DebugLayers::add(
        world,
        "bounds",
        "each entity's transform box (its scale, not its model's size)",
        bounds_layer,
    );
}

/// Where an entity is: its `Position` if it has one, else its `Transform`.
fn at(t: Option<&Transform>, p: Option<&Position>) -> [f32; 3] {
    p.map_or_else(
        || t.map_or([0.0; 3], |t| [t.translation.x, t.translation.y, t.translation.z]),
        |p| [p.x, p.y, p.z],
    )
}

type Placed<'a> = (
    &'a SceneId,
    Option<&'a SceneName>,
    Option<&'a Transform>,
    Option<&'a Position>,
);

/// Entities with a place, by scene id, at most [`MAX_ENTITIES`].
fn placed(world: &World) -> Vec<Placed<'_>> {
    let Some(mut q) = world.try_query_filtered::<Placed<'_>, Without<crate::active::Off>>() else {
        return Vec::new();
    };
    let mut v: Vec<_> = q.iter(world).filter(|e| e.2.is_some() || e.3.is_some()).collect();
    v.sort_by_key(|e| e.0.0);
    v.truncate(MAX_ENTITIES);
    v
}

fn ids_layer(world: &World, out: &mut DebugList) {
    for (id, _, t, p) in placed(world) {
        out.text(at(t, p), &id.0.to_string(), colors::YELLOW);
    }
}

fn names_layer(world: &World, out: &mut DebugList) {
    for (_, name, t, p) in placed(world) {
        if let Some(n) = name {
            out.text(at(t, p), &n.0, colors::CYAN);
        }
    }
}

fn bounds_layer(world: &World, out: &mut DebugList) {
    for (_, _, t, p) in placed(world) {
        let Some(t) = t else { continue };
        let half = [t.scale.x * 0.5, t.scale.y * 0.5, t.scale.z * 0.5];
        out.boxed(
            at(Some(t), p),
            half,
            [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
            colors::WHITE,
        );
    }
}

fn cameras_layer(world: &World, out: &mut DebugList) {
    let Some(mut q) =
        world.try_query_filtered::<(&SceneId, &Camera, &Transform), Without<crate::active::Off>>()
    else {
        return;
    };
    let mut v: Vec<_> = q.iter(world).collect();
    v.sort_by_key(|e| e.0.0);
    for (_, _, t) in v.into_iter().take(MAX_ENTITIES) {
        let q = [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w];
        let c = [t.translation.x, t.translation.y, t.translation.z];
        out.boxed(c, [0.2, 0.15, 0.25], q, colors::MAGENTA);
        // A camera looks along its -Z.
        out.arrow(c, add(c, qrot(q, [0.0, 0.0, -1.5])), colors::MAGENTA);
    }
}

fn lights_layer(world: &World, out: &mut DebugList) {
    if let Some(mut q) =
        world.try_query_filtered::<(&SceneId, &PointLight, &Transform), Without<crate::active::Off>>()
    {
        let mut v: Vec<_> = q.iter(world).collect();
        v.sort_by_key(|e| e.0.0);
        for (_, l, t) in v.into_iter().take(MAX_ENTITIES) {
            out.sphere(
                [t.translation.x, t.translation.y, t.translation.z],
                l.range,
                colors::YELLOW,
            );
        }
    }
    if let Some(mut q) =
        world.try_query_filtered::<(&SceneId, &SpotLight, &Transform), Without<crate::active::Off>>()
    {
        let mut v: Vec<_> = q.iter(world).collect();
        v.sort_by_key(|e| e.0.0);
        for (_, l, t) in v.into_iter().take(MAX_ENTITIES) {
            let c = [t.translation.x, t.translation.y, t.translation.z];
            if let Some(d) = norm([l.direction.x, l.direction.y, l.direction.z]) {
                out.arrow(c, add(c, scale(d, l.range)), colors::YELLOW);
            }
        }
    }
    if let Some(mut q) =
        world.try_query_filtered::<(&SceneId, &DirectionalLight, &Transform), Without<crate::active::Off>>()
    {
        let mut v: Vec<_> = q.iter(world).collect();
        v.sort_by_key(|e| e.0.0);
        for (_, l, t) in v.into_iter().take(MAX_ENTITIES) {
            let c = [t.translation.x, t.translation.y, t.translation.z];
            if let Some(d) = norm([l.direction.x, l.direction.y, l.direction.z]) {
                out.arrow(c, add(c, scale(d, 3.0)), colors::YELLOW);
            }
        }
    }
}

// ---- drawing -------------------------------------------------------------------------

/// A polyline and whether its last point joins the first.
type Poly = (Vec<[f32; 3]>, bool);

/// A circle of `r` around `c` in the plane spanned by the unit vectors `u` and `v`.
fn circle(c: [f32; 3], u: [f32; 3], v: [f32; 3], r: f32, n: usize, out: &mut Vec<Poly>) {
    let mut pts = Vec::with_capacity(n);
    for i in 0..n {
        let a = i as f32 / n as f32 * core::f32::consts::TAU;
        pts.push(add(
            c,
            add(scale(u, r * libm::cosf(a)), scale(v, r * libm::sinf(a))),
        ));
    }
    out.push((pts, true));
}

/// Two unit vectors across `d` (which need not be unit).
fn across(d: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let d = norm(d).unwrap_or([0.0, 1.0, 0.0]);
    let helper = if d[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = norm(cross(d, helper)).unwrap_or([1.0, 0.0, 0.0]);
    let v = norm(cross(d, u)).unwrap_or([0.0, 0.0, 1.0]);
    (u, v)
}

/// The polylines of one shape (text has none).
fn polylines(shape: &Shape, out: &mut Vec<Poly>) {
    match shape {
        Shape::Line { a, b } => out.push((vec![*a, *b], false)),
        Shape::Box { center, half, rot } => {
            let c = |sx: f32, sy: f32, sz: f32| {
                add(*center, qrot(*rot, [half[0] * sx, half[1] * sy, half[2] * sz]))
            };
            let low = [
                c(-1.0, -1.0, -1.0),
                c(1.0, -1.0, -1.0),
                c(1.0, -1.0, 1.0),
                c(-1.0, -1.0, 1.0),
            ];
            let high = [
                c(-1.0, 1.0, -1.0),
                c(1.0, 1.0, -1.0),
                c(1.0, 1.0, 1.0),
                c(-1.0, 1.0, 1.0),
            ];
            out.push((low.to_vec(), true));
            out.push((high.to_vec(), true));
            for i in 0..4 {
                out.push((vec![low[i], high[i]], false));
            }
        }
        Shape::Sphere { center, radius } => {
            const N: usize = 24;
            circle(*center, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], *radius, N, out);
            circle(*center, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], *radius, N, out);
            circle(*center, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], *radius, N, out);
        }
        Shape::Capsule { a, b, radius } => {
            let axis = sub(*b, *a);
            let (u, v) = across(axis);
            let dir = norm(axis).unwrap_or([0.0, 1.0, 0.0]);
            circle(*a, u, v, *radius, 16, out);
            circle(*b, u, v, *radius, 16, out);
            for s in [u, v, scale(u, -1.0), scale(v, -1.0)] {
                out.push((
                    vec![add(*a, scale(s, *radius)), add(*b, scale(s, *radius))],
                    false,
                ));
            }
            // Half circles that round the two ends, in the two planes that hold the axis.
            for (end, sign) in [(*b, 1.0f32), (*a, -1.0f32)] {
                for side in [u, v] {
                    let mut arc = Vec::with_capacity(9);
                    for i in 0..=8 {
                        let t = i as f32 / 8.0 * core::f32::consts::PI;
                        arc.push(add(
                            end,
                            add(
                                scale(side, *radius * libm::cosf(t)),
                                scale(dir, sign * *radius * libm::sinf(t)),
                            ),
                        ));
                    }
                    out.push((arc, false));
                }
            }
        }
        Shape::Arrow { from, to } => {
            out.push((vec![*from, *to], false));
            let d = sub(*to, *from);
            let l = len(d);
            if l > 1.0e-5 {
                let (u, _) = across(d);
                let dir = scale(d, 1.0 / l);
                let head = (l * 0.2).min(0.5);
                let base = sub(*to, scale(dir, head));
                for s in [1.0f32, -1.0] {
                    out.push((vec![*to, add(base, scale(u, head * 0.5 * s))], false));
                }
            }
        }
        Shape::Text { .. } => {}
    }
}

/// The ribbons for every shape of `list` (not its text), seen from `eye`: four vertices a
/// quad, ready for `WorldQuads` with the image `builtin:white`. Width grows with the
/// distance so a line is about two pixels wide.
pub fn lines(list: &DebugList, eye: [f32; 3]) -> Vec<QuadVertex> {
    let mut out = Vec::new();
    let mut polys: Vec<Poly> = Vec::new();
    for s in &list.shapes {
        polys.clear();
        polylines(&s.shape, &mut polys);
        for (pts, closed) in polys.iter_mut() {
            let Some(&first) = pts.first() else { continue };
            let dist = len(sub(first, eye)).max(0.05);
            // Pulled toward the eye: see BIAS.
            let pull = scale(norm(sub(eye, first)).unwrap_or([0.0; 3]), dist * BIAS);
            for p in pts.iter_mut() {
                *p = add(*p, pull);
            }
            ribbon::ribbon(
                eye,
                &Ribbon {
                    points: pts,
                    width: dist * PIXEL,
                    closed: *closed,
                    start: s.color,
                    end: s.color,
                },
                &mut out,
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_shape_lives_for_its_frames_and_is_bounded() {
        let mut s = DebugShapes::default();
        let shape = DebugShape {
            shape: Shape::Line {
                a: [0.0; 3],
                b: [1.0, 0.0, 0.0],
            },
            color: colors::RED,
        };
        s.push(10, 1, shape.clone());
        assert_eq!(s.items[0].1, 11);
        for i in 0..(MAX_SCRIPT_SHAPES as u64 + 50) {
            s.push(10, 5000, shape.clone());
            assert!(s.len() <= MAX_SCRIPT_SHAPES, "{i}");
        }
        // Expired ones go on the next push.
        s.push(20_000, 1, shape);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn an_unknown_layer_names_the_known_ones() {
        let mut w = World::new();
        install(&mut w);
        let e = collect(&w, &["colliders".into()]).unwrap_err();
        assert!(
            e.contains("no debug layer `colliders`") && e.contains("names"),
            "{e}"
        );
        assert!(collect(&w, &["ids".into(), "ids".into()]).is_ok());
    }

    #[test]
    fn shapes_become_ribbons_and_the_list_is_bounded() {
        let mut list = DebugList::default();
        list.boxed([0.0; 3], [1.0; 3], [0.0, 0.0, 0.0, 1.0], colors::GREEN);
        list.sphere([0.0; 3], 1.0, colors::GREEN);
        list.capsule([0.0, 0.0, 0.0], [0.0, 2.0, 0.0], 0.5, colors::GREEN);
        list.arrow([0.0; 3], [0.0, 0.0, 2.0], colors::GREEN);
        list.text([0.0; 3], &"x".repeat(100), colors::GREEN);
        assert!(matches!(&list.shapes[4].shape, Shape::Text { text, .. } if text.len() == MAX_TEXT));
        let v = lines(&list, [0.0, 0.0, 10.0]);
        assert!(v.len() > 100 && v.len().is_multiple_of(4), "{}", v.len());
        for _ in 0..MAX_SHAPES + 5 {
            list.line([0.0; 3], [1.0; 3], colors::RED);
        }
        assert_eq!(list.shapes.len(), MAX_SHAPES);
        assert_eq!(list.dropped, 10);
    }
}

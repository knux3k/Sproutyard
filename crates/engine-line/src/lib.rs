//! Lines and trails (package FRM-4, decision 0415).
//!
//! - [`Line`]: a polyline through points in the entity's space, drawn as a ribbon that turns
//!   to face the camera. Lasers, aim guides, ropes (point it at a joint's two bodies), outlines.
//! - [`LineBetween`]: the same ribbon between two other entities, following them each frame.
//! - [`Trail`]: the recent path of its own entity. A system in `Stage::Effects` appends the
//!   entity's place each tick and drops points older than `seconds`, so the points are
//!   simulation state: they are saved, restored and hashed, and a screenshot at a tick draws
//!   the same trail every time.
//!
//! Drawing goes through the quad draw hook (`QuadDrawHooks`, no new render pass): ribbons are
//! alpha blended and depth tested like the world panels, built by
//! `engine_core::ribbon::ribbon`, which a debug-shape drawer can share. Nothing here is
//! built when a scene has none of the three components.
//!
//! Ownership: the components own their point lists. The draw hook borrows the world, copies
//! each line's points into world space in a short-lived `Vec` and appends vertices to the
//! frame's quad list; nothing is kept between frames.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::builtin::{FixedStep, Position, SceneRef};
use engine_core::ribbon::{self, MAX_POINTS, Ribbon};
use engine_core::scene::SceneId;
use engine_core::spatial::{Color, QuadContext, QuadDrawHooks, Transform, Vec3, WorldQuads};
use engine_core::vmath;
use engine_core::{Diagnostic, Errors, Module, Registry, Result};

/// Stable error codes.
pub mod codes {
    /// A `Line`, `LineBetween` or `Trail` that cannot be drawn: too many points, a width or
    /// time that is not a number or is out of range.
    pub const LINE: &str = "line.line";
}

/// The image every ribbon samples: white, so the signed-distance quad pass draws a solid.
const IMAGE: &str = "builtin:white";
/// Longest time a trail may keep, in seconds.
pub const MAX_TRAIL_SECONDS: f32 = 30.0;
/// The most points a trail keeps whatever the tick rate (so a very short tick cannot grow it).
pub const MAX_TRAIL_POINTS: usize = 2048;

/// A polyline on this entity: `points` are in the entity's own space (its `Transform`, or
/// `Position` when it has one, but not its parents'). `width` is in meters, seen face on from
/// any direction. The colour runs from `color` at the first point to `end_color` at the last,
/// by distance. Fewer than two distinct points draw nothing.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Line {
    pub points: Vec<Vec3>,
    pub width: f32,
    pub color: Color,
    pub end_color: Color,
    /// The last point joins the first.
    pub closed: bool,
}

/// A straight ribbon from the entity `a` to the entity `b`, drawn from where they are now (a
/// laser between two turrets, a rope between two bodies, a tether). Nothing is drawn while
/// either entity is missing or off.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct LineBetween {
    pub a: SceneRef,
    pub b: SceneRef,
    pub width: f32,
    /// At `a`.
    pub color: Color,
    /// At `b`.
    pub end_color: Color,
}

/// The recent path of this entity, drawn as a ribbon that fades from `color` at the entity to
/// `end_color` at its oldest point. Each tick the entity's place is appended to `points`
/// (world space, oldest first) and points older than `seconds` are dropped, so the list holds
/// at most `seconds` times the tick rate plus one points (and never more than
/// [`MAX_TRAIL_POINTS`]). Write `points` as `[]` in a scene; clearing it restarts the trail.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Trail {
    /// How long a point stays, 0 to [`MAX_TRAIL_SECONDS`].
    pub seconds: f32,
    pub width: f32,
    pub color: Color,
    pub end_color: Color,
    /// Written by the module.
    pub points: Vec<Vec3>,
}

pub struct LineModule;

impl Module for LineModule {
    fn name(&self) -> &'static str {
        "line"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Line>();
        r.register_component::<LineBetween>();
        r.register_component::<Trail>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // After the tick's movement, so the trail holds where the entity ended up.
        schedule.add_systems(trail_record.in_set(engine_core::sets::EffectsSet::Line));
    }

    fn init(&self, world: &mut World) -> Result<()> {
        QuadDrawHooks::add(world, line_hook);
        let errors = check(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    fn edited(&self, world: &mut World, _ids: &[u64]) -> Result<()> {
        let errors = check(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }
}

fn bad_width(w: f32) -> bool {
    !w.is_finite() || !(0.0..=1000.0).contains(&w)
}

/// A diagnostic per line, link or trail that cannot be drawn.
fn check(world: &mut World) -> Vec<Diagnostic> {
    let mut errors = Vec::new();
    let mut fail = |id: Option<&SceneId>, component: &str, field: &str, msg: String, fix: &str| {
        let mut d = Diagnostic::error(codes::LINE, msg)
            .component(component)
            .field(field)
            .fix(fix);
        if let Some(id) = id {
            d = d.entity(id.0);
        }
        errors.push(d);
    };
    let mut q = world.query::<(Option<&SceneId>, &Line)>();
    for (id, l) in q.iter(world) {
        if l.points.len() > MAX_POINTS {
            fail(
                id,
                "Line",
                "points",
                format!("{} points; the most is {MAX_POINTS}", l.points.len()),
                "split it into several lines",
            );
        }
        if bad_width(l.width) {
            fail(
                id,
                "Line",
                "width",
                format!("width {} is not between 0 and 1000", l.width),
                "give a width in meters",
            );
        }
    }
    let mut q = world.query::<(Option<&SceneId>, &LineBetween)>();
    for (id, l) in q.iter(world) {
        if bad_width(l.width) {
            fail(
                id,
                "LineBetween",
                "width",
                format!("width {} is not between 0 and 1000", l.width),
                "give a width in meters",
            );
        }
    }
    let mut q = world.query::<(Option<&SceneId>, &Trail)>();
    for (id, t) in q.iter(world) {
        if !t.seconds.is_finite() || !(0.0..=MAX_TRAIL_SECONDS).contains(&t.seconds) {
            fail(
                id,
                "Trail",
                "seconds",
                format!("seconds {} is not between 0 and {MAX_TRAIL_SECONDS}", t.seconds),
                "give seconds from 0 to 30",
            );
        }
        if bad_width(t.width) {
            fail(
                id,
                "Trail",
                "width",
                format!("width {} is not between 0 and 1000", t.width),
                "give a width in meters",
            );
        }
    }
    errors
}

fn rgba(c: &Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

fn arr(v: &Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Where an entity is: its `Position` if it has one, else its `Transform`.
fn place(t: Option<&Transform>, p: Option<&Position>) -> ([f32; 3], [f32; 4], [f32; 3]) {
    let t = t.copied().unwrap_or_default();
    let at = p.map_or(arr(&t.translation), |p| [p.x, p.y, p.z]);
    (
        at,
        [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
        arr(&t.scale),
    )
}

/// An entity's own-space point in world space.
fn to_world(at: &([f32; 3], [f32; 4], [f32; 3]), p: &Vec3) -> [f32; 3] {
    let (t, q, k) = at;
    vmath::add(*t, vmath::qrot(*q, [p.x * k[0], p.y * k[1], p.z * k[2]]))
}

/// Records each trail's place for this tick and drops what is older than its `seconds`.
/// The trail and where its entity is.
type Recording = (
    &'static mut Trail,
    Option<&'static Transform>,
    Option<&'static Position>,
);

fn trail_record(step: Option<Res<FixedStep>>, mut trails: Query<Recording, Without<Off>>) {
    let dt = step.map_or(engine_core::builtin::DEFAULT_DT, |s| s.dt);
    for (mut trail, t, p) in &mut trails {
        if !trail.seconds.is_finite() || trail.seconds <= 0.0 || dt <= 0.0 || dt.is_nan() {
            if !trail.points.is_empty() {
                trail.points.clear();
            }
            continue;
        }
        // Whole ticks the trail spans; one more point than ticks, so it spans `seconds`.
        let keep = ((trail.seconds / dt).ceil() as usize + 1).min(MAX_TRAIL_POINTS);
        let (at, _, _) = place(t, p);
        trail.points.push(Vec3::new(at[0], at[1], at[2]));
        if trail.points.len() > keep {
            let extra = trail.points.len() - keep;
            trail.points.drain(..extra);
        }
    }
}

/// The quad draw hook (public for the budget test): every line, link and trail as ribbons facing the camera the frame is drawn from.
pub fn line_hook(world: &World, ctx: &QuadContext, out: &mut Vec<WorldQuads>) {
    let eye = ctx.eye;
    let mut quads = WorldQuads {
        image: IMAGE.to_string(),
        vertices: Vec::new(),
    };
    let mut scratch: Vec<[f32; 3]> = Vec::new();
    // Entities by scene id, so a draw is in the same order every frame.
    if let Some(mut q) =
        world.try_query_filtered::<(&SceneId, &Line, Option<&Transform>, Option<&Position>), Without<Off>>()
    {
        let mut lines: Vec<_> = q.iter(world).collect();
        lines.sort_by_key(|l| l.0.0);
        for (_, line, t, p) in lines {
            let at = place(t, p);
            scratch.clear();
            scratch.extend(line.points.iter().take(MAX_POINTS).map(|v| to_world(&at, v)));
            ribbon::ribbon(
                eye,
                &Ribbon {
                    points: &scratch,
                    width: line.width,
                    closed: line.closed,
                    start: rgba(&line.color),
                    end: rgba(&line.end_color),
                },
                &mut quads.vertices,
            );
        }
    }
    if let Some(mut q) = world.try_query_filtered::<(&SceneId, &LineBetween), Without<Off>>() {
        let mut links: Vec<_> = q.iter(world).collect();
        links.sort_by_key(|l| l.0.0);
        if !links.is_empty() {
            let ends = ends_of(world, links.iter().flat_map(|(_, l)| [l.a.0, l.b.0]));
            for (_, link) in links {
                let (Some(a), Some(b)) = (find(&ends, link.a.0), find(&ends, link.b.0)) else {
                    continue;
                };
                ribbon::ribbon(
                    eye,
                    &Ribbon {
                        points: &[a, b],
                        width: link.width,
                        closed: false,
                        start: rgba(&link.color),
                        end: rgba(&link.end_color),
                    },
                    &mut quads.vertices,
                );
            }
        }
    }
    if let Some(mut q) = world.try_query_filtered::<(&SceneId, &Trail), Without<Off>>() {
        let mut trails: Vec<_> = q.iter(world).collect();
        trails.sort_by_key(|l| l.0.0);
        for (_, trail) in trails {
            scratch.clear();
            // Newest first: `color` is at the entity.
            scratch.extend(trail.points.iter().rev().take(MAX_TRAIL_POINTS).map(arr));
            ribbon::ribbon(
                eye,
                &Ribbon {
                    points: &scratch,
                    width: trail.width,
                    closed: false,
                    start: rgba(&trail.color),
                    end: rgba(&trail.end_color),
                },
                &mut quads.vertices,
            );
        }
    }
    if !quads.vertices.is_empty() {
        out.push(quads);
    }
}

/// The places of the entities with these scene ids, sorted by id (those that exist and are on).
fn ends_of(world: &World, ids: impl Iterator<Item = u64>) -> Vec<(u64, [f32; 3])> {
    let mut wanted: Vec<u64> = ids.collect();
    wanted.sort_unstable();
    wanted.dedup();
    let mut found = Vec::new();
    if let Some(mut q) =
        world.try_query_filtered::<(&SceneId, Option<&Transform>, Option<&Position>), Without<Off>>()
    {
        for (id, t, p) in q.iter(world) {
            if wanted.binary_search(&id.0).is_ok() {
                found.push((id.0, place(t, p).0));
            }
        }
    }
    found.sort_by_key(|f| f.0);
    found
}

fn find(ends: &[(u64, [f32; 3])], id: u64) -> Option<[f32; 3]> {
    ends.binary_search_by_key(&id, |e| e.0).ok().map(|i| ends[i].1)
}

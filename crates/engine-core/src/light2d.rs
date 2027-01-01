//! Lights and shadows in 2D (decisions 0444 and 0445, package TWO-3). All opt-in and all
//! presentation: no system reads them, so they never change what a tick computes.
//!
//! - [`Darkness2d`] (resource): turns 2D lighting on. Sprites and sprite batches (tile maps)
//!   on layers up to `top_layer` are drawn darkened to `ambient`, and every [`Light2d`] adds
//!   its colour over them. Without the resource the sprite pass draws exactly as before.
//! - [`Light2d`] (component): a round light at the entity's position in the XY plane.
//! - [`Occluder2d`] (component): an outline in the entity's XY plane that casts shadows from
//!   lights with `shadows` on. Solid tile map cells cast shadows too, through the module hook
//!   [`Occluder2dHooks`] (the renderer does not learn about tile maps).
//! - [`SpriteNormal`] (component): a normal map for the sprite's image, so lights shade its
//!   relief.
//!
//! Ownership: the components hold only their own small values. Modules keep their outlines
//! as shared slices (`Arc<[Segment2d]>`) and hand a reference count to each frame.

use crate::spatial::{Color, Vec2};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// Most points in one [`Occluder2d`] outline.
pub const MAX_OUTLINE_POINTS: usize = 64;

/// Turns on 2D lighting of the sprite pass (decision 0444). Presentation only.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Darkness2d {
    /// Light every lit sprite gets where no `Light2d` reaches (linear RGB; `a` is unused).
    /// `{0, 0, 0}` is full darkness, `{1, 1, 1}` the plain look before lights are added.
    pub ambient: Color,
    /// Sprites and sprite batches on layers above this one are drawn plain (a world-space
    /// sign, a cursor). Use a large number to light every layer.
    pub top_layer: i32,
    /// How far, in world units, light goes into an occluder past the edge it first meets, so
    /// the lit face of a wall shows; 0 leaves every occluder dark inside.
    pub edge_light: f32,
}

/// A round 2D light at the entity's position (decision 0444). It adds `color * intensity`
/// times `(1 - d / radius) ^ falloff` at distance `d` in the XY plane, and nothing from
/// `radius` on. With `shadows`, solid tiles and `Occluder2d` outlines block it. Presentation
/// only.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Light2d {
    pub color: Color,
    pub intensity: f32,
    /// World units; above 0.
    pub radius: f32,
    /// 1 fades in a straight line, 2 softer near the edge; above 0.
    pub falloff: f32,
    pub shadows: bool,
}

/// An outline that blocks [`Light2d`]s with shadows on (decision 0445): points in the
/// entity's local XY plane, joined in order; with `closed` the last point joins the first.
/// Two points make a single wall segment. Presentation only.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Occluder2d {
    pub points: Vec<Vec2>,
    pub closed: bool,
}

/// A normal map for the sprite's image (decision 0444): the same size and layout as the
/// image (so atlas regions and animation frames match), green up. Read only under
/// [`Darkness2d`]. Presentation only.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SpriteNormal {
    pub image: String,
}

/// One edge of an occluder in world space: `[x0, y0, x1, y1]`.
pub type Segment2d = [f32; 4];

/// A function that adds occluder edges in world space for the current world (decision
/// 0445); each slice is shared, so a module keeps it until its source changes.
pub type Occluder2dHook = fn(&World, &mut Vec<std::sync::Arc<[Segment2d]>>);

/// Occluder hooks registered by modules in `Module::init`. Not simulation state.
#[derive(Resource, Default, Clone)]
pub struct Occluder2dHooks(pub Vec<Occluder2dHook>);

impl Occluder2dHooks {
    /// Adds `hook` to the world's hooks (once).
    pub fn add(world: &mut World, hook: Occluder2dHook) {
        let mut hooks = world.get_resource_or_insert_with(Occluder2dHooks::default);
        if !hooks.0.iter().any(|h| std::ptr::fn_addr_eq(*h, hook)) {
            hooks.0.push(hook);
        }
    }
}

/// Refuses a light without a size or with numbers that are not finite.
pub fn check_light(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(l) = value.downcast_mut::<Light2d>() else {
        return Err("a value of another type was given for `Light2d`".to_string());
    };
    if !(l.radius.is_finite() && l.radius > 0.0) {
        return Err(format!(
            "`Light2d` radius is {}; give world units above 0",
            l.radius
        ));
    }
    if !(l.falloff.is_finite() && l.falloff > 0.0) {
        return Err(format!(
            "`Light2d` falloff is {}; give a number above 0 (1 straight, 2 soft)",
            l.falloff
        ));
    }
    if !(l.intensity.is_finite() && l.intensity >= 0.0) {
        return Err(format!(
            "`Light2d` intensity is {}; give a number of 0 or more",
            l.intensity
        ));
    }
    Ok(())
}

/// Refuses an outline of fewer than 2 or more than [`MAX_OUTLINE_POINTS`] points, or with a
/// point that is not finite.
pub fn check_occluder(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(o) = value.downcast_mut::<Occluder2d>() else {
        return Err("a value of another type was given for `Occluder2d`".to_string());
    };
    if o.points.len() < 2 || o.points.len() > MAX_OUTLINE_POINTS {
        return Err(format!(
            "`Occluder2d` has {} points; give 2 to {MAX_OUTLINE_POINTS}",
            o.points.len()
        ));
    }
    if o.points.iter().any(|p| !(p.x.is_finite() && p.y.is_finite())) {
        return Err("`Occluder2d` has a point that is not a finite number".to_string());
    }
    Ok(())
}

/// Refuses a darkness level that is not finite or below 0.
pub fn check_darkness(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(d) = value.downcast_mut::<Darkness2d>() else {
        return Err("a value of another type was given for `Darkness2d`".to_string());
    };
    let a = d.ambient;
    if [a.r, a.g, a.b].iter().any(|c| !(c.is_finite() && *c >= 0.0)) {
        return Err("`Darkness2d` ambient needs r, g and b of 0 or more".to_string());
    }
    if !(d.edge_light.is_finite() && d.edge_light >= 0.0) {
        return Err(format!(
            "`Darkness2d` edge_light is {}; give world units of 0 or more",
            d.edge_light
        ));
    }
    Ok(())
}

impl Occluder2d {
    /// The outline's edges after `to_world` (local XY to world XY).
    pub fn segments(&self, to_world: impl Fn(f32, f32) -> [f32; 2], out: &mut Vec<Segment2d>) {
        let n = self.points.len();
        if n < 2 {
            return;
        }
        let edges = if self.closed && n > 2 { n } else { n - 1 };
        for i in 0..edges {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            let (p, q) = (to_world(a.x, a.y), to_world(b.x, b.y));
            out.push([p[0], p[1], q[0], q[1]]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_outline_joins_the_last_point() {
        let o = Occluder2d {
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 1.0, y: 0.0 },
                Vec2 { x: 1.0, y: 1.0 },
            ],
            closed: true,
        };
        let mut out = Vec::new();
        o.segments(|x, y| [x + 10.0, y], &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(out[2], [11.0, 1.0, 10.0, 0.0]);
        let open = Occluder2d { closed: false, ..o };
        out.clear();
        open.segments(|x, y| [x, y], &mut out);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn checks_refuse_bad_values() {
        let mut l = Light2d {
            color: Color::default(),
            intensity: 1.0,
            radius: 0.0,
            falloff: 1.0,
            shadows: true,
        };
        assert!(check_light(&mut l).is_err());
        l.radius = 3.0;
        assert!(check_light(&mut l).is_ok());
        let mut o = Occluder2d {
            points: vec![Vec2::default()],
            closed: false,
        };
        assert!(check_occluder(&mut o).is_err());
    }

    #[test]
    fn a_hook_is_added_once_and_a_half_finite_point_is_refused() {
        fn hook(_: &World, _: &mut Vec<std::sync::Arc<[Segment2d]>>) {}
        let mut world = World::new();
        Occluder2dHooks::add(&mut world, hook);
        Occluder2dHooks::add(&mut world, hook);
        assert_eq!(world.resource::<Occluder2dHooks>().0.len(), 1);
        let mut o = Occluder2d {
            points: vec![Default::default(); 2],
            ..Default::default()
        };
        assert!(check_occluder(&mut o).is_ok());
        o.points[1].x = f32::NAN;
        assert!(check_occluder(&mut o).is_err());
    }
}

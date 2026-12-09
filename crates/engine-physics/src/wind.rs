//! Wind on bodies and blasts (PHY-7, decision 0479). Built on the body seam of decision 0483
//! (`engine_core::bodies`): this file reads the bodies, works out forces and impulses, and
//! hands them over; physics spends them in its next step. No Rapier call is made here, so
//! nothing is applied inside the solver.
//!
//! - The scene's [`Wind`](engine_core::wind::Wind) pushes every dynamic body with quadratic
//!   drag against the air: `F = 1/2 rho Cd A |v| v`, `v` the wind minus the body's velocity
//!   and `A` the area of the body's box seen along `v`. Light, broad bodies speed up faster
//!   than heavy, small ones: the acceleration goes with `A / mass`.
//! - A [`WindZone`] is a box where the wind is added to, or replaced by, a velocity.
//! - [`Blasts`](engine_core::wind::Blasts) waiting in the world are turned into impulses
//!   away from each blast's centre, bodies in scene id order, blasts in the order asked.
//!
//! Only `+ - * /` and `sqrt` are used here, besides the gust waves in core (`libm`).

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::bodies::{BodyAccess, BodyForces, BodyProbe};
use engine_core::builtin::{DEFAULT_DT, FixedStep, SimClock};
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3};
use engine_core::vmath::{add, len, scale, sub};
use engine_core::wind::{AIR_DENSITY, Blast, BlastFalloff, Blasts, DRAG_COEFFICIENT, Wind};

/// A box where the wind is different (PHY-7): a wind tunnel, a fan, a gap between two
/// buildings. The box is axis aligned in world space, centred on the entity's translation.
/// Bodies whose centre of mass is inside feel `velocity` (m/s) added to the scene's wind, or
/// instead of it with `replace`. Where several zones with `replace` overlap, the lowest
/// scene id wins; zones that add all count.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct WindZone {
    /// Half the size of the box in metres.
    pub half_extents: Vec3,
    /// The air's velocity in the zone in m/s, world space.
    pub velocity: Vec3,
    /// Use `velocity` alone inside, instead of adding it to the scene's wind.
    pub replace: bool,
}

/// Refuses a `WindZone` with sizes or velocity that are not finite, or a negative size.
pub fn check_wind_zone(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(z) = value.downcast_ref::<WindZone>() else {
        return Err("a value of another type was given for `WindZone`".to_string());
    };
    let h = [z.half_extents.x, z.half_extents.y, z.half_extents.z];
    if !h.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return Err("half_extents must be finite numbers of 0 or more".to_string());
    }
    let v = [z.velocity.x, z.velocity.y, z.velocity.z];
    if !v.iter().all(|c| c.is_finite()) {
        return Err("velocity must be finite numbers".to_string());
    }
    Ok(())
}

/// A zone as the pass reads it.
#[derive(Clone, Copy)]
pub(crate) struct ZoneBox {
    id: u64,
    centre: [f32; 3],
    half: [f32; 3],
    velocity: [f32; 3],
    replace: bool,
}

/// What one tick works with, kept between ticks so nothing is allocated once it has grown.
#[derive(Default)]
pub(crate) struct Scratch {
    bodies: Vec<BodyProbe>,
    /// In scene id order.
    zones: Vec<ZoneBox>,
    forces: Vec<(u64, [f32; 3], [f32; 3])>,
    impulses: Vec<(u64, [f32; 3], [f32; 3])>,
}

fn arr(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// The area in m2 that the box of `b` shows along unit `dir`: its three face areas weighted
/// by how squarely `dir` meets each. (An upper bound for a round body; exact for a box that
/// is not turned.)
fn exposed_area(b: &BodyProbe, dir: [f32; 3]) -> f32 {
    let (hx, hy, hz) = (b.half_xz[0], 2.0 * b.half_height, b.half_xz[1]);
    4.0 * (dir[0].abs() * hy * hz + dir[1].abs() * hx * hz + dir[2].abs() * hx * hy)
}

/// The air velocity at `p`: the scene's wind with the zones around `p` applied.
fn air_at(wind: Option<(&Wind, u64, f32)>, zones: &[ZoneBox], p: [f32; 3]) -> [f32; 3] {
    let base = wind.map_or([0.0; 3], |(w, tick, dt)| w.at(tick, dt, p));
    let mut air = base;
    let mut replaced = false;
    for z in zones {
        let inside = (0..3).all(|k| (p[k] - z.centre[k]).abs() <= z.half[k]);
        if !inside {
            continue;
        }
        if z.replace {
            // Zones are in id order, so the first one that replaces is the lowest.
            if !replaced {
                replaced = true;
                air = z.velocity;
            }
        } else {
            air = add(air, z.velocity);
        }
    }
    air
}

/// The wind and blast pass of a tick (in `Stage::Logic`, after scripts, before physics).
pub(crate) fn wind_tick(
    world: &mut World,
    mut scratch: Local<Scratch>,
    zones: &mut QueryState<(&SceneId, &WindZone, &Transform), Without<Off>>,
) {
    let Some(access) = world.get_resource::<BodyAccess>().copied() else {
        return;
    };
    let blasts: Vec<Blast> = world
        .get_resource_mut::<Blasts>()
        .map(|mut b| std::mem::take(&mut b.list))
        .unwrap_or_default();
    let has_wind = world.get_resource::<Wind>().is_some_and(|w| w.strength > 0.0);
    let Scratch {
        bodies,
        zones: zs,
        forces,
        impulses,
    } = &mut *scratch;
    zs.clear();
    zs.extend(zones.iter(world).map(|(id, z, t)| ZoneBox {
        id: id.0,
        centre: arr(t.translation),
        half: arr(z.half_extents),
        velocity: arr(z.velocity),
        replace: z.replace,
    }));
    if !has_wind && zs.is_empty() && blasts.is_empty() {
        return;
    }
    zs.sort_by_key(|z| z.id);
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    bodies.clear();
    (access.probe)(world, bodies);
    forces.clear();
    impulses.clear();
    let wind = world.get_resource::<Wind>().copied();
    for b in bodies.iter() {
        let air = air_at(wind.as_ref().map(|w| (w, tick, dt)), zs, b.com);
        let rel = sub(air, b.velocity);
        let speed = len(rel);
        if speed > 1e-6 {
            let dir = scale(rel, 1.0 / speed);
            let area = exposed_area(b, dir);
            let mut f = scale(rel, 0.5 * AIR_DENSITY * DRAG_COEFFICIENT * area * speed);
            // A light body in a strong wind must not overshoot the wind's own speed in one
            // step: an explicit step would then reverse and grow.
            let most = b.mass * speed / dt;
            let fl = len(f);
            if fl > most && fl > 0.0 {
                f = scale(f, most / fl);
            }
            if fl > 0.0 {
                forces.push((b.id, f, [0.0; 3]));
            }
        }
        for blast in &blasts {
            if let Some(j) = blast_impulse(blast, b.com) {
                impulses.push((b.id, j, [0.0; 3]));
            }
        }
    }
    if !forces.is_empty() || !impulses.is_empty() {
        let mut list = world.get_resource_or_insert_with(BodyForces::default);
        list.forces.extend_from_slice(forces);
        list.impulses.extend_from_slice(impulses);
    }
}

/// The impulse `blast` gives a body whose centre of mass is at `com`, or `None` outside its
/// radius. Along the line from the blast's centre (straight up for a body at the centre).
pub fn blast_impulse(blast: &Blast, com: [f32; 3]) -> Option<[f32; 3]> {
    let away = sub(com, arr(blast.at));
    let d = len(away);
    if d >= blast.radius || blast.impulse == 0.0 {
        return None;
    }
    let near = 1.0 - d / blast.radius;
    let k = match blast.falloff {
        BlastFalloff::Linear => near,
        BlastFalloff::Sharp => near * near,
        BlastFalloff::Flat => 1.0,
    };
    let dir = if d > 1e-6 {
        scale(away, 1.0 / d)
    } else {
        [0.0, 1.0, 0.0]
    };
    let tilted = [dir[0], dir[1] + blast.lift, dir[2]];
    let l = len(tilted);
    let dir = if l > 1e-6 { scale(tilted, 1.0 / l) } else { dir };
    Some(scale(dir, blast.impulse * k))
}

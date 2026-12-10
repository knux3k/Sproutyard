//! Wind and blasts (PHY-7, decision 0479): the one wind that physics, grass, fluid gases
//! and a weather module read, and the request list for blasts.
//!
//! - [`Wind`] is simulation state: where the air moves, how fast, how gusty. Without it the
//!   air is still. [`Wind::at`] is the wind speed at a point and tick; every reader calls it
//!   so all of them agree. Per-tick math uses `libm` (ARCHITECTURE.md, "Determinism").
//! - [`Blasts`] is a request list, like `SceneAdd`: a script (`engine.blast`) or an
//!   operation appends, physics applies each blast to the bodies in the next step and
//!   empties the list. It is empty whenever a tick has ended, so it adds nothing to a
//!   saved state or hash that has no blast waiting.

use crate::builtin::{DEFAULT_DT, FixedStep, SimClock};
use crate::spatial::Vec3;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// Air density in kg/m3 at sea level, for the push of wind on a body.
pub const AIR_DENSITY: f32 = 1.225;
/// Drag coefficient of a box in a stream (a plain cube is about 1.05).
pub const DRAG_COEFFICIENT: f32 = 1.05;

/// The wind of the whole scene (PHY-7, decision 0479). Zero `strength` is still air.
/// Physics pushes dynamic bodies by it (a `WindZone` changes it in a box), and other modules
/// (grass, weather, gases) read it with [`Wind::at`]; a weather module writes it.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Wind {
    /// The way the air moves, world space; scaled to length 1 when set (a zero vector is
    /// refused unless `strength` is 0).
    pub direction: Vec3,
    /// Wind speed in m/s (a breeze 5, a gale 20, a storm 30).
    pub strength: f32,
    /// How much the speed swells and drops, 0 (steady) to 1 (from none to twice
    /// `strength`).
    pub gustiness: f32,
}

/// How a blast's push falls off from its centre to its `radius`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlastFalloff {
    /// Full at the centre, 0 at the radius, in a straight line.
    #[default]
    Linear,
    /// Like `Linear` but squared: strong only near the centre.
    Sharp,
    /// The same push everywhere inside the radius.
    Flat,
}

/// One blast: an impulse in newton-seconds pushed away from `at` on every dynamic body whose
/// centre of mass is closer than `radius`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Blast {
    pub at: Vec3,
    pub radius: f32,
    /// Impulse at the centre in N s, along the line from `at` to the body.
    pub impulse: f32,
    pub falloff: BlastFalloff,
    /// Tilts the push upward: the direction becomes (away + up * lift) scaled to length 1.
    pub lift: f32,
}

/// Blasts waiting for the next physics step, in the order they were asked for
/// (`engine.blast`, the `physics_blast` operation). Physics applies them, in that order,
/// to the bodies in scene id order, then empties the list.
#[derive(Resource, Reflect, Debug, Clone, Default, PartialEq)]
pub struct Blasts {
    pub list: Vec<Blast>,
}

impl Wind {
    /// The air's velocity in m/s at world point `p` and simulation tick `tick`: the steady
    /// wind times a gust factor that varies in time and over the ground (a gust sweeps
    /// across, so neighbouring blades do not all bend alike).
    pub fn at(&self, tick: u64, dt: f32, p: [f32; 3]) -> [f32; 3] {
        let s = self.strength * gust(self.gustiness, tick, dt, p);
        [self.direction.x * s, self.direction.y * s, self.direction.z * s]
    }
}

/// The gust factor, 1 for `gustiness` 0 and between `1 - gustiness` and `1 + gustiness`
/// otherwise: two slow waves of different speed that travel along the ground.
pub fn gust(gustiness: f32, tick: u64, dt: f32, p: [f32; 3]) -> f32 {
    if gustiness <= 0.0 {
        return 1.0;
    }
    // Seconds as f32 stay exact enough for a day of play; the waves repeat after about 7 and
    // 19 seconds, out of step, so the sum does not look like one sine.
    let t = (tick as f64 * dt as f64 % 6283.185) as f32;
    let a = libm::sinf(0.9 * t + 0.13 * p[0] + 0.07 * p[2]);
    let b = libm::sinf(0.33 * t + 0.21 * p[2] - 0.09 * p[0] + 1.7);
    1.0 + gustiness * 0.5 * (a + b)
}

/// The wind at `p` for the world's current tick and step (still air without a `Wind`).
pub fn wind_at(world: &World, p: [f32; 3]) -> [f32; 3] {
    let Some(w) = world.get_resource::<Wind>() else {
        return [0.0; 3];
    };
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    w.at(tick, dt, p)
}

/// The value rule for `Wind`: finite numbers, `strength` 0 or more, `gustiness` 0 to 1, and
/// `direction` scaled to length 1.
pub fn check_wind(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(w) = value.downcast_mut::<Wind>() else {
        return Err("a value of another type was given for `Wind`".to_string());
    };
    let d = [w.direction.x, w.direction.y, w.direction.z];
    if !d.iter().all(|c| c.is_finite()) {
        return Err("direction needs finite numbers".to_string());
    }
    if !(w.strength.is_finite() && w.strength >= 0.0) {
        return Err(format!(
            "strength is {}; give the wind speed in m/s, 0 or more",
            w.strength
        ));
    }
    if !(w.gustiness.is_finite() && (0.0..=1.0).contains(&w.gustiness)) {
        return Err(format!(
            "gustiness is {}; give 0 (steady) to 1 (from none to twice the strength)",
            w.gustiness
        ));
    }
    let l = crate::vmath::len(d);
    // A direction already of length 1 (within f32 rounding) is kept as it is: dividing it by
    // its length again moves its last bits, so a scene saved and loaded again would not keep
    // the state a live edit made.
    if l > 1e-6 {
        if (l - 1.0).abs() > 1e-6 {
            w.direction = Vec3::new(d[0] / l, d[1] / l, d[2] / l);
        }
    } else if w.strength > 0.0 {
        return Err(
            "direction is a zero vector but strength is above 0; give a direction such as [1, 0, 0]"
                .to_string(),
        );
    }
    Ok(())
}

/// The value rule for `Blasts`: every blast needs a finite centre, a `radius` above 0, a
/// finite `impulse` and a finite `lift`.
pub fn check_blasts(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(b) = value.downcast_mut::<Blasts>() else {
        return Err("a value of another type was given for `Blasts`".to_string());
    };
    for (i, x) in b.list.iter().enumerate() {
        let ok = [x.at.x, x.at.y, x.at.z, x.impulse, x.lift]
            .iter()
            .all(|c| c.is_finite())
            && x.radius.is_finite()
            && x.radius > 0.0;
        if !ok {
            return Err(format!(
                "blast {i} needs a finite at, impulse and lift, and a radius above 0"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wind(strength: f32, gustiness: f32) -> Wind {
        Wind {
            direction: Vec3::new(1.0, 0.0, 0.0),
            strength,
            gustiness,
        }
    }

    #[test]
    fn steady_wind_is_the_same_everywhere_and_always() {
        let w = wind(6.0, 0.0);
        assert_eq!(w.at(0, 1.0 / 60.0, [0.0; 3]), [6.0, 0.0, 0.0]);
        assert_eq!(w.at(9_999, 1.0 / 60.0, [40.0, 3.0, -70.0]), [6.0, 0.0, 0.0]);
    }

    #[test]
    fn gusts_stay_inside_their_band_and_move_over_time_and_ground() {
        let w = wind(10.0, 0.6);
        let mut seen = Vec::new();
        for tick in (0..6000).step_by(7) {
            for x in [-50.0, 0.0, 33.0] {
                let s = w.at(tick, 1.0 / 60.0, [x, 0.0, 0.0])[0];
                assert!((4.0..=16.0).contains(&s), "speed {s} outside 10 * (1 +- 0.6)");
                seen.push(s);
            }
        }
        let lo = seen.iter().cloned().fold(f32::MAX, f32::min);
        let hi = seen.iter().cloned().fold(f32::MIN, f32::max);
        assert!(hi - lo > 4.0, "gusts hardly vary: {lo} to {hi}");
        // The same inputs give the same bits.
        assert_eq!(
            w.at(123, 1.0 / 60.0, [1.0, 2.0, 3.0]),
            w.at(123, 1.0 / 60.0, [1.0, 2.0, 3.0])
        );
    }

    #[test]
    fn the_check_scales_the_direction_and_refuses_bad_numbers() {
        let mut w = wind(5.0, 0.2);
        w.direction = Vec3::new(3.0, 0.0, 4.0);
        assert!(check_wind(&mut w).is_ok());
        assert!((w.direction.x - 0.6).abs() < 1e-6 && (w.direction.z - 0.8).abs() < 1e-6);
        for bad in [
            Wind { strength: -1.0, ..w },
            Wind { gustiness: 1.5, ..w },
            Wind {
                strength: f32::NAN,
                ..w
            },
            Wind {
                direction: Vec3::new(0.0, 0.0, 0.0),
                ..w
            },
        ] {
            let mut bad = bad;
            assert!(check_wind(&mut bad).is_err(), "{bad:?}");
        }
        let mut still = Wind {
            direction: Vec3::new(0.0, 0.0, 0.0),
            strength: 0.0,
            ..w
        };
        assert!(check_wind(&mut still).is_ok());
    }
}

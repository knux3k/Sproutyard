//! How legs step at a speed (packages ANI-15 and ANI-16): the numbers of each gait, and the
//! stride clock of a drawn crowd copy (decision 0838).
//!
//! A full character ([`AnimGait`](../engine_anim/gait) in `engine-anim`) plants each foot at a
//! point in the world and remembers it. A crowd copy remembers nothing: where its feet are
//! follows from how far through its stride it is and how long that stride is, which
//! [`GaitClock`] keeps in 16 bytes. Both take their numbers from [`cycle`].
//!
//! Presentation only: no clock is saved or hashed.

use crate::spatial::CrowdWalk;
use bevy_ecs::prelude::Resource;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Gravity used for the Froude number, m/s^2.
pub const GRAVITY: f32 = 9.81;
/// Froude number past which a copy was put somewhere else, not moved by its legs (a cheetah's is
/// about 50 at 25 m/s).
const TELEPORT: f32 = 150.0;
/// Share of a leg's length a planted foot may be from its hip.
const REACH: f32 = 0.97;

/// What one gait does, in shares of a stride and of leg length.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Cycle {
    /// Share of a stride each foot is down.
    pub duty: f32,
    /// Strides each pair of legs is behind the pair behind it.
    pub shift: f32,
    /// How high a foot lifts, in leg lengths.
    pub lift: f32,
    /// How high the hips sit, in leg lengths.
    pub crouch: f32,
    /// How far the hips bob, in leg lengths.
    pub bob: f32,
}

/// Gait `rank` (0 stand, 1 walk, 2 trot, 3 and above run) for a body `weight` heavy (0 to 1).
pub fn cycle(rank: u32, weight: f32) -> Cycle {
    let (duty, shift, lift, crouch, bob) = match rank {
        0 => (1.0, 0.0, 0.08, 0.94, 0.0),
        1 => (0.62, 0.25, 0.10, 0.94, 0.012),
        2 => (0.45, 0.5, 0.12, 0.92, -0.025),
        _ => (0.32, 0.12, 0.16, 0.90, -0.035),
    };
    Cycle {
        duty: (duty + 0.08 * weight).min(1.0),
        shift,
        lift: lift * (1.0 - 0.3 * weight),
        crouch: crouch - 0.03 * weight,
        bob,
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The gait at Froude number `froude` (`speed^2 / (g * leg)`), easing from walk to trot to run
/// over a band of speeds, so a copy that keeps no state never jumps between two; feet lift less
/// and less toward standing still.
pub fn cycle_at(froude: f32, weight: f32) -> Cycle {
    let mix = |a: Cycle, b: Cycle, k: f32| {
        let m = |x: f32, y: f32| x + (y - x) * k;
        Cycle {
            duty: m(a.duty, b.duty),
            shift: m(a.shift, b.shift),
            lift: m(a.lift, b.lift),
            crouch: m(a.crouch, b.crouch),
            bob: m(a.bob, b.bob),
        }
    };
    let trot = smooth((froude - 0.3) / 0.3);
    let run = smooth((froude - 1.3) / 1.0);
    let mut c = mix(
        mix(cycle(1, weight), cycle(2, weight), trot),
        cycle(3, weight),
        run,
    );
    c.lift *= smooth(froude / 0.02);
    c
}

/// How much the front pairs of legs carry at `stance`: all up to 0.5, nothing from 0.8.
pub fn front_carry(stance: f32) -> f32 {
    ((0.8 - stance) / 0.3).clamp(0.0, 1.0)
}

/// How much more the back legs bend at `stance` so the front can rise: most at 0.8.
pub fn back_bend(stance: f32) -> f32 {
    if stance <= 0.8 {
        stance / 0.8
    } else {
        (1.0 - stance) / 0.2
    }
}

/// What the stride of one body depends on, in its model's units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyLegs {
    /// Mean length of its back legs.
    pub back: f32,
    /// Mean length of its front legs (0: no front pair).
    pub front: f32,
    /// How far its farthest hip is from its middle.
    pub far: f32,
    /// 0 all legs carry, 1 only the back pair.
    pub stance: f32,
    /// Longest contact of its legs, as a share of that of a body whose legs are all whole
    /// (decision 0846).
    pub contact: f32,
    /// Its stride, the same way.
    pub share: f32,
}

impl Default for BodyLegs {
    fn default() -> Self {
        Self {
            back: 0.0,
            front: 0.0,
            far: 0.0,
            stance: 0.0,
            contact: 1.0,
            share: 1.0,
        }
    }
}

impl BodyLegs {
    /// Ground a hip covers in one stride at `froude`: the relative stride law, but never so far
    /// that a foot on the ground is left out of reach.
    pub fn stride(&self, c: &Cycle, froude: f32) -> f32 {
        let law = 2.3 * self.share * self.back * libm::powf(froude.max(0.0), 0.3);
        let duty = (c.duty * self.contact).max(0.05);
        // A leg `l` long whose hip is `h` up reaches this far ahead and behind.
        let ahead = |l: f32, h: f32| {
            let r = REACH * l;
            (r * r - h * h).max(0.0).sqrt().max(0.05 * l)
        };
        let h = c.crouch * self.back * (1.0 - 0.25 * back_bend(self.stance));
        let mut most = 1.8 * ahead(self.back, h) / duty;
        let carry = front_carry(self.stance);
        if self.front > 0.0 && carry > 0.02 {
            let up = self.stance / 0.8;
            let h = self.front * (c.crouch + (0.9 - c.crouch) * up);
            most = most.min(1.8 * ahead(self.front, h) / (duty * carry).max(0.05));
        }
        law.min(most)
    }
}

/// Where one drawn copy is in its stride: what a game keeps per copy (16 bytes) and moves on
/// every tick with [`GaitClock::advance`]. A new one starts at any `cycle` from 0 to 1, so
/// copies do not step together.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GaitClock {
    /// Share of the stride done, 0 to 1.
    pub cycle: f32,
    /// Speed, m/s, smoothed.
    pub speed: f32,
    /// Turn rate, rad/s, smoothed (positive: the way a positive yaw turns).
    pub turn: f32,
    /// The way the copy faces, radians, as [`crate::spatial::CrowdCopy::yaw_degrees`].
    pub yaw: f32,
}

impl GaitClock {
    /// Moves the clock on by `dt` seconds (a tick's or a frame's) in which the copy covered
    /// `ground` metres the way `heading` faces (radians; `None` keeps the way it faced, for a copy
    /// that stands), for a body `legs` drawn `scale` large. The stride goes on by the ground
    /// really covered, so feet stay put; how the copy moves follows smoothly. A jump no legs could
    /// make (a teleport, a loaded place) counts as no ground.
    pub fn advance(
        &mut self,
        legs: &BodyLegs,
        weight: f32,
        scale: f32,
        ground: f32,
        heading: Option<f32>,
        dt: f32,
    ) {
        if dt <= 0.0 || scale <= 0.0 {
            return;
        }
        let pi = std::f32::consts::PI;
        let speed = ground / dt;
        let fastest = TELEPORT * GRAVITY * legs.back.max(1e-3) * scale;
        if speed.is_nan() || speed * speed > fastest {
            self.yaw = heading.unwrap_or(self.yaw);
            return;
        }
        let turned = heading.map_or(0.0, |h| {
            let d = h - self.yaw;
            d - (d / (2.0 * pi)).round() * 2.0 * pi
        });
        // Facing follows the way it moves at up to two turns a second, so a copy pushed about
        // does not spin in one tick.
        let most = 4.0 * pi * dt;
        let turned = turned.clamp(-most, most);
        self.yaw += turned;
        let k = (dt * 6.0).min(1.0);
        self.speed += (speed - self.speed) * k;
        self.turn += (turned / dt - self.turn) * k;
        let (froude, pace) = self.pace(legs, scale);
        let stride = legs.stride(&cycle_at(froude, weight), froude);
        if pace > 1e-4 && stride > 1e-4 {
            let (on, side) = (ground / scale, turned * legs.far);
            self.cycle += (on * on + side * side).sqrt() / stride;
            self.cycle -= self.cycle.floor();
        }
    }

    /// The clock `k` (0 to 1) of the way from `before` to `self`, for a frame drawn between two
    /// ticks.
    pub fn between(&self, before: &GaitClock, k: f32) -> GaitClock {
        let on = (self.cycle - before.cycle).rem_euclid(1.0);
        let cycle = before.cycle + on * k;
        GaitClock {
            cycle: cycle - cycle.floor(),
            speed: before.speed + (self.speed - before.speed) * k,
            turn: before.turn + (self.turn - before.turn) * k,
            yaw: before.yaw + (self.yaw - before.yaw) * k,
        }
    }

    /// The Froude number, and how fast the farthest hip moves (model units a second).
    fn pace(&self, legs: &BodyLegs, scale: f32) -> (f32, f32) {
        let (v, side) = (self.speed / scale, self.turn * legs.far);
        let pace2 = v * v + side * side;
        let g = GRAVITY / scale;
        (pace2 / (g * legs.back.max(1e-3)), pace2.sqrt())
    }

    /// What to draw the copy with ([`crate::spatial::CrowdCopy::walk`]). `arms` as there.
    pub fn walk(&self, legs: &BodyLegs, weight: f32, scale: f32, arms: f32) -> CrowdWalk {
        let (froude, pace) = self.pace(legs, scale.max(1e-6));
        let stride = legs.stride(&cycle_at(froude, weight), froude);
        let per = if pace > 1e-4 { stride / pace } else { 0.0 };
        CrowdWalk {
            cycle: self.cycle,
            stride: self.speed / scale.max(1e-6) * per,
            spin: self.turn * per,
            froude,
            arms,
            ground: crate::spatial::Vec3::default(),
        }
    }
}

/// The legs of every body one crowd may draw.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CrowdLegs {
    /// How heavy the bake's bodies move, 0 to 1.
    pub weight: f32,
    /// `CrowdGait::arms`.
    pub arms: f32,
    /// A copy without a body of its own.
    pub plain: BodyLegs,
    /// By index in the [`crate::spatial::BodyTable`].
    pub bodies: Vec<BodyLegs>,
}

impl CrowdLegs {
    /// Body `body`'s legs (0, or one the table does not have: the bake's own).
    pub fn of(&self, body: u32) -> &BodyLegs {
        if body == 0 {
            return &self.plain;
        }
        self.bodies.get(body as usize).unwrap_or(&self.plain)
    }

    /// How much the front legs of a body at `stance` follow the clip: only as far as nothing
    /// rests on them.
    pub fn arms_at(&self, stance: f32) -> f32 {
        self.arms.clamp(0.0, 1.0) * (1.0 - front_carry(stance))
    }
}

/// Crowds whose copies walk ([`crate::spatial::CrowdGait`]), by the scene id of their
/// `CrowdDraw`: written by the animation module each tick from the bake and the body table,
/// read by whatever moves the copies. Runtime, never saved or hashed.
#[derive(Resource, Debug, Clone, Default)]
pub struct CrowdGaits(pub BTreeMap<u64, Arc<CrowdLegs>>);

#[cfg(test)]
mod tests {
    use super::*;

    const LEGS: BodyLegs = BodyLegs {
        back: 0.9,
        front: 0.0,
        far: 0.1,
        stance: 1.0,
        contact: 1.0,
        share: 1.0,
    };

    #[test]
    fn a_clock_goes_on_by_the_ground_covered() {
        let mut c = GaitClock::default();
        for _ in 0..240 {
            c.advance(&LEGS, 0.5, 1.0, 1.4 / 60.0, Some(0.0), 1.0 / 60.0);
        }
        let before = c.cycle;
        let w = c.walk(&LEGS, 0.5, 1.0, 0.0);
        c.advance(&LEGS, 0.5, 1.0, 1.4 / 60.0, Some(0.0), 1.0 / 60.0);
        let on = (c.cycle - before).rem_euclid(1.0);
        assert!((on * w.stride - 1.4 / 60.0).abs() < 1e-5, "{on} of {}", w.stride);
        assert!(w.spin.abs() < 1e-6);
    }

    #[test]
    fn a_big_copy_takes_the_same_steps_slower() {
        // Twice as large at sqrt(2) times the speed: the same Froude number and stride.
        let (mut a, mut b) = (GaitClock::default(), GaitClock::default());
        for _ in 0..600 {
            a.advance(&LEGS, 0.5, 1.0, 1.0 / 60.0, None, 1.0 / 60.0);
            b.advance(&LEGS, 0.5, 2.0, 2f32.sqrt() / 60.0, None, 1.0 / 60.0);
        }
        let (a, b) = (a.walk(&LEGS, 0.5, 1.0, 0.0), b.walk(&LEGS, 0.5, 2.0, 0.0));
        assert!((a.froude - b.froude).abs() < 1e-4 && (a.stride - b.stride).abs() < 1e-4);
    }

    #[test]
    fn turning_takes_the_short_way_and_standing_keeps_facing() {
        let mut c = GaitClock {
            yaw: 3.0,
            ..Default::default()
        };
        for _ in 0..60 {
            c.advance(&LEGS, 0.5, 1.0, 1.0 / 60.0, Some(-3.0), 1.0 / 60.0);
        }
        assert!(
            (c.yaw - (2.0 * std::f32::consts::PI - 3.0)).abs() < 1e-4,
            "{}",
            c.yaw
        );
        let yaw = c.yaw;
        c.advance(&LEGS, 0.5, 1.0, 0.0, None, 1.0 / 60.0);
        assert_eq!(c.yaw, yaw);
    }

    #[test]
    fn a_teleport_moves_no_legs_and_between_ticks_goes_forward() {
        let mut c = GaitClock::default();
        for _ in 0..60 {
            c.advance(&LEGS, 0.5, 1.0, 1.4 / 60.0, Some(0.0), 1.0 / 60.0);
        }
        let before = c;
        c.advance(&LEGS, 0.5, 1.0, 300.0, Some(0.0), 1.0 / 60.0);
        assert_eq!(c, before);
        let (a, b) = (GaitClock { cycle: 0.9, ..c }, GaitClock { cycle: 0.1, ..c });
        let mid = b.between(&a, 0.75).cycle;
        assert!((mid - 0.05).abs() < 1e-5, "{mid}");
    }
}

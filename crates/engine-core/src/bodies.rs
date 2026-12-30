//! The body seam (decision 0483): how a module that pushes bodies (fluids, PHY-11; wind,
//! PHY-7) reads where they are and hands physics forces, without either crate linking the
//! other.
//!
//! Physics inserts [`BodyAccess`] in its `init` and drains [`BodyForces`] into the step;
//! a reader calls the plain function, works out its forces and appends them. No resource,
//! no bodies: each side runs without the other. Neither resource is simulation state: the
//! forces are spent by the very next physics step, so nothing of them is saved or hashed.

use bevy_ecs::prelude::*;

/// A dynamic body as a reader sees it before the step, in world space and SI units.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BodyProbe {
    /// Scene id of the body's entity.
    pub id: u64,
    /// Centre of mass.
    pub com: [f32; 3],
    pub velocity: [f32; 3],
    pub angular: [f32; 3],
    /// Kilograms.
    pub mass: f32,
    /// The gravity that acts on it in m/s2 (the scene's, times its own scale); buoyancy
    /// pushes against it.
    pub gravity: [f32; 3],
    /// Cubic metres of its colliders.
    pub volume: f32,
    /// Centres of the eight octants of its colliders' box (in the body's own space, turned
    /// into the world): each stands for an eighth of `volume`.
    pub points: [[f32; 3]; 8],
    /// Half the height in world Y that one octant spans (the same for all eight).
    pub half_height: f32,
    /// Half its world box in X and Z, about `com`.
    pub half_xz: [f32; 2],
}

/// Fills `out` with every dynamic body, in scene id order.
pub type ProbeFn = fn(&World, &mut Vec<BodyProbe>);

/// Physics' answer to "where are the bodies" (a table of function pointers, not state).
#[derive(Resource, Clone, Copy)]
pub struct BodyAccess {
    pub probe: ProbeFn,
}

/// Forces and impulses for the next physics step: `(scene id, force N, torque N m)` and
/// `(scene id, impulse N s, angular impulse N m s)`. Physics takes them all at the start of
/// its step (summed with `ExternalForce`s and `ExternalImpulse`s) and leaves the lists empty.
#[derive(Resource, Default, Debug)]
pub struct BodyForces {
    /// A force here keeps its body awake.
    pub forces: Vec<(u64, [f32; 3], [f32; 3])>,
    /// Forces of what a body lies in (the lift and drag of water), listed every tick while it
    /// does. A body they do not carry, so that something else holds it up, still falls asleep
    /// under them; it wakes when they change by more than a small part of its weight or stop.
    pub steady: Vec<(u64, [f32; 3], [f32; 3])>,
    pub impulses: Vec<(u64, [f32; 3], [f32; 3])>,
}

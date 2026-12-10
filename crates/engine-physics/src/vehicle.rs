//! Wheeled vehicles (PHY-3, decisions 0473 and 0474): a dynamic body held up and driven by
//! ray-cast wheels, Rapier's `DynamicRayCastVehicleController` (a port of Bullet's
//! `btRaycastVehicle`). 3D only.
//!
//! Each tick, before the step, every [`Vehicle`] gets a controller built afresh from its
//! components: each wheel casts a ray down from where it is fixed on the body, its spring and
//! damper push the body up, the engine pushes along the ground and grip holds the body
//! against sliding sideways, all as impulses on the body. The controller keeps no state of its
//! own that a result depends on (wheel spin is for drawing), so nothing extra goes into a
//! snapshot: the body is the whole state, and [`VehicleState`] reports what the wheels did.
//!
//! Ownership: the controller is a short-lived local of [`drive`] (one `Vec` of a few wheels);
//! the wheels' spin, suspension and contact live in `VehicleState.wheels`, which is reused
//! from tick to tick, so a running vehicle allocates nothing.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::actions::ActionState;
use engine_core::hierarchy::ChildOf;
use engine_core::scene::SceneId;
use engine_core::spatial::{Quat, Vec3};
use engine_core::vmath::qmul;
use rapier3d::control::{DynamicRayCastVehicleController, WheelTuning};
use rapier3d::prelude::*;
use std::collections::BTreeMap;

use crate::components::CollisionLayers;

/// The most wheels a [`Vehicle`] may have.
pub const MAX_WHEELS: usize = 16;

/// Below this forward speed (m/s) a negative throttle drives backwards; above it, it brakes.
pub const REVERSE_BELOW: f32 = 0.5;

/// One wheel of a [`Vehicle`].
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct VehicleWheel {
    /// Where the suspension is fixed on the body, in the body's own space (metres, not
    /// scaled). The wheel hangs below it: its centre is `rest_length` lower at rest.
    pub position: Vec3,
    /// Wheel radius in metres.
    pub radius: f32,
    /// Suspension length at rest, in metres.
    pub rest_length: f32,
    /// Turned by the steering.
    pub steered: bool,
    /// Pushed by the engine.
    pub driven: bool,
}

/// A wheeled vehicle (decision 0473; Unity's `WheelCollider`s on a `Rigidbody`). On an
/// entity with a dynamic `RigidBody` and a `Collider` (the body; keep it clear of the ground,
/// the wheels hold it up). The body's forward is -Z and up is +Y, as a character's. Wheels
/// are rays: they meet what the body's `CollisionLayers` touch, but no sensor and no part of
/// the body itself. Driven by the actions `throttle` (-1 to 1; below 0.5 m/s forward a
/// negative throttle reverses, above it brakes), `brake` (0 to 1) and `steer` (-1 left to 1
/// right), or by a [`VehicleInput`] when the entity has one. Air drag and rolling resistance
/// are the body's `linear_damping`. 3D only: a 2D scene ignores it.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Vehicle {
    /// 1 to 16 wheels.
    pub wheels: Vec<VehicleWheel>,
    /// Push of each driven wheel at full throttle, in newtons.
    pub engine_force: f32,
    /// Braking force of each wheel at full brake, in newtons.
    pub brake_force: f32,
    /// Steering angle of steered wheels at full lock, in degrees.
    pub max_steer: f32,
    /// Spring of each wheel per kilogram of the body (newtons per metre per kg). With four
    /// wheels a body sinks `9.81 / (4 * stiffness)` metres at rest: 30 sinks 8 cm.
    pub suspension_stiffness: f32,
    /// Damper of each wheel per kilogram of the body (newton-seconds per metre per kg). About
    /// a tenth of the stiffness settles a car without bouncing.
    pub suspension_damping: f32,
    /// How far each suspension moves above and below `rest_length`, in metres.
    pub suspension_travel: f32,
    /// Grip along and across the ground: how hard a wheel can push before it slips, as a
    /// multiple of the load on it (about 1 for a road car; 10 grips like glue).
    pub grip: f32,
    /// Share of the sideways slide each wheel stops per tick (0 to 1; 1 does not slide).
    pub side_grip: f32,
    pub throttle: String,
    pub brake: String,
    pub steer: String,
}

/// Drives a [`Vehicle`] from a script instead of its actions (AI drivers, a countdown that
/// holds the brakes): while present its values replace the actions'. Values are like action
/// values: `throttle` -1 to 1, `brake` 0 to 1, `steer` -1 (left) to 1 (right).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleInput {
    pub throttle: f32,
    pub brake: f32,
    pub steer: f32,
}

/// What one wheel did in the last step. Written by physics.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct WheelState {
    /// Suspension length in metres (the wheel's centre is this far below its `position`).
    pub suspension: f32,
    /// How far the wheel has turned about its axle, in radians (0 to 2π), for drawing.
    pub spin: f32,
    /// The wheel touches the ground.
    pub contact: bool,
}

/// What a [`Vehicle`] did in the last step (decision 0473). Written by physics.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct VehicleState {
    /// Speed along the body's forward (-Z) in m/s; negative when reversing.
    pub speed: f32,
    /// Steering angle of the steered wheels in radians, positive to the left.
    pub steer: f32,
    /// Wheels touching the ground.
    pub on_ground: u32,
    /// One per wheel, in the order of `Vehicle.wheels`.
    pub wheels: Vec<WheelState>,
}

/// Places a drawn wheel (decision 0474): on a child entity whose `ChildOf.parent` is a
/// [`Vehicle`], physics sets `ChildOf.translation` and `ChildOf.rotation` every tick to where
/// wheel number `wheel` (from 0) is, steered and spun. The model's axle is its X axis.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VehicleWheelPose {
    pub wheel: u32,
}

/// Refuses a `Vehicle` with no wheels or more than [`MAX_WHEELS`], a number that is not
/// finite, a negative size or force, a wheel of no radius, or a `side_grip` above 1.
pub fn check_vehicle(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(v) = value.downcast_ref::<Vehicle>() else {
        return Err("a value of another type was given for `Vehicle`".to_string());
    };
    if v.wheels.is_empty() || v.wheels.len() > MAX_WHEELS {
        return Err(format!("a vehicle has 1 to {MAX_WHEELS} wheels"));
    }
    let sizes = [
        v.engine_force,
        v.brake_force,
        v.max_steer,
        v.suspension_stiffness,
        v.suspension_damping,
        v.suspension_travel,
        v.grip,
        v.side_grip,
    ];
    if !sizes.iter().all(|s| s.is_finite() && *s >= 0.0) {
        return Err(
            "engine_force, brake_force, max_steer, suspension_*, grip and side_grip must be finite \
numbers of 0 or more"
                .to_string(),
        );
    }
    if v.side_grip > 1.0 {
        return Err("side_grip is a share: 0 to 1".to_string());
    }
    for (i, w) in v.wheels.iter().enumerate() {
        let p = [w.position.x, w.position.y, w.position.z];
        if !p.iter().all(|c| c.is_finite()) {
            return Err(format!("wheel {i}: position must be finite numbers"));
        }
        if !(w.radius.is_finite() && w.radius > 0.0 && w.rest_length.is_finite() && w.rest_length >= 0.0) {
            return Err(format!(
                "wheel {i}: radius must be a finite number above 0 and rest_length one of 0 or more"
            ));
        }
    }
    Ok(())
}

/// Refuses a `VehicleWheelPose` naming no wheel a vehicle could have.
pub fn check_wheel_pose(value: &mut dyn Reflect) -> Result<(), String> {
    match value.downcast_ref::<VehicleWheelPose>() {
        Some(p) if (p.wheel as usize) < MAX_WHEELS => Ok(()),
        Some(_) => Err(format!("wheel is a wheel number: 0 to {}", MAX_WHEELS - 1)),
        None => Err("a value of another type was given for `VehicleWheelPose`".to_string()),
    }
}

/// The inputs of one vehicle this tick, after the throttle-or-brake rule.
struct Drive {
    engine: f32,
    brake: f32,
    steer: f32,
}

fn inputs(v: &Vehicle, scripted: Option<VehicleInput>, actions: &ActionState, speed: f32) -> Drive {
    let (throttle, brake, steer) = match scripted {
        Some(i) => (i.throttle, i.brake, i.steer),
        None => (
            actions.value(&v.throttle),
            actions.value(&v.brake),
            actions.value(&v.steer),
        ),
    };
    // NaN from a script reads as 0 (clamp keeps NaN).
    let clean = |x: f32, lo: f32| if x.is_nan() { 0.0 } else { x.clamp(lo, 1.0) };
    let (throttle, mut brake, steer) = (clean(throttle, -1.0), clean(brake, 0.0), clean(steer, -1.0));
    let mut engine = throttle;
    if throttle < 0.0 && speed > REVERSE_BELOW {
        engine = 0.0;
        brake = brake.max(-throttle);
    }
    Drive { engine, brake, steer }
}

/// The ray filter of a vehicle's wheels: not its own body, no sensors, its layers.
fn wheel_filter(me: RigidBodyHandle, layers: Option<CollisionLayers>) -> QueryFilter<'static> {
    let f = QueryFilter::default().exclude_rigid_body(me).exclude_sensors();
    match layers {
        Some(l) => f.groups(InteractionGroups::new(
            Group::from_bits_truncate(l.member),
            Group::from_bits_truncate(l.collides_with),
            InteractionTestMode::And,
        )),
        None => f,
    }
}

/// Runs every vehicle's wheels for this step (called by the 3D backend just before Rapier
/// steps; see the file header). `body_of` names the dynamic body of a scene id (none for
/// other kinds). A vehicle whose body sleeps and that gets no input this tick is left asleep.
pub(crate) fn drive(
    pw: &mut PhysicsWorld,
    body_of: &dyn Fn(u64) -> Option<RigidBodyHandle>,
    world: &mut World,
    ids: &BTreeMap<u64, Entity>,
    actions: &ActionState,
    dt: f32,
    gravity: [f32; 3],
) {
    // A scene without vehicles returns before building the query: a query state allocates
    // each time it is made, and this runs every step of every 3D scene (allocation budget,
    // decision 0363).
    let any = world
        .components()
        .component_id::<Vehicle>()
        .is_some_and(|id| world.archetypes().iter().any(|a| !a.is_empty() && a.contains(id)));
    if !any {
        return;
    }
    let mut q = world.query_filtered::<(&SceneId, Entity), With<Vehicle>>();
    let mut list: Vec<(u64, Entity)> = q.iter(world).map(|(id, e)| (id.0, e)).collect();
    if list.is_empty() {
        return;
    }
    list.sort_unstable_by_key(|(id, _)| *id);
    let mut placed = false;
    for (id, e) in list {
        // Off entities have no body (decision 0342); a body of another kind is not driven.
        let (Some(_), Some(body)) = (ids.get(&id), body_of(id)) else {
            continue;
        };
        let Some(v) = world.get::<Vehicle>(e) else {
            continue;
        };
        let Some(b) = pw.bodies.get(body) else { continue };
        let fwd = b.position().rotation * Vector::new(0.0, 0.0, -1.0);
        let speed = fwd.dot(b.linvel());
        let input = inputs(v, world.get::<VehicleInput>(e).copied(), actions, speed);
        let idle = input.engine == 0.0 && input.brake == 0.0 && input.steer == 0.0;
        if b.is_sleeping() && idle {
            continue;
        }
        let gscale = b.gravity_scale();
        let layers = world.get::<CollisionLayers>(e).copied();
        let mut c = DynamicRayCastVehicleController::new(body);
        // Forward is -Z; the controller's own forward axis only signs its speed, which is not
        // used (`speed` above is).
        c.index_up_axis = 1;
        c.index_forward_axis = 2;
        let tuning = WheelTuning {
            suspension_stiffness: v.suspension_stiffness,
            suspension_compression: v.suspension_damping,
            suspension_damping: v.suspension_damping,
            max_suspension_travel: v.suspension_travel,
            side_friction_stiffness: v.side_grip,
            friction_slip: v.grip,
            max_suspension_force: f32::MAX,
        };
        let steer = -input.steer * v.max_steer.to_radians();
        for w in &v.wheels {
            let wheel = c.add_wheel(
                Vector::new(w.position.x, w.position.y, w.position.z),
                Vector::new(0.0, -1.0, 0.0),
                // Down × axle is forward (-Z): the axle is +X.
                Vector::new(1.0, 0.0, 0.0),
                w.rest_length,
                w.radius,
                &tuning,
            );
            wheel.steering = if w.steered { steer } else { 0.0 };
            wheel.engine_force = if w.driven {
                input.engine * v.engine_force
            } else {
                0.0
            };
            // The controller takes the brake as the most impulse a wheel's rolling friction
            // may use this step.
            wheel.brake = input.brake * v.brake_force * dt;
        }
        // The wheels' friction stops the body's velocity at each contact, but gravity is
        // added after them, in the step: a parked car on a slope would creep by g·sin·dt
        // every tick. So the wheels see the velocity the body will have after gravity's pull
        // along the ground (across the body's up; the part along up is the springs' and
        // would soften them through the dampers), and the velocity is put back after
        // (impulses add, so the change they made stays).
        // Rapier steps in `n` substeps, adding gravity in each: over the step the body moves
        // as if it had gained (n + 1) / 2n of the step's pull, and that is the part the
        // wheels must stop for it to stand still.
        let n = pw.integration_parameters.num_solver_iterations.max(1) as f32;
        let up = b.position().rotation * Vector::Y;
        let g = Vector::new(gravity[0], gravity[1], gravity[2]) * (gscale * dt * (n + 1.0) / (2.0 * n));
        let pull = g - up * up.dot(g);
        if let Some(b) = pw.bodies.get_mut(body) {
            if !idle {
                b.wake_up(true);
            }
            let lv = b.linvel();
            b.set_linvel(lv + pull, false);
        }
        {
            let queries = pw.broad_phase.as_query_pipeline_mut(
                pw.narrow_phase.query_dispatcher(),
                &mut pw.bodies,
                &mut pw.colliders,
                wheel_filter(body, layers),
            );
            c.update_vehicle(dt, queries);
        }
        let on_ground = c
            .wheels()
            .iter()
            .filter(|w| w.raycast_info().is_in_contact)
            .count();
        if let Some(b) = pw.bodies.get_mut(body) {
            let lv = b.linvel() - pull;
            b.set_linvel(lv, false);
            hold(
                b,
                &Hold {
                    up,
                    pull,
                    g,
                    grip: v.grip,
                    braked: input.brake > 0.0,
                    driven: input.engine != 0.0,
                    down: on_ground * 2 > v.wheels.len(),
                },
            );
        }
        // Report, reusing last tick's wheel list.
        let mut state = world.get::<VehicleState>(e).cloned().unwrap_or_default();
        state.speed = speed;
        state.steer = steer;
        state.wheels.resize(c.wheels().len(), WheelState::default());
        let mut on = 0;
        for (s, w) in state.wheels.iter_mut().zip(c.wheels()) {
            let contact = w.raycast_info().is_in_contact;
            on += u32::from(contact);
            s.contact = contact;
            s.suspension = w.raycast_info().suspension_length;
            // The controller starts each tick at 0, so `rotation` is this tick's turn.
            s.spin = (s.spin + w.rotation).rem_euclid(std::f32::consts::TAU);
            if !s.spin.is_finite() {
                s.spin = 0.0;
            }
        }
        state.on_ground = on;
        if let Some(mut s) = world.get_mut::<VehicleState>(e) {
            *s = state;
        } else {
            world.entity_mut(e).insert(state);
        }
        placed = true;
    }
    if placed {
        place_wheels(world, ids);
    }
}

/// Below this speed along the ground (m/s) a vehicle with most wheels down is held in place
/// sideways, and also along its length while braked (decision 0473).
pub const HOLD_SPEED: f32 = 0.1;

/// What [`hold`] needs to know about one vehicle this tick.
struct Hold {
    /// The body's up.
    up: Vector,
    /// Gravity's change of velocity this step along the ground, and in all.
    pull: Vector,
    g: Vector,
    grip: f32,
    braked: bool,
    driven: bool,
    /// More than half of the wheels touch the ground.
    down: bool,
}

/// Static friction for a nearly still vehicle (decision 0473). The wheels' impulses stop a
/// slide only in part each tick (Bullet's model solves each wheel alone), so a parked car on a
/// slope creeps a few millimetres a second. Nearly still, with most wheels down, the slide
/// across the body (and along it while braked and not driven) is cancelled so that gravity's
/// pull this step leaves it at rest, as tyres at rest hold, but only while the slope is
/// within the grip (the pull along the ground at most `grip` times the pull into it).
fn hold(b: &mut RigidBody, h: &Hold) {
    if !h.down {
        return;
    }
    let lv = b.linvel();
    let along = lv - h.up * h.up.dot(lv);
    if along.length() >= HOLD_SPEED {
        return;
    }
    let into = h.up.dot(h.g).abs();
    if h.pull.length() > h.grip * into {
        return;
    }
    let rot = b.position().rotation;
    let mut axes = [Some(rot * Vector::X), None];
    if h.braked && !h.driven {
        axes[1] = Some(rot * Vector::NEG_Z);
    }
    let mut v = lv;
    for a in axes.into_iter().flatten() {
        v -= a * (a.dot(v) + a.dot(h.pull));
    }
    if v != lv {
        b.set_linvel(v, false);
    }
}

/// Sets the `ChildOf` of every drawn wheel from its vehicle's `VehicleState` (decision 0474).
fn place_wheels(world: &mut World, ids: &BTreeMap<u64, Entity>) {
    let mut q = world.query::<(Entity, &VehicleWheelPose, &ChildOf)>();
    let list: Vec<(Entity, u32, u64)> = q.iter(world).map(|(e, p, c)| (e, p.wheel, c.parent.0)).collect();
    for (e, n, parent) in list {
        let Some(&pe) = ids.get(&parent) else { continue };
        let (Some(v), Some(s)) = (world.get::<Vehicle>(pe), world.get::<VehicleState>(pe)) else {
            continue;
        };
        let (Some(w), Some(ws)) = (v.wheels.get(n as usize), s.wheels.get(n as usize)) else {
            continue;
        };
        let steer = if w.steered { s.steer } else { 0.0 };
        let translation = Vec3::new(w.position.x, w.position.y - ws.suspension, w.position.z);
        // Steered about +Y, then spun about the axle (+X); rolling forward (-Z) turns the
        // top of the wheel forward, a negative turn about +X.
        let (sy, cy) = (libm::sinf(steer * 0.5), libm::cosf(steer * 0.5));
        let (sx, cx) = (libm::sinf(-ws.spin * 0.5), libm::cosf(-ws.spin * 0.5));
        let r = qmul([0.0, sy, 0.0, cy], [sx, 0.0, 0.0, cx]);
        let rotation = Quat {
            x: r[0],
            y: r[1],
            z: r[2],
            w: r[3],
        };
        if let Some(mut c) = world.get_mut::<ChildOf>(e)
            && (c.translation != translation || c.rotation != rotation)
        {
            c.translation = translation;
            c.rotation = rotation;
        }
    }
}

//! The XR tick: locomotion, then tracking, then hand motion, then grab and throw.
//! One exclusive system so the order of every write is fixed; entities are visited by
//! `SceneId`.

use crate::math::*;
use crate::pose::{self, XrSource};
use crate::*;
use engine_core::actions::{ActionState, PRESSED};
use engine_core::active::Off;
use engine_core::builtin::{DEFAULT_DT, FixedStep, MoveIntent};
use engine_core::module::{RayCaster, RayFilter};
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_core::time::LiveOnly;
use engine_hands::carry;
use engine_physics::PlanetState;
use engine_physics::components::{Collider, ColliderShape};
use std::collections::{BTreeMap, BTreeSet};

/// Cosine of the steepest slope a teleport may land on (about 45 degrees).
const TELEPORT_MIN_UP: f32 = 0.7;

/// Entities with `C` that are not off (decision 0342: an off rig, hand or grabbable does
/// nothing), in id order.
fn ids_of<C: Component>(world: &mut World) -> Vec<(u64, Entity)> {
    // Most scenes have no rig: skip building the query (it allocates) every tick.
    if !engine_core::present::any::<C>(world) {
        return Vec::new();
    }
    let mut q = world.query_filtered::<(Entity, &SceneId), (With<C>, Without<Off>)>();
    let mut v: Vec<(u64, Entity)> = q.iter(world).map(|(e, id)| (id.0, e)).collect();
    v.sort_unstable_by_key(|(id, _)| *id);
    v
}

/// [`ids_of`], without what a paused tick leaves alone (decision 0357).
fn live_ids_of<C: Component>(world: &mut World, live: LiveOnly) -> Vec<(u64, Entity)> {
    let mut v = ids_of::<C>(world);
    if live.0 {
        v.retain(|&(_, e)| !live.skips(world, e));
    }
    v
}

fn was_pressed(a: &ActionState, action: &str) -> bool {
    a.previous.get(action).copied().unwrap_or(0.0) > PRESSED
}

pub(crate) fn xr_tick(world: &mut World) {
    // In a paused tick only `WhilePaused` rigs, tracked entities and hands go on; a rig that
    // rides a body stays with it (decision 0357).
    let live = LiveOnly::of(world);
    let rigs = live_ids_of::<XrRig>(world, live);
    if rigs.is_empty() {
        return;
    }
    let Some(actions) = world.get_resource::<ActionState>().cloned() else {
        return;
    };
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let mut vignette: f32 = 0.0;
    let mut teleported = BTreeSet::new();
    for &(id, e) in &rigs {
        if world.get::<XrLocomotion>(e).is_some() {
            let (v, jumped) = match body_of(world, e) {
                Some(_) if live.0 => (0.0, false),
                Some(body) => ride(world, e, body, &actions, dt),
                None => locomotion(world, e, &actions, dt),
            };
            vignette = vignette.max(v);
            if jumped {
                teleported.insert(id);
            }
        }
    }
    let rig_of: BTreeMap<u64, Entity> = rigs.into_iter().collect();
    track(world, &rig_of, &actions, live);
    hand_motion(world, &teleported, dt, live);
    grab(world, &actions, dt, live);
    if let Some(mut c) = world.get_resource_mut::<XrComfort>() {
        c.vignette = vignette.clamp(0.0, 1.0);
    }
}

/// After physics: rigs riding a body follow it, then tracked entities and held objects are
/// placed again from the moved rigs.
pub(crate) fn xr_follow(world: &mut World) {
    let live = LiveOnly::of(world);
    let rigs = live_ids_of::<XrCharacter>(world, live);
    if rigs.is_empty() {
        return;
    }
    let Some(actions) = world.get_resource::<ActionState>().cloned() else {
        return;
    };
    let mut moved = false;
    for &(_, e) in &rigs {
        if let Some(body) = body_of(world, e) {
            moved |= follow(world, e, body, &actions);
        }
    }
    if moved {
        let all: BTreeMap<u64, Entity> = live_ids_of::<XrRig>(world, live).into_iter().collect();
        track(world, &all, &actions, live);
        carry_held(world, live);
    }
}

fn head_local(actions: &ActionState, rig: &XrRig, s: f32) -> Vec3 {
    let head = pose::read(actions, XrSource::Head);
    scaled(add(head.position, Vec3::new(0.0, rig.height_offset, 0.0)), s)
}

/// The rig's `ViewScale` (decision 0447): tracked places inside the rig are multiplied by it,
/// so a larger viewer's head and hands are as much higher and wider apart.
fn rig_scale(world: &World, rig: Entity) -> f32 {
    world
        .get::<engine_core::frame::ViewScale>(rig)
        .map_or(1.0, engine_core::frame::ViewScale::get)
}

/// `v` times `s`; `v` itself at 1, so a rig without a scale moves exactly as before.
fn scaled(v: Vec3, s: f32) -> Vec3 {
    if s == 1.0 {
        v
    } else {
        Vec3::new(v.x * s, v.y * s, v.z * s)
    }
}

/// Turns the rig by `q` around the head, so the player turns in place.
fn turn_about_head(t: &mut Transform, head: Vec3, q: Quat) {
    let head_world = add(t.translation, rotate(t.rotation, head));
    t.rotation = qnormalize(qmul(q, t.rotation));
    t.translation = sub(head_world, rotate(t.rotation, head));
}

/// Returns (vignette wanted, teleported).
fn locomotion(world: &mut World, e: Entity, a: &ActionState, dt: f32) -> (f32, bool) {
    let Some(loc) = world.get::<XrLocomotion>(e).cloned() else {
        return (0.0, false);
    };
    let rig = world.get::<XrRig>(e).copied().unwrap_or_default();
    let mut state = world
        .get::<XrLocomotionState>(e)
        .copied()
        .unwrap_or(XrLocomotionState {
            snap_armed: true,
            ..Default::default()
        });
    let Some(mut t) = world.get::<Transform>(e).copied() else {
        return (0.0, false);
    };
    let head = head_local(a, &rig, rig_scale(world, e));
    let mut vignette: f32 = 0.0;

    // Turning.
    if !loc.turn.is_empty() {
        let v = a.value(&loc.turn);
        match loc.turn_mode {
            TurnMode::Snap => {
                if state.snap_armed && v.abs() > 0.7 {
                    let sign = if v > 0.0 { -1.0 } else { 1.0 };
                    turn_about_head(&mut t, head, yaw(sign * loc.snap_degrees.to_radians()));
                    state.snap_armed = false;
                } else if v.abs() < 0.3 {
                    state.snap_armed = true;
                }
            }
            TurnMode::Smooth => {
                if v != 0.0 {
                    let angle = -v * loc.smooth_degrees_per_second.to_radians() * dt;
                    turn_about_head(&mut t, head, yaw(angle));
                    vignette = vignette.max(v.abs());
                }
            }
            TurnMode::Off => {}
        }
    }

    // Stick movement on the ground plane.
    let mx = if loc.move_x.is_empty() {
        0.0
    } else {
        a.value(&loc.move_x)
    };
    let my = if loc.move_y.is_empty() {
        0.0
    } else {
        a.value(&loc.move_y)
    };
    if mx != 0.0 || my != 0.0 {
        let dir = pose::read(a, loc.direction);
        let f = flat_forward(qmul(t.rotation, dir.rotation));
        let right = Vec3::new(-f.z, 0.0, f.x);
        let mut m = add(scale(right, mx), scale(f, my));
        let len = length(m);
        if len > 1.0 {
            m = scale(m, 1.0 / len);
        }
        t.translation = add(t.translation, scale(m, loc.speed * dt));
        vignette = vignette.max(len.min(1.0));
    }

    // Teleport: aim while held, jump on release.
    let mut jumped = false;
    if !loc.teleport.is_empty() {
        if a.pressed(&loc.teleport) {
            let aim = pose::read(a, loc.teleport_aim);
            let caster = world.get_resource::<RayCaster>().copied();
            state.teleport_valid = false;
            if let (true, Some(caster)) = (aim.tracked, caster) {
                let (origin, dir) = aim_ray(&t, &aim, &rig, rig_scale(world, e));
                let flat = Vec3::new(0.0, 1.0, 0.0);
                if let Some(p) = teleport_point(world, caster.0, (origin, dir), loc.teleport_range, flat) {
                    state.teleport_point = p;
                    state.teleport_valid = true;
                }
            }
        } else if was_pressed(a, &loc.teleport) && state.teleport_valid {
            let head_world = add(t.translation, rotate(t.rotation, head));
            let p = state.teleport_point;
            t.translation = Vec3::new(
                t.translation.x + p.x - head_world.x,
                p.y,
                t.translation.z + p.z - head_world.z,
            );
            state.teleport_valid = false;
            jumped = true;
        } else {
            state.teleport_valid = false;
        }
    }

    if let Some(mut tr) = world.get_mut::<Transform>(e) {
        *tr = t;
    }
    world.entity_mut(e).insert(state);
    (vignette * loc.vignette, jumped)
}

/// The teleport aim ray in the world: where it starts and where it points. The aim pose is
/// placed in the play space as the hands are (scaled with the rig's `ViewScale`), so the ray
/// leaves the hand that is drawn.
fn aim_ray(t: &Transform, aim: &pose::Pose, rig: &XrRig, s: f32) -> (Vec3, Vec3) {
    let local = scaled(add(aim.position, Vec3::new(0.0, rig.height_offset, 0.0)), s);
    let (origin, rot) = compose(t, local, aim.rotation);
    (origin, rotate(rot, Vec3::new(0.0, 0.0, -1.0)))
}

/// Where an aim ray lands: the first hit if it faces `up` (unit; world +Y on flat ground, away
/// from a round world's centre), else straight down along `-up` from just before the hit (or
/// from the end of the ray). `None` if there is no walkable ground.
fn teleport_point(
    world: &World,
    ray: engine_core::module::RayFn,
    (origin, dir): (Vec3, Vec3),
    range: f32,
    up: Vec3,
) -> Option<Vec3> {
    let filter = RayFilter {
        exclude: None,
        skip_sensors: true,
    };
    let to3 = |v: Vec3| [v.x, v.y, v.z];
    let from3 = |v: [f32; 3]| Vec3::new(v[0], v[1], v[2]);
    let hit = ray(world, to3(origin), to3(dir), range, filter);
    let drop_from = match hit {
        Some(h) if dot(from3(h.normal), up) >= TELEPORT_MIN_UP => return Some(from3(h.point)),
        Some(h) => add(origin, scale(normalize(dir), (h.distance - 0.1).max(0.0))),
        None => add(origin, scale(normalize(dir), range)),
    };
    // 0 - up: on flat ground exactly (0, -1, 0), as before.
    let down = ray(
        world,
        to3(drop_from),
        to3(sub(Vec3::default(), up)),
        range * 2.0,
        filter,
    )?;
    (dot(from3(down.normal), up) >= TELEPORT_MIN_UP).then(|| from3(down.point))
}

fn track(world: &mut World, rigs: &BTreeMap<u64, Entity>, a: &ActionState, live: LiveOnly) {
    for (_, e) in live_ids_of::<XrTracked>(world, live) {
        let Some(&tracked) = world.get::<XrTracked>(e) else {
            continue;
        };
        let Some(&rig_e) = rigs.get(&tracked.rig.0) else {
            continue;
        };
        let p = pose::read(a, tracked.source);
        if !p.tracked {
            continue;
        }
        let rig = world.get::<XrRig>(rig_e).copied().unwrap_or_default();
        let rig_t = world.get::<Transform>(rig_e).copied().unwrap_or_default();
        let view = world.get::<engine_core::frame::ViewScale>(rig_e).copied();
        let s = view.map_or(1.0, |v| v.get());
        let local = scaled(add(p.position, Vec3::new(0.0, rig.height_offset, 0.0)), s);
        let (pos, rot) = compose(&rig_t, local, p.rotation);
        if let Some(mut t) = world.get_mut::<Transform>(e) {
            t.translation = pos;
            t.rotation = rot;
        }
        // The head and hands carry the rig's scale and cell, so cameras, sound and hands
        // on them follow it (decisions 0447 and 0379).
        if let Some(v) = view
            && world.get::<engine_core::frame::ViewScale>(e) != Some(&v)
        {
            world.entity_mut(e).insert(v);
        }
        if let Some(c) = world.get::<engine_core::frame::CellPosition>(rig_e).copied()
            && world.get::<engine_core::frame::CellPosition>(e) != Some(&c)
        {
            world.entity_mut(e).insert(c);
        }
    }
}

fn hand_motion(world: &mut World, teleported: &BTreeSet<u64>, dt: f32, live: LiveOnly) {
    for (_, e) in live_ids_of::<XrHand>(world, live) {
        let Some(t) = world.get::<Transform>(e).copied() else {
            continue;
        };
        let rig = world.get::<XrTracked>(e).map(|x| x.rig.0);
        let mut m = world.get::<XrHandMotion>(e).cloned().unwrap_or_default();
        if rig.is_some_and(|r| teleported.contains(&r)) {
            m.positions.clear();
        }
        let first_tick = m.positions.is_empty();
        m.positions.push(t.translation);
        if m.positions.len() > MOTION_TICKS {
            m.positions.remove(0);
        }
        let n = m.positions.len();
        m.velocity = if n >= 2 {
            scale(
                sub(m.positions[n - 1], m.positions[0]),
                1.0 / ((n - 1) as f32 * dt),
            )
        } else {
            Vec3::default()
        };
        m.angular_velocity = if first_tick {
            Vec3::default()
        } else {
            angular_velocity(m.last_rotation, t.rotation, dt)
        };
        m.last_rotation = t.rotation;
        world.entity_mut(e).insert(m);
    }
}

fn grab(world: &mut World, a: &ActionState, dt: f32, live: LiveOnly) {
    let hands = live_ids_of::<XrHand>(world, live);
    if hands.is_empty() {
        return;
    }
    let grabbables = ids_of::<Grabbable>(world);
    for (hand_id, he) in hands {
        let Some(hand) = world.get::<XrHand>(he).cloned() else {
            continue;
        };
        let Some(ht) = world.get::<Transform>(he).copied() else {
            continue;
        };
        let side = match world.get::<XrTracked>(he).map(|t| t.source) {
            Some(XrSource::LeftGrip | XrSource::LeftAim) => Hand::Left,
            _ => Hand::Right,
        };
        let held = grabbables
            .iter()
            .copied()
            .find(|&(_, ge)| world.get::<Held>(ge).is_some_and(|h| h.hand.0 == hand_id));
        let pressed = a.pressed(&hand.grab_action);
        match held {
            None if a.just_pressed(&hand.grab_action) => {
                // Shared with the hands module (decision 0517).
                if let Some(ge) = carry::nearest(world, &grabbables, ht.translation, hand.grab_radius)
                    && let Some(offset) = carry::grip_offset(world, ge, &ht)
                {
                    carry::attach(world, ge, hand_id, offset);
                    if let Some(mut h) = world.get_resource_mut::<XrHaptics>() {
                        h.push(HapticPulse {
                            hand: side,
                            amplitude: 0.4,
                            seconds: 0.03,
                        });
                    }
                }
            }
            None => {}
            Some((_, ge)) if !pressed => {
                let m = world.get::<XrHandMotion>(he).cloned().unwrap_or_default();
                carry::throw(world, ge, scale(m.velocity, hand.throw_scale), m.angular_velocity);
            }
            Some((_, ge)) => {
                let Some(&h) = world.get::<Held>(ge) else {
                    continue;
                };
                let (pos, rot) = carry::target_pose(&ht, &h);
                // A paused world has no step to move a body by velocity (decision 0357).
                if live.0 {
                    carry::place(world, ge, pos, rot);
                } else {
                    carry::move_to(world, ge, pos, rot, dt, None);
                }
            }
        }
    }
}

/// The body entity of a rig with [`XrCharacter`], if it exists.
fn body_of(world: &mut World, rig: Entity) -> Option<Entity> {
    let id = world.get::<XrCharacter>(rig)?.body.0;
    let mut q = world.query::<(Entity, &SceneId)>();
    q.iter(world).find(|(_, s)| s.0 == id).map(|(e, _)| e)
}

/// A body's up: what `PlanetCharacter` feels, else its own +Y.
fn body_up(world: &World, body: Entity, t: &Transform) -> Vec3 {
    match world.get::<PlanetState>(body) {
        Some(s) if length(s.up) > 0.5 => normalize(s.up),
        _ => normalize(rotate(t.rotation, Vec3::new(0.0, 1.0, 0.0))),
    }
}

/// Distance from a body's centre down to its feet (the bottom of its collider).
fn feet_depth(world: &World, body: Entity) -> f32 {
    match world.get::<Collider>(body).map(|c| &c.shape) {
        Some(ColliderShape::Capsule { half_height, radius }) => half_height + radius,
        Some(ColliderShape::Ball { radius }) => *radius,
        Some(ColliderShape::Cuboid { half_extents }) => half_extents.y,
        _ => 0.0,
    }
}

/// Rotation of `angle` radians about unit `axis`.
fn axis_angle(axis: Vec3, angle: f32) -> Quat {
    let (s, c) = (libm::sinf(angle * 0.5), libm::cosf(angle * 0.5));
    Quat {
        x: axis.x * s,
        y: axis.y * s,
        z: axis.z * s,
        w: c,
    }
}

fn arr(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn quat(q: [f32; 4]) -> Quat {
    Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    }
}

/// The shortest rotation turning unit `a` onto unit `b`.
fn arc(a: Vec3, b: Vec3) -> Quat {
    quat(engine_core::vmath::arc(arr(a), arr(b)))
}

/// `v` without its part along unit `up`.
fn flatten(v: Vec3, up: Vec3) -> Vec3 {
    sub(v, scale(up, dot(v, up)))
}

/// A rotation whose +Y is `up` and whose -Z points along `forward` (flattened).
fn upright(up: Vec3, forward: Vec3) -> Option<Quat> {
    engine_core::vmath::basis(arr(up), arr(forward)).map(quat)
}

/// The head in the world for a rig at `t`.
fn head_world(t: &Transform, a: &ActionState, rig: &XrRig, s: f32) -> Vec3 {
    add(t.translation, rotate(t.rotation, head_local(a, rig, s)))
}

/// Puts the rig on the body: upright on the body's up, its floor at the body's feet, the head
/// straight above the body's centre, facing where the body faces.
fn place_on_body(
    t: &mut Transform,
    a: &ActionState,
    (rig, s): (&XrRig, f32),
    body_t: &Transform,
    up: Vec3,
    depth: f32,
) {
    let head = head_local(a, rig, s);
    let body_fwd = rotate(body_t.rotation, Vec3::new(0.0, 0.0, -1.0));
    let head_fwd = flat_forward(pose::read(a, XrSource::Head).rotation);
    // Turn the play space so the head looks where the body faces.
    let base = upright(up, body_fwd).unwrap_or(body_t.rotation);
    let undo = conj(upright(Vec3::new(0.0, 1.0, 0.0), head_fwd).unwrap_or_default());
    t.rotation = qnormalize(qmul(base, undo));
    let feet = sub(body_t.translation, scale(up, depth));
    let flat_head = rotate(t.rotation, Vec3::new(head.x, 0.0, head.z));
    t.translation = sub(feet, flat_head);
}

/// Locomotion for a rig riding a body (before physics). Returns (vignette wanted, teleported).
fn ride(world: &mut World, e: Entity, body: Entity, a: &ActionState, dt: f32) -> (f32, bool) {
    let rig_s = rig_scale(world, e);
    let Some(loc) = world.get::<XrLocomotion>(e).cloned() else {
        return (0.0, false);
    };
    let ride = world.get::<XrCharacter>(e).copied().unwrap_or_default();
    let rig = world.get::<XrRig>(e).copied().unwrap_or_default();
    let mut state = world
        .get::<XrLocomotionState>(e)
        .copied()
        .unwrap_or(XrLocomotionState {
            snap_armed: true,
            ..Default::default()
        });
    let mut cs = world.get::<XrCharacterState>(e).copied().unwrap_or_default();
    let (Some(mut t), Some(mut bt)) = (
        world.get::<Transform>(e).copied(),
        world.get::<Transform>(body).copied(),
    ) else {
        return (0.0, false);
    };
    let up = body_up(world, body, &bt);
    let depth = feet_depth(world, body);
    if !cs.placed {
        place_on_body(&mut t, a, (&rig, rig_scale(world, e)), &bt, up, depth);
        cs.placed = true;
    }
    let mut vignette: f32 = 0.0;

    // Turning about the body's up through the head.
    if !loc.turn.is_empty() {
        let v = a.value(&loc.turn);
        let angle = match loc.turn_mode {
            TurnMode::Snap => {
                if state.snap_armed && v.abs() > 0.7 {
                    state.snap_armed = false;
                    let sign = if v > 0.0 { -1.0 } else { 1.0 };
                    sign * loc.snap_degrees.to_radians()
                } else {
                    if v.abs() < 0.3 {
                        state.snap_armed = true;
                    }
                    0.0
                }
            }
            TurnMode::Smooth => {
                vignette = vignette.max(v.abs());
                -v * loc.smooth_degrees_per_second.to_radians() * dt
            }
            TurnMode::Off => 0.0,
        };
        if angle != 0.0 {
            let q = axis_angle(up, angle);
            let pivot = head_world(&t, a, &rig, rig_s);
            t.rotation = qnormalize(qmul(q, t.rotation));
            t.translation = add(pivot, rotate(q, sub(t.translation, pivot)));
            t.translation = sub(t.translation, sub(head_world(&t, a, &rig, rig_s), pivot));
        }
    }

    // Stick movement along the body's ground.
    let mx = if loc.move_x.is_empty() {
        0.0
    } else {
        a.value(&loc.move_x)
    };
    let my = if loc.move_y.is_empty() {
        0.0
    } else {
        a.value(&loc.move_y)
    };
    let mut stick = Vec3::default();
    if mx != 0.0 || my != 0.0 {
        let dir = pose::read(a, loc.direction);
        let (_, r) = compose(&t, Vec3::default(), dir.rotation);
        let mut f = normalize(flatten(rotate(r, Vec3::new(0.0, 0.0, -1.0)), up));
        if length(f) < 0.5 {
            f = normalize(flatten(rotate(r, Vec3::new(0.0, 1.0, 0.0)), up));
        }
        let right = cross(f, up);
        let mut m = add(scale(right, mx), scale(f, my));
        let len = length(m);
        if len > 1.0 {
            m = scale(m, 1.0 / len);
        }
        stick = scale(m, loc.speed);
        vignette = vignette.max(len.min(1.0));
    }

    // Room-scale: the body steps under the head.
    let head = head_world(&t, a, &rig, rig_s);
    let head_step = if ride.follow_head {
        flatten(sub(head, bt.translation), up)
    } else {
        Vec3::default()
    };

    // Teleport: aim while held, move the body on release.
    let mut jumped = false;
    if !loc.teleport.is_empty() {
        if a.pressed(&loc.teleport) {
            let aim = pose::read(a, loc.teleport_aim);
            let caster = world.get_resource::<RayCaster>().copied();
            state.teleport_valid = false;
            if let (true, Some(caster)) = (aim.tracked, caster) {
                let (origin, dir) = aim_ray(&t, &aim, &rig, rig_s);
                if let Some(p) = teleport_point(world, caster.0, (origin, dir), loc.teleport_range, up) {
                    state.teleport_point = p;
                    state.teleport_valid = true;
                }
            }
        } else if was_pressed(a, &loc.teleport) && state.teleport_valid {
            let p = state.teleport_point;
            let new_centre = add(p, scale(up, depth + 0.02));
            let shift = sub(new_centre, bt.translation);
            bt.translation = new_centre;
            t.translation = add(t.translation, shift);
            state.teleport_valid = false;
            jumped = true;
        } else {
            state.teleport_valid = false;
        }
    }

    // The body faces where the head looks and walks where the stick and the room say.
    let head_rot = compose(&t, Vec3::default(), pose::read(a, XrSource::Head).rotation).1;
    if let Some(r) = upright(up, rotate(head_rot, Vec3::new(0.0, 0.0, -1.0))) {
        bt.rotation = r;
    }
    let step_head = if jumped { Vec3::default() } else { head_step };
    let velocity = add(stick, scale(step_head, 1.0 / dt));
    cs.body_before = bt.translation;
    cs.up_before = up;
    cs.stick_step = scale(stick, dt);
    cs.head_step = step_head;

    if let Some(mut tr) = world.get_mut::<Transform>(e) {
        *tr = t;
    }
    if let Some(mut tr) = world.get_mut::<Transform>(body) {
        *tr = bt;
    }
    let intent = MoveIntent {
        velocity,
        jump: world.get::<MoveIntent>(body).is_some_and(|i| i.jump),
    };
    world.entity_mut(body).insert(intent);
    world.entity_mut(e).insert((state, cs));
    (vignette * loc.vignette, jumped)
}

/// After physics: moves the rig by the body's walk (not by the room-scale step, which only
/// brought the body under the head), stands it on the body's new up and feet. Returns whether
/// the rig moved.
fn follow(world: &mut World, e: Entity, body: Entity, a: &ActionState) -> bool {
    let rig_s = rig_scale(world, e);
    let Some(cs) = world.get::<XrCharacterState>(e).copied() else {
        return false;
    };
    if !cs.placed {
        return false;
    }
    let rig = world.get::<XrRig>(e).copied().unwrap_or_default();
    let (Some(mut t), Some(bt)) = (
        world.get::<Transform>(e).copied(),
        world.get::<Transform>(body).copied(),
    ) else {
        return false;
    };
    let before = t;
    let up = body_up(world, body, &bt);
    let depth = feet_depth(world, body);
    // Share out what physics allowed between the stick and the room-scale step: a blocked
    // step leaves the head where it is.
    let moved = sub(bt.translation, cs.body_before);
    let along = flatten(moved, cs.up_before);
    let asked = add(cs.stick_step, cs.head_step);
    let asked_len = length(asked);
    let share = if asked_len > 1e-6 {
        (length(along) / asked_len).min(1.0)
    } else {
        0.0
    };
    t.translation = add(t.translation, sub(along, scale(cs.head_step, share)));
    // Stand upright on the body's up, turning about the head so the view does not swing.
    let rig_up = rotate(t.rotation, Vec3::new(0.0, 1.0, 0.0));
    if dot(rig_up, up) < 0.999_999 {
        let pivot = head_world(&t, a, &rig, rig_s);
        let q = arc(rig_up, up);
        t.rotation = qnormalize(qmul(q, t.rotation));
        t.translation = add(pivot, rotate(q, sub(t.translation, pivot)));
    }
    // The floor at the body's feet.
    let feet = sub(bt.translation, scale(up, depth));
    t.translation = sub(t.translation, scale(up, dot(sub(t.translation, feet), up)));
    if t == before {
        return false;
    }
    if let Some(mut tr) = world.get_mut::<Transform>(e) {
        *tr = t;
    }
    true
}

/// Objects held without a dynamic body follow their hand again after the hands moved.
fn carry_held(world: &mut World, live: LiveOnly) {
    let hands: BTreeMap<u64, Entity> = live_ids_of::<XrHand>(world, live).into_iter().collect();
    for (_, ge) in ids_of::<Held>(world) {
        let Some(&h) = world.get::<Held>(ge) else {
            continue;
        };
        if carry::is_dynamic(world, ge) {
            continue;
        }
        let Some(ht) = hands
            .get(&h.hand.0)
            .and_then(|he| world.get::<Transform>(*he))
            .copied()
        else {
            continue;
        };
        let (pos, rot) = carry::target_pose(&ht, &h);
        if let Some(mut t) = world.get_mut::<Transform>(ge) {
            t.translation = pos;
            t.rotation = rot;
        }
    }
}

/// Feedback of `Hand`s with a tracked source becomes haptic pulses on the side of the grip
/// they follow (decision 0517). Presentation only: `XrHaptics` is not simulation state.
pub(crate) fn hand_haptics(world: &mut World) {
    let events: Vec<engine_hands::Feedback> = match world.get_resource::<engine_hands::HandFeedback>() {
        Some(f) if !f.events.is_empty() => f.events.clone(),
        _ => return,
    };
    let mut ids = world.query::<(&SceneId, &engine_hands::Hand)>();
    let mut tracked = world.query::<(&SceneId, &XrTracked)>();
    let mut pulses = Vec::new();
    for f in events {
        let follow = ids
            .iter(world)
            .find(|(s, _)| s.0 == f.hand)
            .and_then(|(_, h)| match h.source {
                engine_hands::HandSource::Tracked { follow, .. } => Some(follow.0),
                _ => None,
            });
        let Some(follow) = follow else {
            continue;
        };
        let side = match tracked
            .iter(world)
            .find(|(s, _)| s.0 == follow)
            .map(|(_, t)| t.source)
        {
            Some(XrSource::LeftGrip | XrSource::LeftAim) => Hand::Left,
            Some(_) => Hand::Right,
            None => continue,
        };
        let (amplitude, seconds) = match f.kind {
            engine_hands::FeedbackKind::Touch => (0.15, 0.02),
            engine_hands::FeedbackKind::Grab => (0.4, 0.03),
            engine_hands::FeedbackKind::Release => (0.1, 0.02),
            engine_hands::FeedbackKind::Strain => (0.3 + 0.5 * f.strength, 0.08),
            engine_hands::FeedbackKind::Impact => (0.3 + 0.7 * f.strength, 0.05),
            engine_hands::FeedbackKind::Gesture => (0.2 + 0.4 * f.strength, 0.02),
        };
        pulses.push(HapticPulse {
            hand: side,
            amplitude,
            seconds,
        });
    }
    if let Some(mut h) = world.get_resource_mut::<XrHaptics>() {
        for p in pulses {
            h.push(p);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use engine_core::module::RayHit;

    fn hit(point: Vec3, normal: Vec3, distance: f32) -> RayHit {
        RayHit {
            entity: 1,
            distance,
            point: [point.x, point.y, point.z],
            normal: [normal.x, normal.y, normal.z],
            tile: None,
        }
    }

    /// A ball of radius 20 around the origin.
    fn ball(_: &World, o: [f32; 3], d: [f32; 3], range: f32, _: RayFilter) -> Option<RayHit> {
        let (o, d) = (
            Vec3::new(o[0], o[1], o[2]),
            normalize(Vec3::new(d[0], d[1], d[2])),
        );
        let b = dot(o, d);
        let c = dot(o, o) - 400.0;
        let disc = b * b - c;
        if disc < 0.0 {
            return None;
        }
        let t = -b - disc.sqrt();
        if !(0.0..=range).contains(&t) {
            return None;
        }
        let p = add(o, scale(d, t));
        Some(hit(p, normalize(p), t))
    }

    #[test]
    fn teleport_lands_on_the_side_of_a_round_world() {
        let world = World::new();
        // Standing on the equator at +x, aiming down and ahead along the ground.
        let up = Vec3::new(1.0, 0.0, 0.0);
        let origin = Vec3::new(21.5, 0.0, 0.0);
        let dir = normalize(Vec3::new(-1.0, 0.0, -1.0));
        let p = teleport_point(&world, ball, (origin, dir), 10.0, up).unwrap();
        assert!((length(p) - 20.0).abs() < 1e-3, "on the ground: {p:?}");
        // On flat-ground terms (up = +Y) the same ground is a wall, as before.
        assert!(teleport_point(&world, ball, (origin, dir), 10.0, Vec3::new(0.0, 1.0, 0.0)).is_none());
    }

    #[test]
    fn the_teleport_ray_leaves_the_scaled_hand() {
        let aim = pose::Pose {
            position: Vec3::new(0.5, 1.2, -0.2),
            rotation: Quat::default(),
            tracked: true,
        };
        let rig = XrRig { height_offset: 0.0 };
        let (origin, _) = aim_ray(&Transform::default(), &aim, &rig, 3.0);
        assert!(
            length(sub(origin, Vec3::new(1.5, 3.6, -0.6))) < 1e-5,
            "{origin:?}"
        );
    }
}

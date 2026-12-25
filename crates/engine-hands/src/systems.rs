//! The hands step: for every [`Hand`] in id order, read its recorded input, cast its ray, place
//! it, grab or release; then carry what the hands hold, in object id order. One exclusive
//! system, so the order of every write is fixed.

use crate::carry;
use crate::math::{add, angular_velocity, length, normalize, rotate, scale, sub};
use crate::*;
use engine_core::actions::ActionState;
use engine_core::active::Off;
use engine_core::builtin::{DEFAULT_DT, FixedStep, SimClock};
use engine_core::module::{EventLog, HitKind, HitKinds, RayCaster, RayFilter};
use engine_core::pointer::{self, camera_frame, screen_ray};
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_physics::components::{BodyKind, RigidBody};
use serde_json::json;
use std::collections::BTreeMap;

/// Entities with `C` that are not off, in id order.
pub(crate) fn ids_of<C: Component>(world: &mut World) -> Vec<(u64, Entity)> {
    // Most scenes have no hands: skip building the query (it allocates) every tick.
    if !engine_core::present::any::<C>(world) {
        return Vec::new();
    }
    let mut q = world.query_filtered::<(Entity, &SceneId), (With<C>, Without<Off>)>();
    let mut v: Vec<(u64, Entity)> = q.iter(world).map(|(e, id)| (id.0, e)).collect();
    v.sort_unstable_by_key(|(id, _)| *id);
    v
}

/// One hand's recorded input this tick.
struct Input {
    grip: f32,
    trigger: f32,
    depth: f32,
    /// Pointer: the pointer; pad: the stick.
    x: f32,
    y: f32,
    aspect: f32,
}

fn value(a: Option<&ActionState>, name: &str) -> f32 {
    if name.is_empty() {
        return 0.0;
    }
    a.map_or(0.0, |a| a.value(name))
}

fn read_input(a: Option<&ActionState>, source: &HandSource) -> Input {
    let p = pointer::read(a);
    let (grip, trigger, depth, x, y) = match source {
        HandSource::Pointer {
            grip, trigger, depth, ..
        } => (value(a, grip), value(a, trigger), value(a, depth), p.x, p.y),
        HandSource::Pad {
            aim_x,
            aim_y,
            grip,
            trigger,
            depth,
            ..
        } => (
            value(a, grip),
            value(a, trigger),
            value(a, depth),
            value(a, aim_x),
            value(a, aim_y),
        ),
        HandSource::Tracked { grip, trigger, .. } => (value(a, grip), value(a, trigger), 0.0, 0.0, 0.0),
    };
    Input {
        grip: grip.clamp(0.0, 1.0),
        trigger: trigger.clamp(0.0, 1.0),
        depth,
        x,
        y,
        aspect: p.aspect,
    }
}

/// The entity a hand points from: its camera (the lowest-id camera for 0) or the tracked
/// entity it follows.
pub(crate) fn source_entity(world: &mut World, source: &HandSource) -> Option<Entity> {
    match source {
        HandSource::Tracked { follow, .. } => entity_of(world, follow.0),
        HandSource::Pointer { camera, .. } | HandSource::Pad { camera, .. } => {
            if *camera != 0 {
                return entity_of(world, *camera);
            }
            let mut q = world.query::<(Entity, &SceneId, &engine_core::spatial::Camera)>();
            q.iter(world).min_by_key(|(_, s, _)| s.0).map(|(e, ..)| e)
        }
    }
}

/// The reach of `hand` in the world (decisions 0447 and 0886): its own times the `ViewScale`
/// of the camera or tracked entity it follows. Grabbing, dropping what trails too far, strain
/// and gestures all use it, so a scaled viewer keeps what it holds.
pub(crate) fn world_reach(world: &mut World, hand: &Hand) -> (f32, f32) {
    let view = source_entity(world, &hand.source).map_or(1.0, |e| engine_core::frame::view_scale(world, e));
    (hand.reach() * view, view)
}

pub(crate) fn entity_of(world: &mut World, id: u64) -> Option<Entity> {
    if id == 0 {
        return None;
    }
    let mut q = world.query::<(Entity, &SceneId)>();
    q.iter(world).find(|(_, s)| s.0 == id).map(|(e, _)| e)
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn arr(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

pub(crate) fn kind_of(world: &World, e: Entity) -> TargetKind {
    match HitKinds::of(world, e) {
        Some(HitKind::Body) => TargetKind::Body,
        Some(HitKind::Ground) => TargetKind::Ground,
        Some(HitKind::Agent) => TargetKind::Agent,
        Some(HitKind::Fluid) => TargetKind::Fluid,
        None => match world.get::<RigidBody>(e).map(|b| b.kind) {
            Some(BodyKind::Dynamic | BodyKind::Kinematic) => TargetKind::Body,
            _ => TargetKind::Ground,
        },
    }
}

/// Records feedback for the devices and as an engine event.
fn feedback(
    world: &mut World,
    tick: u64,
    hand: u64,
    kind: FeedbackKind,
    object: u64,
    strength: f32,
    detail: serde_json::Value,
) {
    let strength = strength.clamp(0.0, 1.0);
    if let Some(mut f) = world.get_resource_mut::<HandFeedback>() {
        f.push(Feedback { hand, kind, strength });
    }
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        let mut detail = detail;
        if let Some(o) = detail.as_object_mut() {
            o.insert("strength".into(), json!(strength));
        }
        log.push(
            tick,
            kind.event(),
            Some(hand),
            (object != 0).then_some(object),
            detail,
        );
    }
}

fn kind_detail(t: &HandTarget) -> serde_json::Value {
    json!({ "kind": t.kind.name(), "point": [t.point.x, t.point.y, t.point.z] })
}

pub(crate) fn hands_tick(world: &mut World) {
    let live = engine_core::time::LiveOnly::of(world);
    let mut hands = ids_of::<Hand>(world);
    // In a paused tick only `WhilePaused` hands move (decision 0357).
    if live.0 {
        hands.retain(|&(_, e)| !live.skips(world, e));
    }
    if let Some(mut f) = world.get_resource_mut::<HandFeedback>() {
        f.events.clear();
    }
    let_go_of_gone_hands(world);
    if hands.is_empty() {
        return;
    }
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let caster = world.get_resource::<RayCaster>().copied();
    // Collisions of the last step, for impact feedback: (entity, other).
    let contacts: Vec<(u64, u64)> = world.get_resource::<EventLog>().map_or(Vec::new(), |log| {
        log.of_tick(tick.saturating_sub(1))
            .filter(|e| e.kind == "collision_started")
            .filter_map(|e| Some((e.entity?, e.other?)))
            .collect()
    });
    let grabbables = ids_of::<Grabbable>(world);
    for &(id, he) in &hands {
        step_hand(world, id, he, &grabbables, caster, &contacts, dt, tick);
    }
    carry_all(world, &hands, dt, tick, live.0);
}

/// Objects held by a hand entity that no longer exists (deleted, a player who left; decision
/// 0886) are let go where they are; a second hand that still exists takes over. Without this
/// their `Held` stayed and nothing could pick them up again. A hand that is only switched off
/// keeps what it holds.
fn let_go_of_gone_hands(world: &mut World) {
    let gone = |world: &World, hand: u64| engine_core::fields::find(world, &hand.to_string()).is_none();
    for (_, obj) in ids_of::<Held>(world) {
        let Some(held) = world.get::<Held>(obj).copied() else {
            continue;
        };
        if let Some(s) = world.get::<HeldSecond>(obj).copied()
            && gone(world, s.hand.0)
        {
            world.entity_mut(obj).remove::<HeldSecond>();
        }
        if !gone(world, held.hand.0) {
            continue;
        }
        match world.get::<HeldSecond>(obj).copied() {
            Some(s) => {
                world.entity_mut(obj).remove::<HeldSecond>();
                world.entity_mut(obj).insert(Held {
                    hand: s.hand,
                    offset_translation: s.offset_translation,
                    offset_rotation: s.offset_rotation,
                });
            }
            None => {
                world.entity_mut(obj).remove::<Held>();
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn step_hand(
    world: &mut World,
    id: u64,
    he: Entity,
    grabbables: &[(u64, Entity)],
    caster: Option<RayCaster>,
    contacts: &[(u64, u64)],
    dt: f32,
    tick: u64,
) {
    let Some(hand) = world.get::<Hand>(he).cloned() else {
        return;
    };
    // The viewer's size and cell (decisions 0447 and 0379): reach and the pointing ray grow
    // with the `ViewScale` of the camera or tracked entity the hand follows, and rays start in
    // its cell.
    let source = source_entity(world, &hand.source);
    let (cell, view) = source.map_or(([0; 3], 1.0), |e| {
        (
            engine_core::frame::cell_of(world, e),
            engine_core::frame::view_scale(world, e),
        )
    });
    let reach = hand.reach() * view;
    let input = read_input(world.get_resource::<ActionState>(), &hand.source);
    let first = world.get::<HandState>(he).is_none();
    let mut st = world.get::<HandState>(he).cloned().unwrap_or(HandState {
        cursor_x: 0.5,
        cursor_y: 0.5,
        ..Default::default()
    });
    let command = world.get::<HandCommand>(he).copied();
    if command.is_some() {
        world.entity_mut(he).remove::<HandCommand>();
    }
    let holding = entity_of(world, st.holding).filter(|&e| {
        world.get::<Held>(e).is_some_and(|h| h.hand.0 == id)
            || world.get::<HeldSecond>(e).is_some_and(|h| h.hand.0 == id)
    });
    if holding.is_none() {
        st.holding = 0;
        st.held_by_code = false;
    }

    // The ray and the hand's pose.
    let (origin, dir, tracked_pose) = match &hand.source {
        HandSource::Pointer { camera, .. } | HandSource::Pad { camera, .. } => {
            if let HandSource::Pad { .. } = hand.source {
                st.cursor_x = (st.cursor_x + input.x * PAD_CURSOR_SPEED * dt).clamp(0.0, 1.0);
                st.cursor_y = (st.cursor_y - input.y * PAD_CURSOR_SPEED * dt).clamp(0.0, 1.0);
            } else {
                st.cursor_x = input.x;
                st.cursor_y = input.y;
            }
            let cam = (*camera != 0).then_some(*camera);
            match camera_frame(world, cam, st.cursor_x, st.cursor_y, input.aspect) {
                Some(frame) => {
                    let r = screen_ray(&frame, st.cursor_x, st.cursor_y);
                    (v3(r.origin), normalize(v3(r.direction)), None)
                }
                None => (st.ray_origin, st.ray_direction, None),
            }
        }
        HandSource::Tracked { follow, .. } => {
            let t = entity_of(world, follow.0).and_then(|e| world.get::<Transform>(e).copied());
            match t {
                Some(t) => (
                    t.translation,
                    normalize(rotate(t.rotation, Vec3::new(0.0, 0.0, -1.0))),
                    Some(t),
                ),
                None => (st.position, st.ray_direction, None),
            }
        }
    };
    st.ray_origin = origin;
    st.ray_direction = dir;
    let held_id = holding.and_then(|e| world.get::<SceneId>(e)).map(|s| s.0);
    let hit = match caster {
        Some(_) if length(dir) > 0.5 => engine_core::frame::raycast(
            world,
            engine_core::frame::CellPoint::new(cell, arr(origin)),
            arr(dir),
            RAY_RANGE * view,
            RayFilter {
                exclude: held_id,
                skip_sensors: true,
            },
        ),
        _ => None,
    };
    let mut target = HandTarget::default();
    let mut target_entity = None;
    if let Some(h) = hit {
        target_entity = entity_of(world, h.entity);
        target = HandTarget {
            entity: h.entity,
            point: v3(h.point),
            normal: v3(h.normal),
            distance: h.distance,
            kind: target_entity.map_or(TargetKind::Ground, |e| kind_of(world, e)),
            grabbable: h.distance <= reach
                && target_entity.is_some_and(|e| world.get::<Grabbable>(e).is_some()),
        };
    }

    // Pull while holding (pointer and pad): the wheel or the depth axis.
    match hand.source {
        HandSource::Pointer { .. } => st.pull -= input.depth * POINTER_DEPTH_STEP,
        HandSource::Pad { .. } => st.pull -= input.depth * PAD_DEPTH_SPEED * dt,
        HandSource::Tracked { .. } => {}
    }
    st.pull = st.pull.clamp(0.0, reach);
    let (position, rotation) = match tracked_pose {
        Some(t) => (t.translation, t.rotation),
        None if matches!(hand.source, HandSource::Tracked { .. }) => (st.position, st.rotation),
        // A pointer or pad hand has no turn of its own: what it carries keeps its rotation.
        None => {
            let p = match (holding.is_some(), hit) {
                (true, Some(_)) => sub(
                    add(target.point, scale(target.normal, st.lift)),
                    scale(dir, st.pull),
                ),
                (true, None) => add(origin, scale(dir, length(sub(st.position, origin)))),
                (false, Some(_)) => target.point,
                (false, None) => add(origin, scale(dir, reach)),
            };
            (p, Quat::default())
        }
    };

    // Motion history, as the headset module keeps it.
    if first {
        st.positions.clear();
    }
    st.positions.push(position);
    if st.positions.len() > MOTION_TICKS {
        st.positions.remove(0);
    }
    let n = st.positions.len();
    st.velocity = if n >= 2 {
        scale(
            sub(st.positions[n - 1], st.positions[0]),
            1.0 / ((n - 1) as f32 * dt),
        )
    } else {
        Vec3::default()
    };
    st.angular_velocity = if first {
        Vec3::default()
    } else {
        angular_velocity(st.rotation, rotation, dt)
    };
    st.position = position;
    st.rotation = rotation;
    let was_gripping = st.grip > 0.5;
    st.grip = input.grip;
    st.trigger = input.trigger;
    let gripping = st.grip > 0.5;
    let hand_t = Transform {
        translation: position,
        rotation,
        ..Default::default()
    };

    // Release: the grip let go (unless code holds), or code says so.
    let mut holding = holding;
    if let Some(obj) = holding {
        let let_go = command.is_some_and(|c| c.release) || (!st.held_by_code && !gripping);
        if let_go {
            release(world, id, obj, &st, hand.strength(), tick, false);
            st.holding = 0;
            st.held_by_code = false;
            st.straining = false;
            holding = None;
        }
    }

    // Grab: the grip closed, or code names an object.
    if holding.is_none() {
        let by_code = command
            .and_then(|c| entity_of(world, c.grab))
            .filter(|&e| world.get::<Grabbable>(e).is_some());
        let candidate = if by_code.is_some() {
            by_code
        } else if gripping && !was_gripping {
            let near = match hand.source {
                HandSource::Tracked { .. } => carry::nearest(world, grabbables, position, reach),
                _ => None,
            };
            near.or_else(|| target_entity.filter(|_| target.grabbable))
        } else {
            None
        };
        if gripping && !was_gripping || by_code.is_some() {
            let tracked = matches!(hand.source, HandSource::Tracked { .. });
            let grabbed = candidate.and_then(|obj| take(world, id, obj, &hand_t, tracked).then_some(obj));
            if let Some(obj) = grabbed {
                st.holding = world.get::<SceneId>(obj).map_or(0, |s| s.0);
                st.held_by_code = by_code.is_some();
                if !matches!(hand.source, HandSource::Tracked { .. }) {
                    st.lift = lift_of(world, obj, caster, reach);
                    st.pull = 0.0;
                }
                st.straining = false;
                st.touching = 0;
            }
            // A grab reaches the game with what was under the hand, taken or not.
            let mut detail = kind_detail(&target);
            if let Some(o) = detail.as_object_mut() {
                o.insert("grabbed".into(), json!(grabbed.is_some()));
                o.insert("target".into(), json!(target.entity));
            }
            let object = if st.holding != 0 {
                st.holding
            } else {
                target.entity
            };
            feedback(
                world,
                tick,
                id,
                FeedbackKind::Grab,
                object,
                if grabbed.is_some() { 0.6 } else { 0.2 },
                detail,
            );
        }
    }

    // Touch: the hand comes onto something it could grab.
    if st.holding == 0 {
        let touching = if target.grabbable { target.entity } else { 0 };
        if touching != 0 && touching != st.touching {
            feedback(
                world,
                tick,
                id,
                FeedbackKind::Touch,
                touching,
                0.2,
                kind_detail(&target),
            );
        }
        st.touching = touching;
    }

    // Impact: what the hand carries hit something in the last step.
    if st.holding != 0 {
        let held = st.holding;
        if let Some(&(a, b)) = contacts.iter().find(|(a, b)| *a == held || *b == held) {
            let other = if a == held { b } else { a };
            let speed = holding
                .and_then(|e| world.get::<engine_core::builtin::Velocity>(e))
                .map_or(0.0, |v| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt());
            feedback(
                world,
                tick,
                id,
                FeedbackKind::Impact,
                held,
                speed / hand.strength(),
                json!({ "other": other }),
            );
        }
    }

    world.entity_mut(he).insert((st, target));
}

/// How high `obj` stands over what is under it (straight down), plus [`LIFT_MARGIN`]: a
/// pointer or pad hand carries it that high over the surface under the cursor.
fn lift_of(world: &World, obj: Entity, caster: Option<RayCaster>, reach: f32) -> f32 {
    let (Some(_), Some(t)) = (caster, world.get::<Transform>(obj)) else {
        return LIFT_MARGIN;
    };
    let exclude = world.get::<SceneId>(obj).map(|s| s.0);
    let down = engine_core::frame::raycast(
        world,
        engine_core::frame::CellPoint::new(engine_core::frame::cell_of(world, obj), arr(t.translation)),
        [0.0, -1.0, 0.0],
        reach,
        RayFilter {
            exclude,
            skip_sensors: true,
        },
    );
    down.map_or(0.0, |h| h.distance) + LIFT_MARGIN
}

/// Hand `hand` takes `obj` at `hand_t`: as [`Held`] if nobody holds it, as [`HeldSecond`] if
/// one hand already does. False when it cannot.
fn take(world: &mut World, hand: u64, obj: Entity, hand_t: &Transform, tracked: bool) -> bool {
    let offset = if tracked {
        carry::grip_offset(world, obj, hand_t)
    } else {
        // A pointer or pad hand carries the object's centre and keeps its rotation.
        match (world.get::<Grabbable>(obj), world.get::<Transform>(obj)) {
            (Some(g), Some(t)) => Some((Vec3::default(), if g.snap { Quat::default() } else { t.rotation })),
            _ => None,
        }
    };
    let Some(offset) = offset else {
        return false;
    };
    match world.get::<Held>(obj) {
        None => {
            carry::attach(world, obj, hand, offset);
            true
        }
        Some(h) if h.hand.0 != hand && world.get::<HeldSecond>(obj).is_none() => {
            world.entity_mut(obj).insert(HeldSecond {
                hand: SceneRef(hand),
                offset_translation: offset.0,
                offset_rotation: offset.1,
            });
            true
        }
        _ => false,
    }
}

/// Hand `hand` lets go of `obj`. The first hand's release hands the object to the second; the
/// last throws it with the hand's motion (at most `strength` m/s).
fn release(
    world: &mut World,
    hand: u64,
    obj: Entity,
    st: &HandState,
    strength: f32,
    tick: u64,
    dropped: bool,
) {
    let object = world.get::<SceneId>(obj).map_or(0, |s| s.0);
    let second = world.get::<HeldSecond>(obj).copied();
    match second {
        Some(s) if s.hand.0 == hand => {
            world.entity_mut(obj).remove::<HeldSecond>();
        }
        Some(s) => {
            world.entity_mut(obj).remove::<HeldSecond>();
            world.entity_mut(obj).insert(Held {
                hand: s.hand,
                offset_translation: s.offset_translation,
                offset_rotation: s.offset_rotation,
            });
        }
        None => {
            let mut v = st.velocity;
            let speed = length(v);
            if speed > strength {
                v = scale(v, strength / speed);
            }
            carry::throw(world, obj, v, st.angular_velocity);
        }
    }
    feedback(
        world,
        tick,
        hand,
        FeedbackKind::Release,
        object,
        length(st.velocity) / strength,
        json!({ "dropped": dropped }),
    );
}

/// Carries every object a [`Hand`] holds, in object id order: to where its hand wants it, or
/// to the middle of where two hands want it. Reports strain, and drops what trails beyond reach.
/// `place`: a paused tick, where held objects are put where the hands want them, since no
/// physics step would move them by velocity (decision 0357).
pub(crate) fn carry_all(world: &mut World, hands: &[(u64, Entity)], dt: f32, tick: u64, place: bool) {
    let by_id: BTreeMap<u64, Entity> = hands.iter().copied().collect();
    for (_, obj) in ids_of::<Held>(world) {
        let Some(&held) = world.get::<Held>(obj) else {
            continue;
        };
        let Some(&he) = by_id.get(&held.hand.0) else {
            continue; // held by the headset module's own hand
        };
        let Some(st) = world.get::<HandState>(he).cloned() else {
            continue;
        };
        if st.holding != world.get::<SceneId>(obj).map_or(0, |s| s.0) {
            continue;
        }
        let Some(hand) = world.get::<Hand>(he).cloned() else {
            continue;
        };
        let hand_t = Transform {
            translation: st.position,
            rotation: st.rotation,
            ..Default::default()
        };
        let (mut pos, rot) = carry::target_pose(&hand_t, &held);
        if let Some(second) = world.get::<HeldSecond>(obj).copied()
            && let Some(s2) = by_id.get(&second.hand.0).and_then(|e| world.get::<HandState>(*e))
        {
            let t2 = Transform {
                translation: s2.position,
                rotation: s2.rotation,
                ..Default::default()
            };
            let as_held = Held {
                hand: second.hand,
                offset_translation: second.offset_translation,
                offset_rotation: second.offset_rotation,
            };
            let (p2, _) = carry::target_pose(&t2, &as_held);
            pos = scale(add(pos, p2), 0.5);
        }
        let cur = world.get::<Transform>(obj).map_or(pos, |t| t.translation);
        let off = length(sub(pos, cur));
        let (reach, view) = world_reach(world, &hand);
        if off > reach {
            let mut st = st;
            release(world, held.hand.0, obj, &st, hand.strength(), tick, true);
            st.holding = 0;
            st.held_by_code = false;
            st.straining = false;
            world.entity_mut(he).insert(st);
            continue;
        }
        let wanted = if place {
            carry::place(world, obj, pos, rot);
            0.0
        } else {
            carry::move_to(world, obj, pos, rot, dt, Some(hand.strength()))
        };
        let straining = off > STRAIN_DISTANCE * view || wanted > hand.strength();
        if straining && !st.straining {
            let object = world.get::<SceneId>(obj).map_or(0, |s| s.0);
            feedback(
                world,
                tick,
                held.hand.0,
                FeedbackKind::Strain,
                object,
                off / hand.reach(),
                json!({ "off": off }),
            );
        }
        if straining != st.straining
            && let Some(mut s) = world.get_mut::<HandState>(he)
        {
            s.straining = straining;
        }
    }
}

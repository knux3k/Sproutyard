//! The gestures step (decision 0609): after the hands step, for every [`Hand`] with
//! [`HandGestures`] in id order, turn this tick's [`HandState`] and [`HandTarget`] into one
//! integer [`Sample`] (a tracked hand from its motion, a pointer or pad from its cursor and the
//! chords of [`crate::gestures::SCREEN_TABLE`]), run the recognisers, then the pairs, and log
//! what was found. One exclusive system, so the order of every write is fixed.
//!
//! Ownership: each hand's [`HandGestureState`] is copied out of the world into a local `Vec`
//! for the tick (pairs need two hands' states at once), changed there, and put back at the
//! end. The recognisers borrow those copies; nothing is shared between ticks except the
//! components.

use crate::gestures::*;
use crate::math::flat_forward;
use crate::recognize::{self, Found, Frame, Prepared};
use crate::systems::{entity_of, ids_of, kind_of, source_entity, world_reach};
use crate::*;
use engine_core::actions::ActionState;
use engine_core::builtin::{DEFAULT_DT, FixedStep, SimClock};
use engine_core::module::{EventLog, RayCaster, RayFilter};
use engine_core::scene::SceneId;
use engine_core::spatial::{Camera, Transform};
use serde_json::{Value, json};

/// Metres (float) to millimetres (integer), rounded. Positions within a cell stay far inside
/// `i32` (a cell is kilometres, not thousands of kilometres).
fn mm(v: f32) -> i32 {
    (v * 1000.0).round().clamp(-2.0e9, 2.0e9) as i32
}

fn mm3(v: Vec3) -> [i32; 3] {
    [mm(v.x), mm(v.y), mm(v.z)]
}

/// An amount 0..1 as per mille.
fn pm(v: f32) -> i32 {
    (v.clamp(0.0, 1.0) * 1000.0).round() as i32
}

fn value(a: Option<&ActionState>, name: &str) -> f32 {
    if name.is_empty() {
        return 0.0;
    }
    a.map_or(0.0, |a| a.value(name))
}

fn scaled(dir: [i32; 3], mm: i32) -> [i32; 3] {
    dir.map(|v| (i64::from(v) * i64::from(mm) / 1000) as i32)
}

fn add(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [
        a[0].saturating_add(b[0]),
        a[1].saturating_add(b[1]),
        a[2].saturating_add(b[2]),
    ]
}

/// The viewer of a hand: its camera (pointer, pad) or the lowest-id camera (tracked).
fn viewer(world: &mut World, hand: &Hand) -> Option<Entity> {
    match &hand.source {
        HandSource::Tracked { .. } => {
            let mut q = world.query::<(Entity, &SceneId, &Camera)>();
            q.iter(world).min_by_key(|(_, s, _)| s.0).map(|(e, ..)| e)
        }
        other => source_entity(world, other),
    }
}

/// The viewer's heading as a [`Frame`].
fn frame_of(world: &World, viewer: Option<Entity>) -> Frame {
    let Some(t) = viewer.and_then(|e| world.get::<Transform>(e)) else {
        return Frame::default();
    };
    let f = flat_forward(t.rotation);
    Frame {
        right: [pm_signed(-f.z), 0, pm_signed(f.x)],
        forward: [pm_signed(f.x), 0, pm_signed(f.z)],
    }
}

/// The viewer's right, up and back (towards the viewer) in the world for `hand`: the heading
/// that templates and scripted gestures are drawn in.
pub fn viewer_axes(world: &mut World, hand: &Hand) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let v = viewer(world, hand);
    let f = frame_of(world, v);
    let r = f.right.map(|x| x as f32 / 1000.0);
    let b = f.forward.map(|x| -x as f32 / 1000.0);
    (r, [0.0, 1.0, 0.0], b)
}

fn pm_signed(v: f32) -> i32 {
    (v.clamp(-1.0, 1.0) * 1000.0).round() as i32
}

/// One hand during the tick: its ids, its state (a copy), and this tick's samples.
struct Live {
    id: u64,
    entity: Entity,
    pair: u64,
    state: HandGestureState,
    now: Sample,
    before: Sample,
    /// `both` mode: the mirrored second hand.
    twin: Option<(Sample, Sample)>,
    found: Vec<Found>,
    fresh: bool,
}

pub(crate) fn gestures_tick(world: &mut World) {
    let live = engine_core::time::LiveOnly::of(world);
    let mut hands = ids_of::<HandGestures>(world);
    hands.retain(|&(_, e)| world.get::<Hand>(e).is_some());
    if live.0 {
        hands.retain(|&(_, e)| !live.skips(world, e));
    }
    if hands.is_empty() {
        return;
    }
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let tps = if dt > 0.0 {
        (1.0 / dt).round().max(1.0) as i32
    } else {
        60
    };
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let templates: Vec<Prepared> = world
        .get_resource::<GestureTemplates>()
        .map(recognize::prepare)
        .unwrap_or_default();

    let mut all: Vec<Live> = Vec::with_capacity(hands.len());
    for &(id, e) in &hands {
        if let Some(mut h) = sample_hand(world, id, e, tps) {
            if !h.fresh {
                let frame = {
                    let hand = world.get::<Hand>(e).cloned().unwrap_or_default();
                    let v = viewer(world, &hand);
                    frame_of(world, v)
                };
                if h.twin.is_none() {
                    let now = h.now;
                    recognize::one_hand(&mut h.state, &now, &frame, &templates, tps, tick, &mut h.found);
                } else {
                    // In `both` mode the device is two hands: no one-hand gestures.
                    h.state.move_on = false;
                }
            }
            all.push(h);
        }
    }

    // Pairs: a hand naming another evaluates the pair when its id is the lower, or when the
    // other hand does not name it back.
    for i in 0..all.len() {
        if all[i].fresh {
            continue;
        }
        if let Some((twin_now, twin_before)) = all[i].twin {
            let (now, before) = (all[i].now, all[i].before);
            let h = &mut all[i];
            recognize::pair(
                &mut h.state,
                &now,
                &before,
                &twin_now,
                &twin_before,
                (0, HandShape::Open, &[]),
                &templates,
                tps,
                tick,
                &mut h.found,
            );
            continue;
        }
        let (id, pair) = (all[i].id, all[i].pair);
        if pair == 0 || pair == id {
            continue;
        }
        let Some(j) = all
            .iter()
            .position(|o| o.id == pair && !o.fresh && o.twin.is_none())
        else {
            continue;
        };
        if pair < id && all[j].pair == id {
            continue; // the other hand owns it
        }
        let (b_now, b_before) = (all[j].now, all[j].before);
        let b_ended_tick = all[j].state.ended_tick;
        let b_ended_shape = all[j].state.ended_shape;
        let b_path = all[j].state.ended_path.clone();
        let (now, before) = (all[i].now, all[i].before);
        let h = &mut all[i];
        let mut found = Vec::new();
        recognize::pair(
            &mut h.state,
            &now,
            &before,
            &b_now,
            &b_before,
            (b_ended_tick, b_ended_shape, &b_path),
            &templates,
            tps,
            tick,
            &mut found,
        );
        // Two hands: both feel it; the owner reports it, naming the other.
        for f in &mut found {
            f.detail.insert("hands".into(), json!([id, pair]));
        }
        h.found.extend(found);
        if all[i].found.iter().any(|f| f.detail.contains_key("hands")) {
            let pulses: Vec<i32> = all[i]
                .found
                .iter()
                .filter(|f| f.detail.contains_key("hands"))
                .map(|f| f.strength)
                .collect();
            if let Some(mut fb) = world.get_resource_mut::<HandFeedback>() {
                for s in pulses {
                    fb.push(Feedback {
                        hand: pair,
                        kind: FeedbackKind::Gesture,
                        strength: s as f32 / 1000.0,
                    });
                }
            }
        }
    }

    for h in all {
        report(world, tick, h.id, &h.found);
        let mut state = h.state;
        state.last = h.now;
        if let Some((twin, _)) = h.twin {
            state.twin = twin;
        }
        for f in &h.found {
            state.recent.push(HandGesture {
                tick,
                name: f.name.clone(),
                stage: f.stage,
                strength: f.strength,
                target: f.target,
                kind: f.kind,
                place: f.place,
            });
        }
        state
            .recent
            .retain(|g| tick.saturating_sub(g.tick) <= RECENT_TICKS);
        let extra = state.recent.len().saturating_sub(RECENT);
        state.recent.drain(..extra);
        world.entity_mut(h.entity).insert(state);
    }
}

/// Logs each gesture as the engine event `hand_gesture` (hand as `entity`, what it was on as
/// `other`) and as a feedback pulse for the hand's device.
fn report(world: &mut World, tick: u64, hand: u64, found: &[Found]) {
    if found.is_empty() {
        return;
    }
    if let Some(mut fb) = world.get_resource_mut::<HandFeedback>() {
        for f in found {
            fb.push(Feedback {
                hand,
                kind: FeedbackKind::Gesture,
                strength: f.strength as f32 / 1000.0,
            });
        }
    }
    let Some(mut log) = world.get_resource_mut::<EventLog>() else {
        return;
    };
    for f in found {
        let mut detail = f.detail.clone();
        detail.insert("name".into(), json!(f.name));
        detail.insert("stage".into(), json!(f.stage.name()));
        detail.insert("strength".into(), json!(f64::from(f.strength) / 1000.0));
        detail.insert("kind".into(), json!(f.kind.name()));
        detail.insert(
            "point".into(),
            json!([
                f64::from(f.place[0]) / 1000.0,
                f64::from(f.place[1]) / 1000.0,
                f64::from(f.place[2]) / 1000.0
            ]),
        );
        log.push(
            tick,
            "hand_gesture",
            Some(hand),
            (f.target != 0).then_some(f.target),
            Value::Object(detail),
        );
    }
}

/// This tick's sample of one hand (and its twin in `both` mode), with the state carried in.
/// `fresh`: the hand has no state yet, so this tick only starts it.
fn sample_hand(world: &mut World, id: u64, e: Entity, tps: i32) -> Option<Live> {
    let hand = world.get::<Hand>(e)?.clone();
    let config = world.get::<HandGestures>(e)?.clone();
    let hs = world.get::<HandState>(e)?.clone();
    let target = world.get::<HandTarget>(e).copied().unwrap_or_default();
    let fresh = world.get::<HandGestureState>(e).is_none();
    let mut st = world.get::<HandGestureState>(e).cloned().unwrap_or_default();
    let was_both = st.both_on;
    let mut grip = pm(hs.grip);
    let trigger = pm(hs.trigger);
    let before = st.last;
    let (reach, _) = world_reach(world, &hand);
    let viewer_e = viewer(world, &hand);
    let frame = frame_of(world, viewer_e);

    let mut s = Sample {
        place: mm3(hs.position),
        trigger,
        target: target.entity,
        kind: target.kind,
        holding: hs.holding,
        air: true,
        ..Default::default()
    };
    let mut twin = None;
    match &hand.source {
        HandSource::Tracked { follow, .. } => {
            s.pos = mm3(hs.position);
            s.spin = mm3(hs.angular_velocity);
            let follow_e = entity_of(world, follow.0);
            tracked_contact(world, &mut st, &mut s, &before, follow_e, hs.holding, fresh, tps);
            s.near = nearest_any(world, hs.position, reach);
        }
        HandSource::Pointer { .. } | HandSource::Pad { .. } => {
            let a = world.get_resource::<ActionState>();
            let push = pm(value(a, &config.push));
            let cupped = value(a, &config.cup) > 0.5;
            let both = value(a, &config.both) > 0.5;
            s.air = config.air.is_empty() || value(a, &config.air) > 0.5;
            s.near = if target.grabbable { target.entity } else { 0 };
            if cupped && grip < BAND_HOLD {
                grip = CUP_GRIP;
            }
            let cursor = [pm(hs.cursor_x), pm(hs.cursor_y)];
            let (dx, dy) = if fresh {
                (0, 0)
            } else {
                (cursor[0] - st.cursor[0], cursor[1] - st.cursor[1])
            };
            st.cursor = cursor;
            // Across the view is SCREEN_SPAN_MM; up on the screen is up in the world.
            let across = dx * SCREEN_SPAN_MM / 1000;
            let up = -dy * SCREEN_SPAN_MM / 1000;
            if both {
                if !st.both_on {
                    st.both_on = true;
                    st.both_gap = BOTH_GAP_MM;
                    st.both_centre = st.plane;
                }
                st.both_gap = (st.both_gap + across).max(0);
                let half = scaled(frame.right, st.both_gap / 2);
                s.pos = add(st.both_centre, half.map(|v| -v));
                let mut t = s;
                t.pos = add(st.both_centre, half);
                // Up turns the first hand forward round the line between them, the second back.
                let rate = up * BOTH_ROLL_MRAD / SCREEN_SPAN_MM * tps;
                s.spin = scaled(frame.right, rate);
                t.spin = scaled(frame.right, -rate);
                twin = Some(t);
            } else {
                st.both_on = false;
                st.plane = add(st.plane, add(scaled(frame.right, across), [0, up, 0]));
                s.pos = st.plane;
                let reach_mm = mm(reach);
                if push >= 10 && target.entity != 0 && mm(target.distance) <= reach_mm {
                    s.contact = true;
                    s.depth = push * PUSH_DEPTH_MM / 1000;
                    s.normal = recognize::unit(mm3(target.normal));
                    s.pos = add(st.plane, scaled(s.normal, -s.depth));
                }
            }
        }
    }
    s.grip = grip;
    s.band = GripBand::of(grip, st.band);
    s.shape = HandShape::of(s.band, trigger);
    st.band = s.band;
    st.shape = s.shape;
    if fresh {
        s.vel = [0; 3];
    } else {
        s.vel = recognize::sub(s.pos, before.pos).map(|v| v.saturating_mul(tps));
    }
    // Entering or leaving `both` moves the hand by half the gap at once: not a motion.
    let before = if was_both != st.both_on {
        Sample { pos: s.pos, ..before }
    } else {
        before
    };
    if fresh || was_both != st.both_on {
        s.vel = [0; 3];
    }
    let twin = twin.map(|mut t: Sample| {
        t.grip = s.grip;
        t.band = s.band;
        t.shape = s.shape;
        // The twin's tick before: its own, or where it starts when `both` just began.
        let tb = if was_both { st.twin } else { t };
        t.vel = recognize::sub(t.pos, tb.pos).map(|v| v.saturating_mul(tps));
        (t, tb)
    });
    if twin.is_none() {
        st.twin = Sample::default();
    }
    Some(Live {
        id,
        entity: e,
        pair: config.pair,
        state: st,
        now: s,
        before,
        twin,
        found: Vec::new(),
        fresh,
    })
}

/// Scene id of the nearest `Grabbable` whose centre is within `reach` of `at`, held or not.
fn nearest_any(world: &mut World, at: Vec3, reach: f32) -> u64 {
    let mut q = world.query::<(&SceneId, &Grabbable, &Transform)>();
    let mut best: Option<(f32, u64)> = None;
    for (id, _, t) in q.iter(world) {
        let d = crate::math::length(crate::math::sub(t.translation, at));
        // Ties go to the lower id, whatever order the query gives.
        if d <= reach && best.is_none_or(|(bd, bid)| d < bd || (d == bd && id.0 < bid)) {
            best = Some((d, id.0));
        }
    }
    best.map_or(0, |b| b.1)
}

/// A tracked hand's contact: it enters a surface by passing through it this tick (a ray from
/// where it was to where it is), and stays in while it is behind that surface's plane.
#[allow(clippy::too_many_arguments)]
fn tracked_contact(
    world: &World,
    st: &mut HandGestureState,
    s: &mut Sample,
    before: &Sample,
    follow: Option<Entity>,
    holding: u64,
    fresh: bool,
    tps: i32,
) {
    let behind = |st: &HandGestureState, pos: [i32; 3]| -> i32 {
        let d = recognize::sub(st.surface_point, pos);
        let n = st.surface_normal;
        ((i64::from(d[0]) * i64::from(n[0])
            + i64::from(d[1]) * i64::from(n[1])
            + i64::from(d[2]) * i64::from(n[2]))
            / 1000) as i32
    };
    if before.contact && st.surface_entity != 0 {
        let depth = behind(st, s.pos);
        if depth > 0 {
            s.contact = true;
            s.depth = depth;
            s.normal = st.surface_normal;
            s.target = st.surface_entity;
            s.kind = st.surface_kind;
            return;
        }
        st.surface_entity = 0;
        return;
    }
    st.surface_entity = 0;
    if fresh || world.get_resource::<RayCaster>().is_none() {
        return;
    }
    let step = recognize::sub(s.pos, before.pos);
    let l = recognize::len(step);
    // A hand put somewhere (a jump) did not pass through what lies between.
    if l == 0 || i64::from(l) * i64::from(tps) > i64::from(JUMP_SPEED) {
        return;
    }
    let from = before.pos.map(|v| v as f32 / 1000.0);
    let dir = step.map(|v| v as f32 / l as f32);
    let cell = follow.map_or([0; 3], |e| engine_core::frame::cell_of(world, e));
    let hit = engine_core::frame::raycast(
        world,
        engine_core::frame::CellPoint::new(cell, from),
        dir,
        l as f32 / 1000.0,
        RayFilter {
            exclude: (holding != 0).then_some(holding),
            skip_sensors: true,
        },
    );
    // A ray that starts inside a collider hits at once: the hand did not come in through it.
    let Some(hit) = hit.filter(|h| h.distance > 0.0) else {
        return;
    };
    st.surface_point = [mm(hit.point[0]), mm(hit.point[1]), mm(hit.point[2])];
    st.surface_normal = recognize::unit([mm(hit.normal[0]), mm(hit.normal[1]), mm(hit.normal[2])]);
    let depth = behind(st, s.pos);
    if depth <= 0 {
        return;
    }
    let hit_e = {
        // `entity_of` needs `&mut World`; a read-only search here.
        let mut found = None;
        for (e, sid) in world
            .iter_entities()
            .filter_map(|r| r.get::<SceneId>().map(|s| (r.id(), s.0)))
        {
            if sid == hit.entity {
                found = Some(e);
                break;
            }
        }
        found
    };
    st.surface_entity = hit.entity;
    st.surface_kind = hit_e.map_or(TargetKind::Ground, |e| kind_of(world, e));
    s.contact = true;
    s.depth = depth;
    s.normal = st.surface_normal;
    s.target = hit.entity;
    s.kind = st.surface_kind;
}

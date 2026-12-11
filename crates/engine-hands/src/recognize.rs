//! The gesture recognisers (decision 0609): plain integer arithmetic over one [`Sample`] a tick
//! and the state the hand keeps, with no world access, so every device, a replay and a lockstep
//! peer reach the same gestures, and the tests drive them with hand-made samples.
//!
//! Ownership: the caller owns each hand's [`HandGestureState`] (a component) and lends it here
//! as `&mut`; samples are small `Copy` values passed by reference. What is found is pushed to a
//! caller-owned `Vec<Found>`, so nothing here allocates per tick except the bounded paths.

use crate::TargetKind;
use crate::gestures::*;
use serde_json::{Map, Value, json};

/// A gesture found this tick, before the caller logs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    pub stage: GestureStage,
    /// Per mille, 0..=1000.
    pub strength: i32,
    pub target: u64,
    pub kind: TargetKind,
    pub place: [i32; 3],
    /// What else the gesture tells (a depth, a path, a direction), in metres and seconds.
    pub detail: Map<String, Value>,
}

/// The viewer's heading: its right and its forward along the ground, per mille. Templates and
/// a pointer's plane are in this frame, so "a circle in front of you" is the same circle
/// whichever way the viewer turned, and looking down does not tilt it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub right: [i32; 3],
    pub forward: [i32; 3],
}

impl Default for Frame {
    fn default() -> Self {
        Frame {
            right: [1000, 0, 0],
            forward: [0, 0, -1000],
        }
    }
}

/// A template made ready: its path resampled and scaled like a drawn path.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    pub name: String,
    pub hands: u8,
    pub shape: Option<HandShape>,
    pub band: Option<GripBand>,
    pub points: Vec<[i32; 3]>,
    pub tolerance: i32,
}

/// Makes the scene's templates ready; a template with fewer than two points, or a shape or
/// band name that does not exist, is left out (the module's check reports it at load).
pub fn prepare(t: &GestureTemplates) -> Vec<Prepared> {
    t.templates
        .iter()
        .filter_map(|g| {
            let shape = match g.shape.as_str() {
                "" => None,
                s => Some(HandShape::parse(s)?),
            };
            let band = match g.band.as_str() {
                "" => None,
                s => Some(GripBand::parse(s)?),
            };
            let mm: Vec<[i32; 3]> = g
                .path
                .iter()
                .map(|p| [mm_of(p[0]), mm_of(p[1]), mm_of(p[2])])
                .collect();
            let points = normalized(&mm)?;
            Some(Prepared {
                name: g.name.clone(),
                hands: g.hands.clamp(1, 2),
                shape,
                band,
                points,
                tolerance: if g.tolerance > 0 {
                    g.tolerance
                } else {
                    TEMPLATE_TOLERANCE
                },
            })
        })
        .collect()
}

/// Metres to millimetres, rounded (a template is authored in any scale; only its shape counts).
fn mm_of(m: f32) -> i32 {
    (m * 1000.0).round().clamp(-1.0e9, 1.0e9) as i32
}

pub fn sub(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [
        a[0].saturating_sub(b[0]),
        a[1].saturating_sub(b[1]),
        a[2].saturating_sub(b[2]),
    ]
}

fn dot(a: [i32; 3], b: [i32; 3]) -> i64 {
    i64::from(a[0]) * i64::from(b[0]) + i64::from(a[1]) * i64::from(b[1]) + i64::from(a[2]) * i64::from(b[2])
}

/// Integer square root (floor), exact for every `i64` that is not negative.
pub fn isqrt(v: i64) -> i64 {
    if v <= 0 {
        return 0;
    }
    // Newton's method from an estimate above the root; it only ever goes down. In i128, so
    // `x + v / x` cannot overflow.
    let v = i128::from(v);
    let mut x = v;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + v / x) / 2;
    }
    x as i64
}

pub fn len(a: [i32; 3]) -> i32 {
    isqrt(dot(a, a)).min(i64::from(i32::MAX)) as i32
}

/// `a` scaled to length 1000, or zero.
pub fn unit(a: [i32; 3]) -> [i32; 3] {
    let l = i64::from(len(a));
    if l == 0 {
        return [0; 3];
    }
    [
        (i64::from(a[0]) * 1000 / l) as i32,
        (i64::from(a[1]) * 1000 / l) as i32,
        (i64::from(a[2]) * 1000 / l) as i32,
    ]
}

/// `v` along a per-mille direction, in `v`'s units.
fn along(v: [i32; 3], dir: [i32; 3]) -> i32 {
    (dot(v, dir) / 1000) as i32
}

fn per_mille(v: i64, full: i64) -> i32 {
    if full <= 0 {
        return 0;
    }
    (v.max(0) * 1000 / full).min(1000) as i32
}

fn metres(p: [i32; 3]) -> Value {
    json!([
        f64::from(p[0]) / 1000.0,
        f64::from(p[1]) / 1000.0,
        f64::from(p[2]) / 1000.0
    ])
}

/// Adds `p` to `path` when it is at least `step` mm from the last point; a full path drops
/// every other point (so it keeps the whole course at half the detail).
fn push_point(path: &mut Vec<[i32; 3]>, p: [i32; 3], step: i32, cap: usize) {
    if path.last().is_some_and(|&l| len(sub(p, l)) < step) {
        return;
    }
    if path.len() >= cap {
        let kept: Vec<[i32; 3]> = path.iter().copied().step_by(2).collect();
        *path = kept;
    }
    path.push(p);
}

/// `path` resampled to [`TEMPLATE_POINTS`] points evenly along its length, moved to its centre
/// and scaled so its largest coordinate is 1000. `None` for a path with no length.
pub fn normalized(path: &[[i32; 3]]) -> Option<Vec<[i32; 3]>> {
    let n = TEMPLATE_POINTS;
    let total: i64 = path.windows(2).map(|w| i64::from(len(sub(w[1], w[0])))).sum();
    if path.len() < 2 || total == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    let mut seg = 0;
    let mut walked: i64 = 0; // length of the segments before `seg`
    for i in 0..n {
        let at = total * i as i64 / (n as i64 - 1);
        while seg + 2 < path.len() && walked + i64::from(len(sub(path[seg + 1], path[seg]))) < at {
            walked += i64::from(len(sub(path[seg + 1], path[seg])));
            seg += 1;
        }
        let (a, b) = (path[seg], path[seg + 1]);
        let l = i64::from(len(sub(b, a))).max(1);
        let k = (at - walked).clamp(0, l);
        out.push([
            a[0] + (i64::from(b[0] - a[0]) * k / l) as i32,
            a[1] + (i64::from(b[1] - a[1]) * k / l) as i32,
            a[2] + (i64::from(b[2] - a[2]) * k / l) as i32,
        ]);
    }
    let c = [0, 1, 2].map(|j| (out.iter().map(|p| i64::from(p[j])).sum::<i64>() / n as i64) as i32);
    let size = out
        .iter()
        .map(|p| sub(*p, c).iter().map(|v| v.abs()).max().unwrap_or(0))
        .max()
        .unwrap_or(0);
    if size == 0 {
        return None;
    }
    Some(
        out.iter()
            .map(|p| sub(*p, c).map(|v| (i64::from(v) * 1000 / i64::from(size)) as i32))
            .collect(),
    )
}

/// Mean distance between two normalized paths (per mille of their size).
pub fn path_distance(a: &[[i32; 3]], b: &[[i32; 3]]) -> i32 {
    if a.len() != b.len() || a.is_empty() {
        return i32::MAX;
    }
    let sum: i64 = a.iter().zip(b).map(|(p, q)| i64::from(len(sub(*p, *q)))).sum();
    (sum / a.len() as i64) as i32
}

/// A world path (mm) in the viewer's frame: x right, y up, z towards the viewer.
fn in_frame(path: &[[i32; 3]], f: &Frame) -> Vec<[i32; 3]> {
    let back = f.forward.map(|v| -v);
    path.iter()
        .map(|&p| [along(p, f.right), p[1], along(p, back)])
        .collect()
}

/// The best template for `path` (normalized, viewer frame) among those for `hands` hands that
/// the shape and band allow, with its distance.
fn best<'a>(
    templates: &'a [Prepared],
    hands: u8,
    shape: HandShape,
    band: GripBand,
    paths: &[&[[i32; 3]]],
) -> Option<(&'a Prepared, i32)> {
    templates
        .iter()
        .filter(|t| {
            t.hands == hands && t.shape.is_none_or(|s| s == shape) && t.band.is_none_or(|b| band >= b)
        })
        .filter_map(|t| {
            // Two hands: the second hand traces the path mirrored left to right.
            let d = paths
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if i == 0 {
                        path_distance(p, &t.points)
                    } else {
                        let mirrored: Vec<[i32; 3]> = t.points.iter().map(|q| [-q[0], q[1], q[2]]).collect();
                        path_distance(p, &mirrored)
                    }
                })
                .max()?;
            (d <= t.tolerance).then_some((t, d))
        })
        .min_by_key(|(_, d)| *d)
}

fn found(name: &str, stage: GestureStage, strength: i32, s: &Sample) -> Found {
    Found {
        name: name.to_string(),
        stage,
        strength: strength.clamp(0, 1000),
        target: s.target,
        kind: s.kind,
        place: s.place,
        detail: Map::new(),
    }
}

fn with(mut f: Found, key: &str, v: Value) -> Found {
    f.detail.insert(key.to_string(), v);
    f
}

/// One hand's tick: contacts (press, stroke, poke, scoop), the pinch and motions (draw, strike,
/// fan, one-hand templates). `st.last` must still hold the tick before; the caller stores `s`
/// there afterwards. `tps` is ticks per second.
pub fn one_hand(
    st: &mut HandGestureState,
    s: &Sample,
    frame: &Frame,
    templates: &[Prepared],
    tps: i32,
    tick: u64,
    out: &mut Vec<Found>,
) {
    let p = st.last;
    let speed = len(s.vel);
    let jump = speed > JUMP_SPEED;
    // Motion first: a poke ending this tick then marks the motion that leaves the surface.
    motion(st, s, &p, speed, jump, frame, templates, tps, tick, out);
    contact(st, s, &p, jump, out);
    pinch(st, s, &p, out);
}

fn contact(st: &mut HandGestureState, s: &Sample, p: &Sample, jump: bool, out: &mut Vec<Found>) {
    if s.contact && !p.contact {
        st.touch_ticks = 0;
        st.touch_depth = 0;
        st.touch_travel = 0;
        // How fast the hand came in: its speed against the surface's normal.
        st.touch_speed = -along(s.vel, s.normal);
        st.touch_shape = s.shape;
        st.touch_volume = 0;
        st.touch_path.clear();
        st.touch_path.push(s.place);
        st.press_on = false;
        st.press_next = PRESS_MIN_MM;
        st.stroke_on = false;
    }
    if s.contact {
        st.touch_ticks = st.touch_ticks.saturating_add(1);
        st.touch_depth = st.touch_depth.max(s.depth);
        if p.contact && !jump {
            // Sideways: the move with its part along the normal taken out.
            let d = sub(s.pos, p.pos);
            let n = along(d, s.normal);
            let side = sub(d, s.normal.map(|v| (i64::from(v) * i64::from(n) / 1000) as i32));
            let lateral = len(side);
            st.touch_travel = st.touch_travel.saturating_add(lateral);
            if s.shape == HandShape::Cup && matches!(s.kind, TargetKind::Ground | TargetKind::Fluid) {
                let v = i64::from(s.depth.max(0)) * i64::from(lateral) * CUP_WIDTH_MM;
                st.touch_volume = st.touch_volume.saturating_add(v);
            }
        }
        push_point(&mut st.touch_path, s.place, 20, PATH_POINTS);
        if s.shape == HandShape::Open && !st.stroke_on {
            if st.touch_travel >= STROKE_MIN_MM {
                st.stroke_on = true;
                out.push(found("stroke", GestureStage::Begin, 0, s));
            } else if s.depth >= st.press_next {
                let stage = if st.press_on {
                    GestureStage::More
                } else {
                    GestureStage::Begin
                };
                st.press_on = true;
                st.press_next = s.depth - s.depth % PRESS_STEP_MM + PRESS_STEP_MM;
                let f = found(
                    "press",
                    stage,
                    per_mille(i64::from(s.depth), i64::from(PRESS_FULL_MM)),
                    s,
                );
                out.push(with(f, "depth", json!(f64::from(s.depth) / 1000.0)));
            }
        }
    }
    if p.contact && !s.contact {
        // Reported where the contact was, not where the hand went.
        let at = Sample {
            place: st.touch_path.last().copied().unwrap_or(p.place),
            ..*p
        };
        if st.stroke_on {
            let path: Vec<Value> = st.touch_path.iter().map(|&q| metres(q)).collect();
            let f = found(
                "stroke",
                GestureStage::Done,
                per_mille(i64::from(st.touch_travel), i64::from(STROKE_FULL_MM)),
                &at,
            );
            let f = with(f, "length", json!(f64::from(st.touch_travel) / 1000.0));
            out.push(with(f, "path", Value::Array(path)));
        } else if st.press_on {
            let f = found(
                "press",
                GestureStage::Done,
                per_mille(i64::from(st.touch_depth), i64::from(PRESS_FULL_MM)),
                &at,
            );
            out.push(with(f, "depth", json!(f64::from(st.touch_depth) / 1000.0)));
        }
        if st.touch_shape == HandShape::Point
            && st.touch_ticks <= POKE_TICKS
            && st.touch_speed >= POKE_SPEED
            && st.touch_travel < STROKE_MIN_MM
        {
            st.move_poked = true;
            let f = found(
                "poke",
                GestureStage::Done,
                per_mille(i64::from(st.touch_speed), i64::from(POKE_FULL)),
                &at,
            );
            out.push(with(f, "speed", json!(f64::from(st.touch_speed) / 1000.0)));
        }
        if st.touch_shape == HandShape::Cup && st.touch_volume >= SCOOP_MIN_MM3 {
            let f = found(
                "scoop",
                GestureStage::Done,
                per_mille(st.touch_volume, SCOOP_FULL_MM3),
                &at,
            );
            // mm^3 to litres.
            out.push(with(f, "volume", json!(st.touch_volume as f64 / 1.0e6)));
        }
    }
}

fn pinch(st: &mut HandGestureState, s: &Sample, p: &Sample, out: &mut Vec<Found>) {
    if s.shape == HandShape::Pinch && matches!(p.shape, HandShape::Open | HandShape::Cup) && !st.pinch_on {
        st.pinch_on = true;
        out.push(found("pinch", GestureStage::Begin, s.trigger, s));
    } else if st.pinch_on && s.shape != HandShape::Pinch {
        st.pinch_on = false;
        out.push(found("pinch", GestureStage::Done, p.trigger, s));
    }
}

#[allow(clippy::too_many_arguments)]
fn motion(
    st: &mut HandGestureState,
    s: &Sample,
    p: &Sample,
    speed: i32,
    jump: bool,
    frame: &Frame,
    templates: &[Prepared],
    tps: i32,
    tick: u64,
    out: &mut Vec<Found>,
) {
    let counts = s.air && s.holding == 0;
    if st.move_on && (jump || !counts) {
        // A jump or a hand that stopped counting ends the motion with nothing to show.
        st.move_on = false;
    }
    if st.move_on && s.shape != st.move_shape {
        finish_motion(st, s, frame, templates, tps, tick, out);
    }
    if !st.move_on {
        if counts && !jump && speed >= MOVE_MIN_SPEED {
            st.move_on = true;
            st.move_shape = s.shape;
            st.move_ticks = 1;
            st.move_len = len(sub(s.pos, p.pos));
            st.move_peak = speed;
            st.move_still = 0;
            st.move_start = p.pos;
            st.move_path.clear();
            st.move_path.push(p.pos);
            st.move_path.push(s.pos);
            st.move_places.clear();
            st.move_places.push(p.place);
            st.move_places.push(s.place);
            st.move_touched = s.contact;
            st.move_poked = false;
        }
        return;
    }
    st.move_ticks = st.move_ticks.saturating_add(1);
    st.move_len = st.move_len.saturating_add(len(sub(s.pos, p.pos)));
    st.move_peak = st.move_peak.max(speed);
    st.move_touched |= s.contact;
    push_point(&mut st.move_path, s.pos, 10, MOTION_POINTS);
    push_point(&mut st.move_places, s.place, 20, PATH_POINTS);
    if speed < MOVE_MIN_SPEED {
        st.move_still += 1;
        if st.move_still >= MOVE_STILL_TICKS {
            finish_motion(st, s, frame, templates, tps, tick, out);
        }
    } else {
        st.move_still = 0;
    }
}

fn finish_motion(
    st: &mut HandGestureState,
    s: &Sample,
    frame: &Frame,
    templates: &[Prepared],
    tps: i32,
    tick: u64,
    out: &mut Vec<Found>,
) {
    st.move_on = false;
    let start = st.move_start;
    let end = st.move_path.last().copied().unwrap_or(s.pos);
    let net = len(sub(end, start));
    let moving = i64::from(st.move_ticks.saturating_sub(st.move_still).max(1));
    let avg = (i64::from(st.move_len) * i64::from(tps) / moving) as i32;
    let dir = unit(sub(end, start));
    let viewed = normalized(&in_frame(&st.move_path, frame));
    st.ended_tick = tick;
    st.ended_shape = st.move_shape;
    st.ended_path = viewed.clone().unwrap_or_default();
    let at = Sample {
        place: st.move_places.last().copied().unwrap_or(s.place),
        ..*s
    };
    // A hand put somewhere in a tick or two is not a gesture.
    if moving < i64::from(MOVE_MIN_TICKS) {
        return;
    }
    // A template the game added wins over the first set's reading of the same motion.
    if let Some(path) = &viewed
        && let Some((t, d)) = best(templates, 1, st.move_shape, s.band, &[path])
    {
        let f = found(&t.name, GestureStage::Done, 1000 - d.clamp(0, 1000), &at);
        out.push(with(f, "distance", json!(f64::from(d) / 1000.0)));
        return;
    }
    let direction = json!([
        f64::from(dir[0]) / 1000.0,
        f64::from(dir[1]) / 1000.0,
        f64::from(dir[2]) / 1000.0
    ]);
    match st.move_shape {
        HandShape::Fist if st.move_peak >= STRIKE_SPEED && st.move_len >= STRIKE_MIN_MM => {
            let f = found(
                "strike",
                GestureStage::Done,
                per_mille(i64::from(st.move_peak), i64::from(STRIKE_FULL)),
                &at,
            );
            let f = with(f, "direction", direction);
            out.push(with(f, "speed", json!(f64::from(st.move_peak) / 1000.0)));
        }
        HandShape::Open
            if !st.move_touched
                && avg >= FAN_SPEED
                && st.move_len >= FAN_MIN_MM
                && i64::from(net) * 10 >= i64::from(st.move_len) * 7 =>
        {
            let f = found(
                "fan",
                GestureStage::Done,
                per_mille(i64::from(avg), i64::from(FAN_FULL)),
                &at,
            );
            let f = with(f, "direction", direction);
            out.push(with(f, "speed", json!(f64::from(avg) / 1000.0)));
        }
        // Into a surface and out again is a poke, not a line: on a surface a draw must travel.
        HandShape::Point
            if !st.move_poked
                && st.move_len >= DRAW_MIN_MM
                && (!st.move_touched || st.touch_travel >= DRAW_MIN_MM) =>
        {
            let points: Vec<Value> = st.move_places.iter().map(|&q| metres(q)).collect();
            let f = found(
                "draw",
                GestureStage::Done,
                per_mille(i64::from(st.move_len), i64::from(STROKE_FULL_MM)),
                &at,
            );
            let f = with(f, "surface", json!(st.move_touched));
            out.push(with(f, "points", Value::Array(points)));
        }
        _ => {}
    }
}

/// A pair's tick (clap, cup, wring, pull apart, two-hand templates), kept on the owning
/// hand's state `st`. `a` and `b` are this tick's samples of the two hands, `pa` and `pb` the
/// tick before's; `b_ended` is the other hand's last finished motion (tick, shape, path).
#[allow(clippy::too_many_arguments)]
pub fn pair(
    st: &mut HandGestureState,
    a: &Sample,
    pa: &Sample,
    b: &Sample,
    pb: &Sample,
    b_ended: (u64, HandShape, &[[i32; 3]]),
    templates: &[Prepared],
    tps: i32,
    tick: u64,
    out: &mut Vec<Found>,
) {
    let gap = sub(b.pos, a.pos);
    let sep = len(gap);
    let before = len(sub(pb.pos, pa.pos));
    // Hands that met exactly have no line between them: use the tick before's.
    let axis = if sep > 0 {
        unit(gap)
    } else {
        unit(sub(pb.pos, pa.pos))
    };
    let mid = Sample {
        place: [0, 1, 2].map(|j| ((i64::from(a.place[j]) + i64::from(b.place[j])) / 2) as i32),
        ..*a
    };
    let jump = len(a.vel) > JUMP_SPEED || len(b.vel) > JUMP_SPEED;

    // Clap: two open hands meet fast, each coming towards the other.
    if sep >= CLAP_OPEN_MM {
        st.clap_age = 0;
    } else {
        st.clap_age = st.clap_age.saturating_add(1);
    }
    let open = a.shape == HandShape::Open && b.shape == HandShape::Open;
    if open && !jump && sep <= CLAP_SHUT_MM && before > CLAP_SHUT_MM && st.clap_age <= CLAP_TICKS {
        let ca = along(a.vel, axis);
        let cb = -along(b.vel, axis);
        if ca >= CLAP_EACH && cb >= CLAP_EACH && ca + cb >= CLAP_SPEED {
            let f = found(
                "clap",
                GestureStage::Done,
                per_mille(i64::from(ca + cb), i64::from(CLAP_FULL)),
                &mid,
            );
            out.push(with(f, "speed", json!(f64::from(ca + cb) / 1000.0)));
        }
    }

    // Cup: two cupped hands held together and still.
    let cupped = a.shape == HandShape::Cup
        && b.shape == HandShape::Cup
        && sep <= CUP_DIST_MM
        && len(a.vel) < STILL_SPEED
        && len(b.vel) < STILL_SPEED;
    if cupped {
        st.cup_ticks = st.cup_ticks.saturating_add(1);
        if st.cup_ticks >= CUP_TICKS && !st.cup_on {
            st.cup_on = true;
            out.push(found("cup", GestureStage::Begin, 0, &mid));
        }
    } else {
        if st.cup_on {
            let f = found(
                "cup",
                GestureStage::Done,
                per_mille(i64::from(st.cup_ticks), i64::from(CUP_FULL_TICKS)),
                &mid,
            );
            out.push(with(
                f,
                "seconds",
                json!(f64::from(st.cup_ticks) / f64::from(tps.max(1))),
            ));
        }
        st.cup_on = false;
        st.cup_ticks = 0;
    }

    // Wring: two fists close together, turning the other way round the line between them.
    if a.shape == HandShape::Fist && b.shape == HandShape::Fist && sep <= WRING_DIST_MM && sep > 0 {
        let per_tick = |spin: [i32; 3]| along(spin, axis) / tps.max(1);
        st.wring_a = st.wring_a.saturating_add(per_tick(a.spin));
        st.wring_b = st.wring_b.saturating_add(per_tick(b.spin));
        st.wring_ticks = st.wring_ticks.saturating_add(1);
        let (wa, wb) = (st.wring_a, st.wring_b);
        let against = (wa >= WRING_EACH_MRAD && wb <= -WRING_EACH_MRAD)
            || (wa <= -WRING_EACH_MRAD && wb >= WRING_EACH_MRAD);
        let total = (wa - wb).abs();
        if against && total >= WRING_TOTAL_MRAD {
            let f = found(
                "wring",
                GestureStage::Done,
                per_mille(i64::from(total), 2 * i64::from(WRING_TOTAL_MRAD)),
                &mid,
            );
            out.push(with(f, "angle", json!(f64::from(total) / 1000.0)));
            st.wring_a = 0;
            st.wring_b = 0;
            st.wring_ticks = 0;
        } else if st.wring_ticks > WRING_TICKS {
            st.wring_a = 0;
            st.wring_b = 0;
            st.wring_ticks = 0;
        }
    } else {
        st.wring_a = 0;
        st.wring_b = 0;
        st.wring_ticks = 0;
    }

    // Pull apart: both hands holding on one thing, moving away from each other.
    let on = |hand: &Sample, thing: u64| thing != 0 && (hand.holding == thing || hand.near == thing);
    let thing = if on(b, a.holding) {
        a.holding
    } else if on(a, b.holding) {
        b.holding
    } else if a.target != 0 && a.target == b.target {
        a.target
    } else {
        0
    };
    if thing != 0 && a.band >= GripBand::Hold && b.band >= GripBand::Hold {
        if !st.pull_on {
            st.pull_on = true;
            st.pull_base = sep;
            st.pull_done = false;
        }
        let grown = sep - st.pull_base;
        if !st.pull_done && grown >= PULL_MM {
            st.pull_done = true;
            let f = Found {
                target: thing,
                ..found(
                    "pull_apart",
                    GestureStage::Done,
                    per_mille(i64::from(grown), i64::from(PULL_FULL_MM)),
                    &mid,
                )
            };
            out.push(with(f, "distance", json!(f64::from(grown) / 1000.0)));
        }
    } else {
        st.pull_on = false;
    }

    // Two-hand templates: both hands finished a motion, close together in time, one of them now.
    let (b_tick, b_shape, b_path) = b_ended;
    let fresh = st.ended_tick == tick || b_tick == tick;
    let close = st.ended_tick.abs_diff(b_tick) <= u64::from(PAIR_TICKS);
    if fresh
        && close
        && st.ended_tick != 0
        && b_tick != 0
        && st.ended_shape == b_shape
        && !st.ended_path.is_empty()
        && !b_path.is_empty()
    {
        let mine = st.ended_path.clone();
        if let Some((t, d)) = best(templates, 2, b_shape, a.band.min(b.band), &[&mine, b_path]) {
            let f = found(&t.name, GestureStage::Done, 1000 - d.clamp(0, 1000), &mid);
            out.push(with(f, "distance", json!(f64::from(d) / 1000.0)));
            // Used once.
            st.ended_tick = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TPS: i32 = 60;

    fn open_at(pos: [i32; 3]) -> Sample {
        Sample {
            pos,
            place: pos,
            air: true,
            ..Default::default()
        }
    }

    /// Runs `samples` through one hand (velocity from the sample before) and returns the
    /// names and stages found.
    fn run(samples: &[Sample], templates: &[Prepared]) -> Vec<(String, GestureStage)> {
        let mut st = HandGestureState::default();
        let mut out = Vec::new();
        let mut last = samples[0];
        st.last = last;
        for (i, s) in samples.iter().enumerate().skip(1) {
            let mut s = *s;
            s.vel = sub(s.pos, last.pos).map(|v| v * TPS);
            s.band = GripBand::of(s.grip, st.band);
            s.shape = HandShape::of(s.band, s.trigger);
            st.band = s.band;
            one_hand(&mut st, &s, &Frame::default(), templates, TPS, i as u64, &mut out);
            st.last = s;
            last = s;
        }
        out.into_iter().map(|f| (f.name, f.stage)).collect()
    }

    fn done(found: &[(String, GestureStage)]) -> Vec<&str> {
        found
            .iter()
            .filter(|(_, s)| *s == GestureStage::Done)
            .map(|(n, _)| n.as_str())
            .collect()
    }

    /// A line of samples from `a` to `b` over `ticks`, then `still` ticks at `b`.
    fn line(base: Sample, a: [i32; 3], b: [i32; 3], ticks: i32, still: i32) -> Vec<Sample> {
        let mut v: Vec<Sample> = (0..=ticks)
            .map(|i| {
                let p = [0, 1, 2].map(|j| a[j] + (b[j] - a[j]) * i / ticks);
                Sample {
                    pos: p,
                    place: p,
                    ..base
                }
            })
            .collect();
        for _ in 0..still {
            v.push(Sample {
                pos: b,
                place: b,
                ..base
            });
        }
        v
    }

    /// A press or poke into a floor at y = 0 (normal up): down to `depth` over `ticks`, back.
    fn into_floor(grip: i32, depth: i32, ticks: i32) -> Vec<Sample> {
        let mut v = Vec::new();
        let down: Vec<i32> = (0..=ticks).map(|i| 100 - (100 + depth) * i / ticks).collect();
        let up: Vec<i32> = (0..=ticks).map(|i| -depth + (100 + depth) * i / ticks).collect();
        for y in down.iter().chain(&[-depth; 5]).chain(up.iter()) {
            v.push(Sample {
                pos: [0, *y, 0],
                place: [0, *y, 0],
                grip,
                contact: *y < 0,
                depth: -*y,
                normal: [0, 1000, 0],
                kind: TargetKind::Ground,
                air: true,
                ..Default::default()
            });
        }
        v
    }

    #[test]
    fn grip_bands_keep_a_margin_before_falling_back() {
        assert_eq!(GripBand::of(0, GripBand::Open), GripBand::Open);
        assert_eq!(GripBand::of(150, GripBand::Open), GripBand::Touch);
        assert_eq!(GripBand::of(420, GripBand::Touch), GripBand::Hold);
        // Just below hold's entry, within the margin: still hold.
        assert_eq!(GripBand::of(370, GripBand::Hold), GripBand::Hold);
        assert_eq!(GripBand::of(340, GripBand::Hold), GripBand::Touch);
        assert_eq!(GripBand::of(950, GripBand::Squeeze), GripBand::Crush);
        assert_eq!(GripBand::of(880, GripBand::Crush), GripBand::Crush);
        assert_eq!(GripBand::of(860, GripBand::Crush), GripBand::Squeeze);
    }

    #[test]
    fn shapes_come_from_band_and_trigger() {
        assert_eq!(HandShape::of(GripBand::Open, 0), HandShape::Open);
        assert_eq!(HandShape::of(GripBand::Touch, 0), HandShape::Cup);
        assert_eq!(HandShape::of(GripBand::Hold, 0), HandShape::Point);
        assert_eq!(HandShape::of(GripBand::Open, 800), HandShape::Pinch);
        assert_eq!(HandShape::of(GripBand::Crush, 800), HandShape::Fist);
    }

    #[test]
    fn integer_helpers_are_exact() {
        assert_eq!(isqrt(0), 0);
        assert_eq!(isqrt(99), 9);
        assert_eq!(isqrt(100), 10);
        assert_eq!(isqrt(i64::MAX), 3_037_000_499);
        assert_eq!(len([3, 4, 0]), 5);
        assert_eq!(unit([0, 0, -7]), [0, 0, -1000]);
    }

    #[test]
    fn a_press_goes_in_with_pulses_and_a_shallow_one_does_not_fire() {
        let found = run(&into_floor(0, 40, 10), &[]);
        let stages: Vec<GestureStage> = found
            .iter()
            .filter(|(n, _)| n == "press")
            .map(|(_, s)| *s)
            .collect();
        assert_eq!(stages.first(), Some(&GestureStage::Begin));
        assert!(stages.contains(&GestureStage::More), "{found:?}");
        assert_eq!(done(&found), ["press"]);
        assert!(run(&into_floor(0, 5, 10), &[]).is_empty());
    }

    #[test]
    fn a_fast_pointing_hand_pokes_and_a_slow_one_does_not() {
        assert_eq!(done(&run(&into_floor(1000, 20, 3), &[])), ["poke"]);
        let slow = run(&into_floor(1000, 20, 60), &[]);
        assert!(!done(&slow).contains(&"poke"), "{slow:?}");
    }

    #[test]
    fn a_stroke_travels_and_a_short_one_stays_a_press() {
        let base = Sample {
            contact: true,
            depth: 15,
            normal: [0, 1000, 0],
            kind: TargetKind::Ground,
            air: true,
            ..Default::default()
        };
        let mut v = vec![open_at([0, 50, 0])];
        v.extend(line(base, [0, -15, 0], [300, -15, 0], 30, 0));
        v.push(open_at([300, 50, 0]));
        assert_eq!(done(&run(&v, &[])), ["stroke"]);
        let mut short = vec![open_at([0, 50, 0])];
        short.extend(line(base, [0, -15, 0], [20, -15, 0], 10, 0));
        short.push(open_at([20, 50, 0]));
        assert_eq!(done(&run(&short, &[])), ["press"]);
    }

    #[test]
    fn a_cupped_hand_scoops_through_ground_but_not_above_it() {
        let base = Sample {
            grip: CUP_GRIP,
            contact: true,
            depth: 50,
            normal: [0, 1000, 0],
            kind: TargetKind::Ground,
            air: true,
            ..Default::default()
        };
        let above = Sample {
            contact: false,
            depth: 0,
            ..base
        };
        let mut v = vec![Sample {
            pos: [0, 50, 0],
            ..above
        }];
        v.extend(line(base, [0, -50, 0], [300, -50, 0], 20, 0));
        v.push(Sample {
            pos: [300, 50, 0],
            ..above
        });
        assert_eq!(done(&run(&v, &[])), ["scoop"]);
        let over = line(above, [0, 30, 0], [300, 30, 0], 20, 4);
        assert!(done(&run(&over, &[])).is_empty());
    }

    #[test]
    fn a_pinch_closes_and_opens_and_a_light_trigger_does_not() {
        let mut v = vec![open_at([0; 3]); 3];
        v.extend(vec![
            Sample {
                trigger: 900,
                ..open_at([0; 3])
            };
            5
        ]);
        v.push(open_at([0; 3]));
        assert_eq!(
            run(&v, &[]),
            [
                ("pinch".to_string(), GestureStage::Begin),
                ("pinch".to_string(), GestureStage::Done)
            ]
        );
        let light: Vec<Sample> = (0..8)
            .map(|_| Sample {
                trigger: 400,
                ..open_at([0; 3])
            })
            .collect();
        assert!(run(&light, &[]).is_empty());
    }

    #[test]
    fn motions_read_as_strike_fan_and_draw_and_slow_ones_do_not() {
        let fist = Sample {
            grip: 1000,
            trigger: 1000,
            air: true,
            ..Default::default()
        };
        let point = Sample { trigger: 0, ..fist };
        let open = Sample {
            grip: 0,
            trigger: 0,
            ..fist
        };
        let at = |b: Sample, p: [i32; 3]| Sample {
            pos: p,
            place: p,
            ..b
        };
        let strike = [vec![at(fist, [0; 3]); 3], line(fist, [0; 3], [0, 0, -400], 6, 5)].concat();
        assert_eq!(done(&run(&strike, &[])), ["strike"]);
        let slow = [vec![at(fist, [0; 3]); 3], line(fist, [0; 3], [0, 0, -400], 24, 5)].concat();
        assert!(done(&run(&slow, &[])).is_empty());
        let fan = [vec![at(open, [0; 3]); 3], line(open, [0; 3], [600, 0, 0], 30, 5)].concat();
        assert_eq!(done(&run(&fan, &[])), ["fan"]);
        let slow = [vec![at(open, [0; 3]); 3], line(open, [0; 3], [600, 0, 0], 90, 5)].concat();
        assert!(done(&run(&slow, &[])).is_empty());
        let draw = [
            vec![at(point, [0; 3]); 3],
            line(point, [0; 3], [0, 400, 0], 30, 5),
        ]
        .concat();
        assert_eq!(done(&run(&draw, &[])), ["draw"]);
        let short = [vec![at(point, [0; 3]); 3], line(point, [0; 3], [0, 50, 0], 6, 5)].concat();
        assert!(done(&run(&short, &[])).is_empty());
    }

    #[test]
    fn a_jump_is_not_a_motion() {
        let open = open_at([0; 3]);
        let mut v = vec![open; 3];
        v.push(open_at([2000, 0, 0]));
        v.extend(vec![open_at([2000, 0, 0]); 5]);
        assert!(run(&v, &[]).is_empty());
    }

    fn vee() -> Vec<Prepared> {
        prepare(&GestureTemplates {
            templates: vec![GestureTemplate {
                name: "vee".into(),
                hands: 1,
                shape: "point".into(),
                band: String::new(),
                path: vec![[-1.0, 1.0, 0.0], [0.0, -1.0, 0.0], [1.0, 1.0, 0.0]],
                tolerance: 0,
            }],
        })
    }

    #[test]
    fn a_template_matches_its_path_at_any_size_and_not_another() {
        let point = Sample {
            grip: 1000,
            air: true,
            ..Default::default()
        };
        let at = |p: [i32; 3]| Sample {
            pos: p,
            place: p,
            ..point
        };
        let v = [
            vec![at([-200, 200, 0]); 3],
            line(point, [-200, 200, 0], [0, -200, 0], 20, 0),
            line(point, [0, -200, 0], [200, 200, 0], 20, 5),
        ]
        .concat();
        assert_eq!(done(&run(&v, &vee())), ["vee"]);
        // An upside-down V is a draw, not the template.
        let caret = [
            vec![at([-200, -200, 0]); 3],
            line(point, [-200, -200, 0], [0, 200, 0], 20, 0),
            line(point, [0, 200, 0], [200, -200, 0], 20, 5),
        ]
        .concat();
        assert_eq!(done(&run(&caret, &vee())), ["draw"]);
    }

    /// Runs a pair: `a` and `b` side by side, tick by tick.
    fn run_pair(a: &[Sample], b: &[Sample], templates: &[Prepared]) -> Vec<String> {
        let mut st = HandGestureState::default();
        let mut out = Vec::new();
        let vel = |s: &Sample, l: &Sample| sub(s.pos, l.pos).map(|v| v * TPS);
        for i in 1..a.len().min(b.len()) {
            let (mut sa, mut sb) = (a[i], b[i]);
            sa.vel = vel(&sa, &a[i - 1]);
            sb.vel = vel(&sb, &b[i - 1]);
            for s in [&mut sa, &mut sb] {
                s.band = GripBand::of(s.grip, GripBand::Open);
                s.shape = HandShape::of(s.band, s.trigger);
            }
            pair(
                &mut st,
                &sa,
                &a[i - 1],
                &sb,
                &b[i - 1],
                (0, HandShape::Open, &[]),
                templates,
                TPS,
                i as u64,
                &mut out,
            );
        }
        out.into_iter()
            .filter(|f| f.stage == GestureStage::Done)
            .map(|f| f.name)
            .collect()
    }

    #[test]
    fn two_hands_clap_and_one_moving_hand_does_not() {
        let open = open_at([0; 3]);
        let a = [
            vec![open_at([-200, 0, 0]); 3],
            line(open, [-200, 0, 0], [-15, 0, 0], 6, 5),
        ]
        .concat();
        let b = [
            vec![open_at([200, 0, 0]); 3],
            line(open, [200, 0, 0], [15, 0, 0], 6, 5),
        ]
        .concat();
        assert_eq!(run_pair(&a, &b, &[]), ["clap"]);
        let still = vec![open_at([15, 0, 0]); a.len()];
        let one = [
            vec![open_at([-200, 0, 0]); 3],
            line(open, [-200, 0, 0], [-15, 0, 0], 3, 8),
        ]
        .concat();
        assert!(run_pair(&one, &still, &[]).is_empty());
    }

    #[test]
    fn cupped_hands_together_cup_and_apart_do_not() {
        let cup = Sample {
            grip: CUP_GRIP,
            ..open_at([0; 3])
        };
        let at = |p: [i32; 3]| Sample {
            pos: p,
            place: p,
            ..cup
        };
        let mut a = vec![at([-20, 0, 0]); 20];
        let mut b = vec![at([20, 0, 0]); 20];
        a.push(at([-200, 0, 0]));
        b.push(at([200, 0, 0]));
        assert_eq!(run_pair(&a, &b, &[]), ["cup"]);
        let a = vec![at([-60, 0, 0]); 21];
        let b = vec![at([60, 0, 0]); 21];
        assert!(run_pair(&a, &b, &[]).is_empty());
    }

    #[test]
    fn fists_turning_against_each_other_wring_and_together_do_not() {
        let fist = Sample {
            grip: 1000,
            trigger: 1000,
            ..open_at([0; 3])
        };
        let turning = |rate: i32, x: i32| Sample {
            pos: [x, 0, 0],
            spin: [rate, 0, 0],
            ..fist
        };
        let a = vec![turning(2400, -50); 25];
        let b = vec![turning(-2400, 50); 25];
        assert_eq!(run_pair(&a, &b, &[]), ["wring"]);
        let b = vec![turning(2400, 50); 40];
        assert!(run_pair(&a, &b, &[]).is_empty());
    }

    #[test]
    fn hands_on_one_thing_pull_apart_and_on_two_things_do_not() {
        let hold = Sample {
            grip: 1000,
            holding: 7,
            ..open_at([0; 3])
        };
        let a = line(hold, [-100, 0, 0], [-300, 0, 0], 20, 0);
        let b = line(hold, [100, 0, 0], [300, 0, 0], 20, 0);
        assert_eq!(run_pair(&a, &b, &[]), ["pull_apart"]);
        let other = Sample { holding: 8, ..hold };
        let b = line(other, [100, 0, 0], [300, 0, 0], 20, 0);
        assert!(run_pair(&a, &b, &[]).is_empty());
    }

    #[test]
    fn normalized_paths_ignore_size_and_place() {
        let small = normalized(&[[0, 0, 0], [100, 0, 0], [100, 100, 0]]);
        let big = normalized(&[[5000, 5000, 5000], [6000, 5000, 5000], [6000, 6000, 5000]]);
        let (Some(a), Some(b)) = (small, big) else {
            panic!("no path");
        };
        assert!(path_distance(&a, &b) <= 15, "{a:?} {b:?}");
        assert!(normalized(&[[1, 1, 1], [1, 1, 1]]).is_none());
    }
}

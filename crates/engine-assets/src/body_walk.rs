//! Legs of crowd copies that step by themselves (package ANI-16, decision 0838): the legs a
//! bake names, and the CPU reference of the walk that the renderer's shaping pass does.
//!
//! The walk is worked out per copy from its own leg lengths and stance, after its shape is in
//! its bones and before they are multiplied down the skeleton: the hips go to their height and
//! lean, the spine rises with the stance, each foot goes to where a foot planted in the world
//! would be at this share of the stride, and the two leg bones bend to reach it. It is the
//! steady state of the full character's stepping (`AnimGait`, decision 0836), which also
//! remembers each foot; a copy remembers nothing but its share of the stride.
//!
//! Ownership: [`BodyGait`] owns its leg list and lives in the bake's `BodyBake`; [`walk_pose`]
//! borrows both and returns a new palette the caller owns.

use crate::body::{
    BodyBake, BodyRecord, NodeShape, ShapedLocal, axis_angle, dot, nlerp, palette, qmul, shaped_local,
};

/// Most legs a bake names.
pub const MAX_LEGS: usize = 8;
/// Tag that starts the legs after the body section.
const SECTION: &[u8; 4] = b"GAIT";

/// One leg: its bones and how it goes with the others.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BodyLeg {
    /// Body nodes of its upper, lower and end bone.
    pub nodes: [u32; 3],
    /// Pairs between it and the back pair (0: the back pair, which always carries).
    pub behind: u32,
    /// Half a stride after the other leg of its pair.
    pub other: bool,
    /// Hangs on the spine bone, so it rises with it.
    pub on_spine: bool,
    /// Its end bone's height over the sole at rest, and that bone's model-space scale then.
    pub ankle: f32,
    pub rest_scale: f32,
    /// The side its middle joint bends to, in the model's axes, unit length. Fixed for the
    /// bake, so a knee never flips, however straight the clip holds the leg.
    pub bend: [f32; 3],
}

/// The legs of a body bake, its body bones and how it stands.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BodyGait {
    /// Body node moved for height and lean; above every leg and the spine.
    pub hips: u32,
    /// Body node turned to raise the front with the stance.
    pub spine: Option<u32>,
    /// Forward in the model's axes, unit length and level.
    pub forward: [f32; 3],
    /// Stance of a copy without a body, 0 to 1.
    pub stance: f32,
    /// How heavy it moves, 0 to 1.
    pub weight: f32,
    pub legs: Vec<BodyLeg>,
}

impl BodyGait {
    /// Checks the legs against the body they are for.
    pub fn check(&self, body: &BodyBake) -> Result<(), String> {
        let n = body.nodes.len() as u32;
        if self.legs.is_empty() || self.legs.len() > MAX_LEGS {
            return Err(format!("{} legs; a bake takes 1 to {MAX_LEGS}", self.legs.len()));
        }
        // Whether `a` is above `b` (parents come first, so the walk up ends).
        let above = |a: u32, b: u32| {
            let mut at = b;
            while let Some(p) = body.nodes.get(at as usize).and_then(|x| x.parent) {
                if p == a {
                    return true;
                }
                at = p;
            }
            false
        };
        if self.hips >= n || self.spine.is_some_and(|s| s >= n || !above(self.hips, s)) {
            return Err("the spine bone must be below the hips".into());
        }
        for (i, l) in self.legs.iter().enumerate() {
            let [a, b, c] = l.nodes;
            if a >= n || b >= n || c >= n || !above(self.hips, a) || !above(a, b) || !above(b, c) {
                return Err(format!(
                    "leg {i}: its bones must be below the hips, each below the one before"
                ));
            }
            // A leg hanging from another would be moved twice.
            if self.legs.iter().any(|o| above(o.nodes[0], a)) {
                return Err(format!("leg {i} hangs from another leg"));
            }
            if l.rest_scale.is_nan() || l.rest_scale <= 0.0 || (dot(l.bend, l.bend) - 1.0).abs() > 1e-3 {
                return Err(format!(
                    "leg {i}: its bend must be a direction and its scale above 0"
                ));
            }
        }
        let unit = |v: f32| (0.0..=1.0).contains(&v);
        if !unit(self.stance) || !unit(self.weight) {
            return Err("stance and weight are 0 to 1".into());
        }
        let f = self.forward;
        if (dot(f, f) - 1.0).abs() > 1e-3 || f[1].abs() > 1e-3 {
            return Err("forward must be level".into());
        }
        Ok(())
    }

    /// Pairs in front of the back pair.
    pub fn front(&self) -> u32 {
        self.legs.iter().map(|l| l.behind).max().unwrap_or(0)
    }

    pub(crate) fn write(&self, out: &mut Vec<u8>) {
        let u = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        let f = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(SECTION);
        u(out, self.legs.len() as u32);
        u(out, self.hips);
        u(out, self.spine.unwrap_or(u32::MAX));
        self.forward.iter().for_each(|&v| f(out, v));
        f(out, self.stance);
        f(out, self.weight);
        for l in &self.legs {
            l.nodes.iter().for_each(|&v| u(out, v));
            u(out, l.behind);
            u(out, u32::from(l.other) | u32::from(l.on_spine) << 1);
            f(out, l.ankle);
            f(out, l.rest_scale);
            l.bend.iter().for_each(|&v| f(out, v));
        }
    }

    pub(crate) fn read(r: &mut crate::crowd::Reader, body: &BodyBake) -> Result<Self, String> {
        if r.take(4)? != SECTION.as_slice() {
            return Err("bytes follow the body section".into());
        }
        let legs = r.u32()? as usize;
        if legs > MAX_LEGS {
            return Err(format!("{legs} legs; a bake takes 1 to {MAX_LEGS}"));
        }
        let hips = r.u32()?;
        let spine = r.u32()?;
        let mut out = Self {
            hips,
            spine: (spine != u32::MAX).then_some(spine),
            forward: [r.f32()?, r.f32()?, r.f32()?],
            stance: r.f32()?,
            weight: r.f32()?,
            legs: Vec::with_capacity(legs),
        };
        for _ in 0..legs {
            let nodes = [r.u32()?, r.u32()?, r.u32()?];
            let behind = r.u32()?;
            let bits = r.u32()?;
            out.legs.push(BodyLeg {
                nodes,
                behind,
                other: bits & 1 != 0,
                on_spine: bits & 2 != 0,
                ankle: r.f32()?,
                rest_scale: r.f32()?,
                bend: [r.f32()?, r.f32()?, r.f32()?],
            });
        }
        out.check(body)?;
        Ok(out)
    }
}

/// A leg shorter than this share of the whole one is a stump: nothing rests on it.
const STUMP: f32 = 0.6;
/// Longest share of a stride one foot is down when the legs left take longer contact.
const MOST_DUTY: f32 = 0.8;

/// What one leg does on a body whose legs are not all whole (decision 0846).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LegPlan {
    /// It steps and carries. Else its bones go along with the body: an arm, a stump, no leg.
    pub carries: bool,
    /// 1, or the length of its peg as a share of the whole leg.
    pub length: f32,
    /// Its contact as a share of a whole body's.
    pub duty: f32,
    /// Where in the stride its contact begins, when [`Plan::spaced`].
    pub offset: f32,
}

/// How the legs left share the stride.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Plan {
    pub legs: [LegPlan; MAX_LEGS],
    /// A leg is missing: those left touch down evenly round the stride.
    pub spaced: bool,
    /// Only one is left: the body hops on it.
    pub hop: bool,
    /// How far the body moves over the legs left, as a share of how far they are to one side.
    pub over: f32,
}

impl Plan {
    /// Longest contact of the legs as a share of a whole body's.
    pub fn contact(&self) -> f32 {
        let carry = self.legs.iter().filter(|l| l.carries);
        carry.map(|l| l.duty).fold(0.0, f32::max).max(0.1)
    }

    /// Its stride as a share of a whole body's: a hop is short, a limp a little shorter.
    pub fn stride(&self) -> f32 {
        match (self.hop, self.spaced) {
            (true, _) => 0.5,
            (_, true) => 0.85,
            _ => 0.9,
        }
    }

    /// How far the body leans into a turn, as a share of what balance asks.
    pub fn lean(plan: Option<&Self>) -> f32 {
        if plan.is_some() { 0.25 } else { 0.5 }
    }

    /// Contact of leg `i`, and where in the stride it is at `cycle`, for a gait whose legs are
    /// down `duty` and whose pairs step `shift` apart.
    pub fn step(
        plan: Option<&Self>,
        i: usize,
        other: bool,
        behind: u32,
        cycle: f32,
        duty: f32,
        shift: f32,
    ) -> (f32, f32) {
        let usual = cycle + if other { 0.5 } else { 0.0 } + shift * behind as f32;
        let (duty, phase) = match plan {
            Some(p) => {
                let l = &p.legs[i.min(MAX_LEGS - 1)];
                let d = (duty * l.duty).min(MOST_DUTY.max(duty));
                (d, if p.spaced { cycle + l.offset } else { usual })
            }
            None => (duty, usual),
        };
        (duty, phase - libm::floorf(phase))
    }
}

/// The plan for legs (pairs before the back one, half a stride later) in the states `legs` (as
/// [`BodyRecord::legs`]) at `stance`, or `None` when all that carry are whole. It does not
/// depend on the speed, so nothing jumps when the gait changes.
pub fn plan(of: impl Iterator<Item = (u32, bool)>, legs: &[u8; MAX_LEGS], stance: f32) -> Option<Plan> {
    if *legs == [0; MAX_LEGS] {
        return None;
    }
    let front = carry_front(stance);
    let mut out = Plan::default();
    let mut order: [(f32, usize); MAX_LEGS] = [(f32::MAX, 0); MAX_LEGS];
    let mut pair = [u32::MAX; MAX_LEGS];
    let (mut all, mut left, mut whole) = (0usize, 0usize, true);
    for (i, (behind, other)) in of.take(MAX_LEGS).enumerate() {
        let steps = behind == 0 || front > 0.02;
        let length = match legs[i] {
            0 => 1.0,
            255 => 0.0,
            b => f32::from(b.min(99)) / 100.0,
        };
        let carries = steps && length >= STUMP;
        all += usize::from(steps);
        whole &= !steps || legs[i] == 0;
        pair[i] = behind;
        out.legs[i] = LegPlan {
            carries,
            length,
            duty: 1.0,
            offset: 0.0,
        };
        if carries {
            // As in a walk, whatever the gait, so their order never changes.
            let at = if other { 0.5 } else { 0.0 } + 0.25 * behind as f32;
            order[left] = (at - at.floor(), i);
            left += 1;
        }
    }
    if whole {
        return None;
    }
    for i in 0..MAX_LEGS {
        if !out.legs[i].carries || legs[i] == 0 {
            continue;
        }
        // A limp: short on the peg, long on the leg beside it.
        out.legs[i].duty *= 0.8;
        for k in (0..MAX_LEGS).filter(|&k| k != i && pair[k] == pair[i] && legs[k] == 0) {
            out.legs[k].duty *= 1.15;
        }
    }
    if left < all {
        out.spaced = true;
        out.hop = left == 1;
        order[..left].sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (r, &(_, i)) in order[..left].iter().enumerate() {
            out.legs[i].offset = order[0].0 + r as f32 / left as f32;
            out.legs[i].duty *= if out.hop { 0.85 } else { 1.15 };
        }
        out.over = if out.hop { 0.8 } else { 0.4 };
    }
    Some(out)
}

/// How much the front legs carry at `stance` (`engine_core::gait::front_carry`).
fn carry_front(stance: f32) -> f32 {
    ((0.8 - stance) / 0.3).clamp(0.0, 1.0)
}

/// Length and end bone height of the pair `behind` the body stands on: the legs' mean, or with a
/// plan those of its lowest leg that carries, so the longer ones bend. A back pair that carries
/// nothing leaves the body sitting.
pub fn support(legs: impl Iterator<Item = (u32, f32, f32)>, behind: u32, plan: Option<&Plan>) -> (f32, f32) {
    let (mut sum, mut n) = ((0.0f32, 0.0f32), 0.0f32);
    let mut low: Option<(f32, f32)> = None;
    for (i, (pair, length, ankle)) in legs.enumerate() {
        if pair != behind {
            continue;
        }
        sum = (sum.0 + length, sum.1 + ankle);
        n += 1.0;
        let Some(l) = plan.and_then(|p| p.legs.get(i)).filter(|l| l.carries) else {
            continue;
        };
        let own = if l.length == 1.0 {
            (length, ankle)
        } else {
            (length * l.length, 0.0)
        };
        if low.is_none_or(|b| own.0 + own.1 < b.0 + b.1) {
            low = Some(own);
        }
    }
    let n = n.max(1.0);
    match (plan, low) {
        (Some(_), Some(low)) => low,
        (Some(_), None) if behind == 0 => (0.25 * sum.0 / n, 0.0),
        _ => (sum.0 / n, sum.1 / n),
    }
}

/// How one copy steps in one frame: where it is in its stride and its gait's numbers
/// (`engine_core::gait`), as the shaping pass is given them.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WalkStep {
    /// Share of the stride done, 0 to 1.
    pub cycle: f32,
    /// Ground covered forward, and radians turned, in one stride.
    pub stride: f32,
    pub spin: f32,
    pub froude: f32,
    /// Share of a stride a foot is down, and how far each pair is behind the one behind it.
    pub duty: f32,
    pub shift: f32,
    /// Shares of leg length: a foot's lift, the hips' height, their bob.
    pub lift: f32,
    pub crouch: f32,
    pub bob: f32,
    /// How much the front pair follows the clip in place of stepping or swinging, 0 to 1.
    pub arms: f32,
    /// The ground as a plane through the copy's position: metres it rises per metre along the
    /// model's X and Z.
    pub slope: [f32; 2],
    /// 0 all legs carry, 1 only the back pair.
    pub stance: f32,
    /// For a body whose legs are not all whole.
    pub plan: Option<Plan>,
}

type V3 = [f32; 3];
type Q = [f32; 4];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, k: f32) -> V3 {
    a.map(|v| v * k)
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
/// `a` at unit length, or `or` when it has none.
fn unit(a: V3, or: V3) -> V3 {
    let l = len(a);
    if l > 1e-6 { scale(a, 1.0 / l) } else { or }
}
fn qconj(q: Q) -> Q {
    [-q[0], -q[1], -q[2], q[3]]
}
fn qnorm(q: Q) -> Q {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l > 0.0 {
        q.map(|v| v / l)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}
fn qrot(q: Q, v: V3) -> V3 {
    let u = [q[0], q[1], q[2]];
    let t = scale(cross(u, v), 2.0);
    add(add(v, scale(t, q[3])), cross(u, t))
}
/// A vector across `u`.
fn across(u: V3) -> V3 {
    let o = if u[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    unit(cross(u, o), [0.0, 0.0, 1.0])
}
/// The shortest turn from unit vector `a` onto `b`.
fn arc(a: V3, b: V3) -> Q {
    let d = dot(a, b);
    if d < -0.999_99 {
        let n = across(a);
        return [n[0], n[1], n[2], 0.0];
    }
    let c = cross(a, b);
    qnorm([c[0], c[1], c[2], 1.0 + d])
}
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Gravity of the lean, m/s^2, is in the Froude number already; upright in radians.
const UPRIGHT: f32 = 80.0 * std::f32::consts::PI / 180.0;
const UP: V3 = [0.0, 1.0, 0.0];

/// Model-space place, turn and scale of every node.
struct Places {
    p: Vec<V3>,
    q: Vec<Q>,
    s: Vec<V3>,
}

fn places(body: &BodyBake, l: &ShapedLocal) -> Places {
    let n = body.nodes.len();
    let mut out = Places {
        p: Vec::with_capacity(n),
        q: Vec::with_capacity(n),
        s: Vec::with_capacity(n),
    };
    for (i, node) in body.nodes.iter().enumerate() {
        let (p, q, s) = match node.parent.map(|p| p as usize) {
            Some(a) => {
                let (pp, pq, ps) = (out.p[a], out.q[a], out.s[a]);
                (
                    add(pp, qrot(pq, std::array::from_fn(|k| ps[k] * l.t[i][k]))),
                    qmul(pq, l.q[i]),
                    std::array::from_fn(|k| ps[k] * l.s[i][k]),
                )
            }
            None => (l.t[i], l.q[i], l.s[i]),
        };
        out.p.push(p);
        out.q.push(q);
        out.s.push(s);
    }
    out
}

fn leg_length(g: &Places, l: &BodyLeg) -> f32 {
    let [a, b, c] = l.nodes.map(|n| n as usize);
    len(sub(g.p[b], g.p[a])) + len(sub(g.p[c], g.p[b]))
}

/// Mean of `value` over the legs `behind` pairs before the back one, 0 for none.
fn mean(gait: &BodyGait, behind: u32, value: impl Fn(&BodyLeg) -> f32) -> f32 {
    let (sum, n) = gait
        .legs
        .iter()
        .filter(|l| l.behind == behind)
        .fold((0.0, 0.0), |(s, n), l| (s + value(l), n + 1.0));
    if n > 0.0 { sum / n } else { 0.0 }
}

/// What a body's stride depends on, in model units: the length of its back and front legs (as
/// [`support`]; 0: one pair only) and how far its farthest hip is from its middle. From frame 0
/// of the bake, whose bone lengths every frame shares. `plan` is the record's own ([`plan_of`]).
pub fn leg_measures(body: &BodyBake, gait: &BodyGait, record: &BodyRecord, plan: Option<&Plan>) -> [f32; 3] {
    let shapes = body.node_shapes(record);
    let g = places(body, &shaped_local(body, [0; 4], [0.0; 3], &shapes));
    let front = gait.front();
    let of = |behind: u32| {
        let legs = gait.legs.iter().map(|l| (l.behind, leg_length(&g, l), 0.0));
        support(legs, behind, plan).0
    };
    [
        of(0),
        if front > 0 { of(front) } else { 0.0 },
        gait.legs
            .iter()
            .map(|l| {
                let p = g.p[l.nodes[0] as usize];
                (p[0] * p[0] + p[2] * p[2]).sqrt()
            })
            .fold(0.0, f32::max),
    ]
}

/// The plan of a body of this bake at its own stance.
pub fn plan_of(gait: &BodyGait, record: &BodyRecord, stance: f32) -> Option<Plan> {
    plan(
        gait.legs.iter().map(|l| (l.behind, l.other)),
        &record.legs,
        stance,
    )
}

/// How far down a leg's lower bone (upper `l1`, lower `l2` long) a peg `share` of the whole leg
/// long ends, as a share of that bone.
pub fn peg_share(l1: f32, l2: f32, share: f32) -> f32 {
    (share * (l1 + l2) - l1).max(0.05 * (l1 + l2)) / l2.max(1e-6)
}

/// How far a hopping body is above where it touches down, in leg lengths: lowest as its hip
/// passes over the foot, highest in the air, so the foot is never out of reach on the ground.
pub fn hop(plan: &Plan, cycle: f32, duty: f32, froude: f32) -> f32 {
    let Some(l) = plan.legs.iter().find(|l| l.carries) else {
        return 0.0;
    };
    let half = 0.5 * (duty * l.duty).min(MOST_DUTY.max(duty));
    let at = 2.0 * std::f32::consts::PI * (cycle + l.offset - half);
    let down = libm::cosf(2.0 * std::f32::consts::PI * half);
    0.05 * (froude * 10.0).min(1.0) * (down - libm::cosf(at))
}

/// Where a foot planted under `hip` (on the ground) is, seen from the body, `s` strides after
/// its hip passed over it.
fn swept(hip: V3, forward: V3, w: &WalkStep, s: f32) -> V3 {
    let a = -w.spin * s;
    add(
        qrot(axis_angle(UP, a), hip),
        scale(qrot(axis_angle(UP, 0.5 * a), forward), -w.stride * s),
    )
}

/// Where one foot of a walking copy is: its end bone in the model's axes at the moment it touched
/// down (or lifted off), which stays put in the world.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FootNow {
    /// On the ground; neither for a leg that hangs as an arm.
    pub planted: bool,
    pub at: [f32; 3],
    /// Share of its swing done, 0 while it is down.
    pub swing: f32,
    /// Strides since it touched down, 0 while it is in the air.
    pub down: f32,
}

/// Steps a shaped local pose's legs (see the module text); `feet` gets one entry per leg.
fn step(
    body: &BodyBake,
    gait: &BodyGait,
    l: &mut ShapedLocal,
    w: &WalkStep,
    mut feet: Option<&mut Vec<FootNow>>,
) {
    let g = places(body, l);
    let front = gait.front();
    let fwd = gait.forward;
    let side = unit(cross(fwd, UP), [-1.0, 0.0, 0.0]);
    let ankle = |leg: &BodyLeg| leg.ankle * g.s[leg.nodes[2] as usize][0] / leg.rest_scale;
    let plan = w.plan.as_ref();
    let hold = |behind: u32| {
        let legs = gait
            .legs
            .iter()
            .map(|leg| (leg.behind, leg_length(&g, leg), ankle(leg)));
        let (l, a) = support(legs, behind, plan);
        (l.max(1e-3), a)
    };
    let (leg_back, ankle_back) = hold(0);
    let ground = |p: V3| w.slope[0] * p[0] + w.slope[1] * p[2];
    let (climb, tilt) = (ground(fwd), ground(side));
    let (leg_front, ankle_front) = hold(front);
    let anchor = |behind: u32| -> V3 {
        std::array::from_fn(|k| mean(gait, behind, |leg| g.p[leg.nodes[0] as usize][k]))
    };
    let bend = if w.stance <= 0.8 {
        w.stance / 0.8
    } else {
        (1.0 - w.stance) / 0.2
    };
    let high = w.crouch * leg_back * (1.0 - 0.25 * bend) + ankle_back;
    let mid = anchor(0);

    // The spine turns the front of the body up with the stance.
    let mut rise: Q = [0.0, 0.0, 0.0, 1.0];
    let mut spine_at = [0.0; 3];
    if let Some(s) = gait.spine
        && front > 0
    {
        spine_at = g.p[s as usize];
        let v = sub(anchor(front), mid);
        let (y, z) = (v[1], dot(v, fwd));
        let span = (y * y + z * z).sqrt();
        if span > 1e-4 {
            let asin = |x: f32| libm::asinf(x.clamp(-1.0, 1.0));
            // Uphill the front stands higher by what the ground climbs under the body.
            let level = asin((w.crouch * (leg_front - leg_back) + ankle_front - ankle_back) / span + climb);
            let reach = asin((0.9 * leg_front + ankle_front - high) / span + climb).max(level);
            let now = libm::atan2f(y, z);
            let want = if w.stance <= 0.8 {
                level + (reach - level) * (w.stance / 0.8)
            } else {
                // A clip that stands straighter than that keeps its own back.
                reach + (UPRIGHT.max(now) - reach) * ((w.stance - 0.8) / 0.2)
            };
            rise = axis_angle(side, want - now);
        }
    }

    // The hips lean into turns and go to their height over the ground.
    let hips = gait.hips as usize;
    let hips_at = g.p[hips];
    let place = |leg: &BodyLeg, p: V3| {
        if leg.on_spine {
            add(spine_at, qrot(rise, sub(p, spine_at)))
        } else {
            p
        }
    };
    let (mut width, mut far) = (1e-3f32, 1e-3f32);
    for leg in &gait.legs {
        let p = place(leg, g.p[leg.nodes[0] as usize]);
        width = width.max(dot(p, side).abs());
        far = far.max((p[0] * p[0] + p[2] * p[2]).sqrt());
    }
    let most = libm::asinf((0.03 * leg_back.min(leg_front) / width).min(1.0)).min(0.3);
    let turned = w.spin * far;
    let moved = (w.stride * w.stride + turned * turned).max(1e-8);
    let lean = libm::atanf(w.froude * leg_back * w.spin * w.stride / moved) * Plan::lean(plan);
    let roll = axis_angle(fwd, -lean.clamp(-most, most));
    let bob = match plan.filter(|p| p.hop) {
        Some(p) => hop(p, w.cycle, w.duty, w.froude) * leg_back,
        // Steps spaced evenly leave no moment at which every hip may rise.
        None if plan.is_some_and(|p| p.spaced) => 0.0,
        None => {
            w.bob * leg_back * libm::cosf(4.0 * std::f32::consts::PI * w.cycle) * w.froude.min(1.0).sqrt()
        }
    };
    // The body goes over the legs it has left.
    let aside = plan.map_or(0.0, |p| {
        let legs = gait.legs.iter().zip(&p.legs).filter(|(_, l)| l.carries);
        let (sum, n) = legs.fold((0.0, 0.0), |(s, n), (leg, _)| {
            (s + dot(g.p[leg.nodes[0] as usize], side), n + 1.0f32)
        });
        -p.over * sum / n.max(1.0)
    });
    let beside = scale(side, aside);
    // On a slope the hips go down by what the lower feet are out of reach.
    let drop = (tilt.abs() * width + 0.5 * climb.abs() * w.stride * w.duty).min(0.3 * leg_back);
    let up = high + bob + ground(mid) - drop - mid[1];
    let level = arc(UP, unit([-w.slope[0], 1.0, -w.slope[1]], UP));

    // Where a point of the body is now, and how it turned.
    let now = |leg: &BodyLeg, p: V3| {
        let p = add(hips_at, qrot(roll, sub(place(leg, p), hips_at)));
        add([p[0], p[1] + up, p[2]], beside)
    };
    let carry_front = carry_front(w.stance);
    for (i, leg) in gait.legs.iter().enumerate() {
        let own = plan.and_then(|p| p.legs.get(i));
        let [a, b, c] = leg.nodes.map(|n| n as usize);
        let carry = if leg.behind == 0 { 1.0 } else { carry_front };
        let hangs = carry <= 0.02;
        if let Some(feet) = feet.as_deref_mut() {
            feet.push(FootNow::default());
        }
        let keep = if front > 0 && leg.behind == front {
            w.arms.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // An arm of a length of its own still hangs; a stump or nothing goes with the body.
        let none = own.is_some_and(|l| !l.carries && (!hangs || l.length == 0.0));
        if keep >= 1.0 || none {
            continue; // its bones play the clip and go along with the body
        }
        let delta = if leg.on_spine { qmul(roll, rise) } else { roll };
        let (pa, pb, pc) = (now(leg, g.p[a]), now(leg, g.p[b]), now(leg, g.p[c]));
        let peg = own.filter(|l| l.length != 1.0 && !hangs);
        let pc = match peg {
            Some(l) => add(
                pb,
                scale(
                    sub(pc, pb),
                    peg_share(len(sub(pb, pa)), len(sub(pc, pb)), l.length),
                ),
            ),
            None => pc,
        };
        let (l1, l2) = (len(sub(pb, pa)), len(sub(pc, pb)));
        let length = l1 + l2;
        let offset = if leg.other { 0.5 } else { 0.0 };
        let sole = if peg.is_some() { 0.0 } else { ankle(leg) };
        let target = if hangs {
            // An arm hangs below its shoulder and swings against the back legs.
            let swing = libm::sinf(2.0 * std::f32::consts::PI * (w.cycle + offset));
            add(
                add(pa, [0.0, -0.9 * length, 0.0]),
                scale(fwd, 0.15 * length * swing * (w.froude * 4.0).min(1.0)),
            )
        } else {
            let (duty, phase) = Plan::step(plan, i, leg.other, leg.behind, w.cycle, w.duty, w.shift);
            let duty = duty * carry;
            let under = [pa[0], 0.0, pa[2]];
            // Strides since the hip was over this foot.
            let s = phase - 0.5 * duty;
            let mut at = swept(under, fwd, w, s);
            if let Some(feet) = feet.as_deref_mut()
                && let Some(foot) = feet.last_mut()
            {
                let air = phase >= duty;
                *foot = FootNow {
                    planted: !air,
                    at: [at[0], at[1] + ground(at) + sole, at[2]],
                    swing: if air {
                        (phase - duty) / (1.0 - duty).max(1e-3)
                    } else {
                        0.0
                    },
                    down: if air { 0.0 } else { phase },
                };
            }
            if phase >= duty {
                let t = (phase - duty) / (1.0 - duty).max(1e-3);
                let to = swept(under, fwd, w, s - 1.0);
                at = add(at, scale(sub(to, at), smooth(t)));
                at[1] += w.lift * length * libm::sinf(std::f32::consts::PI * t);
            }
            at[1] += ground(at) + sole;
            at
        };
        // Two-bone reach, bending to the leg's own side.
        let to = sub(target, pa);
        let far = len(to);
        let u = unit(to, [0.0, -1.0, 0.0]);
        let flat = |v: V3| sub(v, scale(u, dot(v, u)));
        let side = unit(flat(leg.bend), across(u));
        // Never quite straight: there a knee jumps centimetres for micrometres of reach.
        // Nor folded flat, as a short peg would be: there it has no one way to turn.
        let least = (l1 - l2).abs() + 0.01 * length;
        let d = far.clamp(least, (length * 0.999).max(least));
        let x = ((l1 * l1 - l2 * l2 + d * d) / (2.0 * d)).clamp(-l1, l1);
        let h = (l1 * l1 - x * x).max(0.0).sqrt();
        let knee = add(add(pa, scale(u, x)), scale(side, h));
        let end = add(pa, scale(u, d));
        let first = arc(unit(sub(pb, pa), u), unit(sub(knee, pa), u));
        let second = arc(unit(qrot(first, sub(pc, pb)), u), unit(sub(end, knee), u));
        // Each bone's new turn, in its parent's axes. Bones between two of them (a twist bone)
        // go along with the one above.
        let parent = |n: usize| {
            body.nodes[n]
                .parent
                .map_or([0.0, 0.0, 0.0, 1.0], |p| g.q[p as usize])
        };
        let bent = qmul(first, delta);
        let low = qmul(second, bent);
        let foot = if hangs { delta } else { qmul(level, delta) };
        let local = [
            (a, qmul(qconj(qmul(delta, parent(a))), qmul(bent, g.q[a]))),
            (b, qmul(qconj(qmul(bent, parent(b))), qmul(low, g.q[b]))),
            // The foot keeps the turn it had before the leg bent, and lies along the ground.
            (c, qmul(qconj(qmul(low, parent(c))), qmul(foot, g.q[c]))),
        ];
        // Below the end of a peg the bones go straight on.
        for (n, q) in local.into_iter().take(if peg.is_some() { 2 } else { 3 }) {
            l.q[n] = nlerp(qnorm(q), l.q[n], keep);
        }
    }
    let above = |n: usize| body.nodes[n].parent.map(|p| p as usize);
    if let Some(s) = gait.spine.map(|s| s as usize) {
        let q = above(s).map_or([0.0, 0.0, 0.0, 1.0], |p| g.q[p]);
        l.q[s] = qnorm(qmul(qconj(q), qmul(rise, g.q[s])));
    }
    let (q, s) = above(hips).map_or(([0.0, 0.0, 0.0, 1.0], [1.0; 3]), |p| (g.q[p], g.s[p]));
    l.q[hips] = qnorm(qmul(qconj(q), qmul(roll, g.q[hips])));
    let shift = qrot(qconj(q), add([0.0, up, 0.0], beside));
    l.t[hips] = std::array::from_fn(|k| l.t[hips][k] + shift[k] / s[k].max(1e-6));
}

/// The local pose of one walking copy, and its shapes (for the bake's own short cycles).
pub(crate) fn walk_local(
    body: &BodyBake,
    gait: &BodyGait,
    frames: [u32; 4],
    k: [f32; 3],
    record: &BodyRecord,
    w: &WalkStep,
) -> (ShapedLocal, Vec<NodeShape>) {
    let shapes = body.node_shapes(record);
    let mut local = shaped_local(body, frames, k, &shapes);
    step(body, gait, &mut local, w, None);
    (local, shapes)
}

/// The palette of one shaped, walking copy, as [`crate::body::pose`] gives it for one that
/// plays clips alone: `frames` and `k` pose every bone the walk does not move.
pub fn walk_pose(
    body: &BodyBake,
    gait: &BodyGait,
    frames: [u32; 4],
    k: [f32; 3],
    record: &BodyRecord,
    w: &WalkStep,
) -> Vec<([f32; 16], f32)> {
    let (local, shapes) = walk_local(body, gait, frames, k, record, w);
    palette(body, &local, &shapes)
}

/// Every body node's place in the model, column-major, of one shaped copy: of a walking one with
/// `walk`, and only if the bake lists legs. What the renderer's pass draws from.
pub fn node_places(
    body: &BodyBake,
    frames: [u32; 4],
    k: [f32; 3],
    record: &BodyRecord,
    walk: Option<&WalkStep>,
) -> Vec<[f32; 16]> {
    let mut local = shaped_local(body, frames, k, &body.node_shapes(record));
    if let Some((gait, w)) = body.gait.as_ref().zip(walk) {
        step(body, gait, &mut local, w, None);
    }
    crate::body::places(body, &local)
}

/// Where each foot of a walking copy is, in the order of the bake's legs (none without legs): what
/// a full character takes over with (decision 0839).
pub fn feet_now(
    body: &BodyBake,
    frames: [u32; 4],
    k: [f32; 3],
    record: &BodyRecord,
    w: &WalkStep,
) -> Vec<FootNow> {
    let mut feet = Vec::with_capacity(MAX_LEGS);
    if let Some(gait) = body.gait.as_ref() {
        let mut local = shaped_local(body, frames, k, &body.node_shapes(record));
        step(body, gait, &mut local, w, Some(&mut feet));
    }
    feet
}

/// Adds one frame of `gait`'s walk, on the bake's own shape over frame 0, to a body bake's
/// local pose image; returns its palette rows for the pose image beside it.
pub fn bake_frame(body: &mut BodyBake, gait: &BodyGait, w: &WalkStep) -> Vec<[f32; 12]> {
    let (l, shapes) = walk_local(body, gait, [0; 4], [0.0; 3], &BodyRecord::default(), w);
    let rows = palette(body, &l, &shapes)
        .into_iter()
        .map(|(m, _)| {
            [
                m[0], m[4], m[8], m[12], m[1], m[5], m[9], m[13], m[2], m[6], m[10], m[14],
            ]
        })
        .collect();
    for i in 0..body.nodes.len() {
        let (q, t, s) = (l.q[i], l.t[i], l.s[i]);
        body.local.push([
            q[0], q[1], q[2], q[3], t[0], t[1], t[2], s[0], s[1], s[2], 0.0, 0.0,
        ]);
    }
    rows
}

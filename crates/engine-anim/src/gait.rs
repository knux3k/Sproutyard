//! Stepping for any stance (package ANI-15, decisions 0836 and 0837).
//!
//! An [`AnimGait`] on an animated entity decides where and when each foot steps, from how
//! fast the entity moves, how long its legs are and how upright it stands, and plants the
//! feet with the two-bone reach of [`crate::ik`]. No clip is needed per stance: the clip (or
//! the rest pose) gives the body's shape, the gait moves the hips, turns the spine and puts
//! the feet down.
//!
//! - **Gait** from the Froude number `speed^2 / (g * leg)`: stand, walk, trot, run, with a
//!   band between each pair so a speed on the line does not flicker between two.
//! - **Footfalls.** One cycle per stride; a leg is down for a share of it (the duty factor)
//!   and in the air for the rest. The two legs of a pair are half a cycle apart; each pair is
//!   a gait's shift behind the pair behind it (a walk puts a front foot down a quarter cycle
//!   after the back foot on its side, a trot moves diagonal feet together).
//! - **Stride** from the relative stride law `stride = 2.3 * leg * Fr^0.3`, so a long leg
//!   takes long slow steps and a short one quick short ones at the same speed.
//! - **Stance** 0 has every pair carry; toward 1 the front pairs carry less (they touch for a
//!   shorter share of the cycle) until, past 0.8, they carry nothing and hang and swing as
//!   arms. The spine turns the front of the body up: level at 0, as high as the front feet
//!   still reach the ground up to 0.8 (the back legs bend more to let it), upright at 1.
//! - **Balance.** The hips sit at a share of the back legs' length above the ground under
//!   them, bob with the steps, lean into turns and starts.
//! - **Feet.** A foot that touches down is planted at a point in the world and stays there
//!   until it lifts; a foot in the air swings on an arc from where it lifted to where it will
//!   land: under its hip, half a contact ahead. Standing, a foot that is too far from under its
//!   hip (after a turn or a stop) steps there, one foot at a time.
//!
//! Determinism: `+ - * /`, `sqrt` and `libm` only, on the tick, in scene-id order. The
//! phase, the gait and each foot's planted point are in [`AnimGaitState`], saved and hashed
//! like `HandPoseState`, so a snapshot taken mid-stride resumes the same stride.
//!
//! Ownership in C terms: [`apply`] borrows the world read-only and the rig, and writes into
//! the caller's [`LocalPose`] (owned by `write_poses`). It returns the new state by value;
//! the only heap blocks it makes are the per-leg vectors of that state and the node matrices
//! of its [`Globals`] scratch, freed at return.

use crate::ik::{self, Globals, Root};
use crate::sample::LocalPose;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::body_walk::{Plan, hop, peg_share, plan, support};
use engine_assets::rig::Rig;
use engine_core::gait::{BodyLegs, Cycle, back_bend, cycle, cycle_at, front_carry};
use engine_core::hierarchy::ChildOf;
use engine_core::module::{RayCaster, RayFilter};
use engine_core::scene::SceneId;
use engine_core::spatial::{Body, Vec3};
use engine_core::vmath::{add, cross, dot, len, norm, qconj, qmul, qnorm, qrot, scale, sub};

const G: f32 = engine_core::gait::GRAVITY;
/// Most legs one gait drives.
pub const MAX_LEGS: usize = 8;

/// One leg of an [`AnimGait`].
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct GaitLeg {
    /// Upper, lower and end bone (hip, knee, foot; shoulder, elbow, hand), each a descendant
    /// of the one before.
    pub bones: Vec<String>,
    /// Pair number, 0 for the front pair. The highest number is the back pair, which always
    /// carries the body.
    pub pair: u32,
    /// Which side of its pair: a negative number for one, zero or positive for the other.
    pub side: f32,
}

/// Feet that step by themselves (decision 0836): see the module text. Do not also list the
/// same legs as `Foot` chains in `AnimIk`; other chains (a look, a reach) run after it.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct AnimGait {
    /// Up to [`MAX_LEGS`] legs.
    pub legs: Vec<GaitLeg>,
    /// Bone moved for the body's height and turned for leaning (usually the hips).
    pub hips: String,
    /// Bone turned to raise or lower the front of the body with `stance` (the first spine
    /// bone above the hips); empty: the body keeps the clip's pitch.
    pub spine: String,
    /// Forward in the model's own axes.
    pub forward: Vec3,
    /// 0: every pair of legs carries the body; 1: only the back pair does.
    pub stance: f32,
    /// 0 to 1, how heavy the body moves: longer contact, lower hips, lower steps.
    pub weight: f32,
    /// Metres above and below the body's ground the ray looks for ground.
    pub probe: f32,
}

impl Default for AnimGait {
    fn default() -> Self {
        Self {
            legs: Vec::new(),
            hips: String::new(),
            spine: String::new(),
            forward: Vec3::new(0.0, 0.0, 1.0),
            stance: 0.0,
            weight: 0.5,
            probe: 0.5,
        }
    }
}

/// Put beside an [`AnimGait`] to give parts of the body back to the clip (decision 0839): a
/// clip that lies down or flies, arms that hold or wave while the back legs step. Ease the numbers
/// over a few tenths of a second and nothing jumps. Inverse kinematics still runs after it.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct AnimGaitRelease {
    /// How much the clip has the whole body, 0 (the gait does) to 1.
    pub body: f32,
    /// How much it has single pairs of legs; a pair not listed steps.
    pub pairs: Vec<GaitPairRelease>,
}

/// One pair of an [`AnimGaitRelease`].
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct GaitPairRelease {
    /// [`GaitLeg::pair`].
    pub pair: u32,
    /// 0 steps, 1 follows the clip.
    pub clip: f32,
}

/// Put beside an [`AnimGait`] whose legs are not all whole (decision 0846): pegs and missing
/// legs. The legs left share the steps evenly, the body moves over them and leans less; a leg
/// beside a peg stays down longer (a limp); a body left with one leg that carries hops on it.
/// Write it on the tick: how the body then stands is in the saved and hashed [`AnimGaitState`].
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct AnimGaitLegs {
    /// Legs not listed are whole.
    pub legs: Vec<GaitLegLength>,
}

/// One leg of an [`AnimGaitLegs`].
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct GaitLegLength {
    /// Its place in [`AnimGait::legs`].
    pub leg: u32,
    /// 1 whole, 0 gone, between them a peg: where on the leg's own bones it touches the ground,
    /// as a share of the whole leg (kept to a hundredth). Nothing rests on one under 0.6.
    pub length: f32,
}

impl AnimGaitLegs {
    /// As [`engine_core::spatial::Body::legs`].
    pub fn bytes(&self) -> [u8; MAX_LEGS] {
        let mut out = [0; MAX_LEGS];
        for l in &self.legs {
            if let Some(b) = out.get_mut(l.leg as usize) {
                *b = Body::leg_byte(l.length);
            }
        }
        out
    }
}

/// Which gait an [`AnimGaitState`] is in.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GaitKind {
    #[default]
    Stand,
    Walk,
    Trot,
    Run,
}

/// One foot of an [`AnimGaitState`].
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct GaitFoot {
    /// On the ground (planted at `at`), or in the air (swinging from `at`).
    pub planted: bool,
    /// World point where the foot is planted, or where its swing began.
    pub at: Vec3,
    /// Share of its swing done, 0 to 1, while in the air.
    pub swing: f32,
    /// Seconds it has been planted.
    pub down: f32,
}

/// Where an [`AnimGait`] is (decision 0837): written by the engine every tick.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct AnimGaitState {
    pub gait: GaitKind,
    /// Share of the stride cycle, 0 to 1.
    pub phase: f32,
    /// Speed over the ground, m/s, smoothed.
    pub speed: f32,
    /// Turn rate about up, rad/s, smoothed (positive: counter-clockwise seen from above).
    pub turn: f32,
    /// Change of speed, m/s^2, smoothed.
    pub accel: f32,
    /// Where the entity was, and which way it faced, last tick.
    pub last: Vec3,
    pub heading: Vec3,
    /// One per leg, in the order of `AnimGait::legs`.
    pub feet: Vec<GaitFoot>,
}

/// Why an [`AnimGait`] is refused at load: the text, and the field it is about.
pub fn problem(rig: &Rig, gait: &AnimGait) -> Option<(String, String)> {
    if gait.legs.is_empty() || gait.legs.len() > MAX_LEGS {
        return Some((
            format!("{} legs; a gait takes 1 to {MAX_LEGS}", gait.legs.len()),
            "legs".into(),
        ));
    }
    for (k, leg) in gait.legs.iter().enumerate() {
        if leg.bones.len() != 3 {
            return Some((
                format!(
                    "leg {k} has {} bones; it needs upper, lower and end",
                    leg.bones.len()
                ),
                format!("legs/{k}/bones"),
            ));
        }
        let mut idx = [0usize; 3];
        for (i, b) in leg.bones.iter().enumerate() {
            match rig.node(b) {
                Some(n) => idx[i] = n,
                None => return Some((format!("leg {k}: no bone `{b}`"), format!("legs/{k}/bones"))),
            }
        }
        if !ik::is_ancestor(rig, idx[0], idx[1]) || !ik::is_ancestor(rig, idx[1], idx[2]) {
            return Some((
                format!("leg {k}: each bone must be below the one before"),
                format!("legs/{k}/bones"),
            ));
        }
    }
    for (name, field) in [(&gait.hips, "hips"), (&gait.spine, "spine")] {
        if !name.is_empty() && rig.node(name).is_none() {
            return Some((format!("no bone `{name}`"), field.into()));
        }
    }
    if gait.hips.is_empty() {
        return Some(("`hips` names no bone".into(), "hips".into()));
    }
    let unit = |v: f32| (0.0..=1.0).contains(&v);
    if !unit(gait.stance) || !unit(gait.weight) {
        return Some(("stance and weight are 0 to 1".into(), "stance".into()));
    }
    if gait.probe.is_nan() || gait.probe <= 0.0 || norm(ik::v3(gait.forward)).is_none() {
        return Some((
            "probe must be above 0 and forward not zero".into(),
            "probe".into(),
        ));
    }
    None
}

fn params(kind: GaitKind, weight: f32) -> Cycle {
    cycle(
        match kind {
            GaitKind::Stand => 0,
            GaitKind::Walk => 1,
            GaitKind::Trot => 2,
            GaitKind::Run => 3,
        },
        weight,
    )
}

/// The gait of a body that has gone at Froude number `fr` for a while.
pub(crate) fn kind_at(fr: f32) -> GaitKind {
    choose(GaitKind::Stand, fr)
}

/// How one entity's gait differs from its [`AnimGait`] this tick.
#[derive(Clone, Copy, Default)]
pub(crate) struct Manner<'a> {
    /// The stance of a [`BodyCharacter`](engine_core::spatial::BodyCharacter), which then steps
    /// as the copies of its crowd do, so the two change places without a jump.
    pub(crate) stance: Option<f32>,
    pub(crate) release: Option<&'a AnimGaitRelease>,
    pub(crate) legs: Option<&'a AnimGaitLegs>,
}

/// Where node `i` is at rest, in the model's axes.
fn rest_point(rig: &Rig, i: usize) -> [f32; 3] {
    let mut p = rig.nodes[i].translation;
    let mut at = rig.nodes[i].parent;
    // Bounded by the node count, so a broken rig cannot loop.
    for _ in 0..rig.nodes.len() {
        let Some(n) = at.and_then(|k| rig.nodes.get(k)) else {
            break;
        };
        let s = [p[0] * n.scale[0], p[1] * n.scale[1], p[2] * n.scale[2]];
        p = add(n.translation, qrot(n.rotation, s));
        at = n.parent;
    }
    p
}

/// How high a leg's end bone stands over its sole at rest: no more than half a leg, for a model
/// at rest with its arms out.
pub(crate) fn rest_ankle(rig: &Rig, leg: &[usize; 3]) -> f32 {
    let [a, b, c] = leg.map(|n| rest_point(rig, n));
    c[1].clamp(0.0, 0.5 * (len(sub(b, a)) + len(sub(c, b))))
}

/// How large a node's matrix draws along its X.
fn size(m: &[f32; 16]) -> f32 {
    len([m[0], m[1], m[2]])
}

/// How large node `i` is at rest along its X (its own and its parents' scales).
fn rest_size(rig: &Rig, i: usize) -> f32 {
    let mut s = 1.0;
    let mut at = Some(i);
    for _ in 0..rig.nodes.len() {
        let Some(n) = at.and_then(|k| rig.nodes.get(k)) else {
            break;
        };
        s *= n.scale[0];
        at = n.parent;
    }
    s.abs().max(1e-6)
}

/// Which way a leg's middle joint bends, from its joints at rest: to the side it bends to then,
/// or where it stands nearly straight, forward for a back leg (a knee) and back for a front one
/// (an elbow). Unit length, across the leg.
pub(crate) fn rest_bend(rest: [[f32; 3]; 3], forward: [f32; 3], back: bool) -> [f32; 3] {
    let [a, b, c] = rest;
    let whole = len(sub(b, a)) + len(sub(c, b));
    let own = norm(sub(c, a)).map(|u| {
        let v = sub(b, a);
        sub(v, scale(u, dot(v, u)))
    });
    match own.filter(|v| len(*v) > 0.02 * whole).and_then(norm) {
        Some(v) => v,
        None => scale(forward, if back { 1.0 } else { -1.0 }),
    }
}

/// The gait for Froude number `fr`, staying in `now` inside the band between two gaits.
fn choose(now: GaitKind, fr: f32) -> GaitKind {
    // (up into the faster gait, down out of it)
    const STAND: (f32, f32) = (0.002, 0.0008);
    const TROT: (f32, f32) = (0.5, 0.4);
    const RUN: (f32, f32) = (2.0, 1.6);
    let rank = |k: GaitKind| match k {
        GaitKind::Stand => 0,
        GaitKind::Walk => 1,
        GaitKind::Trot => 2,
        GaitKind::Run => 3,
    };
    let edges = [STAND, TROT, RUN];
    let mut r = rank(now);
    // Up as far as the speed carries, else down as far as it falls.
    while r < 3 && fr > edges[r].0 {
        r += 1;
    }
    while r > 0 && fr < edges[r - 1].1 {
        r -= 1;
    }
    [GaitKind::Stand, GaitKind::Walk, GaitKind::Trot, GaitKind::Run][r]
}

/// Ground under world points: the ray hook when the world offers one, else the plane the
/// entity stands on.
pub(crate) struct Ground<'w> {
    pub(crate) world: Option<(&'w World, RayCaster, Option<u64>)>,
    pub(crate) origin: [f32; 3],
    pub(crate) up: [f32; 3],
    pub(crate) probe: f32,
}

impl Ground<'_> {
    /// The ground point straight below or above `p`.
    pub(crate) fn at(&self, p: [f32; 3]) -> [f32; 3] {
        let on_plane = sub(p, scale(self.up, dot(sub(p, self.origin), self.up)));
        if let Some((world, caster, exclude)) = self.world {
            let from = add(on_plane, scale(self.up, self.probe));
            let filter = RayFilter {
                exclude,
                skip_sensors: true,
            };
            if let Some(hit) = (caster.0)(world, from, scale(self.up, -1.0), self.probe * 2.0, filter) {
                return hit.point;
            }
        }
        on_plane
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn axis_angle(axis: [f32; 3], angle: f32) -> [f32; 4] {
    let (s, c) = (libm::sinf(angle * 0.5), libm::cosf(angle * 0.5));
    qnorm([axis[0] * s, axis[1] * s, axis[2] * s, c])
}

fn frac(x: f32) -> f32 {
    x - libm::floorf(x)
}

/// Poses entity `e`'s legs and body by `gait` and its state, and returns the new one. Reads the ground
/// through the ray hook. `dt` 0 poses without moving on (a loaded or restored scene).
pub(crate) fn apply(
    world: &World,
    e: Entity,
    rig: &Rig,
    gait: &AnimGait,
    local: &mut LocalPose,
    dt: f32,
    manner: Manner,
) -> AnimGaitState {
    let root = Root::of(world, e);
    let before = world.get::<AnimGaitState>(e);
    let exclude = world
        .get::<ChildOf>(e)
        .map(|c| c.parent.0)
        .or_else(|| world.get::<SceneId>(e).map(|s| s.0));
    let up = norm(root.up()).unwrap_or([0.0, 1.0, 0.0]);
    let ground = Ground {
        world: world
            .get_resource::<RayCaster>()
            .copied()
            .map(|c| (world, c, exclude)),
        origin: root.pos(),
        up,
        probe: gait.probe,
    };
    step(rig, gait, before, root, &ground, local, dt, manner)
}

/// The step itself, with the ground given (tests give a plane).
#[allow(clippy::too_many_arguments)] // one caller, and each is a different thing
pub(crate) fn step(
    rig: &Rig,
    gait: &AnimGait,
    before: Option<&AnimGaitState>,
    root: Root,
    ground: &Ground,
    local: &mut LocalPose,
    dt: f32,
    manner: Manner,
) -> AnimGaitState {
    let stance = manner.stance.unwrap_or(gait.stance);
    let as_copies = manner.stance.is_some();
    let given = |v: f32| v.clamp(0.0, 1.0);
    let clip_body = manner.release.map_or(0.0, |r| given(r.body));
    let clip_pair = |pair: u32| {
        let own = manner
            .release
            .and_then(|r| r.pairs.iter().find(|p| p.pair == pair));
        own.map_or(0.0, |p| given(p.clip))
    };
    let mut st = before.cloned().unwrap_or_default();
    // Load checked the gait (`problem`); a leg that does not resolve now leaves the pose alone.
    let mut legs: Vec<[usize; 3]> = Vec::with_capacity(gait.legs.len());
    for l in &gait.legs {
        if l.bones.len() != 3 {
            return st;
        }
        let mut idx = [0usize; 3];
        for (i, b) in l.bones.iter().enumerate() {
            match rig.node(b) {
                Some(n) => idx[i] = n,
                None => return st,
            }
        }
        legs.push(idx);
    }
    let mut g = Globals::new(rig, local);
    if legs.is_empty() || legs.len() > MAX_LEGS || legs.iter().flatten().any(|&i| !g.has(i)) {
        return st;
    }
    let hips = rig.node(&gait.hips).filter(|&i| g.has(i));
    let spine = rig.node(&gait.spine).filter(|&i| g.has(i));
    let up_w = ground.up;
    let up_m = [0.0, 1.0, 0.0];
    let fwd_m = norm(ik::v3(gait.forward)).unwrap_or([0.0, 0.0, 1.0]);
    // Turning `fwd_m` toward `up_m` about this axis raises the front.
    let side_m = norm(cross(fwd_m, up_m)).unwrap_or([-1.0, 0.0, 0.0]);
    let heading = norm(root.dir_to_world(fwd_m)).unwrap_or(fwd_m);

    // Motion since last tick.
    let fresh = st.feet.len() != legs.len();
    let pos = root.pos();
    let (mut covered, mut turned) = (0.0f32, 0.0f32);
    if dt > 0.0 && !fresh {
        let mv = sub(pos, ik::v3(st.last));
        let flat = sub(mv, scale(up_w, dot(mv, up_w)));
        covered = len(flat);
        let speed_now = covered / dt;
        let k = (dt * 6.0).min(1.0);
        let speed = st.speed + (speed_now - st.speed) * k;
        st.accel += ((speed - st.speed) / dt - st.accel) * k;
        st.speed = speed;
        let h0 = ik::v3(st.heading);
        turned = libm::atan2f(dot(cross(h0, heading), up_w), dot(h0, heading));
        let turn_now = turned / dt;
        st.turn += (turn_now - st.turn) * k;
    }
    let velocity = {
        let mv = if fresh {
            [0.0; 3]
        } else {
            sub(pos, ik::v3(st.last))
        };
        let flat = sub(mv, scale(up_w, dot(mv, up_w)));
        // A body that stopped this tick still carries its smoothed speed the way it faces.
        scale(norm(flat).unwrap_or(heading), st.speed)
    };
    st.last = vec3(pos);
    st.heading = vec3(heading);

    // Leg lengths, and which pairs are front and back.
    let mut length: Vec<f32> = legs
        .iter()
        .map(|&[a, b, c]| len(sub(g.pos(b), g.pos(a))) + len(sub(g.pos(c), g.pos(b))))
        .collect();
    let back = gait.legs.iter().map(|l| l.pair).max().unwrap_or(0);
    let front = gait.legs.iter().map(|l| l.pair).min().unwrap_or(0);
    // The end bone's height over the ground in the clip (an ankle stands above its sole); it
    // keeps that height when planted.
    let mut ankle: Vec<f32> = legs
        .iter()
        .zip(&length)
        .map(|(idx, &l)| {
            // A stretched leg's clip puts its end anywhere: there it is the rest height, as large
            // as the bone is now.
            if as_copies {
                rest_ankle(rig, idx) * size(&g.matrix(idx[2])) / rest_size(rig, idx[2])
            } else {
                dot(g.pos(idx[2]), up_m).clamp(0.0, 0.5 * l)
            }
        })
        .collect();
    // Legs that are not whole, and how the others share their work.
    let plan = manner.legs.and_then(|own| {
        let legs = gait.legs.iter().map(|l| (back - l.pair, l.side >= 0.0));
        plan(legs, &own.bytes(), stance)
    });
    let plan = plan.as_ref();
    let hold = |pair: u32| {
        let legs = gait.legs.iter().zip(&length).zip(&ankle);
        let legs = legs.map(|((leg, &l), &a)| (back - leg.pair, l, a));
        let (l, a) = support(legs, back - pair, plan);
        (l.max(1e-3), a)
    };
    let (leg_back, ankle_back) = hold(back);
    let (leg_front, ankle_front) = hold(front);
    // How far down its lower bone each leg ends (1: at its end bone).
    let mut tips = [1.0f32; MAX_LEGS];
    for (k, l) in plan
        .iter()
        .flat_map(|p| p.legs.iter().enumerate().take(legs.len()))
    {
        let whole = gait.legs[k].pair != back && front_carry(stance) <= 0.02;
        if l.length < 1.0 && l.carries && !whole {
            let [a, b, c] = legs[k].map(|n| g.pos(n));
            let (l1, l2) = (len(sub(b, a)), len(sub(c, b)));
            tips[k] = peg_share(l1, l2, l.length);
            length[k] = l1 + l2 * tips[k];
            ankle[k] = 0.0;
        }
    }
    if clip_body >= 1.0 {
        // The clip has it all: the feet wait where it puts them, and step from there later.
        let at = legs.iter().map(|idx| vec3(root.to_world(g.pos(idx[2]))));
        st.feet = at
            .map(|at| GaitFoot {
                planted: true,
                at,
                ..GaitFoot::default()
            })
            .collect();
        return st;
    }
    // The clip's own pose, for the parts it has a share in.
    let clip = (clip_body > 0.0 || manner.release.is_some_and(|r| !r.pairs.is_empty())).then(|| {
        let turns = legs.iter().map(|idx| idx.map(|n| local.rotation[n]));
        let of = |n: Option<usize>| {
            n.map_or(([0.0; 3], [0.0; 4]), |n| {
                (local.translation[n], local.rotation[n])
            })
        };
        (turns.collect::<Vec<_>>(), of(hips), of(spine))
    });
    // Between all fours and upright the back legs bend more (up to a quarter at stance 0.8,
    // where the front stops carrying), so the front rises while its feet still reach.
    let bend = back_bend(stance);
    let numbers = |kind: GaitKind, fr: f32| {
        if as_copies && kind != GaitKind::Stand {
            cycle_at(fr, gait.weight)
        } else {
            params(kind, gait.weight)
        }
    };
    // A character drawn larger has legs as much longer.
    let big = root.size();
    // As a copy strides (decision 0838): the farthest hip of a turning body counts too.
    let own = as_copies.then(|| BodyLegs {
        back: leg_back,
        front: if front == back { 0.0 } else { leg_front },
        far: legs
            .iter()
            .map(|idx| {
                let p = g.pos(idx[0]);
                len(sub(p, scale(up_m, dot(p, up_m))))
            })
            .fold(0.0, f32::max),
        stance,
        contact: plan.map_or(1.0, Plan::contact),
        share: plan.map_or(1.0, Plan::stride),
    });
    let pace = own.map_or(st.speed, |b| {
        let side = st.turn * b.far * big;
        (st.speed * st.speed + side * side).sqrt()
    });
    let fr = pace * pace / (G * leg_back * big);
    let h_back = numbers(st.gait, fr).crouch * leg_back * (1.0 - 0.25 * bend) + ankle_back;

    // Gait, stride and phase.
    if dt > 0.0 {
        st.gait = choose(st.gait, fr);
    }
    let p = numbers(st.gait, fr);
    let stride = match own {
        Some(b) => b.stride(&p, fr).max(1e-3),
        None => {
            let law = leg_back * 2.3 * libm::powf(fr.max(1e-6), 0.3);
            law.clamp(0.35 * leg_back, 4.0 * leg_back) * plan.map_or(1.0, Plan::stride)
        }
    } * big;
    // How much the front pairs carry, from the stance.
    let carry_front = front_carry(stance);
    let carry = |pair: u32| if pair == back { 1.0 } else { carry_front };
    // The front of the body: pitch the spine for the stance (several pairs only).
    let anchor = |g: &Globals, pair: u32| {
        let mut sum = [0.0; 3];
        let mut n = 0.0;
        for (l, idx) in gait.legs.iter().zip(&legs) {
            if l.pair == pair {
                sum = add(sum, g.pos(idx[0]));
                n += 1.0;
            }
        }
        scale(sum, 1.0 / n)
    };
    if let Some(spine) = spine
        && back != front
    {
        let v = sub(anchor(&g, front), anchor(&g, back));
        let (y, z) = (dot(v, up_m), dot(v, fwd_m));
        let span = (y * y + z * z).sqrt();
        if span > 1e-4 {
            let now = libm::atan2f(y, z);
            let asin = |x: f32| libm::asinf(x.clamp(-1.0, 1.0));
            let level = asin((p.crouch * (leg_front - leg_back) + ankle_front - ankle_back) / span);
            // The highest the front may be while its feet still reach the ground.
            let reach = asin((0.9 * leg_front + ankle_front - h_back) / span).max(level);
            // A pose that stands straighter than this keeps its own back.
            let upright = 80.0f32.to_radians().max(now);
            let s = stance;
            // Up to the stance where the front stops carrying the front feet must reach the
            // ground; past it the body rises to upright. The angle is absolute, so a rest
            // pose of any stance turns by the difference.
            let want = if s <= 0.8 {
                level + (reach - level) * (s / 0.8)
            } else {
                reach + (upright - reach) * ((s - 0.8) / 0.2)
            };
            g.turn_later(local, spine, axis_angle(side_m, want - now));
        }
    }

    if let Some(b) = own.filter(|_| dt > 0.0 && st.gait != GaitKind::Stand) {
        // By the ground really covered, as a copy's clock goes on, and before the body moves.
        let side = turned * b.far * big;
        st.phase = frac(st.phase + (covered * covered + side * side).sqrt() / stride);
    }

    // The body goes over the legs it has left.
    let aside = plan.map_or(0.0, |p| {
        let carry = legs.iter().zip(&p.legs).filter(|(_, l)| l.carries);
        let (sum, n) = carry.fold((0.0, 0.0), |(s, n), (idx, _)| {
            (s + dot(g.pos(idx[0]), side_m), n + 1.0f32)
        });
        -p.over * sum / n.max(1.0)
    });
    // The ground's height under the back hips, in the model's axes (one ray a tick).
    let mut ground_y = 0.0f32;
    // Lean into turns, no more than lifts the outer hips by 3 % of a leg (so both still
    // reach), then set the hips' height over the ground.
    if let Some(h) = hips {
        let width = legs
            .iter()
            .map(|idx| {
                let r = g.pos(idx[0]);
                dot(r, side_m).abs()
            })
            .fold(1e-3f32, f32::max);
        let most = libm::asinf((0.03 * leg_back.min(leg_front) / width).min(1.0)).min(0.3);
        let roll = (libm::atanf(st.speed * st.turn / G) * Plan::lean(plan)).clamp(-most, most);
        // The back hips' middle before the roll: a roll about the middle keeps its height.
        let mid = anchor(&g, back);
        g.turn_later(local, h, axis_angle(fwd_m, -roll));
        let under = root.to_model(ground.at(root.to_world(mid)));
        ground_y = dot(under, up_m);
        let bob = match plan.filter(|p| p.hop) {
            Some(_) if st.gait == GaitKind::Stand => 0.0,
            Some(l) => hop(l, st.phase, p.duty, fr) * leg_back,
            None if plan.is_some_and(|p| p.spaced) => 0.0,
            None => p.bob * leg_back * libm::cosf(4.0 * std::f32::consts::PI * st.phase) * fr.min(1.0).sqrt(),
        };
        let want = ground_y + h_back + bob;
        let d = want - dot(mid, up_m);
        g.shift_later(local, h, add(scale(up_m, d), scale(side_m, aside)));
    }
    // One recompute for the spine, the roll and the height together.
    g.recompute(local);

    let carries = |k: usize| plan.is_none_or(|p| p.legs[k].carries);
    let footfall = |k: usize, leg: &GaitLeg, phase: f32| {
        let (other, behind) = (leg.side >= 0.0, back - leg.pair);
        Plan::step(plan, k, other, behind, phase, p.duty, p.shift)
    };
    // Quick enough steps that no carrying foot is left beyond reach: a foot is down while
    // its hip passes over `2 * c`, where `c` is how far ahead or behind the hip a leg of
    // that length reaches at the hip's height. A turning body moves its far hips faster.
    let mut freq = if st.gait == GaitKind::Stand {
        0.0
    } else {
        pace / stride
    };
    // A copy's stride is never too long for its legs already.
    if st.gait != GaitKind::Stand && !as_copies {
        for (k, (leg, idx)) in gait.legs.iter().zip(&legs).enumerate() {
            let (duty, _) = footfall(k, leg, st.phase);
            let duty = duty * carry(leg.pair);
            if duty <= 0.02 || clip_pair(leg.pair) >= 1.0 || !carries(k) {
                continue;
            }
            // The hip's height over the body's ground, as the body now stands.
            let r = g.pos(idx[0]);
            let height = dot(r, up_m) - ground_y - ankle[k];
            let reach = 0.97 * length[k];
            let c = (reach * reach - height * height)
                .max(0.0)
                .sqrt()
                .max(0.05 * length[k]);
            let r = sub(r, scale(up_m, dot(r, up_m)));
            let side = st.turn * len(r) * big;
            let hip_speed = (st.speed * st.speed + side * side).sqrt();
            freq = freq.max(duty * hip_speed / (2.0 * c * big * 0.9));
        }
    }
    if dt > 0.0 && !as_copies {
        st.phase = frac(st.phase + freq * dt);
    }

    // Feet.
    let period = if freq > 0.0 { 1.0 / freq } else { 0.0 };
    let reset = fresh;
    if reset {
        st.feet = vec![GaitFoot::default(); legs.len()];
    }
    // Standing, only one foot steps at a time.
    let reach = if as_copies { 1.0 } else { 0.97 };
    let mut stepping = st.gait == GaitKind::Stand && st.feet.iter().any(|f| !f.planted && f.swing > 0.0);
    for (k, (leg, idx)) in gait.legs.iter().zip(&legs).enumerate() {
        let carry = carry(leg.pair);
        let keep = clip_pair(leg.pair);
        // A stump or nothing goes along too; an arm that is there still hangs.
        let none = !carries(k) && (carry > 0.02 || plan.is_some_and(|p| p.legs[k].length == 0.0));
        if keep >= 1.0 || none {
            // Its bones play the clip and go along with the body.
            st.feet[k] = GaitFoot {
                planted: carry > 0.02 && !none,
                at: vec3(root.to_world(g.pos(idx[2]))),
                ..GaitFoot::default()
            };
            continue;
        }
        let l = length[k];
        let hip = g.pos(idx[0]);
        let below = sub(hip, scale(up_m, dot(hip, up_m)));
        let neutral = root.to_world(below);
        let (duty, phase) = footfall(k, leg, st.phase);
        let duty = duty * carry;
        // Where the hip will be half a contact from now: carried along and turned about the
        // entity's origin.
        let tau = duty * period * 0.5;
        let spin = qrot(axis_angle(up_w, st.turn * tau), sub(neutral, pos));
        let lift_to = scale(up_w, ankle[k] * big);
        // Rays only where a foot needs the ground: in the air, or on a step.
        let landing = |ground: &Ground| add(ground.at(add(add(pos, spin), scale(velocity, tau))), lift_to);
        let under_hip = |ground: &Ground| add(ground.at(neutral), lift_to);
        let foot = &mut st.feet[k];
        let target_w = if carry <= 0.02 {
            // An arm: hangs below its shoulder and swings against the back legs.
            foot.planted = false;
            foot.swing = 0.0;
            let offset = if leg.side < 0.0 { 0.0 } else { 0.5 };
            let swing = libm::sinf(2.0 * std::f32::consts::PI * (st.phase + offset));
            let arm = add(
                scale(up_m, -0.9 * l),
                scale(fwd_m, 0.15 * l * swing * (fr * 4.0).min(1.0)),
            );
            root.to_world(add(hip, arm))
        } else if reset {
            foot.planted = true;
            let at = under_hip(ground);
            foot.at = vec3(at);
            foot.swing = 0.0;
            foot.down = 0.0;
            at
        } else {
            // Moving, a foot lifts when its share of the cycle on the ground is over (after at
            // least half a contact), or early when its hip has left it nearly out of reach (a
            // start from standing, a sharp turn). Standing, a foot steps when it is too far
            // from under its hip, one foot at a time.
            let moving = st.gait != GaitKind::Stand;
            let down = phase < duty;
            // The quickest a step is made: a late step, or one while standing.
            let quick = 1.0 / (0.15 + 0.1 * l);
            if foot.planted {
                foot.down += dt;
                let from_hip = len(sub(root.to_model(ik::v3(foot.at)), hip));
                let lift = if moving {
                    (!down && foot.down >= 0.5 * duty * period) || from_hip > reach * l
                } else {
                    // Measured along the ground (no ray while it stays).
                    let off = sub(ik::v3(foot.at), add(neutral, lift_to));
                    !stepping && len(sub(off, scale(up_w, dot(off, up_w)))) > 0.18 * l * big
                };
                if lift {
                    foot.planted = false;
                    foot.swing = 0.0;
                    stepping |= !moving;
                }
            }
            if foot.planted {
                ik::v3(foot.at)
            } else {
                // The swing takes the cycle's share in the air, or less when it is late.
                let mut rate = if moving {
                    freq / (1.0 - duty).max(1e-3)
                } else {
                    0.0
                };
                if !moving || down {
                    rate = rate.max(quick);
                }
                let mut left = 0.0;
                if as_copies && moving {
                    (foot.swing, left) = copy_swing(foot.swing, phase, duty, period, quick, dt);
                } else {
                    foot.swing = (foot.swing + rate * dt).min(1.0);
                }
                let to = if moving && as_copies {
                    // Where it will land, not where it would now: a copy's foot is still when
                    // it touches down.
                    let spin = qrot(axis_angle(up_w, st.turn * left), sub(neutral, pos));
                    let go = qrot(axis_angle(up_w, 0.5 * st.turn * left), scale(velocity, left));
                    add(ground.at(add(add(pos, spin), go)), lift_to)
                } else if moving {
                    landing(ground)
                } else {
                    under_hip(ground)
                };
                let at = arc_point(ik::v3(foot.at), to, foot.swing, p.lift * l * big, up_w);
                if foot.swing >= 1.0 {
                    foot.planted = true;
                    foot.at = vec3(to);
                    foot.swing = 0.0;
                    foot.down = 0.0;
                }
                at
            }
        };
        // The foot keeps the turn it had before the leg bends (it stays level).
        let end_before = g.rot(idx[2]);
        // The knee bends to the leg's own side at rest, never to where the clip's thigh points
        // just now: a leg swinging past that line would turn its knee round.
        let rest = idx.map(|n| rest_point(rig, n));
        let pole = add(hip, rest_bend(rest, fwd_m, leg.pair == back));
        ik::reach(&mut g, local, idx, root.to_model(target_w), Some(pole), tips[k]);
        if tips[k] >= 1.0 {
            let end_now = g.rot(idx[2]);
            g.turn_later(local, idx[2], qnorm(qmul(end_before, qconj(end_now))));
        }
    }
    if let Some((turns, hips_was, spine_was)) = clip {
        for ((leg, idx), was) in gait.legs.iter().zip(&legs).zip(turns) {
            let k = 1.0 - (1.0 - clip_body) * (1.0 - clip_pair(leg.pair));
            for (&n, q) in idx.iter().zip(was).filter(|_| k > 0.0) {
                local.rotation[n] = ik::nlerp(local.rotation[n], q, k);
            }
        }
        for (n, (t, q)) in [(hips, hips_was), (spine, spine_was)] {
            if let Some(n) = n.filter(|_| clip_body > 0.0) {
                local.rotation[n] = ik::nlerp(local.rotation[n], q, clip_body);
                let now = local.translation[n];
                local.translation[n] = std::array::from_fn(|i| now[i] + (t[i] - now[i]) * clip_body);
            }
        }
    }
    st
}

/// Moves a foot in the air on by a tick as a crowd copy's goes (decision 0838): its swing, and
/// the seconds from now until its hip is over where it lands. In step, that is the stride's own
/// share of the air, and the landing falls within the tick.
fn copy_swing(swing: f32, phase: f32, duty: f32, period: f32, quick: f32, dt: f32) -> (f32, f32) {
    let tau = 0.5 * duty * period;
    let tick = dt / ((1.0 - duty).max(1e-3) * period).max(1e-6);
    let fast = tick.max(quick * dt);
    // Further on than one lifted since the middle of its contact can be: still on its way to
    // where it should have landed when the stride began.
    let middle = (phase - 0.5 * duty) * period;
    if middle < 0.0 || swing > middle / dt.max(1e-6) * fast + 1.5 * tick {
        return ((swing + fast).min(1.0), tau - phase * period);
    }
    let left = tau + (1.0 - phase) * period;
    let share = (phase - duty) / (1.0 - duty).max(1e-3);
    let next = swing + tick;
    let now = if share < 0.0 {
        swing + fast // lifted early
    } else if (next - share).abs() <= 1.5 * tick {
        share
    } else if next > share {
        next // early too, and stays ahead
    } else {
        next + tick // late, and catches up at twice the pace
    };
    (now.min(0.9999), left)
}

/// A point on a swing from `from` to `to`, `u` of the way, raised `lift` along `up` at the
/// middle.
fn arc_point(from: [f32; 3], to: [f32; 3], u: f32, lift: f32, up: [f32; 3]) -> [f32; 3] {
    let flat = add(from, scale(sub(to, from), smooth(u)));
    add(
        flat,
        scale(up, lift * libm::sinf(std::f32::consts::PI * u.clamp(0.0, 1.0))),
    )
}

pub(crate) fn vec3(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use engine_assets::rig::RigNode;

    const DT: f32 = 1.0 / 60.0;
    /// Spine length (back hips to front shoulders) of the test body.
    const SPAN: f32 = 0.8;
    /// Radius of the body's capsule for the limb check.
    const BODY: f32 = 0.1;

    fn node(name: &str, parent: Option<usize>, t: [f32; 3]) -> RigNode {
        RigNode {
            name: name.into(),
            parent,
            translation: t,
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        }
    }

    /// A four-legged body standing on all fours, legs `leg` long with the knee a little
    /// forward, front legs on a chest `SPAN` ahead of the hips.
    pub(crate) fn body(leg: f32) -> (Rig, AnimGait) {
        let h = leg * 0.95;
        let mut nodes = vec![
            node("hips", None, [0.0, h, 0.0]),
            node("spine", Some(0), [0.0, 0.0, 0.0]),
            node("chest", Some(1), [0.0, 0.0, SPAN]),
        ];
        let mut legs = Vec::new();
        for (pair, parent, prefix) in [(0u32, 2usize, "arm"), (1, 0, "leg")] {
            for (side, x) in [(-1.0f32, -0.15f32), (1.0, 0.15)] {
                let a = nodes.len();
                let tag = if side < 0.0 { "l" } else { "r" };
                nodes.push(node(&format!("{prefix}_up_{tag}"), Some(parent), [x, 0.0, 0.0]));
                nodes.push(node(
                    &format!("{prefix}_low_{tag}"),
                    Some(a),
                    [0.0, -0.5 * leg, 0.06 * leg],
                ));
                nodes.push(node(
                    &format!("{prefix}_end_{tag}"),
                    Some(a + 1),
                    [0.0, -0.5 * leg, -0.06 * leg],
                ));
                legs.push(GaitLeg {
                    bones: (a..a + 3).map(|i| nodes[i].name.clone()).collect(),
                    pair,
                    side,
                });
            }
        }
        let rig = Rig {
            morph_weights: vec![Vec::new(); nodes.len()],
            nodes,
            ..Default::default()
        };
        let gait = AnimGait {
            legs,
            hips: "hips".into(),
            spine: "spine".into(),
            ..Default::default()
        };
        (rig, gait)
    }

    /// What a run measured.
    #[derive(Debug, Default)]
    struct Run {
        /// Largest distance a planted foot moved while planted, metres.
        slide: f32,
        /// Smallest distance of a knee or foot from the body's axis, metres.
        clearance: f32,
        /// Gaits seen, in order (repeats left out).
        gaits: Vec<GaitKind>,
        /// Largest distance of a carrying foot below or above the ground when planted.
        float: f32,
        /// Largest distance any foot moved in one tick (a jump would show here).
        jump: f32,
        /// Pitch of the body's axis above level while standing at the end, degrees.
        pitch: f32,
        /// Hips over the ground at the end, as a share of leg length.
        height: f32,
        /// Strides taken.
        strides: u32,
    }

    /// Stand, walk, trot, turn a quarter circle, stop and stand, at `stance`. Returns what
    /// was measured and the last state.
    fn run(leg: f32, stance: f32) -> (Run, AnimGaitState) {
        run_as(leg, stance, false)
    }

    /// [`run`], stepping as a crowd copy does when `copies`.
    fn run_as(leg: f32, stance: f32, copies: bool) -> (Run, AnimGaitState) {
        run_on(leg, stance, copies, &[])
    }

    /// [`run_as`] on legs of which some are pegs or gone: their places and lengths.
    fn run_on(leg: f32, stance: f32, copies: bool, own: &[(u32, f32)]) -> (Run, AnimGaitState) {
        let lengths = AnimGaitLegs {
            legs: own
                .iter()
                .map(|&(leg, length)| GaitLegLength { leg, length })
                .collect(),
        };
        // Where a leg touches the ground: its end, or a peg's.
        let tip = |k: usize, [a, b, c]: [[f32; 3]; 3]| match own.iter().find(|o| o.0 as usize == k) {
            Some(&(_, l)) if l > 0.0 => {
                let share = peg_share(len(sub(b, a)), len(sub(c, b)), l);
                add(b, scale(sub(c, b), share))
            }
            _ => c,
        };
        let (rig, mut gait) = body(leg);
        gait.stance = stance;
        let ground = Ground {
            world: None,
            origin: [0.0; 3],
            up: [0.0, 1.0, 0.0],
            probe: 1.0,
        };
        let walk = (0.25 * G * leg).sqrt();
        let trot = (1.0 * G * leg).sqrt();
        let mut pos = [0.0f32; 3];
        let mut yaw = 0.0f32;
        let mut state: Option<AnimGaitState> = None;
        let mut out = Run {
            clearance: f32::MAX,
            ..Default::default()
        };
        // Per foot: where it was when it was last seen planted, and that point.
        let mut held: Vec<Option<([f32; 3], [f32; 3])>> = vec![None; gait.legs.len()];
        let mut last_feet: Vec<Option<[f32; 3]>> = vec![None; gait.legs.len()];
        let ticks = 12 * 60;
        for tick in 0..ticks {
            let t = tick as f32 * DT;
            let speed = match t {
                t if t < 1.0 => 0.0,
                t if t < 2.0 => walk * (t - 1.0),
                t if t < 4.0 => walk,
                t if t < 5.0 => walk + (trot - walk) * (t - 4.0),
                t if t < 8.0 => trot,
                t if t < 9.0 => trot * (9.0 - t),
                _ => 0.0,
            };
            // A quarter turn while trotting.
            if (6.0..7.0).contains(&t) {
                yaw += std::f32::consts::FRAC_PI_2 * DT;
            }
            let q = axis_angle([0.0, 1.0, 0.0], yaw);
            pos = add(pos, scale(qrot(q, [0.0, 0.0, 1.0]), speed * DT));
            let root = Root::new(pos, q);
            let mut local = LocalPose::rest(&rig);
            let next = step(
                &rig,
                &gait,
                state.as_ref(),
                root,
                &ground,
                &mut local,
                DT,
                Manner {
                    stance: copies.then_some(stance),
                    legs: Some(&lengths),
                    ..Manner::default()
                },
            );
            if out.gaits.last() != Some(&next.gait) {
                out.gaits.push(next.gait);
            }
            let nodes = local.model_space(&rig);
            let world = |i: usize| root.to_world([nodes[i][12], nodes[i][13], nodes[i][14]]);
            let idx: Vec<[usize; 3]> = gait
                .legs
                .iter()
                .map(|l| {
                    let mut i = [0; 3];
                    for (k, b) in l.bones.iter().enumerate() {
                        i[k] = rig.node(b).unwrap();
                    }
                    i
                })
                .collect();
            // The body's axis: back hip joints to front shoulder joints.
            let mid = |pair: u32| {
                let v: Vec<[f32; 3]> = gait
                    .legs
                    .iter()
                    .zip(&idx)
                    .filter(|(l, _)| l.pair == pair)
                    .map(|(_, i)| world(i[0]))
                    .collect();
                scale(add(v[0], v[1]), 0.5)
            };
            let (a, b) = (mid(1), mid(0));
            let axis = sub(b, a);
            out.pitch = libm::atan2f(axis[1], (axis[0] * axis[0] + axis[2] * axis[2]).sqrt()).to_degrees();
            out.height = a[1] / leg;
            if let Some(s) = &state
                && next.phase < s.phase
            {
                out.strides += 1;
            }
            for (k, i) in idx.iter().enumerate() {
                for &j in &i[1..] {
                    out.clearance = out.clearance.min(segment_distance(world(j), a, b));
                }
                let foot = &next.feet[k];
                let at = tip(k, i.map(world));
                if let Some(before) = last_feet[k] {
                    let d = len(sub(at, before));
                    out.jump = out.jump.max(d);
                }
                last_feet[k] = Some(at);
                if foot.planted {
                    let point = ik::v3(foot.at);
                    match held[k] {
                        Some((first, p)) if len(sub(p, point)) < 1e-6 => {
                            out.slide = out.slide.max(len(sub(at, first)));
                        }
                        _ => {
                            held[k] = Some((at, point));
                            out.float = out.float.max(at[1].abs());
                        }
                    }
                } else {
                    held[k] = None;
                }
            }
            state = Some(next);
        }
        (out, state.unwrap())
    }

    fn segment_distance(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
        let ab = sub(b, a);
        let t = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-9)).clamp(0.0, 1.0);
        len(sub(p, add(a, scale(ab, t))))
    }

    #[test]
    fn pegs_and_missing_legs_walk_and_stop_on_planted_feet() {
        // `body` lists its front pair first.
        for (name, stance, own) in [
            ("peg", 1.0f32, &[(2u32, 0.7f32)][..]),
            ("hop", 1.0, &[(3, 0.0)]),
            ("hop on a peg", 1.0, &[(2, 0.0), (3, 0.8)]),
            ("peg of four", 0.0, &[(1, 0.7)]),
            ("three, a back one gone", 0.0, &[(2, 0.0)]),
            ("three, a front one a stump", 0.0, &[(1, 0.3)]),
            ("two across", 0.0, &[(0, 0.0), (3, 0.0)]),
        ] {
            for (leg, copies) in [(0.35f32, false), (1.2, false), (0.35, true), (1.2, true)] {
                let (r, last) = run_on(leg, stance, copies, own);
                println!(
                    "{name}, leg {leg} copies {copies}: slide {:.4} m, float {:.4} m, jump {:.3} m, hips {:.2} of leg, {} strides",
                    r.slide, r.float, r.jump, r.height, r.strides
                );
                assert!(r.slide < 1e-3 && r.float < 1e-3, "{name} {r:?}");
                assert!(r.jump <= 8.0 * (G * leg).sqrt() * DT + 0.02, "{name} {r:?}");
                let down = last.feet.iter().filter(|f| f.planted).count();
                let gone = own.iter().filter(|o| o.1 < 0.6).count();
                let carry = if stance > 0.8 { 2 } else { 4 } - gone;
                assert_eq!(down, carry, "{name}: every leg left stands at the end");
            }
        }
    }

    #[test]
    fn five_stances_at_short_and_long_legs_keep_feet_planted() {
        for (leg, copies) in [(0.35f32, false), (1.2, false), (0.35, true), (1.2, true)] {
            let mut pitch = -90.0f32;
            for stance in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                let (r, last) = run_as(leg, stance, copies);
                println!(
                    "leg {leg} stance {stance} copies {copies}: slide {:.4} m, clearance {:.3} m, float {:.4} m, jump {:.3} m, pitch {:.0} deg, hips {:.2} of leg, {} strides",
                    r.slide, r.clearance, r.float, r.jump, r.pitch, r.height, r.strides
                );
                // Feet move without jumps: no foot moves further in a tick than six times what
                // the body covers at its fastest (a swinging foot moves at two to four times
                // the body's speed), with a little for the lift.
                let trot = (G * leg).sqrt();
                assert!(
                    r.jump <= 6.0 * trot * DT + 0.02,
                    "leg {leg} stance {stance}: a foot jumped {} m",
                    r.jump
                );
                assert!(
                    (0.65..=1.0).contains(&r.height),
                    "leg {leg} stance {stance}: hips at {} of the leg",
                    r.height
                );
                // Level on all fours, rising with the stance, upright on two.
                assert!(
                    r.pitch >= pitch - 0.5,
                    "leg {leg}: stance {stance} pitches {} after {pitch}",
                    r.pitch
                );
                pitch = r.pitch;
                match stance {
                    s if s <= 0.0 => assert!(r.pitch.abs() < 5.0, "pitch {}", r.pitch),
                    s if s >= 1.0 => assert!(r.pitch > 70.0, "pitch {}", r.pitch),
                    _ => {}
                }
                assert!(
                    r.slide <= 0.02,
                    "leg {leg} stance {stance}: a planted foot slid {} m",
                    r.slide
                );
                assert!(
                    r.clearance > BODY,
                    "leg {leg} stance {stance}: a limb came {} m from the body's axis",
                    r.clearance
                );
                assert!(
                    r.float <= 0.02,
                    "leg {leg} stance {stance}: a foot landed {} m off the ground",
                    r.float
                );
                assert_eq!(
                    r.gaits,
                    vec![
                        GaitKind::Stand,
                        GaitKind::Walk,
                        GaitKind::Trot,
                        GaitKind::Walk,
                        GaitKind::Stand
                    ],
                    "leg {leg} stance {stance}"
                );
                assert_eq!(last.gait, GaitKind::Stand);
                assert!(
                    last.feet
                        .iter()
                        .zip(&body(leg).1.legs)
                        .all(|(f, l)| f.planted || (l.pair == 0 && stance > 0.79))
                );
            }
        }
    }

    /// Knees bend forward and elbows back all through a run, however straight the legs stand in
    /// the clip: a leg swinging past the line of its own thigh used to turn its knee round.
    #[test]
    fn knees_keep_their_side_when_legs_stand_straight() {
        for knee in [0.0f32, 0.004, 0.06] {
            let (mut rig, gait) = body(0.8);
            for l in &gait.legs {
                // Knees ahead of a back leg, elbows behind a front one.
                let side = if l.pair == 1 { knee } else { -knee } * 0.8;
                let (b, c) = (rig.node(&l.bones[1]).unwrap(), rig.node(&l.bones[2]).unwrap());
                rig.nodes[b].translation[2] = side;
                rig.nodes[c].translation[2] = -side;
            }
            let ground = Ground {
                world: None,
                origin: [0.0; 3],
                up: [0.0, 1.0, 0.0],
                probe: 1.0,
            };
            let mut state: Option<AnimGaitState> = None;
            let mut pos = [0.0f32; 3];
            for tick in 0..360 {
                pos[2] += 3.5 * (tick as f32 / 180.0).min(1.0) * DT;
                let mut local = LocalPose::rest(&rig);
                let root = Root::new(pos, [0.0, 0.0, 0.0, 1.0]);
                state = Some(step(
                    &rig,
                    &gait,
                    state.as_ref(),
                    root,
                    &ground,
                    &mut local,
                    DT,
                    Manner::default(),
                ));
                let m = local.model_space(&rig);
                for l in &gait.legs {
                    let [a, b, c] = [0, 1, 2].map(|i| {
                        let n = rig.node(&l.bones[i]).unwrap();
                        [m[n][12], m[n][13], m[n][14]]
                    });
                    let u = norm(sub(c, a)).unwrap();
                    let v = sub(b, a);
                    let off = sub(v, scale(u, dot(v, u)))[2];
                    let side = if l.pair == 1 { 1.0 } else { -1.0 };
                    assert!(
                        off * side > -1e-3,
                        "knee {knee}, tick {tick}, pair {}: {off} m",
                        l.pair
                    );
                }
            }
        }
    }

    #[test]
    fn the_same_run_gives_the_same_state() {
        let (_, a) = run(0.6, 0.4);
        let (_, b) = run(0.6, 0.4);
        assert_eq!(a, b);
    }

    #[test]
    fn a_bad_gait_is_refused() {
        let (rig, mut gait) = body(0.5);
        assert_eq!(problem(&rig, &gait), None);
        gait.legs[0].bones.swap(0, 2);
        assert!(problem(&rig, &gait).is_some());
        let (_, mut gait) = body(0.5);
        gait.hips = "tail".into();
        assert!(problem(&rig, &gait).is_some());
        let (_, mut gait) = body(0.5);
        gait.stance = 1.5;
        assert!(problem(&rig, &gait).is_some());
    }
}

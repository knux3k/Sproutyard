//! Reaching and looking: inverse kinematics applied after overlays (decisions 0456, 0457).
//!
//! An [`AnimIk`] component lists chains that bend the animated pose toward targets each
//! tick, after the `Animator` layers and the `AnimOverlays` are blended:
//!
//! - `Reach`: a two-bone limb (shoulder, elbow, hand; hip, knee, foot) puts its end on a
//!   point. The bend keeps the side the clip gives it, or turns toward `pole`. A point out of
//!   reach gets a straight limb pointing at it.
//! - `Look`: one or more bones (spine, neck, head; an eye) turn so the last bone's `axis`
//!   points at the target, never more than `max_angle` degrees from where the clip points
//!   it. Several bones share the turn, the last one taking the rest.
//! - `Chain`: any number of bones (tails, tentacles) reach with FABRIK.
//! - `Foot`: a `Reach` leg whose target is found by a ray down through the ray hook in core
//!   ([`RayCaster`], offered by physics): the foot keeps its height above the ground from the
//!   clip, and turns to lie on the slope. With `hips` named, the hips sink so that a foot on
//!   lower ground still reaches it.
//!
//! The solve is stateless: it reads the pose of this tick, the targets and the ground, and
//! keeps nothing between ticks, so saves and hashes are those of the components alone. Plain
//! `+ - * /` and `sqrt`, plus `libm` for the cosine of an angle limit (area rules).
//!
//! Ownership, for a C reader: [`solve`] borrows the world read-only and the rig, and writes
//! into the caller's [`LocalPose`] (one array per transform part, owned by the caller on the
//! stack frame of `write_poses`). The [`Globals`] scratch it builds holds one model-space
//! matrix and rotation per node in two heap `Vec`s, freed at return.

use crate::sample::LocalPose;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::rig::{Rig, mul, trs};
use engine_core::builtin::{Position, SceneRef};
use engine_core::hierarchy::ChildOf;
use engine_core::module::{RayCaster, RayFilter};
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3};
use engine_core::vmath::{add, arc, cross, dot, len, norm, qconj, qmul, qnorm, qrot, scale, sub};
use std::collections::BTreeMap;

/// What an [`IkChain`] does with its bones.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IkKind {
    /// Two-bone limb: `bones` are the upper bone, the lower bone and the end (each a
    /// descendant of the one before). The end lands on the target when it is in reach.
    #[default]
    Reach,
    /// Turn `bones` (root first) so the last one's `axis` points at the target, within
    /// `max_angle` degrees of the animated direction.
    Look,
    /// Any number of bones, root first, the last being the end that reaches (FABRIK).
    Chain,
    /// A `Reach` leg (hip, knee, foot) whose target is the ground under the animated foot.
    Foot,
}

/// One chain of an [`AnimIk`].
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct IkChain {
    /// A name for the chain (shown in errors).
    pub name: String,
    pub kind: IkKind,
    /// Bone (node) names, root first: 3 for `Reach` and `Foot` (upper, lower, end), 1 or
    /// more for `Look`, 2 or more for `Chain`.
    pub bones: Vec<String>,
    /// Entity to reach or look at (`null`: none); `point` is then an offset from it in
    /// world axes.
    pub target: Option<SceneRef>,
    /// World point to reach or look at (with `target`: offset from that entity). Unused by
    /// `Foot`.
    pub point: Vec3,
    /// World point the elbow or knee bends toward (`Reach`, `Foot`); none keeps the
    /// clip's bend (`null` in a scene file).
    pub pole: Option<Vec3>,
    /// `Look`: the direction in the last bone's own axes that should point at the target
    /// (for example the face's forward).
    pub axis: Vec3,
    /// `Look`: the most degrees the last bone may turn away from the clip's direction (180 or
    /// more: no limit).
    pub max_angle: f32,
    /// 0 to 1: how far the bones move from the clip's pose to the solved pose.
    pub weight: f32,
    /// `Chain`: FABRIK passes per tick (at most 32).
    pub iterations: u32,
    /// `Foot`: metres above and below the clip's ground the ray looks for ground.
    pub probe: f32,
}

impl IkChain {
    /// Most FABRIK passes a chain may ask for per tick.
    pub const MAX_ITERATIONS: u32 = 32;
}

/// Inverse kinematics on an animated model, applied after its overlays: limbs reach,
/// heads look, feet stand on the ground. Chains run in order, each on the pose the one
/// before left. A model without it animates as before.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct AnimIk {
    pub chains: Vec<IkChain>,
    /// Bone moved down so that `Foot` chains standing on lower ground reach it (usually the
    /// hips); empty: none.
    pub hips: String,
}

/// Why a chain is refused at load: the text, and the field it is about.
pub fn chain_problem(rig: &Rig, chain: &IkChain) -> Option<(String, &'static str)> {
    let n = chain.bones.len();
    let count_ok = match chain.kind {
        IkKind::Reach | IkKind::Foot => n == 3,
        IkKind::Look => n >= 1,
        IkKind::Chain => n >= 2,
    };
    if !count_ok {
        let want = match chain.kind {
            IkKind::Reach | IkKind::Foot => "3 bones (upper, lower, end)",
            IkKind::Look => "1 bone or more",
            IkKind::Chain => "2 bones or more",
        };
        return Some((
            format!(
                "chain `{}` ({:?}) has {n} bones; it needs {want}",
                chain.name, chain.kind
            ),
            "bones",
        ));
    }
    let mut idx = Vec::with_capacity(n);
    for b in &chain.bones {
        match rig.node(b) {
            Some(i) => idx.push(i),
            None => return Some((format!("chain `{}`: no bone `{b}`", chain.name), "bones")),
        }
    }
    if chain.kind != IkKind::Look {
        for w in idx.windows(2) {
            if !is_ancestor(rig, w[0], w[1]) {
                return Some((
                    format!(
                        "chain `{}`: `{}` is not a parent (or grandparent) of `{}`",
                        chain.name, rig.nodes[w[0]].name, rig.nodes[w[1]].name
                    ),
                    "bones",
                ));
            }
        }
    }
    if !(0.0..=1.0).contains(&chain.weight) {
        return Some((format!("chain `{}`: weight must be 0 to 1", chain.name), "weight"));
    }
    if chain.iterations > IkChain::MAX_ITERATIONS {
        return Some((
            format!(
                "chain `{}`: at most {} iterations",
                chain.name,
                IkChain::MAX_ITERATIONS
            ),
            "iterations",
        ));
    }
    if chain.kind == IkKind::Look && len(v3(chain.axis)) < 1e-6 {
        return Some((format!("chain `{}`: axis must not be zero", chain.name), "axis"));
    }
    if !(chain.probe.is_finite() && chain.probe >= 0.0 && chain.max_angle.is_finite()) {
        return Some((
            format!(
                "chain `{}`: probe and max_angle must be finite, probe 0 or more",
                chain.name
            ),
            "probe",
        ));
    }
    None
}

/// True when `a` is a strict ancestor of `b`.
pub(crate) fn is_ancestor(rig: &Rig, a: usize, b: usize) -> bool {
    let mut cur = rig.nodes.get(b).and_then(|n| n.parent);
    while let Some(p) = cur {
        if p == a {
            return true;
        }
        cur = rig.nodes.get(p).and_then(|n| n.parent);
    }
    false
}

pub(crate) fn v3(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Model-space matrix and rotation of every node, kept up to date as chains turn bones.
/// Rotations are composed as quaternions, which equals the matrices' rotation for the
/// uniform scales rigs use.
pub(crate) struct Globals<'a> {
    rig: &'a Rig,
    /// Parents before children (from `Rig::order`).
    order: Vec<usize>,
    m: Vec<[f32; 16]>,
    q: Vec<[f32; 4]>,
    /// Scratch for `refresh`: which nodes moved.
    dirty: Vec<bool>,
}

impl<'a> Globals<'a> {
    pub(crate) fn new(rig: &'a Rig, local: &LocalPose) -> Self {
        let n = local.translation.len().min(rig.nodes.len());
        let mut g = Self {
            rig,
            order: rig.order().into_iter().filter(|&i| i < n).collect(),
            m: vec![engine_assets::rig::IDENTITY; n],
            q: vec![[0.0, 0.0, 0.0, 1.0]; n],
            dirty: vec![true; n],
        };
        g.recompute(local);
        g
    }

    /// Recomputes every node marked dirty and its descendants, then clears the marks.
    pub(crate) fn recompute(&mut self, local: &LocalPose) {
        for k in 0..self.order.len() {
            let i = self.order[k];
            let parent = self.rig.nodes[i].parent.filter(|&p| p < self.m.len());
            if let Some(p) = parent
                && self.dirty[p]
            {
                self.dirty[i] = true;
            }
            if !self.dirty[i] {
                continue;
            }
            let l = trs(local.translation[i], local.rotation[i], local.scale[i]);
            match parent {
                Some(p) => {
                    self.m[i] = mul(&self.m[p], &l);
                    self.q[i] = qnorm(qmul(self.q[p], local.rotation[i]));
                }
                None => {
                    self.m[i] = l;
                    self.q[i] = qnorm(local.rotation[i]);
                }
            }
        }
        self.dirty.iter_mut().for_each(|d| *d = false);
    }

    pub(crate) fn pos(&self, i: usize) -> [f32; 3] {
        [self.m[i][12], self.m[i][13], self.m[i][14]]
    }

    /// Model-space rotation of node `i`.
    pub(crate) fn rot(&self, i: usize) -> [f32; 4] {
        self.q[i]
    }

    /// Model-space matrix of node `i` (column-major).
    pub(crate) fn matrix(&self, i: usize) -> [f32; 16] {
        self.m[i]
    }

    /// Whether node `i` has a model-space entry (the pose may have fewer nodes than the rig).
    pub(crate) fn has(&self, i: usize) -> bool {
        i < self.m.len()
    }

    /// The model-space matrices, giving up the scratch.
    pub(crate) fn into_nodes(self) -> Vec<[f32; 16]> {
        self.m
    }

    /// Turns node `i` by `delta` in model space (its children follow).
    pub(crate) fn turn(&mut self, local: &mut LocalPose, i: usize, delta: [f32; 4]) {
        let new_global = qnorm(qmul(delta, self.q[i]));
        local.rotation[i] = match self.rig.nodes[i].parent.filter(|&p| p < self.q.len()) {
            Some(p) => qnorm(qmul(qconj(self.q[p]), new_global)),
            None => new_global,
        };
        self.dirty[i] = true;
        self.recompute(local);
    }

    /// [`Self::turn`] without the recompute: marks node `i` for the next one. For several
    /// small changes whose own positions are not read in between (the gait's body).
    pub(crate) fn turn_later(&mut self, local: &mut LocalPose, i: usize, delta: [f32; 4]) {
        let new_global = qnorm(qmul(delta, self.q[i]));
        local.rotation[i] = match self.rig.nodes[i].parent.filter(|&p| p < self.q.len()) {
            Some(p) => qnorm(qmul(qconj(self.q[p]), new_global)),
            None => new_global,
        };
        self.dirty[i] = true;
    }

    /// [`Self::shift`] without the recompute (see [`Self::turn_later`]).
    pub(crate) fn shift_later(&mut self, local: &mut LocalPose, i: usize, delta: [f32; 3]) {
        let d = match self.rig.nodes[i].parent.filter(|&p| p < self.m.len()) {
            Some(p) => to_parent_axes(&self.m[p], delta),
            None => delta,
        };
        local.translation[i] = add(local.translation[i], d);
        self.dirty[i] = true;
    }

    /// Moves node `i` by `delta` in model space.
    pub(crate) fn shift(&mut self, local: &mut LocalPose, i: usize, delta: [f32; 3]) {
        let d = match self.rig.nodes[i].parent.filter(|&p| p < self.m.len()) {
            Some(p) => to_parent_axes(&self.m[p], delta),
            None => delta,
        };
        local.translation[i] = add(local.translation[i], d);
        self.dirty[i] = true;
        self.recompute(local);
    }
}

/// A model-space vector in the axes of a parent matrix (rotation times scale, no shear).
fn to_parent_axes(m: &[f32; 16], v: [f32; 3]) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let c = [m[k * 4], m[k * 4 + 1], m[k * 4 + 2]];
        let l2 = dot(c, c);
        *o = if l2 > 1e-12 { dot(v, c) / l2 } else { 0.0 };
    }
    out
}

/// Where the model sits in the world: the entity's `Transform` with `Position` as the
/// translation, as the renderer and `anim_pose` place it.
#[derive(Clone, Copy)]
pub(crate) struct Root {
    t: [f32; 3],
    q: [f32; 4],
    s: [f32; 3],
}

impl Root {
    pub(crate) fn of(world: &World, e: Entity) -> Self {
        let tr = world.get::<Transform>(e).copied().unwrap_or_default();
        let t = world
            .get::<Position>(e)
            .map_or(v3(tr.translation), |p| [p.x, p.y, p.z]);
        let r = tr.rotation;
        Self {
            t,
            q: qnorm([r.x, r.y, r.z, r.w]),
            s: v3(tr.scale),
        }
    }
    pub(crate) fn to_model(self, p: [f32; 3]) -> [f32; 3] {
        let l = qrot(qconj(self.q), sub(p, self.t));
        [div(l[0], self.s[0]), div(l[1], self.s[1]), div(l[2], self.s[2])]
    }
    pub(crate) fn dir_to_model(self, d: [f32; 3]) -> [f32; 3] {
        let l = qrot(qconj(self.q), d);
        [div(l[0], self.s[0]), div(l[1], self.s[1]), div(l[2], self.s[2])]
    }
    pub(crate) fn to_world(self, p: [f32; 3]) -> [f32; 3] {
        add(
            self.t,
            qrot(self.q, [p[0] * self.s[0], p[1] * self.s[1], p[2] * self.s[2]]),
        )
    }
    pub(crate) fn rot(self) -> [f32; 4] {
        self.q
    }
    /// A placement from its parts (the gait's tests place a body without a world).
    #[cfg(test)]
    pub(crate) fn new(t: [f32; 3], q: [f32; 4]) -> Self {
        Self {
            t,
            q: qnorm(q),
            s: [1.0; 3],
        }
    }
    /// How large the model is drawn.
    pub(crate) fn size(self) -> f32 {
        self.s[1].abs().max(1e-6)
    }
    pub(crate) fn pos(self) -> [f32; 3] {
        self.t
    }
    pub(crate) fn dir_to_world(self, d: [f32; 3]) -> [f32; 3] {
        qrot(self.q, [d[0] * self.s[0], d[1] * self.s[1], d[2] * self.s[2]])
    }
    pub(crate) fn up(self) -> [f32; 3] {
        qrot(self.q, [0.0, 1.0, 0.0])
    }
}

fn div(a: f32, b: f32) -> f32 {
    if b.abs() > 1e-12 { a / b } else { 0.0 }
}

/// World position of an entity (its `Position`, else its `Transform` translation).
fn entity_pos(world: &World, e: Entity) -> Option<[f32; 3]> {
    if let Some(p) = world.get::<Position>(e) {
        return Some([p.x, p.y, p.z]);
    }
    world.get::<Transform>(e).map(|t| v3(t.translation))
}

/// Scene id to entity, built once per animation step when a chain names a target entity.
#[derive(Default)]
pub struct Targets(Option<BTreeMap<u64, Entity>>);

impl Targets {
    pub(crate) fn get(&mut self, world: &World, id: u64) -> Option<Entity> {
        let map = self.0.get_or_insert_with(|| {
            let mut m = BTreeMap::new();
            // `World::iter_entities` needs no query state, so this works on `&World`.
            for e in world.iter_entities() {
                if let Some(s) = e.get::<SceneId>() {
                    m.insert(s.0, e.id());
                }
            }
            m
        });
        map.get(&id).copied()
    }
}

/// A unit vector perpendicular to unit `u`.
fn perpendicular(u: [f32; 3]) -> [f32; 3] {
    let other = if u[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    norm(cross(u, other)).unwrap_or([0.0, 0.0, 1.0])
}

/// Normalized linear interpolation between unit quaternions (short way round).
pub(crate) fn nlerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let s = if d < 0.0 { -1.0 } else { 1.0 };
    qnorm([
        a[0] + (b[0] * s - a[0]) * t,
        a[1] + (b[1] * s - a[1]) * t,
        a[2] + (b[2] * s - a[2]) * t,
        a[3] + (b[3] * s - a[3]) * t,
    ])
}

/// `d` turned toward `f0` until it is within `max_deg` degrees of it (both unit vectors).
pub fn limit_cone(f0: [f32; 3], d: [f32; 3], max_deg: f32) -> [f32; 3] {
    if max_deg >= 180.0 {
        return d;
    }
    let rad = max_deg.max(0.0) * (core::f32::consts::PI / 180.0);
    let (c, s) = (libm::cosf(rad), libm::sinf(rad));
    let cd = dot(f0, d);
    if cd >= c {
        return d;
    }
    let w = norm(sub(d, scale(f0, cd))).unwrap_or_else(|| perpendicular(f0));
    add(scale(f0, c), scale(w, s))
}

/// What the ground probe of one `Foot` chain found: the foot's target and the ground's
/// normal (model space), and how far the ground lies above the clip's ground there (world
/// metres, negative when lower).
struct Ground {
    target: [f32; 3],
    normal: [f32; 3],
    rise: f32,
}

/// Bends `local` (the blended pose of entity `e`) by its `AnimIk` chains and returns the
/// model-space matrix of every node. `local` is left holding the bent local pose.
pub fn solve(
    world: &World,
    e: Entity,
    rig: &Rig,
    ik: &AnimIk,
    local: &mut LocalPose,
    targets: &mut Targets,
) -> Vec<[f32; 16]> {
    let mut g = Globals::new(rig, local);
    let root = Root::of(world, e);
    let bones: Vec<Option<Vec<usize>>> = ik
        .chains
        .iter()
        .map(|c| {
            if chain_problem(rig, c).is_some() {
                return None;
            }
            c.bones.iter().map(|b| rig.node(b)).collect()
        })
        .collect();

    // Ground under each foot first, so the hips can sink before any leg reaches.
    let caster = world.get_resource::<RayCaster>().copied();
    let exclude = world
        .get::<ChildOf>(e)
        .map(|c| c.parent.0)
        .or_else(|| world.get::<SceneId>(e).map(|s| s.0));
    let mut ground: Vec<Option<Ground>> = Vec::with_capacity(ik.chains.len());
    let mut sink = 0.0f32;
    for (chain, idx) in ik.chains.iter().zip(&bones) {
        let found = match (chain.kind, idx, caster) {
            (IkKind::Foot, Some(idx), Some(caster)) if chain.weight > 0.0 => {
                probe(world, &root, &g, idx[2], chain.probe, caster, exclude)
            }
            _ => None,
        };
        if let Some(gr) = &found {
            sink = sink.min(gr.rise * chain.weight);
        }
        ground.push(found);
    }
    if sink < 0.0
        && let Some(h) = rig.node(&ik.hips).filter(|&h| h < g.m.len())
    {
        let d = root.dir_to_model(scale(root.up(), sink));
        g.shift(local, h, d);
    }

    for ((chain, idx), gr) in ik.chains.iter().zip(&bones).zip(&ground) {
        let Some(idx) = idx else { continue };
        if chain.weight <= 0.0 {
            continue;
        }
        let before: Vec<[f32; 4]> = idx.iter().map(|&i| local.rotation[i]).collect();
        let target = match chain.kind {
            IkKind::Foot => gr.as_ref().map(|g| g.target),
            _ => {
                let base = match chain.target {
                    Some(id) => targets.get(world, id.0).and_then(|t| entity_pos(world, t)),
                    None => Some([0.0; 3]),
                };
                base.map(|b| root.to_model(add(b, v3(chain.point))))
            }
        };
        let Some(target) = target else { continue };
        let pole = chain.pole.map(|p| root.to_model(v3(p)));
        match chain.kind {
            IkKind::Reach => reach(&mut g, local, idx, target, pole, 1.0),
            IkKind::Foot => {
                reach(&mut g, local, idx, target, pole, 1.0);
                if let Some(gr) = gr {
                    let up = norm(root.dir_to_model(root.up())).unwrap_or([0.0, 1.0, 0.0]);
                    g.turn(local, idx[2], arc(up, gr.normal));
                }
            }
            IkKind::Look => look(&mut g, local, idx, target, v3(chain.axis), chain.max_angle),
            IkKind::Chain => fabrik(&mut g, local, idx, target, chain.iterations),
        }
        if chain.weight < 1.0 {
            for (k, &i) in idx.iter().enumerate() {
                local.rotation[i] = nlerp(before[k], local.rotation[i], chain.weight);
                g.dirty[i] = true;
            }
            g.recompute(local);
        }
    }
    g.m
}

/// Casts the ray hook down through the clip's foot position and returns where the foot
/// should go, or `None` when no ground is within `probe` metres.
fn probe(
    world: &World,
    root: &Root,
    g: &Globals,
    foot: usize,
    probe: f32,
    caster: RayCaster,
    exclude: Option<u64>,
) -> Option<Ground> {
    let up = norm(root.up())?;
    let foot_w = root.to_world(g.pos(foot));
    // The foot's height above the plane the entity stands on, as the clip has it.
    let height = dot(sub(foot_w, root.t), up);
    let on_plane = sub(foot_w, scale(up, height));
    let origin = add(on_plane, scale(up, probe));
    let filter = RayFilter {
        exclude,
        skip_sensors: true,
    };
    let hit = (caster.0)(world, origin, scale(up, -1.0), probe * 2.0, filter)?;
    let rise = dot(sub(hit.point, on_plane), up);
    let normal = norm(root.dir_to_model(hit.normal))?;
    Some(Ground {
        target: root.to_model(add(hit.point, scale(up, height))),
        normal,
        rise,
    })
}

/// Two-bone reach: `idx` = upper, lower, end. What reaches `target` is the point `tip` of the
/// way down the lower bone: 1, or less where a leg ends in a peg.
pub(crate) fn reach(
    g: &mut Globals,
    local: &mut LocalPose,
    idx: &[usize],
    target: [f32; 3],
    pole: Option<[f32; 3]>,
    tip: f32,
) {
    let (a, b, c) = (idx[0], idx[1], idx[2]);
    let (pa, pb) = (g.pos(a), g.pos(b));
    let pc = add(pb, scale(sub(g.pos(c), pb), tip));
    let (l1, l2) = (len(sub(pb, pa)), len(sub(pc, pb)));
    let to = sub(target, pa);
    let d = len(to);
    let Some(u) = norm(to) else { return };
    // The bend plane: toward the pole, else the side the clip bends to.
    let hint = sub(pole.unwrap_or(pb), pa);
    let side = norm(sub(hint, scale(u, dot(hint, u))))
        .or_else(|| {
            let mid = sub(pb, add(pa, scale(sub(pc, pa), 0.5)));
            norm(sub(mid, scale(u, dot(mid, u))))
        })
        .unwrap_or_else(|| perpendicular(u));
    let reach = l1 + l2;
    let (elbow, end) = if d >= reach {
        (add(pa, scale(u, l1)), add(pa, scale(u, reach)))
    } else {
        // Too close for the shorter bone to fold back: the nearest the end can come.
        let d = d.max((l1 - l2).abs() + 1e-5);
        let x = (l1 * l1 - l2 * l2 + d * d) / (2.0 * d);
        let h = (l1 * l1 - x * x).max(0.0).sqrt();
        (add(add(pa, scale(u, x)), scale(side, h)), add(pa, scale(u, d)))
    };
    if let (Some(from), Some(to)) = (norm(sub(pb, pa)), norm(sub(elbow, pa))) {
        g.turn(local, a, arc(from, to));
    }
    let (pb, pc) = (g.pos(b), g.pos(c));
    if let (Some(from), Some(to)) = (norm(sub(pc, pb)), norm(sub(end, pb))) {
        g.turn(local, b, arc(from, to));
    }
}

/// Look-at shared by `idx` (root first): the last bone's `axis` ends within `max_deg` of the
/// clip's direction, as near the target as that allows.
pub(crate) fn look(
    g: &mut Globals,
    local: &mut LocalPose,
    idx: &[usize],
    target: [f32; 3],
    axis: [f32; 3],
    max_deg: f32,
) {
    let Some(axis) = norm(axis) else { return };
    let last = idx[idx.len() - 1];
    let Some(f0) = norm(qrot(g.q[last], axis)) else {
        return;
    };
    let n = idx.len();
    for (k, &i) in idx.iter().enumerate() {
        let Some(f) = norm(qrot(g.q[last], axis)) else {
            return;
        };
        let Some(d) = norm(sub(target, g.pos(last))) else {
            return;
        };
        let want = limit_cone(f0, d, max_deg);
        let full = arc(f, want);
        // This bone takes an even share of what is left; the last takes all of it.
        let part = nlerp([0.0, 0.0, 0.0, 1.0], full, 1.0 / (n - k) as f32);
        g.turn(local, i, part);
    }
}

/// FABRIK on `idx` (root first, the last is the end), then bones turned onto the solution.
fn fabrik(g: &mut Globals, local: &mut LocalPose, idx: &[usize], target: [f32; 3], iterations: u32) {
    let mut p: Vec<[f32; 3]> = idx.iter().map(|&i| g.pos(i)).collect();
    let lens: Vec<f32> = p.windows(2).map(|w| len(sub(w[1], w[0]))).collect();
    let total: f32 = lens.iter().sum();
    let base = p[0];
    let last = p.len() - 1;
    if len(sub(target, base)) >= total {
        let Some(u) = norm(sub(target, base)) else { return };
        for k in 0..last {
            p[k + 1] = add(p[k], scale(u, lens[k]));
        }
    } else {
        for _ in 0..iterations.min(IkChain::MAX_ITERATIONS) {
            if len(sub(p[last], target)) < 1e-4 {
                break;
            }
            p[last] = target;
            for k in (0..last).rev() {
                let u = norm(sub(p[k], p[k + 1])).unwrap_or([0.0, 1.0, 0.0]);
                p[k] = add(p[k + 1], scale(u, lens[k]));
            }
            p[0] = base;
            for k in 0..last {
                let u = norm(sub(p[k + 1], p[k])).unwrap_or([0.0, 1.0, 0.0]);
                p[k + 1] = add(p[k], scale(u, lens[k]));
            }
        }
    }
    for k in 0..last {
        let (from, to) = (
            sub(g.pos(idx[k + 1]), g.pos(idx[k])),
            sub(p[k + 1], g.pos(idx[k])),
        );
        if let (Some(from), Some(to)) = (norm(from), norm(to)) {
            g.turn(local, idx[k], arc(from, to));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_assets::rig::load_rig;
    use engine_core::module::RayHit;

    fn puppet() -> Rig {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        load_rig("assets/puppet.glb", &dir).unwrap()
    }

    fn chain(kind: IkKind, bones: &[&str], point: [f32; 3]) -> IkChain {
        IkChain {
            name: "c".into(),
            kind,
            bones: bones.iter().map(|b| b.to_string()).collect(),
            target: None,
            point: Vec3::new(point[0], point[1], point[2]),
            pole: None,
            axis: Vec3::new(0.0, 0.0, 1.0),
            max_angle: 180.0,
            weight: 1.0,
            iterations: 10,
            probe: 0.5,
        }
    }

    /// Solves `chains` on the puppet's rest pose for an entity standing at the origin.
    fn run(world: &mut World, rig: &Rig, chains: Vec<IkChain>, hips: &str) -> (Vec<[f32; 16]>, LocalPose) {
        let e = world.spawn((Transform::default(), SceneId(1))).id();
        let ik = AnimIk {
            chains,
            hips: hips.into(),
        };
        let mut local = LocalPose::rest(rig);
        let m = solve(world, e, rig, &ik, &mut local, &mut Targets::default());
        world.despawn(e);
        (m, local)
    }

    fn pos(m: &[[f32; 16]], rig: &Rig, name: &str) -> [f32; 3] {
        let i = rig.node(name).unwrap();
        [m[i][12], m[i][13], m[i][14]]
    }

    const LEG: [&str; 3] = ["upper_leg.L", "lower_leg.L", "foot.L"];

    #[test]
    fn a_reachable_target_is_reached_and_bones_keep_their_lengths() {
        let rig = puppet();
        let mut w = World::new();
        let target = [0.3, 0.35, 0.3];
        let (m, _) = run(&mut w, &rig, vec![chain(IkKind::Reach, &LEG, target)], "");
        let foot = pos(&m, &rig, "foot.L");
        assert!(len(sub(foot, target)) < 0.001, "{foot:?}");
        let (a, b) = (pos(&m, &rig, "upper_leg.L"), pos(&m, &rig, "lower_leg.L"));
        assert!((len(sub(b, a)) - 0.46).abs() < 1e-4);
        assert!((len(sub(foot, b)) - 0.44).abs() < 1e-4);
        // The rest leg is straight, so the bend side comes from the fallback; the knee does
        // bend (it is off the hip-to-foot line).
        let u = norm(sub(foot, a)).unwrap();
        let off = sub(sub(b, a), scale(u, dot(sub(b, a), u)));
        assert!(len(off) > 0.1, "{off:?}");
    }

    #[test]
    fn a_target_out_of_reach_gets_a_straight_limb_pointing_at_it() {
        let rig = puppet();
        let mut w = World::new();
        let target = [2.0, 0.5, 1.0];
        let (m, _) = run(&mut w, &rig, vec![chain(IkKind::Reach, &LEG, target)], "");
        let (a, b, c) = (
            pos(&m, &rig, "upper_leg.L"),
            pos(&m, &rig, "lower_leg.L"),
            pos(&m, &rig, "foot.L"),
        );
        let want = norm(sub(target, a)).unwrap();
        assert!(dot(norm(sub(b, a)).unwrap(), want) > 0.999_99);
        assert!(dot(norm(sub(c, b)).unwrap(), want) > 0.999_99);
        assert!((len(sub(c, a)) - 0.90).abs() < 1e-4);
    }

    #[test]
    fn the_pole_picks_the_side_the_knee_bends_to() {
        let rig = puppet();
        let mut w = World::new();
        for side in [1.0f32, -1.0] {
            let mut c = chain(IkKind::Reach, &LEG, [0.1, 0.4, 0.0]);
            c.pole = Some(Vec3::new(0.1, 0.7, side));
            let (m, _) = run(&mut w, &rig, vec![c], "");
            let knee = pos(&m, &rig, "lower_leg.L");
            assert!(knee[2] * side > 0.2, "pole {side}: knee {knee:?}");
            assert!(len(sub(pos(&m, &rig, "foot.L"), [0.1, 0.4, 0.0])) < 0.001);
        }
    }

    /// Angle in degrees between two unit vectors (test only; the solver avoids `acos`).
    fn degrees(a: [f32; 3], b: [f32; 3]) -> f32 {
        dot(a, b).clamp(-1.0, 1.0).acos().to_degrees()
    }

    fn head_forward(m: &[[f32; 16]], rig: &Rig) -> [f32; 3] {
        let i = rig.node("head").unwrap();
        norm([m[i][8], m[i][9], m[i][10]]).unwrap()
    }

    #[test]
    fn look_at_respects_its_angle_limit() {
        let rig = puppet();
        let mut w = World::new();
        let head = pos(&LocalPose::rest(&rig).model_space(&rig), &rig, "head");
        // Inside the 45 degree cone: the face points straight at the target.
        let near = add(head, [0.5, 0.2, 1.0]);
        let mut c = chain(IkKind::Look, &["neck", "head"], near);
        c.max_angle = 45.0;
        let (m, _) = run(&mut w, &rig, vec![c.clone()], "");
        let f = head_forward(&m, &rig);
        assert!(degrees(f, norm(sub(near, pos(&m, &rig, "head"))).unwrap()) < 0.05);
        // Behind: the face stops on the cone, 45 degrees from the rest forward (+Z).
        for behind in [[0.0, 0.0, -1.0], [1.0, 0.3, -0.2], [-0.3, -1.0, 0.1]] {
            c.point = Vec3::new(head[0] + behind[0], head[1] + behind[1], head[2] + behind[2]);
            let (m, _) = run(&mut w, &rig, vec![c.clone()], "");
            let a = degrees(head_forward(&m, &rig), [0.0, 0.0, 1.0]);
            assert!((a - 45.0).abs() < 0.05, "{behind:?}: {a}");
        }
        // Both bones took part: the neck turned too.
        let (_, local) = run(&mut w, &rig, vec![c], "");
        assert!(local.rotation[rig.node("neck").unwrap()][3] < 0.9999);
    }

    #[test]
    fn a_long_chain_reaches_with_fabrik() {
        let rig = puppet();
        let mut w = World::new();
        let bones = ["hips", "spine", "chest", "neck", "head"];
        let target = [0.25, 1.5, 0.2];
        let (m, _) = run(&mut w, &rig, vec![chain(IkKind::Chain, &bones, target)], "");
        assert!(len(sub(pos(&m, &rig, "head"), target)) < 0.01);
        assert_eq!(pos(&m, &rig, "hips"), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn weight_moves_part_of_the_way_and_zero_leaves_the_clip() {
        let rig = puppet();
        let mut w = World::new();
        let rest = LocalPose::rest(&rig).model_space(&rig);
        let target = [0.3, 0.35, 0.3];
        let mut c = chain(IkKind::Reach, &LEG, target);
        c.weight = 0.0;
        let (m, _) = run(&mut w, &rig, vec![c.clone()], "");
        assert_eq!(m, rest);
        c.weight = 0.5;
        let (m, _) = run(&mut w, &rig, vec![c], "");
        let (foot, start) = (pos(&m, &rig, "foot.L"), pos(&rest, &rig, "foot.L"));
        let (moved, all) = (len(sub(foot, start)), len(sub(target, start)));
        assert!(moved > 0.2 * all && moved < 0.8 * all, "{moved} of {all}");
    }

    /// A flat floor 0.2 above the origin left of x = 0, and 0.1 below it to the right.
    fn floor(_: &World, o: [f32; 3], d: [f32; 3], max: f32, _: RayFilter) -> Option<RayHit> {
        let h = if o[0] < 0.0 { 0.2 } else { -0.1 };
        let t = (o[1] - h) / -d[1];
        (t >= 0.0 && t <= max).then_some(RayHit {
            entity: 9,
            distance: t,
            point: [o[0], h, o[2]],
            normal: [0.0, 1.0, 0.0],
            tile: None,
        })
    }

    #[test]
    fn feet_stand_on_the_ground_and_the_hips_sink_for_the_lower_one() {
        let rig = puppet();
        let mut w = World::new();
        w.insert_resource(RayCaster(floor));
        let rest = LocalPose::rest(&rig).model_space(&rig);
        let feet = vec![
            chain(IkKind::Foot, &LEG, [0.0; 3]),
            chain(IkKind::Foot, &["upper_leg.R", "lower_leg.R", "foot.R"], [0.0; 3]),
        ];
        let (m, _) = run(&mut w, &rig, feet, "hips");
        // foot.L stands at x 0.1 (lower floor), foot.R at x -0.1 (raised floor). Each keeps
        // the rest pose's height above its own floor.
        let rest_h = pos(&rest, &rig, "foot.L")[1];
        assert!((pos(&m, &rig, "foot.L")[1] - (rest_h - 0.1)).abs() < 0.001);
        assert!((pos(&m, &rig, "foot.R")[1] - (rest_h + 0.2)).abs() < 0.001);
        assert!((pos(&m, &rig, "hips")[1] - 0.9).abs() < 1e-5);
    }

    #[test]
    fn wrong_chains_are_named() {
        let rig = puppet();
        let mut c = chain(IkKind::Reach, &["upper_leg.L", "foot.L"], [0.0; 3]);
        assert!(chain_problem(&rig, &c).unwrap().0.contains("needs 3 bones"));
        c.bones = vec!["upper_leg.L".into(), "lower_leg.R".into(), "foot.R".into()];
        assert!(chain_problem(&rig, &c).unwrap().0.contains("is not a parent"));
        c.bones = vec!["upper_leg.L".into(), "knee".into(), "foot.L".into()];
        assert!(chain_problem(&rig, &c).unwrap().0.contains("no bone `knee`"));
        c.bones = LEG.iter().map(|b| b.to_string()).collect();
        c.weight = 2.0;
        assert_eq!(chain_problem(&rig, &c).unwrap().1, "weight");
        c.weight = 1.0;
        assert!(chain_problem(&rig, &c).is_none());
    }
}

//! Body bakes (package ANI-13, decisions 0831 and 0832): what a crowd bake needs to shape each
//! copy on its own, and the CPU reference of that shaping.
//!
//! A body bake is an optional section at the end of a crowd bake file: the skeleton's nodes in
//! parent-first order with each bone's own axis, which node every pose image slot follows and
//! its inverse bind matrix, a local pose image (rotation, translation and scale per node per
//! frame, beside the model-space one), and up to [`MAX_CHANNELS`] shape channels. A body record
//! (one per body, the game's) holds one byte per channel; the bake says what a byte means.
//!
//! Kinds (decision 0831):
//! - `length` scales a listed bone along its own axis: its vertices and its children's offsets
//!   (not their scale);
//! - `girth` scales across the axis, both cross axes or one named axis, and moves the children's
//!   offsets with it (not their scale);
//! - `size` scales the bone and everything below it;
//! - `swell` pushes the bone's vertices out along their normals by its value times `depth`;
//! - `turn` turns the bone about a stated local axis by its value in degrees, on top of every
//!   clip sample.
//!
//! A byte maps to its range in two pieces around the neutral value (1 for scales, 0 for swell
//! and turn), so the neutral value is exact: geometrically for scales (every step the same share
//! of the value), linearly for swell and turn (whose ranges may hold 0 and negative values).
//!
//! A full character's legs step on these values inside the hashed tick (decision 0839), so the
//! math here is `+ - * /`, `sqrt` and `libm` only.
//!
//! Ownership: [`BodyBake`] owns its tables; [`pose`] borrows it and a record and returns the
//! palette (one matrix and one swell per slot) as a new `Vec` the caller owns.

use crate::rig::{IDENTITY, mul, trs};

/// Most nodes a body skeleton may have: the renderer keeps one matrix per node per copy in a
/// fixed array while it shapes.
pub const MAX_NODES: usize = 64;
/// Most shape channels of a bake (one byte each in a body record).
pub const MAX_CHANNELS: usize = 32;
/// Most channels that may list one node (the renderer's per-node table is this wide).
pub const MAX_NODE_CHANNELS: usize = 8;
/// Tag that starts the body section after the pose image.
pub const SECTION: &[u8; 4] = b"BODY";

/// What a shape channel does to the bones it lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Length = 0,
    Girth = 1,
    Size = 2,
    Swell = 3,
    Turn = 4,
}

impl ShapeKind {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "length" => Self::Length,
            "girth" => Self::Girth,
            "size" => Self::Size,
            "swell" => Self::Swell,
            "turn" => Self::Turn,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Length => "length",
            Self::Girth => "girth",
            Self::Size => "size",
            Self::Swell => "swell",
            Self::Turn => "turn",
        }
    }

    fn from_u32(v: u32) -> Option<Self> {
        [Self::Length, Self::Girth, Self::Size, Self::Swell, Self::Turn]
            .get(v as usize)
            .copied()
    }

    /// Scales map geometrically and must stay above zero; swell and turn map linearly.
    pub fn geometric(self) -> bool {
        matches!(self, Self::Length | Self::Girth | Self::Size)
    }

    /// The value that changes nothing.
    pub fn neutral(self) -> f32 {
        if self.geometric() { 1.0 } else { 0.0 }
    }
}

/// One shape channel of a bake.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeChannel {
    pub name: String,
    pub kind: ShapeKind,
    pub min: f32,
    pub max: f32,
    /// A `girth` limited to one cross axis, or a `turn`'s axis: a unit vector in the bone's own
    /// space. Zero for a `girth` on both cross axes (and unused by the other kinds).
    pub axis: [f32; 3],
    /// A `swell`'s depth in model units per unit of value.
    pub depth: f32,
    /// Body nodes it acts on.
    pub nodes: Vec<u32>,
}

impl ShapeChannel {
    /// The byte the neutral value sits at (0 or 255 when the range does not hold it).
    pub fn neutral_byte(&self) -> u8 {
        let n = self.kind.neutral();
        if n <= self.min {
            return 0;
        }
        if n >= self.max {
            return 255;
        }
        let share = if self.kind.geometric() {
            libm::logf(n / self.min) / libm::logf(self.max / self.min)
        } else {
            (n - self.min) / (self.max - self.min)
        };
        (share * 255.0).round().clamp(1.0, 254.0) as u8
    }

    /// The value of byte `b`: `min` at 0, the neutral value at [`Self::neutral_byte`], `max` at
    /// 255, geometric or linear between.
    pub fn value(&self, b: u8) -> f32 {
        let nb = self.neutral_byte();
        let n = self.kind.neutral().clamp(self.min, self.max);
        let (lo, hi, k) = if b <= nb {
            (
                self.min,
                n,
                if nb == 0 {
                    0.0
                } else {
                    f32::from(b) / f32::from(nb)
                },
            )
        } else {
            (n, self.max, f32::from(b - nb) / f32::from(255 - nb))
        };
        if self.kind.geometric() {
            lo * libm::powf(hi / lo, k)
        } else {
            lo + (hi - lo) * k
        }
    }

    /// The byte nearest `v` (clamped to the range).
    pub fn byte(&self, v: f32) -> u8 {
        let v = v.clamp(self.min, self.max);
        let nb = self.neutral_byte();
        let n = self.kind.neutral().clamp(self.min, self.max);
        let share = |lo: f32, hi: f32| {
            if hi == lo {
                0.0
            } else if self.kind.geometric() {
                libm::logf(v / lo) / libm::logf(hi / lo)
            } else {
                (v - lo) / (hi - lo)
            }
        };
        let b = if v <= n {
            share(self.min, n) * f32::from(nb)
        } else {
            f32::from(nb) + share(n, self.max) * f32::from(255 - nb)
        };
        b.round().clamp(0.0, 255.0) as u8
    }
}

/// One body node: its parent among the body nodes (earlier in the list) and its own axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyNode {
    pub parent: Option<u32>,
    /// The bone's own axis in its local space: towards its children at rest, +Y for an end.
    pub axis: [f32; 3],
}

/// The body section of a crowd bake.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BodyBake {
    pub nodes: Vec<BodyNode>,
    /// Per pose image slot, the body node it follows and its inverse bind matrix (identity for
    /// a rigid node), column-major.
    pub slot_node: Vec<u32>,
    pub slot_bind: Vec<[f32; 16]>,
    /// `frames * nodes` rows: rotation x, y, z, w, translation x, y, z, scale x, y, z, 0, 0.
    pub local: Vec<[f32; 12]>,
    pub channels: Vec<ShapeChannel>,
    /// Legs that step by themselves (decision 0838), when baked with them.
    pub gait: Option<crate::body_walk::BodyGait>,
}

/// One body: a byte per channel and a stance (decision 0832). A channel whose bit in `set` is
/// clear takes its neutral value, so a new body is the bake's own shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BodyRecord {
    pub set: u32,
    pub channels: [u8; MAX_CHANNELS],
    /// 0 all legs carry, 65,535 only the back pair (read by the stepping packages).
    pub stance: u16,
    /// Per leg: 0 whole, 1 to 99 a peg of that many percent, 255 gone (decision 0846).
    pub legs: [u8; 8],
}

impl BodyRecord {
    /// Channel `i`'s value under bake channel `c`.
    pub fn value(&self, i: usize, c: &ShapeChannel) -> f32 {
        if i < MAX_CHANNELS && self.set & (1 << i) != 0 {
            c.value(self.channels[i])
        } else {
            c.kind.neutral()
        }
    }
}

impl BodyBake {
    /// Checks the tables against each other and their limits.
    pub fn check(&self, slots: u32, frames: u32) -> Result<(), String> {
        let n = self.nodes.len();
        if n == 0 || n > MAX_NODES {
            return Err(format!("a body has 1 to {MAX_NODES} nodes, not {n}"));
        }
        for (i, node) in self.nodes.iter().enumerate() {
            if node.parent.is_some_and(|p| p as usize >= i) {
                return Err(format!("body node {i}'s parent does not come before it"));
            }
        }
        if self.slot_node.len() != slots as usize || self.slot_bind.len() != slots as usize {
            return Err(format!(
                "the body names {} slots, the bake has {slots}",
                self.slot_node.len()
            ));
        }
        if self.slot_node.iter().any(|&s| s as usize >= n) {
            return Err("a slot follows a node the body does not have".into());
        }
        if self.local.len() != n * frames as usize {
            return Err(format!(
                "the local pose image has {} rows, {} expected",
                self.local.len(),
                n * frames as usize
            ));
        }
        if self.channels.len() > MAX_CHANNELS {
            return Err(format!(
                "{} shape channels, at most {MAX_CHANNELS}",
                self.channels.len()
            ));
        }
        let mut per_node = vec![0usize; n];
        for c in &self.channels {
            let range_ok = c.min.is_finite() && c.max.is_finite() && c.min < c.max;
            if !range_ok || (c.kind.geometric() && c.min <= 0.0) {
                return Err(format!(
                    "channel `{}`: the range {} to {} must rise{}",
                    c.name,
                    c.min,
                    c.max,
                    if c.kind.geometric() {
                        " and stay above 0"
                    } else {
                        ""
                    }
                ));
            }
            for &node in &c.nodes {
                let Some(k) = per_node.get_mut(node as usize) else {
                    return Err(format!(
                        "channel `{}` lists node {node}, which the body does not have",
                        c.name
                    ));
                };
                *k += 1;
                if *k > MAX_NODE_CHANNELS {
                    return Err(format!(
                        "node {node} is listed by more than {MAX_NODE_CHANNELS} channels"
                    ));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn write(&self, out: &mut Vec<u8>) {
        let u = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        let f = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(SECTION);
        u(out, self.nodes.len() as u32);
        u(out, self.slot_node.len() as u32);
        u(out, self.channels.len() as u32);
        for n in &self.nodes {
            u(out, n.parent.unwrap_or(u32::MAX));
            n.axis.iter().for_each(|&v| f(out, v));
        }
        for (s, b) in self.slot_node.iter().zip(&self.slot_bind) {
            u(out, *s);
            b.iter().for_each(|&v| f(out, v));
        }
        for c in &self.channels {
            u(out, c.name.len() as u32);
            out.extend_from_slice(c.name.as_bytes());
            u(out, c.kind as u32);
            f(out, c.min);
            f(out, c.max);
            c.axis.iter().for_each(|&v| f(out, v));
            f(out, c.depth);
            u(out, c.nodes.len() as u32);
            c.nodes.iter().for_each(|&v| u(out, v));
        }
        for row in &self.local {
            row.iter().for_each(|&v| f(out, v));
        }
        if let Some(g) = &self.gait {
            g.write(out);
        }
    }

    /// Reads the section (after its tag) for a bake of `slots` slots and `frames` frames. Every
    /// count is bounded by the bytes left before anything is allocated for it.
    pub(crate) fn read(r: &mut crate::crowd::Reader, slots: u32, frames: u32) -> Result<Self, String> {
        let nodes = r.u32()? as usize;
        let slot_count = r.u32()? as usize;
        let channel_count = r.u32()? as usize;
        if nodes > MAX_NODES || channel_count > MAX_CHANNELS || slot_count != slots as usize {
            return Err("the body section's counts are out of range".into());
        }
        if r.left() < nodes * 16 + slot_count * 68 + nodes * frames as usize * 48 {
            return Err("the body section is shorter than its counts".into());
        }
        let mut out = BodyBake::default();
        for _ in 0..nodes {
            let p = r.u32()?;
            let axis = [r.f32()?, r.f32()?, r.f32()?];
            out.nodes.push(BodyNode {
                parent: (p != u32::MAX).then_some(p),
                axis,
            });
        }
        for _ in 0..slot_count {
            out.slot_node.push(r.u32()?);
            let mut m = [0.0; 16];
            for v in &mut m {
                *v = r.f32()?;
            }
            out.slot_bind.push(m);
        }
        for _ in 0..channel_count {
            let name = r.text()?;
            let kind = ShapeKind::from_u32(r.u32()?)
                .ok_or_else(|| format!("channel `{name}` has an unknown kind"))?;
            let min = r.f32()?;
            let max = r.f32()?;
            let axis = [r.f32()?, r.f32()?, r.f32()?];
            let depth = r.f32()?;
            let n = r.u32()? as usize;
            if n > nodes {
                return Err(format!("channel `{name}` lists more nodes than the body has"));
            }
            let mut list = Vec::with_capacity(n);
            for _ in 0..n {
                list.push(r.u32()?);
            }
            out.channels.push(ShapeChannel {
                name,
                kind,
                min,
                max,
                axis,
                depth,
                nodes: list,
            });
        }
        let rows = nodes * frames as usize;
        out.local.reserve(rows);
        for _ in 0..rows {
            let mut row = [0.0; 12];
            for v in &mut row {
                *v = r.f32()?;
            }
            out.local.push(row);
        }
        out.check(slots, frames)?;
        if r.left() > 0 {
            out.gait = Some(crate::body_walk::BodyGait::read(r, &out)?);
        }
        Ok(out)
    }

    /// The record of a body whose channels have `values` (by name, others neutral) and a stance
    /// from 0 to 1. Names the bake lacks are left out.
    pub fn record<'a>(&self, values: impl Iterator<Item = (&'a str, f32)>, stance: f32) -> BodyRecord {
        let mut out = BodyRecord {
            stance: (stance.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16,
            ..BodyRecord::default()
        };
        for (name, v) in values {
            if let Some(i) = self.channels.iter().position(|c| c.name == name)
                && i < MAX_CHANNELS
            {
                out.set |= 1 << i;
                out.channels[i] = self.channels[i].byte(v);
            }
        }
        out
    }

    /// Per node, its shape under `record`: own length, own girth, the girth axis (zero: both
    /// cross axes), size, swell and the turn as a quaternion.
    pub fn node_shapes(&self, record: &BodyRecord) -> Vec<NodeShape> {
        let mut out = vec![NodeShape::default(); self.nodes.len()];
        for (i, c) in self.channels.iter().enumerate() {
            let v = record.value(i, c);
            for &n in &c.nodes {
                let Some(s) = out.get_mut(n as usize) else {
                    continue;
                };
                match c.kind {
                    ShapeKind::Length => s.length *= v,
                    ShapeKind::Girth => {
                        s.girth *= v;
                        if c.axis != [0.0; 3] {
                            s.girth_axis = c.axis;
                        }
                    }
                    ShapeKind::Size => s.size *= v,
                    ShapeKind::Swell => s.swell += v * c.depth,
                    ShapeKind::Turn => s.turn = qmul(s.turn, axis_angle(c.axis, v.to_radians())),
                }
            }
        }
        out
    }
}

/// One node's shape (see [`BodyBake::node_shapes`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeShape {
    pub length: f32,
    pub girth: f32,
    pub girth_axis: [f32; 3],
    pub size: f32,
    pub swell: f32,
    pub turn: [f32; 4],
}

impl Default for NodeShape {
    fn default() -> Self {
        Self {
            length: 1.0,
            girth: 1.0,
            girth_axis: [0.0; 3],
            size: 1.0,
            swell: 0.0,
            turn: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

pub(crate) fn axis_angle(axis: [f32; 3], angle: f32) -> [f32; 4] {
    let l = dot(axis, axis).sqrt();
    if l <= 0.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let (s, c) = (libm::sinf(0.5 * angle), libm::cosf(0.5 * angle));
    [axis[0] / l * s, axis[1] / l * s, axis[2] / l * s, c]
}

/// How far a node's offset from its parent moves under the parent's own length and girth.
pub fn shaped_offset(t: [f32; 3], parent: &BodyNode, shape: &NodeShape) -> [f32; 3] {
    let a = parent.axis;
    let along = dot(t, a);
    let par = [a[0] * along, a[1] * along, a[2] * along];
    let perp = [t[0] - par[0], t[1] - par[1], t[2] - par[2]];
    let g = shape.girth_axis;
    let (perp, gs) = if g == [0.0; 3] {
        (
            [
                perp[0] * shape.girth,
                perp[1] * shape.girth,
                perp[2] * shape.girth,
            ],
            [0.0; 3],
        )
    } else {
        let k = dot(perp, g) * (shape.girth - 1.0);
        (perp, [g[0] * k, g[1] * k, g[2] * k])
    };
    std::array::from_fn(|i| par[i] * shape.length + perp[i] + gs[i])
}

/// A node's own scale (not passed to children), column-major: `length` along its axis, `girth`
/// across it (both cross axes, or the one named).
pub fn own_scale(node: &BodyNode, shape: &NodeShape) -> [f32; 16] {
    let a = node.axis;
    let g = shape.girth_axis;
    let mut m = IDENTITY;
    for c in 0..3 {
        for r in 0..3 {
            let id = if r == c { 1.0 } else { 0.0 };
            let aa = a[r] * a[c];
            let across = if g == [0.0; 3] {
                (shape.girth - 1.0) * (id - aa)
            } else {
                (shape.girth - 1.0) * g[r] * g[c]
            };
            m[c * 4 + r] = id + (shape.length - 1.0) * aa + across;
        }
    }
    m
}

pub(crate) fn nlerp(a: [f32; 4], b: [f32; 4], k: f32) -> [f32; 4] {
    let s = if a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] < 0.0 {
        -1.0
    } else {
        1.0
    };
    let q: [f32; 4] = std::array::from_fn(|i| a[i] + (s * b[i] - a[i]) * k);
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l > 0.0 {
        q.map(|v| v / l)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// A node's local pose: frames `a0`/`a1` blended by `ka`, then with `b0`/`b1` (by `kb`) by
/// weight `wb`, as the renderer's shaping pass blends it.
pub fn local_at(
    body: &BodyBake,
    node: usize,
    frames: [u32; 4],
    k: [f32; 3],
) -> ([f32; 4], [f32; 3], [f32; 3]) {
    let n = body.nodes.len();
    let row = |f: u32| {
        body.local
            .get(f as usize * n + node)
            .copied()
            .unwrap_or([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0])
    };
    let mix = |x: [f32; 12], y: [f32; 12], t: f32| -> [f32; 12] {
        let q = nlerp([x[0], x[1], x[2], x[3]], [y[0], y[1], y[2], y[3]], t);
        let mut o: [f32; 12] = std::array::from_fn(|i| x[i] + (y[i] - x[i]) * t);
        o[..4].copy_from_slice(&q);
        o
    };
    let a = mix(row(frames[0]), row(frames[1]), k[0]);
    let r = if k[2] > 0.0 {
        mix(a, mix(row(frames[2]), row(frames[3]), k[1]), k[2])
    } else {
        a
    };
    ([r[0], r[1], r[2], r[3]], [r[4], r[5], r[6]], [r[7], r[8], r[9]])
}

/// Every node's local pose with its body's shape in it (rotation, offset from its parent,
/// scale), parents first.
pub(crate) struct ShapedLocal {
    pub q: Vec<[f32; 4]>,
    pub t: Vec<[f32; 3]>,
    pub s: Vec<[f32; 3]>,
}

pub(crate) fn shaped_local(
    body: &BodyBake,
    frames: [u32; 4],
    k: [f32; 3],
    shapes: &[NodeShape],
) -> ShapedLocal {
    let n = body.nodes.len();
    let mut out = ShapedLocal {
        q: Vec::with_capacity(n),
        t: Vec::with_capacity(n),
        s: Vec::with_capacity(n),
    };
    for (i, node) in body.nodes.iter().enumerate() {
        let (q, t, s) = local_at(body, i, frames, k);
        let sh = &shapes[i];
        out.q.push(qmul(q, sh.turn));
        out.s.push(s.map(|v| v * sh.size));
        out.t.push(match node.parent {
            Some(p) => shaped_offset(t, &body.nodes[p as usize], &shapes[p as usize]),
            None => t,
        });
    }
    out
}

/// Every node's place in the model of a shaped local pose, column-major.
pub(crate) fn places(body: &BodyBake, local: &ShapedLocal) -> Vec<[f32; 16]> {
    let mut global: Vec<[f32; 16]> = Vec::with_capacity(body.nodes.len());
    for (i, node) in body.nodes.iter().enumerate() {
        let m = trs(local.t[i], local.q[i], local.s[i]);
        global.push(match node.parent {
            Some(p) => mul(&global[p as usize], &m),
            None => m,
        });
    }
    global
}

/// The palette of a shaped local pose: per slot its skin matrix and its swell.
pub(crate) fn palette(body: &BodyBake, local: &ShapedLocal, shapes: &[NodeShape]) -> Vec<([f32; 16], f32)> {
    let global = places(body, local);
    body.slot_node
        .iter()
        .zip(&body.slot_bind)
        .map(|(&n, bind)| {
            let n = n as usize;
            let own = own_scale(&body.nodes[n], &shapes[n]);
            (mul(&mul(&global[n], &own), bind), shapes[n].swell)
        })
        .collect()
}

/// The palette of one shaped copy: per slot its skin matrix (column-major) and its swell. The
/// renderer's shaping pass computes the same (decision 0831); tests compare the two.
pub fn pose(body: &BodyBake, frames: [u32; 4], k: [f32; 3], record: &BodyRecord) -> Vec<([f32; 16], f32)> {
    let shapes = body.node_shapes(record);
    palette(body, &shaped_local(body, frames, k, &shapes), &shapes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(kind: ShapeKind, min: f32, max: f32) -> ShapeChannel {
        ShapeChannel {
            name: "c".into(),
            kind,
            min,
            max,
            axis: [0.0, 0.0, 1.0],
            depth: 0.01,
            nodes: vec![0],
        }
    }

    #[test]
    fn the_neutral_value_is_exact_and_steps_are_even_shares() {
        let c = channel(ShapeKind::Length, 0.1, 3.0);
        assert_eq!(c.value(c.neutral_byte()), 1.0);
        assert!((c.value(0) - 0.1).abs() < 1e-6 && (c.value(255) - 3.0).abs() < 1e-5);
        // Every step on a side is the same share of the value.
        let r1 = c.value(10) / c.value(9);
        let r2 = c.value(40) / c.value(39);
        assert!((r1 - r2).abs() < 1e-4, "{r1} {r2}");
        for v in [0.1, 0.5, 1.0, 2.2, 3.0] {
            let b = c.byte(v);
            assert!(
                (c.value(b) / v - 1.0).abs() < 0.014,
                "{v} -> {b} -> {}",
                c.value(b)
            );
        }
        let t = channel(ShapeKind::Turn, -20.0, 40.0);
        assert_eq!(t.value(t.neutral_byte()), 0.0);
        assert!((t.value(255) - 40.0).abs() < 1e-4 && (t.value(0) + 20.0).abs() < 1e-4);
        assert_eq!(t.byte(0.0), t.neutral_byte());
        // A range that does not hold the neutral value maps plainly.
        let off = channel(ShapeKind::Size, 1.5, 2.0);
        assert_eq!(off.neutral_byte(), 0);
        assert!((off.value(0) - 1.5).abs() < 1e-6 && (off.value(255) - 2.0).abs() < 1e-5);
    }

    fn arm() -> BodyBake {
        // Root at the origin, an upper bone up +Y 1 unit, a lower bone a further unit.
        let rest = |y: f32| [0.0, 0.0, 0.0, 1.0, 0.0, y, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0];
        BodyBake {
            nodes: vec![
                BodyNode {
                    parent: None,
                    axis: [0.0, 1.0, 0.0],
                },
                BodyNode {
                    parent: Some(0),
                    axis: [0.0, 1.0, 0.0],
                },
                BodyNode {
                    parent: Some(1),
                    axis: [0.0, 1.0, 0.0],
                },
            ],
            slot_node: vec![0, 1, 2],
            slot_bind: vec![
                IDENTITY,
                trs([0.0, -1.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0; 3]),
                trs([0.0, -2.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0; 3]),
            ],
            local: vec![rest(0.0), rest(1.0), rest(1.0)],
            gait: None,
            channels: vec![
                ShapeChannel {
                    name: "upper".into(),
                    nodes: vec![1],
                    ..channel(ShapeKind::Length, 0.5, 2.0)
                },
                ShapeChannel {
                    name: "thick".into(),
                    axis: [0.0; 3],
                    nodes: vec![1],
                    ..channel(ShapeKind::Girth, 0.5, 2.0)
                },
                ShapeChannel {
                    name: "size".into(),
                    nodes: vec![1],
                    ..channel(ShapeKind::Size, 0.5, 2.0)
                },
                ShapeChannel {
                    name: "bend".into(),
                    nodes: vec![1],
                    ..channel(ShapeKind::Turn, -90.0, 90.0)
                },
            ],
        }
    }

    fn apply(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
    }

    fn with(values: &[(usize, f32)], b: &BodyBake) -> BodyRecord {
        let mut rec = BodyRecord::default();
        for &(i, v) in values {
            rec.set |= 1 << i;
            rec.channels[i] = b.channels[i].byte(v);
        }
        rec
    }

    #[test]
    fn a_new_body_is_the_bakes_own_shape() {
        let b = arm();
        b.check(3, 1).unwrap();
        let p = pose(&b, [0; 4], [0.0; 3], &BodyRecord::default());
        // Rest pose times inverse bind is the identity for every slot.
        for (m, swell) in &p {
            for (x, y) in m.iter().zip(IDENTITY.iter()) {
                assert!((x - y).abs() < 1e-6, "{m:?}");
            }
            assert_eq!(*swell, 0.0);
        }
    }

    #[test]
    fn length_stretches_its_own_bone_and_moves_its_children() {
        let b = arm();
        let rec = with(&[(0, 2.0)], &b);
        let p = pose(&b, [0; 4], [0.0; 3], &rec);
        // A vertex halfway up the upper bone (bind space y 1.5) lands at 1 + 0.5 * 2.
        let mid = apply(&p[1].0, [0.0, 1.5, 0.0]);
        assert!((mid[1] - 2.0).abs() < 1e-3, "{mid:?}");
        // The lower bone's start (bind y 2) moves to 3, and its own vertices keep their length.
        let low = apply(&p[2].0, [0.0, 2.5, 0.0]);
        assert!((low[1] - 3.5).abs() < 1e-3, "{low:?}");
    }

    #[test]
    fn girth_widens_its_bone_only_and_size_carries_down() {
        let b = arm();
        let p = pose(&b, [0; 4], [0.0; 3], &with(&[(1, 2.0)], &b));
        let side = apply(&p[1].0, [0.1, 1.5, 0.0]);
        assert!(
            (side[0] - 0.2).abs() < 1e-3 && (side[1] - 1.5).abs() < 1e-3,
            "{side:?}"
        );
        let low = apply(&p[2].0, [0.1, 2.5, 0.0]);
        assert!((low[0] - 0.1).abs() < 1e-3, "girth is not passed down: {low:?}");
        let p = pose(&b, [0; 4], [0.0; 3], &with(&[(2, 2.0)], &b));
        let low = apply(&p[2].0, [0.1, 2.5, 0.0]);
        assert!(
            (low[0] - 0.2).abs() < 1e-3 && (low[1] - 4.0).abs() < 1e-3,
            "size carries down: {low:?}"
        );
    }

    #[test]
    fn turn_holds_on_top_of_the_pose() {
        let b = arm();
        let p = pose(&b, [0; 4], [0.0; 3], &with(&[(3, 90.0)], &b));
        // The upper bone turned 90 degrees about +Z: its far end goes to -X.
        let end = apply(&p[1].0, [0.0, 2.0, 0.0]);
        assert!(
            (end[0] + 1.0).abs() < 1e-2 && (end[1] - 1.0).abs() < 1e-2,
            "{end:?}"
        );
    }
}

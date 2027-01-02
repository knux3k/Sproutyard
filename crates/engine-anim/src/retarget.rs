//! Retargeting (decision 0459): a clip made for one humanoid rig, turned into a clip for
//! another, role by role through their humanoid descriptions (decision 0458). Offline and
//! pure: the same rigs and clip give the same keys, bit for bit (`+ - * /` and `sqrt`).
//!
//! Per sampled frame, for every role both rigs fill:
//! - the source bone's model-space turn away from its rest, `D = G_s * conj(R_s)`, is moved
//!   into the target's axes by `B` (the turn from the source's up and forward to the
//!   target's), so a model facing another way or lying in other axes is handled;
//! - the target bone first takes the source's rest direction, `C` (the turn from the target
//!   bone's rest frame to the source bone's, both built from the bone's direction toward its
//!   next filled joint and the body's forward), so a target standing in an A pose plays a
//!   clip made on a T pose;
//! - the target's model-space rotation is `B D conj(B) * C * R_t`, written as a local
//!   rotation under whatever the target's parent is at that frame.
//!
//! The hips also move: the source's travel from its rest, turned by `B` and scaled by the
//! ratio of leg lengths (root motion and bounce shrink or grow with the body).
//!
//! Ownership, for a C reader: [`Map::new`] borrows both rigs and keeps only small arrays;
//! [`retarget`] returns an owned clip (one `Vec` per channel); nothing else is kept.

use crate::humanoid::{
    FOOT_L, FOOT_R, HIPS, Humanoid, LOWERLEG_L, LOWERLEG_R, NEXT, PARENT, ROLE_COUNT, UPPERLEG_L, UPPERLEG_R,
};
use crate::ik::Globals;
use crate::sample::{LocalPose, sample_clip};
use engine_assets::rig::{Channel, Clip, Interpolation, Property, Rig};
use engine_core::vmath::{add, basis, dot, len, qconj, qmul, qnorm, qrot, scale, sub};

pub mod codes {
    /// Clips cannot be retargeted or written: the target cannot be read, is not a
    /// self-contained .glb, a named clip is missing, or a setting is out of range.
    pub const RETARGET: &str = "anim.retarget";
}

/// Frames per second retargeted clips are sampled at by default.
pub const DEFAULT_FPS: f32 = 30.0;

/// One role both rigs fill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub role: usize,
    pub src: usize,
    pub dst: usize,
    /// The turn `C` taking the target bone's rest frame to the source bone's (target axes).
    pub fix: [f32; 4],
    /// Takes a move of the source bone in its parent's axes to the target parent's axes.
    pub shift: [f32; 4],
    /// Length factor of such a move: the size ratio, over the target parent's model scale,
    /// times the source parent's.
    pub stretch: f32,
}

/// What retargeting needs from two rigs, worked out once per pair.
#[derive(Debug, Clone)]
pub struct Map {
    /// Roles both rigs fill, parents first.
    pub roles: Vec<Row>,
    /// Put the target's feet where the source's go (scaled), with a two-bone reach on each
    /// leg, so they do not slide when the limbs' proportions differ. Default true.
    pub plant_feet: bool,
    /// Source axes to target axes.
    pub turn: [f32; 4],
    /// Target leg length over source leg length.
    pub scale: f32,
    src_hips: usize,
    dst_hips: usize,
    src_rest_hips: [f32; 3],
    dst_rest_hips: [f32; 3],
    /// Model-space rest rotation of each node, source and target.
    src_rest: Vec<[f32; 4]>,
    dst_rest: Vec<[f32; 4]>,
    feet: [(usize, usize); 2],
    /// Target upper leg, lower leg and foot of each side (none when a bone is missing).
    legs: [Option<[usize; 3]>; 2],
    src_rest_feet: [[f32; 3]; 2],
    dst_rest_feet: [[f32; 3]; 2],
    src_up: [f32; 3],
    src_leg: f32,
}

/// Per clip measurements.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    /// Keys per channel.
    pub keys: usize,
    /// Metres: the most a target foot moves on the ground while the source's same foot is
    /// planted, beyond what the source foot moved there times `Map::scale` (what a game
    /// moving the target `scale` times as fast as the source would see as sliding).
    pub slide: f32,
}

/// A frame in `axis` order: +Y along `dir`, -Z toward `side` (made perpendicular).
fn frame(dir: [f32; 3], forward: [f32; 3], up: [f32; 3]) -> [f32; 4] {
    // A bone pointing along the body's forward (a foot) uses the body's up instead.
    let side = if dot(dir, forward).abs() > 0.8 {
        up
    } else {
        forward
    };
    basis(dir, side).unwrap_or([0.0, 0.0, 0.0, 1.0])
}

impl Map {
    /// Pairs two described rigs. Roles only one rig fills are left out: on the target they
    /// keep their rest pose under their parent.
    pub fn new(src: &Rig, sh: &Humanoid, dst: &Rig, dh: &Humanoid) -> Self {
        let sg = Globals::new(src, &LocalPose::rest(src));
        let dg = Globals::new(dst, &LocalPose::rest(dst));
        let fs = basis(sh.up, sh.forward).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let ft = basis(dh.up, dh.forward).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let turn = qnorm(qmul(ft, qconj(fs)));
        let both = |r: usize| match (sh.bone(r), dh.bone(r)) {
            (Some(s), Some(d)) if s < src.nodes.len() && d < dst.nodes.len() => Some((s, d)),
            _ => None,
        };
        let mut roles: Vec<Row> = Vec::new();
        for (r, first) in NEXT.iter().enumerate().take(ROLE_COUNT) {
            let Some((s, d)) = both(r) else { continue };
            // Direction toward the next joint both rigs fill along the limb.
            let mut next = *first;
            let mut toward = None;
            while let Some(n) = next {
                if let Some(pair) = both(n) {
                    toward = Some(pair);
                    break;
                }
                next = NEXT[n];
            }
            let c = match toward {
                Some((sn, dn)) => {
                    let sd = qrot(turn, sub(sg.pos(sn), sg.pos(s)));
                    let dd = sub(dg.pos(dn), dg.pos(d));
                    match (engine_core::vmath::norm(sd), engine_core::vmath::norm(dd)) {
                        (Some(sd), Some(dd)) => {
                            let fwd = dh.forward;
                            qnorm(qmul(frame(sd, fwd, dh.up), qconj(frame(dd, fwd, dh.up))))
                        }
                        _ => inherited(&roles, r),
                    }
                }
                // The end of a chain (a hand, the head) turns with the bone above it.
                None => inherited(&roles, r),
            };
            // Moves of the bone in its parent's axes: source parent rest axes to model, to the
            // target's axes, then into the target parent's axes as it stands aligned to the
            // source's rest (its own fix applied).
            let size = if sh.leg > 1e-6 { dh.leg / sh.leg } else { 1.0 };
            let (shift, stretch) = match (src.nodes[s].parent, dst.nodes[d].parent) {
                (Some(ps), Some(pd)) => {
                    let aligned = qmul(inherited(&roles, r), dg.rot(pd));
                    let (ms, md) = (sg.matrix(ps), dg.matrix(pd));
                    let (ks, kd) = (len([ms[0], ms[1], ms[2]]), len([md[0], md[1], md[2]]));
                    let stretch = if kd > 1e-9 { size * ks / kd } else { size };
                    (qnorm(qmul(qmul(qconj(aligned), turn), sg.rot(ps))), stretch)
                }
                _ => ([0.0, 0.0, 0.0, 1.0], size),
            };
            roles.push(Row {
                role: r,
                src: s,
                dst: d,
                fix: c,
                shift,
                stretch,
            });
        }
        let src_hips = sh.bone(HIPS).unwrap_or(0);
        let dst_hips = dh.bone(HIPS).unwrap_or(0);
        let feet = [FOOT_L, FOOT_R].map(|f| both(f).unwrap_or((usize::MAX, usize::MAX)));
        let legs = [[UPPERLEG_L, LOWERLEG_L, FOOT_L], [UPPERLEG_R, LOWERLEG_R, FOOT_R]].map(|l| {
            match (dh.bone(l[0]), dh.bone(l[1]), dh.bone(l[2])) {
                (Some(a), Some(b), Some(c))
                    if a < dst.nodes.len() && b < dst.nodes.len() && c < dst.nodes.len() =>
                {
                    Some([a, b, c])
                }
                _ => None,
            }
        });
        let at = |g: &Globals, n: usize, len: usize| if n < len { g.pos(n) } else { [0.0; 3] };
        Self {
            plant_feet: true,
            legs,
            src_rest_feet: feet.map(|(s, _)| at(&sg, s, src.nodes.len())),
            dst_rest_feet: feet.map(|(_, d)| at(&dg, d, dst.nodes.len())),
            roles,
            turn,
            scale: if sh.leg > 1e-6 { dh.leg / sh.leg } else { 1.0 },
            src_hips,
            dst_hips,
            src_rest_hips: if src_hips < src.nodes.len() {
                sg.pos(src_hips)
            } else {
                [0.0; 3]
            },
            dst_rest_hips: if dst_hips < dst.nodes.len() {
                dg.pos(dst_hips)
            } else {
                [0.0; 3]
            },
            src_rest: (0..src.nodes.len()).map(|i| sg.rot(i)).collect(),
            dst_rest: (0..dst.nodes.len()).map(|i| dg.rot(i)).collect(),
            feet,
            src_up: sh.up,
            src_leg: sh.leg,
        }
    }
}

/// The correction of the nearest filled role above `r` (identity at the hips).
fn inherited(roles: &[Row], r: usize) -> [f32; 4] {
    let mut p = PARENT[r];
    while let Some(q) = p {
        if let Some(row) = roles.iter().find(|row| row.role == q) {
            return row.fix;
        }
        p = PARENT[q];
    }
    [0.0, 0.0, 0.0, 1.0]
}

/// Key times for a clip of `duration` seconds at `fps`: 0, 1/fps, ..., ending on the
/// duration.
fn key_times(duration: f32, fps: f32) -> Vec<f32> {
    if duration <= 0.0 || fps <= 0.0 {
        return vec![0.0];
    }
    let frames = (duration * fps - 1e-3).ceil().max(1.0) as usize;
    (0..=frames).map(|i| (i as f32 / fps).min(duration)).collect()
}

/// Horizontal part of `v` (perpendicular to unit `up`).
fn flat(v: [f32; 3], up: [f32; 3]) -> [f32; 3] {
    sub(v, scale(up, dot(v, up)))
}

/// Retargets `clip` of `src` onto `dst` through `map`, sampled at `fps`, named `name`.
pub fn retarget(src: &Rig, dst: &Rig, map: &Map, clip: &Clip, fps: f32, name: &str) -> (Clip, Stats) {
    let times = key_times(clip.duration, fps);
    let n = times.len();
    let mut rot: Vec<Vec<f32>> = vec![Vec::with_capacity(n * 4); map.roles.len()];
    let mut hips_t: Vec<f32> = Vec::with_capacity(n * 3);
    // Local translations of the other mapped bones, and whether any frame moved them.
    let mut moves: Vec<Vec<f32>> = vec![Vec::new(); map.roles.len()];
    let mut moved_any = vec![false; map.roles.len()];
    let mut feet: [Vec<([f32; 3], [f32; 3])>; 2] = [Vec::with_capacity(n), Vec::with_capacity(n)];
    let src_rest = LocalPose::rest(src);
    let dst_rest = LocalPose::rest(dst);
    let order = dst.order();
    // Target model-space rotation of each mapped role this frame (by position in roles).
    let mut want = vec![[0.0f32, 0.0, 0.0, 1.0]; map.roles.len()];
    // Which role row drives each target node.
    let mut row_of: Vec<Option<usize>> = vec![None; dst.nodes.len()];
    for (k, row) in map.roles.iter().enumerate() {
        row_of[row.dst] = Some(k);
    }
    let mut q = vec![[0.0f32, 0.0, 0.0, 1.0]; dst.nodes.len()];
    for &t in &times {
        let mut sp = src_rest.clone();
        sample_clip(clip, t, &mut sp);
        let sg = Globals::new(src, &sp);
        let mut dp = dst_rest.clone();
        for (k, row) in map.roles.iter().enumerate() {
            let delta = qmul(sg.rot(row.src), qconj(map.src_rest[row.src]));
            let moved = qmul(qmul(map.turn, delta), qconj(map.turn));
            want[k] = qnorm(qmul(qmul(moved, row.fix), map.dst_rest[row.dst]));
            // Bones the clip slides (hip joints swaying in the pelvis), scaled with the body.
            if row.role != HIPS {
                let moved = sub(sp.translation[row.src], src.nodes[row.src].translation);
                if dot(moved, moved) > 0.0 {
                    dp.translation[row.dst] = add(
                        dst.nodes[row.dst].translation,
                        scale(qrot(row.shift, moved), row.stretch),
                    );
                    moved_any[k] = true;
                }
                moves[k].extend_from_slice(&dp.translation[row.dst]);
            }
        }
        for &i in &order {
            let parent = dst.nodes[i].parent.map_or([0.0, 0.0, 0.0, 1.0], |p| q[p]);
            match row_of[i] {
                Some(k) => {
                    dp.rotation[i] = qnorm(qmul(qconj(parent), want[k]));
                    q[i] = want[k];
                }
                None => q[i] = qnorm(qmul(parent, dp.rotation[i])),
            }
        }
        // Hips travel: the source's, turned and scaled, from the target's rest place.
        let travel = scale(
            qrot(map.turn, sub(sg.pos(map.src_hips), map.src_rest_hips)),
            map.scale,
        );
        let goal = add(map.dst_rest_hips, travel);
        let local = match dst.nodes.get(map.dst_hips).and_then(|n| n.parent) {
            Some(p) => {
                let pg = Globals::new(dst, &dp);
                let m = pg.matrix(p);
                let s = len([m[0], m[1], m[2]]);
                let inv = if s > 1e-9 { 1.0 / s } else { 1.0 };
                scale(qrot(qconj(pg.rot(p)), sub(goal, [m[12], m[13], m[14]])), inv)
            }
            None => goal,
        };
        dp.translation[map.dst_hips] = local;
        hips_t.extend_from_slice(&local);
        let mut dg = Globals::new(dst, &dp);
        if map.plant_feet {
            for side in 0..2 {
                let (Some(leg), (sf, _)) = (map.legs[side], map.feet[side]) else {
                    continue;
                };
                if sf >= src.nodes.len() {
                    continue;
                }
                let travel = scale(
                    qrot(map.turn, sub(sg.pos(sf), map.src_rest_feet[side])),
                    map.scale,
                );
                let goal = add(map.dst_rest_feet[side], travel);
                let foot = dg.rot(leg[2]);
                crate::ik::reach(&mut dg, &mut dp, &leg, goal, None, 1.0);
                // The foot keeps the turn the clip gave it.
                let lower = dg.rot(leg[1]);
                dp.rotation[leg[2]] = qnorm(qmul(qconj(lower), foot));
                dg = Globals::new(dst, &dp);
            }
        }
        for (k, &(sf, df)) in map.feet.iter().enumerate() {
            if sf < src.nodes.len() && df < dst.nodes.len() {
                feet[k].push((sg.pos(sf), dg.pos(df)));
            }
        }
        for (k, row) in map.roles.iter().enumerate() {
            let mut v = dp.rotation[row.dst];
            // Keep each key on the same side as the last one, so blending between keys takes
            // the short way round.
            if let Some(prev) = rot[k].rchunks(4).next()
                && prev[0] * v[0] + prev[1] * v[1] + prev[2] * v[2] + prev[3] * v[3] < 0.0
            {
                v = [-v[0], -v[1], -v[2], -v[3]];
            }
            rot[k].extend_from_slice(&v);
        }
    }
    let mut channels: Vec<Channel> = map
        .roles
        .iter()
        .zip(rot)
        .map(|(row, values)| Channel {
            node: row.dst,
            property: Property::Rotation,
            interpolation: Interpolation::Linear,
            times: times.clone(),
            values,
            width: 4,
        })
        .collect();
    for (row, (values, any)) in map.roles.iter().zip(moves.into_iter().zip(moved_any)) {
        if any && row.role != HIPS {
            channels.push(Channel {
                node: row.dst,
                property: Property::Translation,
                interpolation: Interpolation::Linear,
                times: times.clone(),
                values,
                width: 3,
            });
        }
    }
    if map.dst_hips < dst.nodes.len() {
        channels.push(Channel {
            node: map.dst_hips,
            property: Property::Translation,
            interpolation: Interpolation::Linear,
            times: times.clone(),
            values: hips_t,
            width: 3,
        });
    }
    channels.sort_by_key(|c| (c.node, c.property as u8));
    let slide = feet.iter().map(|f| slide(f, map)).fold(0.0, f32::max);
    let out = Clip {
        name: name.to_string(),
        duration: times.last().copied().unwrap_or(0.0),
        channels,
    };
    (out, Stats { keys: n, slide })
}

/// The worst slide of one foot (see [`Stats::slide`]). The source foot is planted while it
/// is within 2% of the leg length of its lowest point in the clip.
fn slide(frames: &[([f32; 3], [f32; 3])], map: &Map) -> f32 {
    if frames.len() < 2 {
        return 0.0;
    }
    let up = map.src_up;
    let low = frames.iter().map(|f| dot(f.0, up)).fold(f32::INFINITY, f32::min);
    let planted: Vec<bool> = frames
        .iter()
        .map(|f| dot(f.0, up) <= low + 0.02 * map.src_leg)
        .collect();
    let mut worst = 0.0f32;
    let mut start = None;
    // One step past the end closes a run still open on the last frame.
    for i in 0..=frames.len() {
        let on = planted.get(i).copied().unwrap_or(false);
        match (on, start) {
            (true, None) => start = Some(i),
            (false, Some(a)) => {
                let b = i - 1;
                if b > a {
                    let src_move = scale(qrot(map.turn, flat(sub(frames[b].0, frames[a].0), up)), map.scale);
                    let dst_up = qrot(map.turn, up);
                    let dst_move = flat(sub(frames[b].1, frames[a].1), dst_up);
                    worst = worst.max(len(sub(dst_move, src_move)));
                }
                start = None;
            }
            _ => {}
        }
    }
    worst
}

/// Settings of [`into_glb`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub fps: f32,
    pub plant_feet: bool,
    /// Keep the target's other clips (same-named ones are replaced).
    pub keep: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fps: DEFAULT_FPS,
            plant_feet: true,
            keep: true,
        }
    }
}

/// What [`into_glb`] wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub glb: Vec<u8>,
    /// `Map::scale`.
    pub scale: f32,
    /// Per clip: its name in the target, its source name, duration and stats.
    pub clips: Vec<(String, String, f32, Stats)>,
    /// Roles only one of the two rigs fills.
    pub unmatched: Vec<&'static str>,
    /// Warnings of the target's description.
    pub problems: Vec<engine_core::Diagnostic>,
}

/// Retargets `picks` (source clip, name in the target) of humanoid `src` into the binary
/// glTF `target` (described with `fixes`), returning the new file. Errors when the target is
/// not a usable humanoid or not a self-contained .glb.
pub fn into_glb(
    src: &Rig,
    sh: &Humanoid,
    target: &[u8],
    fixes: &std::collections::BTreeMap<String, String>,
    picks: &[(&Clip, String)],
    settings: Settings,
) -> Result<Written, Vec<engine_core::Diagnostic>> {
    use engine_core::{Diagnostic, Severity};
    let dst = engine_assets::rig::rig_from_glb(target).map_err(|m| {
        vec![Diagnostic::error(
            codes::RETARGET,
            format!("cannot read the target: {m}"),
        )]
    })?;
    let (dh, problems) = crate::humanoid::describe(&dst, fixes);
    if problems.iter().any(|d| d.severity == Severity::Error) {
        return Err(problems);
    }
    let mut map = Map::new(src, sh, &dst, &dh);
    map.plant_feet = settings.plant_feet;
    let mut made = Vec::with_capacity(picks.len());
    let mut rows = Vec::with_capacity(picks.len());
    for (clip, name) in picks {
        let (c, stats) = retarget(src, &dst, &map, clip, settings.fps, name);
        rows.push((name.clone(), clip.name.clone(), c.duration, stats));
        made.push(c);
    }
    let glb = engine_assets::glb_clips::write_clips(target, &made, settings.keep)
        .map_err(|m| vec![Diagnostic::error(codes::RETARGET, m)])?;
    let unmatched = crate::humanoid::ROLES
        .iter()
        .enumerate()
        .filter(|(r, _)| sh.bone(*r).is_some() != dh.bone(*r).is_some())
        .map(|(_, n)| *n)
        .collect();
    Ok(Written {
        glb,
        scale: map.scale,
        clips: rows,
        unmatched,
        problems,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_times_end_on_the_duration() {
        assert_eq!(key_times(0.0, 30.0), vec![0.0]);
        let t = key_times(1.0, 30.0);
        assert_eq!(t.len(), 31);
        assert_eq!(t.last().copied(), Some(1.0));
        let t = key_times(0.05, 30.0);
        assert_eq!(t, vec![0.0, 1.0 / 30.0, 0.05]);
    }
}

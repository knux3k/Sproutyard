//! Crowd steering (decision 0232): follow the route, slow down on arrival, and avoid other
//! agents by predicting the closest approach of each pair (a light velocity-obstacle rule)
//! plus a push apart when they overlap. Neighbours come from a sorted spatial hash, agents
//! are processed in chunks on the job pool, and each agent only writes its own result, so
//! the thread count never changes the outcome.

use engine_core::vmath::*;

/// One agent as steering sees it (surface-local space).
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    /// Up at `pos` (away from a round world's centre, or the flat area's normal).
    pub up: [f32; 3],
    pub radius: f32,
    pub surface: u64,
}

/// What an agent wants this tick.
#[derive(Clone, Copy, Debug)]
pub struct Want {
    /// Where it is heading (surface-local), or `None` to stand.
    pub target: Option<[f32; 3]>,
    /// Slow down near the target (it is the goal, not a waypoint).
    pub last: bool,
    pub speed: f32,
    pub accel: f32,
    /// Opt-in passing (`NavPassing`); `None` is the shared rule.
    pub pass: Option<Pass>,
}

/// How an agent passes others (decision 0490). `None` in [`Want::pass`] is the shared rule
/// above, unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// The shared rule, but an oncoming agent is always passed on the kept side, and a
    /// stream drifts to that side while others come toward it.
    KeepSide,
    /// Reciprocal avoidance (optimal reciprocal collision avoidance, ORCA): each neighbour
    /// cuts the set of safe velocities by a half-plane, each agent taking half the turn;
    /// the velocity nearest the wanted one inside all of them is found by a small linear
    /// programme in the tangent plane.
    Reciprocal,
    /// `Reciprocal`, but the lower id of a pair takes a quarter of the turn and the higher
    /// three quarters, so two equal agents never mirror each other.
    YieldById,
}

/// Opt-in passing for one agent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pass {
    pub rule: Rule,
    /// +1 keeps to the right of the way it walks, -1 to the left, 0 to neither.
    pub side: f32,
}

/// Agents sorted by spatial bucket, with an open-addressing table from bucket to its run in
/// the sorted list (lookups only, never iterated, so it cannot change any order).
/// A table slot: surface, bucket, start and end in `order`.
type Slot = Option<(u64, [i32; 3], u32, u32)>;

pub struct Buckets {
    size: f32,
    /// Agent indices, sorted by (surface, bucket, index).
    order: Vec<u32>,
    /// Table slots: (surface, bucket, start, end) or empty.
    slots: Vec<Slot>,
    mask: usize,
}

fn hash(surface: u64, k: [i32; 3]) -> usize {
    let mut h = surface.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for v in k {
        h = (h ^ (v as u32 as u64)).wrapping_mul(0x0000_0100_0000_01B3);
    }
    (h ^ (h >> 29)) as usize
}

impl Buckets {
    pub fn new(bodies: &[Body], size: f32) -> Self {
        let size = size.max(1e-3);
        let mut keys: Vec<(u64, [i32; 3], u32)> = bodies
            .iter()
            .enumerate()
            .map(|(i, b)| (b.surface, key(b.pos, size), i as u32))
            .collect();
        keys.sort_unstable();
        let cap = (keys.len() * 2).next_power_of_two().max(16);
        let mask = cap - 1;
        let mut slots: Vec<Slot> = vec![None; cap];
        let mut at = 0;
        while at < keys.len() {
            let (sf, k, _) = keys[at];
            let mut end = at + 1;
            while end < keys.len() && keys[end].0 == sf && keys[end].1 == k {
                end += 1;
            }
            let mut h = hash(sf, k) & mask;
            while slots[h].is_some() {
                h = (h + 1) & mask;
            }
            slots[h] = Some((sf, k, at as u32, end as u32));
            at = end;
        }
        Self {
            size,
            order: keys.into_iter().map(|e| e.2).collect(),
            slots,
            mask,
        }
    }

    fn run(&self, surface: u64, k: [i32; 3]) -> &[u32] {
        let mut h = hash(surface, k) & self.mask;
        while let Some((sf, kk, a, b)) = self.slots[h] {
            if sf == surface && kk == k {
                return &self.order[a as usize..b as usize];
            }
            h = (h + 1) & self.mask;
        }
        &[]
    }

    /// Calls `f(index)` for agents in the 27 buckets around `p` on `surface`, in a fixed order.
    pub fn around(&self, surface: u64, p: [f32; 3], mut f: impl FnMut(u32)) {
        let k = key(p, self.size);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &i in self.run(surface, [k[0] + dx, k[1] + dy, k[2] + dz]) {
                        f(i);
                    }
                }
            }
        }
    }
}

fn key(p: [f32; 3], size: f32) -> [i32; 3] {
    [
        (p[0] / size).floor() as i32,
        (p[1] / size).floor() as i32,
        (p[2] / size).floor() as i32,
    ]
}

/// Tunables for steering.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub neighbour_distance: f32,
    pub horizon: f32,
    pub max_neighbours: u32,
    pub dt: f32,
}

/// The new velocity of agent `i` (tangent to the surface at its position, against `up`).
pub fn velocity(i: usize, bodies: &[Body], wants: &[Want], buckets: &Buckets, p: &Params) -> [f32; 3] {
    let me = bodies[i];
    let w = wants[i];
    let desired = wanted(&me, &w);
    let v = match w.pass {
        None => avoid(i, bodies, buckets, p, desired, None),
        Some(Pass {
            rule: Rule::KeepSide,
            side,
        }) => {
            let right = if side == 0.0 {
                None
            } else {
                norm(cross(desired, me.up)).map(|r| scale(r, side))
            };
            avoid(i, bodies, buckets, p, desired, right)
        }
        Some(Pass { rule, side }) => reciprocal(i, bodies, wants, buckets, p, desired, rule, side),
    };
    limit(&me, &w, v, p.dt)
}

/// Tangent part of `v` at a point whose up is `up`.
fn tangent(up: [f32; 3], v: [f32; 3]) -> [f32; 3] {
    sub(v, scale(up, dot(v, up)))
}

/// The velocity the agent would walk at alone: toward its target, slowing to stop on it.
fn wanted(me: &Body, w: &Want) -> [f32; 3] {
    let Some(t) = w.target else {
        return [0.0; 3];
    };
    let to = tangent(me.up, sub(t, me.pos));
    let d = len(to);
    if d <= 1e-4 {
        return [0.0; 3];
    }
    let mut speed = w.speed;
    if w.last {
        // Arrive: v² = 2·a·d keeps stopping distance within reach.
        let stop = (2.0 * w.accel.max(0.1) * d).sqrt();
        speed = speed.min(stop);
    }
    scale(to, speed / d)
}

/// Caps the speed at 1.2 times the top speed and accelerates toward `v` within `accel`.
fn limit(me: &Body, w: &Want, v: [f32; 3], dt: f32) -> [f32; 3] {
    let up = me.up;
    let mut v = tangent(up, v);
    let cap = w.speed * 1.2;
    let l = len(v);
    if l > cap && l > 0.0 {
        v = scale(v, cap / l);
    }
    let dv = sub(v, tangent(up, me.vel));
    let dl = len(dv);
    let max = w.accel * dt;
    if dl > max && dl > 0.0 {
        add(tangent(up, me.vel), scale(dv, max / dl))
    } else {
        v
    }
}

/// How hard a stream drifts to its kept side, as a share of top speed, with four or more
/// agents coming toward it (`Rule::KeepSide`).
const DRIFT: f32 = 0.25;

/// The shared rule (decision 0232): sidestep each predicted close approach, push apart on
/// overlap. With `right` (`Rule::KeepSide`, already signed by the kept side), an oncoming
/// agent is always passed on that side and the agent drifts that way while any come.
fn avoid(
    i: usize,
    bodies: &[Body],
    buckets: &Buckets,
    p: &Params,
    desired: [f32; 3],
    right: Option<[f32; 3]>,
) -> [f32; 3] {
    let me = bodies[i];
    let up = me.up;
    let mut push = [0.0f32; 3];
    let mut seen = 0;
    let mut oncoming = 0u32;
    let reach2 = p.neighbour_distance * p.neighbour_distance;
    buckets.around(me.surface, me.pos, |j| {
        let j = j as usize;
        if j == i || seen >= p.max_neighbours {
            return;
        }
        let o = bodies[j];
        let rel = sub(o.pos, me.pos);
        let d2 = dot(rel, rel);
        if d2 > reach2 {
            return;
        }
        seen += 1;
        // Ahead of me and walking against me.
        let toward = right.is_some() && dot(o.vel, desired) < 0.0 && dot(rel, desired) > 0.0;
        if toward {
            oncoming += 1;
        }
        let r = me.radius + o.radius;
        let d = d2.sqrt();
        if d < r {
            // Overlap: separate, half each.
            let away = if d > 1e-5 {
                scale(rel, -1.0 / d)
            } else if i < j {
                [1.0, 0.0, 0.0]
            } else {
                [-1.0, 0.0, 0.0]
            };
            push = add(push, scale(away, (r - d) / p.dt * 0.5));
            return;
        }
        let rv = sub(desired, o.vel);
        let rv2 = dot(rv, rv);
        if rv2 < 1e-6 {
            return;
        }
        let t = dot(rel, rv) / rv2;
        if t <= 0.0 || t > p.horizon {
            return;
        }
        let closest = sub(rel, scale(rv, t));
        let c = len(closest);
        if c >= r {
            return;
        }
        // Sidestep away from the closest point (or to the kept side of someone oncoming);
        // dodge harder the sooner and deeper.
        let side = match right {
            Some(rt) if toward => rt,
            _ if c > 1e-5 => scale(closest, -1.0 / c),
            _ => norm(cross(up, rv)).unwrap_or([1.0, 0.0, 0.0]),
        };
        let strength = (r - c) / t.max(p.dt);
        push = add(push, scale(side, strength * 0.5));
    });
    if let Some(rt) = right
        && oncoming > 0
    {
        let share = (oncoming as f32 / 4.0).min(1.0);
        push = add(push, scale(rt, len(desired) * DRIFT * share));
    }
    add(desired, push)
}

/// A half-plane of allowed velocities: those on the left of `dir` through `point`.
#[derive(Clone, Copy)]
struct Line {
    point: [f32; 2],
    dir: [f32; 2],
}

fn d2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
fn det2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}
fn sub2(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn add2(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul2(a: [f32; 2], k: f32) -> [f32; 2] {
    [a[0] * k, a[1] * k]
}

/// Neighbours one reciprocal agent considers at most (the lines live on the stack).
const MAX_LINES: usize = 16;

/// `Rule::Reciprocal` and `Rule::YieldById`: ORCA in the tangent plane at the agent.
#[allow(clippy::too_many_arguments)]
fn reciprocal(
    i: usize,
    bodies: &[Body],
    wants: &[Want],
    buckets: &Buckets,
    p: &Params,
    desired: [f32; 3],
    rule: Rule,
    side: f32,
) -> [f32; 3] {
    let me = bodies[i];
    let up = me.up;
    // A basis of the tangent plane: e1 along the wanted way (or any tangent), e2 to its left.
    let e1 = norm(tangent(up, desired))
        .or_else(|| norm(tangent(up, [1.0, 0.0, 0.0])))
        .or_else(|| norm(tangent(up, [0.0, 0.0, 1.0])))
        .unwrap_or([1.0, 0.0, 0.0]);
    let e2 = cross(up, e1);
    let flat = |v: [f32; 3]| [dot(v, e1), dot(v, e2)];
    let vel = flat(me.vel);
    // The kept side: lean the wanted velocity a little that way, so pairs that meet
    // head-on pick the same side instead of whichever the rounding favours.
    let speed = len(desired);
    let pref = [speed, -side * speed * 0.1];
    let inv_h = 1.0 / p.horizon.max(p.dt);
    let inv_dt = 1.0 / p.dt;
    let mut lines = [Line {
        point: [0.0; 2],
        dir: [0.0; 2],
    }; MAX_LINES];
    let mut n = 0usize;
    let reach2 = p.neighbour_distance * p.neighbour_distance;
    let cap = (p.max_neighbours as usize).min(MAX_LINES);
    buckets.around(me.surface, me.pos, |j| {
        let j = j as usize;
        if j == i || n >= cap {
            return;
        }
        let o = bodies[j];
        let rel3 = sub(o.pos, me.pos);
        if dot(rel3, rel3) > reach2 {
            return;
        }
        let rel = flat(rel3);
        // A neighbour that stands (no target) does not turn: take the whole turn.
        let share = if wants[j].target.is_none() {
            1.0
        } else if rule == Rule::YieldById {
            if i < j { 0.25 } else { 0.75 }
        } else {
            0.5
        };
        let rv = sub2(vel, flat(o.vel));
        let dist2 = d2(rel, rel);
        let r = me.radius + o.radius;
        let r2 = r * r;
        let (dir, u);
        if dist2 > r2 {
            // Not touching: the velocity obstacle is a cone cut off at the horizon.
            let w = sub2(rv, mul2(rel, inv_h));
            let wl2 = d2(w, w);
            let dp = d2(w, rel);
            if dp < 0.0 && dp * dp > r2 * wl2 {
                // Nearest the cut-off circle.
                let wl = wl2.sqrt();
                let uw = mul2(w, 1.0 / wl);
                dir = [uw[1], -uw[0]];
                u = mul2(uw, r * inv_h - wl);
            } else {
                // Nearest a leg of the cone.
                let leg = (dist2 - r2).sqrt();
                dir = if det2(rel, w) > 0.0 {
                    mul2(
                        [rel[0] * leg - rel[1] * r, rel[0] * r + rel[1] * leg],
                        1.0 / dist2,
                    )
                } else {
                    mul2(
                        [rel[0] * leg + rel[1] * r, -rel[0] * r + rel[1] * leg],
                        -1.0 / dist2,
                    )
                };
                u = sub2(mul2(dir, d2(rv, dir)), rv);
            }
        } else {
            // Touching: get apart within one tick.
            let w = sub2(rv, mul2(rel, inv_dt));
            let wl = d2(w, w).sqrt();
            let uw = if wl > 1e-6 {
                mul2(w, 1.0 / wl)
            } else if i < j {
                [-1.0, 0.0]
            } else {
                [1.0, 0.0]
            };
            dir = [uw[1], -uw[0]];
            u = mul2(uw, r * inv_dt - wl);
        }
        lines[n] = Line {
            point: add2(vel, mul2(u, share)),
            dir,
        };
        n += 1;
    });
    let lines = &lines[..n];
    let top = wants[i].speed * 1.2;
    let (fail, mut out) = lp2(lines, top, pref, false);
    if fail < n {
        out = lp3(lines, fail, top, out);
    }
    add(scale(e1, out[0]), scale(e2, out[1]))
}

/// The best velocity on line `k` inside the speed circle and the lines before it; `None`
/// when none is.
fn lp1(lines: &[Line], k: usize, top: f32, opt: [f32; 2], direction: bool) -> Option<[f32; 2]> {
    let l = lines[k];
    let dp = d2(l.point, l.dir);
    let disc = dp * dp + top * top - d2(l.point, l.point);
    if disc < 0.0 {
        return None;
    }
    let sq = disc.sqrt();
    let mut lo = -dp - sq;
    let mut hi = -dp + sq;
    for m in &lines[..k] {
        let den = det2(l.dir, m.dir);
        let num = det2(m.dir, sub2(l.point, m.point));
        if den.abs() <= 1e-6 {
            if num < 0.0 {
                return None;
            }
            continue;
        }
        let t = num / den;
        if den >= 0.0 {
            hi = hi.min(t);
        } else {
            lo = lo.max(t);
        }
        if lo > hi {
            return None;
        }
    }
    let t = if direction {
        if d2(opt, l.dir) > 0.0 { hi } else { lo }
    } else {
        d2(l.dir, sub2(opt, l.point)).clamp(lo, hi)
    };
    Some(add2(l.point, mul2(l.dir, t)))
}

/// The velocity nearest `opt` (or furthest along it, with `direction`) inside the speed
/// circle and every line. Returns the index of the first line it could not meet (the line
/// count when it met them all) and the best velocity so far.
fn lp2(lines: &[Line], top: f32, opt: [f32; 2], direction: bool) -> (usize, [f32; 2]) {
    let mut out = if direction {
        mul2(opt, top)
    } else if d2(opt, opt) > top * top {
        mul2(opt, top / d2(opt, opt).sqrt())
    } else {
        opt
    };
    for (k, l) in lines.iter().enumerate() {
        if det2(l.dir, sub2(l.point, out)) > 0.0 {
            match lp1(lines, k, top, opt, direction) {
                Some(v) => out = v,
                None => return (k, out),
            }
        }
    }
    (lines.len(), out)
}

/// No velocity meets every line (a crowd presses in): the one that breaks the worst line
/// least.
fn lp3(lines: &[Line], start: usize, top: f32, mut out: [f32; 2]) -> [f32; 2] {
    let mut dist = 0.0f32;
    // On the stack: this runs for every agent pressed in a crowd.
    let mut proj = [Line {
        point: [0.0; 2],
        dir: [0.0; 2],
    }; MAX_LINES];
    for k in start..lines.len() {
        let l = lines[k];
        if det2(l.dir, sub2(l.point, out)) <= dist {
            continue;
        }
        let mut n = 0usize;
        for m in &lines[..k] {
            let den = det2(l.dir, m.dir);
            let point = if den.abs() <= 1e-6 {
                if d2(l.dir, m.dir) > 0.0 {
                    continue;
                }
                mul2(add2(l.point, m.point), 0.5)
            } else {
                add2(l.point, mul2(l.dir, det2(m.dir, sub2(l.point, m.point)) / den))
            };
            let dir = sub2(m.dir, l.dir);
            let dl = d2(dir, dir).sqrt();
            if dl <= 1e-6 {
                continue;
            }
            proj[n] = Line {
                point,
                dir: mul2(dir, 1.0 / dl),
            };
            n += 1;
        }
        let before = out;
        let (f, v) = lp2(&proj[..n], top, [-l.dir[1], l.dir[0]], true);
        out = if f < n { before } else { v };
        dist = det2(l.dir, sub2(l.point, out));
    }
    out
}

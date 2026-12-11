//! A path as cubic Bezier segments with an arc-length table (decision 0426).
//!
//! Every kind of path becomes the same thing: a list of segments of four control points.
//! Straight segments put their handles a third of the way along; smooth paths are centripetal
//! Catmull-Rom splines through the points (no loops or cusps when points are unevenly
//! spaced) turned into Bezier form; paths with handles are Bezier segments as written.
//!
//! Distance along the path comes from a table of samples: each segment is cut into steps of
//! at most [`STEP`] (straight segments into one step, which is exact), and the table keeps
//! the running length at each step, each step's length integrated by Gauss-Legendre. Inside a
//! step two Newton steps find the parameter for a distance. A distance is found by binary search and the curve
//! parameter between two samples is interpolated linearly. Only `+ - * /` and `sqrt` are
//! used, in `f64` for the running length, so every machine builds the same table.
//!
//! Ownership: a [`Curve`] owns three flat `Vec`s (segments, table, segment starts); callers
//! borrow it (`&Curve`) and get plain arrays back. Nothing in it refers to the world.

use crate::PathKind;

/// The longest step of the arc-length table on a curved segment, in path units.
pub const STEP: f64 = 0.25;
/// Steps per curved segment, at least and at most.
const MIN_STEPS: usize = 8;
const MAX_STEPS: usize = 1024;
/// Three-point Gauss-Legendre: nodes 0 and +-sqrt(3/5), weights 8/9 and 5/9.
const GAUSS_X: f64 = 0.774_596_669_241_483_4;
const GAUSS_W0: f64 = 8.0 / 9.0;
const GAUSS_W1: f64 = 5.0 / 9.0;
/// Most points a path may have.
pub const MAX_POINTS: usize = 65_536;

type V3 = [f64; 3];

/// One sample of the arc-length table: the segment and the parameter in it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Entry {
    seg: u32,
    t: f32,
}

/// A position on a path and the direction the path runs there (unit length), in the path's
/// own space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub position: [f32; 3],
    pub tangent: [f32; 3],
}

/// A path ready for sampling by distance.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    /// Four control points per segment.
    segs: Vec<[V3; 4]>,
    /// Running length at each table entry (first 0, last the total length).
    dist: Vec<f64>,
    entries: Vec<Entry>,
    /// Distance at the start of each segment, then the total length (`segs.len() + 1`).
    starts: Vec<f64>,
    closed: bool,
    kind: PathKind,
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn length(a: V3) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}
fn to_f32(a: V3) -> [f32; 3] {
    [a[0] as f32, a[1] as f32, a[2] as f32]
}

/// Bezier position at `t`.
fn point(c: &[V3; 4], t: f64) -> V3 {
    let s = 1.0 - t;
    let (a, b, cc, d) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
    [
        a * c[0][0] + b * c[1][0] + cc * c[2][0] + d * c[3][0],
        a * c[0][1] + b * c[1][1] + cc * c[2][1] + d * c[3][1],
        a * c[0][2] + b * c[1][2] + cc * c[2][2] + d * c[3][2],
    ]
}

/// Bezier derivative at `t` (not normalised).
fn derivative(c: &[V3; 4], t: f64) -> V3 {
    let s = 1.0 - t;
    let (a, b, d) = (3.0 * s * s, 6.0 * s * t, 3.0 * t * t);
    let p = sub(c[1], c[0]);
    let q = sub(c[2], c[1]);
    let r = sub(c[3], c[2]);
    add(add(mul(p, a), mul(q, b)), mul(r, d))
}

/// Segments of a centripetal Catmull-Rom spline through `pts`, in Bezier form. The ends of
/// an open path get a mirrored neighbour, so the curve leaves its first point towards the
/// second.
fn smooth(pts: &[V3], closed: bool) -> Vec<[V3; 4]> {
    let n = pts.len();
    let count = if closed { n } else { n - 1 };
    let at = |i: isize| -> V3 {
        if closed {
            pts[i.rem_euclid(n as isize) as usize]
        } else if i < 0 {
            sub(mul(pts[0], 2.0), pts[1])
        } else if i as usize >= n {
            sub(mul(pts[n - 1], 2.0), pts[n - 2])
        } else {
            pts[i as usize]
        }
    };
    // Knot interval of the centripetal parameterisation: the square root of the distance.
    let knot = |a: V3, b: V3| length(sub(b, a)).sqrt().max(1e-9);
    let mut segs = Vec::with_capacity(count);
    for i in 0..count as isize {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let (d0, d1, d2) = (knot(p0, p1), knot(p1, p2), knot(p2, p3));
        // Tangents of the non-uniform spline scaled to the segment's own interval.
        let m1 = mul(
            add(
                sub(mul(sub(p1, p0), 1.0 / d0), mul(sub(p2, p0), 1.0 / (d0 + d1))),
                mul(sub(p2, p1), 1.0 / d1),
            ),
            d1,
        );
        let m2 = mul(
            add(
                sub(mul(sub(p2, p1), 1.0 / d1), mul(sub(p3, p1), 1.0 / (d1 + d2))),
                mul(sub(p3, p2), 1.0 / d2),
            ),
            d1,
        );
        segs.push([p1, add(p1, mul(m1, 1.0 / 3.0)), sub(p2, mul(m2, 1.0 / 3.0)), p2]);
    }
    segs
}

/// Length of a Bezier between parameters `a` and `b` by three-point Gauss-Legendre over the
/// speed |B'(t)|: exact for straight pieces, within about 1e-9 of the arc on one table step
/// of a curve (a chord would fall short by a part in 50,000 on a tight bend).
fn arc(c: &[V3; 4], a: f64, b: f64) -> f64 {
    let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
    half * (GAUSS_W0 * length(derivative(c, mid))
        + GAUSS_W1 * length(derivative(c, mid - GAUSS_X * half))
        + GAUSS_W1 * length(derivative(c, mid + GAUSS_X * half)))
}

impl Curve {
    /// Builds a curve. Errors are plain text for a diagnostic: too few points, a point
    /// count that does not fit the kind, a point that is not finite, two points in a row
    /// at the same place.
    pub fn new(points: &[[f32; 3]], closed: bool, kind: PathKind) -> Result<Curve, String> {
        let n = points.len();
        if n > MAX_POINTS {
            return Err(format!("{n} points; at most {MAX_POINTS}"));
        }
        let min = if closed { 3 } else { 2 };
        if n < min {
            return Err(format!(
                "{n} points; a{} path needs at least {min}",
                if closed { " closed" } else { "n open" }
            ));
        }
        if let Some(i) = points.iter().position(|p| p.iter().any(|v| !v.is_finite())) {
            return Err(format!("point {i} is not a finite number"));
        }
        let pts: Vec<V3> = points
            .iter()
            .map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])])
            .collect();
        let segs = match kind {
            PathKind::Straight | PathKind::Smooth => {
                for i in 0..n {
                    if !closed && i + 1 == n {
                        break;
                    }
                    let j = (i + 1) % n;
                    if length(sub(pts[j], pts[i])) < 1e-6 {
                        return Err(format!("points {i} and {j} are at the same place"));
                    }
                }
                if kind == PathKind::Smooth {
                    smooth(&pts, closed)
                } else {
                    let count = if closed { n } else { n - 1 };
                    (0..count)
                        .map(|i| {
                            let (a, b) = (pts[i], pts[(i + 1) % n]);
                            let d = sub(b, a);
                            [a, add(a, mul(d, 1.0 / 3.0)), add(a, mul(d, 2.0 / 3.0)), b]
                        })
                        .collect()
                }
            }
            PathKind::Handles => {
                // Point, its out handle, the next point's in handle, the next point, ...
                // A closed path ends with the last point's out handle and the first point's
                // in handle.
                let fits = if closed {
                    n.is_multiple_of(3)
                } else {
                    (n - 1).is_multiple_of(3) && n >= 4
                };
                if !fits {
                    return Err(format!(
                        "{n} points; a{} path with handles has {}",
                        if closed { " closed" } else { "n open" },
                        if closed {
                            "3 points per segment (point, out handle, in handle)"
                        } else {
                            "3 points per segment plus the last point (4, 7, 10, ...)"
                        }
                    ));
                }
                let count = if closed { n / 3 } else { (n - 1) / 3 };
                let segs: Vec<[V3; 4]> = (0..count)
                    .map(|s| {
                        let i = 3 * s;
                        [pts[i], pts[i + 1], pts[i + 2], pts[(i + 3) % n]]
                    })
                    .collect();
                if let Some(s) = segs
                    .iter()
                    .position(|c| length(sub(c[3], c[0])) < 1e-6 && length(sub(c[1], c[0])) < 1e-6)
                {
                    return Err(format!("segment {s} has no length"));
                }
                segs
            }
        };
        Ok(Self::table(segs, closed, kind))
    }

    fn table(segs: Vec<[V3; 4]>, closed: bool, kind: PathKind) -> Curve {
        let mut dist = vec![0.0];
        let mut entries = vec![Entry { seg: 0, t: 0.0 }];
        let mut starts = Vec::with_capacity(segs.len() + 1);
        let mut total = 0.0;
        for (s, c) in segs.iter().enumerate() {
            starts.push(total);
            let steps = if kind == PathKind::Straight {
                1
            } else {
                // The control polygon is never shorter than the curve.
                let hull = length(sub(c[1], c[0])) + length(sub(c[2], c[1])) + length(sub(c[3], c[2]));
                ((hull / STEP).ceil() as usize).clamp(MIN_STEPS, MAX_STEPS)
            };
            let h = 1.0 / steps as f64;
            for k in 1..=steps {
                let t = k as f64 * h;
                // Each step's length by three-point Gauss-Legendre over the speed |B'(t)|:
                // exact for straight steps, within about 1e-9 of the arc on curved ones (a
                // chord would fall short by a part in 50,000 on a tight bend).
                total += arc(c, t - h, t);
                dist.push(total);
                entries.push(Entry {
                    seg: s as u32,
                    t: t as f32,
                });
            }
        }
        starts.push(total);
        Curve {
            segs,
            dist,
            entries,
            starts,
            closed,
            kind,
        }
    }

    /// Total length in path units.
    pub fn length(&self) -> f64 {
        self.dist.last().copied().unwrap_or(0.0)
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    pub fn kind(&self) -> PathKind {
        self.kind
    }

    /// Number of segments.
    pub fn segments(&self) -> usize {
        self.segs.len()
    }

    /// Entries in the arc-length table (memory: 16 bytes each).
    pub fn table_len(&self) -> usize {
        self.dist.len()
    }

    /// Distance at the start of each segment, then the total length.
    pub fn starts(&self) -> &[f64] {
        &self.starts
    }

    /// A distance brought onto the path: wrapped round a closed path, held to its ends on
    /// an open one.
    pub fn wrap(&self, d: f64) -> f64 {
        let len = self.length();
        if !d.is_finite() || len <= 0.0 {
            return 0.0;
        }
        if self.closed {
            let w = d.rem_euclid(len);
            // `rem_euclid` can round up to `len` for a tiny negative distance.
            if w >= len { 0.0 } else { w }
        } else {
            d.clamp(0.0, len)
        }
    }

    /// Segment and parameter at a distance already on the path.
    fn locate(&self, d: f64) -> (usize, f64) {
        // The first entry past `d`; the sample before it is at or before `d`.
        let j = self
            .dist
            .partition_point(|x| *x <= d)
            .clamp(1, self.dist.len() - 1);
        let (d0, d1) = (self.dist[j - 1], self.dist[j]);
        let (e0, e1) = (self.entries[j - 1], self.entries[j]);
        // The entry before is the end of the previous segment when the segment changes.
        let t0 = if e0.seg == e1.seg { f64::from(e0.t) } else { 0.0 };
        let t1 = f64::from(e1.t);
        let f = if d1 > d0 {
            ((d - d0) / (d1 - d0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut t = t0 + (t1 - t0) * f;
        // The parameter is not proportional to distance inside a step where the curve speeds
        // up or slows down (points bunched beside far ones): two Newton steps on the step's
        // own length put the point within micrometres of `d`.
        if self.kind != PathKind::Straight
            && let Some(c) = self.segs.get(e1.seg as usize)
        {
            for _ in 0..2 {
                let speed = length(derivative(c, t));
                if speed <= 1e-12 {
                    break;
                }
                t = (t - (arc(c, t0, t) - (d - d0)) / speed).clamp(t0, t1);
            }
        }
        (e1.seg as usize, t)
    }

    /// Position and direction at distance `d` from the start (see [`Curve::wrap`]).
    pub fn sample(&self, d: f64) -> Sample {
        let (s, t) = self.locate(self.wrap(d));
        let Some(c) = self.segs.get(s) else {
            return Sample {
                position: [0.0; 3],
                tangent: [0.0, 0.0, -1.0],
            };
        };
        Sample {
            position: to_f32(point(c, t)),
            tangent: to_f32(self.direction(s, t)),
        }
    }

    /// Unit direction of segment `s` at `t`. A Bezier whose handle sits on its end point has
    /// no derivative there: step a little inside, then fall back to the chord.
    fn direction(&self, s: usize, t: f64) -> V3 {
        let Some(c) = self.segs.get(s) else {
            return [0.0, 0.0, -1.0];
        };
        let near = if t < 0.5 { t + 1e-4 } else { t - 1e-4 };
        for v in [derivative(c, t), derivative(c, near), sub(c[3], c[0])] {
            let l = length(v);
            if l > 1e-12 {
                return mul(v, 1.0 / l);
            }
        }
        [0.0, 0.0, -1.0]
    }

    /// Unit directions arriving at and leaving the start of segment `s` (corners of a
    /// straight path differ; elsewhere they are about the same).
    pub fn corner(&self, s: usize) -> ([f32; 3], [f32; 3]) {
        let n = self.segs.len();
        let out = self.direction(s.min(n.saturating_sub(1)), 0.0);
        let into = if s > 0 {
            // The segment before, or the last one at (or past) the end.
            self.direction(s.min(n) - 1, 1.0)
        } else if self.closed {
            self.direction(n - 1, 1.0)
        } else {
            out
        };
        let out = if s >= n {
            if self.closed { self.direction(0, 0.0) } else { into }
        } else {
            out
        };
        (to_f32(into), to_f32(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_lengths_are_exact() {
        let c = Curve::new(
            &[[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 4.0, 0.0]],
            false,
            PathKind::Straight,
        )
        .unwrap();
        assert_eq!(c.length(), 7.0);
        assert_eq!(c.table_len(), 3);
        let s = c.sample(5.0);
        assert_eq!(s.position, [3.0, 2.0, 0.0]);
        assert_eq!(s.tangent, [0.0, 1.0, 0.0]);
        // Held to the ends when open, wrapped when closed.
        assert_eq!(c.sample(-1.0).position, [0.0, 0.0, 0.0]);
        assert_eq!(c.sample(100.0).position, [3.0, 4.0, 0.0]);
        let closed = Curve::new(
            &[[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 4.0, 0.0]],
            true,
            PathKind::Straight,
        )
        .unwrap();
        assert_eq!(closed.length(), 12.0);
        assert_eq!(closed.sample(13.0).position, [1.0, 0.0, 0.0]);
        assert_eq!(closed.sample(-1.0).position, closed.sample(11.0).position);
    }

    #[test]
    fn bad_paths_say_why() {
        assert!(
            Curve::new(&[[0.0; 3]], false, PathKind::Straight)
                .unwrap_err()
                .contains("at least 2")
        );
        assert!(
            Curve::new(&[[0.0; 3], [0.0; 3]], false, PathKind::Smooth)
                .unwrap_err()
                .contains("same place")
        );
        assert!(
            Curve::new(
                &[[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
                false,
                PathKind::Handles
            )
            .unwrap_err()
            .contains("4, 7, 10")
        );
        assert!(
            Curve::new(
                &[[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]],
                false,
                PathKind::Straight
            )
            .unwrap_err()
            .contains("finite")
        );
    }

    #[test]
    fn smooth_paths_pass_through_their_points() {
        let pts = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 5.0],
            [20.0, 0.0, 0.0],
            [30.0, 2.0, 8.0],
        ];
        let c = Curve::new(&pts, false, PathKind::Smooth).unwrap();
        for (s, p) in c.starts().iter().zip(pts.iter()) {
            let at = c.sample(*s).position;
            for k in 0..3 {
                assert!((at[k] - p[k]).abs() < 1e-4, "{at:?} {p:?}");
            }
        }
    }
}

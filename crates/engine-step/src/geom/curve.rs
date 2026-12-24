use crate::det::Det;
use std::f64::consts::TAU;

use super::nurbs::Nurbs1;
use crate::model::{Frame, P3, add, dot, mul, sub};

const NEWTON_STEPS: usize = 50;

/// Edge geometry in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve {
    /// `origin + t·dir`, `dir` of unit length.
    Line {
        origin: P3,
        dir: P3,
    },
    Circle {
        frame: Frame,
        r: f64,
    },
    /// Semi-axis `a` along the frame's x, `b` along its y.
    Ellipse {
        frame: Frame,
        a: f64,
        b: f64,
    },
    /// `origin + a·cosh t·x + b·sinh t·y`: the branch on the frame's +x side.
    Hyperbola {
        frame: Frame,
        a: f64,
        b: f64,
    },
    /// `origin + f·t²·x + 2f·t·y`, `f` the focal distance.
    Parabola {
        frame: Frame,
        f: f64,
    },
    Nurbs(Nurbs1),
}

impl Curve {
    pub fn point(&self, t: f64) -> P3 {
        self.derivs(t).0
    }

    pub fn derivs(&self, t: f64) -> (P3, P3) {
        match self {
            Curve::Line { origin, dir } => (add(*origin, mul(*dir, t)), *dir),
            Curve::Circle { frame, r } => conic(frame, *r, *r, t),
            Curve::Ellipse { frame, a, b } => conic(frame, *a, *b, t),
            Curve::Hyperbola { frame, a, b } => {
                let (ch, sh) = (t.cosh_d(), t.sinh_d());
                (
                    add(frame.origin, add(mul(frame.x, a * ch), mul(frame.y, b * sh))),
                    add(mul(frame.x, a * sh), mul(frame.y, b * ch)),
                )
            }
            Curve::Parabola { frame, f } => (
                add(
                    frame.origin,
                    add(mul(frame.x, f * t * t), mul(frame.y, 2.0 * f * t)),
                ),
                add(mul(frame.x, 2.0 * f * t), mul(frame.y, 2.0 * f)),
            ),
            Curve::Nurbs(n) => n.derivs(t),
        }
    }

    pub fn param_range(&self) -> (f64, f64) {
        match self {
            Curve::Line { .. } | Curve::Hyperbola { .. } | Curve::Parabola { .. } => {
                (f64::NEG_INFINITY, f64::INFINITY)
            }
            Curve::Circle { .. } | Curve::Ellipse { .. } => (0.0, TAU),
            Curve::Nurbs(n) => n.range(),
        }
    }

    /// Interior knots of a B-spline, ascending and distinct: the curve is smooth between them.
    pub fn breaks(&self) -> Vec<f64> {
        match self {
            Curve::Nurbs(n) => interior_knots(&n.knots, n.range()),
            _ => Vec::new(),
        }
    }

    /// Period of a closed curve: conics, and B-splines that end where they start.
    pub fn period(&self) -> Option<f64> {
        match self {
            Curve::Line { .. } | Curve::Hyperbola { .. } | Curve::Parabola { .. } => None,
            Curve::Circle { .. } | Curve::Ellipse { .. } => Some(TAU),
            Curve::Nurbs(n) => n.closed().then(|| n.range().1 - n.range().0),
        }
    }

    /// Parameter of the curve point closest to `p` (within the parameter range).
    pub fn project(&self, p: P3) -> f64 {
        match self {
            Curve::Line { origin, dir } => dot(sub(p, *origin), *dir),
            Curve::Circle { frame, .. } => angle(frame, p, 1.0, 1.0),
            Curve::Ellipse { frame, a, b } => self.refine(p, angle(frame, p, *a, *b)),
            Curve::Hyperbola { frame, b, .. } => {
                self.refine(p, (dot(sub(p, frame.origin), frame.y) / b).asinh_d())
            }
            Curve::Parabola { frame, f } => self.refine(p, dot(sub(p, frame.origin), frame.y) / (2.0 * f)),
            Curve::Nurbs(n) => {
                let (t0, t1) = n.range();
                let samples = (4 * n.ctrl.len()).max(16);
                let start = (0..=samples)
                    .map(|i| t0 + (t1 - t0) * i as f64 / samples as f64)
                    .min_by(|&a, &b| dist2(self.point(a), p).total_cmp(&dist2(self.point(b), p)))
                    .unwrap_or(t0);
                self.refine(p, start)
            }
        }
    }

    /// Gauss–Newton on the squared distance, with step halving, kept inside the range
    /// (periodic curves wrap).
    fn refine(&self, p: P3, mut t: f64) -> f64 {
        let (t0, t1) = self.param_range();
        for _ in 0..NEWTON_STEPS {
            let (c, d) = self.derivs(t);
            let dd = dot(d, d);
            if dd == 0.0 {
                break;
            }
            let mut step = dot(sub(p, c), d) / dd;
            let before = dist2(c, p);
            let mut next = t;
            for _ in 0..20 {
                next = t + step;
                next = match self.period() {
                    Some(per) => t0 + (next - t0).rem_euclid(per),
                    None => next.clamp(t0, t1),
                };
                if dist2(self.point(next), p) <= before {
                    break;
                }
                step *= 0.5;
            }
            let moved = (next - t).abs();
            t = next;
            if moved <= 1e-15 * (1.0 + t.abs()) {
                break;
            }
        }
        t
    }
}

fn conic(f: &Frame, a: f64, b: f64, t: f64) -> (P3, P3) {
    let (s, c) = t.sin_cos_d();
    (
        add(f.origin, add(mul(f.x, a * c), mul(f.y, b * s))),
        add(mul(f.x, -a * s), mul(f.y, b * c)),
    )
}

/// Polar angle of `p` in the frame's xy plane with the axes scaled by `a` and `b`, in [0, 2π).
pub(crate) fn angle(f: &Frame, p: P3, a: f64, b: f64) -> f64 {
    let d = sub(p, f.origin);
    (dot(d, f.y) / b).atan2_d(dot(d, f.x) / a).rem_euclid(TAU)
}

pub(crate) fn dist2(a: P3, b: P3) -> f64 {
    let d = sub(a, b);
    dot(d, d)
}

/// Distinct knots strictly inside `range`, ascending.
pub(crate) fn interior_knots(knots: &[f64], (lo, hi): (f64, f64)) -> Vec<f64> {
    let mut out: Vec<f64> = knots.iter().copied().filter(|&k| k > lo && k < hi).collect();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame {
            origin: [1.0, 2.0, 3.0],
            x: [0.0, 1.0, 0.0],
            y: [0.0, 0.0, 1.0],
            z: [1.0, 0.0, 0.0],
        }
    }

    /// Hyperbolas and parabolas find their own points again, and their tangents are the
    /// derivative (edges of real CAD files use both).
    #[test]
    fn open_conics_project_and_differentiate() {
        let curves = [
            Curve::Hyperbola {
                frame: frame(),
                a: 3.0,
                b: 2.0,
            },
            Curve::Parabola {
                frame: frame(),
                f: 0.5,
            },
        ];
        for c in &curves {
            for t in [-2.0, -0.3, 0.0, 0.7, 1.9] {
                let back = c.project(c.point(t));
                assert!((back - t).abs() < 1e-9, "{c:?} {t} -> {back}");
                let h = 1e-6;
                let fd = mul(sub(c.point(t + h), c.point(t - h)), 0.5 / h);
                assert!(dist2(fd, c.derivs(t).1) < 1e-10, "{c:?} {t}");
            }
        }
    }
}

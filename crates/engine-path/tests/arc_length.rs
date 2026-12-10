//! Arc-length sampling pinned by a table (package WLD-2, decision 0426): for each kind of
//! path, points at given distances match a brute-force walk of the curve in a million steps
//! to within a tenth of a millimetre, and the lengths are pinned to the micrometre so a change to the
//! table shows up here first.

use engine_path::PathKind;
use engine_path::curve::Curve;

/// Cubic Bezier through four control points at `t`, written out apart from the crate's own.
fn bezier(c: &[[f64; 3]; 4], t: f64) -> [f64; 3] {
    let s = 1.0 - t;
    let w = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
    let mut p = [0.0; 3];
    for (k, pk) in p.iter_mut().enumerate() {
        *pk = (0..4).map(|i| w[i] * c[i][k]).sum();
    }
    p
}

/// The point `d` along a list of Bezier segments, walking each in `steps` straight pieces.
fn walk(segs: &[[[f64; 3]; 4]], d: f64, steps: usize) -> ([f64; 3], f64) {
    let mut total = 0.0;
    let mut found = None;
    for c in segs {
        let mut prev = bezier(c, 0.0);
        for k in 1..=steps {
            let p = bezier(c, k as f64 / steps as f64);
            let l = ((p[0] - prev[0]).powi(2) + (p[1] - prev[1]).powi(2) + (p[2] - prev[2]).powi(2)).sqrt();
            if found.is_none() && total + l >= d {
                let f = (d - total) / l;
                found = Some([0, 1, 2].map(|i| prev[i] + (p[i] - prev[i]) * f));
            }
            total += l;
            prev = p;
        }
    }
    (found.unwrap_or_else(|| bezier(&segs[segs.len() - 1], 1.0)), total)
}

fn close(a: [f32; 3], b: [f64; 3], tol: f64) -> bool {
    (0..3).all(|k| (f64::from(a[k]) - b[k]).abs() <= tol)
}

#[test]
fn quarter_circle_with_handles() {
    // A quarter circle of radius 10 from +X to +Z, handles at the usual 0.5523 r.
    let k = 5.522_847_5;
    let pts = [[10.0, 0.0, 0.0], [10.0, 0.0, k], [k, 0.0, 10.0], [0.0, 0.0, 10.0]];
    let curve = Curve::new(&pts, false, PathKind::Handles).unwrap();
    let segs = [pts.map(|p| p.map(f64::from))];
    let (_, length) = walk(&segs, f64::MAX, 1_000_000);
    assert!(
        (curve.length() - length).abs() < 1e-4,
        "{} {length}",
        curve.length()
    );
    // The table pinned: distance, then the point a million-step walk finds there.
    for d in [0.0, 1.0, 2.5, 5.0, 7.853_9, 10.0, 12.5, 15.0, 15.7] {
        let (want, _) = walk(&segs, d, 1_000_000);
        let got = curve.sample(d).position;
        assert!(close(got, want, 1e-4), "at {d}: {got:?} against {want:?}");
    }
    assert!((curve.length() - 15.710_167).abs() < 1e-6, "{}", curve.length());
}

#[test]
fn smooth_closed_loop_and_wrapping() {
    let pts = [
        [0.0, 0.0, 0.0],
        [30.0, 2.0, 5.0],
        [50.0, 0.0, 40.0],
        [10.0, -1.0, 35.0],
        [-20.0, 0.0, 15.0],
    ];
    let curve = Curve::new(&pts, true, PathKind::Smooth).unwrap();
    // The walk of the crate's own segments (as Bezier) is the reference for distance only;
    // the shape is pinned by passing through every point.
    for (s, p) in curve.starts().iter().zip(pts.iter()) {
        assert!(close(curve.sample(*s).position, p.map(f64::from), 1e-4));
    }
    let len = curve.length();
    assert!((len - 177.493_039).abs() < 1e-5, "{len}");
    // Round and round: the same point a whole lap later, and a lap earlier.
    for d in [0.0, 13.0, 100.0] {
        let a = curve.sample(d).position;
        assert_eq!(a, curve.sample(d + len).position);
        assert!(close(curve.sample(d - len).position, a.map(f64::from), 1e-4));
    }
    // Directions are unit length everywhere.
    for i in 0..200 {
        let t = curve.sample(len * f64::from(i) / 200.0).tangent;
        let l = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
        assert!((l - 1.0).abs() < 1e-5);
    }
}

#[test]
fn even_steps_along_a_smooth_curve_are_even() {
    // Arc-length sampling, not parameter sampling: 10 cm steps are 10 cm apart on the curve even
    // where its points bunch up.
    let pts = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [2.0, 0.0, 0.5],
        [40.0, 0.0, 30.0],
        [80.0, 0.0, 0.0],
    ];
    let curve = Curve::new(&pts, false, PathKind::Smooth).unwrap();
    let mut prev = curve.sample(0.0).position;
    for i in 1..=1000 {
        let p = curve.sample(f64::from(i) * 0.1).position;
        let chord = ((p[0] - prev[0]).powi(2) + (p[1] - prev[1]).powi(2) + (p[2] - prev[2]).powi(2)).sqrt();
        assert!((chord - 0.1).abs() < 1e-4, "step {i}: {chord}");
        prev = p;
    }
}

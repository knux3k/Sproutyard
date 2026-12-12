//! Mass properties of convex hulls, triangle meshes and compounds worked out with `+ - * /`
//! and `sqrt` only, so every platform gets the same bits (decision 0627, "Windows").
//!
//! Rapier's own path turns an inertia matrix into principal axes with a closed-form solver
//! that calls the C library's `acos` and `cos` (glamx `SymmetricEigen3`). Those are not
//! correctly rounded and differ between glibc and the Windows runtime by an ulp now and then,
//! which is enough to part two runs of a falling hull after one step. Cuboids, balls, capsules
//! and cylinders have diagonal inertia from formulas and never reach that solver, so they keep
//! Rapier's numbers; the shapes here get theirs from this file.
//!
//! Ownership: everything is on the stack (`Moments` is 13 `f64`s); the shape is borrowed.
//! Sums run in `f64` and in the shape's own triangle and part order, so they are reproducible.

// 3x3 matrix sums read as the formulas they come from when indexed by row and column.
#![allow(clippy::needless_range_loop)]

use rapier3d::glamx::glam;
use rapier3d::parry::mass_properties::MassProperties;
use rapier3d::prelude::{SharedShape, TypedShape};

/// Mass, first moment and second moment about the origin of a body of density 1, in the
/// shape's frame. Like a C struct of sums: adding two bodies adds the fields.
#[derive(Clone, Copy, Default)]
struct Moments {
    mass: f64,
    /// Sum of mass times position.
    first: [f64; 3],
    /// Integral of `x x^T dm` (row-major, symmetric).
    second: [[f64; 3]; 3],
}

impl Moments {
    fn add(&mut self, o: &Moments) {
        self.mass += o.mass;
        for i in 0..3 {
            self.first[i] += o.first[i];
            for j in 0..3 {
                self.second[i][j] += o.second[i][j];
            }
        }
    }
}

/// The mass properties of `shape` at `density`, or `None` when Rapier's own are already the
/// same on every platform (or the shape has no volume).
pub fn of(shape: &SharedShape, density: f32) -> Option<MassProperties> {
    let m = moments(shape)?;
    principal(&m, f64::from(density))
}

/// As [`of`], scaled to a total `mass` in kilograms.
pub fn with_mass(shape: &SharedShape, mass: f32) -> Option<MassProperties> {
    let m = moments(shape)?;
    if m.mass <= 0.0 {
        return None;
    }
    principal(&m, f64::from(mass) / m.mass)
}

/// The shape's moments at density 1, for the shapes Rapier would diagonalise with trig.
fn moments(shape: &SharedShape) -> Option<Moments> {
    match shape.as_typed_shape() {
        TypedShape::ConvexPolyhedron(p) => {
            let (v, i) = p.to_trimesh();
            Some(mesh(&v, &i))
        }
        TypedShape::TriMesh(t) => Some(mesh(t.vertices(), t.indices())),
        TypedShape::Compound(c) => {
            let mut sum = Moments::default();
            for (pose, part) in c.shapes() {
                let local = match moments(part) {
                    Some(m) => m,
                    None => from_rapier(&part.mass_properties(1.0)),
                };
                sum.add(&moved(&local, pose.rotation, pose.translation));
            }
            Some(sum)
        }
        _ => None,
    }
}

/// Moments of a closed triangle mesh: one tetrahedron per triangle with its apex at the
/// origin, signed by orientation (the method of Blow and Binstock, "How to find the inertia
/// tensor (or other mass properties) of a 3D solid body represented by a triangle mesh").
fn mesh(verts: &[glam::Vec3], tris: &[[u32; 3]]) -> Moments {
    // Second moment of the unit tetrahedron (0, e1, e2, e3) at density 1.
    const CANON: [[f64; 3]; 3] = [
        [1.0 / 60.0, 1.0 / 120.0, 1.0 / 120.0],
        [1.0 / 120.0, 1.0 / 60.0, 1.0 / 120.0],
        [1.0 / 120.0, 1.0 / 120.0, 1.0 / 60.0],
    ];
    let mut m = Moments::default();
    let at = |i: u32| {
        verts
            .get(i as usize)
            .map(|v| [f64::from(v.x), f64::from(v.y), f64::from(v.z)])
    };
    for t in tris {
        let (Some(a), Some(b), Some(c)) = (at(t[0]), at(t[1]), at(t[2])) else {
            continue;
        };
        // Columns a, b, c: the tetrahedron is this matrix applied to the unit one.
        let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        let vol = det / 6.0;
        m.mass += vol;
        for k in 0..3 {
            m.first[k] += vol * (a[k] + b[k] + c[k]) / 4.0;
        }
        let cols = [a, b, c];
        for i in 0..3 {
            for j in 0..3 {
                let mut s = 0.0;
                for p in 0..3 {
                    for q in 0..3 {
                        s += cols[p][i] * CANON[p][q] * cols[q][j];
                    }
                }
                m.second[i][j] += det * s;
            }
        }
    }
    m
}

/// Moments of a shape Rapier already solved exactly (diagonal inertia, a frame from a
/// formula): mass, centre and inertia turned back into sums.
fn from_rapier(mp: &MassProperties) -> Moments {
    let mass = f64::from(mp.mass());
    let c = mp.local_com;
    let com = [f64::from(c.x), f64::from(c.y), f64::from(c.z)];
    let i = mp.reconstruct_inertia_matrix();
    let im = [
        [
            f64::from(i.x_axis.x),
            f64::from(i.y_axis.x),
            f64::from(i.z_axis.x),
        ],
        [
            f64::from(i.x_axis.y),
            f64::from(i.y_axis.y),
            f64::from(i.z_axis.y),
        ],
        [
            f64::from(i.x_axis.z),
            f64::from(i.y_axis.z),
            f64::from(i.z_axis.z),
        ],
    ];
    // Inertia I = tr(C) Id - C about the centre, so C = tr(I)/2 Id - I.
    let half = (im[0][0] + im[1][1] + im[2][2]) / 2.0;
    let mut second = [[0.0; 3]; 3];
    for r in 0..3 {
        for k in 0..3 {
            let id = if r == k { half } else { 0.0 };
            second[r][k] = id - im[r][k] + mass * com[r] * com[k];
        }
    }
    Moments {
        mass,
        first: [mass * com[0], mass * com[1], mass * com[2]],
        second,
    }
}

/// `m` turned by `rot` and moved by `t`.
fn moved(m: &Moments, rot: glam::Quat, t: glam::Vec3) -> Moments {
    let r = glam::DMat3::from_quat(rot.as_dquat());
    let rm = [
        [r.x_axis.x, r.y_axis.x, r.z_axis.x],
        [r.x_axis.y, r.y_axis.y, r.z_axis.y],
        [r.x_axis.z, r.y_axis.z, r.z_axis.z],
    ];
    let t = [f64::from(t.x), f64::from(t.y), f64::from(t.z)];
    let mut first = [0.0; 3];
    for i in 0..3 {
        first[i] = (0..3).map(|k| rm[i][k] * m.first[k]).sum::<f64>() + m.mass * t[i];
    }
    // R S R^T, then the cross terms of the move: t f'^T + f' t^T + m t t^T with f' = R f.
    let mut second = [[0.0; 3]; 3];
    let rf: [f64; 3] = std::array::from_fn(|i| (0..3).map(|k| rm[i][k] * m.first[k]).sum());
    for i in 0..3 {
        for j in 0..3 {
            let mut s = 0.0;
            for p in 0..3 {
                for q in 0..3 {
                    s += rm[i][p] * m.second[p][q] * rm[j][q];
                }
            }
            second[i][j] = s + t[i] * rf[j] + rf[i] * t[j] + m.mass * t[i] * t[j];
        }
    }
    Moments {
        mass: m.mass,
        first,
        second,
    }
}

/// Principal axes of the moments at `density`, by Jacobi rotations (square roots only).
fn principal(m: &Moments, density: f64) -> Option<MassProperties> {
    if !(m.mass > 1e-12 && density > 0.0 && density.is_finite()) {
        return None;
    }
    let com: [f64; 3] = std::array::from_fn(|i| m.first[i] / m.mass);
    // Second moment about the centre, then the inertia tensor, both at density 1.
    let mut a = [[0.0; 3]; 3];
    let c: [[f64; 3]; 3] =
        std::array::from_fn(|i| std::array::from_fn(|j| m.second[i][j] - m.mass * com[i] * com[j]));
    let tr = c[0][0] + c[1][1] + c[2][2];
    for i in 0..3 {
        for j in 0..3 {
            a[i][j] = (if i == j { tr } else { 0.0 }) - c[i][j];
        }
    }
    let (vals, vecs) = jacobi(a);
    let mut v = vecs;
    // A right-handed frame, so it is a rotation.
    let det = v[0][0] * (v[1][1] * v[2][2] - v[1][2] * v[2][1])
        - v[0][1] * (v[1][0] * v[2][2] - v[1][2] * v[2][0])
        + v[0][2] * (v[1][0] * v[2][1] - v[1][1] * v[2][0]);
    if det < 0.0 {
        for row in &mut v {
            row[2] = -row[2];
        }
    }
    let frame = glam::DMat3::from_cols(
        glam::DVec3::new(v[0][0], v[1][0], v[2][0]),
        glam::DVec3::new(v[0][1], v[1][1], v[2][1]),
        glam::DVec3::new(v[0][2], v[1][2], v[2][2]),
    );
    let rot = glam::DQuat::from_mat3(&frame).normalize().as_quat();
    let mass = m.mass * density;
    let principal = glam::Vec3::new(
        (vals[0] * density).max(0.0) as f32,
        (vals[1] * density).max(0.0) as f32,
        (vals[2] * density).max(0.0) as f32,
    );
    let local_com = glam::Vec3::new(com[0] as f32, com[1] as f32, com[2] as f32);
    if !(mass.is_finite() && principal.is_finite() && local_com.is_finite() && rot.is_finite()) {
        return None;
    }
    Some(MassProperties::with_principal_inertia_frame(
        local_com,
        mass as f32,
        principal,
        rot,
    ))
}

/// Eigenvalues and eigenvectors (as columns) of a symmetric 3x3 matrix by cyclic Jacobi
/// sweeps. A fixed sweep limit and order keep the result the same everywhere.
fn jacobi(mut a: [[f64; 3]; 3]) -> ([f64; 3], [[f64; 3]; 3]) {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..32 {
        let off = a[0][1] * a[0][1] + a[0][2] * a[0][2] + a[1][2] * a[1][2];
        let diag = a[0][0] * a[0][0] + a[1][1] * a[1][1] + a[2][2] * a[2][2];
        if off <= diag * 1e-30 {
            break;
        }
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q] == 0.0 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            // A' = J^T A J with J the rotation in the (p, q) plane.
            for k in 0..3 {
                let akp = a[k][p];
                let akq = a[k][q];
                a[k][p] = c * akp - s * akq;
                a[k][q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let apk = a[p][k];
                let aqk = a[q][k];
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for row in &mut v {
                let vp = row[p];
                let vq = row[q];
                row[p] = c * vp - s * vq;
                row[q] = s * vp + c * vq;
            }
        }
    }
    ([a[0][0], a[1][1], a[2][2]], v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rapier3d::prelude::{Pose, Vector};

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-4 * a.abs().max(b.abs()).max(1e-3)
    }

    #[test]
    fn a_box_hull_matches_the_box() {
        let h = [0.5f32, 1.0, 1.5];
        let mut pts = Vec::new();
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    pts.push(Vector::new(sx * h[0], sy * h[1], sz * h[2]));
                }
            }
        }
        let hull = SharedShape::convex_hull(&pts).unwrap();
        let ours = of(&hull, 2.0).unwrap();
        let cube = SharedShape::cuboid(h[0], h[1], h[2]).mass_properties(2.0);
        assert!(close(ours.mass(), cube.mass()), "{} {}", ours.mass(), cube.mass());
        let mut a = ours.principal_inertia().to_array();
        let mut b = cube.principal_inertia().to_array();
        a.sort_by(f32::total_cmp);
        b.sort_by(f32::total_cmp);
        for k in 0..3 {
            assert!(close(a[k], b[k]), "{a:?} {b:?}");
        }
        assert!(ours.local_com.length() < 1e-5);
    }

    #[test]
    fn a_turned_slab_in_a_compound_matches_rapier_up_to_rounding() {
        let slab = SharedShape::cuboid(2.0, 0.1, 0.5);
        let parts = vec![
            (
                Pose::new(Vector::new(1.0, 0.5, 0.0), Vector::new(0.0, 0.0, 0.4)),
                slab.clone(),
            ),
            (
                Pose::new(Vector::new(-1.0, 0.0, 0.3), Vector::ZERO),
                SharedShape::ball(0.4),
            ),
        ];
        let c = SharedShape::compound(parts);
        let ours = of(&c, 3.0).unwrap();
        let theirs = c.mass_properties(3.0);
        assert!(close(ours.mass(), theirs.mass()));
        assert!((ours.local_com - theirs.local_com).length() < 1e-4);
        // Same inertia matrix, whatever axes each picked.
        let a = ours.reconstruct_inertia_matrix();
        let b = theirs.reconstruct_inertia_matrix();
        for (x, y) in a.to_cols_array().iter().zip(b.to_cols_array()) {
            assert!(
                (x - y).abs() < 1e-3 * b.abs().to_cols_array().iter().cloned().fold(0.0, f32::max),
                "{a:?} {b:?}"
            );
        }
    }

    #[test]
    fn plain_shapes_keep_rapiers_numbers() {
        assert!(of(&SharedShape::cuboid(1.0, 1.0, 1.0), 1.0).is_none());
        assert!(of(&SharedShape::ball(1.0), 1.0).is_none());
    }
}

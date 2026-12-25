//! Vertices with normals from the true surface: smooth where faces meet smoothly, split at
//! real edges.
//!
//! A solid's mesh shares one vertex per point across all its faces, which keeps it closed.
//! For drawing, the triangle corners at a point are split into groups whose surface normals lie
//! within the smoothing angle of the group's first corner; each group is one vertex with the
//! mean of its corners' normals. Faces that meet smoothly share vertices, a real edge splits
//! them, and a fan of corners round a cone's apex splits where it turns too far. Corners are
//! taken in triangle order and vertices numbered in that order, so the output is the same
//! every run.

use crate::mesh::LocalMesh;
use crate::model::{P3, add, dot, unit};

/// A drawable mesh in the solid's own coordinates.
#[derive(Clone)]
pub struct Shaded {
    pub positions: Vec<P3>,
    pub normals: Vec<P3>,
    pub triangles: Vec<[u32; 3]>,
}

/// One group of corners at a point: the first corner's normal, the sum of all, and the vertex
/// it became.
struct Group {
    first: P3,
    sum: P3,
}

/// Splits `m`'s shared points where corner normals differ by more than the smoothing angle
/// (`smooth_cos` is its cosine).
pub fn shade(m: &LocalMesh, smooth_cos: f64) -> Shaded {
    // Pass 1: the group of every corner, and the groups of every point.
    let mut groups: Vec<Vec<Group>> = (0..m.positions.len()).map(|_| Vec::new()).collect();
    let mut corner_group: Vec<[u32; 3]> = Vec::with_capacity(m.triangles.len());
    for (t, n) in m.triangles.iter().zip(&m.corner_normals) {
        let mut g = [0u32; 3];
        for k in 0..3 {
            let list = &mut groups[t[k] as usize];
            let found = list.iter().position(|grp| dot(grp.first, n[k]) >= smooth_cos);
            g[k] = match found {
                Some(i) => {
                    list[i].sum = add(list[i].sum, n[k]);
                    i as u32
                }
                None => {
                    list.push(Group {
                        first: n[k],
                        sum: n[k],
                    });
                    (list.len() - 1) as u32
                }
            };
        }
        corner_group.push(g);
    }
    // Pass 2: one vertex per group, numbered as triangles first reach it.
    let mut index: Vec<Vec<Option<u32>>> = groups.iter().map(|g| vec![None; g.len()]).collect();
    let mut out = Shaded {
        positions: Vec::new(),
        normals: Vec::new(),
        triangles: Vec::with_capacity(m.triangles.len()),
    };
    for (t, g) in m.triangles.iter().zip(&corner_group) {
        let mut tri = [0u32; 3];
        for k in 0..3 {
            let (p, gi) = (t[k] as usize, g[k] as usize);
            tri[k] = *index[p][gi].get_or_insert_with(|| {
                let grp = &groups[p][gi];
                out.positions.push(m.positions[p]);
                out.normals.push(unit(grp.sum).unwrap_or(grp.first));
                (out.positions.len() - 1) as u32
            });
        }
        out.triangles.push(tri);
    }
    out
}

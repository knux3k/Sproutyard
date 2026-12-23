//! One B-rep solid as a closed, oriented triangle mesh.

use std::collections::{HashMap, HashSet};

use super::edges::discretize_edge;
use super::face::{FaceMesh, VRef, clip_ears, tessellate};
use crate::fxhash::FxMap;
use crate::geom::Surface;
use crate::geom::bounds::has_spline;
use crate::model::{Brep, Face, Loop, P3, cross, dot, norm, sub};
use crate::{Error, Options};

type Polylines = HashMap<u64, Vec<P3>>;

/// Times the samples of an edge are made finer (each halving the chord tolerance) when its
/// polyline crosses another in a face's parameter space.
const MAX_EDGE_REFINEMENTS: u32 = 8;

/// Vertex identity across the faces of a solid: edge end points are the B-rep's vertices.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Vertex(u64),
    EdgeSample(u64, usize),
    Inner(usize, usize),
}

/// Cosine of the angle past which a corner's surface normal is taken to be a singular point's.
const SINGULAR_COS: f64 = 0.5;

/// Mesh in the solid's own coordinates.
pub struct LocalMesh {
    pub positions: Vec<P3>,
    pub triangles: Vec<[u32; 3]>,
    /// Outward unit normal of the true surface at each corner of `triangles`.
    pub corner_normals: Vec<[P3; 3]>,
}

/// Meshes every face of `b`; `solid` is the index reported in errors. `budget` is the number of
/// triangles still allowed.
pub fn mesh_brep(b: &Brep, o: &Options, solid: usize, budget: Option<usize>) -> Result<LocalMesh, Error> {
    let (polys, meshes) = mesh_faces(b, o)?;
    let joined = joined_vertices(b);
    let vertex = |v: u64| joined.get(&v).copied().unwrap_or(v);
    let mut index: FxMap<Key, u32> = FxMap::default();
    let mut positions: Vec<P3> = Vec::new();
    let mut triangles = Vec::new();
    let mut corner_normals = Vec::new();
    let mut face_no = 0;
    let mut meshes = meshes.into_iter();
    for shell in &b.shells {
        let mut shell_tris = Vec::new();
        let mut shell_normals = Vec::new();
        for fm in meshes.by_ref().take(shell.faces.len()) {
            let mut id = |r: VRef| -> u32 {
                let (key, p) = match r {
                    VRef::Edge { edge, i } => {
                        let e = &b.edges[&edge];
                        let last = polys[&edge].len() - 1;
                        let key = match i {
                            0 => Key::Vertex(vertex(e.start_vertex)),
                            i if i == last => Key::Vertex(vertex(e.end_vertex)),
                            i => Key::EdgeSample(edge, i),
                        };
                        (key, polys[&edge][i])
                    }
                    VRef::Inner(i) => (Key::Inner(face_no, i), fm.inner[i]),
                };
                *index.entry(key).or_insert_with(|| {
                    positions.push(p);
                    (positions.len() - 1) as u32
                })
            };
            for (k, t) in fm.tris.iter().enumerate() {
                let [a, b, c] = t.map(&mut id);
                if a != b && b != c && a != c {
                    shell_tris.push(if shell.reversed { [a, c, b] } else { [a, b, c] });
                    // A face cut into ears lies on a plane: its triangles' own normal is the
                    // surface's (filled in once positions are known, below).
                    let n = fm.normals.get(k).copied().unwrap_or([[f64::NAN; 3]; 3]);
                    shell_normals.push(if shell.reversed {
                        let flip = |v: P3| [-v[0], -v[1], -v[2]];
                        [flip(n[0]), flip(n[2]), flip(n[1])]
                    } else {
                        n
                    });
                }
            }
            face_no += 1;
            if let Some(limit) = budget
                && triangles.len() + shell_tris.len() > limit
            {
                return Err(Error::TriangleLimit {
                    count: triangles.len() + shell_tris.len(),
                    limit,
                });
            }
        }
        let v = super::check::signed_volume(&positions, &shell_tris);
        let wrong_sign = if shell.void { v >= 0.0 } else { v <= 0.0 };
        if !super::check::closed_oriented(&shell_tris) || wrong_sign {
            return Err(Error::NotWatertight { solid });
        }
        triangles.extend(shell_tris);
        corner_normals.extend(shell_normals);
    }
    // Points that coincide (pinched or collapsed surfaces) are joined and the triangles left
    // without area dropped; the mesh stays closed (see `clean`).
    let (triangles, mut corner_normals): (Vec<[u32; 3]>, Vec<[P3; 3]>) =
        super::clean::clean(&positions, &triangles)
            .into_iter()
            .map(|(t, k)| (t, corner_normals[k]))
            .unzip();
    let mut triangles = triangles;
    super::clean::unfold(&positions, &mut triangles, &mut corner_normals);
    for (t, n) in triangles.iter().zip(corner_normals.iter_mut()) {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        let Some(flat) = crate::model::unit(cross(sub(b, a), sub(c, a))) else {
            if n[0][0].is_nan() {
                *n = [[0.0, 0.0, 1.0]; 3];
            }
            continue;
        };
        if n[0][0].is_nan() {
            *n = [flat; 3];
            continue;
        }
        // At a singular point of a surface (the corner of a blend patch, a collapsed B-spline
        // edge) its normal is taken from a point beside it and can point anywhere. Away from
        // such points a triangle within the tolerances faces within the angle tolerance of the
        // true surface, so a corner normal more than 60 degrees from its triangle is that case:
        // the triangle's own normal stands in for it.
        for corner in n.iter_mut() {
            if dot(*corner, flat) < SINGULAR_COS {
                *corner = flat;
            }
        }
    }
    Ok(LocalMesh {
        positions,
        triangles,
        corner_normals,
    })
}

/// Edges of spline faces. Such a face's certified bound includes its boundary chords, which the
/// face cannot refine: their edges leave it half the deflection.
fn spline_edges(b: &Brep) -> HashSet<u64> {
    b.shells
        .iter()
        .flat_map(|s| &s.faces)
        .filter(|f| has_spline(&f.surface))
        .flat_map(|f| &f.loops)
        .filter_map(|(l, _)| match l {
            Loop::Edges(list) => Some(list.iter().map(|&(e, _)| e)),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Sampling options of an edge, `level` times made finer.
fn edge_options(o: &Options, on_spline: bool, level: u32) -> Options {
    let share = if on_spline { 2. } else { 1. };
    Options {
        linear_deflection: o.linear_deflection / (share * f64::from(1u32 << level)),
        ..o.clone()
    }
}

/// The polyline of every edge of `b`, sampled as its faces need.
pub fn edge_polylines(b: &Brep, o: &Options) -> Result<Polylines, Error> {
    let spline = spline_edges(b);
    b.edges
        .iter()
        .map(|(&id, e)| Ok((id, discretize_edge(e, &edge_options(o, spline.contains(&id), 0))?)))
        .collect()
}

/// Edge polylines and the mesh of every face, in shell order. Edges sampled to the tolerances
/// can still cross in a face's parameter space where two curves run closer than the tolerance
/// (a wall thinner than it, a face narrower than it): such edges are sampled again, finer, and
/// the faces using them meshed again.
fn mesh_faces(b: &Brep, o: &Options) -> Result<(Polylines, Vec<FaceMesh>), Error> {
    let faces: Vec<&Face> = b.shells.iter().flat_map(|s| &s.faces).collect();
    let spline = spline_edges(b);
    let mut polys = edge_polylines(b, o)?;
    let mut meshes: Vec<Option<FaceMesh>> = vec![None; faces.len()];
    let mut refinements: HashMap<u64, u32> = HashMap::new();
    // Faces before `next` are meshed.
    let mut next = 0;
    while let Some(k) = (next..faces.len()).find(|&k| meshes[k].is_none()) {
        next = k;
        let (error, crossing) = match tessellate(faces[k], &polys, o) {
            Ok(fm) => {
                meshes[k] = Some(fm);
                continue;
            }
            Err(failure) => failure,
        };
        if crossing.is_empty() {
            return Err(error);
        }
        // Curves that cross within the tolerance stay crossed however fine their samples; on a
        // plane the loop is cut into ears instead.
        let spent = crossing
            .iter()
            .any(|id| refinements.get(id).is_some_and(|&n| n >= MAX_EDGE_REFINEMENTS));
        if spent {
            if !matches!(faces[k].surface, Surface::Plane(_)) {
                return Err(error);
            }
            meshes[k] = Some(clip_ears(faces[k], &polys, o)?);
            continue;
        }
        for &id in &crossing {
            let level = refinements.entry(id).or_default();
            *level += 1;
            polys.insert(
                id,
                discretize_edge(&b.edges[&id], &edge_options(o, spline.contains(&id), *level))?,
            );
        }
        for (j, f) in faces.iter().enumerate() {
            let uses = f.loops.iter().any(|(l, _)| match l {
                Loop::Edges(list) => list.iter().any(|(e, _)| crossing.contains(e)),
                _ => false,
            });
            if uses {
                meshes[j] = None;
                next = next.min(j);
            }
        }
    }
    Ok((polys, meshes.into_iter().flatten().collect()))
}

/// Vertices joined by a zero-length edge (a sliver face's), each mapped to the smallest id of
/// its group: they are one point, so one mesh vertex.
fn joined_vertices(b: &Brep) -> HashMap<u64, u64> {
    let mut parent: HashMap<u64, u64> = HashMap::new();
    let root = |parent: &HashMap<u64, u64>, mut v: u64| {
        while let Some(&p) = parent.get(&v) {
            v = p;
        }
        v
    };
    for e in b.edges.values() {
        let zero = norm(sub(e.start, e.end)) <= 1e-9 * (1.0 + norm(e.start));
        if zero && e.start_vertex != e.end_vertex {
            let (x, y) = (root(&parent, e.start_vertex), root(&parent, e.end_vertex));
            if x != y {
                parent.insert(x.max(y), x.min(y));
            }
        }
    }
    let ids: Vec<u64> = parent.keys().copied().collect();
    ids.into_iter().map(|v| (v, root(&parent, v))).collect()
}

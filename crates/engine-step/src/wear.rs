//! Baked wear (AST-21, decision 0797): four numbers per vertex, from 0 to 1, that a game's
//! shaders read as the vertex colour.
//!
//! - red, open air: the share of fixed directions (cosine weighted, over the half facing out)
//!   in which nothing of the model stands; a face shut inside reads 0, an open roof near 1.
//! - green, one tone per part, from its path: no two planks the same.
//! - blue, sources and ground: 1 at a source falling to 0 at its reach, and 1 on the ground
//!   falling to 0 at the ground reach; the larger counts.
//! - alpha, worn edges: on a hard edge that turns outward (convex), by how sharp it is, times
//!   the open air there; 0 elsewhere.
//!
//! Every number is the same on every machine: directions are a fixed table, hashing is
//! integer, and the arithmetic is the four IEEE operations and `sqrt`.
//!
//! Ownership, for readers from C: [`wear`] builds one triangle tree over the whole model (a
//! `Vec` of nodes and a `Vec` of triangles, freed at its end) and returns one `Vec` of colours
//! per part, in the parts' order.

use crate::CadPart;
use crate::grain::{path_hash, unit};

/// A point that wears what is near it (a hearth's soot, a doorstep's mud).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source {
    /// Where, in the file's layout, millimetres.
    pub at_mm: [f64; 3],
    /// How far it reaches, millimetres.
    pub reach_mm: f64,
}

/// What a bake is asked for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WearSettings {
    pub sources: Vec<Source>,
    /// Up in the file's layout (unit length); the ground is the model's lowest point along it.
    pub up: [f64; 3],
    /// How far above the ground blue reaches, millimetres; 0 for none.
    pub ground_reach_mm: f64,
}

/// Directions over the whole sphere, near-even (a spiral of 64 points), unit length: written
/// out so no platform's sine is involved.
const DIRECTIONS: usize = 64;

fn directions() -> [[f32; 3]; DIRECTIONS] {
    // Golden-angle spiral, its sines and cosines by rotation: each step turns by the golden
    // angle with a fixed rotation matrix, using only multiplications and additions.
    const COS_G: f64 = -0.737_368_878_078_319_6;
    const SIN_G: f64 = 0.675_490_294_261_523_6;
    let mut out = [[0.0f32; 3]; DIRECTIONS];
    let (mut c, mut s) = (1.0f64, 0.0f64);
    for (i, d) in out.iter_mut().enumerate() {
        let z = 1.0 - (2.0 * i as f64 + 1.0) / DIRECTIONS as f64;
        let r = (1.0 - z * z).sqrt();
        *d = [(r * c) as f32, (r * s) as f32, z as f32];
        (c, s) = (c * COS_G - s * SIN_G, s * COS_G + c * SIN_G);
    }
    out
}

/// Colours of one part: its finest mesh's, then each coarser level's.
pub type PartWear = Vec<Vec<[f32; 4]>>;

/// The wear colours of every vertex of every part of `parts`, which are placed by their
/// frames in one model, for each part's finest mesh and its levels. Levels are baked against
/// the finest meshes, so a far level wears as the near one does.
pub fn wear(parts: &[CadPart], settings: &WearSettings) -> Vec<PartWear> {
    let finest: Vec<Placed> = parts
        .iter()
        .map(|p| Placed::of(p, &p.positions, &p.normals, &p.indices))
        .collect();
    let tree = Tree::new(&finest);
    // Every mesh to colour, part by part, finest first.
    let placed: Vec<(usize, Placed)> = parts
        .iter()
        .enumerate()
        .flat_map(|(k, p)| {
            std::iter::once(Placed::of(p, &p.positions, &p.normals, &p.indices))
                .chain(
                    p.levels
                        .iter()
                        .map(|l| Placed::of(p, &l.positions, &l.normals, &l.indices)),
                )
                .map(move |m| (k, m))
        })
        .collect();
    let dirs = directions();
    let up = settings.up.map(|v| v as f32);
    let ground = finest
        .iter()
        .flat_map(|p| p.positions.iter())
        .map(|p| dot(*p, up))
        .fold(f32::INFINITY, f32::min);
    // Rays start this far off the surface, so a face does not hide itself.
    let lift = (tree.size * 1e-5).max(1e-3);
    let points: Vec<([f32; 3], [f32; 3])> = placed
        .iter()
        .flat_map(|(_, p)| p.positions.iter().copied().zip(p.normals.iter().copied()))
        .collect();
    let mut air = open_air_all(&tree, &dirs, &points, lift).into_iter();
    let mut out: Vec<PartWear> = parts
        .iter()
        .map(|p| Vec::with_capacity(1 + p.levels.len()))
        .collect();
    for (k, part) in &placed {
        let tone = unit(path_hash(&parts[*k].path));
        let open: Vec<f32> = air.by_ref().take(part.positions.len()).collect();
        let edges = worn_edges(part, &open);
        let colours = part
            .positions
            .iter()
            .zip(open.iter().zip(edges))
            .map(|(p, (&air, edge))| {
                let near = nearness(*p, settings, up, ground);
                [air, tone, near, edge]
            })
            .collect();
        if let Some(slot) = out.get_mut(*k) {
            slot.push(colours);
        }
    }
    out
}

/// A part's vertices and normals in the model, millimetres.
struct Placed<'a> {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    /// Borrowed from the part: the triangles are the same in the model's space.
    indices: &'a [u32],
}

impl<'a> Placed<'a> {
    fn of(part: &CadPart, positions: &[[f32; 3]], normals: &[[f32; 3]], indices: &'a [u32]) -> Self {
        let m = part.frame.map(|r| r.map(|v| v as f32));
        let at = |p: &[f32; 3]| [0, 1, 2].map(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3]);
        // A frame is a turn (and maybe a mirror) with no scale, so normals turn the same way.
        let turn =
            |n: &[f32; 3]| normalize([0, 1, 2].map(|i| m[i][0] * n[0] + m[i][1] * n[1] + m[i][2] * n[2]));
        Self {
            positions: positions.iter().map(at).collect(),
            normals: normals.iter().map(turn).collect(),
            indices,
        }
    }
}

/// Open air at every point, on up to 8 threads. A point reads only the shared tree, so the
/// split cannot change a bit of the result; one thread took about three times as long on a
/// building of 170,000 triangles.
fn open_air_all(
    tree: &Tree,
    dirs: &[[f32; 3]; DIRECTIONS],
    points: &[([f32; 3], [f32; 3])],
    lift: f32,
) -> Vec<f32> {
    let one = |&(p, n): &([f32; 3], [f32; 3])| open_air(tree, dirs, p, n, lift);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    if threads < 2 || points.len() < 4096 {
        return points.iter().map(one).collect();
    }
    let chunk = points.len().div_ceil(threads);
    std::thread::scope(|scope| {
        // A chunk whose thread cannot be started (no memory or handles left) is made here.
        let parts: Vec<_> = points
            .chunks(chunk)
            .map(|part| {
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || part.iter().map(one).collect::<Vec<_>>())
                    .map_err(|_| part)
            })
            .collect();
        let mut out = Vec::with_capacity(points.len());
        for part in parts {
            match part {
                Ok(handle) => match handle.join() {
                    Ok(f) => out.extend(f),
                    // A panic in a worker is a bug in the bake: raise it here, as one thread
                    // would.
                    Err(panic) => std::panic::resume_unwind(panic),
                },
                Err(part) => out.extend(part.iter().map(one)),
            }
        }
        out
    })
}

fn open_air(tree: &Tree, dirs: &[[f32; 3]; DIRECTIONS], p: [f32; 3], n: [f32; 3], lift: f32) -> f32 {
    let from = add(p, scale(n, lift));
    let (mut seen, mut total) = (0.0f32, 0.0f32);
    for d in dirs {
        let w = dot(*d, n);
        if w <= 0.0 {
            continue;
        }
        total += w;
        if !tree.blocked(from, *d) {
            seen += w;
        }
    }
    if total > 0.0 { seen / total } else { 0.0 }
}

fn nearness(p: [f32; 3], s: &WearSettings, up: [f32; 3], ground: f32) -> f32 {
    let mut near = 0.0f32;
    for src in &s.sources {
        if src.reach_mm > 0.0 {
            let d = length(sub(p, src.at_mm.map(|v| v as f32)));
            near = near.max(1.0 - d / src.reach_mm as f32);
        }
    }
    if s.ground_reach_mm > 0.0 {
        near = near.max(1.0 - (dot(p, up) - ground) / s.ground_reach_mm as f32);
    }
    near.clamp(0.0, 1.0)
}

/// Normals meeting at a hard edge differ by more than this (cosine of 20 degrees).
const HARD: f32 = 0.94;

/// Per vertex: on a hard edge that turns outward, `1 - cos` of the angle between its faces,
/// doubled and capped at 1 (a right angle is 1), times the open air there.
fn worn_edges(part: &Placed, open: &[f32]) -> Vec<f32> {
    // One triangle's centre per vertex: which side of a face the other face lies on.
    let mut centre: Vec<Option<[f32; 3]>> = vec![None; part.positions.len()];
    for t in part.indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| part.positions.get(i as usize).copied().unwrap_or_default());
        let mid = scale(add(add(a, b), c), 1.0 / 3.0);
        for &i in t {
            if let Some(slot @ None) = centre.get_mut(i as usize) {
                *slot = Some(mid);
            }
        }
    }
    // Vertices at the same point, by their bits (the mesher splits a hard edge's vertices, so
    // they share a position exactly).
    let mut order: Vec<usize> = (0..part.positions.len()).collect();
    let key = |i: usize| part.positions[i].map(f32::to_bits);
    order.sort_unstable_by_key(|&i| (key(i), i));
    let mut out = vec![0.0f32; part.positions.len()];
    let mut start = 0;
    while start < order.len() {
        let mut end = start + 1;
        while end < order.len() && key(order[end]) == key(order[start]) {
            end += 1;
        }
        for &a in &order[start..end] {
            let na = part.normals.get(a).copied().unwrap_or_default();
            for &b in &order[start..end] {
                let nb = part.normals.get(b).copied().unwrap_or_default();
                let c = dot(na, nb);
                // Convex: the other face's middle lies behind this face's plane.
                let behind = centre[b].is_some_and(|m| dot(na, sub(m, part.positions[a])) < 0.0);
                if c < HARD && behind {
                    out[a] = out[a].max(((1.0 - c) * 2.0).min(1.0));
                }
            }
            out[a] *= open.get(a).copied().unwrap_or(0.0);
        }
        start = end;
    }
    out
}

/// A bounding volume tree over every triangle of the model: nodes hold a box and either two
/// children or a run of triangles.
struct Tree {
    nodes: Vec<Node>,
    tris: Vec<[[f32; 3]; 3]>,
    /// The model's largest extent, millimetres.
    size: f32,
}

struct Node {
    lo: [f32; 3],
    hi: [f32; 3],
    /// Children (`left`, `left + 1`) when `count` is 0, else the first of `count` triangles.
    first: u32,
    count: u32,
}

const LEAF: usize = 4;

impl Tree {
    fn new(parts: &[Placed]) -> Self {
        let mut tris = Vec::new();
        for p in parts {
            for t in p.indices.as_chunks::<3>().0 {
                let v = t.map(|i| p.positions.get(i as usize).copied().unwrap_or_default());
                tris.push(v);
            }
        }
        let mut tree = Self {
            nodes: Vec::with_capacity(tris.len() / LEAF * 2 + 1),
            tris,
            size: 0.0,
        };
        let n = tree.tris.len();
        tree.nodes.push(Node {
            lo: [0.0; 3],
            hi: [0.0; 3],
            first: 0,
            count: 0,
        });
        tree.split(0, 0, n);
        if let Some(root) = tree.nodes.first() {
            tree.size = (0..3).map(|i| root.hi[i] - root.lo[i]).fold(0.0, f32::max);
        }
        tree
    }

    /// Makes node `at` over triangles `from..to`, splitting at the middle of its longest side
    /// by triangle centres (a stable sort, so the tree is the same on every run).
    fn split(&mut self, at: usize, from: usize, to: usize) {
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for t in &self.tris[from..to] {
            for v in t {
                for i in 0..3 {
                    lo[i] = lo[i].min(v[i]);
                    hi[i] = hi[i].max(v[i]);
                }
            }
        }
        self.nodes[at].lo = lo;
        self.nodes[at].hi = hi;
        if to - from <= LEAF {
            self.nodes[at].first = from as u32;
            self.nodes[at].count = (to - from) as u32;
            return;
        }
        let axis = (0..3)
            .max_by(|&a, &b| (hi[a] - lo[a]).total_cmp(&(hi[b] - lo[b])))
            .unwrap_or(0);
        let mid = |t: &[[f32; 3]; 3]| t[0][axis] + t[1][axis] + t[2][axis];
        self.tris[from..to].sort_by(|a, b| mid(a).total_cmp(&mid(b)));
        let half = from + (to - from) / 2;
        let left = self.nodes.len();
        for _ in 0..2 {
            self.nodes.push(Node {
                lo: [0.0; 3],
                hi: [0.0; 3],
                first: 0,
                count: 0,
            });
        }
        self.nodes[at].first = left as u32;
        self.split(left, from, half);
        self.split(left + 1, half, to);
    }

    /// Whether anything of the model lies along the ray from `o` toward `d` (unit length).
    fn blocked(&self, o: [f32; 3], d: [f32; 3]) -> bool {
        let inv = d.map(|v| if v == 0.0 { f32::INFINITY } else { 1.0 / v });
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let Some(node) = self.nodes.get(stack[top] as usize) else {
                continue;
            };
            if !hits_box(o, inv, node.lo, node.hi) {
                continue;
            }
            if node.count > 0 {
                let run = node.first as usize..(node.first + node.count) as usize;
                if self.tris[run].iter().any(|t| hits_triangle(o, d, t)) {
                    return true;
                }
            } else if top + 2 <= stack.len() {
                stack[top] = node.first;
                stack[top + 1] = node.first + 1;
                top += 2;
            }
        }
        false
    }
}

fn hits_box(o: [f32; 3], inv: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> bool {
    let (mut near, mut far) = (0.0f32, f32::INFINITY);
    for i in 0..3 {
        let (a, b) = ((lo[i] - o[i]) * inv[i], (hi[i] - o[i]) * inv[i]);
        // A ray along a box's face gives NaN (0 times infinity): that side does not limit it.
        let (a, b) = (
            if a.is_nan() { 0.0 } else { a },
            if b.is_nan() { f32::INFINITY } else { b },
        );
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    near <= far
}

/// Möller–Trumbore, both faces, hits in front of the origin only.
fn hits_triangle(o: [f32; 3], d: [f32; 3], t: &[[f32; 3]; 3]) -> bool {
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return false;
    }
    let inv = 1.0 / det;
    let s = sub(o, t[0]);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    dot(e2, q) * inv > 0.0
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}
fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = length(a);
    if l > 0.0 { scale(a, 1.0 / l) } else { a }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_directions_cover_the_sphere_evenly() {
        let d = directions();
        for v in &d {
            assert!((length(*v) - 1.0).abs() < 1e-5);
        }
        // Their sum is near zero: no side favoured.
        let sum = d.iter().fold([0.0; 3], |s, v| add(s, *v));
        assert!(length(sum) < 0.5, "{sum:?}");
        // Up and down halves alike.
        let up = d.iter().filter(|v| v[2] > 0.0).count();
        assert_eq!(up, DIRECTIONS / 2);
    }

    /// The threaded bake gives the same bits as one thread.
    #[test]
    fn threads_do_not_change_open_air() {
        // A floor of 2 by 2 squares and a wall standing on it.
        let quad = |a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]| [[a, b, c], [a, c, d]];
        let mut tris = Vec::new();
        tris.extend(quad([0.0; 3], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]));
        tris.extend(quad(
            [1.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [1.0, 2.0, 2.0],
            [1.0, 0.0, 2.0],
        ));
        let placed = Placed {
            positions: tris.iter().flatten().copied().collect(),
            normals: vec![[0.0, 0.0, 1.0]; 12],
            indices: &(0..12).collect::<Vec<u32>>(),
        };
        let tree = Tree::new(std::slice::from_ref(&placed));
        let dirs = directions();
        let points: Vec<([f32; 3], [f32; 3])> = (0..5000)
            .map(|i| {
                (
                    [(i % 100) as f32 * 0.02, (i / 100) as f32 * 0.04, 0.0],
                    [0.0, 0.0, 1.0],
                )
            })
            .collect();
        let serial: Vec<f32> = points
            .iter()
            .map(|&(p, n)| open_air(&tree, &dirs, p, n, 1e-3))
            .collect();
        let threaded = open_air_all(&tree, &dirs, &points, 1e-3);
        assert_eq!(
            serial.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            threaded.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
        // The wall shades the floor beside it: open air there is about half.
        assert!(
            serial[48] < 0.75 && serial[0] > serial[48],
            "{} {}",
            serial[0],
            serial[48]
        );
    }
}

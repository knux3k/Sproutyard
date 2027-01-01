//! A part library (package ANI-14, decision 0833): skinned meshes, each the variant of one
//! place on a body surface, welded to that place's edge so a body built from any choice of
//! parts has no gap and no seam.
//!
//! Ownership: [`weld`] borrows the surface and the part and returns a new welded mesh; the
//! inputs are never changed. [`PartLibrary`] owns every welded mesh and the surface pieces.
//!
//! The weld: a part's open edges (edges of one triangle only, after joining vertices that
//! share a position) must lie on its place's open edge on the surface, within a tolerance.
//! Each of those vertices takes the surface's position, normal and skin weights there, so the
//! two meshes skin and shade identically along the join; vertices within `band` of the join
//! blend from the surface's weights into the part's own, so the part bends as the surface does
//! next to it.

use crate::MeshData;

/// Most places in one library (a group's smaller places count).
pub const MAX_PLACES: usize = 512;
/// Most variants of one place.
pub const MAX_VARIANTS: usize = 255;
/// The variant name of a cap: closes its place with no part. A place with several caps adds an
/// ending to it, as `none_a` ([`is_cap`]).
pub const CAP: &str = "none";

/// Whether variant `name` is a cap: `none`, or `none_` and anything. A cap draws at mid
/// whatever its size, since the surface in its stead would show the limb it ends.
pub fn is_cap(name: &str) -> bool {
    name.strip_prefix(CAP)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
}
/// A body's byte for a place that draws nothing: a limb cut off above it, a chain the body
/// lacks (decision 0847). Worn parts over it are not drawn either.
pub const NOTHING: u8 = 255;
/// The worn layers over a place, inner first.
pub const LAYERS: [&str; 2] = ["under", "over"];

/// How a weld is made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeldSettings {
    /// Farthest a part's open-edge vertex may be from its place's edge, in model units.
    pub tolerance: f32,
    /// Distance from the join over which skin weights blend into the part's own.
    pub band: f32,
    /// Least distance a worn part sits outside the surface under it.
    pub clearance: f32,
    /// A variant whose longest side is at least this draws at mid as a reduced mesh; a smaller
    /// one leaves its place's surface to stand for it there (decision 0835).
    pub large: f32,
}

impl Default for WeldSettings {
    fn default() -> Self {
        Self {
            tolerance: 0.002,
            band: 0.03,
            clearance: 0.0005,
            large: 0.1,
        }
    }
}

/// What a weld did.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeldReport {
    /// Vertices moved onto the surface's edge.
    pub edge_vertices: u32,
    /// Vertices whose weights were blended.
    pub band_vertices: u32,
    /// Largest distance a vertex was moved (before the weld, the part's gap).
    pub largest_move: f32,
}

/// A quantized position: vertices this close are one point of the surface.
fn key(p: [f32; 3]) -> [i64; 3] {
    // 1/100,000 of a unit: far below any tolerance, far above float noise of a written file.
    p.map(|v| (f64::from(v) * 100_000.0).round() as i64)
}

/// Vertices on the open edges of `mesh` (edges used by one triangle, vertices that share a
/// position counted as one), in vertex order.
pub fn open_edge_vertices(mesh: &MeshData) -> Vec<u32> {
    use std::collections::BTreeMap;
    // Each vertex's point: the first vertex index at its position.
    let mut first: BTreeMap<[i64; 3], u32> = BTreeMap::new();
    let point: Vec<u32> = mesh
        .positions
        .iter()
        .enumerate()
        .map(|(i, &p)| *first.entry(key(p)).or_insert(i as u32))
        .collect();
    let mut edges: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (Some(&a), Some(&b)) = (point.get(a as usize), point.get(b as usize)) else {
                continue;
            };
            *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    let mut open_points = std::collections::BTreeSet::new();
    for (&(a, b), &n) in &edges {
        if n == 1 {
            open_points.insert(a);
            open_points.insert(b);
        }
    }
    (0..mesh.positions.len() as u32)
        .filter(|&i| open_points.contains(&point[i as usize]))
        .collect()
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// The vertex of `among` (indices into `mesh`) nearest `p`, and its distance.
fn nearest(mesh: &MeshData, among: &[u32], p: [f32; 3]) -> Option<(u32, f32)> {
    among
        .iter()
        .map(|&i| (i, distance(mesh.positions[i as usize], p)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Mixes two sets of four joint weights, `k` of `b`: the four largest of the union, summing
/// to 1. Ties keep the lower joint first, so the result is the same every run.
fn mix_weights(a: ([u16; 4], [f32; 4]), b: ([u16; 4], [f32; 4]), k: f32) -> ([u16; 4], [f32; 4]) {
    let mut sum: Vec<(u16, f32)> = Vec::with_capacity(8);
    for (set, share) in [(a, 1.0 - k), (b, k)] {
        for (&j, &w) in set.0.iter().zip(&set.1) {
            if w <= 0.0 {
                continue;
            }
            match sum.iter_mut().find(|(jj, _)| *jj == j) {
                Some(e) => e.1 += w * share,
                None => sum.push((j, w * share)),
            }
        }
    }
    sum.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
    sum.truncate(4);
    let total: f32 = sum.iter().map(|e| e.1).sum();
    let mut joints = [0u16; 4];
    let mut weights = [0f32; 4];
    for (i, (j, w)) in sum.iter().enumerate() {
        joints[i] = *j;
        weights[i] = if total > 0.0 { w / total } else { 0.0 };
    }
    (joints, weights)
}

fn skin_of(mesh: &MeshData, i: usize) -> ([u16; 4], [f32; 4]) {
    (
        mesh.joints.get(i).copied().unwrap_or_default(),
        mesh.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]),
    )
}

/// Welds `part` (named `name` in errors) to `surface`, the place's piece of the body surface.
/// Both are skinned to the same skeleton (joints are the bake's). Refuses a part with no open
/// edge or one whose open edge strays further than the tolerance from the surface's.
pub fn weld(
    surface: &MeshData,
    part: &MeshData,
    name: &str,
    settings: WeldSettings,
) -> Result<(MeshData, WeldReport), String> {
    if part.joints.len() != part.positions.len() || surface.joints.len() != surface.positions.len() {
        return Err(format!(
            "part `{name}`: both it and the body surface must be skinned to the bake's skeleton"
        ));
    }
    let place_edge = open_edge_vertices(surface);
    if place_edge.is_empty() {
        return Err(format!(
            "part `{name}`: its place on the body surface has no open edge to weld to"
        ));
    }
    let part_edge = open_edge_vertices(part);
    if part_edge.is_empty() {
        return Err(format!(
            "part `{name}` has no open edge: a part meets the body at an open edge"
        ));
    }
    let mut out = part.clone(); // the welded mesh is a new mesh; the library keeps the source
    let mut report = WeldReport::default();
    // Each edge vertex of the part: the surface vertex it becomes.
    let mut matched: Vec<(u32, u32)> = Vec::with_capacity(part_edge.len());
    for &v in &part_edge {
        let p = part.positions[v as usize];
        let Some((s, d)) = nearest(surface, &place_edge, p) else {
            continue;
        };
        if d > settings.tolerance {
            return Err(format!(
                "part `{name}`: its edge at ({:.3}, {:.3}, {:.3}) is {d:.4} from its place's edge on the body surface (tolerance {})",
                p[0], p[1], p[2], settings.tolerance
            ));
        }
        let (si, vi) = (s as usize, v as usize);
        out.positions[vi] = surface.positions[si];
        if let (Some(n), Some(sn)) = (out.normals.get_mut(vi), surface.normals.get(si)) {
            *n = *sn;
        }
        out.joints[vi] = surface.joints[si];
        if let (Some(w), Some(sw)) = (out.weights.get_mut(vi), surface.weights.get(si)) {
            *w = *sw;
        }
        report.edge_vertices += 1;
        report.largest_move = report.largest_move.max(d);
        matched.push((v, s));
    }
    if settings.band > 0.0 {
        let edge_set: std::collections::BTreeSet<u32> = part_edge.iter().copied().collect();
        for i in 0..part.positions.len() {
            if edge_set.contains(&(i as u32)) {
                continue;
            }
            let p = part.positions[i];
            let Some(&(_, s)) = matched.iter().min_by(|a, b| {
                distance(part.positions[a.0 as usize], p)
                    .total_cmp(&distance(part.positions[b.0 as usize], p))
            }) else {
                continue;
            };
            let d = matched
                .iter()
                .map(|&(v, _)| distance(part.positions[v as usize], p))
                .fold(f32::INFINITY, f32::min);
            if d >= settings.band {
                continue;
            }
            let k = d / settings.band;
            let (j, w) = mix_weights(skin_of(surface, s as usize), skin_of(part, i), k);
            out.joints[i] = j;
            if let Some(ow) = out.weights.get_mut(i) {
                *ow = w;
            }
            report.band_vertices += 1;
        }
    }
    Ok((out, report))
}

/// A part's name in a library folder: `place/variant`.
pub fn split_name(name: &str) -> Result<(&str, &str), String> {
    let (place, variant) = name
        .split_once('/')
        .ok_or_else(|| format!("part `{name}` is not named `place/variant`"))?;
    if place.is_empty() || variant.is_empty() || variant.contains('/') {
        return Err(format!("part `{name}` is not named `place/variant`"));
    }
    Ok((place, variant))
}

/// The first line of a part library file. Format 2 adds the look (decision 0849); format 1
/// files, which have none, still read.
pub const FORMAT: &str = "sproutyard.parts 2";
const FORMAT_1: &str = "sproutyard.parts 1";

/// One variant of a place: its welded mesh, skinned to the bake's pose image slots.
#[derive(Debug, Clone, PartialEq)]
pub struct PartVariant {
    pub name: String,
    pub mesh: MeshData,
    /// The gap the weld closed (the largest distance an edge vertex moved); for a worn part,
    /// the least clearance over the surface.
    pub gap: f32,
    /// Drawn at mid (as a reduced mesh), not left to the surface.
    pub large: bool,
}

/// A place on the body surface: its piece of the surface and its variants, in name order.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    /// Its piece of the body surface; empty for a group, which has none of its own.
    pub surface: MeshData,
    pub variants: Vec<PartVariant>,
    /// For a group, its two or four smaller places (indices into the library's places).
    pub children: Vec<u32>,
    /// Places further out along the chain (their main joint lies below this one's): a body
    /// that ends a limb here with a cap writes [`NOTHING`] at each of them.
    pub past: Vec<u32>,
    /// Worn parts on the under and over layers, each in name order.
    pub worn: [Vec<PartVariant>; 2],
    /// Worn names (`layer/thing`) that hide this place's surface under them.
    pub covers: Vec<String>,
}

/// What a library is built from (decision 0847 adds groups, worn parts and the skeleton).
#[derive(Debug, Clone, Default)]
pub struct Sources {
    /// The body surface's pieces, one per place, by name.
    pub surface: Vec<(String, MeshData)>,
    /// Parts named `place/variant`.
    pub parts: Vec<(String, MeshData)>,
    /// Worn parts: the layer (0 under, 1 over), the name `place/thing`, the mesh, and whether
    /// it hides the surface under it.
    pub worn: Vec<(usize, String, MeshData, bool)>,
    /// Groups: a name and its two or four smaller places.
    pub groups: Vec<(String, Vec<String>)>,
    /// The bake's skeleton: each slot's parent slot. Places' `past` lists come from it.
    pub parents: Vec<Option<u16>>,
}

/// The slot that carries most of `mesh`'s weight.
pub(crate) fn main_joint(mesh: &MeshData) -> Option<u16> {
    let mut sums: Vec<(u16, f32)> = Vec::new();
    for (js, ws) in mesh.joints.iter().zip(&mesh.weights) {
        for (&j, &w) in js.iter().zip(ws) {
            match sums.iter_mut().find(|e| e.0 == j) {
                Some(e) => e.1 += w,
                None => sums.push((j, w)),
            }
        }
    }
    sums.iter()
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|e| e.0)
}

/// Whether slot `a` is strictly above slot `b` in the skeleton.
fn above(parents: &[Option<u16>], a: u16, b: u16) -> bool {
    let mut at = b;
    // Bounded by the skeleton's size, so a bad parent list cannot loop.
    for _ in 0..parents.len() {
        match parents.get(at as usize).copied().flatten() {
            Some(p) if p == a => return true,
            Some(p) => at = p,
            None => return false,
        }
    }
    false
}

/// The longest side of a mesh's box.
fn longest_side(m: &MeshData) -> f32 {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in &m.positions {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f32::max)
}

/// Adds `b`'s vertices and triangles to `a`.
pub fn append(a: &mut MeshData, b: &MeshData) {
    let base = a.positions.len() as u32;
    a.positions.extend_from_slice(&b.positions);
    a.normals.extend_from_slice(&b.normals);
    a.uvs.extend_from_slice(&b.uvs);
    a.joints.extend_from_slice(&b.joints);
    a.weights.extend_from_slice(&b.weights);
    a.indices.extend(b.indices.iter().map(|i| i + base));
}

/// Fits worn part `part` (named `name`) over `surface`, the place it covers: each vertex takes
/// the skin weights of the nearest surface vertex, so the worn thing bends and takes the
/// body's shape channels exactly as the body under it. Refuses a vertex less than `clearance`
/// outside the surface (along the surface normal there). Returns the fitted mesh and the least
/// clearance found.
pub fn wear(
    surface: &MeshData,
    part: &MeshData,
    name: &str,
    clearance: f32,
) -> Result<(MeshData, f32), String> {
    if surface.positions.is_empty() || surface.joints.len() != surface.positions.len() {
        return Err(format!("worn part `{name}`: its place has no skinned surface"));
    }
    let all: Vec<u32> = (0..surface.positions.len() as u32).collect();
    // The fitted mesh is a new mesh: the inputs are never changed.
    let mut out = part.clone();
    out.joints.resize(out.positions.len(), [0; 4]);
    out.weights.resize(out.positions.len(), [1.0, 0.0, 0.0, 0.0]);
    let mut least = f32::INFINITY;
    for (i, &p) in part.positions.iter().enumerate() {
        let Some((s, _)) = nearest(surface, &all, p) else {
            continue;
        };
        let s = s as usize;
        let q = surface.positions[s];
        let n = surface.normals.get(s).copied().unwrap_or([0.0, 1.0, 0.0]);
        let out_by = (p[0] - q[0]) * n[0] + (p[1] - q[1]) * n[1] + (p[2] - q[2]) * n[2];
        if out_by < clearance {
            return Err(format!(
                "worn part `{name}`: at ({:.3}, {:.3}, {:.3}) it is {out_by:.4} outside the surface under it; it must be at least {clearance}",
                p[0], p[1], p[2]
            ));
        }
        least = least.min(out_by);
        out.joints[i] = surface.joints[s];
        out.weights[i] = surface.weights.get(s).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
    }
    Ok((out, if least.is_finite() { least } else { 0.0 }))
}

/// A part library: every place of one body surface and every variant of each.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PartLibrary {
    /// The crowd bake whose pose image slots the meshes are skinned to, as the operation was
    /// given it.
    pub bake: String,
    pub places: Vec<Place>,
    /// The parts' atlas and material slots (decision 0849); `None` draws every part with the
    /// bake model's first material.
    pub look: Option<crate::part_look::PartLook>,
}

impl PartLibrary {
    /// Meshes in the library's mesh order: per place its surface piece, variants, under and
    /// over parts. Renderers number meshes this way, and [`PartLook::mesh_slots`] follows it.
    ///
    /// [`PartLook::mesh_slots`]: crate::part_look::PartLook::mesh_slots
    pub fn mesh_count(&self) -> usize {
        self.places
            .iter()
            .map(|p| 1 + p.variants.len() + p.worn[0].len() + p.worn[1].len())
            .sum()
    }

    /// Builds a library from the surface's pieces (one per place, by name) and the parts (named
    /// `place/variant`), all skinned to the bake's slots: each part is welded to its place.
    /// Places and variants come out in name order, so the same files give the same bytes.
    pub fn build(bake: &str, src: Sources, settings: WeldSettings) -> Result<Self, String> {
        let Sources {
            mut surface,
            parts,
            worn,
            mut groups,
            parents,
        } = src;
        surface.sort_by(|a, b| a.0.cmp(&b.0));
        groups.sort_by(|a, b| a.0.cmp(&b.0));
        if surface.len() + groups.len() > MAX_PLACES {
            return Err(format!(
                "{} places and groups; a library holds at most {MAX_PLACES}",
                surface.len() + groups.len()
            ));
        }
        if let Some(w) = surface.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(format!("the body surface has two pieces called `{}`", w[0].0));
        }
        let place = |name: String, surface: MeshData, children: Vec<u32>| Place {
            name,
            surface,
            variants: Vec::new(),
            children,
            past: Vec::new(),
            worn: [Vec::new(), Vec::new()],
            covers: Vec::new(),
        };
        let mut places: Vec<Place> = surface
            .into_iter()
            .map(|(name, mesh)| place(name, mesh, Vec::new()))
            .collect();
        let pieces = places.len();
        // A group's edge is the outer edge of its smaller places together: parts chosen for
        // the whole group weld to that.
        let mut joined: Vec<MeshData> = Vec::with_capacity(groups.len());
        for (name, smaller) in groups {
            if places.iter().any(|p| p.name == name) {
                return Err(format!("group `{name}` has the name of another place"));
            }
            if smaller.len() != 2 && smaller.len() != 4 {
                return Err(format!(
                    "group `{name}` has {} smaller places; a group has two or four",
                    smaller.len()
                ));
            }
            let mut children = Vec::with_capacity(smaller.len());
            let mut edge = MeshData::default();
            for k in &smaller {
                let Some(i) = places[..pieces].iter().position(|p| &p.name == k) else {
                    return Err(format!("group `{name}`: the body surface has no place `{k}`"));
                };
                if children.contains(&(i as u32)) {
                    return Err(format!("group `{name}` names `{k}` twice"));
                }
                children.push(i as u32);
                append(&mut edge, &places[i].surface);
            }
            joined.push(edge);
            places.push(place(name, MeshData::default(), children));
        }
        let names = |places: &[Place]| {
            places
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        for (name, mesh) in parts {
            let (at, variant) = split_name(&name)?;
            let Some(pi) = places.iter().position(|p| p.name == at) else {
                return Err(format!(
                    "part `{name}`: the body surface has no place `{at}`; it has {}",
                    names(&places)
                ));
            };
            let p = &places[pi];
            if p.variants.iter().any(|v| v.name == variant) {
                return Err(format!("two parts are called `{name}`"));
            }
            // Byte 255 is NOTHING, so a place has at most 254 variants.
            if p.variants.len() >= MAX_VARIANTS - 1 {
                return Err(format!(
                    "place `{at}` has more than {} variants",
                    MAX_VARIANTS - 1
                ));
            }
            let edge = if pi >= pieces {
                &joined[pi - pieces]
            } else {
                &p.surface
            };
            let (welded, report) = weld(edge, &mesh, &name, settings)?;
            let large = longest_side(&welded) >= settings.large;
            places[pi].variants.push(PartVariant {
                name: variant.to_string(),
                mesh: welded,
                gap: report.largest_move,
                large,
            });
        }
        for (layer, name, mesh, covers) in worn {
            let layer = layer.min(1);
            let (at, thing) = split_name(&name)?;
            let Some(pi) = places.iter().position(|p| p.name == at) else {
                return Err(format!(
                    "worn part `{name}`: the body surface has no place `{at}`; it has {}",
                    names(&places)
                ));
            };
            let under = if pi >= pieces {
                &joined[pi - pieces]
            } else {
                &places[pi].surface
            };
            let (fitted, gap) = wear(under, &mesh, &name, settings.clearance)?;
            let large = longest_side(&fitted) >= settings.large;
            let p = &mut places[pi];
            if p.worn[layer].iter().any(|v| v.name == thing) {
                return Err(format!("two {} parts are called `{name}`", LAYERS[layer]));
            }
            if p.worn[layer].len() >= MAX_VARIANTS - 1 {
                return Err(format!(
                    "place `{at}` has more than {} {} parts",
                    MAX_VARIANTS - 1,
                    LAYERS[layer]
                ));
            }
            if covers {
                p.covers.push(format!("{}/{thing}", LAYERS[layer]));
            }
            p.worn[layer].push(PartVariant {
                name: thing.to_string(),
                mesh: fitted,
                gap,
                large,
            });
        }
        // Each place's main joint; a place is past another when its main joint lies below.
        let mains: Vec<Option<u16>> = places
            .iter()
            .map(|p| {
                if p.children.is_empty() {
                    main_joint(&p.surface)
                } else {
                    None
                }
            })
            .collect();
        for (i, p) in places.iter_mut().enumerate() {
            p.variants.sort_by(|a, b| a.name.cmp(&b.name));
            for l in &mut p.worn {
                l.sort_by(|a, b| a.name.cmp(&b.name));
            }
            p.covers.sort();
            if let Some(a) = mains[i] {
                p.past = (0..mains.len() as u32)
                    .filter(|&q| mains[q as usize].is_some_and(|b| above(&parents, a, b)))
                    .collect();
            }
        }
        Ok(Self {
            bake: bake.to_string(),
            places,
            look: None,
        })
    }

    /// Checks one body's bytes against the library: a byte past a place's variants, and a
    /// place drawn as its surface beside a place past it that draws nothing (an open hole: cut
    /// there with a cap instead).
    pub fn check_body(&self, bytes: &[u8]) -> Result<(), String> {
        let n = self.places.len();
        for (i, p) in self.places.iter().enumerate() {
            for (k, list) in std::iter::once(&p.variants).chain(&p.worn).enumerate() {
                let v = bytes.get(i + k * n).copied().unwrap_or(0);
                if v != 0 && v != NOTHING && usize::from(v) > list.len() {
                    let what = if k == 0 { "variants" } else { LAYERS[k - 1] };
                    return Err(format!(
                        "place `{}` has {} {what}; byte {v} names none",
                        p.name,
                        list.len()
                    ));
                }
            }
        }
        // A place that draws nothing next to the nearest place above it on the chain that
        // shows its surface leaves an open hole there.
        for (q, _) in bytes.iter().take(n).enumerate().filter(|(_, b)| **b == NOTHING) {
            let above = (0..n)
                .filter(|&r| self.places[r].past.contains(&(q as u32)))
                .min_by_key(|&r| self.places[r].past.len());
            let Some(r) = above else { continue };
            if self.choice(bytes, r) != Some(0) {
                continue;
            }
            let p = &self.places[r];
            let cap = p
                .variants
                .iter()
                .position(|v| is_cap(&v.name))
                .map_or(String::new(), |k| {
                    format!(" (its `{}` is variant {})", p.variants[k].name, k + 1)
                });
            return Err(format!(
                "place `{}` shows its surface but `{}` past it draws nothing: give `{}` a cap{cap}",
                p.name, self.places[q].name, p.name
            ));
        }
        Ok(())
    }

    /// What one body draws at place `i`: the mesh choice (`None` for nothing; `Some(0)` its
    /// surface, `Some(k)` its k-th variant), read from the body's bytes (place bytes, then one
    /// block per layer). A group drawn as one hides its smaller places; a smaller place of a
    /// group drawn whole draws nothing of its own.
    pub fn choice(&self, bytes: &[u8], i: usize) -> Option<u8> {
        let p = self.places.get(i)?;
        let own = bytes.get(i).copied().unwrap_or(0);
        if own == NOTHING {
            return None;
        }
        if p.children.is_empty() {
            let whole = self
                .groups_of(i)
                .any(|g| !matches!(bytes.get(g).copied().unwrap_or(0), 0 | NOTHING));
            return (!whole).then_some(own);
        }
        // A group draws only when chosen as a whole.
        (own != 0).then_some(own)
    }

    /// The groups place `i` belongs to.
    fn groups_of(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.places
            .iter()
            .enumerate()
            .filter(move |(_, g)| g.children.contains(&(i as u32)))
            .map(|(g, _)| g)
    }

    /// The bytes of the library file.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(FORMAT.as_bytes());
        out.push(b'\n');
        text(&mut out, &self.bake);
        u(&mut out, self.places.len() as u32);
        for p in &self.places {
            text(&mut out, &p.name);
            mesh(&mut out, &p.surface);
            for list in std::iter::once(&p.variants).chain(&p.worn) {
                u(&mut out, list.len() as u32);
                for v in list {
                    text(&mut out, &v.name);
                    f(&mut out, v.gap);
                    out.push(u8::from(v.large));
                    mesh(&mut out, &v.mesh);
                }
            }
            for ids in [&p.children, &p.past] {
                u(&mut out, ids.len() as u32);
                ids.iter().for_each(|&c| u(&mut out, c));
            }
            u(&mut out, p.covers.len() as u32);
            p.covers.iter().for_each(|c| text(&mut out, c));
        }
        match &self.look {
            Some(look) => {
                out.push(1);
                look.write(&mut out);
            }
            None => out.push(0),
        }
        out
    }

    /// Reads a library file's bytes; every count is checked against the bytes left.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let head = [FORMAT.as_bytes(), b"\n"].concat();
        let old = [FORMAT_1.as_bytes(), b"\n"].concat();
        let version = if bytes.starts_with(&head) {
            2
        } else if bytes.starts_with(&old) {
            1
        } else {
            return Err(format!("not a `{FORMAT}` file"));
        };
        let mut r = crate::crowd::Reader {
            bytes,
            at: head.len(),
        };
        let bake = r.text()?;
        let n = r.u32()? as usize;
        if n > MAX_PLACES {
            return Err(format!("{n} places; a library holds at most {MAX_PLACES}"));
        }
        let mut places = Vec::with_capacity(n);
        for _ in 0..n {
            let name = r.text()?;
            let surface = read_mesh(&mut r)?;
            let mut lists: [Vec<PartVariant>; 3] = Default::default();
            for list in &mut lists {
                let k = r.u32()? as usize;
                if k > MAX_VARIANTS {
                    return Err(format!("place `{name}` has {k} variants; at most {MAX_VARIANTS}"));
                }
                for _ in 0..k {
                    let vname = r.text()?;
                    let gap = r.f32()?;
                    let large = r.u8()? != 0;
                    list.push(PartVariant {
                        name: vname,
                        gap,
                        large,
                        mesh: read_mesh(&mut r)?,
                    });
                }
            }
            let mut ids: [Vec<u32>; 2] = Default::default();
            for list in &mut ids {
                let k = r.u32()? as usize;
                if k > n {
                    return Err(format!("place `{name}` names {k} places of {n}"));
                }
                for _ in 0..k {
                    let c = r.u32()?;
                    if c as usize >= n {
                        return Err(format!("place `{name}` names place {c} of {n}"));
                    }
                    list.push(c);
                }
            }
            let k = r.u32()? as usize;
            if k > 2 * MAX_VARIANTS {
                return Err(format!("place `{name}` has {k} covering parts"));
            }
            let mut covers = Vec::with_capacity(k);
            for _ in 0..k {
                covers.push(r.text()?);
            }
            let [variants, under, over] = lists;
            let [children, past] = ids;
            places.push(Place {
                name,
                surface,
                variants,
                children,
                past,
                worn: [under, over],
                covers,
            });
        }
        let mut lib = Self {
            bake,
            places,
            look: None,
        };
        if version == 2 && r.u8()? != 0 {
            lib.look = Some(crate::part_look::PartLook::read(&mut r, lib.mesh_count())?);
        }
        if r.left() != 0 {
            return Err(format!("{} bytes after the last place", r.left()));
        }
        Ok(lib)
    }
}

fn u(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn f(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn text(out: &mut Vec<u8>, s: &str) {
    u(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// A mesh as the file keeps it: positions, normals, uvs, four joints and weights per vertex,
/// then the triangle indices.
fn mesh(out: &mut Vec<u8>, m: &MeshData) {
    let n = m.positions.len();
    u(out, n as u32);
    u(out, m.indices.len() as u32);
    for i in 0..n {
        m.positions[i].iter().for_each(|&v| f(out, v));
        m.normals
            .get(i)
            .copied()
            .unwrap_or([0.0, 1.0, 0.0])
            .iter()
            .for_each(|&v| f(out, v));
        m.uvs
            .get(i)
            .copied()
            .unwrap_or_default()
            .iter()
            .for_each(|&v| f(out, v));
        m.joints
            .get(i)
            .copied()
            .unwrap_or_default()
            .iter()
            .for_each(|&j| out.extend_from_slice(&j.to_le_bytes()));
        m.weights
            .get(i)
            .copied()
            .unwrap_or([1.0, 0.0, 0.0, 0.0])
            .iter()
            .for_each(|&v| f(out, v));
    }
    m.indices.iter().for_each(|&i| u(out, i));
}

/// Bytes of one vertex in the file.
const VERTEX_BYTES: usize = 12 + 12 + 8 + 8 + 16;

fn read_mesh(r: &mut crate::crowd::Reader<'_>) -> Result<MeshData, String> {
    let n = r.u32()? as usize;
    let k = r.u32()? as usize;
    if n.saturating_mul(VERTEX_BYTES).saturating_add(k.saturating_mul(4)) > r.left() {
        return Err("a mesh is larger than the file".to_string());
    }
    let mut m = MeshData::default();
    let v3 =
        |r: &mut crate::crowd::Reader<'_>| -> Result<[f32; 3], String> { Ok([r.f32()?, r.f32()?, r.f32()?]) };
    for _ in 0..n {
        m.positions.push(v3(r)?);
        m.normals.push(v3(r)?);
        m.uvs.push([r.f32()?, r.f32()?]);
        let a = r.u32()?;
        let b = r.u32()?;
        m.joints
            .push([a as u16, (a >> 16) as u16, b as u16, (b >> 16) as u16]);
        m.weights.push([r.f32()?, r.f32()?, r.f32()?, r.f32()?]);
    }
    for _ in 0..k {
        let i = r.u32()?;
        if i as usize >= n {
            return Err(format!("a mesh index {i} is past its {n} vertices"));
        }
        m.indices.push(i);
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tube along +Y through rings at `ys`, radius `r`, `n` sides, skinned wholly to joint
    /// `joint`; open at both ends, or closed at the top by a fan when `closed`.
    fn tube(ys: &[f32], r: f32, n: u32, joint: u16, closed: bool) -> MeshData {
        let mut m = MeshData::default();
        let push = |m: &mut MeshData, p: [f32; 3], nrm: [f32; 3]| {
            m.positions.push(p);
            m.normals.push(nrm);
            m.uvs.push([0.0, 0.0]);
            m.joints.push([joint, 0, 0, 0]);
            m.weights.push([1.0, 0.0, 0.0, 0.0]);
        };
        for &y in ys {
            for i in 0..n {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                push(&mut m, [r * a.cos(), y, r * a.sin()], [a.cos(), 0.0, a.sin()]);
            }
        }
        for ring in 0..ys.len() as u32 - 1 {
            let o = ring * n;
            for i in 0..n {
                let (a, b) = (o + i, o + (i + 1) % n);
                m.indices.extend([a, n + a, b, b, n + a, n + b]);
            }
        }
        if closed {
            let top = m.positions.len() as u32;
            let y = ys[ys.len() - 1];
            push(&mut m, [0.0, y, 0.0], [0.0, 1.0, 0.0]);
            let o = (ys.len() as u32 - 1) * n;
            for i in 0..n {
                m.indices.extend([o + i, top, o + (i + 1) % n]);
            }
        }
        m
    }

    #[test]
    fn a_cap_may_carry_an_ending() {
        let caps = ["none", "none_a_1", "nonesuch", "a_none", ""].map(is_cap);
        assert_eq!(caps, [true, true, false, false, false]);
    }

    #[test]
    fn a_tube_has_both_rings_as_its_open_edge() {
        assert_eq!(open_edge_vertices(&tube(&[0.0, 1.0], 0.1, 8, 0, false)).len(), 16);
        assert_eq!(
            open_edge_vertices(&tube(&[0.0, 0.5, 1.0], 0.1, 8, 0, true)).len(),
            8
        );
    }

    #[test]
    fn a_part_takes_the_surface_edge_and_its_weights_blend_over_the_band() {
        // The surface's place: a short tube on joint 1, ending at y = 1.
        let mut surface = tube(&[0.8, 1.0], 0.1, 8, 1, false);
        surface.normals.iter_mut().for_each(|n| n[1] = 0.1);
        // The part: closed at the top, on joint 2, its open ring slightly off the surface's
        // edge, a ring 0.01 above the join and the rest far above.
        let part = tube(&[1.0005, 1.01, 1.3], 0.1005, 8, 2, true);
        let (welded, report) = weld(&surface, &part, "arm/long", WeldSettings::default()).unwrap();
        assert_eq!(report.edge_vertices, 8, "{report:?}");
        assert_eq!(report.band_vertices, 8, "{report:?}");
        assert!(
            report.largest_move > 0.0005 && report.largest_move < 0.002,
            "{report:?}"
        );
        for i in 0..8 {
            assert_eq!(welded.positions[i], surface.positions[8 + i], "the gap is zero");
            assert_eq!(welded.normals[i], surface.normals[8 + i], "so is the normal jump");
            assert_eq!(welded.joints[i][0], 1, "the join skins as the surface");
        }
        // The middle ring, a third of the band from the join: mostly the surface's joint.
        let (j, w) = (welded.joints[8], welded.weights[8]);
        let share = |joint: u16| {
            j.iter()
                .zip(&w)
                .filter(|(jj, _)| **jj == joint)
                .map(|(_, w)| *w)
                .sum::<f32>()
        };
        assert!(share(1) > 0.5 && share(2) > 0.2, "{j:?} {w:?}");
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        // The far ring is the part's own.
        assert_eq!(welded.joints[16][0], 2);
        assert_eq!(welded.weights[16], [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_part_off_its_place_is_refused_by_name() {
        let surface = tube(&[0.8, 1.0], 0.1, 8, 1, false);
        let part = tube(&[1.05, 1.3], 0.1, 8, 2, true);
        let e = weld(&surface, &part, "arm/long", WeldSettings::default()).unwrap_err();
        assert!(e.contains("arm/long") && e.contains("tolerance"), "{e}");
        assert!(split_name("arm").is_err() && split_name("arm/long").unwrap() == ("arm", "long"));
    }

    #[test]
    fn a_library_welds_every_part_and_reads_back() {
        let surface = vec![
            ("arm".to_string(), tube(&[0.8, 1.0], 0.1, 8, 1, false)),
            ("leg".to_string(), tube(&[0.0, 0.2], 0.1, 8, 3, false)),
        ];
        let parts = vec![
            ("arm/long".to_string(), tube(&[1.0, 1.5], 0.1, 8, 2, true)),
            ("arm/none".to_string(), tube(&[1.0, 1.01], 0.1, 8, 1, true)),
            ("leg/hoof".to_string(), tube(&[0.2, 0.3], 0.1, 8, 4, true)),
        ];
        let src = |surface: Vec<(String, MeshData)>, parts| Sources {
            surface,
            parts,
            ..Sources::default()
        };
        let lib =
            PartLibrary::build("a.crowd", src(surface.clone(), parts), WeldSettings::default()).unwrap();
        assert_eq!(
            lib.places.iter().map(|p| p.variants.len()).collect::<Vec<_>>(),
            [2, 1]
        );
        assert_eq!(lib.places[0].variants[1].name, "none");
        let back = PartLibrary::from_bytes(&lib.to_bytes()).unwrap();
        assert_eq!(back, lib);
        let e = PartLibrary::build(
            "a.crowd",
            src(
                surface,
                vec![("tail/long".into(), tube(&[1.0, 1.5], 0.1, 8, 2, true))],
            ),
            WeldSettings::default(),
        )
        .unwrap_err();
        assert!(e.contains("tail") && e.contains("arm, leg"), "{e}");
        assert!(PartLibrary::from_bytes(&lib.to_bytes()[..60]).is_err());
    }

    /// A limb of three places on a chain (upper on slot 1, lower on 2, foot on 4 below 2).
    fn limb() -> Sources {
        Sources {
            surface: vec![
                ("upper".to_string(), tube(&[0.0, 0.5], 0.1, 8, 1, false)),
                ("lower".to_string(), tube(&[0.5, 1.0], 0.1, 8, 2, false)),
                ("foot".to_string(), tube(&[1.0, 1.2], 0.1, 8, 4, false)),
            ],
            parts: vec![
                ("lower/none".to_string(), tube(&[0.5, 0.51], 0.1, 8, 2, true)),
                ("limb/thick".to_string(), tube(&[0.0, 0.5, 1.0], 0.1, 8, 1, false)),
            ],
            worn: vec![(
                1,
                "lower/sleeve".to_string(),
                tube(&[0.55, 0.95], 0.12, 8, 0, false),
                true,
            )],
            groups: vec![("limb".to_string(), vec!["upper".to_string(), "lower".to_string()])],
            parents: vec![None, Some(0), Some(1), Some(0), Some(2)],
        }
    }

    #[test]
    fn groups_cuts_and_worn_parts_build_and_read_back() {
        let lib = PartLibrary::build("a.crowd", limb(), WeldSettings::default()).unwrap();
        let names: Vec<&str> = lib.places.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["foot", "lower", "upper", "limb"]);
        // The group welds to the outer edge of its smaller places together.
        assert_eq!(lib.places[3].children, [2, 1]);
        assert_eq!(lib.places[3].variants[0].name, "thick");
        // Past lists follow the skeleton.
        assert_eq!(lib.places[2].past, [0, 1]);
        assert_eq!(lib.places[1].past, [0]);
        assert!(lib.places[0].past.is_empty());
        // The sleeve takes the surface's weights and reports its clearance.
        let sleeve = &lib.places[1].worn[1][0];
        assert!(sleeve.mesh.joints.iter().all(|j| j[0] == 2));
        assert!((sleeve.gap - 0.02).abs() < 1e-4, "{}", sleeve.gap);
        assert_eq!(lib.places[1].covers, ["over/sleeve"]);
        assert_eq!(PartLibrary::from_bytes(&lib.to_bytes()).unwrap(), lib);

        // A cut at the lower place: its cap, NOTHING past it.
        let n = lib.places.len();
        let mut cut = vec![0u8; 3 * n];
        cut[1] = 1;
        cut[0] = NOTHING;
        assert!(lib.check_body(&cut).is_ok());
        assert_eq!(lib.choice(&cut, 0), None);
        assert_eq!(lib.choice(&cut, 1), Some(1));
        // The same cut without the cap leaves a hole.
        cut[1] = 0;
        let e = lib.check_body(&cut).unwrap_err();
        assert!(
            e.contains("`lower`") && e.contains("`foot`") && e.contains("variant 1"),
            "{e}"
        );
        // A group drawn whole hides its smaller places.
        let mut whole = vec![0u8; 3 * n];
        whole[3] = 1;
        assert_eq!(lib.choice(&whole, 3), Some(1));
        assert_eq!(lib.choice(&whole, 1), None);
        assert_eq!(lib.choice(&whole, 0), Some(0));
        // A byte past the variants is named.
        whole[n + 1] = 2;
        assert!(lib.check_body(&whole).unwrap_err().contains("under"));

        // A worn part on the surface is refused by name.
        let mut tight = limb();
        tight.worn[0].2 = tube(&[0.55, 0.95], 0.1, 8, 0, false);
        let e = PartLibrary::build("a.crowd", tight, WeldSettings::default()).unwrap_err();
        assert!(e.contains("lower/sleeve"), "{e}");
    }

    #[test]
    fn a_look_reads_back_and_a_format_1_file_still_reads() {
        let mut lib = PartLibrary::build("a.crowd", limb(), WeldSettings::default()).unwrap();
        let old = lib.to_bytes();
        // The same bytes under the format 1 head, without the look flag, read as before.
        let mut v1 = old.clone();
        v1[FORMAT.len() - 1] = b'1';
        v1.pop();
        assert_eq!(PartLibrary::from_bytes(&v1).unwrap(), lib);
        let mut b = crate::part_look::LookBuilder::default();
        b.add("a.glb", &crate::ModelData::default(), 0);
        let (mut look, _) = b.finish(32).unwrap();
        look.mesh_slots = vec![0; lib.mesh_count()];
        lib.look = Some(look);
        let bytes = lib.to_bytes();
        assert_eq!(PartLibrary::from_bytes(&bytes).unwrap(), lib);
        // A mesh slot past the slots is refused.
        if let Some(l) = lib.look.as_mut() {
            l.mesh_slots[0] = 3;
        }
        assert!(
            PartLibrary::from_bytes(&lib.to_bytes())
                .unwrap_err()
                .contains("slot 3")
        );
    }
}

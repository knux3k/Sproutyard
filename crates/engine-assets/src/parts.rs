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
/// The variant name of a cap: closes its place with no part.
pub const CAP: &str = "none";

/// How a weld is made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeldSettings {
    /// Farthest a part's open-edge vertex may be from its place's edge, in model units.
    pub tolerance: f32,
    /// Distance from the join over which skin weights blend into the part's own.
    pub band: f32,
}

impl Default for WeldSettings {
    fn default() -> Self {
        Self {
            tolerance: 0.002,
            band: 0.03,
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

/// The first line of a part library file.
pub const FORMAT: &str = "sproutyard.parts 1";

/// One variant of a place: its welded mesh, skinned to the bake's pose image slots.
#[derive(Debug, Clone, PartialEq)]
pub struct PartVariant {
    pub name: String,
    pub mesh: MeshData,
    /// The gap the weld closed (the largest distance an edge vertex moved).
    pub gap: f32,
}

/// A place on the body surface: its piece of the surface and its variants, in name order.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    pub surface: MeshData,
    pub variants: Vec<PartVariant>,
}

/// A part library: every place of one body surface and every variant of each.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PartLibrary {
    /// The crowd bake whose pose image slots the meshes are skinned to, as the operation was
    /// given it.
    pub bake: String,
    pub places: Vec<Place>,
}

impl PartLibrary {
    /// Builds a library from the surface's pieces (one per place, by name) and the parts (named
    /// `place/variant`), all skinned to the bake's slots: each part is welded to its place.
    /// Places and variants come out in name order, so the same files give the same bytes.
    pub fn build(
        bake: &str,
        mut surface: Vec<(String, MeshData)>,
        parts: Vec<(String, MeshData)>,
        settings: WeldSettings,
    ) -> Result<Self, String> {
        surface.sort_by(|a, b| a.0.cmp(&b.0));
        if surface.len() > MAX_PLACES {
            return Err(format!(
                "{} places; a library holds at most {MAX_PLACES}",
                surface.len()
            ));
        }
        if let Some(w) = surface.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(format!("the body surface has two pieces called `{}`", w[0].0));
        }
        let mut places: Vec<Place> = surface
            .into_iter()
            .map(|(name, mesh)| Place {
                name,
                surface: mesh,
                variants: Vec::new(),
            })
            .collect();
        for (name, mesh) in parts {
            let (place, variant) = split_name(&name)?;
            let Some(p) = places.iter_mut().find(|p| p.name == place) else {
                let names: Vec<&str> = places.iter().map(|p| p.name.as_str()).collect();
                return Err(format!(
                    "part `{name}`: the body surface has no place `{place}`; it has {}",
                    names.join(", ")
                ));
            };
            if p.variants.iter().any(|v| v.name == variant) {
                return Err(format!("two parts are called `{name}`"));
            }
            if p.variants.len() >= MAX_VARIANTS {
                return Err(format!("place `{place}` has more than {MAX_VARIANTS} variants"));
            }
            let (welded, report) = weld(&p.surface, &mesh, &name, settings)?;
            p.variants.push(PartVariant {
                name: variant.to_string(),
                mesh: welded,
                gap: report.largest_move,
            });
        }
        for p in &mut places {
            p.variants.sort_by(|a, b| a.name.cmp(&b.name));
        }
        Ok(Self {
            bake: bake.to_string(),
            places,
        })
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
            u(&mut out, p.variants.len() as u32);
            for v in &p.variants {
                text(&mut out, &v.name);
                f(&mut out, v.gap);
                mesh(&mut out, &v.mesh);
            }
        }
        out
    }

    /// Reads a library file's bytes; every count is checked against the bytes left.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let head = [FORMAT.as_bytes(), b"\n"].concat();
        if !bytes.starts_with(&head) {
            return Err(format!("not a `{FORMAT}` file"));
        }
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
            let k = r.u32()? as usize;
            if k > MAX_VARIANTS {
                return Err(format!("place `{name}` has {k} variants; at most {MAX_VARIANTS}"));
            }
            let mut variants = Vec::with_capacity(k);
            for _ in 0..k {
                let vname = r.text()?;
                let gap = r.f32()?;
                variants.push(PartVariant {
                    name: vname,
                    gap,
                    mesh: read_mesh(&mut r)?,
                });
            }
            places.push(Place {
                name,
                surface,
                variants,
            });
        }
        if r.left() != 0 {
            return Err(format!("{} bytes after the last place", r.left()));
        }
        Ok(Self { bake, places })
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
        let lib = PartLibrary::build("a.crowd", surface.clone(), parts, WeldSettings::default()).unwrap();
        assert_eq!(
            lib.places.iter().map(|p| p.variants.len()).collect::<Vec<_>>(),
            [2, 1]
        );
        assert_eq!(lib.places[0].variants[1].name, "none");
        let back = PartLibrary::from_bytes(&lib.to_bytes()).unwrap();
        assert_eq!(back, lib);
        let e = PartLibrary::build(
            "a.crowd",
            surface,
            vec![("tail/long".into(), tube(&[1.0, 1.5], 0.1, 8, 2, true))],
            WeldSettings::default(),
        )
        .unwrap_err();
        assert!(e.contains("tail") && e.contains("arm, leg"), "{e}");
        assert!(PartLibrary::from_bytes(&lib.to_bytes()[..60]).is_err());
    }
}

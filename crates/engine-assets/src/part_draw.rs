//! Which meshes of a part library a body draws, and how a part comes off it (decisions 0834,
//! 0840): plain data over the library's places, so the renderer that draws a part and the ray
//! that picks it agree.
//!
//! Meshes are numbered as [`PartLibrary::mesh_count`] says: per place its surface piece, its
//! variants, its under and its over parts, each in name order.

use crate::MeshData;
use crate::parts::{LAYERS, NOTHING, PartLibrary};

/// One place of a library, without its meshes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaceIndex {
    pub name: String,
    /// Its first mesh: the surface piece.
    pub first: u32,
    /// Variants, under parts and over parts.
    pub counts: [u32; 3],
    /// The groups it belongs to (place indices).
    pub groups: Vec<u32>,
    /// Whether it is a group (no surface of its own).
    pub group: bool,
    /// Worn parts (layer 1 under or 2 over, byte) that hide its surface.
    pub covers: Vec<(usize, u8)>,
}

/// The places of `lib`.
pub fn index(lib: &PartLibrary) -> Vec<PlaceIndex> {
    let mut first = 0;
    let places = lib.places.iter().enumerate().map(|(pi, place)| {
        let counts = [
            place.variants.len() as u32,
            place.worn[0].len() as u32,
            place.worn[1].len() as u32,
        ];
        let covers = place.covers.iter().filter_map(|c| {
            let (layer, thing) = c.split_once('/')?;
            let l = LAYERS.iter().position(|x| *x == layer)?;
            let k = place.worn[l].iter().position(|v| v.name == thing)?;
            Some((l + 1, (k + 1) as u8))
        });
        let groups = lib.places.iter().enumerate();
        let out = PlaceIndex {
            name: place.name.clone(), // the index outlives the library's meshes
            first,
            counts,
            groups: groups
                .filter(|(_, g)| g.children.contains(&(pi as u32)))
                .map(|(g, _)| g as u32)
                .collect(),
            group: !place.children.is_empty(),
            covers: covers.collect(),
        };
        first += 1 + counts.iter().sum::<u32>();
        out
    });
    places.collect()
}

/// Mesh `m` of `lib`, with the name of its variant or worn part (empty for the surface).
pub fn mesh<'a>(lib: &'a PartLibrary, places: &[PlaceIndex], m: u32) -> Option<(&'a MeshData, &'a str)> {
    let (i, layer, byte) = named(places, m)?;
    let place = lib.places.get(i)?;
    if byte == 0 {
        return Some((&place.surface, ""));
    }
    let list = match layer {
        0 => &place.variants,
        l => place.worn.get(l - 1)?,
    };
    list.get(byte as usize - 1).map(|v| (&v.mesh, v.name.as_str()))
}

/// The place, layer (0 the body's own, 1 under, 2 over) and byte mesh `m` stands for.
pub fn named(places: &[PlaceIndex], m: u32) -> Option<(usize, usize, u8)> {
    let i = places.partition_point(|p| p.first <= m).checked_sub(1)?;
    let p = &places[i];
    let mut k = m - p.first;
    if k == 0 {
        return Some((i, 0, 0));
    }
    for (layer, &n) in p.counts.iter().enumerate() {
        if k <= n {
            return Some((i, layer, k as u8));
        }
        k -= n;
    }
    None
}

/// Pushes the meshes one body draws at near (`mid` false) or mid, read from its bytes: a variant
/// per place (0 the surface, 255 nothing), then a byte per place per worn layer (decision 0847).
/// A group chosen whole stands for its smaller places; a covering worn part hides the surface
/// under it. At mid `mids` names the mesh drawn for each, a part not marked `large` leaves its
/// place's surface to stand for it, and a worn part not marked so is not drawn (decision 0835).
/// With `only`, just the places it marks draw (decision 0993).
pub fn meshes_of(
    places: &[PlaceIndex],
    large: &[bool],
    mids: &[u32],
    bytes: &[u8],
    mid: bool,
    only: Option<&[bool]>,
    out: &mut Vec<u32>,
) {
    let n = places.len();
    let byte = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let push = |out: &mut Vec<u32>, m: u32| {
        out.push(if mid {
            mids.get(m as usize).copied().unwrap_or(m)
        } else {
            m
        });
    };
    let shows = |m: u32| !mid || large.get(m as usize).copied().unwrap_or(true);
    for (i, p) in places.iter().enumerate() {
        let own = byte(i);
        if own == NOTHING || only.is_some_and(|o| o.get(i) != Some(&true)) {
            continue;
        }
        let surface = p.first;
        // A group chosen whole draws its part (or, at mid, its smaller places' surfaces when
        // that part is small).
        let whole = p
            .groups
            .iter()
            .map(|&g| (g as usize, byte(g as usize)))
            .find(|&(_, b)| b != 0 && b != NOTHING);
        let chosen = match whole {
            Some((g, b)) => {
                let gp = &places[g];
                let part = (u32::from(b) <= gp.counts[0]).then(|| gp.first + u32::from(b));
                if part.is_some_and(shows) {
                    None
                } else {
                    Some(surface)
                }
            }
            None if own != 0 && u32::from(own) <= p.counts[0] => {
                let part = surface + u32::from(own);
                match (shows(part), p.group) {
                    (true, _) => Some(part),
                    // A small group part at mid: its smaller places draw their surfaces.
                    (false, true) => None,
                    (false, false) => Some(surface),
                }
            }
            // A group has no surface of its own; a byte past the variants draws the surface.
            None => (!p.group).then_some(surface),
        };
        let mut worn_drawn = [false; 3];
        let mut first_worn = surface + 1 + p.counts[0];
        for layer in 1..3 {
            let w = byte(i + layer * n);
            if w != 0 && w != NOTHING && u32::from(w) <= p.counts[layer] {
                let m = first_worn + u32::from(w) - 1;
                if shows(m) {
                    push(out, m);
                    worn_drawn[layer] = p.covers.contains(&(layer, w));
                }
            }
            first_worn += p.counts[layer];
        }
        if let Some(m) = chosen {
            if m == surface && (worn_drawn[1] || worn_drawn[2]) {
                continue;
            }
            push(out, m);
        }
    }
}

/// Takes the part on `layer` of place `i` out of a body's `row`, so that it can be drawn apart,
/// and returns its mesh: `None` when the body shows none there. What lies under it then shows;
/// unless the part is `still` in its place, where the two would share their edges.
pub fn take_out(
    places: &[PlaceIndex],
    row: &mut Vec<u8>,
    i: usize,
    layer: usize,
    still: bool,
) -> Option<u32> {
    let n = places.len();
    let p = places.get(i)?;
    if row.len() < 3 * n {
        row.resize(3 * n, 0);
    }
    let own = row[i];
    if own == NOTHING || layer > 2 {
        return None;
    }
    let hidden = if still { NOTHING } else { 0 };
    if layer == 0 {
        let byte = if u32::from(own) <= p.counts[0] { own } else { 0 };
        if p.group {
            if byte == 0 {
                return None;
            }
            for (k, c) in places.iter().enumerate().filter(|_| still) {
                if c.groups.contains(&(i as u32)) {
                    row[k] = NOTHING;
                }
            }
        }
        row[i] = hidden;
        return Some(p.first + u32::from(byte));
    }
    let byte = std::mem::take(&mut row[i + layer * n]);
    if byte == 0 || byte == NOTHING || u32::from(byte) > p.counts[layer] {
        return None;
    }
    if still && own == 0 && p.covers.contains(&(layer, byte)) {
        row[i] = NOTHING;
    }
    let before: u32 = p.counts[..layer].iter().sum();
    Some(p.first + before + u32::from(byte))
}

/// Which way a part comes off its body, at rest.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Way {
    /// The slot that carries most of it.
    pub slot: u16,
    /// Mean of its normals by area: as long as it faces one way, near 0 for a sleeve.
    pub normal: [f32; 3],
    /// Middle of its surface.
    pub centre: [f32; 3],
}

/// A part whose mean normal is shorter than this goes round its limb.
const FACING: f32 = 0.35;

impl Way {
    pub fn of(mesh: &MeshData) -> Self {
        let (mut sum, mut mid, mut area) = ([0.0f32; 3], [0.0f32; 3], 0.0f32);
        for t in mesh.indices.as_chunks::<3>().0 {
            let Some([a, b, c]) = corners(&mesh.positions, t) else {
                continue;
            };
            let n = cross(sub(b, a), sub(c, a));
            let size = dot(n, n).sqrt();
            area += size;
            for k in 0..3 {
                sum[k] += n[k];
                mid[k] += size * (a[k] + b[k] + c[k]) / 3.0;
            }
        }
        let by = 1.0 / area.max(1e-12);
        Self {
            slot: crate::parts::main_joint(mesh).unwrap_or(0),
            normal: sum.map(|v| v * by),
            centre: mid.map(|v| v * by),
        }
    }

    /// The way out of the posed body, unit length: along the part's own normal, or for a part
    /// that goes round a limb from its joint toward its middle, as a sleeve slides off. `m` is the
    /// slot's matrix and `bind` its bind matrix (both by columns).
    pub fn out(&self, m: &[f32; 16], bind: &[f32; 16]) -> [f32; 3] {
        let along = if dot(self.normal, self.normal) > FACING * FACING {
            self.normal
        } else {
            sub(self.centre, origin(bind))
        };
        let v = [0, 1, 2].map(|r| m[r] * along[0] + m[4 + r] * along[1] + m[8 + r] * along[2]);
        let l = dot(v, v).sqrt();
        if l > 1e-9 {
            v.map(|x| x / l)
        } else {
            [0.0, 1.0, 0.0]
        }
    }
}

/// [`Way`] of every mesh of `lib`.
pub fn ways(lib: &PartLibrary) -> Vec<Way> {
    let meshes = lib.places.iter().flat_map(|p| {
        let worn = p.worn.iter().flatten();
        std::iter::once(&p.surface).chain(p.variants.iter().chain(worn).map(|v| &v.mesh))
    });
    meshes.map(Way::of).collect()
}

/// The corners of triangle `t`, when its indices are in range.
pub fn corners(points: &[[f32; 3]], t: &[u32]) -> Option<[[f32; 3]; 3]> {
    let at = |k: usize| points.get(*t.get(k)? as usize).copied();
    Some([at(0)?, at(1)?, at(2)?])
}

/// The point a bind matrix takes to its joint's origin.
fn origin(bind: &[f32; 16]) -> [f32; 3] {
    let col = |k: usize| [bind[4 * k], bind[4 * k + 1], bind[4 * k + 2]];
    let (x, y, z, t) = (col(0), col(1), col(2), col(3));
    let (yz, zx, xy) = (cross(y, z), cross(z, x), cross(x, y));
    let det = dot(x, yz);
    if det.abs() < 1e-12 {
        return [0.0; 3];
    }
    [-dot(t, yz) / det, -dot(t, zx) / det, -dot(t, xy) / det]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A chest with two variants, an under and a covering over part, and a hand and a foot in a
    /// group with one part of its own.
    fn places() -> Vec<PlaceIndex> {
        let place = |name: &str, first, counts, groups, group| PlaceIndex {
            name: name.into(),
            first,
            counts,
            groups,
            group,
            covers: Vec::new(),
        };
        let mut v = vec![
            place("chest", 0, [2, 1, 1], vec![], false),
            place("foot", 5, [0, 0, 0], vec![3], false),
            place("hand", 6, [1, 0, 0], vec![3], false),
            place("pair", 8, [1, 0, 0], vec![], true),
        ];
        v[0].covers.push((2, 1));
        v
    }

    fn drawn(row: &[u8]) -> Vec<u32> {
        let mut out = Vec::new();
        meshes_of(&places(), &[], &[], row, false, None, &mut out);
        out
    }

    #[test]
    fn every_mesh_has_one_name() {
        let p = places();
        let names: Vec<_> = (0..10).map(|m| named(&p, m)).collect();
        assert_eq!(names[2], Some((0, 0, 2)));
        assert_eq!(names[3], Some((0, 1, 1)));
        assert_eq!(names[4], Some((0, 2, 1)));
        assert_eq!(names[5], Some((1, 0, 0)));
        assert_eq!(names[9], Some((3, 0, 1)));
        assert_eq!(named(&p, 10), None);
    }

    #[test]
    fn a_part_taken_out_leaves_what_lies_under_it() {
        let p = places();
        let of = |bytes: &[u8], i, layer, still| {
            let mut row = bytes.to_vec();
            let m = take_out(&p, &mut row, i, layer, still);
            (m, drawn(&row))
        };
        // A variant leaves the surface; in its place it leaves nothing.
        assert_eq!(of(&[2], 0, 0, false), (Some(2), vec![0, 5, 6]));
        assert_eq!(of(&[2], 0, 0, true), (Some(2), vec![5, 6]));
        // The covering part: the surface comes back once it is off.
        let over = [0, 0, 0, 0, 0, 0, 0, 0, 1];
        assert_eq!(drawn(&over), [4, 5, 6]);
        assert_eq!(of(&over, 0, 2, false), (Some(4), vec![0, 5, 6]));
        assert_eq!(of(&over, 0, 2, true), (Some(4), vec![5, 6]));
        // A group's part leaves its smaller places.
        assert_eq!(of(&[0, 0, 0, 1], 3, 0, false), (Some(9), vec![0, 5, 6]));
        assert_eq!(of(&[0, 0, 0, 1], 3, 0, true), (Some(9), vec![0]));
        // Nothing there: nothing changes.
        assert_eq!(of(&[255], 0, 0, false), (None, vec![5, 6]));
        assert_eq!(of(&[1], 0, 1, false), (None, vec![1, 5, 6]));
    }

    #[test]
    fn a_plate_comes_off_along_its_normal_and_a_sleeve_along_the_limb() {
        let skinned = |positions: Vec<[f32; 3]>, indices: Vec<u32>| MeshData {
            joints: vec![[0; 4]; positions.len()],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; positions.len()],
            positions,
            indices,
            ..Default::default()
        };
        // The joint sits at (0, 1, 0) at rest and is turned a quarter about Z when posed.
        let mut bind = [0.0f32; 16];
        (bind[0], bind[5], bind[10], bind[13], bind[15]) = (1.0, 1.0, 1.0, -1.0, 1.0);
        let mut m = [0.0f32; 16];
        (m[1], m[4], m[10], m[15]) = (1.0, -1.0, 1.0, 1.0);
        let plate = skinned(
            vec![[0.0, 1.0, 0.1], [1.0, 1.0, 0.1], [0.0, 2.0, 0.1]],
            vec![0, 1, 2],
        );
        assert_eq!(Way::of(&plate).out(&m, &bind), [0.0, 0.0, 1.0]);
        // A closed ring of four sides, half a metre below the joint.
        let ring: Vec<[f32; 3]> = [0.3f32, 0.7]
            .iter()
            .flat_map(|&y| [[0.1, y, 0.0], [0.0, y, 0.1], [-0.1, y, 0.0], [0.0, y, -0.1]])
            .collect();
        let sides = (0..4u32).flat_map(|k| {
            let (a, b) = (k, (k + 1) % 4);
            [a, b, a + 4, b, b + 4, a + 4]
        });
        let out = Way::of(&skinned(ring, sides.collect())).out(&m, &bind);
        // Down the limb: (0, -1, 0) at rest, turned with it.
        assert!((out[0] - 1.0).abs() < 1e-5, "{out:?}");
    }
}

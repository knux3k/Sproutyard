//! A middle library (decision 0993): the same body cut into fewer, larger places. This module
//! finds which middle place each place of the full library lies in, so a limb a body ends
//! stays ended when its copies draw from the middle one.
//!
//! Ownership: [`homes`] borrows both libraries and returns a new list; nothing is kept.

use crate::MeshData;
use crate::parts::{PartLibrary, Place};
use glam::Vec3;

/// Points tried on each place; a place's home is where most of them lie.
const SAMPLES: usize = 9;

/// Per place of `full`, the place of `mid` its surface lies in. A group's home is its smaller
/// places'. Refuses a place with no clear home (under two thirds of its points in one middle
/// place) and a group whose smaller places lie in different ones: a middle place must be a
/// union of whole places and groups.
pub fn homes(full: &PartLibrary, mid: &PartLibrary) -> Result<Vec<u32>, String> {
    let targets: Vec<Target> = mid
        .places
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.surface.indices.is_empty())
        .map(|(i, p)| Target::new(i as u32, &p.surface))
        .collect();
    if targets.is_empty() {
        return Err("the middle library has no surface".into());
    }
    let mut out = vec![0u32; full.places.len()];
    for (i, p) in full.places.iter().enumerate() {
        if p.children.is_empty() {
            out[i] = home(p, &targets, mid)?;
        }
    }
    for (i, p) in full.places.iter().enumerate() {
        let Some(&first) = p.children.first() else {
            continue;
        };
        let at = out[first as usize];
        if let Some(&other) = p.children.iter().find(|&&c| out[c as usize] != at) {
            return Err(format!(
                "group `{}` lies across the middle places `{}` and `{}`",
                p.name, mid.places[at as usize].name, mid.places[out[other as usize] as usize].name
            ));
        }
        out[i] = at;
    }
    Ok(out)
}

/// One middle place's surface: its triangles and its box.
struct Target {
    place: u32,
    triangles: Vec<[Vec3; 3]>,
    low: Vec3,
    high: Vec3,
}

fn triangles(m: &MeshData) -> impl Iterator<Item = [Vec3; 3]> + '_ {
    let at = |i: u32| m.positions.get(i as usize).copied().map(Vec3::from);
    m.indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(move |t| Some([at(t[0])?, at(t[1])?, at(t[2])?]))
}

impl Target {
    fn new(place: u32, m: &MeshData) -> Self {
        let triangles: Vec<[Vec3; 3]> = triangles(m).collect();
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for p in triangles.iter().flatten() {
            low = low.min(*p);
            high = high.max(*p);
        }
        Self {
            place,
            triangles,
            low,
            high,
        }
    }

    /// Squared distance from `p` to the box: never more than to a triangle in it.
    fn box_distance(&self, p: Vec3) -> f32 {
        p.distance_squared(p.clamp(self.low, self.high))
    }
}

fn home(p: &Place, targets: &[Target], mid: &PartLibrary) -> Result<u32, String> {
    // Triangle centres, never edge points: those lie in two places at once.
    let centres: Vec<Vec3> = triangles(&p.surface)
        .map(|t| (t[0] + t[1] + t[2]) / 3.0)
        .collect();
    if centres.is_empty() {
        return Err(format!("place `{}` has no surface", p.name));
    }
    let tried = centres.len().min(SAMPLES);
    let mut votes: Vec<(u32, usize)> = Vec::new();
    for k in 0..tried {
        let at = nearest(centres[k * centres.len() / tried], targets);
        match votes.iter_mut().find(|v| v.0 == at) {
            Some(v) => v.1 += 1,
            None => votes.push((at, 1)),
        }
    }
    votes.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let name = |v: (u32, usize)| &mid.places[v.0 as usize].name;
    match votes[..] {
        [best, second, ..] if best.1 * 3 < tried * 2 => Err(format!(
            "place `{}` lies across the middle places `{}` and `{}`",
            p.name,
            name(best),
            name(second)
        )),
        [best, ..] => Ok(best.0),
        [] => Err(format!("place `{}` has no surface", p.name)),
    }
}

/// The middle place whose surface is nearest `p`; the first of equals.
fn nearest(p: Vec3, targets: &[Target]) -> u32 {
    let mut best = (f32::INFINITY, 0);
    for t in targets {
        if t.box_distance(p) >= best.0 {
            continue;
        }
        for tri in &t.triangles {
            let d = p.distance_squared(closest(p, *tri));
            if d < best.0 {
                best = (d, t.place);
            }
        }
    }
    best.1
}

/// The point of triangle `t` nearest `p`: inside it, or on the nearest side.
fn closest(p: Vec3, t: [Vec3; 3]) -> Vec3 {
    let [a, b, c] = t;
    let n = (b - a).cross(c - a);
    let area = n.length_squared();
    if area > 0.0 {
        let inside = [(a, b), (b, c), (c, a)]
            .iter()
            .all(|&(u, v)| (v - u).cross(p - u).dot(n) >= 0.0);
        if inside {
            return p - n * ((p - a).dot(n) / area);
        }
    }
    let on = |u: Vec3, v: Vec3| {
        let side = v - u;
        let long = side.length_squared();
        let k = if long > 0.0 {
            ((p - u).dot(side) / long).clamp(0.0, 1.0)
        } else {
            0.0
        };
        u + side * k
    };
    let mut best = on(a, b);
    for q in [on(b, c), on(c, a)] {
        if p.distance_squared(q) < p.distance_squared(best) {
            best = q;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip of quads up the y axis from `y0` to `y1`, one per 0.1.
    fn strip(y0: f32, y1: f32) -> MeshData {
        let n = ((y1 - y0) / 0.1).round() as u32;
        let mut m = MeshData::default();
        for i in 0..=n {
            let y = y0 + (y1 - y0) * i as f32 / n as f32;
            m.positions.extend([[0.0, y, 0.0], [0.3, y, 0.0]]);
        }
        for i in 0..n {
            let o = 2 * i;
            m.indices.extend([o, o + 1, o + 2, o + 1, o + 3, o + 2]);
        }
        m
    }

    fn library(pieces: &[(&str, f32, f32)], groups: &[(&str, &[u32])]) -> PartLibrary {
        let place = |name: &str, surface, children| Place {
            name: name.into(),
            surface,
            variants: Vec::new(),
            children,
            past: Vec::new(),
            worn: Default::default(),
            covers: Vec::new(),
        };
        let mut places: Vec<Place> = pieces
            .iter()
            .map(|&(n, a, b)| place(n, strip(a, b), Vec::new()))
            .collect();
        places.extend(
            groups
                .iter()
                .map(|(n, c)| place(n, MeshData::default(), c.to_vec())),
        );
        PartLibrary {
            places,
            ..Default::default()
        }
    }

    #[test]
    fn each_place_finds_the_middle_place_it_lies_in() {
        let full = library(
            &[("a", 0.0, 0.2), ("b", 0.2, 0.5), ("c", 0.5, 0.6), ("d", 0.6, 1.0)],
            &[("ab", &[0, 1])],
        );
        let mid = library(&[("lower", 0.0, 0.5), ("upper", 0.5, 1.0)], &[]);
        assert_eq!(homes(&full, &mid).unwrap(), [0, 0, 1, 1, 0]);
    }

    #[test]
    fn a_place_or_group_across_two_middle_places_is_refused_by_name() {
        let mid = library(&[("lower", 0.0, 0.5), ("upper", 0.5, 1.0)], &[]);
        let place = homes(&library(&[("wide", 0.2, 0.8)], &[]), &mid).unwrap_err();
        assert!(place.contains("`wide`") && place.contains("`lower`"), "{place}");
        let full = library(&[("a", 0.0, 0.5), ("b", 0.5, 1.0)], &[("ab", &[0, 1])]);
        let group = homes(&full, &mid).unwrap_err();
        assert!(group.contains("group `ab`"), "{group}");
    }
}

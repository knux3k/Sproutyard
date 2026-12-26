//! Instances whose surfaces can meet keep frame order when a draw is put near to far
//! (decision 0905). The depth test keeps the last drawn of fragments at equal depth, and
//! fragments have equal depth only where two surfaces share a point, so frame order decides
//! only between instances whose boxes meet. Every such pair keeps its frame order, and the
//! rest stays near to far as far as those pairs allow, so every picture is the one frame
//! order draws, however the camera moves.

use super::shared::BuildFast;
use glam::{IVec3, Mat4, Vec3};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// Box tests allowed per instance before a draw gives up and keeps frame order: a draw of
/// many small copies and one huge one would cost a test per pair.
const TESTS_PER_INSTANCE: usize = 32;

/// Cells a place's box is compared with: its own and the 13 neighbours that come after it
/// (the other 13 compare with it from their side).
const AHEAD: [[i32; 3]; 13] = [
    [1, 0, 0],
    [-1, 1, 0],
    [0, 1, 0],
    [1, 1, 0],
    [-1, -1, 1],
    [0, -1, 1],
    [1, -1, 1],
    [-1, 0, 1],
    [0, 0, 1],
    [1, 0, 1],
    [-1, 1, 1],
    [0, 1, 1],
    [1, 1, 1],
];

/// Arrays reused from frame to frame.
#[derive(Default)]
pub(super) struct Ties {
    /// Each instance's box in the world (min, max), by place in near-to-far order.
    boxes: Vec<(Vec3, Vec3)>,
    /// (cell, place) sorted, a cell being where the box's low corner lies on a grid as
    /// coarse as the largest box; and each cell's run in it.
    cells: Vec<(u64, u32)>,
    runs: HashMap<u64, (u32, u32), BuildFast>,
    /// Pairs of places that can tie, the one earlier in frame order first; and how many
    /// such pairs each place still waits for.
    pairs: Vec<(u32, u32)>,
    waits: Vec<u32>,
    /// Places ready to go, nearest first.
    ready: BinaryHeap<Reverse<u32>>,
    moved: Vec<(u64, u32, u8)>,
}

/// The world box (min, max) of the part box `extent` placed by `model`.
pub(super) fn world_box(extent: (Vec3, Vec3), model: &Mat4) -> (Vec3, Vec3) {
    let centre = model.transform_point3((extent.0 + extent.1) * 0.5);
    let half = (extent.1 - extent.0) * 0.5;
    let reach = model.x_axis.truncate().abs() * half.x
        + model.y_axis.truncate().abs() * half.y
        + model.z_axis.truncate().abs() * half.z;
    (centre - reach, centre + reach)
}

/// Whether two boxes meet, touching included (up to float rounding): only then can they
/// hold a point of two surfaces. Boxes that only touch count too, since faces that meet at
/// an edge (a floor tile's top and the side of the block on the next tile) have equal
/// depths along it.
fn can_tie(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    let far =
        a.0.abs()
            .max(a.1.abs())
            .max(b.0.abs())
            .max(b.1.abs())
            .max_element();
    let eps = 1e-5 * far.max(1.0);
    (a.0 - eps).cmple(b.1).all() && (b.0 - eps).cmple(a.1).all()
}

/// A float's bits as a number that sorts as the float does (a NaN goes to one end).
pub(super) fn sortable(d: f32) -> u32 {
    let b = d.to_bits();
    if b >> 31 == 1 { !b } else { b | 1 << 31 }
}

/// A cell's coordinates in one number, 21 bits each (cells that wrap onto one number are
/// only compared more often).
fn cell_key(c: IVec3) -> u64 {
    let bits = |v: i32| u64::from(v as u32 & 0x1f_ffff);
    bits(c.x) << 42 | bits(c.y) << 21 | bits(c.z)
}

impl Ties {
    /// Reorders `order` (sort key, tag, shadow map bits; near to far) so that every two
    /// instances whose boxes can tie are in frame order (`tag` order), keeping the rest near
    /// to far as far as it can. `bounds` gives an instance's world box by tag. A draw that
    /// needs too many box tests keeps frame order.
    pub fn keep(&mut self, order: &mut [(u64, u32, u8)], bounds: impl Fn(u32) -> (Vec3, Vec3)) {
        let n = order.len();
        self.boxes.clear();
        self.boxes.extend(order.iter().map(|e| bounds(e.1)));
        // Boxes that meet have low corners less than a cell apart along every axis, so in
        // the same or neighbouring cells.
        let (size, far) = self.boxes.iter().fold((0.0f32, 1.0f32), |(s, f), b| {
            (
                s.max((b.1 - b.0).max_element()),
                f.max(b.0.abs().max(b.1.abs()).max_element()),
            )
        });
        let cell = (size + 4e-5 * far) * 1.001;
        let cell_of = |b: &(Vec3, Vec3)| (b.0 / cell).floor().as_ivec3();
        self.cells.clear();
        self.cells
            .extend((0..n as u32).map(|p| (cell_key(cell_of(&self.boxes[p as usize])), p)));
        self.cells.sort_unstable();
        self.runs.clear();
        let mut start = 0;
        for k in 1..=n {
            if k == n || self.cells[k].0 != self.cells[start].0 {
                self.runs.insert(self.cells[start].0, (start as u32, k as u32));
                start = k;
            }
        }
        self.pairs.clear();
        let mut tests = 0;
        let budget = TESTS_PER_INSTANCE * n;
        for (s, &(_, i)) in self.cells.iter().enumerate() {
            let a = self.boxes[i as usize];
            let c = cell_of(&a);
            let own = self.cells[s + 1..].iter().take_while(|e| e.0 == self.cells[s].0);
            let ahead = AHEAD.iter().flat_map(|d| {
                let run = self.runs.get(&cell_key(c + IVec3::from_array(*d))).copied();
                let (from, to) = run.unwrap_or((0, 0));
                self.cells[from as usize..to as usize].iter()
            });
            for &(_, j) in own.chain(ahead) {
                tests += 1;
                if tests > budget {
                    order.sort_unstable_by_key(|e| e.1);
                    return;
                }
                if can_tie(a, self.boxes[j as usize]) {
                    let later = |p: u32| order[p as usize].1;
                    self.pairs.push(if later(i) < later(j) { (i, j) } else { (j, i) });
                }
            }
        }
        if self.pairs.is_empty() {
            return;
        }
        // Near to far as far as the pairs allow: a place goes once every place it ties with
        // that comes earlier in frame order has gone (Kahn's order, nearest ready first).
        self.pairs.sort_unstable();
        self.waits.clear();
        self.waits.resize(n, 0);
        for &(_, to) in &self.pairs {
            self.waits[to as usize] += 1;
        }
        self.ready.clear();
        self.ready.extend(
            (0..n as u32)
                .filter(|&p| self.waits[p as usize] == 0)
                .map(Reverse),
        );
        self.moved.clear();
        self.moved.extend_from_slice(order);
        let mut next = 0;
        while let Some(Reverse(p)) = self.ready.pop() {
            order[next] = self.moved[p as usize];
            next += 1;
            let from = self.pairs.partition_point(|e| e.0 < p);
            for &(_, to) in self.pairs[from..].iter().take_while(|e| e.0 == p) {
                self.waits[to as usize] -= 1;
                if self.waits[to as usize] == 0 {
                    self.ready.push(Reverse(to));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(x: f32, z: f32, size: f32) -> (Vec3, Vec3) {
        (Vec3::new(x, 0.0, z), Vec3::new(x + size, 0.0, z + size))
    }

    #[test]
    fn boxes_tie_when_they_meet() {
        // Coplanar tiles that overlap, a quad on a box's face, tiles and boxes side by side.
        assert!(can_tie(flat(0.0, 0.0, 2.0), flat(1.0, 1.0, 2.0)));
        let solid = (Vec3::ZERO, Vec3::ONE);
        let decal = (Vec3::new(0.2, 1.0, 0.2), Vec3::new(0.5, 1.0, 0.5));
        assert!(can_tie(solid, decal));
        assert!(can_tie(flat(0.0, 0.0, 1.0), flat(1.0, 0.0, 1.0)));
        assert!(can_tie(
            solid,
            (Vec3::new(1.0, 0.0, 1.0), Vec3::new(2.0, 1.0, 2.0))
        ));
        // Apart, if only by a little.
        assert!(!can_tie(
            solid,
            (Vec3::new(1.001, 0.0, 0.0), Vec3::new(2.0, 1.0, 1.0))
        ));
        assert!(!can_tie(flat(0.0, 0.0, 1.0), flat(0.0, 1.01, 1.0)));
    }

    #[test]
    fn tied_instances_keep_frame_order_among_themselves() {
        // Tags 0..5 near to far as 4, 1, 3, 0, 2: tags 0, 3 and 4 overlap, 1 and 2 stand
        // alone. 0, 3 and 4 go in frame order, the others where near to far puts them.
        let boxes = [
            flat(0.0, 0.0, 2.0),
            flat(10.0, 0.0, 1.0),
            flat(20.0, 0.0, 1.0),
            flat(1.0, 1.0, 2.0),
            flat(0.5, 0.5, 2.0),
        ];
        let mut order: Vec<(u64, u32, u8)> = [4, 1, 3, 0, 2].iter().map(|&t| (0, t, t as u8)).collect();
        Ties::default().keep(&mut order, |t| boxes[t as usize]);
        let tags: Vec<u32> = order.iter().map(|e| e.1).collect();
        assert_eq!(tags, vec![1, 0, 3, 4, 2]);
        assert!(
            order.iter().all(|e| e.2 == e.1 as u8),
            "shadow map bits move with their instance"
        );
    }

    #[test]
    fn world_box_holds_a_turned_part() {
        let m = Mat4::from_rotation_y(0.7) * Mat4::from_scale(Vec3::new(2.0, 1.0, 3.0));
        let (lo, hi) = world_box((Vec3::splat(-0.5), Vec3::splat(0.5)), &m);
        for c in crate::occlusion::box_corners(Vec3::splat(-0.5), Vec3::splat(0.5), &m) {
            assert!(
                c.cmpge(lo - 1e-5).all() && c.cmple(hi + 1e-5).all(),
                "{c} outside {lo} {hi}"
            );
        }
    }

    #[test]
    fn sortable_keeps_float_order() {
        let v = [
            f32::NEG_INFINITY,
            -3.5,
            -0.0,
            0.0,
            1e-30,
            2.0,
            1e30,
            f32::INFINITY,
        ];
        for w in v.windows(2) {
            assert!(sortable(w[0]) <= sortable(w[1]), "{} {}", w[0], w[1]);
        }
        assert!(sortable(-1.0) < sortable(1.0));
    }
}

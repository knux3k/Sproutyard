//! World cells on a round world (package WLD-15, decision 0605).
//!
//! With a `RoundWorld` in the scene the cells are not squares of the XZ plane but squares of
//! the six face grids, side by side in the face strip: cell `(x, z)` is cell `(x mod n, z)`
//! of face `x / n`, `n` being `RoundWorld.face_cells`. File names, `InCell`, the state's
//! lists and `CellAccess` keep their meaning; only which cell holds a place and which cells
//! an anchor reaches change. Both are pure functions of positions, as on flat ground.
//!
//! Distance over the surface is measured in the grid of the cell's face, with the anchor
//! carried into that grid (`Sphere::on_face`, the face's grid extended past its edges): a
//! cell across an edge is as near as it is on the ground, to within the equal-angle stretch
//! (at most 1.41 near a corner). Faces behind the anchor (90 degrees or more round the
//! sphere) are never reached; an anchor's reach is checked to stay under half a face.
//!
//! Ownership in C terms: [`Faces`] is a few numbers copied by value; nothing allocates but
//! the caller's sets.

use crate::{WorldCells, cell_dist2, codes};
use bevy_ecs::prelude::*;
use engine_core::error::{Diagnostic, Result};
use engine_core::round::{FACES, RoundWorld, Sphere, check, round_world};
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use std::collections::BTreeSet;

/// The face grids of a round world as the cells module uses them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Faces {
    pub sphere: Sphere,
    /// Cells along a face side.
    pub n: i64,
    pub cell_m: f64,
}

impl Faces {
    /// The face grids of `rw` with cells of `cell_m` metres, if the sizes fit
    /// (`engine_core::round::check`).
    pub fn of(rw: &RoundWorld, cell_m: f64) -> Option<Faces> {
        if check(rw, cell_m).is_some() {
            return None;
        }
        Some(Faces {
            sphere: Sphere::new(f64::from(rw.radius_m), f64::from(rw.face_cells) * cell_m),
            n: i64::from(rw.face_cells),
            cell_m,
        })
    }

    /// The strip cell holding point `p` (metres from the planet's centre).
    pub fn cell_of(&self, p: [f64; 3]) -> (i32, i32) {
        let (f, s, t) = self.sphere.locate(p);
        let i = ((s / self.cell_m).floor() as i64).clamp(0, self.n - 1);
        let j = ((t / self.cell_m).floor() as i64).clamp(0, self.n - 1);
        // `n * 6` fits an i32 (checked at init).
        ((f as i64 * self.n + i) as i32, j as i32)
    }

    /// Adds the strip cells within `r` of the anchor at `p` to `want` and those within `k`
    /// to `keep`, measured over the surface in each face's grid.
    pub fn reach(
        &self,
        p: [f64; 3],
        r: f64,
        k: f64,
        want: &mut BTreeSet<(i32, i32)>,
        keep: &mut BTreeSet<(i32, i32)>,
    ) {
        let c = self.cell_m;
        for f in 0..FACES {
            let Some((s, t)) = self.sphere.on_face(f, p) else {
                continue;
            };
            let range = |v: f64| {
                let lo = (((v - k) / c).floor() as i64).max(0);
                let hi = (((v + k) / c).floor() as i64).min(self.n - 1);
                lo..=hi
            };
            for i in range(s) {
                for j in range(t) {
                    let d2 = cell_dist2(s, t, (i as i32, j as i32), c);
                    if d2 <= k * k {
                        let key = ((f as i64 * self.n + i) as i32, j as i32);
                        keep.insert(key);
                        if d2 <= r * r {
                            want.insert(key);
                        }
                    }
                }
            }
        }
    }
}

/// The scene's round world as face grids, if it has one with valid sizes.
pub fn faces(world: &World, cells: &WorldCells) -> Option<Faces> {
    let (_, rw, _) = round_world(world)?;
    Faces::of(&rw, f64::from(cells.cell_m))
}

fn round_error(message: String, id: Option<u64>) -> engine_core::Errors {
    let mut d = Diagnostic::error(codes::ROUND, message).component("RoundWorld");
    if let Some(id) = id {
        d = d.entity(id);
    }
    d.fix("one RoundWorld, on an entity at the origin, its face side (face_cells * WorldCells.cell_m) a quarter great circle")
        .into()
}

/// The checks `init` makes on a round world with world cells: one `RoundWorld`, at the
/// origin, with sizes that fit (`engine_core::round::check`), anchors reaching under half a
/// face.
pub fn check_round(world: &mut World, cells: &WorldCells) -> Result<()> {
    let Some((e, rw, count)) = round_world(world) else {
        return Ok(());
    };
    let id = world.get::<SceneId>(e).map(|s| s.0);
    if count > 1 {
        return Err(round_error(
            format!("{count} entities have RoundWorld; a scene has at most one"),
            id,
        ));
    }
    let at = world
        .get::<Transform>(e)
        .map_or([0.0; 3], |t| [t.translation.x, t.translation.y, t.translation.z]);
    let cell = world
        .get::<engine_core::frame::CellPosition>(e)
        .map_or([0; 3], |c| c.cell());
    if at != [0.0; 3] || cell != [0; 3] {
        return Err(round_error(
            "the RoundWorld entity must be at the origin (its centre is the planet's)".into(),
            id,
        ));
    }
    let cell_m = f64::from(cells.cell_m);
    if let Some(msg) = check(&rw, cell_m) {
        return Err(round_error(msg, id));
    }
    let side = f64::from(rw.face_cells) * cell_m;
    let mut q = world.query::<(&SceneId, &crate::StreamAnchor)>();
    for (aid, a) in q.iter(world) {
        if f64::from(a.radius + a.keep) >= side * 0.5 {
            return Err(Diagnostic::error(
                codes::ANCHOR,
                format!(
                    "radius + keep = {} m on a round world whose face side is {side} m; it must be under half a face",
                    a.radius + a.keep
                ),
            )
            .entity(aid.0)
            .component("StreamAnchor")
            .into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faces() -> Faces {
        // A 1,000 m planet, 16 cells of 98 m a face (1,568 m, a quarter circle is 1,570.8).
        Faces {
            sphere: Sphere::new(1000.0, 16.0 * 98.0),
            n: 16,
            cell_m: 98.0,
        }
    }

    #[test]
    fn cells_are_in_the_strip() {
        let f = faces();
        // The middle of face 2 (+Y) is column 2 * 16 + 8.
        assert_eq!(f.cell_of([0.0, 1000.0, 0.0]), (40, 8));
        assert_eq!(f.cell_of([-1000.0, 0.0, 0.0]).0 / 16, 1);
        assert_eq!(f.cell_of([0.0, 0.0, -990.0]).0 / 16, 5);
    }

    #[test]
    fn reach_crosses_an_edge() {
        let f = faces();
        // An anchor on face 2 near its +X edge reaches cells of face 0 (+X).
        let p = f.sphere.point_at(2, 1560.0, 784.0, 0.0);
        let (mut want, mut keep) = (BTreeSet::new(), BTreeSet::new());
        f.reach(p, 150.0, 200.0, &mut want, &mut keep);
        assert!(want.iter().any(|c| c.0 / 16 == 2));
        assert!(want.iter().any(|c| c.0 / 16 == 0), "{want:?}");
        assert!(want.is_subset(&keep));
        // A cell straight across the edge is wanted on both sides.
        let mine = f.cell_of(p);
        assert!(want.contains(&mine));
    }
}

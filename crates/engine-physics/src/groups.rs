//! Physics far from the origin (package WLD-12, decision 0379): one physics world per group of
//! live cells, each with its own origin.
//!
//! A world with cell positions (a [`CellFrame`]: `WorldCells` is on) does not run one physics
//! world in absolute coordinates, which would be as coarse as 6 cm a step 1,000 km out.
//! Instead each anchor of the world cells module makes the cells within its load radius live
//! for physics; anchors whose boxes of cells touch form one group; each group has a physics
//! world whose origin is a whole cell near its anchors. A body is in the group whose cells
//! hold its `CellPosition` (children are in their parent's cell); its `Transform` is put into
//! the group's frame (a few kilometres at most) for the step and back after it. A body in no
//! group is asleep: it has no physics body, and its `Transform`, `Velocity` and
//! `AngularVelocity` keep their values until a group reaches it again.
//!
//! The group of the lowest anchor id is the [`Physics`] resource, so queries, game bodies and
//! fluids read it as before; the others live in [`PhysicsGroups`]. A group keeps its origin
//! while its first anchor stays within [`REORIGIN`] cells of it; past that the group's world
//! is built again around the anchor (its bodies keep their velocities, as a reload does).
//!
//! Putting a place into a group's frame rounds once. So that a body at rest is not moved by
//! that rounding every tick (which would wake it), the frame-to-cell conversion remembers, per
//! body, the exact place it wrote back (in `f64` metres from the origin) and the group-frame
//! value it came from; the next tick uses that value again while the place is unchanged. The
//! memory is saved in snapshots with the worlds.
//!
//! Ownership in C terms: [`PhysicsGroups`] is one heap struct owned by the ECS world, holding
//! the far groups' Rapier worlds by value in a sorted map (a tree of boxed structs). During
//! the step each group's world is moved out of the map into a local (a move, not a copy),
//! stepped with the ECS world borrowed mutably, and moved back.

use crate::{BodyTracking, Physics, PhysicsMode, PhysicsSettings, Pushes, StepInput, dims, run_step};
use bevy_ecs::prelude::*;
use engine_core::frame::{CellFrame, CellPoint, CellPosition, FrameAnchor};
use engine_core::spatial::{Transform, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Cells a group's first anchor may move from the group's origin (on any axis) before the
/// group's world is built again around it. With cells of 1 km and a load radius of 2 km a
/// body is then at most about 7 km from its world's origin: steps under 0.5 mm.
pub const REORIGIN: i32 = 4;

/// A far group: its origin cell and its physics world.
pub struct FarGroup {
    pub origin: [i32; 3],
    pub physics: Physics,
    /// Not saved: rebuilt on load (with `adopt` set, as the main world's).
    pub(crate) track: BodyTracking,
}

/// The exact place a body was written back to, and the group-frame translation it came from.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Written {
    /// The group's origin cell the frame value is in.
    pub origin: [i32; 3],
    pub at: [f64; 3],
    pub frame: [f32; 3],
}

/// The groups of a world with cell positions. Not a scene resource: rebuilt from the anchors
/// and carried in snapshots.
#[derive(Resource, Default)]
pub struct PhysicsGroups {
    /// False until the first grouped step: the world built at load (in raw offsets) is then
    /// emptied, and bodies come back group by group.
    pub ready: bool,
    /// Key (lowest anchor id) and origin of the group whose world is the [`Physics`] resource.
    pub main: Option<(u64, [i32; 3])>,
    /// The other groups, by key.
    pub far: BTreeMap<u64, FarGroup>,
    /// Per body: where it was written back (see the module text).
    pub written: BTreeMap<u64, Written>,
}

/// A group planned for this tick: its key, its first anchor's cell and its boxes of cells.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub key: u64,
    pub anchor: [i32; 3],
    pub boxes: Vec<([i32; 3], [i32; 3])>,
}

impl Plan {
    pub fn holds(&self, c: [i32; 3]) -> bool {
        self.boxes
            .iter()
            .any(|(lo, hi)| (0..3).all(|i| lo[i] <= c[i] && c[i] <= hi[i]))
    }
}

fn touch(a: &([i32; 3], [i32; 3]), b: &([i32; 3], [i32; 3])) -> bool {
    (0..3).all(|i| a.0[i] <= b.1[i].saturating_add(1) && b.0[i] <= a.1[i].saturating_add(1))
}

/// Groups the anchors (in id order): anchors whose boxes of live cells touch, directly or
/// through others, are one group, keyed by its lowest anchor id. Groups come out by key.
pub fn plan(anchors: &[FrameAnchor]) -> Vec<Plan> {
    let boxes: Vec<([i32; 3], [i32; 3])> = anchors
        .iter()
        .map(|a| {
            (
                a.cell.map(|c| c.saturating_sub(a.reach)),
                a.cell.map(|c| c.saturating_add(a.reach)),
            )
        })
        .collect();
    // Union-find over at most 256 anchors (MAX_ANCHORS): quadratic is fine.
    let mut root: Vec<usize> = (0..anchors.len()).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    for i in 0..anchors.len() {
        for j in i + 1..anchors.len() {
            if touch(&boxes[i], &boxes[j]) {
                let (a, b) = (find(&mut root, i), find(&mut root, j));
                // The lower index (the lower id: anchors are in id order) stays the root.
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                root[hi] = lo;
            }
        }
    }
    let mut plans: BTreeMap<usize, Plan> = BTreeMap::new();
    for (i, a) in anchors.iter().enumerate() {
        let r = find(&mut root, i);
        let p = plans.entry(r).or_insert_with(|| Plan {
            key: a.id,
            anchor: a.cell,
            boxes: Vec::new(),
        });
        p.boxes.push(boxes[i]);
    }
    let mut out: Vec<Plan> = plans.into_values().collect();
    out.sort_by_key(|p| p.key);
    out
}

/// An empty physics world of the scene's kind.
fn empty(world: &mut World, step: &StepInput, track: &mut BodyTracking) -> Option<Physics> {
    let mode = world.get_resource::<PhysicsSettings>()?.mode;
    let none = BTreeMap::new();
    Some(match mode {
        PhysicsMode::Dim3 => Physics::D3(Arc::new(dims::d3::build(world, &none, &step.dir, track).ok()?)),
        PhysicsMode::Dim2 => Physics::D2(Arc::new(dims::d2::build(world, &none, &step.dir, track).ok()?)),
    })
}

/// A world and its tracking, taken out for one group's step.
struct Taken {
    origin: [i32; 3],
    physics: Physics,
    track: BodyTracking,
}

/// The grouped physics step (see the module text).
pub(crate) fn tick(world: &mut World, frame: &CellFrame, q: &mut crate::TickQueries) {
    let Some(main) = world.remove_resource::<Physics>() else {
        return;
    };
    let main_track = world.remove_resource::<BodyTracking>().unwrap_or_default();
    let mut groups = world.remove_resource::<PhysicsGroups>().unwrap_or_default();
    let step = StepInput::read(world);
    let cell_m = frame.cell_m;

    // Every world there is, by key. The first grouped step drops the world built at load.
    let mut pool: BTreeMap<u64, Taken> = BTreeMap::new();
    if groups.ready {
        if let Some((key, origin)) = groups.main {
            pool.insert(
                key,
                Taken {
                    origin,
                    physics: main,
                    track: main_track,
                },
            );
        }
        for (key, g) in std::mem::take(&mut groups.far) {
            pool.insert(
                key,
                Taken {
                    origin: g.origin,
                    physics: g.physics,
                    track: g.track,
                },
            );
        }
    } else {
        drop(main);
        drop(main_track);
        groups.far.clear();
        groups.written.clear();
        groups.ready = true;
    }

    let ids = q.scene_ids(world);
    let cells = cells_of(world, &ids);
    let (joints, pushes) = crate::gather(world, q);
    let plans = plan(&frame.anchors);
    let mut done: Vec<(u64, Taken)> = Vec::with_capacity(plans.len());
    let mut written = BTreeMap::new();
    for p in &plans {
        let mut taken = match pool.remove(&p.key) {
            Some(t) if (0..3).all(|i| (p.anchor[i] - t.origin[i]).abs() <= REORIGIN) => t,
            _ => {
                let mut track = BodyTracking::default();
                let Some(physics) = empty(world, &step, &mut track) else {
                    continue;
                };
                Taken {
                    origin: p.anchor,
                    physics,
                    track,
                }
            }
        };
        let members: BTreeMap<u64, Entity> = ids
            .iter()
            .filter(|(id, _)| cells.get(id).is_some_and(|c| p.holds(*c)))
            .map(|(id, e)| (*id, *e))
            .collect();
        let mine = |id: &u64| members.contains_key(id);
        let joints_here: Vec<_> = joints.iter().filter(|(id, _)| mine(id)).copied().collect();
        let pushes_here = Pushes {
            forces: pushes
                .forces
                .iter()
                .filter(|(id, ..)| mine(id))
                .copied()
                .collect(),
            steady: pushes
                .steady
                .iter()
                .filter(|(id, ..)| mine(id))
                .copied()
                .collect(),
            impulses: pushes
                .impulses
                .iter()
                .filter(|(id, ..)| mine(id))
                .copied()
                .collect(),
        };
        let physical = physical(world, &members);
        let shifts = into_frame(world, &physical, &cells, taken.origin, cell_m, &groups.written);
        run_step(
            world,
            &mut taken.physics,
            &mut taken.track,
            &members,
            (&joints_here, pushes_here),
            &step,
        );
        out_of_frame(
            world,
            &physical,
            &cells,
            (taken.origin, &shifts),
            cell_m,
            &mut written,
        );
        done.push((p.key, taken));
    }
    // Groups that ended: their worlds go, their bodies sleep in their components.
    drop(pool);
    groups.written = written;
    groups.main = None;
    let mut first = true;
    for (key, t) in done {
        if first {
            first = false;
            groups.main = Some((key, t.origin));
            world.insert_resource(t.physics);
            world.insert_resource(t.track);
        } else {
            groups.far.insert(
                key,
                FarGroup {
                    origin: t.origin,
                    physics: t.physics,
                    track: t.track,
                },
            );
        }
    }
    if first {
        // No anchor: every body sleeps; an empty world keeps queries answering.
        let mut track = BodyTracking::default();
        if let Some(physics) = empty(world, &step, &mut track) {
            world.insert_resource(physics);
            world.insert_resource(track);
        }
    }
    world.insert_resource(groups);
}

/// The members physics reads a place from: bodies, colliders, joints and point gravity. Only
/// these are put into the group's frame; every other entity is left alone.
fn physical(world: &World, members: &BTreeMap<u64, Entity>) -> BTreeMap<u64, Entity> {
    use crate::components::{Collider, Joint, RigidBody};
    use crate::planet::{GravityWell, GravityZone, SphereFluid};
    members
        .iter()
        .filter(|(_, e)| {
            let r = world.entity(**e);
            r.contains::<Collider>()
                || r.contains::<RigidBody>()
                || r.contains::<Joint>()
                || r.contains::<GravityWell>()
                || r.contains::<GravityZone>()
                || r.contains::<SphereFluid>()
        })
        .map(|(id, e)| (*id, *e))
        .collect()
}

/// The cell of each entity of `ids`: its `CellPosition` (children carry their parent's), or
/// zero.
fn cells_of(world: &World, ids: &BTreeMap<u64, Entity>) -> BTreeMap<u64, [i32; 3]> {
    ids.iter()
        .map(|(id, e)| (*id, world.get::<CellPosition>(*e).map_or([0; 3], |c| c.cell())))
        .collect()
}

/// Puts the members' translations into the group's frame. Returns each member's offset from
/// the group's origin cell, in metres, for the way back.
fn into_frame(
    world: &mut World,
    members: &BTreeMap<u64, Entity>,
    cells: &BTreeMap<u64, [i32; 3]>,
    origin: [i32; 3],
    cell_m: f32,
    written: &BTreeMap<u64, Written>,
) -> BTreeMap<u64, [i32; 3]> {
    let mut rel = BTreeMap::new();
    for (id, e) in members {
        let cell = cells.get(id).copied().unwrap_or([0; 3]);
        let d = std::array::from_fn(|i| cell[i].saturating_sub(origin[i]));
        rel.insert(*id, d);
        if d == [0; 3] && !written.contains_key(id) {
            continue;
        }
        let Some(mut t) = world.get_mut::<Transform>(*e) else {
            continue;
        };
        let here = CellPoint::new(cell, [t.translation.x, t.translation.y, t.translation.z]);
        let at = here.absolute(cell_m);
        let frame = match written.get(id) {
            // Unchanged since physics wrote it: the exact value physics had.
            Some(w) if w.at == at && w.origin == origin => w.frame,
            _ => here.minus(&CellPoint::new(origin, [0.0; 3]), cell_m),
        };
        let v = Vec3::new(frame[0], frame[1], frame[2]);
        if t.translation != v {
            t.translation = v;
        }
    }
    rel
}

/// Puts the members' translations back into their cells, remembering what was written.
fn out_of_frame(
    world: &mut World,
    members: &BTreeMap<u64, Entity>,
    cells: &BTreeMap<u64, [i32; 3]>,
    (origin, rel): ([i32; 3], &BTreeMap<u64, [i32; 3]>),
    cell_m: f32,
    written: &mut BTreeMap<u64, Written>,
) {
    for (id, e) in members {
        let d = rel.get(id).copied().unwrap_or([0; 3]);
        let cell = cells.get(id).copied().unwrap_or([0; 3]);
        let Some(mut t) = world.get_mut::<Transform>(*e) else {
            continue;
        };
        let frame = [t.translation.x, t.translation.y, t.translation.z];
        if d == [0; 3] {
            // In the origin cell the frame is the cell: nothing to convert or remember.
            continue;
        }
        // Back into the entity's own cell: the frame point minus the whole cells, in f64.
        let back = CellPoint::new([0; 3], frame).minus(&CellPoint::new(d, [0.0; 3]), cell_m);
        let v = Vec3::new(back[0], back[1], back[2]);
        if t.translation != v {
            t.translation = v;
        }
        written.insert(
            *id,
            Written {
                origin,
                at: CellPoint::new(cell, back).absolute(cell_m),
                frame,
            },
        );
    }
}

/// What a snapshot keeps of the groups, taken on the tick's thread: references to the far
/// worlds and a copy of the written places (a few words a body).
pub(crate) struct Saved {
    main: Option<(u64, [i32; 3])>,
    written: BTreeMap<u64, Written>,
    far: Vec<(u64, [i32; 3], Physics)>,
}

impl Saved {
    pub(crate) fn of(g: &PhysicsGroups) -> Self {
        Self {
            main: g.main,
            // The next step replaces the map, so the save needs its own.
            written: g.written.clone(),
            far: g
                .far
                .iter()
                .map(|(key, f)| (*key, f.origin, f.physics.clone())) // a reference each
                .collect(),
        }
    }

    /// Snapshot bytes: the main group's key and origin, the written places, and the far
    /// groups (origin and world each, length-prefixed).
    pub(crate) fn bytes(&self) -> Option<Vec<u8>> {
        #[derive(Serialize)]
        struct Head<'a> {
            main: Option<(u64, [i32; 3])>,
            written: &'a BTreeMap<u64, Written>,
            far: Vec<(u64, [i32; 3], Vec<u8>)>,
        }
        let mut far = Vec::with_capacity(self.far.len());
        for (key, origin, physics) in &self.far {
            far.push((*key, *origin, crate::physics_bytes(physics)?));
        }
        postcard::to_allocvec(&Head {
            main: self.main,
            written: &self.written,
            far,
        })
        .ok()
    }
}

/// Reads [`Saved::bytes`].
pub(crate) fn load(bytes: &[u8]) -> Result<PhysicsGroups, postcard::Error> {
    #[derive(Deserialize)]
    struct Head {
        main: Option<(u64, [i32; 3])>,
        written: BTreeMap<u64, Written>,
        far: Vec<(u64, [i32; 3], Vec<u8>)>,
    }
    let head: Head = postcard::from_bytes(bytes)?;
    let mut far = BTreeMap::new();
    for (key, origin, b) in head.far {
        far.insert(
            key,
            FarGroup {
                origin,
                physics: crate::physics_from(&b)?,
                track: BodyTracking {
                    adopt: true,
                    adopt_joints: true,
                    ..Default::default()
                },
            },
        );
    }
    Ok(PhysicsGroups {
        ready: true,
        main: head.main,
        far,
        written: head.written,
    })
}

/// [`engine_core::frame::CellRayCaster`]: casts in the world of the group whose origin is
/// nearest the start (on the worst axis; the main group on a tie), in that group's frame, and
/// gives the hit point back in the start's cell.
pub(crate) fn raycast(
    world: &World,
    from: CellPoint,
    dir: [f32; 3],
    max: f32,
    filter: engine_core::module::RayFilter,
) -> Option<engine_core::module::RayHit> {
    let cell_m = engine_core::frame::cell_m(world)?;
    let groups = world.get_resource::<PhysicsGroups>();
    let far = |o: [i32; 3]| {
        (0..3)
            .map(|i| (i64::from(o[i]) - i64::from(from.cell[i])).abs())
            .max()
            .unwrap_or(0)
    };
    let mut best: Option<([i32; 3], &Physics)> =
        match (groups.and_then(|g| g.main), world.get_resource::<Physics>()) {
            (Some((_, o)), Some(p)) => Some((o, p)),
            (None, Some(p)) => Some(([0; 3], p)),
            _ => None,
        };
    if let Some(g) = groups {
        for f in g.far.values() {
            if best.is_none_or(|(o, _)| far(f.origin) < far(o)) {
                best = Some((f.origin, &f.physics));
            }
        }
    }
    let (origin, physics) = best?;
    let start = from.minus(&CellPoint::new(origin, [0.0; 3]), cell_m);
    let mut hit = crate::raycast_in(physics, start, dir, max, filter)?;
    hit.point = CellPoint::new(origin, hit.point).minus(&CellPoint::new(from.cell, [0.0; 3]), cell_m);
    Some(hit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(id: u64, cell: [i32; 3], reach: i32) -> FrameAnchor {
        FrameAnchor { id, cell, reach }
    }

    #[test]
    fn touching_anchors_share_a_group() {
        let p = plan(&[a(3, [0, 0, 0], 1), a(7, [3, 0, 0], 1), a(9, [5000, 0, 0], 2)]);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].key, p[0].boxes.len()), (3, 2));
        assert!(p[0].holds([4, 1, -1]) && !p[0].holds([5, 0, 0]));
        assert_eq!(p[1].key, 9);
        assert!(p[1].holds([4998, -2, 2]));
        // Linked through a third anchor.
        let p = plan(&[a(1, [0, 0, 0], 1), a(2, [6, 0, 0], 1), a(5, [3, 0, 0], 1)]);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].key, 1);
    }
}

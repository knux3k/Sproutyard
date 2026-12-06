//! The parts of PHY-4's shapes that do not depend on 2D or 3D (decisions 0475, 0476): height
//! grids, the content key of a convex split, and where a compound body's parts and offset
//! colliders sit.

use crate::components::ColliderOffset;
use bevy_ecs::entity::Entity;
use bevy_ecs::world::World;
use marionette_core::hierarchy::{ChildOf, compose};
use marionette_core::mesh::GameMeshes;
use marionette_core::spatial::{Quat, Transform, Vec3};
use std::collections::BTreeMap;
use std::path::Path;

/// Heights row after row: `rows` rows along +Z of `cols` values along +X. Owns its values
/// (the backend turns them into Rapier's own layout, which it keeps).
pub(crate) struct Grid {
    pub rows: usize,
    pub cols: usize,
    pub values: Vec<f32>,
}

/// The heights a `HeightField` names: an image (values 0 to 1) or `mesh:<name>`, a game mesh
/// laid out as `GameMesh::grid` lays it out (vertex y as it is). The grid needs at least
/// `min_rows` rows and two columns, and every value must be finite: the physics library
/// stops the process on a smaller grid instead of returning an error.
pub(crate) fn heights(
    source: &str,
    dir: &Path,
    meshes: Option<&GameMeshes>,
    min_rows: usize,
) -> Result<Grid, String> {
    let grid = match marionette_core::mesh::mesh_name(source) {
        Some(name) => {
            let m = meshes
                .and_then(|g| g.get(name))
                .ok_or_else(|| format!("no game mesh `{name}` (store it in GameMeshes first)"))?;
            // A grid's first row is the run of vertices at the first vertex's z, bit for bit.
            let z0 = m.positions.first().map(|p| p[2].to_bits());
            let cols = m
                .positions
                .iter()
                .take_while(|p| Some(p[2].to_bits()) == z0)
                .count();
            let rows = m.positions.len().checked_div(cols).unwrap_or(0);
            if cols == 0 || rows * cols != m.positions.len() {
                return Err(format!(
                    "game mesh `{name}` is not a grid of rows along +Z (make it with GameMesh::grid)"
                ));
            }
            Grid {
                rows,
                cols,
                values: m.positions.iter().map(|p| p[1]).collect(),
            }
        }
        None => {
            let g = marionette_assets::load_heights(source, dir)?;
            Grid {
                rows: g.height as usize,
                cols: g.width as usize,
                values: g.values,
            }
        }
    };
    if grid.rows < min_rows || grid.cols < 2 {
        return Err(format!(
            "height field `{source}` has {} by {} heights; it needs at least {min_rows} rows of 2",
            grid.rows, grid.cols
        ));
    }
    if !grid.values.iter().all(|v| v.is_finite()) {
        return Err(format!(
            "height field `{source}` has a height that is not a finite number"
        ));
    }
    Ok(grid)
}

/// The cache key of a convex split: FNV-1a over the scaled vertices' bits, the triangles and
/// the piece limit. Equal input bits give equal keys on every machine.
pub(crate) fn content_key(points: &[[f32; 3]], tris: &[[u32; 3]], max_parts: u32) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |word: u32| {
        for b in word.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    eat(max_parts);
    eat(points.len() as u32);
    points.iter().flatten().for_each(|c| eat(c.to_bits()));
    tris.iter().flatten().for_each(|&i| eat(i));
    h
}

/// How many `ChildOf` links physics follows looking for a part's body. Scenes refuse cycles
/// at load; this only bounds the walk if a script makes one at run time.
const MAX_DEPTH: usize = 64;

/// Where a collider sits on its body, relative to the body's pose: `translation` and
/// `rotation` in the body's unscaled frame, `scale` the collider's own (its sizes multiply by
/// it). The `ColliderOffset` is applied.
pub(crate) struct Placement {
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

/// The collider of entity `e` with scale `scale`, moved by its `ColliderOffset` if it has
/// one. `None` without an offset, so the old path stays bit for bit as it was.
pub(crate) fn offset_only(world: &World, e: Entity, scale: Vec3) -> Option<Placement> {
    let o = world.get::<ColliderOffset>(e)?;
    let base = Transform {
        translation: Vec3::new(0.0, 0.0, 0.0),
        rotation: Quat::default(),
        scale,
    };
    Some(placement(&with_offset(&base, o)))
}

fn with_offset(t: &Transform, o: &ColliderOffset) -> Transform {
    let link = ChildOf {
        parent: marionette_core::builtin::SceneRef(0),
        translation: o.translation,
        rotation: o.rotation,
        // The offset moves the shape, it does not resize it.
        scale: Vec3::new(1.0, 1.0, 1.0),
    };
    compose(t, &link)
}

fn placement(t: &Transform) -> Placement {
    Placement {
        translation: [t.translation.x, t.translation.y, t.translation.z],
        rotation: [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
        scale: [t.scale.x, t.scale.y, t.scale.z],
    }
}

/// The body a collider on `e` joins, and where it sits on it (decision 0475): the nearest
/// entity up `e`'s `ChildOf` chain that has a `RigidBody` and is not a character, with every
/// link from that body down to `e` composed. `None` when `e` has its own `RigidBody`, has no
/// `ChildOf`, or no body is above it (`ids` holds the entities physics sees, so a body that
/// is off ends the walk too).
pub(crate) fn part_of(world: &World, ids: &BTreeMap<u64, Entity>, e: Entity) -> Option<(u64, Placement)> {
    use crate::components::{CharacterController, RigidBody};
    if world.get::<RigidBody>(e).is_some() {
        return None;
    }
    let mut links: Vec<&ChildOf> = Vec::new();
    let mut at = e;
    for _ in 0..MAX_DEPTH {
        let link = world.get::<ChildOf>(at)?;
        links.push(link);
        let parent = link.parent.0;
        at = *ids.get(&parent)?;
        if world.get::<RigidBody>(at).is_some() {
            if world.get::<CharacterController>(at).is_some() {
                return None;
            }
            let body_scale = world
                .get::<Transform>(at)
                .map_or(Vec3::new(1.0, 1.0, 1.0), |t| t.scale);
            // The body's own frame, unscaled and unturned: only its scale reaches the links,
            // as `compose` scales a child's translation by its parent's scale.
            let mut t = Transform {
                translation: Vec3::new(0.0, 0.0, 0.0),
                rotation: Quat::default(),
                scale: body_scale,
            };
            for link in links.iter().rev() {
                t = compose(&t, link);
            }
            if let Some(o) = world.get::<ColliderOffset>(e) {
                t = with_offset(&t, o);
            }
            return Some((parent, placement(&t)));
        }
    }
    None
}

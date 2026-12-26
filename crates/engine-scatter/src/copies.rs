//! Copies as rows (package WLD-17, decision 0581): take out, put back, plant, stages, finding
//! and counting, for a scatter with a [`ScatterState`].
//!
//! Every edit changes the scatter's [`Rows`] and rebuilds only the touched cell's draw data
//! and colliders in the same call, from the cell's kept placement, so what is drawn and what
//! collides follow the state in the tick it changes.
//!
//! The stage pass ([`stage_tick`]) visits the cells of each scatter with rules in slices: in
//! game tick `t` it does cells `k * n / p .. (k + 1) * n / p` with `k = t mod p`, `n` the
//! cells and `p` the scatter's period. The slice is a function of the game tick alone, so no
//! cursor is kept, every machine does the same cells in the same tick, and the work is done
//! on one thread in cell and id order whatever the thread count.
//!
//! Ownership: functions take the `ScatterWorld` resource out of the world while they work (so
//! the world can be borrowed for surface queries and colliders) and put it back; nothing is
//! kept between calls but the resource.

use crate::state::{self, Added, Changed, Rows};
use crate::{
    Cell, MAX_COLLIDERS, ModelSpec, ScatterPiece, ScatterSurface, ScatterWorld, State, model_index, regroup,
    sync_cell_colliders, sync_colliders,
};
use bevy_ecs::prelude::*;
use engine_core::builtin::SceneRef;
use engine_core::module::{RayCaster, RayFilter, ScatterAccess, ScatterFilter, ScatterPlant, ScatterRowView};
use engine_core::scene::SceneId;
use engine_core::spatial::{Model, Quat, Transform, Vec3};
use engine_core::{Registry, prefab};
use engine_physics::Physics;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;
use std::ops::ControlFlow;

/// The calls the module offers through [`ScatterAccess`].
pub const ACCESS: ScatterAccess = ScatterAccess {
    take,
    take_many,
    put,
    plant,
    plant_many,
    occupied,
    set_stage,
    set_data,
    count,
    row,
    near,
    ray,
};

/// Most rows [`near`] answers at once.
pub const MAX_FOUND: usize = 64;

/// Where a row is.
#[derive(Debug, Clone, Copy)]
enum Loc {
    /// A computed copy: its cell and placement.
    Computed(u32, crate::place::Placed),
    /// An added copy: its cell and its index in the cell's added list.
    Added(u32, usize),
}

fn entity_by_id(world: &World, id: u64) -> Option<Entity> {
    let mut q = world.try_query::<(Entity, &SceneId)>()?;
    q.iter(world).find(|(_, s)| s.0 == id).map(|(e, _)| e)
}

/// Runs `f` on the built state of scatter `id`, which must have a [`ScatterState`]. The
/// resource is out of the world meanwhile.
fn with_scatter<T>(
    world: &mut World,
    id: u64,
    f: impl FnOnce(&mut World, &mut State, bool) -> Result<T, String>,
) -> Result<T, String> {
    if !world.contains_resource::<ScatterWorld>() {
        crate::refresh(world);
    }
    let mut sw = world
        .remove_resource::<ScatterWorld>()
        .ok_or("the scatter module is not running")?;
    let physics = world.contains_resource::<Physics>();
    let out = match sw.scatters.get_mut(&id) {
        None => Err(format!("entity {id} has no Scatter")),
        Some(st) if st.rows.is_none() => Err(format!(
            "scatter {id} has no ScatterState: add one beside the Scatter to change its copies"
        )),
        Some(st) if st.failed => Err(format!("scatter {id} could not be built; see its scatter_error")),
        Some(st) => f(world, st, physics),
    };
    world.insert_resource(sw);
    out
}

/// Rebuilds cell `c`'s runs from its kept placement and the state, then the colliders.
fn rebuild(world: &mut World, id: u64, st: &mut State, c: u32, physics: bool) {
    redraw(world, st, c);
    sync_cell_colliders(world, id, st, physics, c);
}

/// [`rebuild`] without the colliders.
fn redraw(world: &World, st: &mut State, c: u32) {
    let Some(slot) = st.cells.get_mut(c as usize) else {
        return;
    };
    let mut cell = std::mem::take(slot);
    let base = std::mem::take(&mut cell.base);
    regroup(world, st, c, &mut cell, &base);
    cell.base = base;
    if let Some(slot) = st.cells.get_mut(c as usize) {
        *slot = cell;
    }
}

fn locate(st: &State, id: u64) -> Option<Loc> {
    let rows = st.rows.as_ref()?;
    let lay = &st.layout;
    if id < lay.candidates() {
        let (ix, iz) = ((id % u64::from(lay.nx)) as u32, (id / u64::from(lay.nx)) as u32);
        let c = lay.cell_index(ix / lay.per_cell, iz / lay.per_cell);
        let removed = rows.cells.get(&c).is_some_and(|r| r.is_removed(id as u32));
        if !removed
            && let Some(p) = st
                .cells
                .get(c as usize)
                .and_then(|cell| computed(cell, id as u32))
        {
            return Some(Loc::Computed(c, *p));
        }
    }
    rows.cells.iter().find_map(|(c, r)| {
        r.added
            .binary_search_by_key(&id, |a| a.id)
            .ok()
            .map(|i| Loc::Added(*c, i))
    })
}

/// The computed copy with grid index `id` in its cell, removed or not.
fn computed(cell: &Cell, id: u32) -> Option<&crate::place::Placed> {
    let k = cell
        .by_id
        .binary_search_by_key(&id, |&i| cell.base.get(i as usize).map_or(0, |p| p.id))
        .ok()?;
    cell.base.get(*cell.by_id.get(k)? as usize)
}

/// The row at `loc` as games see it.
fn view(world: &World, sid: u64, st: &State, loc: Loc) -> Option<ScatterRowView> {
    let rows = st.rows.as_ref()?;
    let (cell, row, p, stage, age, data) = match loc {
        Loc::Computed(c, p) => {
            let ch = rows
                .cells
                .get(&c)
                .and_then(|r| r.changed(p.id))
                .copied()
                .unwrap_or_default();
            (c, u64::from(p.id), p, ch.stage, ch.age, ch.data)
        }
        Loc::Added(c, i) => {
            let a = rows.cells.get(&c)?.added.get(i)?;
            (c, a.id, crate::added_placed(world, st, a), a.stage, a.age, a.data)
        }
    };
    let spec = st.models.get(model_index(&st.models, p.item, stage))?;
    Some(ScatterRowView {
        scatter: sid,
        row,
        item: u32::from(p.item),
        stage: u32::from(stage),
        age: u32::from(age),
        data,
        position: [p.pos[0] as f32, p.pos[1] as f32, p.pos[2] as f32],
        turn_degrees: p.yaw.to_degrees() as f32,
        scale: (p.scale * spec.scale) as f32,
        cell,
        distance: 0.0,
    })
}

fn yaw_quat(yaw: f64) -> Quat {
    let h = yaw * 0.5;
    Quat {
        x: 0.0,
        y: libm::sin(h) as f32,
        z: 0.0,
        w: libm::cos(h) as f32,
    }
}

/// A row out of the state, its cell not yet rebuilt.
struct Removed {
    row: ScatterRowView,
    spec: ModelSpec,
}

/// Takes `row` out of the state. `spawns`: whether the caller can spawn a prefab.
fn remove_row(
    world: &World,
    scatter: u64,
    st: &mut State,
    row: u64,
    spawns: bool,
) -> Result<Removed, String> {
    let loc = locate(st, row).ok_or(format!("scatter {scatter} has no row {row}"))?;
    let v = view(world, scatter, st, loc).ok_or(format!("scatter {scatter} has no row {row}"))?;
    let spec = st
        .models
        .get(model_index(&st.models, v.item as u16, v.stage as u16))
        .cloned() // outlives the borrow of the scatter, which is put back before spawning
        .ok_or("no model for the row")?;
    if !spec.prefab.is_empty() && !spawns {
        return Err(format!(
            "row {row}'s stage takes out as prefab `{}`, which this caller cannot spawn",
            spec.prefab
        ));
    }
    let rows = st.rows.as_mut().ok_or("no state")?;
    match loc {
        Loc::Computed(c, p) => rows.cell_mut(c).remove(p.id),
        Loc::Added(c, i) => {
            rows.cell_mut(c).added.remove(i);
        }
    }
    Ok(Removed { row: v, spec })
}

/// [`ScatterAccess::take`].
pub fn take(world: &mut World, registry: Option<&Registry>, scatter: u64, row: u64) -> Result<u64, String> {
    let taken = with_scatter(world, scatter, |world, st, physics| {
        let taken = remove_row(world, scatter, st, row, registry.is_some())?;
        rebuild(world, scatter, st, taken.row.cell, physics);
        Ok(taken)
    })?;
    stand_in(world, registry, scatter, taken)
}

/// [`ScatterAccess::take_many`].
pub fn take_many(
    world: &mut World,
    registry: Option<&Registry>,
    scatter: u64,
    rows: &[u64],
) -> Result<Vec<Result<u64, String>>, String> {
    let taken = with_scatter(world, scatter, |world, st, physics| {
        let taken: Vec<_> = rows
            .iter()
            .map(|row| remove_row(world, scatter, st, *row, registry.is_some()))
            .collect();
        let touched: BTreeSet<u32> = taken.iter().flatten().map(|t| t.row.cell).collect();
        for c in &touched {
            redraw(world, st, *c);
        }
        // At the collider cap every sync looks at the whole scatter: once then, not per cell.
        if st.capped {
            sync_colliders(world, scatter, st, physics);
        } else {
            for c in &touched {
                sync_cell_colliders(world, scatter, st, physics, *c);
            }
        }
        Ok(taken)
    })?;
    // In the order asked, so entities get the ids that single takes would give.
    Ok(taken
        .into_iter()
        .map(|t| stand_in(world, registry, scatter, t?))
        .collect())
}

/// The entity that stands for a row just taken out.
fn stand_in(
    world: &mut World,
    registry: Option<&Registry>,
    scatter: u64,
    taken: Removed,
) -> Result<u64, String> {
    let Removed { row: v, spec } = taken;
    let row = v.row;
    let piece = ScatterPiece {
        scatter: SceneRef(scatter),
        row,
        item: v.item,
        stage: v.stage,
        age: v.age,
        a: v.data[0],
        b: v.data[1],
    };
    let t = Transform {
        translation: Vec3::new(v.position[0], v.position[1], v.position[2]),
        rotation: yaw_quat(f64::from(v.turn_degrees).to_radians()),
        scale: Vec3::new(v.scale, v.scale, v.scale),
    };
    let name = format!("scatter {scatter} row {row}");
    if let Some(reg) = registry.filter(|_| !spec.prefab.is_empty()) {
        let mut overrides = serde_json::Map::new();
        overrides.insert("ScatterPiece".into(), reg.to_json(&piece));
        let req = prefab::SpawnRequest {
            file: &spec.prefab,
            at: Some(t),
            overrides: Some(&overrides),
            name: Some(&name),
        };
        let max_live = engine_core::copy::max_scene_id(world);
        match prefab::spawn(world, reg, &req, max_live) {
            Ok(placed) => {
                if let Some((id, _)) = placed.first() {
                    return Ok(*id);
                }
            }
            Err(e) => {
                // The row is out already: put it back as it was before reporting.
                let msg = e.0.first().map_or_else(String::new, |d| d.message.clone());
                let (ent, _) = engine_core::copy::spawn_scene_entity(world, None);
                world.entity_mut(ent).insert((t, piece));
                let id = world.get::<SceneId>(ent).map_or(0, |s| s.0);
                put(world, id)?;
                return Err(format!("prefab `{}`: {msg}", spec.prefab));
            }
        }
    }
    let (e, id) = engine_core::copy::spawn_scene_entity(world, Some(&name));
    let mut ent = world.entity_mut(e);
    ent.insert((
        t,
        Model {
            asset: spec.asset.clone(), // the entity owns its own copy of the asset name
        },
        piece,
    ));
    let world_item = world
        .get_resource::<ScatterWorld>()
        .and_then(|sw| sw.scatters.get(&scatter))
        .and_then(|st| st.src.items.get(v.item as usize))
        .and_then(crate::material_of);
    if let Some(m) = world_item {
        world.entity_mut(e).insert(m);
    }
    Ok(id.0)
}

/// [`ScatterAccess::put`].
pub fn put(world: &mut World, entity: u64) -> Result<u64, String> {
    let e = entity_by_id(world, entity).ok_or(format!("no entity {entity}"))?;
    let piece = *world
        .get::<ScatterPiece>(e)
        .ok_or(format!("entity {entity} is not a copy taken out of a scatter"))?;
    let t = world.get::<Transform>(e).copied().unwrap_or_default();
    let row = with_scatter(world, piece.scatter.0, |world, st, physics| {
        if locate(st, piece.row).is_some() {
            return Err(format!("row {} is already in the scatter", piece.row));
        }
        let item = u16::try_from(piece.item)
            .ok()
            .filter(|i| usize::from(*i) < st.src.items.len())
            .ok_or(format!("the scatter has no item {}", piece.item))?;
        let stage = stage16(piece.stage)?;
        let spec_scale = st
            .models
            .get(model_index(&st.models, item, stage))
            .map_or(1.0, |m| m.scale);
        // Heading from where the entity's +X points, so a tilted carry still lands upright.
        let q = t.rotation;
        let vx = 1.0 - 2.0 * (q.y * q.y + q.z * q.z);
        let vz = 2.0 * (q.x * q.z - q.w * q.y);
        let yaw = f64::from((-vz).atan2(vx));
        let a = added(
            st,
            piece.row,
            item,
            stage,
            [t.translation.x, t.translation.y, t.translation.z],
            yaw,
            f64::from(t.scale.x) / spec_scale,
        )?;
        let added = Added {
            age: u16::try_from(piece.age).unwrap_or(u16::MAX),
            data: [piece.a, piece.b],
            ..a.1
        };
        let rows = st.rows.as_mut().ok_or("no state")?;
        rows.cell_mut(a.0).add(added)?;
        rebuild(world, piece.scatter.0, st, a.0, physics);
        Ok(piece.row)
    })?;
    let mut gone = engine_core::hierarchy::descendants(world, &[entity]);
    gone.push(entity);
    for id in gone {
        if let Some(x) = entity_by_id(world, id) {
            world.despawn(x);
        }
    }
    Ok(row)
}

fn stage16(stage: u32) -> Result<u16, String> {
    u16::try_from(stage)
        .ok()
        .filter(|s| u32::from(*s) <= state::MAX_STAGE)
        .ok_or(format!("stage {stage} is above {}", state::MAX_STAGE))
}

/// An added row at world point `p` (inside the scatter's area): its cell and the row with
/// age and numbers 0.
fn added(
    st: &State,
    id: u64,
    item: u16,
    stage: u16,
    p: [f32; 3],
    yaw: f64,
    scale: f64,
) -> Result<(u32, Added), String> {
    let lay = &st.layout;
    let (x, z) = (f64::from(p[0]), f64::from(p[2]));
    let fx = libm::floor((x - lay.x0) / lay.step);
    let fz = libm::floor((z - lay.z0) / lay.step);
    if fx < 0.0 || fz < 0.0 || fx >= f64::from(lay.nx) || fz >= f64::from(lay.nz) {
        return Err(format!(
            "({:.2}, {:.2}) is outside the scatter's area",
            p[0], p[2]
        ));
    }
    if !(scale.is_finite() && scale > 0.0 && yaw.is_finite()) {
        return Err("the size must be above 0 and the turn finite".into());
    }
    let c = lay.cell_index(fx as u32 / lay.per_cell, fz as u32 / lay.per_cell);
    let mm = |v: f32, o: f32| libm::round((f64::from(v) - f64::from(o)) * 1000.0) as i64;
    let turn = libm::round(yaw.rem_euclid(TAU) / TAU * 65_536.0) as u64 % 65_536;
    Ok((
        c,
        Added {
            id,
            item,
            stage,
            age: 0,
            pos_mm: [mm(p[0], st.at[0]), mm(p[1], st.at[1]), mm(p[2], st.at[2])],
            yaw: turn as u16,
            scale_milli: libm::round(scale * 1000.0).clamp(1.0, f64::from(u32::MAX)) as u32,
            data: [0, 0],
        },
    ))
}

/// Draws the `n` rows just added to cell `c`, which sit at the end of its added list. Over a
/// ground surface only they are computed (a ground edit rebuilds its cells by itself); a
/// collider surface can move under the other copies unseen, so there the cell is redrawn.
fn show_added(world: &World, st: &mut State, c: u32, n: usize) {
    let added = st
        .rows
        .as_ref()
        .and_then(|r| r.cells.get(&c))
        .map(|r| &r.added[..]);
    let from = added.and_then(|a| a.len().checked_sub(n));
    let (Some(from), ScatterSurface::Ground) = (from, st.src.surface) else {
        redraw(world, st, c);
        return;
    };
    let Some(slot) = st.cells.get_mut(c as usize) else {
        return;
    };
    let mut cell = std::mem::take(slot);
    crate::append_added(world, st, c, &mut cell, from);
    if let Some(slot) = st.cells.get_mut(c as usize) {
        *slot = cell;
    }
}

/// The cell and row for `p`, its id not yet given.
fn checked(st: &State, p: &ScatterPlant) -> Result<(u32, Added), String> {
    let item = u16::try_from(p.item)
        .ok()
        .filter(|i| usize::from(*i) < st.src.items.len())
        .ok_or(format!("the scatter has no item {}", p.item))?;
    let stage = stage16(p.stage)?;
    added(
        st,
        0,
        item,
        stage,
        p.at,
        f64::from(p.turn_degrees).to_radians(),
        f64::from(p.scale),
    )
}

/// Adds `a` to cell `c` under the next id.
fn add_row(st: &mut State, c: u32, a: Added) -> Result<u64, String> {
    let rows = st.rows.as_mut().ok_or("no state")?;
    let id = rows.next_id.max(state::ADDED_BASE);
    rows.cell_mut(c).add(Added { id, ..a })?;
    Ok(rows.take_id())
}

/// [`ScatterAccess::plant`].
pub fn plant(world: &mut World, scatter: u64, p: ScatterPlant) -> Result<u64, String> {
    with_scatter(world, scatter, |world, st, physics| {
        let (c, a) = checked(st, &p)?;
        let id = add_row(st, c, a)?;
        // A state written by hand may hold ids above the next one; then the row is not last.
        let last = st
            .rows
            .as_ref()
            .and_then(|r| r.cells.get(&c))
            .and_then(|r| r.added.last())
            .is_some_and(|a| a.id == id);
        if last {
            show_added(world, st, c, 1);
        } else {
            redraw(world, st, c);
        }
        sync_cell_colliders(world, scatter, st, physics, c);
        Ok(id)
    })
}

/// [`ScatterAccess::plant_many`].
pub fn plant_many(
    world: &mut World,
    scatter: u64,
    rows: &[ScatterPlant],
    spacing: f32,
) -> Result<Vec<Option<u64>>, String> {
    with_scatter(world, scatter, |world, st, physics| {
        // Every row is checked before any is added.
        let new = rows
            .iter()
            .map(|p| checked(st, p))
            .collect::<Result<Vec<_>, _>>()?;
        let mut per_cell = BTreeMap::<u32, usize>::new();
        for (c, _) in &new {
            *per_cell.entry(*c).or_default() += 1;
        }
        let held = st.rows.as_ref().ok_or("no state")?;
        let first = held.next_id.max(state::ADDED_BASE);
        for (c, n) in &per_cell {
            let added = held.cells.get(c).map_or(&[][..], |r| &r.added[..]);
            // Only a state written by hand can do this; the new rows go at each list's end.
            if added.last().is_some_and(|a| a.id >= first) {
                return Err(format!("cell {c} holds row ids at or above next_id {first}"));
            }
            if added.len() + n > state::MAX_ADDED_PER_CELL {
                return Err(format!(
                    "a scatter cell holds at most {} planted copies",
                    state::MAX_ADDED_PER_CELL
                ));
            }
        }
        let mut out = Vec::with_capacity(rows.len());
        // Cell by cell in index order, so bodies are made in the same order everywhere.
        let mut touched = BTreeMap::<u32, usize>::new();
        for (p, (c, a)) in rows.iter().zip(new) {
            if spacing > 0.0 && any_within(st, p.at[0], p.at[2], spacing) {
                out.push(None);
                continue;
            }
            out.push(Some(add_row(st, c, a)?));
            *touched.entry(c).or_default() += 1;
        }
        for (c, n) in &touched {
            show_added(world, st, *c, *n);
        }
        // At the collider cap every sync looks at the whole scatter: once then, not per cell.
        let planted: usize = touched.values().sum();
        if st.capped || st.colliders.len() + planted > MAX_COLLIDERS {
            sync_colliders(world, scatter, st, physics);
        } else {
            for c in touched.keys() {
                sync_cell_colliders(world, scatter, st, physics, *c);
            }
        }
        Ok(out)
    })
}

/// The first grid column or row and the last that a span from `lo` to `hi` metres from the
/// area's corner touches, among `from..to`.
fn grid_span(lo: f64, hi: f64, step: f64, from: u32, to: u32) -> std::ops::Range<u32> {
    // Saturating casts: below the area reads as 0, far beyond it as the last index.
    let a = (libm::floor(lo / step).max(0.0) as u32).max(from);
    let b = (libm::floor(hi / step) + 1.0).max(0.0) as u32;
    a..b.min(to)
}

/// Calls `hit` for every row of cell `c` within `r` metres of (x, z) across the ground, until
/// it breaks. A computed copy stays inside its own square of the placement grid, so only the
/// squares under the circle are looked up; nothing is computed for rows that miss.
fn within(
    st: &State,
    c: u32,
    x: f32,
    z: f32,
    r: f32,
    hit: &mut dyn FnMut(Loc) -> ControlFlow<()>,
) -> ControlFlow<()> {
    let (Some(cell), Some(rows)) = (st.cells.get(c as usize), st.rows.as_ref()) else {
        return ControlFlow::Continue(());
    };
    let rows = rows.cells.get(&c);
    let lay = &st.layout;
    let (px, pz, reach) = (f64::from(x), f64::from(z), f64::from(r));
    let inside = |qx: f64, qz: f64| {
        let (dx, dz) = (qx - px, qz - pz);
        dx * dx + dz * dz <= reach * reach
    };
    let mut visit = |p: &crate::place::Placed| {
        if inside(p.pos[0], p.pos[2]) && !rows.is_some_and(|r| r.is_removed(p.id)) {
            hit(Loc::Computed(c, *p))
        } else {
            ControlFlow::Continue(())
        }
    };
    let (ix, iz) = ((c % lay.cells_x) * lay.per_cell, (c / lay.cells_x) * lay.per_cell);
    // A hair wider than the circle, so a copy on a square's edge is not lost to rounding.
    let wide = reach.abs() + 1e-6;
    let span = |v: f64, origin: f64, first: u32, count: u32| {
        let v = v - origin;
        grid_span(
            v - wide,
            v + wide,
            lay.step,
            first,
            count.min(first.saturating_add(lay.per_cell)),
        )
    };
    let (xs, zs) = (span(px, lay.x0, ix, lay.nx), span(pz, lay.z0, iz, lay.nz));
    if xs.len().saturating_mul(zs.len()) < cell.base.len() {
        for gz in zs {
            for gx in xs.clone() {
                let id = gz * lay.nx + gx;
                if let Some(p) = computed(cell, id) {
                    visit(p)?;
                }
            }
        }
    } else {
        for p in &cell.base {
            visit(p)?;
        }
    }
    for (i, a) in rows.map_or(&[][..], |r| &r.added[..]).iter().enumerate() {
        let qx = f64::from(st.at[0]) + a.pos_mm[0] as f64 / 1000.0;
        let qz = f64::from(st.at[2]) + a.pos_mm[2] as f64 / 1000.0;
        if inside(qx, qz) {
            hit(Loc::Added(c, i))?;
        }
    }
    ControlFlow::Continue(())
}

/// Whether any row of `st` stands within `r` metres of (x, z).
fn any_within(st: &State, x: f32, z: f32, r: f32) -> bool {
    cells_near(st, Some([x, z, r.abs()]), st.layout.step)
        .into_iter()
        .any(|c| within(st, c, x, z, r, &mut |_| ControlFlow::Break(())).is_break())
}

/// [`ScatterAccess::occupied`].
pub fn occupied(world: &World, scatter: u64, points: &[[f32; 3]], radius: f32) -> Vec<bool> {
    let scatters = stateful(world, scatter);
    points
        .iter()
        .map(|p| scatters.iter().any(|(_, st)| any_within(st, p[0], p[2], radius)))
        .collect()
}

/// Whether a row passes `f` (position across the ground for `near`).
fn passes(f: &ScatterFilter, c: u32, item: u16, stage: u16, pos: [f64; 3]) -> bool {
    f.item.is_none_or(|i| i == u32::from(item))
        && f.stage.is_none_or(|s| s == u32::from(stage))
        && f.cells.is_none_or(|[a, b]| c >= a && c < b)
        && f.near.is_none_or(|[x, z, r]| {
            let (dx, dz) = (pos[0] - f64::from(x), pos[2] - f64::from(z));
            dx * dx + dz * dz <= f64::from(r) * f64::from(r)
        })
}

/// Visits every row of cell `c` that passes `f`, computed ones in id order, then added ones:
/// `visit` gets the item, stage, age and numbers and returns new ones, or `None` to leave
/// the row. Returns (rows visited, rows whose stage changed).
fn visit_cell(
    world: &World,
    st: &State,
    rows: &mut Rows,
    c: u32,
    f: &ScatterFilter,
    mut visit: impl FnMut(u16, u16, u16, [i32; 2]) -> Option<(u16, u16, [i32; 2])>,
) -> (u64, u64) {
    let Some(cell) = st.cells.get(c as usize) else {
        return (0, 0);
    };
    let (mut seen, mut moved) = (0u64, 0u64);
    let cur = rows.cells.get(&c).cloned().unwrap_or_default();
    let mut changed: Vec<Changed> = Vec::with_capacity(cur.changed.len());
    let mut old = cur.changed.iter().peekable();
    let mut dirty = false;
    for p in cell.by_id.iter().filter_map(|&i| cell.base.get(i as usize)) {
        let (id, item, pos) = (p.id, p.item, p.pos);
        // Changes of copies before this one carry over unchanged (merge by id).
        while let Some(o) = old.next_if(|o| o.id < id) {
            changed.push(*o);
        }
        let was = old.next_if(|o| o.id == id).copied();
        if cur.is_removed(id) {
            continue;
        }
        let ch = was.unwrap_or(Changed {
            id,
            ..Changed::default()
        });
        if !passes(f, c, item, ch.stage, pos) {
            if was.is_some() {
                changed.push(ch);
            }
            continue;
        }
        seen += 1;
        let next = match visit(item, ch.stage, ch.age, ch.data) {
            Some((stage, age, data)) => {
                dirty |= stage != ch.stage || age != ch.age || data != ch.data;
                moved += u64::from(stage != ch.stage);
                Changed { id, stage, age, data }
            }
            None => ch,
        };
        if next.stage != 0 || next.age != 0 || next.data != [0, 0] {
            changed.push(next);
        }
    }
    changed.extend(old.copied());
    let mut added = cur.added;
    for a in &mut added {
        let p = crate::added_placed(world, st, a);
        if !passes(f, c, a.item, a.stage, p.pos) {
            continue;
        }
        seen += 1;
        if let Some((stage, age, data)) = visit(a.item, a.stage, a.age, a.data) {
            dirty |= stage != a.stage || age != a.age || data != a.data;
            moved += u64::from(stage != a.stage);
            (a.stage, a.age, a.data) = (stage, age, data);
        }
    }
    if dirty {
        let r = rows.cell_mut(c);
        r.changed = changed;
        r.added = added;
    }
    (seen, moved)
}

/// Cells whose square, grown by `margin` metres, lies within `r` of (x, z): all when `near`
/// is `None`.
fn cells_near(st: &State, near: Option<[f32; 3]>, margin: f64) -> Vec<u32> {
    let lay = &st.layout;
    let all = lay.cells() as u32;
    let Some([x, z, r]) = near else {
        return (0..all).collect();
    };
    let side = lay.cell_side();
    let (x, z, r) = (f64::from(x), f64::from(z), f64::from(r) + margin);
    let range = |v: f64, o: f64, n: u32| {
        let lo = libm::floor((v - r - o) / side).max(0.0);
        let hi = libm::floor((v + r - o) / side).min(f64::from(n) - 1.0);
        (lo as u32, hi as u32, hi >= lo && hi >= 0.0)
    };
    let (x0, x1, okx) = range(x, lay.x0, lay.cells_x);
    let (z0, z1, okz) = range(z, lay.z0, lay.cells_z);
    if !(okx && okz) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for cz in z0..=z1 {
        for cx in x0..=x1 {
            out.push(lay.cell_index(cx, cz));
        }
    }
    out
}

/// [`ScatterAccess::set_stage`].
pub fn set_stage(
    world: &mut World,
    scatter: u64,
    f: ScatterFilter,
    to: u32,
    limit: u64,
) -> Result<u64, String> {
    let to = stage16(to)?;
    with_scatter(world, scatter, |world, st, physics| {
        let mut rows = st.rows.take().ok_or("no state")?;
        let mut left = limit;
        let mut touched = Vec::new();
        for c in cells_near(st, f.near, st.layout.step) {
            if left == 0 {
                break;
            }
            // A stage change starts the row's age again.
            let (_, moved) = visit_cell(world, st, &mut rows, c, &f, |_, stage, _, data| {
                if left == 0 || stage == to {
                    return None;
                }
                left -= 1;
                Some((to, 0, data))
            });
            if moved > 0 {
                touched.push(c);
            }
        }
        st.rows = Some(rows);
        for c in &touched {
            rebuild(world, scatter, st, *c, physics);
        }
        Ok(limit - left)
    })
}

/// [`ScatterAccess::set_data`].
pub fn set_data(world: &mut World, scatter: u64, row: u64, data: [i32; 2]) -> Result<(), String> {
    with_scatter(world, scatter, |_, st, _| {
        let loc = locate(st, row).ok_or(format!("scatter {scatter} has no row {row}"))?;
        let rows = st.rows.as_mut().ok_or("no state")?;
        match loc {
            Loc::Computed(c, p) => {
                let r = rows.cell_mut(c);
                let ch = r.changed(p.id).copied().unwrap_or(Changed {
                    id: p.id,
                    ..Changed::default()
                });
                r.set_changed(Changed { data, ..ch });
            }
            Loc::Added(c, i) => {
                if let Some(a) = rows.cell_mut(c).added.get_mut(i) {
                    a.data = data;
                }
            }
        }
        Ok(())
    })
}

/// Rows of scatter `scatter` (read only), or an error naming what is missing.
fn built(world: &World, scatter: u64) -> Result<&State, String> {
    let st = world
        .get_resource::<ScatterWorld>()
        .and_then(|sw| sw.scatters.get(&scatter))
        .ok_or(format!("entity {scatter} has no built Scatter"))?;
    if st.rows.is_none() {
        return Err(format!("scatter {scatter} has no ScatterState"));
    }
    Ok(st)
}

/// Every row of cell `c` that passes `f`, as views (computed ones in rank order).
fn rows_of(world: &World, sid: u64, st: &State, c: u32, f: &ScatterFilter, out: &mut Vec<ScatterRowView>) {
    let Some(cell) = st.cells.get(c as usize) else {
        return;
    };
    let r = st.rows.as_ref().and_then(|r| r.cells.get(&c));
    for p in &cell.base {
        if r.is_some_and(|r| r.is_removed(p.id)) {
            continue;
        }
        let stage = r.and_then(|r| r.changed(p.id)).map_or(0, |ch| ch.stage);
        if passes(f, c, p.item, stage, p.pos)
            && let Some(v) = view(world, sid, st, Loc::Computed(c, *p))
        {
            out.push(v);
        }
    }
    for (i, a) in r.map_or(&[][..], |r| &r.added[..]).iter().enumerate() {
        let p = crate::added_placed(world, st, a);
        if passes(f, c, a.item, a.stage, p.pos)
            && let Some(v) = view(world, sid, st, Loc::Added(c, i))
        {
            out.push(v);
        }
    }
}

/// [`ScatterAccess::count`].
pub fn count(world: &World, scatter: u64, f: ScatterFilter) -> Result<u64, String> {
    Ok(counts(world, scatter, &f)?.rows)
}

/// Rows of a scatter by item and stage, for `scatter_count`.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Counts {
    pub rows: u64,
    /// Rows per item index and per stage (only those with rows).
    pub items: std::collections::BTreeMap<u32, u64>,
    pub stages: std::collections::BTreeMap<u32, u64>,
    /// Cells that differ from the computed placement, and rows planted or put back.
    pub changed_cells: usize,
    pub added: u64,
    /// Stage changes the stage pass has made since the scene loaded (not state).
    pub pass_moves: u64,
}

/// Counts of the rows of `scatter` that pass `f`.
pub fn counts(world: &World, scatter: u64, f: &ScatterFilter) -> Result<Counts, String> {
    let st = built(world, scatter)?;
    let rows = st.rows.as_ref().ok_or("no state")?;
    let mut out = Counts {
        changed_cells: rows.cells.len(),
        added: rows.cells.values().map(|r| r.added.len() as u64).sum(),
        pass_moves: rows.passes,
        ..Counts::default()
    };
    for c in cells_near(st, f.near, st.layout.step) {
        let Some(cell) = st.cells.get(c as usize) else {
            continue;
        };
        let r = rows.cells.get(&c);
        let mut tally = |item: u16, stage: u16, pos: [f64; 3]| {
            if passes(f, c, item, stage, pos) {
                out.rows += 1;
                *out.items.entry(u32::from(item)).or_default() += 1;
                *out.stages.entry(u32::from(stage)).or_default() += 1;
            }
        };
        for p in &cell.base {
            if r.is_some_and(|r| r.is_removed(p.id)) {
                continue;
            }
            tally(
                p.item,
                r.and_then(|r| r.changed(p.id)).map_or(0, |ch| ch.stage),
                p.pos,
            );
        }
        for a in r.map_or(&[][..], |r| &r.added[..]) {
            tally(a.item, a.stage, crate::added_placed(world, st, a).pos);
        }
    }
    Ok(out)
}

/// [`ScatterAccess::row`].
pub fn row(world: &World, scatter: u64, row: u64) -> Option<ScatterRowView> {
    let st = built(world, scatter).ok()?;
    view(world, scatter, st, locate(st, row)?)
}

/// Scatters with a state, by id, or the one named (0: all).
fn stateful(world: &World, scatter: u64) -> Vec<(u64, &State)> {
    world.get_resource::<ScatterWorld>().map_or(Vec::new(), |sw| {
        sw.scatters
            .iter()
            .filter(|(id, st)| {
                (scatter == 0 || **id == scatter) && st.rows.is_some() && !st.failed && !st.off
            })
            .map(|(id, st)| (*id, st))
            .collect()
    })
}

/// [`ScatterAccess::near`].
pub fn near(
    world: &World,
    scatter: u64,
    at: [f32; 3],
    radius: f32,
    limit: usize,
    skip: usize,
) -> Vec<ScatterRowView> {
    let mut out = Vec::new();
    for (sid, st) in stateful(world, scatter) {
        for c in cells_near(st, Some([at[0], at[2], radius.abs()]), st.layout.step) {
            // Never broken off: every row in range is wanted.
            let _ = within(st, c, at[0], at[2], radius, &mut |loc| {
                out.extend(view(world, sid, st, loc));
                ControlFlow::Continue(())
            });
        }
    }
    for v in &mut out {
        let (dx, dz) = (v.position[0] - at[0], v.position[2] - at[2]);
        v.distance = (dx * dx + dz * dz).sqrt();
    }
    out.sort_by(|a, b| {
        a.distance
            .total_cmp(&b.distance)
            .then(a.scatter.cmp(&b.scatter))
            .then(a.row.cmp(&b.row))
    });
    out.into_iter().skip(skip).take(limit.min(MAX_FOUND)).collect()
}

/// The ray's entry distance into a copy's upright cylinder (base `p`, height `h`, radius
/// `r`), if it enters within `max`.
fn ray_cylinder(o: [f64; 3], d: [f64; 3], p: [f64; 3], h: f64, r: f64, max: f64) -> Option<f64> {
    let (ox, oy, oz) = (o[0] - p[0], o[1] - p[1], o[2] - p[2]);
    // Across the ground: |o + t d| <= r.
    let a = d[0] * d[0] + d[2] * d[2];
    let b = 2.0 * (ox * d[0] + oz * d[2]);
    let c = ox * ox + oz * oz - r * r;
    let (mut t0, mut t1) = if a < 1e-12 {
        if c > 0.0 {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            return None;
        }
        let s = disc.sqrt();
        ((-b - s) / (2.0 * a), (-b + s) / (2.0 * a))
    };
    // Up: 0 <= oy + t dy <= h.
    if d[1].abs() < 1e-12 {
        if oy < 0.0 || oy > h {
            return None;
        }
    } else {
        let (a, b) = ((0.0 - oy) / d[1], (h - oy) / d[1]);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    let t = t0.max(0.0);
    (t <= t1 && t <= max).then_some(t)
}

/// How wide a copy is for a ray: its collider's radius, else a fifth of its height.
fn ray_radius(st: &State, item: u32, height: f64, scale: f64) -> f64 {
    let r = st
        .src
        .items
        .get(item as usize)
        .map_or(0.0, |i| f64::from(i.collider_radius));
    if r > 0.0 {
        r * scale
    } else {
        (height * 0.2).max(0.05)
    }
}

/// [`ScatterAccess::ray`].
pub fn ray(world: &World, scatter: u64, origin: [f32; 3], dir: [f32; 3], max: f32) -> Option<ScatterRowView> {
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if !(len > 1e-6 && max > 0.0) {
        return None;
    }
    let d = dir.map(|v| f64::from(v / len));
    let o = origin.map(f64::from);
    // Anything solid in front (the ground, a wall) ends the ray, with a little room for the
    // copy's own collider, which the ray hook hits where the copy starts.
    let solid = world.get_resource::<RayCaster>().and_then(|rc| {
        (rc.0)(
            world,
            origin,
            dir,
            max,
            RayFilter {
                exclude: None,
                skip_sensors: true,
            },
        )
    });
    let mut best: Option<(f64, ScatterRowView)> = None;
    for (sid, st) in stateful(world, scatter) {
        let tallest = st
            .models
            .iter()
            .map(|m| f64::from(m.height_m) * m.scale)
            .fold(0.0, f64::max)
            * f64::from(st.src.scale_max);
        let reach = f64::from(max);
        // Cells near the ray's path across the ground: a disc round its middle covering it.
        let mid = [o[0] + d[0] * reach * 0.5, o[2] + d[2] * reach * 0.5];
        let half = reach * 0.5 * (d[0] * d[0] + d[2] * d[2]).sqrt();
        let f = ScatterFilter::default();
        for c in cells_near(
            st,
            Some([mid[0] as f32, mid[1] as f32, half as f32]),
            st.layout.step + tallest,
        ) {
            let mut rows = Vec::new();
            rows_of(world, sid, st, c, &f, &mut rows);
            for v in rows {
                // `v.scale` already holds the stage's size.
                let h = st
                    .models
                    .get(model_index(&st.models, v.item as u16, v.stage as u16))
                    .map_or(1.0, |m| f64::from(m.height_m))
                    * f64::from(v.scale);
                let r = ray_radius(st, v.item, h, f64::from(v.scale));
                let p = v.position.map(f64::from);
                if let Some(t) = ray_cylinder(o, d, p, h, r, reach)
                    && best
                        .as_ref()
                        .is_none_or(|(bt, bv)| t < *bt || (t == *bt && (sid, v.row) < (bv.scatter, bv.row)))
                {
                    best = Some((
                        t,
                        ScatterRowView {
                            distance: t as f32,
                            ..v
                        },
                    ));
                }
            }
        }
    }
    let (t, v) = best?;
    match solid {
        Some(h) if f64::from(h.distance) + 0.05 < t => None,
        _ => Some(v),
    }
}

/// The stage pass of this tick (see the module text): cells of each scatter with rules, in
/// slices by game tick.
pub(crate) fn stage_tick(world: &mut World) {
    let due = world.get_resource::<ScatterWorld>().is_some_and(|sw| {
        sw.scatters
            .values()
            .any(|st| st.cfg.as_ref().is_some_and(|c| c.2 > 0 && !c.1.is_empty()))
    });
    if !due {
        return;
    }
    let tick = engine_core::time::game_tick(world);
    let Some(mut sw) = world.remove_resource::<ScatterWorld>() else {
        return;
    };
    let physics = world.contains_resource::<Physics>();
    for (id, st) in sw.scatters.iter_mut() {
        let Some((_, rules, period)) = st.cfg.clone() else {
            continue;
        };
        if period == 0 || rules.is_empty() || st.failed || st.off || st.rows.is_none() {
            continue;
        }
        let n = st.layout.cells();
        let p = u64::from(period);
        let k = tick % p;
        let (from, to) = ((k * n / p) as u32, ((k + 1) * n / p) as u32);
        if from == to {
            continue;
        }
        let Some(mut rows) = st.rows.take() else {
            continue;
        };
        let f = ScatterFilter::default();
        let mut touched = Vec::new();
        for c in from..to {
            let (_, moved) = visit_cell(world, st, &mut rows, c, &f, |item, stage, age, data| {
                let rule = rules.iter().find(|r| {
                    (r.item < 0 || r.item as u32 == u32::from(item)) && r.from == u32::from(stage)
                })?;
                let age = age.saturating_add(1);
                if u32::from(age) >= rule.after {
                    Some((rule.to as u16, 0, data))
                } else {
                    Some((stage, age, data))
                }
            });
            if moved > 0 {
                rows.passes += moved;
                touched.push(c);
            }
        }
        st.rows = Some(rows);
        for c in touched {
            let Some(slot) = st.cells.get_mut(c as usize) else {
                continue;
            };
            let mut cell: Cell = std::mem::take(slot);
            let base = std::mem::take(&mut cell.base);
            regroup(world, st, c, &mut cell, &base);
            cell.base = base;
            if let Some(slot) = st.cells.get_mut(c as usize) {
                *slot = cell;
            }
            sync_cell_colliders(world, *id, st, physics, c);
        }
    }
    world.insert_resource(sw);
}

/// Makes sure a scatter's state text is current in its component (tests and operations that
/// read the component directly).
pub fn flush(world: &mut World) {
    crate::flush_all(world);
}

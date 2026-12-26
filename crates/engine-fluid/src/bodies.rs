//! Bodies in fluid (package PHY-11, decision 0483): buoyancy, drag and the fluid a body
//! pushes aside, from fields and from still `FluidVolume` boxes.
//!
//! Each tick, before the fields step, physics lists its dynamic bodies through
//! `engine_core::bodies::BodyAccess` (eight octant points each, see `BodyProbe`). For every
//! point that is in a fluid this works out the weight of the fluid its eighth of the body
//! displaces (layer by layer, so a crate floats in oil on water at the right depth), and a
//! drag against the fluid's own flow; the sum and its turn about the centre of mass go into
//! `BodyForces` for the coming physics step. A body that turns in a fluid is slowed too.
//! They go there as steady forces, so a sunk body lying on something falls asleep and wakes
//! when the water changes (decision 0895).
//!
//! In a field of cells of 1 m or less a body also pushes fluid aside: its submerged volume
//! is added to the head of the cells under it (`Grid::set_disp`), so a dropped box raises the
//! level around it and makes a wave, and the fluid's own volume stays exact. The level a
//! body floats in is the mean surface of the wet cells just around its footprint, so it
//! needs no memory between ticks: the same poses and fields always give the same forces.
//!
//! Only `+ - * /` on `f32` (the determinism rules in ARCHITECTURE.md); bodies and fields in
//! id order.

use crate::grid::{EMPTY, OUT_SHIFT};
use crate::{FieldRt, FluidWorld};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::bodies::{BodyAccess, BodyForces, BodyProbe};
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3};

/// Drag against the fluid in a field, per second, for a body as heavy as the fluid it
/// displaces: the force is `BODY_DRAG * density * submerged volume * (speed - flow)`.
pub const BODY_DRAG: f32 = 1.0;
/// How fast a body's turning slows in a fluid, per second, when wholly submerged.
pub const SPIN_DRAG: f32 = 1.0;
/// Bodies push fluid aside only in fields with cells this size or smaller (millimetres): in
/// coarser cells a body is too small a part of a cell to raise it.
pub const DISPLACE_CELL_MM: u32 = 1000;

/// Keeps a dynamic body out of every fluid: no buoyancy, no drag, nothing pushed aside.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct FluidIgnore;

/// A still box of fluid with no simulation, for a game that only needs a pool or a river
/// to float things in: axis-aligned, `size` metres (full sides) about the entity's
/// translation, its top the surface. `flow` (m/s) is the water's own velocity, which drag
/// pulls bodies toward.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FluidVolume {
    pub size: Vec3,
    /// kg per cubic metre (water 1000).
    pub density: f32,
    /// Drag as `BODY_DRAG` is for fields.
    pub drag: f32,
    pub flow: Vec3,
}

impl Default for FluidVolume {
    fn default() -> Self {
        FluidVolume {
            size: Vec3 {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
            density: 1000.0,
            drag: BODY_DRAG,
            flow: Vec3::default(),
        }
    }
}

/// How deep an entity is in fluid, written every tick (characters use it to swim). `depth`
/// is how far the surface is above the entity's translation (0 out of fluid); `swimming`
/// is `depth >= swim_depth`, with `swim_depth` set by the game (0: never swims).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct FluidSwim {
    pub swim_depth: f32,
    pub depth: f32,
    pub swimming: bool,
}

/// Up to four layers of fluid at a point, bottom first: `(bottom, top, density, flow x, z)`.
#[derive(Clone, Copy, Default)]
struct Column {
    layers: [(f32, f32, f32, [f32; 2]); 4],
    n: usize,
    /// Drag factor of the medium.
    drag: f32,
}

impl Column {
    fn top(&self) -> f32 {
        if self.n == 0 {
            f32::MIN
        } else {
            self.layers[self.n - 1].1
        }
    }
}

/// What one tick works with, kept between ticks so nothing is allocated once it has grown.
#[derive(Default)]
pub(crate) struct Scratch {
    bodies: Vec<BodyProbe>,
    /// Ids of `FluidIgnore` bodies, sorted.
    skip: Vec<u64>,
    /// `FluidVolume`s by id: `(id, volume, translation)`.
    boxes: Vec<(u64, FluidVolume, Vec3)>,
    /// The ring level of every body in every field: `fields` entries per body, field order.
    levels: Vec<(u64, Option<f32>)>,
    disp: Vec<(usize, i64)>,
    forces: Vec<(u64, [f32; 3], [f32; 3])>,
}

/// The body pass of a tick: forces for physics and what bodies push aside in each field.
pub(crate) fn body_tick(
    world: &mut World,
    mut scratch: Local<Scratch>,
    ignored: &mut QueryState<&SceneId, (With<FluidIgnore>, Without<Off>)>,
    volumes: &mut QueryState<(&SceneId, &FluidVolume, &Transform), Without<Off>>,
) {
    let Some(access) = world.get_resource::<BodyAccess>().copied() else {
        return;
    };
    // No field and no `FluidVolume`: no body can be in fluid, so there is nothing to push
    // aside and every force would be zero. Skip the probe of every body (decision 0861).
    let no_field = world
        .get_resource::<FluidWorld>()
        .is_none_or(|fw| fw.fields.is_empty());
    if no_field && volumes.iter(world).next().is_none() {
        return;
    }
    let Scratch {
        bodies,
        skip,
        boxes,
        levels,
        disp,
        forces,
    } = &mut *scratch;
    bodies.clear();
    (access.probe)(world, bodies);
    skip.clear();
    skip.extend(ignored.iter(world).map(|id| id.0));
    skip.sort_unstable();
    bodies.retain(|b| skip.binary_search(&b.id).is_err());
    read_volumes(world, volumes, boxes);
    let mut fw = world.remove_resource::<FluidWorld>();
    forces.clear();
    // The level of each field around each body, from the wet cells just outside its
    // footprint: worked out once and used for forces and for what it pushes aside.
    levels.clear();
    let nf = fw.as_ref().map_or(0, |fw| fw.fields.len());
    if let Some(fw) = fw.as_ref() {
        for b in bodies.iter() {
            levels.extend(fw.fields.iter().map(|(id, rt)| (*id, ring_level(rt, b))));
        }
    }
    for (bi, b) in bodies.iter().enumerate() {
        // The level of each field this body is in, from the cells around it, and what it
        // pushes aside there.
        let mut force = [0.0f32; 3];
        let mut torque = [0.0f32; 3];
        let mut wet = 0.0f32;
        let eighth = b.volume / 8.0;
        let around = &levels[bi * nf..(bi + 1) * nf];
        for p in &b.points {
            let col = column_at(fw.as_ref(), around, boxes, p[0], p[2]);
            let lo = p[1] - b.half_height;
            let span = 2.0 * b.half_height;
            let rel = sub(*p, b.com);
            let spin = cross(b.angular, rel);
            let v = add(b.velocity, spin);
            let mut f = [0.0f32; 3];
            for &(bottom, top, rho, flow) in &col.layers[..col.n] {
                let part = if span > 0.0 {
                    clamp01((top.min(lo + span) - bottom.max(lo)) / span)
                } else if p[1] >= bottom && p[1] < top {
                    1.0
                } else {
                    0.0
                };
                if part <= 0.0 {
                    continue;
                }
                let vol = eighth * part;
                wet += vol;
                let mass = rho * vol;
                // Buoyancy against gravity, drag toward the fluid's own velocity.
                for k in 0..3 {
                    let fl = match k {
                        0 => flow[0],
                        2 => flow[1],
                        _ => 0.0,
                    };
                    f[k] += -mass * b.gravity[k] - col.drag * mass * (v[k] - fl);
                }
            }
            force = add(force, f);
            torque = add(torque, cross(rel, f));
        }
        if wet <= 0.0 {
            continue;
        }
        // A turning body slows in proportion to how much of it is in the fluid.
        let share = clamp01(wet / b.volume.max(1e-9));
        let reach =
            (b.half_xz[0] * b.half_xz[0] + b.half_xz[1] * b.half_xz[1] + 4.0 * b.half_height * b.half_height)
                / 3.0;
        for (t, w) in torque.iter_mut().zip(b.angular) {
            *t -= SPIN_DRAG * share * b.mass * reach * w;
        }
        forces.push((b.id, force, torque));
    }
    if let Some(fw) = fw.as_mut() {
        for (fi, rt) in fw.fields.values_mut().enumerate() {
            displace(rt, bodies, levels, nf, fi, disp);
        }
    }
    if let Some(fw) = fw {
        world.insert_resource(fw);
    }
    if !forces.is_empty() {
        let mut list = world.get_resource_or_insert_with(BodyForces::default);
        list.steady.extend_from_slice(forces);
    }
}

/// Writes `FluidSwim` for every entity that has one, from the fluid at its translation.
pub(crate) fn swim_tick(
    world: &mut World,
    mut boxes: Local<Vec<(u64, FluidVolume, Vec3)>>,
    swimmers: &mut QueryState<(&Transform, &mut FluidSwim), Without<Off>>,
    volumes: &mut QueryState<(&SceneId, &FluidVolume, &Transform), Without<Off>>,
) {
    if swimmers.iter(world).next().is_none() {
        return;
    }
    read_volumes(world, volumes, &mut boxes);
    let fw = world.remove_resource::<FluidWorld>();
    for (t, mut s) in swimmers.iter_mut(world) {
        let p = t.translation;
        let col = column_at(fw.as_ref(), &[], &boxes, p.x, p.z);
        let depth = if col.n > 0 && p.y >= col.layers[0].0 {
            (col.top() - p.y).max(0.0)
        } else {
            0.0
        };
        let swimming = s.swim_depth > 0.0 && depth >= s.swim_depth;
        if s.depth != depth || s.swimming != swimming {
            s.depth = depth;
            s.swimming = swimming;
        }
    }
    if let Some(fw) = fw {
        world.insert_resource(fw);
    }
}

/// Every `FluidVolume` into `out`, by id, so the first one that holds a point wins the same
/// way on every run.
fn read_volumes(
    world: &World,
    volumes: &mut QueryState<(&SceneId, &FluidVolume, &Transform), Without<Off>>,
    out: &mut Vec<(u64, FluidVolume, Vec3)>,
) {
    out.clear();
    out.extend(volumes.iter(world).map(|(id, v, t)| (id.0, *v, t.translation)));
    out.sort_unstable_by_key(|b| b.0);
}

/// Cells of `rt` a footprint rectangle covers: `(x0, z0, x1, z1)` inclusive, clipped.
fn cover(rt: &FieldRt, cx: f32, cz: f32, hx: f32, hz: f32, grow: i64) -> Option<(i64, i64, i64, i64)> {
    // Bodies float on flat fields only: a round world's field is not under X and Z.
    if rt.round.is_some() {
        return None;
    }
    let l = rt.grid.cell_mm as f32 / 1000.0;
    let fx = |x: f32| ((x - rt.origin[0]) / l).floor() as i64;
    let fz = |z: f32| ((z - rt.origin[2]) / l).floor() as i64;
    let (nx, nz) = (rt.grid.nx as i64, rt.grid.nz as i64);
    let x0 = (fx(cx - hx) - grow).max(0);
    let z0 = (fz(cz - hz) - grow).max(0);
    let x1 = (fx(cx + hx) + grow).min(nx - 1);
    let z1 = (fz(cz + hz) + grow).min(nz - 1);
    (x0 <= x1 && z0 <= z1).then_some((x0, z0, x1, z1))
}

fn centre(b: &BodyProbe) -> (f32, f32) {
    let (mut x, mut z) = (0.0, 0.0);
    for p in &b.points {
        x += p[0];
        z += p[2];
    }
    (x / 8.0, z / 8.0)
}

/// The level field `rt` holds around body `b`: the mean surface of the wet cells just
/// outside its footprint, or `None` where it is not over that field's fluid.
fn ring_level(rt: &FieldRt, b: &BodyProbe) -> Option<f32> {
    let (cx, cz) = centre(b);
    let (hx, hz) = (b.half_xz[0], b.half_xz[1]);
    let inner = cover(rt, cx, cz, hx, hz, 0);
    let (x0, z0, x1, z1) = cover(rt, cx, cz, hx, hz, 1)?;
    let g = &rt.grid;
    let (mut sum, mut n) = (0i64, 0i64);
    for z in z0..=z1 {
        for x in x0..=x1 {
            if inner.is_some_and(|(a, c, e, f)| x >= a && x <= e && z >= c && z <= f) {
                continue;
            }
            let cell = z as usize * g.nx + x as usize;
            if g.cell_slots(cell).iter().any(|s| s.kind != EMPTY && s.vol > 0) {
                sum += g.surface_um(cell);
                n += 1;
            }
        }
    }
    (n > 0).then(|| rt.origin[1] + (sum / n) as f32 / 1e6)
}

/// The fluid over world (`x`, `z`): the first field (by id) whose cell there is wet, with its
/// top layer reaching that field's level around the body when one is given; else the first
/// `FluidVolume` (by id) that holds the point.
fn column_at(
    fw: Option<&FluidWorld>,
    levels: &[(u64, Option<f32>)],
    boxes: &[(u64, FluidVolume, Vec3)],
    x: f32,
    z: f32,
) -> Column {
    let mut col = Column::default();
    if let Some(fw) = fw {
        for (id, rt) in fw.fields.iter().filter(|(_, rt)| rt.round.is_none()) {
            // The finest grid there (a fine tile steps every tick).
            let (g, cell, dt) = match rt.fine.as_ref().and_then(|f| f.cell_at(x, z)) {
                Some((g, c)) => (g, c, rt.dt / rt.every as f32),
                None => match rt.cell_at(x, z) {
                    Some(c) => (&rt.grid, c, rt.dt),
                    None => continue,
                },
            };
            let level = levels.iter().find(|(f, _)| f == id).and_then(|(_, l)| *l);
            // The bottom of the fluid: the ground, or in a cell with a volume-to-level table
            // the level less the depth spread over the cell (its fill sits in the low parts).
            let depth: i64 = g
                .cell_slots(cell)
                .iter()
                .filter(|s| s.kind != EMPTY)
                .map(|s| g.depth_um(s.vol))
                .sum();
            let mut h = rt.origin[1] + (g.surface_um(cell) - g.disp[cell] - depth) as f32 / 1e6;
            let l = g.cell_mm as f32 / 1000.0;
            for (si, s) in g.cell_slots(cell).iter().enumerate() {
                if s.kind == EMPTY || s.vol == 0 || col.n == col.layers.len() {
                    continue;
                }
                let d = g.depth_um(s.vol) as f32 / 1e6;
                let o = g.out[cell * g.layers + si];
                let q = |a: u64, b: u64| (a as f32 - b as f32) / (1u64 << OUT_SHIFT) as f32 * 1e-6 / dt;
                let area = (d * l).max(1e-6);
                let flow = [q(o[0], o[1]) / area, q(o[2], o[3]) / area];
                col.layers[col.n] = (h, h + d, rt.types.list[s.kind as usize].density, flow);
                col.n += 1;
                h += d;
            }
            if col.n == 0 && level.is_none() {
                continue;
            }
            if let Some(level) = level {
                if col.n == 0 {
                    // Under a body that pushed all of it aside: the fluid around stands here.
                    let kind = ring_kind(rt);
                    col.layers[0] = (h, level, kind, [0.0, 0.0]);
                    col.n = 1;
                } else if level > col.top() {
                    col.layers[col.n - 1].1 = level;
                }
            }
            col.drag = BODY_DRAG;
            return col;
        }
    }
    for (_, v, at) in boxes {
        let (hx, hy, hz) = (v.size.x / 2.0, v.size.y / 2.0, v.size.z / 2.0);
        if (x - at.x).abs() <= hx && (z - at.z).abs() <= hz {
            col.layers[0] = (at.y - hy, at.y + hy, v.density, [v.flow.x, v.flow.z]);
            col.n = 1;
            col.drag = v.drag;
            return col;
        }
    }
    col
}

/// Density of the field's first type, for a cell whose fluid a body has pushed all aside.
fn ring_kind(rt: &FieldRt) -> f32 {
    rt.types.list.first().map_or(1000.0, |t| t.density)
}

/// Adds what the bodies submerged in field `rt` push aside to the heads of the cells under
/// them, spread by how much of each cell the footprint covers.
/// `levels` holds `nf` ring levels per body; this field is number `fi` of them.
fn displace(
    rt: &mut FieldRt,
    bodies: &[BodyProbe],
    levels: &[(u64, Option<f32>)],
    nf: usize,
    fi: usize,
    cells: &mut Vec<(usize, i64)>,
) {
    cells.clear();
    if rt.grid.cell_mm <= DISPLACE_CELL_MM && rt.round.is_none() {
        let l = rt.grid.cell_mm as f32 / 1000.0;
        for (bi, b) in bodies.iter().enumerate() {
            let Some(level) = levels[bi * nf + fi].1 else {
                continue;
            };
            let mut sunk = 0.0f32;
            for p in &b.points {
                let lo = p[1] - b.half_height;
                let span = 2.0 * b.half_height;
                let part = if span > 0.0 {
                    clamp01((level - lo) / span)
                } else if p[1] < level {
                    1.0
                } else {
                    0.0
                };
                sunk += part;
            }
            if sunk <= 0.0 {
                continue;
            }
            let vol = b.volume / 8.0 * sunk;
            let (cx, cz) = centre(b);
            let (hx, hz) = (b.half_xz[0].max(l / 4.0), b.half_xz[1].max(l / 4.0));
            let Some((x0, z0, x1, z1)) = cover(rt, cx, cz, hx, hz, 0) else {
                continue;
            };
            // Metres of head per unit of covered area: the volume over the footprint.
            let rise = vol / (4.0 * hx * hz);
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let ox = overlap(rt.origin[0] + x as f32 * l, l, cx - hx, cx + hx);
                    let oz = overlap(rt.origin[2] + z as f32 * l, l, cz - hz, cz + hz);
                    let um = (rise * ox * oz / (l * l) * 1e6) as i64;
                    let cell = z as usize * rt.grid.nx + x as usize;
                    // Under a fine tile the shadow's head must stay the tile's own (PHY-9):
                    // bodies there float but push nothing aside yet.
                    let owned = !rt.grid.owned.is_empty() && rt.grid.owned[cell];
                    if um > 0 && !owned {
                        cells.push((cell, um));
                    }
                }
            }
        }
        cells.sort_unstable_by_key(|c| c.0);
        // Bodies over the same cell add up.
        cells.dedup_by(|b, a| {
            if a.0 == b.0 {
                a.1 += b.1;
                true
            } else {
                false
            }
        });
    }
    rt.grid.set_disp(cells);
}

/// Length of cell `[a, a + l]` inside `[lo, hi]`.
fn overlap(a: f32, l: f32, lo: f32, hi: f32) -> f32 {
    ((a + l).min(hi) - a.max(lo)).max(0.0)
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

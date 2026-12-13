//! Lights and shadows in 2D (decisions 0444 and 0445, package TWO-3): what the lit sprite
//! pass needs, read from the world and turned into flat arrays on the CPU.
//!
//! - [`extract`] reads `Darkness2d`, `Light2d` and `Occluder2d` and the modules' occluder
//!   hooks (tile maps) into [`Light2dFrame`]; nothing without `Darkness2d`.
//! - [`Light2dGpu::build`] makes the arrays the shader reads: one record per light, a polar
//!   shadow row of [`BINS`] distances per light with shadows (the nearest occluder edge along
//!   each direction, found on the CPU), and a grid over the lit area whose cells list the
//!   lights that reach them, so a pixel adds only those.
//!
//! Ownership: the frame owns its light list and its own outline edges; module edges are
//! shared slices (a reference count each). `Light2dGpu` owns its vectors and is kept by the
//! renderer between frames, so a steady scene allocates nothing.

use bytemuck::{Pod, Zeroable};
use engine_core::light2d::{Darkness2d, Light2d, Occluder2d, Occluder2dHooks, Segment2d};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// Directions per shadow row: 512 gives an edge step of about 0.7 degrees.
pub(crate) const BINS: usize = 512;
/// Most lights drawn in a frame; the rest (highest entity ids) are left out.
pub const MAX_LIGHTS: usize = 256;
/// Grid cells along the longer side of the lit area.
const GRID: usize = 32;

/// One light as drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light2dDraw {
    pub entity: u64,
    /// World XY.
    pub position: [f32; 2],
    /// Colour times intensity (linear).
    pub color: [f32; 3],
    pub radius: f32,
    pub falloff: f32,
    pub shadows: bool,
}

/// Everything 2D lighting needs for one frame.
#[derive(Debug, Clone, Default)]
pub struct Light2dFrame {
    pub ambient: [f32; 3],
    pub top_layer: i32,
    pub edge_light: f32,
    /// Sorted by entity id, at most [`MAX_LIGHTS`].
    pub lights: Vec<Light2dDraw>,
    /// Edges of `Occluder2d` outlines, by entity id.
    pub segments: Vec<Segment2d>,
    /// Edges from modules (tile maps), in hook order.
    pub shared: Vec<Arc<[Segment2d]>>,
}

impl Light2dFrame {
    /// Every occluder edge: own ones, then the modules'.
    pub fn all_segments(&self) -> impl Iterator<Item = &Segment2d> {
        self.segments
            .iter()
            .chain(self.shared.iter().flat_map(|s| s.iter()))
    }
}

/// Reads 2D lighting from the world; `None` without `Darkness2d` (the plain sprite pass).
/// `place` gives an entity's world matrix as the frame draws it; `hidden` says whether it is
/// left out.
pub(crate) fn extract(
    world: &bevy_ecs::world::World,
    place: impl Fn(bevy_ecs::entity::Entity, u64) -> glam::Mat4,
    hidden: impl Fn(bevy_ecs::entity::Entity) -> bool,
) -> Option<Light2dFrame> {
    use engine_core::scene::SceneId;
    let d = world.get_resource::<Darkness2d>()?;
    let mut f = Light2dFrame {
        ambient: [d.ambient.r, d.ambient.g, d.ambient.b],
        top_layer: d.top_layer,
        edge_light: d.edge_light,
        ..Default::default()
    };
    if let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &Light2d)>() {
        for (e, id, l) in q.iter(world) {
            if hidden(e) {
                continue;
            }
            let at = place(e, id.0).w_axis;
            let k = l.intensity;
            f.lights.push(Light2dDraw {
                entity: id.0,
                position: [at.x, at.y],
                color: [l.color.r * k, l.color.g * k, l.color.b * k],
                radius: l.radius,
                falloff: l.falloff,
                shadows: l.shadows,
            });
        }
        f.lights.sort_unstable_by_key(|l| l.entity);
        f.lights.truncate(MAX_LIGHTS);
    }
    if let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &Occluder2d)>() {
        let mut found: Vec<(u64, bevy_ecs::entity::Entity)> = q
            .iter(world)
            .filter(|(e, _, _)| !hidden(*e))
            .map(|(e, id, _)| (id.0, e))
            .collect();
        found.sort_unstable_by_key(|(id, _)| *id);
        for (id, e) in found {
            let Some(o) = world.get::<Occluder2d>(e) else {
                continue;
            };
            let m = place(e, id);
            o.segments(
                |x, y| {
                    let p = m.transform_point3(glam::Vec3::new(x, y, 0.0));
                    [p.x, p.y]
                },
                &mut f.segments,
            );
        }
    }
    if let Some(hooks) = world.get_resource::<Occluder2dHooks>() {
        for hook in &hooks.0 {
            hook(world, &mut f.shared);
        }
    }
    Some(f)
}

/// Shader parameters (group 2, binding 0). 48 bytes.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, Default, PartialEq)]
pub(crate) struct Params {
    /// Ambient RGB and `edge_light`.
    pub ambient: [f32; 4],
    /// Grid origin (x, y) and one over a cell's size (x, y).
    pub grid: [f32; 4],
    /// Light count, bins per shadow row, grid columns, grid rows.
    pub counts: [u32; 4],
}

/// One light for the shader. 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, Default, PartialEq)]
pub(crate) struct GpuLight {
    /// x, y, radius, falloff.
    pub place: [f32; 4],
    /// Colour times intensity, and the shadow row (-1: no shadows).
    pub color: [f32; 4],
}

/// The flat arrays of one frame, kept between frames. Public for budget tests.
#[derive(Debug, Default)]
pub struct Light2dGpu {
    pub(crate) params: Params,
    pub(crate) lights: Vec<GpuLight>,
    /// `BINS` distances per light with shadows.
    pub(crate) shadow: Vec<f32>,
    /// Per grid cell: first index into `index`, count.
    pub(crate) cells: Vec<[u32; 2]>,
    pub(crate) index: Vec<u32>,
    /// Unit direction at the centre of every bin.
    dirs: Vec<[f32; 2]>,
    scratch: Vec<u32>,
}

impl Light2dGpu {
    /// Shadow rows filled by the last [`Light2dGpu::build`].
    pub fn shadow_rows(&self) -> usize {
        self.shadow.len() / BINS
    }

    /// Fills every array from `f`. No array is left empty (storage buffers may not be).
    pub fn build(&mut self, f: &Light2dFrame) {
        if self.dirs.len() != BINS {
            self.dirs = (0..BINS)
                .map(|b| {
                    let a = bin_angle(b);
                    [a.cos(), a.sin()]
                })
                .collect();
        }
        self.lights.clear();
        self.shadow.clear();
        let mut rows = 0u32;
        for l in &f.lights {
            let row = if l.shadows {
                let start = self.shadow.len();
                self.shadow.resize(start + BINS, f32::MAX);
                shadow_row(l, f, &self.dirs, &mut self.shadow[start..]);
                rows += 1;
                (rows - 1) as f32
            } else {
                -1.0
            };
            self.lights.push(GpuLight {
                place: [l.position[0], l.position[1], l.radius, l.falloff],
                color: [l.color[0], l.color[1], l.color[2], row],
            });
        }
        let (grid, cols, lines) = self.fill_grid(f);
        self.params = Params {
            ambient: [f.ambient[0], f.ambient[1], f.ambient[2], f.edge_light],
            grid,
            counts: [self.lights.len() as u32, BINS as u32, cols, lines],
        };
        if self.lights.is_empty() {
            self.lights.push(GpuLight::default());
        }
        if self.shadow.is_empty() {
            self.shadow.push(0.0);
        }
        if self.cells.is_empty() {
            self.cells.push([0, 0]);
        }
        if self.index.is_empty() {
            self.index.push(0);
        }
    }

    /// The grid over the box around every light's circle: cells list the lights whose
    /// box touches them. Returns origin and inverse cell size, columns and rows.
    fn fill_grid(&mut self, f: &Light2dFrame) -> ([f32; 4], u32, u32) {
        self.cells.clear();
        self.index.clear();
        if f.lights.is_empty() {
            return ([0.0; 4], 0, 0);
        }
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for l in &f.lights {
            for k in 0..2 {
                lo[k] = lo[k].min(l.position[k] - l.radius);
                hi[k] = hi[k].max(l.position[k] + l.radius);
            }
        }
        let (w, h) = ((hi[0] - lo[0]).max(1e-3), (hi[1] - lo[1]).max(1e-3));
        let (cols, lines) = if w >= h {
            (GRID, ((GRID as f32 * h / w).ceil() as usize).clamp(1, GRID))
        } else {
            (((GRID as f32 * w / h).ceil() as usize).clamp(1, GRID), GRID)
        };
        let (ix, iy) = (cols as f32 / w, lines as f32 / h);
        let span = |l: &Light2dDraw| {
            let c = |v: f32, o: f32, i: f32, n: usize| (((v - o) * i).floor().max(0.0) as usize).min(n - 1);
            (
                c(l.position[0] - l.radius, lo[0], ix, cols),
                c(l.position[0] + l.radius, lo[0], ix, cols),
                c(l.position[1] - l.radius, lo[1], iy, lines),
                c(l.position[1] + l.radius, lo[1], iy, lines),
            )
        };
        // Counts, then offsets, then the lists (two passes, no per-cell vectors).
        self.scratch.clear();
        self.scratch.resize(cols * lines, 0);
        for l in &f.lights {
            let (x0, x1, y0, y1) = span(l);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    self.scratch[y * cols + x] += 1;
                }
            }
        }
        let mut at = 0u32;
        for n in &mut self.scratch {
            self.cells.push([at, 0]);
            at += *n;
            *n = 0;
        }
        self.index.resize(at as usize, 0);
        for (i, l) in f.lights.iter().enumerate() {
            let (x0, x1, y0, y1) = span(l);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let c = &mut self.cells[y * cols + x];
                    self.index[(c[0] + c[1]) as usize] = i as u32;
                    c[1] += 1;
                }
            }
        }
        ([lo[0], lo[1], ix, iy], cols as u32, lines as u32)
    }
}

/// The angle at the centre of bin `b`, from -pi.
fn bin_angle(b: usize) -> f32 {
    (b as f32 + 0.5) / BINS as f32 * TAU - PI
}

/// The position of angle `a` (-pi..pi) in bins, where bin `b`'s centre is at `b`.
fn angle_bins(a: f32) -> f32 {
    (a + PI) / TAU * BINS as f32 - 0.5
}

/// Fills `row` with the distance to the nearest edge along each bin's direction from `l`
/// (`f32::MAX` where none is within the radius).
fn shadow_row(l: &Light2dDraw, f: &Light2dFrame, dirs: &[[f32; 2]], row: &mut [f32]) {
    let (lx, ly, r) = (l.position[0], l.position[1], l.radius);
    for s in f.all_segments() {
        let (ax, ay, bx, by) = (s[0] - lx, s[1] - ly, s[2] - lx, s[3] - ly);
        // Box test first, then the true distance from the light to the edge.
        if ax.min(bx) > r || ax.max(bx) < -r || ay.min(by) > r || ay.max(by) < -r {
            continue;
        }
        let (ex, ey) = (bx - ax, by - ay);
        let len2 = ex * ex + ey * ey;
        if len2 <= 0.0 {
            continue;
        }
        let t = (-(ax * ex + ay * ey) / len2).clamp(0.0, 1.0);
        let (cx, cy) = (ax + t * ex, ay + t * ey);
        if cx * cx + cy * cy > r * r {
            continue;
        }
        let num = ax * ey - ay * ex;
        let (a0, a1) = (ay.atan2(ax), by.atan2(bx));
        let mut d = a1 - a0;
        if d > PI {
            d -= TAU;
        } else if d < -PI {
            d += TAU;
        }
        let (start, span) = if d >= 0.0 { (a0, d) } else { (a1, -d) };
        let first = angle_bins(start).ceil() as i64;
        let last = angle_bins(start + span).floor() as i64;
        for k in first..=last {
            let b = k.rem_euclid(BINS as i64) as usize;
            let [dx, dy] = dirs[b];
            let denom = dx * ey - dy * ex;
            if denom.abs() < 1e-12 {
                continue;
            }
            let hit = num / denom;
            if hit >= 0.0 && hit < row[b] {
                row[b] = hit;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(x: f32, y: f32, radius: f32, shadows: bool) -> Light2dDraw {
        Light2dDraw {
            entity: 1,
            position: [x, y],
            color: [1.0; 3],
            radius,
            falloff: 1.0,
            shadows,
        }
    }

    fn bin_of(a: f32) -> usize {
        (angle_bins(a).round() as i64).rem_euclid(BINS as i64) as usize
    }

    #[test]
    fn a_wall_to_the_right_shadows_only_its_directions() {
        let f = Light2dFrame {
            lights: vec![light(0.0, 0.0, 10.0, true)],
            segments: vec![[2.0, -1.0, 2.0, 1.0]],
            ..Default::default()
        };
        let mut g = Light2dGpu::default();
        g.build(&f);
        assert_eq!(g.shadow.len(), BINS);
        // Straight right: the wall at 2.
        assert!((g.shadow[bin_of(0.0)] - 2.0).abs() < 1e-3);
        // 20 degrees up: 2 / cos(20).
        let a = 20f32.to_radians();
        assert!((g.shadow[bin_of(a)] - 2.0 / a.cos()).abs() < 0.03);
        // Left and straight up: open.
        assert_eq!(g.shadow[bin_of(PI * 0.99)], f32::MAX);
        assert_eq!(g.shadow[bin_of(PI * 0.5)], f32::MAX);
        assert_eq!(g.lights[0].color[3], 0.0);
    }

    #[test]
    fn a_wall_across_the_back_wraps_around() {
        // A segment crossing the -pi / pi seam to the left of the light.
        let f = Light2dFrame {
            lights: vec![light(0.0, 0.0, 10.0, true)],
            segments: vec![[-3.0, 1.0, -3.0, -1.0]],
            ..Default::default()
        };
        let mut g = Light2dGpu::default();
        g.build(&f);
        assert!((g.shadow[0] - 3.0).abs() < 1e-2);
        assert!((g.shadow[BINS - 1] - 3.0).abs() < 1e-2);
        assert_eq!(g.shadow[bin_of(0.0)], f32::MAX);
    }

    #[test]
    fn far_walls_and_lights_without_shadows_cost_nothing() {
        let f = Light2dFrame {
            lights: vec![light(0.0, 0.0, 1.0, true), light(5.0, 0.0, 1.0, false)],
            segments: vec![[3.0, -1.0, 3.0, 1.0]],
            ..Default::default()
        };
        let mut g = Light2dGpu::default();
        g.build(&f);
        assert!(g.shadow.iter().all(|d| *d == f32::MAX));
        assert_eq!(g.lights[1].color[3], -1.0);
    }

    #[test]
    fn grid_cells_list_the_lights_that_reach_them() {
        let f = Light2dFrame {
            lights: vec![light(0.0, 0.0, 1.0, false), light(9.0, 0.0, 1.0, false)],
            ..Default::default()
        };
        let mut g = Light2dGpu::default();
        g.build(&f);
        let [_, _, cols, lines] = g.params.counts;
        assert_eq!(cols as usize, GRID);
        assert!(lines >= 1);
        let at = |x: f32, y: f32| {
            let cx = ((x - g.params.grid[0]) * g.params.grid[2]) as usize;
            let cy = ((y - g.params.grid[1]) * g.params.grid[3]) as usize;
            let [o, n] = g.cells[cy.min(lines as usize - 1) * cols as usize + cx.min(cols as usize - 1)];
            g.index[o as usize..(o + n) as usize].to_vec()
        };
        assert_eq!(at(0.0, 0.0), vec![0]);
        assert_eq!(at(9.0, 0.0), vec![1]);
        assert!(at(4.5, 0.0).is_empty());
    }

    #[test]
    fn no_lights_leaves_every_array_filled() {
        let mut g = Light2dGpu::default();
        g.build(&Light2dFrame::default());
        assert_eq!(g.params.counts, [0, BINS as u32, 0, 0]);
        assert!(!g.lights.is_empty() && !g.shadow.is_empty() && !g.cells.is_empty() && !g.index.is_empty());
    }
}

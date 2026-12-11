//! Clustered light lists (decision 0380): with more than [`MAX_LOCAL_LIGHTS`] point and spot
//! lights, each view is cut into a grid of cells across the screen and through depth, and
//! every cell gets the list of lights that can reach it. The lit shader finds its cell from
//! the fragment's world position and loops over that list only.
//!
//! Ownership: [`LightLists`] (owned by the `Renderer`) keeps every array on the heap across
//! frames and refills them in place, so a steady frame allocates nothing. The GPU copies are
//! two storage buffers owned by `Lighting` (group 1, bindings 11 and 12). Lights are read
//! from `FrameData` by shared reference; nothing here holds a borrow past one call.
//!
//! Scenes with up to 16 lights keep the uniform path (`lights.rs`) unchanged: no grid is
//! built and the view uniforms carry no grid.

use super::lights::{FLAG_CLUSTERS, LightsUniform};
use super::shared::Shared;
use super::{MAX_LOCAL_LIGHTS, RenderStats, Target};
use crate::extract::{FrameData, LocalLightData, View};
use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3, Vec4};

/// Grid size per view: tiles across, tiles down, slices through depth (match `pbr.wgsl`).
pub(crate) const TILES_X: usize = 16;
pub(crate) const TILES_Y: usize = 9;
pub(crate) const SLICES: usize = 24;
pub(crate) const CELLS: usize = TILES_X * TILES_Y * SLICES;
/// Soft caps (decision 0380). What does not fit is dropped from the least important end
/// and counted in `RenderStats::light_overflow`. A cell's count lives in the low 8 bits of
/// its word, its first index in the other 24.
pub(crate) const MAX_PER_CELL: u32 = 255;
pub(crate) const MAX_FRAME_LIGHTS: usize = 4096;
pub(crate) const MAX_ENTRIES: usize = 1 << 20;
/// Nearest depth a cell box is projected from (m): keeps `w` positive.
const MIN_DEPTH: f32 = 1e-4;

/// One light as the clustered shader reads it (`ClusterLight` in `pbr.wgsl`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuLight {
    /// xyz = position, w = range.
    pub pos_range: [f32; 4],
    /// rgb = color times intensity, w = cosine of the outer cone (< -1: point light).
    pub rad_cos_outer: [f32; 4],
    /// xyz = direction the light travels, w = cosine of the inner cone.
    pub dir_cos_inner: [f32; 4],
    /// First shadow layer (< 0: none), normal offset per meter, texel size, softness.
    pub shadow: [f32; 4],
    /// x = shadow strength (decision 0381: 1 full, fading to 0 before the light loses its map).
    pub extra: [f32; 4],
}

/// Which grid cells a light (or a decal, REN-7) covers, as inclusive ranges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CellBox {
    /// Its slot in the frame's list.
    pub light: u32,
    x: (usize, usize),
    y: (usize, usize),
    z: (usize, usize),
}

/// How a view's depth maps to slices: `slice = floor(log2(depth) * scale + bias)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Slicing {
    scale: f32,
    bias: f32,
    /// 1 for an orthographic view (no depth slices).
    slices: usize,
    /// Depth past which nothing is drawn (the camera's far plane).
    far: f32,
}

/// One frame's light lists.
#[derive(Default)]
pub(crate) struct LightLists {
    /// The frame's lights in priority order (at most [`MAX_FRAME_LIGHTS`]).
    pub lights: Vec<GpuLight>,
    /// One word per cell of every view's grid (first index << 8 | count), then the lists.
    pub words: Vec<u32>,
    /// Per view: first cell, slice scale, slice bias, slices (all zero: no grid).
    pub grids: Vec<[f32; 4]>,
    /// Per view: the slicing `grids` holds, for the decal lists (REN-7).
    pub slicings: Vec<Slicing>,
    /// Lights in at least one cell of any view.
    pub drawn: u32,
    /// Lights or list entries dropped by a cap.
    pub overflow: u32,
    order: Vec<u32>,
    views: Vec<View>,
    boxes: Vec<CellBox>,
    caps: Vec<u32>,
    fill: Vec<u32>,
    seen: Vec<bool>,
}

/// How much a light matters to the image: brightness over squared distance from the eye
/// (closer than 1 m counts as 1 m). The same measure picks shadow casters (decision 0381).
pub(crate) fn score(light: &LocalLightData, eye: Vec3) -> f32 {
    let lum = light.radiance.dot(Vec3::new(0.2126, 0.7152, 0.0722)).max(0.0);
    lum / light.position.distance_squared(eye).max(1.0)
}

/// Indices of `lights`, most important first; equal scores keep entity id order.
pub(crate) fn priority_order(lights: &[LocalLightData], eye: Vec3, out: &mut Vec<u32>) {
    out.clear();
    out.extend(0..lights.len() as u32);
    // `sort_by` is stable, so ties stay in id order.
    out.sort_by(|&a, &b| score(&lights[b as usize], eye).total_cmp(&score(&lights[a as usize], eye)));
}

/// A sphere around everything a light can reach: its range for a point light, the cone for
/// a spot light (the smallest sphere around the cone's tip and cap).
pub(crate) fn bounding_sphere(l: &LocalLightData) -> (Vec3, f32) {
    if l.cos_outer < -1.0 {
        return (l.position, l.range);
    }
    let cos = l.cos_outer.clamp(0.0, 1.0);
    let sin = (1.0 - cos * cos).sqrt();
    if cos <= std::f32::consts::FRAC_1_SQRT_2 {
        // Wide cone: the cap's circle bounds it.
        (l.position + l.direction * (l.range * cos), l.range * sin)
    } else {
        let r = l.range / (2.0 * cos);
        (l.position + l.direction * r, r)
    }
}

impl LightLists {
    /// Fills the lists for `views` from the frame's lights and their shadow slots
    /// (`shadow[i]`, `fade[i]` per frame light, from `shadows::prepare`). `extra` are the
    /// bounding spheres of the frame's decals (REN-7): the slices reach them too.
    pub fn build(
        &mut self,
        lights: &[LocalLightData],
        shadow: &[[f32; 4]],
        fade: &[f32],
        views: &[View],
        extra: &[(Vec3, f32)],
    ) {
        self.lights.clear();
        self.words.clear();
        self.grids.clear();
        self.slicings.clear();
        self.drawn = 0;
        self.overflow = 0;
        let eye = views.first().map_or(Vec3::ZERO, |v| v.eye);
        priority_order(lights, eye, &mut self.order);
        if self.order.len() > MAX_FRAME_LIGHTS {
            self.overflow += (self.order.len() - MAX_FRAME_LIGHTS) as u32;
            self.order.truncate(MAX_FRAME_LIGHTS);
        }
        for &i in &self.order {
            let l = &lights[i as usize];
            self.lights.push(GpuLight {
                pos_range: l.position.extend(l.range).to_array(),
                rad_cos_outer: l.radiance.extend(l.cos_outer).to_array(),
                dir_cos_inner: l.direction.extend(l.cos_inner).to_array(),
                shadow: shadow.get(i as usize).copied().unwrap_or([-1.0, 0.0, 0.0, 0.0]),
                extra: [fade.get(i as usize).copied().unwrap_or(1.0), 0.0, 0.0, 0.0],
            });
        }
        self.seen.clear();
        self.seen.resize(self.lights.len(), false);
        // Cells of every view first; the lists follow.
        self.words.resize(views.len() * CELLS, 0);
        for (v, view) in views.iter().enumerate() {
            let slicing = slicing(view, &self.lights, extra);
            self.slicings.push(slicing);
            self.grids.push([
                (v * CELLS) as f32,
                slicing.scale,
                slicing.bias,
                slicing.slices as f32,
            ]);
            self.boxes.clear();
            for (slot, light) in self.lights.iter().enumerate() {
                if let Some(mut b) = cell_box(view, &slicing, light) {
                    b.light = slot as u32;
                    self.boxes.push(b);
                }
            }
            self.overflow += bin_boxes(
                &self.boxes,
                (v * CELLS, views.len() * CELLS),
                (MAX_PER_CELL, MAX_ENTRIES),
                (&mut self.words, &mut self.caps, &mut self.fill),
                &mut self.seen,
            );
        }
        self.drawn = self.seen.iter().filter(|s| **s).count() as u32;
    }
}

/// Counts, caps and fills one view's cells from `boxes`, which are in priority order, so the
/// first to reach a full cell are the ones it keeps. `base` is the view's first cell in
/// `words`, `lists` where the lists start (after every view's cells). `caps` and `fill` are
/// scratch arrays kept by the caller. Marks each kept slot in `seen`; returns the entries
/// left out.
pub(crate) fn bin_boxes(
    boxes: &[CellBox],
    (base, lists): (usize, usize),
    (per_cell, entries): (u32, usize),
    (words, caps, fill): (&mut Vec<u32>, &mut Vec<u32>, &mut Vec<u32>),
    seen: &mut [bool],
) -> u32 {
    let mut overflow = 0;
    caps.clear();
    caps.resize(CELLS, 0);
    for b in boxes {
        for_cells(b, |c| caps[c] += 1);
    }
    let mut next = words.len();
    for (c, cap) in caps.iter_mut().enumerate() {
        let room = entries.saturating_sub(next - lists) as u32;
        let keep = (*cap).min(per_cell).min(room);
        overflow += *cap - keep;
        *cap = keep;
        words[base + c] = ((next as u32) << 8) | keep;
        next += keep as usize;
    }
    words.resize(next, 0);
    fill.clear();
    fill.resize(CELLS, 0);
    for b in boxes {
        for_cells(b, |c| {
            if fill[c] < caps[c] {
                let at = (words[base + c] >> 8) as usize + fill[c] as usize;
                words[at] = b.light;
                fill[c] += 1;
                seen[b.light as usize] = true;
            }
        });
    }
    overflow
}

/// Calls `f` with the index (within one view's grid) of every cell in `b`.
pub(crate) fn for_cells(b: &CellBox, mut f: impl FnMut(usize)) {
    for z in b.z.0..=b.z.1 {
        for y in b.y.0..=b.y.1 {
            for x in b.x.0..=b.x.1 {
                f((z * TILES_Y + y) * TILES_X + x);
            }
        }
    }
}

/// Depth along the view's forward axis of world point `p` (positive in front).
fn view_depth(view: &View, p: Vec3) -> f32 {
    -view.view.transform_point3(p).z
}

/// The view's slicing: logarithmic between the near plane and the farthest light or `extra`
/// sphere (decals).
fn slicing(view: &View, lights: &[GpuLight], extra: &[(Vec3, f32)]) -> Slicing {
    let p = view.proj;
    // A perspective projection puts view depth into w; an orthographic one leaves w at 1.
    let perspective = p.z_axis.w != 0.0;
    // Right-handed, depth 0..1 (`directx` in glam): near = w.z / z.z, far = w.z / (z.z + 1).
    let near = p.w_axis.z / p.z_axis.z;
    let far = p.w_axis.z / (p.z_axis.z + 1.0);
    let far = if far.is_finite() && far > 0.0 {
        far
    } else {
        f32::MAX
    };
    if !perspective {
        return Slicing {
            scale: 0.0,
            bias: 0.0,
            slices: 1,
            far: f32::MAX,
        };
    }
    let near = if near.is_finite() && near > 0.0 { near } else { 0.1 };
    let reach = lights
        .iter()
        .map(|l| {
            let (c, r) = bounding_sphere(&local(l));
            view_depth(view, c) + r
        })
        .chain(extra.iter().map(|&(c, r)| view_depth(view, c) + r))
        .fold(0.0f32, f32::max);
    let last = reach.min(far).max(near * 2.0);
    let scale = SLICES as f32 / (last / near).log2();
    Slicing {
        scale,
        bias: -near.log2() * scale,
        slices: SLICES,
        far,
    }
}

/// The frame light a [`GpuLight`] was made from, for its bounds.
fn local(l: &GpuLight) -> LocalLightData {
    LocalLightData {
        position: Vec3::from_slice(&l.pos_range[..3]),
        radiance: Vec3::from_slice(&l.rad_cos_outer[..3]),
        range: l.pos_range[3],
        direction: Vec3::from_slice(&l.dir_cos_inner[..3]),
        cos_inner: l.dir_cos_inner[3],
        cos_outer: l.rad_cos_outer[3],
        shadow: None,
    }
}

/// The cell a fragment at view depth `depth` and normalized device position `ndc` reads, as
/// the shader computes it: (tile x, tile y, slice).
pub(crate) fn cell_of(slicing: &Slicing, ndc: Vec2, depth: f32) -> (usize, usize, usize) {
    let tile = |v: f32, n: usize| (((v * 0.5 + 0.5) * n as f32).floor().max(0.0) as usize).min(n - 1);
    let slice = if slicing.slices > 1 {
        let s = (depth.max(MIN_DEPTH).log2() * slicing.scale + slicing.bias).floor();
        (s.max(0.0) as usize).min(slicing.slices - 1)
    } else {
        0
    };
    (tile(ndc.x, TILES_X), tile(ndc.y, TILES_Y), slice)
}

/// The cells `light` can reach in `view`, or `None` when it is outside the view: its
/// bounding sphere's box in view space, projected corner by corner (the projection of a box
/// in front of the eye lies inside its corners' hull), and its depth range.
fn cell_box(view: &View, slicing: &Slicing, light: &GpuLight) -> Option<CellBox> {
    let (center, r) = bounding_sphere(&local(light));
    sphere_cells(view, slicing, center, r)
}

/// The cells the sphere at `center` with radius `r` reaches in `view`, or `None` when it is
/// outside the view (`light` of the result is 0).
pub(crate) fn sphere_cells(view: &View, slicing: &Slicing, center: Vec3, r: f32) -> Option<CellBox> {
    let c = view.view.transform_point3(center);
    let depth = -c.z;
    if depth + r <= MIN_DEPTH || depth - r > slicing.far {
        return None;
    }
    let near = (depth - r).max(MIN_DEPTH);
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for d in [near, depth + r] {
        for (sx, sy) in [(-r, -r), (r, -r), (-r, r), (r, r)] {
            let clip = view.proj * Vec4::new(c.x + sx, c.y + sy, -d, 1.0);
            let ndc = Vec2::new(clip.x, clip.y) / clip.w;
            lo = lo.min(ndc);
            hi = hi.max(ndc);
        }
    }
    if hi.x < -1.0 || lo.x > 1.0 || hi.y < -1.0 || lo.y > 1.0 {
        return None;
    }
    let (x0, y0, z0) = cell_of(slicing, lo.max(Vec2::splat(-1.0)), near);
    let (x1, y1, z1) = cell_of(slicing, hi.min(Vec2::splat(1.0)), depth + r);
    Some(CellBox {
        light: 0,
        x: (x0, x1),
        y: (y0, y1),
        z: (z0, z1),
    })
}

/// The clustered path's frame step (decision 0380), after shadows chose their casters: with
/// more than [`MAX_LOCAL_LIGHTS`] lights, builds the lists, switches the shader to them and
/// uploads them. With decals (`decals`: their bounding spheres, REN-7) the grid is built
/// too, while the lights keep the uniform path when they fit. Returns whether a buffer was
/// replaced (group 1 must then be rebuilt).
pub(super) fn prepare(
    (lists, buffers): (&mut LightLists, &mut LightBuffers),
    shared: &Shared,
    (frame, decals): (&FrameData, &[(Vec3, f32)]),
    views: &[(View, &Target)],
    (shadow, fade): (&[[f32; 4]], &[f32]),
    lu: &mut LightsUniform,
    stats: &mut RenderStats,
) -> bool {
    let clustered = frame.local_lights.len() > MAX_LOCAL_LIGHTS;
    if !clustered && decals.is_empty() {
        lists.grids.clear();
        lists.slicings.clear();
        stats.local_lights = frame.local_lights.len() as u32;
        return false;
    }
    let lights: &[LocalLightData] = if clustered { &frame.local_lights } else { &[] };
    // The views without their targets, in an array kept across frames.
    let mut plain = std::mem::take(&mut lists.views);
    plain.clear();
    plain.extend(views.iter().map(|(v, _)| *v));
    lists.build(lights, shadow, fade, &plain, decals);
    lists.views = plain;
    if !clustered {
        stats.local_lights = frame.local_lights.len() as u32;
        return buffers.write(shared, lists);
    }
    lu.count[1] = 0;
    lu.count[2] |= FLAG_CLUSTERS;
    lu.clusters = [lists.lights.len() as u32, 0, 0, 0];
    stats.local_lights = lists.drawn;
    stats.light_overflow = lists.overflow;
    buffers.write(shared, lists)
}

/// GPU copies of the lists: storage buffers that only grow.
pub(crate) struct LightBuffers {
    pub lights: wgpu::Buffer,
    pub words: wgpu::Buffer,
}

impl LightBuffers {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            lights: storage(device, "cluster lights", size_of::<GpuLight>() as u64),
            words: storage(device, "cluster cells", 4 * CELLS as u64),
        }
    }

    /// Uploads `lists`, growing a buffer first when it is too small. Returns whether one was
    /// replaced.
    fn write(&mut self, shared: &Shared, lists: &LightLists) -> bool {
        let mut replaced = false;
        let lights: &[u8] = bytemuck::cast_slice(&lists.lights);
        let words: &[u8] = bytemuck::cast_slice(&lists.words);
        if (lights.len() as u64) > self.lights.size() {
            self.lights = storage(
                &shared.device,
                "cluster lights",
                (lights.len() as u64).next_power_of_two(),
            );
            replaced = true;
        }
        if (words.len() as u64) > self.words.size() {
            self.words = storage(
                &shared.device,
                "cluster cells",
                (words.len() as u64).next_power_of_two(),
            );
            replaced = true;
        }
        if !lights.is_empty() {
            shared.queue.write_buffer(&self.lights, 0, lights);
        }
        if !words.is_empty() {
            shared.queue.write_buffer(&self.words, 0, words);
        }
        replaced
    }
}

fn storage(device: &wgpu::Device, label: &'static str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> View {
        let eye = Vec3::new(0.0, 2.0, 10.0);
        View {
            view: glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y),
            proj: glam::camera::rh::proj::directx::perspective(60f32.to_radians(), 16.0 / 9.0, 0.1, 200.0),
            eye,
            clear: [0.0; 4],
        }
    }

    fn point(x: f32, z: f32, range: f32) -> LocalLightData {
        LocalLightData {
            position: Vec3::new(x, 1.0, z),
            radiance: Vec3::ONE,
            range,
            direction: Vec3::NEG_Y,
            cos_inner: -2.0,
            cos_outer: -3.0,
            shadow: None,
        }
    }

    /// The cell the shader picks for world point `p`, from the same formulas as `pbr.wgsl`.
    fn shader_cell(view: &View, grid: [f32; 4], p: Vec3) -> usize {
        let clip = view.proj * view.view * p.extend(1.0);
        let ndc = Vec2::new(clip.x, clip.y) / clip.w;
        let slicing = Slicing {
            scale: grid[1],
            bias: grid[2],
            slices: grid[3] as usize,
            far: f32::MAX,
        };
        let (x, y, z) = cell_of(&slicing, ndc, clip.w);
        grid[0] as usize + (z * TILES_Y + y) * TILES_X + x
    }

    fn lights_in(lists: &LightLists, cell: usize) -> Vec<u32> {
        let w = lists.words[cell];
        let (first, n) = ((w >> 8) as usize, (w & 255) as usize);
        lists.words[first..first + n].to_vec()
    }

    #[test]
    fn every_lit_point_finds_its_light_in_its_cell() {
        let view = camera();
        let lights: Vec<LocalLightData> = (0..64)
            .map(|i| point((i % 8) as f32 * 2.0 - 7.0, (i / 8) as f32 * -2.0 + 4.0, 1.5))
            .collect();
        let mut lists = LightLists::default();
        lists.build(&lights, &[], &[], &[view], &[]);
        assert_eq!(lists.drawn, 64);
        assert_eq!(lists.overflow, 0);
        // Points inside each light's range, on a ring around it.
        for (slot, gl) in lists.lights.iter().enumerate() {
            let c = Vec3::from_slice(&gl.pos_range[..3]);
            for k in 0..16 {
                let a = k as f32 * std::f32::consts::TAU / 16.0;
                let p = c + Vec3::new(a.cos(), (a * 3.0).sin() * 0.5, a.sin()) * 1.2;
                let clip = view.proj * view.view * p.extend(1.0);
                if clip.w <= 0.1 || (clip.x / clip.w).abs() > 1.0 || (clip.y / clip.w).abs() > 1.0 {
                    continue;
                }
                let cell = shader_cell(&view, lists.grids[0], p);
                assert!(
                    lights_in(&lists, cell).contains(&(slot as u32)),
                    "light {slot} missing at {p}"
                );
            }
        }
    }

    #[test]
    fn lights_behind_or_beside_the_view_are_culled() {
        let view = camera();
        let lights = [point(0.0, 0.0, 1.0), point(0.0, 30.0, 1.0), point(80.0, 0.0, 1.0)];
        let mut lists = LightLists::default();
        lists.build(&lights, &[], &[], &[view], &[]);
        assert_eq!(lists.drawn, 1);
    }

    #[test]
    fn a_full_cell_keeps_the_most_important_lights_and_counts_the_rest() {
        let view = camera();
        // 300 lights on one spot; the later ones are dimmer.
        let lights: Vec<LocalLightData> = (0..300)
            .map(|i| LocalLightData {
                radiance: Vec3::splat(1.0 - i as f32 / 1000.0),
                ..point(0.0, 0.0, 0.5)
            })
            .collect();
        let mut lists = LightLists::default();
        lists.build(&lights, &[], &[], &[view], &[]);
        assert!(lists.overflow >= 45, "{}", lists.overflow);
        let cell = shader_cell(&view, lists.grids[0], Vec3::new(0.0, 1.0, 0.0));
        let kept = lights_in(&lists, cell);
        assert_eq!(kept.len(), MAX_PER_CELL as usize);
        // Slots are in priority order: the brightest 255.
        assert!(kept.iter().all(|&s| s < 255));
    }

    #[test]
    fn priority_is_brightness_over_distance_with_ties_in_id_order() {
        let eye = Vec3::ZERO;
        let mut far_bright = point(0.0, -10.0, 1.0);
        far_bright.radiance = Vec3::splat(50.0);
        let lights = [
            point(0.0, -5.0, 1.0),
            point(0.0, 5.0, 1.0),
            far_bright,
            point(0.0, -2.0, 1.0),
        ];
        let mut order = Vec::new();
        priority_order(&lights, eye, &mut order);
        // 50 / 101 beats 1 / 5; lights 0 and 1 tie (both 26 m² away) and keep id order.
        assert_eq!(order, vec![2, 3, 0, 1]);
    }

    #[test]
    fn spot_spheres_hold_their_cones() {
        for deg in [5.0f32, 30.0, 45.0, 60.0, 89.0] {
            let cos = deg.to_radians().cos();
            let l = LocalLightData {
                cos_outer: cos,
                cos_inner: cos,
                direction: Vec3::new(1.0, -1.0, 0.0).normalize(),
                ..point(0.0, 0.0, 4.0)
            };
            let (c, r) = bounding_sphere(&l);
            // Tip and the cap's rim.
            assert!(c.distance(l.position) <= r + 1e-4, "{deg}");
            let side = l.direction.any_orthonormal_vector();
            let rim = l.position + (l.direction * cos + side * (1.0 - cos * cos).sqrt()) * l.range;
            assert!(c.distance(rim) <= r + 1e-3, "{deg}");
            assert!(r <= l.range + 1e-4, "{deg}");
        }
    }

    #[test]
    fn a_steady_frame_reuses_its_arrays() {
        let view = camera();
        let lights: Vec<LocalLightData> = (0..40).map(|i| point(i as f32 - 20.0, 0.0, 2.0)).collect();
        let mut lists = LightLists::default();
        lists.build(&lights, &[], &[], &[view], &[]);
        let caps = (
            lists.words.capacity(),
            lists.lights.capacity(),
            lists.boxes.capacity(),
        );
        let first = lists.words.clone();
        lists.build(&lights, &[], &[], &[view], &[]);
        assert_eq!(
            caps,
            (
                lists.words.capacity(),
                lists.lights.capacity(),
                lists.boxes.capacity()
            )
        );
        assert_eq!(first, lists.words);
    }
}

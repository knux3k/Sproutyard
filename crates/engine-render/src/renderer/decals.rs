//! Decals (REN-7, decision 0391): boxes projected onto surfaces, read by the lit shader.
//!
//! Each frame the decals that have their images become [`GpuDecal`]s; their bounding spheres
//! join the light grid's depth range (`light_lists`), and each view's grid cell gets a
//! second list, of decal indices, newest first. The lit shader walks its cell's list oldest
//! to newest and changes base colour, normal and roughness before lighting.
//!
//! Ownership: [`DecalLists`] (owned by the `Renderer`) keeps its arrays on the heap across
//! frames and refills them in place. [`DecalImages`] owns the image array texture; its GPU
//! buffers ([`DecalGpu`]) live in `Lighting`, which binds them in group 1 (bindings 14 to
//! 17). The frame's decals are read by shared reference for one call.

use super::light_lists::{CellBox, LightLists, MAX_ENTRIES, sphere_cells};
use super::lights::{FLAG_DECALS, LightsUniform};
use super::shared::Shared;
use super::{RenderStats, Target, View};
use crate::assets::{self, Image, mips};
use crate::extract::{DecalData, FrameData};
use bytemuck::{Pod, Zeroable};
use engine_core::Diagnostic;
use glam::{Mat4, Vec3};
use std::path::Path;
use std::sync::Arc;

/// Most decals drawn in one frame; the oldest beyond it are left out and counted.
pub(crate) const MAX_FRAME_DECALS: usize = 4096;
/// Most decals one grid cell lists (the walk per pixel); a full cell keeps the newest.
pub(crate) const MAX_PER_CELL: u32 = 64;
/// Most images (colour and normal alike) the image array holds.
pub(crate) const MAX_IMAGES: usize = 32;
/// Side of one image in the array, in texels; every image is resampled to it once.
pub(crate) const LAYER_SIZE: u32 = 256;

/// One decal as the lit shader reads it (`Decal` in `pbr.wgsl`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuDecal {
    /// Rows of the world-to-box matrix: a point is inside when all three are within 0.5.
    pub inv: [[f32; 4]; 3],
    /// xyz = the box's x axis (unit, image right), w = opacity.
    pub axis_x: [f32; 4],
    /// xyz = the box's y axis (unit, against the projection), w = roughness (< 0: keep).
    pub axis_y: [f32; 4],
    /// x = colour layer, y = normal layer (< 0: none).
    pub layers: [f32; 4],
}

impl GpuDecal {
    fn new(d: &DecalData, color: u32, normal: Option<u32>) -> Self {
        let inv = d.world.inverse();
        let row = |i: usize| inv.row(i).to_array();
        Self {
            inv: [row(0), row(1), row(2)],
            axis_x: d
                .world
                .x_axis
                .truncate()
                .normalize_or(Vec3::X)
                .extend(d.opacity)
                .to_array(),
            axis_y: d
                .world
                .y_axis
                .truncate()
                .normalize_or(Vec3::Y)
                .extend(d.roughness)
                .to_array(),
            layers: [color as f32, normal.map_or(-1.0, |n| n as f32), 0.0, 0.0],
        }
    }
}

/// A sphere around a decal's box.
fn bounding_sphere(world: &Mat4) -> (Vec3, f32) {
    let half = 0.5 * (world.x_axis.truncate() + world.y_axis.truncate() + world.z_axis.truncate());
    let r = [
        half,
        half - world.x_axis.truncate(),
        half - world.y_axis.truncate(),
        half - world.z_axis.truncate(),
    ]
    .iter()
    .map(|v| v.length())
    .fold(0.0f32, f32::max);
    (world.w_axis.truncate(), r)
}

/// One frame's decal lists.
#[derive(Default)]
pub(crate) struct DecalLists {
    /// The frame's drawn decals, oldest first.
    pub decals: Vec<GpuDecal>,
    /// A bounding sphere per entry of `decals`, for the light grid's depth range.
    pub spheres: Vec<(Vec3, f32)>,
    /// One word per cell of every view's grid (first index << 8 | count), then the lists.
    pub words: Vec<u32>,
    /// Decals in at least one cell of any view.
    pub drawn: u32,
    /// Decals or list entries left out by a cap.
    pub overflow: u32,
    views: Vec<View>,
    boxes: Vec<CellBox>,
    caps: Vec<u32>,
    fill: Vec<u32>,
    seen: Vec<bool>,
}

impl DecalLists {
    /// Takes the frame's decals whose images are loaded (`layer` gives an image's layer),
    /// the newest [`MAX_FRAME_DECALS`] of them.
    pub fn collect(&mut self, decals: &[DecalData], layer: impl Fn(&str) -> Option<u32>) {
        self.decals.clear();
        self.spheres.clear();
        self.overflow = 0;
        let skip = decals.len().saturating_sub(MAX_FRAME_DECALS);
        self.overflow += skip as u32;
        for d in &decals[skip..] {
            let Some(color) = layer(&d.image) else {
                continue;
            };
            let normal = d.normal_image.as_deref().and_then(&layer);
            self.decals.push(GpuDecal::new(d, color, normal));
            self.spheres.push(bounding_sphere(&d.world));
        }
    }

    /// Fills each view's cells from the light grid `grid` built this frame (same cells, same
    /// slicing as the lights).
    pub fn bin(&mut self, grid: &LightLists, views: &[View]) {
        let cells = super::light_lists::CELLS;
        self.words.clear();
        self.drawn = 0;
        self.seen.clear();
        self.seen.resize(self.decals.len(), false);
        if grid.slicings.len() != views.len() {
            return;
        }
        self.words.resize(views.len() * cells, 0);
        for (v, view) in views.iter().enumerate() {
            self.boxes.clear();
            // Newest first, so a full cell keeps the newest marks.
            for (slot, &(center, r)) in self.spheres.iter().enumerate().rev() {
                if let Some(mut b) = sphere_cells(view, &grid.slicings[v], center, r) {
                    b.light = slot as u32;
                    self.boxes.push(b);
                }
            }
            self.overflow += super::light_lists::bin_boxes(
                &self.boxes,
                (v * cells, views.len() * cells),
                (MAX_PER_CELL, MAX_ENTRIES),
                (&mut self.words, &mut self.caps, &mut self.fill),
                &mut self.seen,
            );
        }
        self.drawn = self.seen.iter().filter(|s| **s).count() as u32;
    }
}

/// The decal step of a frame, after the light lists: bins the decals into the grid, uploads
/// them and turns the shader's walk on. Returns whether a buffer was replaced (group 1 must
/// then be rebuilt).
pub(super) fn prepare(
    (lists, grid, gpu): (&mut DecalLists, &LightLists, &mut DecalGpu),
    shared: &Shared,
    views: &[(View, &Target)],
    lu: &mut LightsUniform,
    stats: &mut RenderStats,
) -> bool {
    stats.decal_overflow = lists.overflow;
    if lists.decals.is_empty() {
        return false;
    }
    // The views without their targets, in an array kept across frames.
    let mut plain = std::mem::take(&mut lists.views);
    plain.clear();
    plain.extend(views.iter().map(|(v, _)| *v));
    lists.bin(grid, &plain);
    lists.views = plain;
    lu.count[2] |= FLAG_DECALS;
    stats.decals = lists.drawn;
    stats.decal_overflow = lists.overflow;
    gpu.write(shared, lists)
}

/// GPU copies of the lists (storage buffers that only grow) and the image sampler.
pub(crate) struct DecalGpu {
    pub decals: wgpu::Buffer,
    pub words: wgpu::Buffer,
    pub sampler: wgpu::Sampler,
}

impl DecalGpu {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            decals: storage(device, "decals", size_of::<GpuDecal>() as u64),
            words: storage(device, "decal cells", 16),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("decal images"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: 4,
                ..Default::default()
            }),
        }
    }

    fn write(&mut self, shared: &Shared, lists: &DecalLists) -> bool {
        let mut replaced = false;
        let decals: &[u8] = bytemuck::cast_slice(&lists.decals);
        let words: &[u8] = bytemuck::cast_slice(&lists.words);
        if decals.len() as u64 > self.decals.size() {
            self.decals = storage(
                &shared.device,
                "decals",
                (decals.len() as u64).next_power_of_two(),
            );
            replaced = true;
        }
        if words.len() as u64 > self.words.size() {
            self.words = storage(
                &shared.device,
                "decal cells",
                (words.len() as u64).next_power_of_two(),
            );
            replaced = true;
        }
        if !decals.is_empty() {
            shared.queue.write_buffer(&self.decals, 0, decals);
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

/// The decal image array: one layer per image, in the order first used, at most
/// [`MAX_IMAGES`]; grown by powers of two (copying what it holds) and never shrunk.
pub(crate) struct DecalImages {
    /// Image names by layer.
    names: Vec<Arc<str>>,
    /// Images that failed to load, with why; tried again only after an asset reload.
    failed: Vec<(Arc<str>, String)>,
    texture: wgpu::Texture,
    /// The array as the shader binds it (a stand-in layer until the first image).
    pub view: wgpu::TextureView,
    capacity: u32,
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn array_texture(device: &wgpu::Device, layers: u32, size: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("decal images"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        mip_level_count: mips::level_count(size, size),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn array_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("decal images"),
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

impl DecalImages {
    pub fn new(device: &wgpu::Device) -> Self {
        // A 1x1 stand-in with one layer: bound while no decal is drawn.
        let texture = array_texture(device, 1, 1);
        let view = array_view(&texture);
        Self {
            names: Vec::new(),
            failed: Vec::new(),
            texture,
            view,
            capacity: 0,
        }
    }

    /// The layer holding image `name`, once loaded.
    pub fn layer(&self, name: &str) -> Option<u32> {
        self.names.iter().position(|n| &**n == name).map(|i| i as u32)
    }

    /// Forgets images that failed, so they are tried again (after an asset reload).
    pub fn retry_failed(&mut self) {
        self.failed.clear();
    }

    /// Loads every image the frame's decals name that is not loaded yet. Returns whether the
    /// array was replaced (group 1 must then be rebuilt) and a diagnostic per decal whose
    /// image cannot be drawn.
    pub fn sync(&mut self, shared: &Shared, frame: &FrameData, base_dir: &Path) -> (bool, Vec<Diagnostic>) {
        let mut replaced = false;
        let mut errors = Vec::new();
        for d in &frame.decals {
            let names = std::iter::once((&d.image, "Decal"))
                .chain(d.normal_image.iter().map(|n| (n, "DecalSurface")));
            for (name, component) in names {
                let msg = match self.ensure(shared, name, component == "DecalSurface", base_dir) {
                    Ok(grew) => {
                        replaced |= grew;
                        continue;
                    }
                    Err(msg) => msg,
                };
                errors.push(
                    Diagnostic::error(super::codes::ASSET, msg)
                        .entity(d.entity)
                        .component(component)
                        .fix(format!(
                            "name a PNG relative to the scene file or a builtin: image; at most {MAX_IMAGES} decal images, and no game: images"
                        )),
                );
            }
        }
        (replaced, errors)
    }

    /// Loads `name` into a layer unless it is there. `Ok(true)`: the array was replaced.
    fn ensure(
        &mut self,
        shared: &Shared,
        name: &Arc<str>,
        normal: bool,
        base_dir: &Path,
    ) -> Result<bool, String> {
        if self.layer(name).is_some() {
            return Ok(false);
        }
        if let Some((_, msg)) = self.failed.iter().find(|(n, _)| n == name) {
            return Err(msg.clone());
        }
        let loaded = if self.names.len() >= MAX_IMAGES {
            Err(format!(
                "decal image `{name}` is past the cap of {MAX_IMAGES} decal images"
            ))
        } else if name.starts_with("game:") {
            Err(format!(
                "decal image `{name}`: run-time game: images cannot be decal images"
            ))
        } else {
            assets::load_image(name, base_dir).map(|img| resample(&img, LAYER_SIZE))
        };
        let img = match loaded {
            Ok(img) => img,
            Err(msg) => {
                // `Arc` clone: the name is shared with the frame's decal, not copied.
                self.failed.push((Arc::clone(name), msg.clone()));
                return Err(msg);
            }
        };
        let layer = self.names.len() as u32;
        let grew = self.grow(shared, layer + 1);
        let kind = if normal {
            mips::MipKind::Normal
        } else {
            mips::MipKind::Color { coverage: None }
        };
        let below = mips::chain(&img, kind);
        let levels = std::iter::once(img.rgba.as_slice()).chain(below.iter().map(Vec::as_slice));
        for (level, texels) in levels.enumerate() {
            let side = (LAYER_SIZE >> level).max(1);
            shared.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                    aspect: wgpu::TextureAspect::All,
                },
                texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * side),
                    rows_per_image: Some(side),
                },
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
        // `Arc` clone: one shared name, not a copy of the text.
        self.names.push(Arc::clone(name));
        Ok(grew)
    }

    /// Makes room for `layers` layers, copying the old ones on the GPU. Returns whether the
    /// texture was replaced.
    fn grow(&mut self, shared: &Shared, layers: u32) -> bool {
        if layers <= self.capacity {
            return false;
        }
        let capacity = layers.next_power_of_two().min(MAX_IMAGES as u32);
        let texture = array_texture(&shared.device, capacity, LAYER_SIZE);
        if self.capacity > 0 {
            let mut encoder = shared
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("decal images grow"),
                });
            for level in 0..mips::level_count(LAYER_SIZE, LAYER_SIZE) {
                let side = (LAYER_SIZE >> level).max(1);
                let at = |t| wgpu::TexelCopyTextureInfo {
                    texture: t,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                };
                encoder.copy_texture_to_texture(
                    at(&self.texture),
                    at(&texture),
                    wgpu::Extent3d {
                        width: side,
                        height: side,
                        depth_or_array_layers: self.capacity,
                    },
                );
            }
            shared.queue.submit([encoder.finish()]);
        }
        self.view = array_view(&texture);
        self.texture = texture;
        self.capacity = capacity;
        true
    }
}

/// `img` resampled to `side` by `side` texels (bilinear, texel centres aligned), keeping
/// its colour space.
fn resample(img: &Image, side: u32) -> Image {
    let (w, h) = (img.width.max(1), img.height.max(1));
    let mut rgba = vec![0u8; (side * side * 4) as usize];
    if img.rgba.len() < (w * h * 4) as usize {
        return Image {
            width: side,
            height: side,
            rgba,
            srgb: img.srgb,
        };
    }
    let texel = |x: u32, y: u32, c: usize| f32::from(img.rgba[((y * w + x) * 4) as usize + c]);
    for y in 0..side {
        let sy = ((y as f32 + 0.5) * h as f32 / side as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (y0, fy) = (sy.floor() as u32, sy.fract());
        let y1 = (y0 + 1).min(h - 1);
        for x in 0..side {
            let sx = ((x as f32 + 0.5) * w as f32 / side as f32 - 0.5).clamp(0.0, (w - 1) as f32);
            let (x0, fx) = (sx.floor() as u32, sx.fract());
            let x1 = (x0 + 1).min(w - 1);
            for c in 0..4 {
                let top = texel(x0, y0, c) * (1.0 - fx) + texel(x1, y0, c) * fx;
                let bottom = texel(x0, y1, c) * (1.0 - fx) + texel(x1, y1, c) * fx;
                rgba[((y * side + x) * 4) as usize + c] = (top * (1.0 - fy) + bottom * fy).round() as u8;
            }
        }
    }
    Image {
        width: side,
        height: side,
        rgba,
        srgb: img.srgb,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::light_lists::CELLS;

    fn camera() -> View {
        let eye = Vec3::new(0.0, 2.0, 10.0);
        View {
            view: glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y),
            proj: glam::camera::rh::proj::directx::perspective(60f32.to_radians(), 16.0 / 9.0, 0.1, 200.0),
            eye,
            clear: [0.0; 4],
        }
    }

    fn decal(entity: u64, x: f32) -> DecalData {
        DecalData {
            entity,
            world: Mat4::from_translation(Vec3::new(x, 0.0, 0.0))
                * Mat4::from_scale(Vec3::new(1.0, 0.5, 1.0)),
            image: "a.png".into(),
            normal_image: None,
            opacity: 1.0,
            roughness: -1.0,
        }
    }

    fn gpu_decals(decals: &[DecalData]) -> DecalLists {
        let mut lists = DecalLists::default();
        for d in decals {
            lists.decals.push(GpuDecal::new(d, 0, None));
            lists.spheres.push(bounding_sphere(&d.world));
        }
        lists
    }

    #[test]
    fn the_box_test_finds_points_inside_and_its_sphere_holds_it() {
        let world = Mat4::from_scale_rotation_translation(
            Vec3::new(2.0, 0.5, 1.0),
            glam::Quat::from_rotation_x(1.0),
            Vec3::new(1.0, 2.0, 3.0),
        );
        let g = GpuDecal::new(
            &DecalData {
                world,
                ..decal(1, 0.0)
            },
            0,
            None,
        );
        let local = |p: Vec3| {
            let q = p.extend(1.0);
            Vec3::new(
                glam::Vec4::from(g.inv[0]).dot(q),
                glam::Vec4::from(g.inv[1]).dot(q),
                glam::Vec4::from(g.inv[2]).dot(q),
            )
        };
        let (c, r) = bounding_sphere(&world);
        for corner in 0..8 {
            let o = Vec3::new(
                if corner & 1 == 0 { -0.5 } else { 0.5 },
                if corner & 2 == 0 { -0.5 } else { 0.5 },
                if corner & 4 == 0 { -0.5 } else { 0.5 },
            );
            let p = world.transform_point3(o * 0.99);
            assert!(local(p).abs().max_element() < 0.5);
            assert!(p.distance(c) <= r + 1e-4);
            let outside = world.transform_point3(o * 1.02);
            assert!(local(outside).abs().max_element() > 0.5);
        }
    }

    #[test]
    fn decals_land_in_the_cells_of_the_light_grid_newest_first() {
        let view = camera();
        let decals: Vec<DecalData> = (0..8).map(|i| decal(i, 0.0)).collect();
        let mut lists = gpu_decals(&decals);
        let mut grid = LightLists::default();
        grid.build(&[], &[], &[], &[view], &lists.spheres);
        lists.bin(&grid, &[view]);
        assert_eq!(lists.drawn, 8);
        assert_eq!(lists.overflow, 0);
        // The cell under the decals' centre lists all eight, newest (slot 7) first.
        let s = grid.slicings[0];
        let clip = view.proj * view.view * Vec3::ZERO.extend(1.0);
        let (x, y, z) = super::super::light_lists::cell_of(&s, (clip.truncate().truncate()) / clip.w, clip.w);
        let w = lists.words
            [(z * super::super::light_lists::TILES_Y + y) * super::super::light_lists::TILES_X + x];
        let (first, n) = ((w >> 8) as usize, (w & 255) as usize);
        assert_eq!(lists.words[first..first + n], [7, 6, 5, 4, 3, 2, 1, 0]);
        assert!(lists.words.len() > CELLS);
    }

    #[test]
    fn a_full_cell_keeps_the_newest_and_counts_the_rest() {
        let view = camera();
        let decals: Vec<DecalData> = (0..100).map(|i| decal(i, 0.0)).collect();
        let mut lists = gpu_decals(&decals);
        let mut grid = LightLists::default();
        grid.build(&[], &[], &[], &[view], &lists.spheres);
        lists.bin(&grid, &[view]);
        assert!(lists.overflow >= 36);
        for c in 0..CELLS {
            let w = lists.words[c];
            let (first, n) = ((w >> 8) as usize, (w & 255) as usize);
            assert!(n <= MAX_PER_CELL as usize);
            assert!(
                lists.words[first..first + n].iter().all(|&s| s >= 36),
                "only the newest"
            );
        }
    }

    #[test]
    fn the_newest_decals_are_kept_past_the_frame_cap() {
        let decals: Vec<DecalData> = (0..MAX_FRAME_DECALS as u64 + 10).map(|i| decal(i, 0.0)).collect();
        let layer = |n: &str| (n == "a.png").then_some(0);
        let mut lists = DecalLists::default();
        lists.collect(&decals, layer);
        assert_eq!(lists.decals.len(), MAX_FRAME_DECALS);
        assert_eq!(lists.overflow, 10);
        // Decals whose image is not loaded are not drawn.
        let other = [DecalData {
            image: "b.png".into(),
            ..decal(1, 0.0)
        }];
        lists.collect(&other, layer);
        assert!(lists.decals.is_empty());
    }

    #[test]
    fn resampling_keeps_a_flat_image_flat_and_scales_a_ramp() {
        let flat = Image {
            width: 3,
            height: 5,
            rgba: [10, 20, 30, 255].repeat(15),
            srgb: true,
        };
        let out = resample(&flat, 8);
        assert_eq!((out.width, out.height), (8, 8));
        assert!(
            out.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [10, 20, 30, 255])
        );
        let ramp = Image {
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 255, 255, 255, 255, 255],
            srgb: false,
        };
        let out = resample(&ramp, 4);
        let reds: Vec<u8> = out.rgba.as_chunks::<4>().0[..4].iter().map(|p| p[0]).collect();
        assert_eq!(reds, vec![0, 64, 191, 255]);
    }
}

//! What every pass reads (decision 0405): the device, the bind group layouts, the view and
//! lights uniform buffers and their groups, and the small helpers passes use to fill buffers.
//!
//! `Shared` is one plain struct owned by the `Renderer`. It is built once in `Renderer::new`
//! and never changes afterwards, so passes borrow it (`&Shared`) next to a mutable borrow of
//! their own state without the borrow checker seeing a conflict.

use super::lights::LightsUniform;
use super::models::MaterialUniform;
use super::{MAX_CASCADES, MAX_LOCAL_SHADOW_LAYERS, MAX_VIEWS};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use std::num::NonZeroU64;

/// Dynamic uniform offsets must be multiples of this (WebGPU minimum alignment).
pub(crate) const VIEW_STRIDE: u64 = 256;
/// View buffer slots: world and UI per view, the sun's cascades, local shadow layers, both
/// eyes' world views packed together for single-pass stereo (two slots), and the roof map of
/// rain and snow (REN-14).
const VIEW_SLOTS: u64 = 2 * MAX_VIEWS as u64 + MAX_CASCADES as u64 + MAX_LOCAL_SHADOW_LAYERS as u64 + 3;
/// View buffer slot of the roof map (REN-14, decision 0409).
pub(crate) const ROOF_SLOT: u64 = STEREO_SLOT + 2;
/// First view buffer slot of the packed stereo views (decision 0285).
pub(crate) const STEREO_SLOT: u64 = LOCAL_SHADOW_SLOT + MAX_LOCAL_SHADOW_LAYERS as u64;
/// First view buffer slot of the sun's shadow cascades.
pub(crate) const SUN_SHADOW_SLOT: u64 = 2 * MAX_VIEWS as u64;
/// First view buffer slot of the local light shadow layers.
pub(crate) const LOCAL_SHADOW_SLOT: u64 = SUN_SHADOW_SLOT + MAX_CASCADES as u64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ViewUniform {
    pub view_proj: [[f32; 4]; 4],
    pub eye: [f32; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    /// The view's light grid (decision 0380): first cell, slice scale, slice bias, slices
    /// (all zero: none).
    pub cluster: [f32; 4],
    /// The target's size in pixels: width, height, 1 / width, 1 / height (decision 0711);
    /// zero for light views.
    pub viewport: [f32; 4],
}

impl ViewUniform {
    /// The uniform of a light's or the screen's view-projection `m`; `w` of `eye` is game time.
    pub fn of(m: Mat4, time: f32) -> Self {
        Self {
            view_proj: mat(m),
            eye: [0.0, 0.0, 0.0, time],
            inv_view_proj: mat(m.inverse()),
            cluster: [0.0; 4],
            viewport: [0.0; 4],
        }
    }
}

/// Device, layouts and the per-frame uniform buffers every pass binds.
pub(crate) struct Shared {
    pub device: wgpu::Device,
    /// Every pipeline is made and counted here (decision 0412).
    pub pipes: crate::pipeline_maker::PipelineMaker,
    pub queue: wgpu::Queue,
    pub view_layout: wgpu::BindGroupLayout,
    pub lights_layout: wgpu::BindGroupLayout,
    pub material_layout: wgpu::BindGroupLayout,
    pub sprite_tex_layout: wgpu::BindGroupLayout,
    pub view_buffer: wgpu::Buffer,
    pub view_group: wgpu::BindGroup,
    /// Both eyes' world views as one array, for single-pass stereo (decision 0285).
    pub stereo_group: wgpu::BindGroup,
    pub lights_buffer: wgpu::Buffer,
    /// Far cloud cells (REN-16): cover and rain packed in one `u32` each, read by
    /// `cloud_far_cell` in `pbr.wgsl`. Written only on frames that have a far grid.
    pub cloud_far_buffer: wgpu::Buffer,
    /// The device draws both eyes in one pass (`MULTIVIEW`).
    pub multiview: bool,
}

impl Shared {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, sample_count: u32) -> Self {
        let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let view_size = size_of::<ViewUniform>() as u64;
        let lights_size = size_of::<LightsUniform>() as u64;

        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        // No minimum size: the stereo group (decision 0285) binds both eyes' views to the
        // same layout, and wgpu checks the bound size against each pipeline when drawing.
        let view_layout = layout("view", &[uniform_entry(0, vf, true, 0)]);
        let lights_layout = layout("lights", &super::lights::lights_layout_entries());
        let material_layout = layout(
            "material",
            &[
                uniform_entry(
                    0,
                    wgpu::ShaderStages::FRAGMENT,
                    false,
                    size_of::<MaterialUniform>() as u64,
                ),
                texture_entry(1),
                texture_entry(2),
                texture_entry(3),
                sampler_entry(4),
                texture_entry(5),
                // Ambient occlusion of an entity's own textures (decision 0401).
                texture_entry(6),
            ],
        );
        let sprite_tex_layout = layout("sprite texture", &[texture_entry(0), sampler_entry(1)]);

        let buffer = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        // Two slots per view (world, UI), one for the sun's shadow map, one per local light
        // shadow layer.
        let view_buffer = buffer("views", VIEW_STRIDE * VIEW_SLOTS);
        let lights_buffer = buffer("lights", lights_size);
        let group = |label, layout: &wgpu::BindGroupLayout, res| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: res,
                }],
            })
        };
        let view_group = group("view", &view_layout, buffer_resource(&view_buffer, view_size));
        // Both eyes' views as one array (decision 0285), at the stereo slot's offset.
        let stereo_group = group(
            "view (stereo)",
            &view_layout,
            buffer_resource(&view_buffer, 2 * view_size),
        );
        Self {
            device: device.clone(),
            pipes: crate::pipeline_maker::PipelineMaker::new(device),
            queue: queue.clone(),
            view_layout,
            lights_layout,
            material_layout,
            sprite_tex_layout,
            view_buffer,
            view_group,
            stereo_group,
            lights_buffer,
            cloud_far_buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cloud far cells"),
                size: (crate::clouds::FAR_BUFFER_CELLS * size_of::<u32>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            // Multisampled two-layer targets need MULTISAMPLE_ARRAY (Vulkan, Metal; not DX12).
            multiview: device.features().contains(wgpu::Features::MULTIVIEW)
                && device.limits().max_multiview_view_count >= 2
                && (sample_count == 1 || device.features().contains(wgpu::Features::MULTISAMPLE_ARRAY)),
        }
    }

    /// Writes `mats` as view uniforms into consecutive slots from `first_slot`.
    pub fn write_views(&self, first_slot: u64, mats: &[Mat4], time: f32) {
        let mut bytes = vec![0u8; mats.len() * VIEW_STRIDE as usize];
        for (k, m) in mats.iter().enumerate() {
            let at = k * VIEW_STRIDE as usize;
            bytes[at..at + size_of::<ViewUniform>()]
                .copy_from_slice(bytemuck::bytes_of(&ViewUniform::of(*m, time)));
        }
        self.queue
            .write_buffer(&self.view_buffer, first_slot * VIEW_STRIDE, &bytes);
    }
}

pub(crate) fn mat(m: Mat4) -> [[f32; 4]; 4] {
    m.to_cols_array_2d()
}

pub(crate) fn uniform_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
    dynamic: bool,
    size: u64,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: NonZeroU64::new(size),
        },
        count: None,
    }
}

pub(crate) fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

pub(crate) fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

/// A read-only storage buffer of the fragment stage (the light lists, decision 0380).
pub(crate) fn storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// A storage buffer the CPU fills with `write_buffer`, at least 16 bytes (an empty list still
/// binds).
pub(crate) fn storage_buffer(device: &wgpu::Device, label: &'static str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(crate) fn buffer_resource(buffer: &wgpu::Buffer, size: u64) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer,
        offset: 0,
        size: NonZeroU64::new(size),
    })
}

/// Writes `data` into `slot`, recreating the buffer when it is too small.
pub(crate) fn write_growable<T: Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    slot: &mut Option<wgpu::Buffer>,
    data: &[T],
    usage: wgpu::BufferUsages,
) {
    let bytes: &[u8] = bytemuck::cast_slice(data);
    let buffer = growable(device, slot, bytes.len() as u64, usage);
    queue.write_buffer(buffer, 0, bytes);
}

/// `slot`'s buffer, replaced by one twice as large as needed when it holds fewer than `len`
/// bytes.
pub(super) fn growable<'b>(
    device: &wgpu::Device,
    slot: &'b mut Option<wgpu::Buffer>,
    len: u64,
    usage: wgpu::BufferUsages,
) -> &'b wgpu::Buffer {
    if slot.as_ref().is_none_or(|b| b.size() < len) {
        *slot = None;
    }
    slot.get_or_insert_with(|| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite batch"),
            size: len.next_power_of_two().max(1024),
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    })
}

/// Writes `data[order[0]], data[order[1]], ...` to the start of `slot`'s buffer (grown as
/// [`write_growable`] does), copying each element once, in order, into the upload memory
/// (decision 0108). Equivalent to gathering into a vector and writing that, without the
/// vector or the second copy.
pub(crate) fn write_gathered<const SIZE: usize>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    slot: &mut Option<wgpu::Buffer>,
    (order, bytes): (&[u32], impl Fn(u32) -> [u8; SIZE]),
    usage: wgpu::BufferUsages,
) {
    let len = (order.len() * SIZE) as u64;
    let buffer = growable(device, slot, len, usage);
    let Some(mut view) = wgpu::BufferSize::new(len).and_then(|n| queue.write_buffer_with(buffer, 0, n))
    else {
        // Not expected (the buffer was just sized for it); writing a gathered copy instead
        // keeps the frame right.
        let gathered: Vec<[u8; SIZE]> = order.iter().map(|&i| bytes(i)).collect();
        queue.write_buffer(buffer, 0, gathered.as_flattened());
        return;
    };
    let (chunks, _) = view.slice(..).into_chunks::<SIZE>();
    for (dst, &i) in chunks.into_iter().zip(order) {
        dst.write(bytes(i));
    }
}

/// A multiply-rotate hash (the one rustc uses internally) for small keys of integers that
/// the engine makes itself: several times cheaper than the default SipHash, which defends
/// against keys chosen by an attacker, something group keys cannot be.
#[derive(Default, Clone, Copy)]
pub(crate) struct FastHasher(u64);

impl std::hash::Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(u64::from(n));
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

pub(crate) type BuildFast = std::hash::BuildHasherDefault<FastHasher>;

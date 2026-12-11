//! Bloom (decision 0064): with the `Bloom` resource, models are drawn into a floating-point
//! (HDR) target instead of the final one. The light above a threshold is blurred through a
//! chain of half-size images and added back, then a composite pass tone maps the sum into
//! the final target, where sprites and UI are drawn as usual (no glow, no tone mapping).
//!
//! The targets are shared by every view of a frame (the views are drawn one after the
//! other in one encoder) and kept per size, so stereo eyes of one size share one set.

use bytemuck::{Pod, Zeroable};
use std::collections::BTreeMap;
use std::num::NonZeroU64;

/// Format of the HDR target and the glow chain.
pub(crate) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Most glow levels (half, quarter, ... size).
const MAX_LEVELS: usize = 6;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostUniform {
    /// threshold, intensity / levels, exposure, tone map (1) or clamp (0)
    params: [f32; 4],
}

/// Textures for one target size.
pub(crate) struct PostTargets {
    /// Multisampled HDR color when the renderer multisamples.
    pub msaa: Option<wgpu::TextureView>,
    /// Single-sample HDR color (the resolve target when multisampling).
    pub hdr: wgpu::TextureView,
    /// Glow levels, largest first.
    levels: Vec<wgpu::TextureView>,
    /// Bind group reading the HDR image (prefilter), then each level (down and up).
    read_hdr: wgpu::BindGroup,
    read_level: Vec<wgpu::BindGroup>,
    composite: wgpu::BindGroup,
    /// The HDR image with a black glow: what the effects pass reads without bloom (REN-5).
    plain: wgpu::BindGroup,
    /// Post effects state of this size (REN-5); empty until a frame has effects.
    pub extra: crate::effects::EffectTargets,
    /// This size's settings: the intensity is divided by its own level count, so views of
    /// different sizes in one frame each get theirs (decision 0286).
    uniform: wgpu::Buffer,
    used: bool,
}

pub(crate) struct Post {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    prefilter: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    /// Stand-in for the unused glow binding of the chain passes.
    dummy: wgpu::TextureView,
    sample_count: u32,
    /// Depth state of the composite: the final pass's depth, neither tested nor written.
    composite_depth: wgpu::DepthStencilState,
    targets: BTreeMap<(u32, u32), PostTargets>,
}

fn texture(device: &wgpu::Device, label: &str, size: (u32, u32), samples: u32, mips: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: mips,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format: HDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

impl Post {
    pub fn new(
        pipes: &crate::pipeline_maker::PipelineMaker,
        color_format: wgpu::TextureFormat,
        sample_count: u32,
        depth: wgpu::DepthStencilState,
    ) -> Self {
        let device = &pipes.device;
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[
                tex(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(size_of::<PostUniform>() as u64),
                    },
                    count: None,
                },
                tex(3),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/post.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |label, entry, format, blend, depth: Option<wgpu::DepthStencilState>, samples| {
            pipes.render(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: depth,
                multisample: wgpu::MultisampleState {
                    count: samples,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let add = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        // The composite runs in the final pass, which also holds the scene depth (kept for
        // sprites); it neither tests nor writes it.
        let composite_depth = wgpu::DepthStencilState {
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            ..depth
        };
        Self {
            prefilter: pipeline("bloom prefilter", "fs_prefilter", HDR_FORMAT, None, None, 1),
            down: pipeline("bloom down", "fs_down", HDR_FORMAT, None, None, 1),
            up: pipeline("bloom up", "fs_up", HDR_FORMAT, Some(add), None, 1),
            composite: pipeline(
                "bloom composite",
                "fs_composite",
                color_format,
                None,
                Some(composite_depth.clone()),
                sample_count,
            ),
            composite_depth,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("post"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            dummy: texture(device, "post dummy", (1, 1), 1, 1).create_view(&Default::default()),
            layout,
            sample_count,
            targets: BTreeMap::new(),
        }
    }

    /// Glow levels for an image of `size`: halving until the smaller side drops below 8.
    fn level_sizes(size: (u32, u32)) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        let (mut w, mut h) = ((size.0 / 2).max(1), (size.1 / 2).max(1));
        while out.len() < MAX_LEVELS {
            out.push((w, h));
            if w.min(h) < 16 {
                break;
            }
            (w, h) = (w / 2, h / 2);
        }
        out
    }

    /// Makes sure targets exist for every size in `sizes`; frees sizes not asked for.
    pub fn prepare(&mut self, device: &wgpu::Device, sizes: &[(u32, u32)]) {
        for t in self.targets.values_mut() {
            t.used = false;
        }
        for &size in sizes {
            if let Some(t) = self.targets.get_mut(&size) {
                t.used = true;
                continue;
            }
            let t = self.build(device, size);
            self.targets.insert(size, t);
        }
        self.targets.retain(|_, t| t.used);
    }

    fn build(&self, device: &wgpu::Device, size: (u32, u32)) -> PostTargets {
        let hdr = texture(device, "hdr", size, 1, 1).create_view(&Default::default());
        let msaa = (self.sample_count > 1).then(|| {
            texture(device, "hdr msaa", size, self.sample_count, 1).create_view(&Default::default())
        });
        let levels: Vec<wgpu::TextureView> = Self::level_sizes(size)
            .into_iter()
            .map(|s| texture(device, "glow", s, 1, 1).create_view(&Default::default()))
            .collect();
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post"),
            size: size_of::<PostUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = |src: &wgpu::TextureView, glow: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(glow),
                    },
                ],
            })
        };
        PostTargets {
            read_hdr: group(&hdr, &self.dummy),
            read_level: levels.iter().map(|l| group(l, &self.dummy)).collect(),
            composite: group(&hdr, &levels[0]),
            plain: group(&hdr, &self.dummy),
            extra: Default::default(),
            msaa,
            hdr,
            levels,
            uniform,
            used: true,
        }
    }

    pub fn targets(&self, size: (u32, u32)) -> &PostTargets {
        &self.targets[&size]
    }

    /// Every size's HDR image, size and effects state, for the effects to prepare.
    pub fn effect_targets(
        &mut self,
    ) -> impl Iterator<Item = (&wgpu::TextureView, (u32, u32), &mut crate::effects::EffectTargets)> {
        self.targets
            .iter_mut()
            .map(|(size, t)| (&t.hdr, *size, &mut t.extra))
    }

    /// Group 0 of the post passes, for the effects to share.
    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    pub fn composite_depth(&self) -> wgpu::DepthStencilState {
        self.composite_depth.clone()
    }

    /// Group 0 of the effects pass: with the glow when the frame has bloom.
    pub fn effects_group(t: &PostTargets, bloom: bool) -> &wgpu::BindGroup {
        if bloom { &t.composite } else { &t.plain }
    }

    /// Writes this frame's settings. `exposure` is `Some` with tone mapping on, whose curve
    /// goes in the fourth number: 1 filmic, 2 neutral, 3 none (0: no tone mapping, a clamp).
    pub fn write(
        &self,
        queue: &wgpu::Queue,
        t: &PostTargets,
        threshold: f32,
        intensity: f32,
        (exposure, curve): (Option<f32>, engine_core::spatial::ToneCurveKind),
        size: (u32, u32),
    ) {
        let levels = Self::level_sizes(size).len() as f32;
        let u = PostUniform {
            params: [
                threshold.max(0.0),
                intensity.max(0.0) / levels,
                exposure.unwrap_or(1.0),
                match (exposure, curve) {
                    (None, _) => 0.0,
                    (Some(_), engine_core::spatial::ToneCurveKind::Filmic) => 1.0,
                    (Some(_), engine_core::spatial::ToneCurveKind::Neutral) => 2.0,
                    (Some(_), engine_core::spatial::ToneCurveKind::Off) => 3.0,
                },
            ],
        };
        queue.write_buffer(&t.uniform, 0, bytemuck::bytes_of(&u));
    }

    /// Records the glow chain for `t` (after the HDR pass, before the composite). Returns
    /// the passes recorded.
    pub fn glow(&self, t: &PostTargets, encoder: &mut wgpu::CommandEncoder) -> u32 {
        let pass = |encoder: &mut wgpu::CommandEncoder,
                    pipeline: &wgpu::RenderPipeline,
                    group: &wgpu::BindGroup,
                    target: &wgpu::TextureView,
                    load: wgpu::LoadOp<wgpu::Color>| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
        pass(encoder, &self.prefilter, &t.read_hdr, &t.levels[0], clear);
        for i in 1..t.levels.len() {
            pass(encoder, &self.down, &t.read_level[i - 1], &t.levels[i], clear);
        }
        for i in (1..t.levels.len()).rev() {
            pass(
                encoder,
                &self.up,
                &t.read_level[i],
                &t.levels[i - 1],
                wgpu::LoadOp::Load,
            );
        }
        (2 * t.levels.len() - 1) as u32
    }

    /// Draws the glow plus the HDR image, tone mapped, into the current (final) pass.
    pub fn composite(&self, t: &PostTargets, pass: &mut wgpu::RenderPass) {
        pass.set_pipeline(&self.composite);
        pass.set_bind_group(0, &t.composite, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Inverse of the tone curve in `pbr.wgsl` (Narkowicz's ACES fit), per channel: the linear
/// value that maps to `y`. Used so the clear color and fog color look the same with bloom
/// (tone mapped after blending) as without it (tone mapped before).
pub(crate) fn untonemap(y: f32) -> f32 {
    let y = y.clamp(0.0, 0.99);
    let (a, b, c) = (2.43 * y - 2.51, 0.59 * y - 0.03, 0.14 * y);
    let disc = (b * b - 4.0 * a * c).max(0.0);
    ((-b - disc.sqrt()) / (2.0 * a)).max(0.0)
}

/// Khronos PBR Neutral (decision 0597), as `neutral` in `post.wgsl`.
pub(crate) fn neutral(c: glam::Vec3) -> glam::Vec3 {
    const START: f32 = 0.8 - 0.04;
    const DESAT: f32 = 0.15;
    let c = c.max(glam::Vec3::ZERO);
    let x = c.min_element();
    let offset = if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
    let col = c - offset;
    let peak = col.max_element();
    if peak < START {
        return col;
    }
    let d = 1.0 - START;
    let new_peak = 1.0 - d * d / (peak + d - START);
    let col = col * (new_peak / peak);
    let g = 1.0 - 1.0 / (DESAT * (peak - new_peak) + 1.0);
    col.lerp(glam::Vec3::splat(new_peak), g)
}

/// The linear light that the tone curve `curve` (with exposure 1) maps to the colour `c`, so a
/// clear or fog colour drawn through the floating-point target comes out as given. Filmic
/// inverts per channel; neutral mixes channels, so it is solved by Newton steps on each
/// channel (a few, from `c`: the curve is the identity below 0.76 but for a small offset).
pub(crate) fn untone(c: glam::Vec3, curve: engine_core::spatial::ToneCurveKind) -> glam::Vec3 {
    use engine_core::spatial::ToneCurveKind as K;
    match curve {
        K::Filmic => glam::Vec3::new(untonemap(c.x), untonemap(c.y), untonemap(c.z)),
        K::Off => c,
        K::Neutral => {
            let want = c.clamp(glam::Vec3::ZERO, glam::Vec3::splat(0.99));
            let mut x = want;
            for _ in 0..32 {
                let got = neutral(x);
                let err = want - got;
                if err.abs().max_element() < 1e-6 {
                    break;
                }
                let h = 1e-3;
                let slope = glam::Vec3::new(
                    (neutral(x + glam::Vec3::X * h).x - got.x) / h,
                    (neutral(x + glam::Vec3::Y * h).y - got.y) / h,
                    (neutral(x + glam::Vec3::Z * h).z - got.z) / h,
                );
                x = (x + err / slope.max(glam::Vec3::splat(1e-3)))
                    .clamp(glam::Vec3::ZERO, glam::Vec3::splat(1e4));
            }
            x
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untone_inverts_each_curve() {
        use engine_core::spatial::ToneCurveKind as K;
        // Neutral cannot make a bright saturated colour (highlights turn toward white), so
        // the check covers colours below the shoulder and bright greys.
        for r in 0..8 {
            for g in 0..8 {
                let c = glam::Vec3::new(r as f32 / 10.0, g as f32 / 10.0, 0.3);
                let n = untone(c, K::Neutral);
                assert!(
                    (neutral(n) - c).abs().max_element() < 2e-3,
                    "{c} {n} {}",
                    neutral(n)
                );
                assert_eq!(untone(c, K::Off), c);
            }
        }
        for v in [0.8f32, 0.9, 0.95] {
            let c = glam::Vec3::splat(v);
            assert!(
                (neutral(untone(c, K::Neutral)) - c).abs().max_element() < 2e-3,
                "{v}"
            );
        }
        // Below the shoulder neutral keeps hue: only the small offset moves the channels.
        let c = glam::Vec3::new(0.5, 0.25, 0.125);
        let m = neutral(c);
        assert!((m - (c - 0.04)).abs().max_element() < 1e-6);
    }

    fn tonemap(x: f32) -> f32 {
        ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
    }

    #[test]
    fn untonemap_inverts_the_tone_curve() {
        for i in 0..=98 {
            let y = i as f32 / 100.0;
            assert!((tonemap(untonemap(y)) - y).abs() < 1e-4, "{y}");
        }
    }

    #[test]
    fn glow_levels_halve_down_to_a_small_image() {
        let l = Post::level_sizes((1920, 1080));
        assert_eq!(l.len(), MAX_LEVELS);
        assert_eq!(l[0], (960, 540));
        assert_eq!(Post::level_sizes((64, 32)), vec![(32, 16), (16, 8)]);
    }
}

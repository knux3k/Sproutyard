//! Particles (decision 0282): one uniform per emitter, one instanced draw of six vertices per
//! particle slot; the vertex shader (`shaders/particles.wgsl`) computes every particle from
//! game time. The CPU cost is one small uniform per emitter, whatever the particle count.

use crate::extract::{FrameData, ParticleDraw};
use bytemuck::{Pod, Zeroable};
use engine_core::particles::{self as pk, ParticleShapeKind};
use engine_core::spatial::{Color, ParticleBlend, ParticleEmitter};
use glam::Vec3;
use std::num::NonZeroU64;
use std::sync::OnceLock;

/// Bytes per emitter in the uniform buffer: a multiple of the dynamic offset alignment
/// wgpu guarantees (256) that holds [`EmitterUniform`].
const STRIDE: u64 = 768;

/// Flags in `EmitterUniform::d[2]`; the shader reads the same bits.
const FLAG_BURST: u32 = 1;
const FLAG_WRAP: u32 = 2;
const FLAG_STRETCH: u32 = 4;
const FLAG_TRAIL: u32 = 8;
const FLAG_RANDOM_FRAME: u32 = 16;
const SHAPE_SHIFT: u32 = 8;

/// One emitter's data for the vertex shader. Plain `f32`/`u32` arrays so the layout is the
/// WGSL struct's byte for byte (every member 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct EmitterUniform {
    model: [[f32; 4]; 4],
    /// Inverse of `model`, to bring gravity and the world anchor into the entity's axes.
    inverse: [[f32; 4]; 4],
    start_color: [f32; 4],
    end_color: [f32; 4],
    /// rate, lifetime, speed, cos(spread)
    a: [f32; 4],
    /// gravity, start size, end size, start radius
    b: [f32; 4],
    /// age of particle `first` (or of the burst), exposure, drag, noise meters
    c: [f32; 4],
    /// seed, first particle number, flags | shape << 8, trail segments
    d: [u32; 4],
    /// shape size xyz, noise frequency
    shape: [f32; 4],
    /// size range min, max, density share, stretch seconds
    look: [f32; 4],
    /// trail seconds, trail end width, frames per second, 0
    trail: [f32; 4],
    /// light multiplier rgb, soft distance in meters (0: hard, REN-13)
    light: [f32; 4],
    /// frame columns, rows, colour keys, size keys
    counts: [u32; 4],
    /// direction gravity pulls against (world, unit), 0
    up: [f32; 4],
    /// burst start offset in the entity's axes, 0
    offset: [f32; 4],
    colors: [[f32; 4]; 8],
    color_at: [[f32; 4]; 2],
    sizes: [[f32; 4]; 2],
    size_at: [[f32; 4]; 2],
    /// Height fog (decision 0397): color and density.
    fog: [f32; 4],
    /// Base height, falloff, 1 when on, 1 for alpha blend.
    fog_height: [f32; 4],
    /// Fog color toward the sun.
    fog_sun: [f32; 4],
    /// Direction toward the sun, 1 when there is one.
    sun: [f32; 4],
}

/// The frame's height fog as particles draw it (decision 0397), in the colors of the target
/// they draw into. Built by the renderer from its lights uniform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ParticleFog {
    /// Fog color and density.
    pub fog: [f32; 4],
    /// Base height and falloff.
    pub base: f32,
    pub falloff: f32,
    /// Fog color toward the sun.
    pub sun_tint: [f32; 3],
    /// Direction toward the sun, when there is one.
    pub sun: Option<[f32; 3]>,
}

const _: () = assert!(size_of::<EmitterUniform>() as u64 <= STRIDE);

/// Which particle slots one emitter draws this frame, and how.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// Number of the oldest particle that may still be alive.
    pub first: u64,
    /// Slots drawn (particles `first .. first + count`); ones not alive are skipped on the GPU.
    pub count: u32,
    /// Age in seconds of particle `first`.
    pub age_first: f64,
}

/// The particles of `e` alive at game time `time` (seconds). Computed in double precision,
/// so hours of game time keep particle ages exact to well under a frame.
pub fn span(e: &ParticleEmitter, time: f64) -> Option<Span> {
    let rate = e.rate as f64;
    let life = e.lifetime as f64;
    if !(rate > 0.0 && life > 0.0 && time >= 0.0) || !rate.is_finite() || !life.is_finite() {
        return None;
    }
    // Particle n starts at n / rate; the newest has n = floor(time * rate).
    let newest = (time * rate).floor();
    let oldest = ((time - life) * rate).floor() + 1.0;
    let first = oldest.max(0.0);
    let count = (newest - first + 1.0).clamp(0.0, ParticleEmitter::MAX as f64) as u32;
    // With more than MAX alive, the newest MAX are drawn.
    let first = newest + 1.0 - count as f64;
    (count > 0).then_some(Span {
        first: first as u64,
        count,
        age_first: time - first / rate,
    })
}

/// One instanced draw: an emitter's stream or one of its bursts.
struct Draw {
    /// Offset of its uniform in the buffer.
    offset: u32,
    /// Vertices per particle: 6, or 6 per trail segment.
    vertices: u32,
    /// Particle slots.
    count: u32,
    image: String,
    blend: ParticleBlend,
    /// Fades before surfaces (`ParticleSoft`): drawn with the soft pipeline when the view
    /// has a depth copy.
    soft: bool,
}

/// The uniform of one emitter, without its span (filled per draw).
fn uniform(p: &ParticleDraw, frame: &FrameData, exposure: Option<f32>) -> EmitterUniform {
    let e = &p.emitter;
    let parts = &p.parts;
    let color = |c: Color| [c.r, c.g, c.b, c.a];
    let mut u = EmitterUniform::zeroed();
    u.model = p.world.to_cols_array_2d();
    u.inverse = p.world.inverse().to_cols_array_2d();
    u.start_color = color(e.start_color);
    u.end_color = color(e.end_color);
    u.a = [
        e.rate,
        e.lifetime,
        e.speed,
        e.spread_degrees.clamp(0.0, 180.0).to_radians().cos(),
    ];
    u.b = [
        e.gravity,
        e.start_size.max(0.0),
        e.end_size.max(0.0),
        e.radius.max(0.0),
    ];
    u.c[1] = exposure.unwrap_or(0.0).max(0.0);
    u.d[0] = e.seed;
    u.look = [1.0, 1.0, 1.0, 0.0];
    u.light = [1.0, 1.0, 1.0, 0.0];
    u.up = [0.0, 1.0, 0.0, 0.0];
    let mut flags = 0;
    if let Some(s) = parts.shape {
        let kind = match s.kind {
            ParticleShapeKind::Ball => 1,
            ParticleShapeKind::Sphere => 2,
            ParticleShapeKind::Box => 3,
            ParticleShapeKind::Ring => 4,
        };
        flags |= kind << SHAPE_SHIFT;
        if s.wrap && s.kind == ParticleShapeKind::Box {
            flags |= FLAG_WRAP;
        }
        let pos = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        u.shape = [pos(s.size.x), pos(s.size.y), pos(s.size.z), 0.0];
    }
    if let Some(m) = parts.motion {
        u.c[2] = m.drag.max(0.0);
        u.c[3] = m.noise.max(0.0);
        u.shape[3] = m.noise_frequency.max(0.0);
        if m.gravity_along_emitter {
            let up = p.world.transform_vector3(Vec3::Y).normalize_or(Vec3::Y);
            u.up = [up.x, up.y, up.z, 0.0];
        }
    }
    if let Some(r) = parts.size_range {
        u.look[0] = r.min.max(0.0);
        u.look[1] = r.max.max(0.0);
    }
    if let Some(d) = parts.density {
        u.look[2] = d.share.clamp(0.0, 1.0);
    }
    if let Some(t) = parts.trail {
        flags |= FLAG_TRAIL;
        u.d[3] = t.segments.clamp(1, pk::MAX_TRAIL_SEGMENTS);
        u.trail[0] = t.seconds.max(0.0);
        u.trail[1] = t.end_width.max(0.0);
    } else if let Some(s) = parts.stretch {
        flags |= FLAG_STRETCH;
        u.look[3] = s.seconds.max(0.0);
    }
    if let Some(f) = parts.frames {
        u.counts[0] = f.columns.max(1);
        u.counts[1] = f.rows.max(1);
        u.trail[2] = f.fps.max(0.0);
        if f.random_start {
            flags |= FLAG_RANDOM_FRAME;
        }
    }
    if let Some(c) = &parts.curves {
        let n = c.colors.len().min(pk::MAX_CURVE_KEYS);
        for (i, k) in c.colors.iter().take(n).enumerate() {
            u.colors[i] = color(k.color);
            u.color_at[i / 4][i % 4] = k.at;
        }
        let m = c.sizes.len().min(pk::MAX_CURVE_KEYS);
        for (i, k) in c.sizes.iter().take(m).enumerate() {
            u.sizes[i / 4][i % 4] = k.size.max(0.0);
            u.size_at[i / 4][i % 4] = k.at;
        }
        u.counts[2] = n as u32;
        u.counts[3] = m as u32;
    }
    if let Some(l) = parts.lit {
        let lit = light_at(p.world.w_axis.truncate(), frame);
        let k = l.amount.clamp(0.0, 1.0);
        let v = Vec3::ONE.lerp(lit, k);
        u.light = [v.x, v.y, v.z, 0.0];
    }
    if let Some(s) = parts.soft {
        // Checked at load to be above 0; a hook's emitter is not, so it is clamped here.
        u.light[3] = if s.distance.is_finite() {
            s.distance.max(1e-4)
        } else {
            0.0
        };
    }
    u.d[2] = flags;
    u
}

/// Diffuse light reaching a card at `at` that faces the first camera: ambient or sky light,
/// the suns and the point and spot lights, each with a half-wrapped Lambert term so the
/// side away from a light is not black (smoke lets light through).
fn light_at(at: Vec3, frame: &FrameData) -> Vec3 {
    let eye = frame
        .cameras
        .first()
        .map_or(at + Vec3::Z, |c| c.world.w_axis.truncate());
    let n = (eye - at).normalize_or(Vec3::Z);
    let wrap = |l: Vec3| (n.dot(l) * 0.5 + 0.5).max(0.0);
    let mut sum = match frame.sky {
        Some((sky, ground)) => ground.lerp(sky, n.y * 0.5 + 0.5),
        None => frame.ambient,
    };
    for l in &frame.lights {
        sum += l.radiance * wrap(-l.direction);
    }
    for l in &frame.local_lights {
        let to = l.position - at;
        let d2 = to.length_squared().max(1e-4);
        let ratio = d2 / (l.range * l.range);
        let window = (1.0 - ratio * ratio).clamp(0.0, 1.0);
        let mut atten = window * window / d2;
        let dir = to / d2.sqrt();
        if l.cos_outer >= -1.0 {
            let cd = (-dir).dot(l.direction);
            let t = ((cd - l.cos_outer) / (l.cos_inner - l.cos_outer).max(1e-4)).clamp(0.0, 1.0);
            atten *= t * t * (3.0 - 2.0 * t);
        }
        sum += l.radiance * atten * wrap(dir);
    }
    sum
}

/// The particle shader with the soft depth as both eyes' two-layer copy, read at the layer of
/// the eye drawn (`part_eye`, which the stereo form sets with the eye's view).
fn eyes_source(src: &str) -> String {
    src.replacen(
        "var scene_depth: texture_depth_2d;",
        "var scene_depth: texture_depth_2d_array;\nvar<private> part_eye: u32;",
        1,
    )
    .replacen(
        "textureLoad(scene_depth, px, 0)",
        "textureLoad(scene_depth, px, part_eye, 0)",
        1,
    )
}

/// Makes the pipeline of (blend, target, soft).
pub(crate) type Make = std::sync::Arc<dyn Fn(usize, usize, bool) -> wgpu::RenderPipeline + Send + Sync>;

/// GPU side of particles: emitter uniforms and pipelines.
pub struct Particles {
    layout: wgpu::BindGroupLayout,
    /// Group 3 of soft particles: the view's depth copy (REN-13), bound by the scene copies.
    depth_layout: wgpu::BindGroupLayout,
    /// The same in one-pass stereo: both eyes' two-layer copy (decision 0872).
    eyes_depth_layout: wgpu::BindGroupLayout,
    buffer: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    /// Per blend (additive, alpha) and target (final, floating-point, both eyes at once):
    /// built on first use.
    pipelines: [[OnceLock<wgpu::RenderPipeline>; 3]; 2],
    /// The same for soft particles; the stereo ones read both eyes' copy (decision 0872).
    soft_pipelines: [[OnceLock<wgpu::RenderPipeline>; 3]; 2],
    make: Make,
    /// This frame's draws.
    draws: Vec<Draw>,
}

impl Particles {
    pub(crate) fn new(
        pipes: &crate::pipeline_maker::PipelineMaker,
        view_layout: &wgpu::BindGroupLayout,
        texture_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        multisample: wgpu::MultisampleState,
    ) -> Self {
        let device = &pipes.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particle emitter"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(size_of::<EmitterUniform>() as u64),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles"),
            bind_group_layouts: &[Some(view_layout), Some(&layout), Some(texture_layout)],
            immediate_size: 0,
        });
        let depth_of = |label, view_dimension| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension,
                        multisampled: false,
                    },
                    count: None,
                }],
            })
        };
        let depth_layout = depth_of("soft particle depth", wgpu::TextureViewDimension::D2);
        let eyes_depth_layout = depth_of("soft particle eyes' depth", wgpu::TextureViewDimension::D2Array);
        let soft_layout_of = |depth: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("soft particles"),
                bind_group_layouts: &[
                    Some(view_layout),
                    Some(&layout),
                    Some(texture_layout),
                    Some(depth),
                ],
                immediate_size: 0,
            })
        };
        let soft_layout = soft_layout_of(&depth_layout);
        let eyes_soft_layout = soft_layout_of(&eyes_depth_layout);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/particles.wgsl").into()),
        });
        // The lazy builder keeps its own maker handle (a shared counter, not a copy of state).
        let dev = pipes.clone();
        let formats = [color_format, crate::post::HDR_FORMAT, color_format];
        let stereo = crate::renderer::multiview::LazyModule::new(
            include_str!("shaders/particles.wgsl"),
            "particles (stereo)",
        );
        // Soft particles in one pass read their eye's layer of both eyes' copy.
        let eyes_soft = crate::renderer::multiview::LazyModule::from_source(
            crate::renderer::multiview::source(&eyes_source(include_str!("shaders/particles.wgsl"))).replace(
                "view = views[mv_view_index];",
                "view = views[mv_view_index];\n    part_eye = mv_view_index;",
            ),
            "soft particles (stereo)",
        );
        let make: Make = std::sync::Arc::new(move |blend, target, soft| {
            let add = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            };
            let over = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            };
            let keep = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            };
            let state = if blend == 0 {
                wgpu::BlendState {
                    color: add,
                    alpha: keep,
                }
            } else {
                wgpu::BlendState {
                    color: over,
                    alpha: over,
                }
            };
            let stereo_target = target == crate::renderer::variants::STEREO;
            let shader = match (stereo_target, soft) {
                (true, true) => eyes_soft.get(&dev.device),
                (true, false) => stereo.get(&dev.device),
                _ => &shader,
            };
            let hdr = target == crate::renderer::variants::HDR;
            let entry = match (hdr, soft) {
                (false, false) => "fs_main",
                (true, false) => "fs_hdr",
                (false, true) => "fs_main_soft",
                (true, true) => "fs_hdr_soft",
            };
            dev.render(&wgpu::RenderPipelineDescriptor {
                label: Some(if soft { "soft particles" } else { "particles" }),
                layout: Some(match (soft, stereo_target) {
                    (true, true) => &eyes_soft_layout,
                    (true, false) => &soft_layout,
                    _ => &pipeline_layout,
                }),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: formats[target],
                        blend: Some(state),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: crate::renderer::multiview::mask(target),
                cache: None,
            })
        });
        Self {
            layout,
            depth_layout,
            eyes_depth_layout,
            buffer: None,
            pipelines: Default::default(),
            soft_pipelines: Default::default(),
            make,
            draws: Vec::new(),
        }
    }

    /// Writes this frame's emitter uniforms. `exposure` tone maps the final target's output.
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        particles: &[ParticleDraw],
        frame: &FrameData,
        exposure: Option<f32>,
        fog: Option<ParticleFog>,
    ) {
        self.draws.clear();
        let mut bytes: Vec<u8> = Vec::new();
        for p in particles {
            // A paused game's emitter stands still unless it is live (decision 0357).
            let time = p.frozen_at.unwrap_or(frame.time_f64);
            let e = &p.emitter;
            let mut u = uniform(p, frame, exposure);
            if let Some(f) = fog {
                u.fog = f.fog;
                let alpha = if e.blend == ParticleBlend::Alpha { 1.0 } else { 0.0 };
                u.fog_height = [f.base, f.falloff, 1.0, alpha];
                u.fog_sun = [f.sun_tint[0], f.sun_tint[1], f.sun_tint[2], 0.0];
                if let Some([x, y, z]) = f.sun {
                    u.sun = [x, y, z, 1.0];
                }
            }
            let vertices = 6 * p
                .parts
                .trail
                .map_or(1, |t| t.segments.clamp(1, pk::MAX_TRAIL_SEGMENTS));
            let mut push = |u: &EmitterUniform, count: u32| {
                let offset = bytes.len() as u32;
                bytes.extend_from_slice(bytemuck::bytes_of(u));
                bytes.resize(bytes.len().next_multiple_of(STRIDE as usize), 0);
                self.draws.push(Draw {
                    offset,
                    vertices,
                    count,
                    image: e.image.clone(),
                    blend: e.blend,
                    soft: u.light[3] > 0.0,
                });
            };
            if let Some(s) = span(e, time) {
                u.c[0] = s.age_first as f32;
                u.d[1] = s.first as u32;
                push(&u, s.count);
            }
            // Bursts: every particle of one starts at its tick; drawn while any lives.
            if let Some(bursts) = &p.parts.bursts {
                let life = e.lifetime as f64;
                let alive = bursts
                    .bursts
                    .iter()
                    .filter_map(|b| {
                        // A system that runs during tick k reads `SimClock.tick == k`; the
                        // state after that tick is at game time (k + 1) * step.
                        let age = time - (b.tick as f64 + 1.0) * frame.step_seconds;
                        (b.count > 0 && age >= 0.0 && age < life).then_some((b, age))
                    })
                    .collect::<Vec<_>>();
                let skip = alive.len().saturating_sub(pk::MAX_BURSTS);
                for (b, age) in alive.into_iter().skip(skip) {
                    let mut ub = u;
                    ub.c[0] = age as f32;
                    // A burst's own random pattern: the seed mixed with its tick.
                    ub.d[0] = e.seed ^ (b.tick as u32).wrapping_mul(0x9E37_79B9) ^ ((b.tick >> 32) as u32);
                    ub.d[1] = 0;
                    ub.d[2] |= FLAG_BURST;
                    ub.offset = [b.offset.x, b.offset.y, b.offset.z, 0.0];
                    push(&ub, b.count.min(ParticleEmitter::MAX));
                }
            }
        }
        if bytes.is_empty() {
            return;
        }
        let needed = (bytes.len() as u64).next_power_of_two().max(STRIDE * 4);
        if self
            .buffer
            .as_ref()
            .is_none_or(|(b, _)| b.size() < bytes.len() as u64)
        {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("particle emitters"),
                size: needed,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("particle emitters"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &buffer,
                        offset: 0,
                        size: NonZeroU64::new(size_of::<EmitterUniform>() as u64),
                    }),
                }],
            });
            self.buffer = Some((buffer, group));
        }
        if let Some((buffer, _)) = &self.buffer {
            queue.write_buffer(buffer, 0, &bytes);
        }
    }

    /// Images this frame's emitters use.
    pub(crate) fn images(particles: &[ParticleDraw]) -> impl Iterator<Item = &str> {
        particles.iter().map(|p| p.emitter.image.as_str())
    }

    /// The pipeline of blend mode `blend` (0 additive, 1 alpha) into `target`, made now if
    /// it is not yet (decision 0412: warm-up asks for it before any frame draws it).
    pub(crate) fn pipeline(&self, blend: usize, target: usize) -> &wgpu::RenderPipeline {
        let (b, t) = (blend.min(1), target.min(2));
        self.pipelines[b][t].get_or_init(|| (self.make)(b, t, false))
    }

    /// The builder, for a loading worker (decision 0919): `make(blend, target, false)` makes
    /// what [`Particles::pipeline`] would; the result goes in with [`Particles::put`].
    pub(crate) fn maker(&self) -> Make {
        std::sync::Arc::clone(&self.make)
    }

    /// Keeps `pipeline` as `blend` into `target`, unless one was made meanwhile.
    pub(crate) fn put(&self, blend: usize, target: usize, pipeline: wgpu::RenderPipeline) {
        let _ = self.pipelines[blend.min(1)][target.min(2)].set(pipeline);
    }

    /// Whether the pipeline of `blend` into `target` is made.
    pub(crate) fn pipeline_made(&self, blend: usize, target: usize) -> bool {
        self.pipelines[blend.min(1)][target.min(2)].get().is_some()
    }

    /// The soft particle pipeline of `blend` into `target` (REN-13), made on first use: only
    /// frames with a `ParticleSoft` emitter ask for it.
    fn soft_pipeline(&self, blend: usize, target: usize) -> &wgpu::RenderPipeline {
        let (b, t) = (blend.min(1), target.min(2));
        self.soft_pipelines[b][t].get_or_init(|| (self.make)(b, t, true))
    }

    /// Layout of soft particles' group 3 (the view's depth copy), for the scene copies to
    /// make their group with.
    pub(crate) fn depth_layout(&self) -> &wgpu::BindGroupLayout {
        &self.depth_layout
    }

    /// The same for one-pass stereo: both eyes' two-layer copy (decision 0872).
    pub(crate) fn eyes_depth_layout(&self) -> &wgpu::BindGroupLayout {
        &self.eyes_depth_layout
    }

    /// Draws every emitter (after see-through models); returns the draw calls made. Soft
    /// emitters read `soft`, the view's depth copy; without one they draw hard, as before.
    pub(crate) fn draw<'t>(
        &self,
        pass: &mut wgpu::RenderPass,
        (view_group, view_offset): (&wgpu::BindGroup, u32),
        target: usize,
        soft: Option<&wgpu::BindGroup>,
        texture: impl Fn(&str) -> Option<&'t wgpu::BindGroup>,
    ) -> u32 {
        let Some((_, group)) = &self.buffer else {
            return 0;
        };
        let mut calls = 0;
        let mut current: *const wgpu::RenderPipeline = std::ptr::null();
        for d in &self.draws {
            let Some(tex) = texture(&d.image) else {
                continue;
            };
            let blend = usize::from(d.blend == ParticleBlend::Alpha);
            let depth = soft.filter(|_| d.soft);
            let pipeline = match depth {
                Some(_) => self.soft_pipeline(blend, target),
                None => self.pipeline(blend, target),
            };
            if !std::ptr::eq(current, pipeline) {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, view_group, &[view_offset]);
                current = pipeline;
            }
            if let Some(depth) = depth {
                pass.set_bind_group(3, depth, &[]);
            }
            pass.set_bind_group(1, group, &[d.offset]);
            pass.set_bind_group(2, tex, &[]);
            pass.draw(0..d.vertices, 0..d.count);
            calls += 1;
        }
        calls
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::spatial::Color;

    fn emitter(rate: f32, lifetime: f32) -> ParticleEmitter {
        ParticleEmitter {
            rate,
            lifetime,
            speed: 1.0,
            spread_degrees: 20.0,
            radius: 0.0,
            gravity: 0.0,
            start_size: 0.1,
            end_size: 0.1,
            start_color: Color::default(),
            end_color: Color::default(),
            image: "builtin:circle".into(),
            blend: ParticleBlend::Additive,
            seed: 1,
        }
    }

    #[test]
    fn span_covers_exactly_the_living_particles() {
        // 10 per second for 2 s: at t = 5.05 particles 31..=50 live (30 died at 5.0).
        let s = span(&emitter(10.0, 2.0), 5.05).unwrap();
        assert_eq!((s.first, s.count), (31, 20));
        assert!((s.age_first - (5.05 - 3.1)).abs() < 1e-9);
        // Before the first second fills up, only the ones born so far.
        let s = span(&emitter(10.0, 2.0), 0.35).unwrap();
        assert_eq!((s.first, s.count), (0, 4));
        assert!(span(&emitter(0.0, 2.0), 1.0).is_none());
        assert!(span(&emitter(10.0, 0.0), 1.0).is_none());
    }

    #[test]
    fn span_stays_exact_after_hours_and_is_capped() {
        let s = span(&emitter(1000.0, 1.0), 36_000.000_5).unwrap();
        assert_eq!(s.count, 1000);
        assert_eq!(s.first, 35_999_001);
        assert!(s.age_first > 0.999 && s.age_first < 1.0);
        let s = span(&emitter(1.0e6, 1.0), 10.0).unwrap();
        assert_eq!(s.count, ParticleEmitter::MAX);
    }
}

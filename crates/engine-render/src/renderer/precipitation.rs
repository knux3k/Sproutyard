//! Rain and snow (REN-14, decision 0409): drops round each view, drawn after the particles,
//! and the roof map that hides drops under cover.
//!
//! - `prepare` works out the frame's drop count, the fall offsets of the four speed classes
//!   (double precision, kept inside the box, so drops do not jitter however long the game
//!   runs) and the roof map's view, and writes the uniform. It also sets how wet surfaces look
//!   in the lights uniform.
//! - `draw_roof` draws the depth of everything that casts a shadow, seen from straight above
//!   the first view, into a small depth image ([`ROOF_SIZE`] texels over [`ROOF_HALF`] metres
//!   each way), with the shadow pass's depth pipelines.
//! - `draw` draws the drops into a view: one instanced draw of six vertices per drop, no
//!   vertex buffer.
//!
//! Nothing exists until a frame has `Precipitation`: the GPU state is made on first use.
//! Ownership: the `Renderer` owns one [`Precipitation`]; its uniform buffer, roof image and
//! pipelines live in it and `draw` only borrows them. Single-pass stereo steps aside while it
//! falls (`stereo.rs`), so each eye is drawn in its own pass with its own eye in the box.

use super::shared::{ROOF_SLOT, VIEW_STRIDE, mat, uniform_entry};
use super::{At, FramePlan, RenderStats, Renderer, View, variants};
use crate::clouds::PrecipitationData;
use crate::extract::FrameData;
use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Vec3};

const PBR: &str = include_str!("../shaders/pbr.wgsl");
const SOURCE: &str = include_str!("../shaders/precipitation.wgsl");

/// Box round the eye that drops fill, metres (X, height, Z), and how far its bottom is below
/// the eye.
const BOX: Vec3 = Vec3::new(24.0, 16.0, 24.0);
const BELOW: f32 = 6.0;
/// Most drops, at and above the rate that fills the box ([`FULL_RAIN`], [`FULL_SNOW`]).
const MAX_RAIN: f32 = 20_000.0;
const MAX_SNOW: f32 = 30_000.0;
/// Rates, mm/h, at which the box has its most drops; fewer below, as the square root.
const FULL_RAIN: f32 = 25.0;
const FULL_SNOW: f32 = 4.0;
/// Speed factor of each of the four speed classes (drop `i` is in class `i % 4`).
const CLASSES: [f64; 4] = [0.85, 0.95, 1.05, 1.15];
/// Roof map: texels per side, metres from its centre to each side, and how far above the eye
/// it looks down from (it reaches as far below the eye).
pub(super) const ROOF_SIZE: u32 = 256;
const ROOF_HALF: f32 = 16.0;
const ROOF_UP: f32 = 80.0;
const ROOF_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// `PrecipU` in `precipitation.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PrecipUniform {
    size: [f32; 4],
    misc: [f32; 4],
    velocity: [f32; 4],
    offsets: [[f32; 4]; 4],
    roof: [[f32; 4]; 4],
    extra: [f32; 4],
}

/// GPU state, made the first frame that has `Precipitation`.
struct PrecipGpu {
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
    roof: wgpu::TextureView,
    /// Into the final and the HDR target.
    pipelines: [wgpu::RenderPipeline; 2],
}

/// The pass's state (owned by the `Renderer`).
#[derive(Default)]
pub(super) struct Precipitation {
    gpu: Option<PrecipGpu>,
    /// Drops this frame (0: nothing falls, nothing is drawn).
    drops: u32,
}

/// The sphere the roof map covers, so the culling keeps what may stand over the drops.
pub(super) fn roof_sphere(frame: &FrameData, views: &[(View, &super::Target)]) -> Option<(Vec3, f32)> {
    frame.precipitation?;
    let eye = views.first()?.0.eye;
    Some((eye, ROOF_HALF * std::f32::consts::SQRT_2 + ROOF_UP))
}

/// Writes the frame's uniform and roof view, and how wet surfaces look into `lu`.
pub(super) fn prepare(
    r: &mut Renderer,
    frame: &FrameData,
    views: &[(View, &super::Target)],
    capture: bool,
    lu: &mut super::lights::LightsUniform,
) {
    r.precipitation.drops = 0;
    let (Some(p), Some((view, _))) = (frame.precipitation.as_ref(), views.first()) else {
        return;
    };
    lu.weather[0] = p.wetness();
    if capture {
        return;
    }
    if r.precipitation.gpu.is_none() {
        r.precipitation.gpu = Some(new_gpu(r));
    }
    let Some(gpu) = r.precipitation.gpu.as_ref() else {
        return;
    };
    let (max, full) = if p.snow {
        (MAX_SNOW, FULL_SNOW)
    } else {
        (MAX_RAIN, FULL_RAIN)
    };
    let drops = (max * (p.rate / full).clamp(0.0, 1.0).sqrt()).round() as u32;
    let roof = roof_view_proj(view.eye, -p.down);
    r.shared.write_views(ROOF_SLOT, &[roof], frame.time);
    r.shared.queue.write_buffer(
        &gpu.buffer,
        0,
        bytemuck::bytes_of(&uniform(p, drops, roof, frame.time_f64)),
    );
    r.precipitation.drops = drops;
}

/// Fall velocity at speed factor 1, m/s: rain falls fast and leans with the wind; snow drifts.
/// Down is the eye's own (toward a round world's centre, REN-20); the wind's part along it is
/// left out, as its Y part is on flat ground.
fn velocity(p: &PrecipitationData) -> Vec3 {
    let wind = p.wind - p.down * p.wind.dot(p.down);
    if p.snow {
        wind * 0.8 + p.down * 1.1
    } else {
        wind + p.down * 8.5
    }
}

fn uniform(p: &PrecipitationData, drops: u32, roof: Mat4, time: f64) -> PrecipUniform {
    let v = velocity(p);
    let size = BOX.as_dvec3();
    let mut offsets = [[0.0f32; 4]; 4];
    for (o, k) in offsets.iter_mut().zip(CLASSES) {
        let at = (v.as_dvec3() * k * time).rem_euclid(size);
        *o = [at.x as f32, at.y as f32, at.z as f32, k as f32];
    }
    let (width, streak, least, opacity) = if p.snow {
        (0.025, 0.02, 1.5, 0.9)
    } else {
        (0.004, 0.05, 1.0, 0.35)
    };
    PrecipUniform {
        size: BOX.extend(drops as f32).to_array(),
        misc: [
            BELOW,
            if p.snow { 1.0 } else { 0.0 },
            streak,
            time.rem_euclid(600.0) as f32,
        ],
        velocity: v.extend(width).to_array(),
        offsets,
        roof: mat(roof),
        // 5 cm of slack under a roof, in the roof map's depth units.
        extra: [0.05 / (2.0 * ROOF_UP), ROOF_SIZE as f32, least, opacity],
    }
}

/// Orthographic view straight down (against `up`) onto a square round `eye`, snapped to whole
/// texels so roof edges do not crawl as the camera moves.
fn roof_view_proj(eye: Vec3, up: Vec3) -> Mat4 {
    let texel = f64::from(2.0 * ROOF_HALF / ROOF_SIZE as f32);
    let e = eye.as_dvec3();
    let (rot, c) = if up == Vec3::Y {
        let snap = DVec3::new((e.x / texel).floor() * texel, e.y, (e.z / texel).floor() * texel).as_vec3();
        let rot = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, Vec3::NEG_Y, Vec3::NEG_Z);
        (rot, rot.transform_point3(snap))
    } else {
        // Over a round world: the map's own axes, snapped in them.
        let side = if up.z.abs() < 0.9 { Vec3::NEG_Z } else { Vec3::X };
        let rot = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, -up, side);
        let c = rot.transform_point3(eye).as_dvec3();
        let snapped = DVec3::new((c.x / texel).floor() * texel, (c.y / texel).floor() * texel, c.z);
        (rot, snapped.as_vec3())
    };
    let view = Mat4::from_translation(-Vec3::new(c.x, c.y, c.z + ROOF_UP)) * rot;
    let proj = glam::camera::rh::proj::directx::orthographic(
        -ROOF_HALF,
        ROOF_HALF,
        -ROOF_HALF,
        ROOF_HALF,
        0.0,
        2.0 * ROOF_UP,
    );
    proj * view
}

fn new_gpu(r: &Renderer) -> PrecipGpu {
    let device = &r.shared.device;
    let size = size_of::<PrecipUniform>() as u64;
    let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("precipitation"),
        entries: &[
            uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, false, size),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("precipitation"),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let roof = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("roof map"),
            size: wgpu::Extent3d {
                width: ROOF_SIZE,
                height: ROOF_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: ROOF_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("precipitation"),
        layout: &group_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&roof),
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("precipitation"),
        bind_group_layouts: &[
            Some(&r.shared.view_layout),
            Some(&r.shared.lights_layout),
            Some(&group_layout),
        ],
        immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("precipitation"),
        source: wgpu::ShaderSource::Wgsl(format!("{PBR}\n{SOURCE}").into()),
    });
    let pipelines =
        [r.color_format, crate::post::HDR_FORMAT].map(|format| pipeline(r, &layout, &module, format));
    PrecipGpu {
        buffer,
        group,
        roof,
        pipelines,
    }
}

fn pipeline(
    r: &Renderer,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    r.shared.pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("precipitation"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_precip"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        // Behind what is drawn, hidden; nothing behind them is hidden by the drops.
        depth_stencil: Some(super::depth_stencil(false)),
        multisample: wgpu::MultisampleState {
            count: r.sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_precip"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Draws the roof map: depth of every caster from straight above, before any view.
pub(super) fn draw_roof(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    stats: &mut RenderStats,
) {
    let Some(gpu) = r.precipitation.gpu.as_ref().filter(|_| r.precipitation.drops > 0) else {
        return;
    };
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("roof map"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &gpu.roof,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: r.pass_timer.as_ref().and_then(|t| t.writes("roof map")),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let offset = (ROOF_SLOT * VIEW_STRIDE) as u32;
    plan.meshes.draw_depth(
        &mut pass,
        r.shadows.depth_pipelines(&r.skinning.shadow_pipeline),
        &r.shared.view_group,
        offset,
        None,
        None,
        stats,
    );
    super::crowd::draw_shadow(r, &mut pass, &r.shared.view_group, offset, stats);
}

/// The drops into a view; not into probe captures or the one-pass stereo target.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    let drops = r.precipitation.drops;
    let Some(gpu) = r.precipitation.gpu.as_ref() else {
        return;
    };
    if drops == 0 || plan.post.capture || at.target == variants::STEREO {
        return;
    }
    pass.set_pipeline(&gpu.pipelines[at.target]);
    pass.set_bind_group(0, at.group, &[at.offset]);
    pass.set_bind_group(1, &r.lighting.group, &[]);
    pass.set_bind_group(2, &gpu.group, &[]);
    pass.draw(0..6, 0..drops);
    stats.draw_calls += 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fall_offsets_stay_inside_the_box_and_follow_time() {
        let p = PrecipitationData {
            snow: false,
            rate: 4.0,
            wind: Vec3::new(3.0, 0.0, 0.0),
            down: Vec3::NEG_Y,
        };
        let u0 = uniform(&p, 100, Mat4::IDENTITY, 1.0e6);
        for o in u0.offsets {
            for (c, s) in o[..3].iter().zip(BOX.to_array()) {
                assert!((0.0..=s).contains(c), "{c} outside 0..{s}");
            }
        }
        // A sixtieth of a second later the slowest class has fallen 8.5 * 0.85 / 60 m.
        let u1 = uniform(&p, 100, Mat4::IDENTITY, 1.0e6 + 1.0 / 60.0);
        let fell = (u0.offsets[0][1] - u1.offsets[0][1]).rem_euclid(BOX.y);
        assert!((fell - 8.5 * 0.85 / 60.0).abs() < 1e-3, "fell {fell}");
    }

    #[test]
    fn the_roof_map_looks_down_on_the_eye() {
        let eye = Vec3::new(5.0, 2.0, -3.0);
        let m = roof_view_proj(eye, Vec3::Y);
        let below = m.project_point3(eye - Vec3::Y);
        let above = m.project_point3(eye + Vec3::Y * 3.0);
        assert!(below.x.abs() < 0.01 && below.y.abs() < 0.01, "{below}");
        // Depth grows downward: a roof above the eye is nearer the map than the eye.
        assert!(above.z < below.z && (0.0..1.0).contains(&above.z) && (0.0..1.0).contains(&below.z));
    }

    /// Over a round world the map looks down along the eye's own up, and rain falls along it.
    #[test]
    fn on_a_round_world_down_is_the_local_down() {
        let up = Vec3::new(1.0, 1.0, 0.0).normalize();
        let eye = up * 1000.0;
        let m = roof_view_proj(eye, up);
        let below = m.project_point3(eye - up);
        let above = m.project_point3(eye + up * 3.0);
        assert!(below.x.abs() < 0.01 && below.y.abs() < 0.01, "{below}");
        assert!(above.z < below.z);
        let p = PrecipitationData {
            snow: false,
            rate: 4.0,
            wind: up * 5.0,
            down: -up,
        };
        // The wind along up is left out: rain falls straight down the local up.
        assert!((velocity(&p) - (-up * 8.5)).length() < 1e-4);
    }
}

//! The `Sky` background (REN-8, decisions 0393 and 0394): a full-screen triangle at the far
//! plane, drawn where the sky pass of decision 0066 would be (after opaque models, so only
//! uncovered pixels run it).
//!
//! The shader is `pbr.wgsl` with `sky.wgsl` and one `sky_scene` function appended: the
//! engine's gradient and atmosphere, or a game's `sky` function from its source. Nothing here
//! exists until a scene has a `Sky`: the GPU state is made on first use. With `Clouds`
//! (REN-14, decision 0408) the same shader module draws through its other entry point,
//! `fs_sky_clouds`, whose pipelines are made the first frame that asks; without them the
//! pipelines and pixels are those of REN-8. Ownership: the
//! `Renderer` owns one [`SkyDome`]; the pipelines and the 112-byte uniform buffer live in it,
//! and `draw` only borrows them.

use super::shared::uniform_entry;
use super::{At, FramePlan, RenderStats, Renderer, multiview, variants};
use crate::extract::{FrameData, SkyDomeData};
use crate::shader_lib::{self, Stamp};
use bytemuck::{Pod, Zeroable};
use engine_core::sky::SkyKind;
use std::sync::{Arc, OnceLock};

/// A game sky: name, source, what was built and the `game:` snippets it included.
type GameSky = (String, Arc<str>, Result<DomePipelines, String>, Stamp);

pub(super) const PBR: &str = include_str!("../shaders/pbr.wgsl");
pub(super) const SKY: &str = include_str!("../shaders/sky.wgsl");
pub(super) const BUILTIN_SCENE: &str = "
fn sky_scene(d: vec3<f32>) -> vec3<f32> {
    return sky_builtin(d);
}
";
const GAME_SCENE: &str = "
fn sky_scene(d: vec3<f32>) -> vec3<f32> {
    return sky(sky_input(d));
}
// ---- game source ----
";

/// `SkyU` in `sky.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SkyUniform {
    zenith: [f32; 4],
    horizon: [f32; 4],
    ground: [f32; 4],
    sun: [f32; 4],
    sun_color: [f32; 4],
    stars: [f32; 4],
    clock: [f32; 4],
}

/// The sky's pipelines into the final and HDR targets, and the one-pass stereo pipeline made
/// the first time a stereo frame asks; the same with the cloud layer, each made on first use.
struct DomePipelines {
    module: wgpu::ShaderModule,
    targets: [wgpu::RenderPipeline; 2],
    stereo_module: multiview::LazyModule,
    stereo: OnceLock<wgpu::RenderPipeline>,
    clouds: [OnceLock<wgpu::RenderPipeline>; 2],
    stereo_clouds: OnceLock<wgpu::RenderPipeline>,
}

/// Fragment entry points: the plain sky, and the sky with the cloud layer over it.
const PLAIN: &str = "fs_sky_dome";
const CLOUDS: &str = "fs_sky_clouds";

/// GPU state of the sky, made when a scene first has a `Sky`.
struct DomeGpu {
    layout: wgpu::PipelineLayout,
    /// Group 2's layout, which the cloud shell's half-resolution layout repeats (REN-16).
    group_layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
    builtin: Option<DomePipelines>,
    /// The game sky shader: its name, source and pipelines (or why it failed).
    /// The game sky: name, source, what was built and the `game:` snippets it included
    /// (decision 0751).
    game: Option<GameSky>,
}

/// The sky pass's state (owned by the `Renderer`).
#[derive(Default)]
pub(super) struct SkyDome {
    gpu: Option<DomeGpu>,
}

impl SkyDome {
    /// The pipeline layout, group 2's layout and group 2 (the sky uniform), once a scene has
    /// a `Sky`: the cloud shell (REN-16) draws with them.
    pub fn shell_parts(&self) -> Option<(&wgpu::PipelineLayout, &wgpu::BindGroupLayout, &wgpu::BindGroup)> {
        self.gpu.as_ref().map(|g| (&g.layout, &g.group_layout, &g.group))
    }

    /// Forgets a game sky whose file is among `changes`, so the next frame reads it again
    /// (decision 0540). Returns whether it did.
    pub fn forget_file(&mut self, changes: &engine_core::reload::AssetChanges) -> bool {
        let Some(gpu) = self.gpu.as_mut() else {
            return false;
        };
        // A `.wgsl` snippet file it includes counts as part of it (decision 0751).
        if gpu.game.as_ref().is_some_and(|(name, src, ..)| {
            changes.touches(name) || shader_lib::files(src).any(|f| changes.touches(f))
        }) {
            gpu.game = None;
            return true;
        }
        false
    }
}

/// Makes what this frame's sky needs and writes its uniform. Returns a game shader's error.
pub(super) fn prepare(r: &mut Renderer, frame: &FrameData) -> Option<String> {
    let sky = frame.sky_dome.as_ref()?;
    if r.sky_dome.gpu.is_none() {
        r.sky_dome.gpu = Some(new_gpu(r));
    }
    let error = if sky.kind == SkyKind::Shader {
        ensure_game(r, sky, frame)
    } else {
        ensure_builtin(r);
        None
    };
    if let Some(gpu) = r.sky_dome.gpu.as_ref() {
        r.shared
            .queue
            .write_buffer(&gpu.buffer, 0, bytemuck::bytes_of(&uniform(sky, frame.time)));
    }
    error
}

/// Draws the sky into a view, when the scene has one whose shader compiled.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    let (Some(sky), Some(gpu)) = (plan.frame.sky_dome.as_ref(), r.sky_dome.gpu.as_ref()) else {
        return;
    };
    let pipelines = if sky.kind == SkyKind::Shader {
        match &gpu.game {
            Some((_, _, Ok(p), _)) => p,
            _ => return,
        }
    } else {
        match &gpu.builtin {
            Some(p) => p,
            None => return,
        }
    };
    // Round a world the cloud shell draws the whole layer (REN-16).
    let clouds = plan
        .frame
        .clouds
        .as_ref()
        .is_some_and(|c| c.any() && c.planet().is_none());
    let pipeline = match (at.target == variants::STEREO, clouds) {
        (true, false) => pipelines.stereo.get_or_init(|| {
            let module = pipelines.stereo_module.get(&r.shared.device);
            pipeline(r, &gpu.layout, module, r.color_format, multiview::MASK, PLAIN)
        }),
        (true, true) => pipelines.stereo_clouds.get_or_init(|| {
            let module = pipelines.stereo_module.get(&r.shared.device);
            pipeline(r, &gpu.layout, module, r.color_format, multiview::MASK, CLOUDS)
        }),
        (false, false) => &pipelines.targets[at.target],
        (false, true) => pipelines.clouds[at.target].get_or_init(|| {
            let format = [r.color_format, crate::post::HDR_FORMAT][at.target];
            pipeline(r, &gpu.layout, &pipelines.module, format, None, CLOUDS)
        }),
    };
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, at.group, &[at.offset]);
    // The standard lights group: the sky reads only fog and tone mapping from it, which the
    // ray tracing variant's group shares.
    pass.set_bind_group(1, &r.lighting.group, &[]);
    pass.set_bind_group(2, &gpu.group, &[]);
    pass.draw(0..3, 0..1);
    stats.draw_calls += 1;
}

fn uniform(sky: &SkyDomeData, time: f32) -> SkyUniform {
    let kind = match sky.kind {
        SkyKind::Gradient => 0.0,
        SkyKind::Atmosphere => 1.0,
        SkyKind::Shader => 2.0,
    };
    let cos_r = if sky.sun_size_degrees > 0.0 {
        (sky.sun_size_degrees * 0.5).to_radians().cos()
    } else {
        2.0
    };
    // The stars turn once a day around the celestial pole: north is -z.
    let (hours, latitude) = sky.clock.unwrap_or((-1.0, 45.0));
    let lat = latitude.to_radians();
    let turn = if hours < 0.0 {
        0.0
    } else {
        hours / 24.0 * std::f32::consts::TAU
    };
    SkyUniform {
        zenith: sky.zenith.extend(kind).to_array(),
        horizon: sky.horizon.extend(sky.haze).to_array(),
        ground: sky.ground.extend(sky.intensity).to_array(),
        sun: sky.sun.extend(cos_r).to_array(),
        sun_color: sky.sun_color.extend(sky.stars).to_array(),
        stars: [0.0, lat.sin(), -lat.cos(), turn],
        clock: [hours, time, 0.0, 0.0],
    }
}

fn new_gpu(r: &Renderer) -> DomeGpu {
    let device = &r.shared.device;
    let size = size_of::<SkyUniform>() as u64;
    let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sky"),
        entries: &[uniform_entry(0, wgpu::ShaderStages::FRAGMENT, false, size)],
    });
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sky"),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sky"),
        layout: &group_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sky dome"),
        bind_group_layouts: &[
            Some(&r.shared.view_layout),
            Some(&r.shared.lights_layout),
            Some(&group_layout),
        ],
        immediate_size: 0,
    });
    DomeGpu {
        layout,
        group_layout,
        buffer,
        group,
        builtin: None,
        game: None,
    }
}

fn ensure_builtin(r: &mut Renderer) {
    let Some(gpu) = r.sky_dome.gpu.as_ref() else {
        return;
    };
    if gpu.builtin.is_some() {
        return;
    }
    let source = format!("{PBR}\n{SKY}\n{BUILTIN_SCENE}");
    // The engine's own source: an error here is a bug, shown by wgpu like any other.
    let built = build(r, &gpu.layout, &source).ok();
    if let Some(gpu) = r.sky_dome.gpu.as_mut() {
        gpu.builtin = built;
    }
}

/// Builds the game sky when its name or stored source changed; returns its error, if any.
fn ensure_game(r: &mut Renderer, sky: &SkyDomeData, frame: &FrameData) -> Option<String> {
    let gpu = r.sky_dome.gpu.as_ref()?;
    let stored = frame.game_shaders.get(&sky.shader);
    let current = match (&gpu.game, stored) {
        // A stored source is compared each frame; a file is read once (and again on reload).
        (Some((name, old, _, stamp)), Some(src))
            if *name == sky.shader
                && (Arc::ptr_eq(old, src) || **old == **src)
                && shader_lib::stamp_is_current(stamp, &frame.game_shaders) =>
        {
            true
        }
        (Some((name, _, _, stamp)), None) => {
            *name == sky.shader && shader_lib::stamp_is_current(stamp, &frame.game_shaders)
        }
        _ => false,
    };
    if !current {
        let source = match stored {
            Some(src) => Ok(Arc::clone(src)),
            None => read_file(r, &sky.shader).map(Arc::from),
        };
        let built = match &source {
            Ok(src) => shader_lib::resolve(src, &frame.game_shaders, &r.base_dir).and_then(|inc| {
                let head = format!("{PBR}\n{SKY}\n{GAME_SCENE}");
                let block_line = head.lines().count() + 1;
                let line = block_line + inc.block.lines().count();
                let wgsl = format!("{head}{}{src}\n", inc.block);
                build(r, &gpu.layout, &wgsl).map_err(|e| {
                    inc.explain(
                        &format!("{e} (the game source starts at line {line} of the composed shader)"),
                        block_line,
                    )
                })
            }),
            Err(e) => Err(e.clone()),
        };
        let text = source.unwrap_or_else(|_| Arc::from(""));
        let stamp = shader_lib::stamp(&text, &frame.game_shaders);
        if let Some(gpu) = r.sky_dome.gpu.as_mut() {
            // The name is the cache key the next frames compare with: an owned copy.
            gpu.game = Some((sky.shader.clone(), text, built, stamp));
        }
    }
    match r.sky_dome.gpu.as_ref().and_then(|g| g.game.as_ref()) {
        Some((_, _, Err(e), _)) => Some(e.clone()),
        _ => None,
    }
}

fn read_file(r: &Renderer, name: &str) -> Result<String, String> {
    if !name.ends_with(".wgsl") {
        return Err(format!(
            "no game shader named `{name}` (store one with GameShaders::set, or give a .wgsl file relative to the scene)"
        ));
    }
    let path = r.base_dir.join(name);
    engine_host::files::read_to_string(&path)
        .map_err(|e| format!("cannot read sky shader {}: {e}", path.display()))
}

/// Compiles `source` and makes the final and HDR pipelines; a validation error is returned.
fn build(r: &Renderer, layout: &wgpu::PipelineLayout, source: &str) -> Result<DomePipelines, String> {
    let device = &r.shared.device;
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sky dome"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let targets = [
        pipeline(r, layout, &module, r.color_format, None, PLAIN),
        pipeline(r, layout, &module, crate::post::HDR_FORMAT, None, PLAIN),
    ];
    if let Some(err) = crate::gpu::scope_error(scope) {
        return Err(err.to_string());
    }
    Ok(DomePipelines {
        module,
        targets,
        stereo_module: multiview::LazyModule::new(source, "sky dome (stereo)"),
        stereo: OnceLock::new(),
        clouds: [OnceLock::new(), OnceLock::new()],
        stereo_clouds: OnceLock::new(),
    })
}

pub(super) fn pipeline(
    r: &Renderer,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    multiview_mask: Option<std::num::NonZeroU32>,
    fragment: &str,
) -> wgpu::RenderPipeline {
    r.shared.pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("sky dome"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_sky"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        // Depth-tested at the far plane, not written: only uncovered pixels run it.
        depth_stencil: Some(super::depth_stencil(false)),
        multisample: wgpu::MultisampleState {
            count: r.sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask,
        cache: None,
    })
}

//! Game shaders (decision 0181): WGSL a game writes, spliced into the PBR shader so it still
//! gets the engine's lights, shadows, environment, fog, tone mapping and bloom.
//!
//! Composition: `pbr.wgsl` with its `// @hooks-begin` .. `// @hooks-end` block replaced by
//! hooks that call the game's `surface` / `vertex` functions, then the game bindings
//! (group 3: `game.params`, `tex0`..`tex3`, `game_samp`, and `game_frame`, one buffer shared
//! by every material and written once per frame, decision 0706), then the game's source. Each shader
//! gets pipelines for the final and HDR targets, and a depth pipeline when its `vertex`
//! function moves vertices (so shadows follow). Built on first use, rebuilt when the source
//! changes. Compile errors are diagnostics; the affected models draw with the standard
//! shader meanwhile. Every stored shader is built when the store changes, not when it is
//! first drawn (decision 0722, `warm.rs`).

use super::{DEPTH_FORMAT, INSTANCE_ATTRS, InstanceData, MESH_ATTRS, MeshVertex, Renderer};
use crate::extract::FrameData;
use engine_core::shader::{
    MAX_SHADER_PARAMS, MAX_SHADER_TEXTURES, ShaderBlend, ShaderMaterial, ShaderOptions,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use wgpu::util::DeviceExt;

const PBR: &str = include_str!("../shaders/pbr.wgsl");
/// Binding of `game_frame` in group 3 (6 to 8 are the skin buffers of skinned variants).
const FRAME_BINDING: u32 = 9;
const HOOKS_BEGIN: &str = "// @hooks-begin";
const HOOKS_END: &str = "// @hooks-end";

/// Bindings every game shader can use (group 3).
const PRELUDE: &str = "
// ---- game shader bindings (decision 0181) ----
struct GameU {
    params: array<vec4<f32>, 4>,
};
@group(3) @binding(0) var<uniform> game: GameU;
@group(3) @binding(1) var tex0: texture_2d<f32>;
@group(3) @binding(2) var tex1: texture_2d<f32>;
@group(3) @binding(3) var tex2: texture_2d<f32>;
@group(3) @binding(4) var tex3: texture_2d<f32>;
@group(3) @binding(5) var game_samp: sampler;
// Values the game sets once per frame (`GameShaderFrame`, decision 0706).
struct GameFrameU {
    values: array<vec4<f32>, 64>,
};
@group(3) @binding(9) var<uniform> game_frame: GameFrameU;
// ---- game source ----
";

/// One compiled game shader.
pub(crate) struct GameShaderGpu {
    pub options: ShaderOptions,
    /// Lit pipelines: [final target format, HDR target].
    pub lit: [wgpu::RenderPipeline; 2],
    /// Depth pipeline that runs the shader's `vertex` function; `None` uses the standard
    /// depth pipeline (no `vertex` function, or the shader casts no shadows).
    pub shadow: Option<wgpu::RenderPipeline>,
    /// Lit pipelines for skinned meshes (decision 0185): [final target format, HDR target].
    /// `None` when the skinned variant does not compile (skinned draws then use the standard
    /// skinned shader).
    pub skinned: Option<[wgpu::RenderPipeline; 2]>,
    /// What the one-pass stereo pipelines are made from (decision 0710); `None` on a device
    /// without multiview.
    stereo: Option<StereoRecipe>,
    /// What the alpha-to-coverage pipelines for cut-out parts are made from (REN-2, decision
    /// 0384); `None` for blended shaders and a renderer that does not multisample.
    coverage: Option<CoverageRecipe>,
}

impl GameShaderGpu {
    /// The lit pipeline that draws both eyes in one pass (decision 0710), made on first use;
    /// `None` when the device cannot or the stereo form does not compile (the frame then
    /// draws each eye in its own pass).
    pub fn stereo(&self) -> Option<&wgpu::RenderPipeline> {
        let r = self.stereo.as_ref()?;
        r.made[0].get_or_init(|| r.build(&self.options, false)).as_ref()
    }

    /// The same for skinned meshes; `None` also when the skinned variant does not compile.
    pub fn skinned_stereo(&self) -> Option<&wgpu::RenderPipeline> {
        let r = self.stereo.as_ref()?;
        r.made[1].get_or_init(|| r.build(&self.options, true)).as_ref()
    }

    /// The lit pipeline for cut-out parts with `AntiAliasing.cutouts` (REN-2): [final, HDR]
    /// by `hdr`, made on first use. `None` when the shader blends or nothing multisamples
    /// (the part then draws with `lit` and its hard cut).
    pub fn coverage(&self, hdr: bool) -> Option<&wgpu::RenderPipeline> {
        let r = self.coverage.as_ref()?;
        let i = usize::from(hdr);
        Some(r.made[i].get_or_init(|| r.build(&self.options, hdr)))
    }
}

/// Everything a game shader's coverage pipelines are made from: handles to the compiled
/// module and layout (wgpu reference counts them; these clones copy pointers).
struct CoverageRecipe {
    pipes: crate::pipeline_maker::PipelineMaker,
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    samples: u32,
    format: wgpu::TextureFormat,
    /// [final, HDR], each made once.
    made: [std::sync::OnceLock<wgpu::RenderPipeline>; 2],
}

impl CoverageRecipe {
    fn build(&self, options: &ShaderOptions, hdr: bool) -> wgpu::RenderPipeline {
        let spec = LitSpec {
            layout: &self.layout,
            options,
            blend: None,
            samples: self.samples,
            coverage: true,
        };
        let format = if hdr { crate::post::HDR_FORMAT } else { self.format };
        spec.pipeline(
            &self.pipes,
            &self.module,
            "vs_hooked",
            &rigid_buffers(),
            format,
            None,
        )
    }
}

/// Everything a game shader's stereo pipelines are made from. The device, layouts and
/// pipeline maker are reference-counted handles in wgpu, so these clones copy pointers, not
/// GPU objects; the sources are the multiview forms of the composed shader.
struct StereoRecipe {
    device: wgpu::Device,
    pipes: crate::pipeline_maker::PipelineMaker,
    rigid: (wgpu::PipelineLayout, String),
    skinned: Option<(wgpu::PipelineLayout, String)>,
    blend: Option<wgpu::BlendState>,
    samples: u32,
    format: wgpu::TextureFormat,
    /// [rigid, skinned], each made once (`None` inside: it did not compile).
    made: [std::sync::OnceLock<Option<wgpu::RenderPipeline>>; 2],
}

impl StereoRecipe {
    fn build(&self, options: &ShaderOptions, skinned: bool) -> Option<wgpu::RenderPipeline> {
        let (layout, source) = if skinned {
            self.skinned.as_ref()?
        } else {
            &self.rigid
        };
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("game shader (stereo)"),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        let spec = LitSpec {
            layout,
            options,
            blend: self.blend,
            samples: self.samples,
            coverage: false,
        };
        let mask = super::multiview::MASK;
        let pipeline = if skinned {
            spec.pipeline(
                &self.pipes,
                &module,
                "vs_skinned_hooked",
                &skinned_buffers(),
                self.format,
                mask,
            )
        } else {
            spec.pipeline(
                &self.pipes,
                &module,
                "vs_hooked",
                &rigid_buffers(),
                self.format,
                mask,
            )
        };
        match pollster::block_on(scope.pop()) {
            Some(_) => None,
            None => Some(pipeline),
        }
    }
}

/// Vertex buffers of a rigid game-shader draw: mesh vertices, then instances.
fn rigid_buffers() -> [Option<wgpu::VertexBufferLayout<'static>>; 2] {
    [
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<MeshVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &MESH_ATTRS,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<InstanceData>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &INSTANCE_ATTRS,
        }),
    ]
}

/// Vertex buffers of a skinned game-shader draw: mesh vertices, instances, skin weights.
fn skinned_buffers() -> [Option<wgpu::VertexBufferLayout<'static>>; 3] {
    [
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<MeshVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &MESH_ATTRS,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<crate::skinning::SkinnedInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &crate::skinning::INSTANCE_ATTRS,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<crate::skinning::SkinVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &crate::skinning::SKIN_ATTRS,
        }),
    ]
}

fn blend_state(blend: ShaderBlend) -> Option<wgpu::BlendState> {
    match blend {
        ShaderBlend::Opaque => None,
        ShaderBlend::Alpha => Some(wgpu::BlendState::ALPHA_BLENDING),
        ShaderBlend::Additive => Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        }),
    }
}

/// What every lit game-shader pipeline shares; one per shader and mesh kind.
struct LitSpec<'a> {
    layout: &'a wgpu::PipelineLayout,
    options: &'a ShaderOptions,
    blend: Option<wgpu::BlendState>,
    samples: u32,
    /// Alpha to coverage through `fs_coverage` (REN-2); needs `samples` above 1.
    coverage: bool,
}

impl LitSpec<'_> {
    fn pipeline(
        &self,
        pipes: &crate::pipeline_maker::PipelineMaker,
        module: &wgpu::ShaderModule,
        entry: &str,
        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
        format: wgpu::TextureFormat,
        multiview_mask: Option<std::num::NonZeroU32>,
    ) -> wgpu::RenderPipeline {
        pipes.render(&wgpu::RenderPipelineDescriptor {
            label: Some("game shader"),
            layout: Some(self.layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                buffers,
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: cull_mode(self.options),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(self.options.blend == ShaderBlend::Opaque),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: self.samples,
                mask: !0,
                alpha_to_coverage_enabled: self.coverage,
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(if self.coverage { "fs_coverage" } else { "fs_main" }),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: self.blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask,
            cache: None,
        })
    }
}

/// What a draw with a game shader needs: the shader and its material's group 3.
pub(crate) type GameDraw<'a> = (&'a GameShaderGpu, &'a wgpu::BindGroup);

pub(crate) struct GameShading {
    game_layout: wgpu::BindGroupLayout,
    lit_layout: wgpu::PipelineLayout,
    /// Group 3 of skinned game shaders: the game bindings plus the skin buffers (decision 0185).
    skinned_layout: wgpu::BindGroupLayout,
    skinned_lit_layout: wgpu::PipelineLayout,
    /// The uniform buffer and images of each material group (key as in `groups`), to make the
    /// skinned groups of a frame.
    pub(super) materials: BTreeMap<String, (wgpu::Buffer, Vec<wgpu::TextureView>)>,
    shadow_layout: wgpu::PipelineLayout,
    /// Bound at groups 1 and 2 in depth passes of shaders with a `vertex` function.
    pub empty_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    white: wgpu::TextureView,
    /// `game_frame` (decision 0706): one buffer in every material group, written per frame.
    frame_values: wgpu::Buffer,
    /// The values last written to `frame_values`, so an unchanged frame writes nothing.
    frame_written: Option<[[f32; 4]; engine_core::shader::MAX_FRAME_VALUES]>,
    /// Per shader name: the source it was built from and the result.
    pub(super) shaders: BTreeMap<String, (Arc<str>, Result<GameShaderGpu, String>)>,
    /// Group 3 per distinct material (key: shader, params bits, textures).
    pub(super) groups: BTreeMap<String, wgpu::BindGroup>,
    pub(super) textures: BTreeMap<String, Result<wgpu::TextureView, String>>,
    /// Per material of the current frame (`FrameData::shader_materials`, then one per bulk
    /// draw): (shader name, group key), or `None` when it cannot draw yet.
    frame: Vec<Option<(String, String)>>,
}

/// Index of a bulk draw's material in `GameShading::frame`.
pub(crate) fn bulk_slot(frame: &FrameData, bulk: usize) -> u32 {
    (frame.shader_materials.len() + bulk) as u32
}

impl GameShading {
    fn new(r: &Renderer) -> Self {
        let device = &r.shared.device;
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let game_entries = [
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            tex(1),
            tex(2),
            tex(3),
            tex(4),
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: FRAME_BINDING,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ];
        let game_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("game shader"),
            entries: &game_entries,
        });
        let skin = |binding, min| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(min),
            },
            count: None,
        };
        let mut skinned_entries = game_entries.to_vec();
        skinned_entries.extend([skin(6, 64), skin(7, 4), skin(8, 16)]);
        let skinned_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skinned game shader"),
            entries: &skinned_entries,
        });
        let empty_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("empty"),
            entries: &[],
        });
        let empty_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("empty"),
            layout: &empty_layout,
            entries: &[],
        });
        let lit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("game shader"),
            bind_group_layouts: &[
                Some(&r.shared.view_layout),
                Some(&r.shared.lights_layout),
                Some(&r.shared.material_layout),
                Some(&game_layout),
            ],
            immediate_size: 0,
        });
        let skinned_lit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("skinned game shader"),
            bind_group_layouts: &[
                Some(&r.shared.view_layout),
                Some(&r.shared.lights_layout),
                Some(&r.shared.material_layout),
                Some(&skinned_layout),
            ],
            immediate_size: 0,
        });
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("game shader depth"),
            bind_group_layouts: &[
                Some(&r.shared.view_layout),
                Some(&empty_layout),
                Some(&empty_layout),
                Some(&game_layout),
            ],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("game shader"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let white = super::create_texture_view(
            device,
            &r.shared.queue,
            &crate::assets::Image::solid([255; 4], true),
        );
        let frame_values = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("game shader frame values"),
            size: size_of::<[[f32; 4]; engine_core::shader::MAX_FRAME_VALUES]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            frame_values,
            frame_written: None,
            game_layout,
            lit_layout,
            skinned_layout,
            skinned_lit_layout,
            materials: BTreeMap::new(),
            shadow_layout,
            empty_group,
            sampler,
            white,
            shaders: BTreeMap::new(),
            groups: BTreeMap::new(),
            textures: BTreeMap::new(),
            frame: Vec::new(),
        }
    }

    /// The skinned pipelines of material slot `slot` and its group 3 over this frame's skin
    /// buffers (palettes, morph weights, morph deltas), if it can draw skinned (decision 0185).
    pub fn skinned_draw(
        &self,
        device: &wgpu::Device,
        slot: u32,
        [palettes, weights, deltas]: [&wgpu::Buffer; 3],
    ) -> Option<(&GameShaderGpu, wgpu::BindGroup)> {
        let (shader, key) = self.frame.get(slot as usize)?.as_ref()?;
        let gpu = self.shaders.get(shader)?.1.as_ref().ok()?;
        gpu.skinned.as_ref()?;
        let (uniform, views) = self.materials.get(key)?;
        fn buffer(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: b.as_entire_binding(),
            }
        }
        let mut entries = vec![buffer(0, uniform)];
        for (i, v) in views.iter().enumerate() {
            entries.push(tex(1 + i as u32, v));
        }
        entries.push(wgpu::BindGroupEntry {
            binding: 5,
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        });
        entries.push(buffer(FRAME_BINDING, &self.frame_values));
        entries.extend([buffer(6, palettes), buffer(7, weights), buffer(8, deltas)]);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skinned game shader material"),
            layout: &self.skinned_layout,
            entries: &entries,
        });
        Some((gpu, group))
    }

    /// The shader and group of material slot `slot` this frame, if it can draw.
    pub fn draw(&self, slot: u32) -> Option<GameDraw<'_>> {
        let (shader, key) = self.frame.get(slot as usize)?.as_ref()?;
        let gpu = self.shaders.get(shader)?.1.as_ref().ok()?;
        Some((gpu, self.groups.get(key)?))
    }
}

/// The game source with the engine's shader around it; also the line where the game's
/// source starts (for error messages).
/// Game shader state is made when the renderer first sees a game shader, before any of
/// these run; this is only the answer if that order ever breaks.
const NOT_SET_UP: &str = "game shaders are not set up";

pub(crate) fn compose(source: &str, o: &ShaderOptions) -> Result<(String, usize), String> {
    let (Some(begin), Some(end)) = (PBR.find(HOOKS_BEGIN), PBR.find(HOOKS_END)) else {
        return Err("the engine's PBR shader lost its hook markers (an engine bug)".into());
    };
    let end = end + HOOKS_END.len();
    let hooks = format!(
        "fn vertex_hook(v: ptr<function, Vertex>) {{ {} }}\nfn surface_hook(s: ptr<function, Surface>, i: SurfaceIn) {{ {} }}\nconst GAME_FOG: f32 = {};",
        if o.has_vertex { "vertex(v);" } else { "" },
        if o.has_surface { "surface(s, i);" } else { "" },
        if o.no_fog { "0.0" } else { "1.0" },
    );
    let head = format!("{}{hooks}{}{PRELUDE}", &PBR[..begin], &PBR[end..]);
    let line = head.lines().count() + 1;
    Ok((format!("{head}{source}\n"), line))
}

fn material_key(m: &ShaderMaterial) -> String {
    let mut key = m.shader.clone();
    for p in m.params.iter().take(MAX_SHADER_PARAMS) {
        key.push_str(&format!("|{:08x}", p.to_bits()));
    }
    key.push('#');
    for t in m.textures.iter().take(MAX_SHADER_TEXTURES) {
        key.push_str(t);
        key.push('|');
    }
    key
}

impl Renderer {
    /// Compiles new or changed game shaders and builds material groups for the frame.
    /// Returns (shader or material, message) for each problem.
    pub(super) fn sync_game_shaders(&mut self, frame: &FrameData) -> Vec<(String, String)> {
        let any = !frame.shader_materials.is_empty() || frame.bulk.iter().any(|b| b.shader.is_some());
        if !any {
            if let Some(g) = self.game.as_mut() {
                g.frame.clear();
            }
            return Vec::new();
        }
        if self.game.is_none() {
            self.game = Some(GameShading::new(self));
        }
        let values = frame
            .game_frame
            .unwrap_or([[0.0; 4]; engine_core::shader::MAX_FRAME_VALUES]);
        if let Some(g) = self.game.as_mut()
            && g.frame_written != Some(values)
        {
            self.shared
                .queue
                .write_buffer(&g.frame_values, 0, bytemuck::cast_slice(&values));
            g.frame_written = Some(values);
        }
        let mut problems = Vec::new();
        let materials: Vec<Option<&ShaderMaterial>> = frame
            .shader_materials
            .iter()
            .map(Some)
            .chain(frame.bulk.iter().map(|b| b.shader.as_ref()))
            .collect();
        let mut slots = Vec::with_capacity(materials.len());
        for m in materials {
            let Some(m) = m else {
                slots.push(None);
                continue;
            };
            if m.params.len() > MAX_SHADER_PARAMS || m.textures.len() > MAX_SHADER_TEXTURES {
                problems.push((
                    m.shader.clone(),
                    format!(
                        "ShaderMaterial has {} params and {} textures; at most {MAX_SHADER_PARAMS} and {MAX_SHADER_TEXTURES} (extra ones ignored)",
                        m.params.len(),
                        m.textures.len()
                    ),
                ));
            }
            let ok = match self.ensure_game_shader(&m.shader, frame) {
                Ok(()) => true,
                Err(msg) => {
                    problems.push((m.shader.clone(), msg));
                    false
                }
            };
            if !ok {
                slots.push(None);
                continue;
            }
            let key = material_key(m);
            match self.ensure_game_group(&key, m) {
                Ok(()) => slots.push(Some((m.shader.clone(), key))),
                Err(msg) => {
                    problems.push((m.shader.clone(), msg));
                    slots.push(None);
                }
            }
        }
        problems.sort();
        problems.dedup();
        if let Some(g) = self.game.as_mut() {
            g.frame = slots;
        }
        problems
    }

    /// Builds every game shader stored in `GameShaders` that is not built yet, with the forms
    /// the renderer's targets need: the one-pass stereo forms while `stereo`, the coverage
    /// forms for the targets in `coverage` ([final, HDR]). So a shader first drawn in play
    /// compiles nothing then (decision 0722). A shader that does not compile is reported
    /// where it is drawn, as before.
    pub(super) fn warm_game_shaders(&mut self, frame: &FrameData, stereo: bool, coverage: [bool; 2]) {
        if frame.game_shaders.is_empty() {
            return;
        }
        if self.game.is_none() {
            self.game = Some(GameShading::new(self));
        }
        for name in frame.game_shaders.keys() {
            // An error is kept with the shader and reported by the frame that draws it.
            let _ = self.ensure_game_shader(name, frame);
        }
        let Some(game) = self.game.as_ref() else {
            return;
        };
        for shader in game.shaders.values().filter_map(|(_, built)| built.as_ref().ok()) {
            if stereo {
                let _ = shader.stereo();
                if shader.skinned.is_some() {
                    let _ = shader.skinned_stereo();
                }
            }
            for hdr in [false, true].into_iter().filter(|&h| coverage[usize::from(h)]) {
                let _ = shader.coverage(hdr);
            }
        }
    }

    pub(super) fn shader_source(&self, name: &str, frame: &FrameData) -> Result<Arc<str>, String> {
        if let Some(s) = frame.game_shaders.get(name) {
            return Ok(Arc::clone(s));
        }
        if name.ends_with(".wgsl") {
            let path = self.base_dir.join(name);
            return engine_host::files::read_to_string(&path)
                .map(Arc::from)
                .map_err(|e| format!("cannot read shader {}: {e}", path.display()));
        }
        Err(format!(
            "no game shader named `{name}` (store one with GameShaders::set, or give a .wgsl file relative to the scene)"
        ))
    }

    fn ensure_game_shader(&mut self, name: &str, frame: &FrameData) -> Result<(), String> {
        let cached = self.game.as_ref().and_then(|g| g.shaders.get(name));
        // Stored sources are compared every frame (a pointer check, rarely a text compare);
        // a file is read once.
        let source = match (cached, frame.game_shaders.get(name)) {
            (Some((old, _)), Some(src)) if Arc::ptr_eq(old, src) || **old == **src => None,
            (Some(_), None) if name.ends_with(".wgsl") => None,
            _ => Some(self.shader_source(name, frame)?),
        };
        if let Some(source) = source {
            let built = self.build_game_shader(&source);
            if let Some(game) = self.game.as_mut() {
                game.shaders.insert(name.to_string(), (source, built));
            }
        }
        match self.game.as_ref().and_then(|g| g.shaders.get(name)) {
            Some((_, Ok(_))) => Ok(()),
            Some((_, Err(msg))) => Err(msg.clone()),
            None => Err(format!("no game shader named `{name}`")),
        }
    }

    pub(super) fn build_game_shader(&self, source: &str) -> Result<GameShaderGpu, String> {
        let options = ShaderOptions::parse(source)?;
        let (wgsl, line) = compose(source, &options)?;
        let game = self.game.as_ref().ok_or(NOT_SET_UP)?;
        let (device, pipes) = (&self.shared.device, &self.shared.pipes);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("game shader"),
            source: wgpu::ShaderSource::Wgsl(wgsl.as_str().into()),
        });
        let buffers = rigid_buffers();
        let blend = blend_state(options.blend);
        let spec = LitSpec {
            layout: &game.lit_layout,
            options: &options,
            blend,
            samples: self.sample_count,
            coverage: false,
        };
        let lit = [
            spec.pipeline(pipes, &module, "vs_hooked", &buffers, self.color_format, None),
            spec.pipeline(
                pipes,
                &module,
                "vs_hooked",
                &buffers,
                crate::post::HDR_FORMAT,
                None,
            ),
        ];
        let shadow = (options.has_vertex && options.casts_shadows()).then(|| {
            pipes.render(&wgpu::RenderPipelineDescriptor {
                label: Some("game shader depth"),
                layout: Some(&game.shadow_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_shadow_hooked"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(super::shadow_depth_state()),
                multisample: wgpu::MultisampleState::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            })
        });
        if let Some(err) = pollster::block_on(scope.pop()) {
            return Err(format!(
                "{err} (the game source starts at line {line} of the composed shader)"
            ));
        }
        let skinned_wgsl = crate::skinning::skinned_game_source(&wgsl);
        let skinned = self.build_skinned_game_shader(&options, &skinned_wgsl, blend);
        // Only devices that can draw both eyes in one pass keep what the stereo form needs
        // (decision 0710); the stereo pipelines are made the first time a stereo frame asks.
        let stereo = self.shared.multiview.then(|| StereoRecipe {
            device: device.clone(),
            pipes: pipes.clone(),
            rigid: (game.lit_layout.clone(), super::multiview::source(&wgsl)),
            skinned: skinned.is_some().then(|| {
                (
                    game.skinned_lit_layout.clone(),
                    super::multiview::source(&skinned_wgsl),
                )
            }),
            blend,
            samples: self.sample_count,
            format: self.color_format,
            made: Default::default(),
        });
        // Cut-out parts under multisampling get coverage pipelines when a frame asks (REN-2).
        let coverage =
            (options.blend == ShaderBlend::Opaque && self.sample_count > 1).then(|| CoverageRecipe {
                pipes: pipes.clone(),
                module: module.clone(),
                layout: game.lit_layout.clone(),
                samples: self.sample_count,
                format: self.color_format,
                made: Default::default(),
            });
        Ok(GameShaderGpu {
            options,
            lit,
            shadow,
            skinned,
            stereo,
            coverage,
        })
    }

    /// The skinned variant of a game shader that compiled (decision 0185); `None` if it
    /// does not compile (the rigid variant still draws).
    fn build_skinned_game_shader(
        &self,
        options: &ShaderOptions,
        skinned_wgsl: &str,
        blend: Option<wgpu::BlendState>,
    ) -> Option<[wgpu::RenderPipeline; 2]> {
        let game = self.game.as_ref()?;
        let (device, pipes) = (&self.shared.device, &self.shared.pipes);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("skinned game shader"),
            source: wgpu::ShaderSource::Wgsl(skinned_wgsl.into()),
        });
        let buffers = skinned_buffers();
        let spec = LitSpec {
            layout: &game.skinned_lit_layout,
            options,
            blend,
            samples: self.sample_count,
            coverage: false,
        };
        let entry = "vs_skinned_hooked";
        let lit = [
            spec.pipeline(pipes, &module, entry, &buffers, self.color_format, None),
            spec.pipeline(pipes, &module, entry, &buffers, crate::post::HDR_FORMAT, None),
        ];
        match pollster::block_on(scope.pop()) {
            Some(_) => None,
            None => Some(lit),
        }
    }

    fn ensure_game_group(&mut self, key: &str, m: &ShaderMaterial) -> Result<(), String> {
        if self.game.as_ref().is_some_and(|g| g.groups.contains_key(key)) {
            return Ok(());
        }
        for t in m.textures.iter().take(MAX_SHADER_TEXTURES) {
            if !self.game.as_ref().is_some_and(|g| g.textures.contains_key(t)) {
                let view = match self.game_image_view(t) {
                    Some(found) => found.map(|(view, ..)| view),
                    None => crate::assets::load_image(t, &self.base_dir)
                        .map(|img| super::create_texture_view(&self.shared.device, &self.shared.queue, &img)),
                };
                if let Some(g) = self.game.as_mut() {
                    g.textures.insert(t.clone(), view);
                }
            }
        }
        let game = self.game.as_mut().ok_or(NOT_SET_UP)?;
        let mut views = Vec::with_capacity(MAX_SHADER_TEXTURES);
        for i in 0..MAX_SHADER_TEXTURES {
            match m.textures.get(i) {
                Some(t) => match &game.textures[t] {
                    Ok(v) => views.push(v),
                    Err(msg) => return Err(format!("texture {t}: {msg}")),
                },
                None => views.push(&game.white),
            }
        }
        let mut params = [0.0f32; MAX_SHADER_PARAMS];
        for (p, v) in params.iter_mut().zip(&m.params) {
            *p = *v;
        }
        let uniform = self
            .shared
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("game shader params"),
                contents: bytemuck::cast_slice(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let group = self.shared.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("game shader material"),
            layout: &game.game_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                tex(1, views[0]),
                tex(2, views[1]),
                tex(3, views[2]),
                tex(4, views[3]),
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&game.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: FRAME_BINDING,
                    resource: game.frame_values.as_entire_binding(),
                },
            ],
        });
        game.groups.insert(key.to_string(), group);
        // Kept to make the skinned groups of a frame (decision 0185); views are reference
        // counted handles.
        let views = views.into_iter().cloned().collect();
        game.materials.insert(key.to_string(), (uniform, views));
        Ok(())
    }
}

fn tex(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

/// The faces a game shader's draws drop: none when double sided, the front ones under
/// `// @cull front` (decision 0711), else the back ones.
fn cull_mode(options: &ShaderOptions) -> Option<wgpu::Face> {
    if options.double_sided {
        None
    } else if options.cull_front {
        Some(wgpu::Face::Front)
    } else {
        Some(wgpu::Face::Back)
    }
}

#[cfg(test)]
mod frame_value_tests {
    #[test]
    fn the_shader_array_holds_every_frame_value() {
        let n = engine_core::shader::MAX_FRAME_VALUES;
        assert!(super::PRELUDE.contains(&format!("values: array<vec4<f32>, {n}>")));
        assert_eq!(n, 64, "decision 0709");
    }
}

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
use crate::shader_lib::{self, Stamp, stamp_is_current};
use engine_core::shader::{
    MAX_SHADER_PARAMS, MAX_SHADER_TEXTURES, ShaderBlend, ShaderMaterial, ShaderOptions,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use wgpu::util::DeviceExt;

const PBR: &str = include_str!("../shaders/pbr.wgsl");
/// Binding of `game_frame` in group 3 (6 to 8 are the skin buffers of skinned variants).
const FRAME_BINDING: u32 = 9;
/// Binding of `game_scene_depth` in group 3, in shaders with `// @scene_depth` only.
const SCENE_DEPTH_BINDING: u32 = 10;
/// Layout key bit of `// @scene_depth` (above the eight slot bits, decision 0596).
const SCENE_DEPTH_KEY: u16 = 1 << 8;
/// With [`SCENE_DEPTH_KEY`]: the depth is a two-layer array, one per eye (the one-pass stereo
/// form, decision 0872).
const SCENE_DEPTH_EYES_KEY: u16 = 1 << 9;
const HOOKS_BEGIN: &str = "// @hooks-begin";
const HOOKS_END: &str = "// @hooks-end";

/// Bindings every game shader can use (group 3); the texture slots come between
/// `PRELUDE_HEAD` and `PRELUDE`, each a 2D texture or, under `// @texture texN layers`, an
/// array (REN-15, decision 0596).
const PRELUDE_HEAD: &str = "
// ---- game shader bindings (decision 0181) ----
struct GameU {
    params: array<vec4<f32>, 4>,
};
@group(3) @binding(0) var<uniform> game: GameU;
";
const PRELUDE: &str = "@group(3) @binding(5) var game_samp: sampler;
// Values the game sets once per frame (`GameShaderFrame`, decision 0706).
struct GameFrameU {
    values: array<vec4<f32>, 64>,
};
@group(3) @binding(9) var<uniform> game_frame: GameFrameU;
// ---- game source ----
";

/// What a shader with `// @scene_depth` gets after the game bindings: the depth of the
/// opaque scene (the frame's depth copy, or one far texel where no copy is drawn) and
/// `scene_gap`. The pixel comes from projecting the point, so it reads the same with any
/// number of samples and at any render scale (the copy is the world image's size).
const SCENE_DEPTH_PRELUDE: &str = "@group(3) @binding(10) var game_scene_depth: texture_depth_2d;
// What `scene_gap` gives where only the sky is behind the surface.
const SCENE_GAP_NONE: f32 = 1.0e9;
// Meters along the eye ray from `p` (a point of this surface, such as `i.world_pos`) to the
// opaque scene behind it; SCENE_GAP_NONE where nothing opaque is behind.
fn scene_gap(p: vec3<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(game_scene_depth));
    let c = view.view_proj * vec4<f32>(p, 1.0);
    let ndc = c.xy / c.w;
    let xy = vec2<f32>((ndc.x * 0.5 + 0.5) * size.x, (0.5 - ndc.y * 0.5) * size.y);
    let px = clamp(vec2<i32>(xy), vec2<i32>(0), vec2<i32>(size) - 1);
    let d = textureLoad(game_scene_depth, px, 0);
    if (d >= 1.0) {
        return SCENE_GAP_NONE;
    }
    let q = view.inv_view_proj * vec4<f32>(ndc, d, 1.0);
    return distance(q.xyz / q.w, view.eye.xyz) - distance(p, view.eye.xyz);
}
";

/// [`SCENE_DEPTH_PRELUDE`] for the one-pass stereo form: the copy holds both eyes, and the
/// eye drawn is the layer (`game_eye`, set at every entry point with the eye's view).
const SCENE_DEPTH_EYES_PRELUDE: &str = "@group(3) @binding(10) var game_scene_depth: texture_depth_2d_array;
var<private> game_eye: u32;
const SCENE_GAP_NONE: f32 = 1.0e9;
fn scene_gap(p: vec3<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(game_scene_depth));
    let c = view.view_proj * vec4<f32>(p, 1.0);
    let ndc = c.xy / c.w;
    let xy = vec2<f32>((ndc.x * 0.5 + 0.5) * size.x, (0.5 - ndc.y * 0.5) * size.y);
    let px = clamp(vec2<i32>(xy), vec2<i32>(0), vec2<i32>(size) - 1);
    let d = textureLoad(game_scene_depth, px, game_eye, 0);
    if (d >= 1.0) {
        return SCENE_GAP_NONE;
    }
    let q = view.inv_view_proj * vec4<f32>(ndc, d, 1.0);
    return distance(q.xyz / q.w, view.eye.xyz) - distance(p, view.eye.xyz);
}
";

/// The one-pass stereo form of a composed game shader (decision 0710); with the scene's
/// depth, the eyes' copy and the eye index too.
fn stereo_source(wgsl: &str, o: &ShaderOptions) -> String {
    if !o.scene_depth {
        return super::multiview::source(wgsl);
    }
    super::multiview::source(&wgsl.replacen(SCENE_DEPTH_PRELUDE, SCENE_DEPTH_EYES_PRELUDE, 1)).replace(
        "view = views[mv_view_index];",
        "view = views[mv_view_index];\n    game_eye = mv_view_index;",
    )
}

/// The key of a shader's group 3 layout: its slot kinds, and whether it reads the scene's
/// depth.
fn layout_key(o: &ShaderOptions) -> u16 {
    u16::from(o.slot_bits()) | if o.scene_depth { SCENE_DEPTH_KEY } else { 0 }
}

/// One compiled game shader.
/// A game shader's source, what was built from it, and the `game:` snippets it included.
pub(super) type BuiltShader = (Arc<str>, Result<GameShaderGpu, String>, Stamp);

pub(crate) struct GameShaderGpu {
    pub options: ShaderOptions,
    /// Depth pipeline of a shader with `// @cut_shadows` (REN-15, decision 0596): runs the
    /// vertex and surface functions and keeps only what the surface keeps. Groups: view,
    /// the shadow pass's lights group, material, game.
    pub cut_shadow: Option<wgpu::RenderPipeline>,
    /// Lit pipelines: [final target format, HDR target].
    pub lit: [wgpu::RenderPipeline; 2],
    /// Depth pipeline that runs the shader's `vertex` function; `None` uses the standard
    /// depth pipeline (no `vertex` function, one that is `// @still`, or no shadows cast).
    pub shadow: Option<wgpu::RenderPipeline>,
    /// Lit pipelines for skinned meshes (decision 0185): [final target format, HDR target].
    /// `None` when the skinned variant does not compile (skinned draws then use the standard
    /// skinned shader).
    pub skinned: Option<[wgpu::RenderPipeline; 2]>,
    /// What the one-pass stereo pipelines are made from (decision 0710); `None` on a device
    /// without multiview.
    stereo: Option<StereoRecipe>,
    /// What the alpha-to-coverage pipelines for cut-out parts are made from (REN-2, decision
    /// 0384); `None` for blended and `// @own_material` shaders and without multisampling.
    coverage: Option<CoverageRecipe>,
}

/// A form of a game shader made on first use: the one-pass stereo form (`true`: of its
/// skinned variant), or the coverage form (`true`: into the floating-point target).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    Stereo(bool),
    Coverage(bool),
}

impl GameShaderGpu {
    /// The forms not made yet that a renderer needs: the one-pass stereo ones while `stereo`,
    /// the coverage ones for the targets in `coverage` ([final, HDR]).
    pub(super) fn forms_left(&self, stereo: bool, coverage: [bool; 2]) -> impl Iterator<Item = Form> + '_ {
        [
            (stereo, Form::Stereo(false)),
            (stereo, Form::Stereo(true)),
            (coverage[0], Form::Coverage(false)),
            (coverage[1], Form::Coverage(true)),
        ]
        .into_iter()
        .filter(|&(want, form)| want && !self.form_made(form))
        .map(|(_, form)| form)
    }

    /// Whether `form` is made, or there is none to make.
    pub(super) fn form_made(&self, form: Form) -> bool {
        match form {
            Form::Stereo(skinned) => match &self.stereo {
                Some(r) if !skinned || self.skinned.is_some() => r.made[usize::from(skinned)].get().is_some(),
                _ => true,
            },
            Form::Coverage(hdr) => self
                .coverage
                .as_ref()
                .is_none_or(|r| r.made[usize::from(hdr)].get().is_some()),
        }
    }

    /// Makes `form` (nothing when it is made).
    pub(super) fn make_form(&self, form: Form) {
        match form {
            Form::Stereo(false) => {
                let _ = self.stereo();
            }
            Form::Stereo(true) => {
                let _ = self.skinned_stereo();
            }
            Form::Coverage(hdr) => {
                let _ = self.coverage(hdr);
            }
        }
    }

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
        match crate::gpu::scope_error(scope) {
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

/// The layouts of game shaders whose texture slots are of one kind (`ShaderOptions::slot_bits`).
struct SlotLayouts {
    game: wgpu::BindGroupLayout,
    lit: wgpu::PipelineLayout,
    /// Group 3 of skinned game shaders: the game bindings plus the skin buffers (decision 0185).
    skinned: wgpu::BindGroupLayout,
    skinned_lit: wgpu::PipelineLayout,
    shadow: wgpu::PipelineLayout,
    /// View, lights, material, game: the cut-out shadow pipelines (decision 0596).
    cut_shadow: wgpu::PipelineLayout,
}

/// A shader a loading step began: the source and stamp it is built from, and its steps,
/// `None` while the loading worker has them (decision 0919, `ahead.rs`).
type Building = (Arc<str>, Stamp, Option<Box<ShaderSteps>>);

pub(crate) struct GameShading {
    /// Per kind of texture slots: the layouts. Key 0 (every slot a filtered 2D image) is
    /// made with the shading; the others when a shader first declares them (decision 0596).
    layouts: BTreeMap<u16, SlotLayouts>,
    empty_layout: wgpu::BindGroupLayout,
    /// The material groups made, by the hash of what they are made from (`material_hash`);
    /// a hit is checked in full, so a collision only adds one to the list (decision 0902).
    pub(super) materials: BTreeMap<u64, Vec<Material>>,
    /// The id the next material gets.
    next_id: u64,
    /// One far texel of depth, bound as `game_scene_depth` where no depth copy is drawn
    /// (probe captures, frames that do not split); made with the first such material.
    far_depth: Option<wgpu::TextureView>,
    /// Bound at groups 1 and 2 in depth passes of shaders with a `vertex` function.
    pub empty_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    white: wgpu::TextureView,
    /// The same white image as a one-layer array, for empty `layers` slots (decision 0596).
    white_array: wgpu::TextureView,
    /// `game_frame` (decision 0706): one buffer in every material group, written per frame.
    frame_values: wgpu::Buffer,
    /// The values last written to `frame_values`, so an unchanged frame writes nothing.
    frame_written: Option<[[f32; 4]; engine_core::shader::MAX_FRAME_VALUES]>,
    /// The last frame's `GameShaders`, for a reload that rebuilds a shader between frames
    /// (its `game:` snippets, decision 0751). A shared map: one reference count per frame.
    pub(super) stored: Arc<BTreeMap<String, Arc<str>>>,
    /// Per shader name: the source it was built from and the result.
    /// Per shader name: its source, what was built from it, and the `game:` snippets it
    /// included as they were (decision 0751), so a changed snippet rebuilds it.
    pub(super) shaders: BTreeMap<String, BuiltShader>,
    /// Shaders a loading frame's step began and a later one goes on with (decision 0919).
    /// At most [`MAX_BUILDING`].
    building: BTreeMap<String, Building>,
    /// Counts the frames synced.
    now: u64,
    /// Materials left by the last eviction; the next waits for twice as many.
    kept: usize,
    pub(super) textures: BTreeMap<String, Result<super::game_image::SlotImage, String>>,
    /// Per material of the current frame (`FrameData::shader_materials`, then one per bulk
    /// draw, then the shaders models carry from a material map): the material's (hash, id), or
    /// `None` when it cannot draw yet.
    frame: Vec<Option<(u64, u64)>>,
    /// This frame's slot of each (model upload serial, material) that a material map gave a
    /// game shader (decision 0795).
    part_slots: std::collections::HashMap<(u64, usize), u32>,
}

/// One material group (decision 0902): what it was made from, its group 3, and the uniform
/// buffer and images kept to make the skinned and scene-depth groups of a frame.
pub(super) struct Material {
    /// Unique while the shading lives, so a frame's slot never names a material made later.
    id: u64,
    pub(super) shader: String,
    /// The bits of the params (at most `MAX_SHADER_PARAMS`).
    params: Vec<u32>,
    /// The texture names (at most `MAX_SHADER_TEXTURES`).
    pub(super) textures: Vec<String>,
    group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    views: Vec<wgpu::TextureView>,
    /// The `now` it was last drawn at.
    used: u64,
}

impl Material {
    /// Whether this group is the one `m` draws with: same shader, param bits and textures.
    fn is(&self, m: &ShaderMaterial) -> bool {
        let params = m.params.iter().take(MAX_SHADER_PARAMS);
        let textures = m.textures.iter().take(MAX_SHADER_TEXTURES);
        self.shader == m.shader
            && self.params.len() == params.len()
            && self.params.iter().zip(params).all(|(a, b)| *a == b.to_bits())
            && self.textures.len() == textures.len()
            && self.textures.iter().zip(textures).all(|(a, b)| a == b)
    }
}

/// Index of a bulk draw's material in `GameShading::frame`.
pub(crate) fn bulk_slot(frame: &FrameData, bulk: usize) -> u32 {
    (frame.shader_materials.len() + bulk) as u32
}

/// Group 3 entries of a game shader of layout `key`: slot kinds (decision 0596) and the
/// scene's depth.
fn game_entries(key: u16) -> Vec<wgpu::BindGroupLayoutEntry> {
    // The low eight bits are the slot kinds.
    let bits = (key & 0xff) as u8;
    let tex = |k: u32| {
        let data = bits & (1 << k) != 0;
        let layers = bits & (1 << (k + 4)) != 0;
        wgpu::BindGroupLayoutEntry {
            binding: 1 + k,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: !data },
                view_dimension: if layers {
                    wgpu::TextureViewDimension::D2Array
                } else {
                    wgpu::TextureViewDimension::D2
                },
                multisampled: false,
            },
            count: None,
        }
    };
    let uniform = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let mut entries = vec![
        uniform(0),
        tex(0),
        tex(1),
        tex(2),
        tex(3),
        wgpu::BindGroupLayoutEntry {
            binding: 5,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
        uniform(FRAME_BINDING),
    ];
    if key & SCENE_DEPTH_KEY != 0 {
        // The depth takes tex3's place: with the engine's own images in groups 0 to 2, a
        // stage may read only 16 (the WebGPU and phone limit).
        entries.retain(|e| e.binding != 4);
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: SCENE_DEPTH_BINDING,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: if key & SCENE_DEPTH_EYES_KEY != 0 {
                    wgpu::TextureViewDimension::D2Array
                } else {
                    wgpu::TextureViewDimension::D2
                },
                multisampled: false,
            },
            count: None,
        });
    }
    entries
}

impl SlotLayouts {
    fn new(shared: &super::shared::Shared, empty_layout: &wgpu::BindGroupLayout, key: u16) -> Self {
        let device = &shared.device;
        let game_entries = game_entries(key);
        let game = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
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
        let mut skinned_entries = game_entries;
        skinned_entries.extend([skin(6, 64), skin(7, 4), skin(8, 16)]);
        let skinned = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skinned game shader"),
            entries: &skinned_entries,
        });
        let pipeline_layout = |label, groups: [&wgpu::BindGroupLayout; 4]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &groups.map(Some),
                immediate_size: 0,
            })
        };
        let (view, lights, material) = (
            &shared.view_layout,
            &shared.lights_layout,
            &shared.material_layout,
        );
        Self {
            lit: pipeline_layout("game shader", [view, lights, material, &game]),
            skinned_lit: pipeline_layout("skinned game shader", [view, lights, material, &skinned]),
            shadow: pipeline_layout("game shader depth", [view, empty_layout, empty_layout, &game]),
            cut_shadow: pipeline_layout("game shader cut shadow", [view, lights, material, &game]),
            game,
            skinned,
        }
    }
}

impl GameShading {
    fn new(r: &Renderer) -> Self {
        let device = &r.shared.device;
        let empty_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("empty"),
            entries: &[],
        });
        let empty_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("empty"),
            layout: &empty_layout,
            entries: &[],
        });
        let mut layouts = BTreeMap::new();
        layouts.insert(0, SlotLayouts::new(&r.shared, &empty_layout, 0));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("game shader"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            // Between smaller levels of game images that have them (decision 0596); an image
            // of one level reads the same as before.
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let (white, white_array) = white_views(&r.shared);
        let frame_values = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("game shader frame values"),
            size: size_of::<[[f32; 4]; engine_core::shader::MAX_FRAME_VALUES]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            frame_values,
            frame_written: None,
            stored: Arc::default(),
            layouts,
            empty_layout,
            materials: BTreeMap::new(),
            next_id: 0,
            empty_group,
            far_depth: None,
            sampler,
            white,
            white_array,
            shaders: BTreeMap::new(),
            building: BTreeMap::new(),
            now: 0,
            kept: 0,
            textures: BTreeMap::new(),
            frame: Vec::new(),
            part_slots: std::collections::HashMap::new(),
        }
    }

    /// The slot a part of material `material` of the model uploaded as `serial` draws with,
    /// when a material map gave that material a game shader (decision 0795).
    pub fn part_slot(&self, serial: u64, material: usize) -> Option<u32> {
        if self.part_slots.is_empty() {
            return None;
        }
        self.part_slots.get(&(serial, material)).copied()
    }

    /// The layouts of layout key `key`, made on first use.
    fn layouts(&mut self, shared: &super::shared::Shared, key: u16) -> &SlotLayouts {
        let empty = &self.empty_layout;
        self.layouts
            .entry(key)
            .or_insert_with(|| SlotLayouts::new(shared, empty, key))
    }

    /// Lets go of the materials no recent frame drew, once there are many (`sync_game_shaders`
    /// marks the ones a frame draws). The params' bits tell materials apart, so a param that
    /// moves makes a new material every frame (decision 0774).
    fn evict(&mut self) {
        let count = |m: &BTreeMap<u64, Vec<Material>>| m.values().map(Vec::len).sum::<usize>();
        if count(&self.materials) <= SPARE_MATERIALS.max(self.kept * 2) {
            return;
        }
        let oldest = self.now.saturating_sub(RECENT);
        self.retain_materials(|m| m.used >= oldest);
        self.kept = count(&self.materials);
    }

    /// Keeps the materials `keep` says yes to.
    pub(super) fn retain_materials(&mut self, keep: impl Fn(&Material) -> bool) {
        for list in self.materials.values_mut() {
            list.retain(&keep);
        }
        self.materials.retain(|_, list| !list.is_empty());
    }

    /// The material a slot of this frame names, if it is still kept.
    fn slot(&self, slot: u32) -> Option<&Material> {
        let (hash, id) = (*self.frame.get(slot as usize)?)?;
        self.materials.get(&hash)?.iter().find(|m| m.id == id)
    }

    /// The built shader of `m`, if it compiled.
    fn built(&self, m: &Material) -> Option<&GameShaderGpu> {
        self.shaders.get(&m.shader)?.1.as_ref().ok()
    }

    /// Lets go of every material and image (they are made again when drawn), for a new scene.
    pub(super) fn clear_materials(&mut self) {
        self.materials.clear();
        self.textures.clear();
        self.kept = 0;
        self.frame.clear();
        self.part_slots.clear();
    }

    /// Keeps `built` as shader `name`, dropping the material groups made for its earlier
    /// form (their layout may differ: decision 0596).
    pub(super) fn replace_shader(
        &mut self,
        name: &str,
        source: Arc<str>,
        built: Result<GameShaderGpu, String>,
        stamp: Stamp,
    ) {
        self.retain_materials(|m| m.shader != name);
        self.shaders.insert(name.to_string(), (source, built, stamp));
    }

    /// Whether a shader of this frame casts cut shadows (decision 0596).
    pub fn any_cut_shadows(&self) -> bool {
        (0..self.frame.len() as u32)
            .filter_map(|slot| self.slot(slot))
            .any(|m| self.built(m).is_some_and(|g| g.cut_shadow.is_some()))
    }

    /// The skinned pipelines of material slot `slot` and its group 3 over this frame's skin
    /// buffers (palettes, morph weights, morph deltas), if it can draw skinned (decision 0185).
    pub fn skinned_draw(
        &self,
        device: &wgpu::Device,
        slot: u32,
        [palettes, weights, deltas]: [&wgpu::Buffer; 3],
    ) -> Option<(&GameShaderGpu, wgpu::BindGroup)> {
        let m = self.slot(slot)?;
        let gpu = self.built(m)?;
        gpu.skinned.as_ref()?;
        let layout = &self.layouts.get(&layout_key(&gpu.options))?.skinned;
        let (uniform, views) = (&m.uniform, &m.views);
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
            layout,
            entries: &entries,
        });
        Some((gpu, group))
    }

    /// Group 3 of the material whose group is `group` (from [`GameShading::draw`] this
    /// frame), with `depth` (a view's depth copy, or with `eyes` both eyes' two-layer copy
    /// for the stereo form) as `game_scene_depth`. `None` when the
    /// shader does not read the scene's depth or the material is not this frame's.
    pub fn scene_depth_group(
        &self,
        device: &wgpu::Device,
        group: &wgpu::BindGroup,
        (depth, eyes): (&wgpu::TextureView, bool),
    ) -> Option<wgpu::BindGroup> {
        // A frame has few materials; the group is matched by address, as draws match their
        // pipelines.
        let m = (0..self.frame.len() as u32)
            .filter_map(|slot| self.slot(slot))
            .find(|m| std::ptr::eq(&m.group, group))?;
        let gpu = self.built(m)?;
        if !gpu.options.scene_depth {
            return None;
        }
        let eyes = if eyes { SCENE_DEPTH_EYES_KEY } else { 0 };
        let layout = &self.layouts.get(&(layout_key(&gpu.options) | eyes))?.game;
        let (uniform, views) = (&m.uniform, &m.views);
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }];
        for (i, v) in views.iter().enumerate().take(gpu.options.texture_slots()) {
            entries.push(tex(1 + i as u32, v));
        }
        entries.push(wgpu::BindGroupEntry {
            binding: 5,
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: FRAME_BINDING,
            resource: self.frame_values.as_entire_binding(),
        });
        entries.push(tex(SCENE_DEPTH_BINDING, depth));
        Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("game shader material with scene depth"),
            layout,
            entries: &entries,
        }))
    }

    /// The shader and group of material slot `slot` this frame, if it can draw.
    pub fn draw(&self, slot: u32) -> Option<GameDraw<'_>> {
        let m = self.slot(slot)?;
        Some((self.built(m)?, &m.group))
    }
}

/// The game source with the engine's shader around it; also the line where the game's
/// source starts (for error messages).
/// Game shader state is made when the renderer first sees a game shader, before any of
/// these run; this is only the answer if that order ever breaks.
const NOT_SET_UP: &str = "game shaders are not set up";

/// `snippets` is the `// @include` block (decision 0751), pasted between the engine's code and
/// the game's source; the second number returned is the line where it starts.
pub(crate) fn compose(
    source: &str,
    snippets: &str,
    o: &ShaderOptions,
) -> Result<(String, usize, usize), String> {
    let (Some(begin), Some(end)) = (PBR.find(HOOKS_BEGIN), PBR.find(HOOKS_END)) else {
        return Err("the engine's PBR shader lost its hook markers (an engine bug)".into());
    };
    let end = end + HOOKS_END.len();
    let vertex = match (o.has_vertex, o.still) {
        (false, _) => "",
        (true, false) => "vertex(v);",
        // The depth passes draw a still shader where the mesh is, so the lit pass must too
        // (decision 0955): whatever position the function writes is put back.
        (true, true) => "let still_at = (*v).position; vertex(v); (*v).position = still_at;",
    };
    let hooks = format!(
        "fn vertex_hook(v: ptr<function, Vertex>) {{ {} }}\nfn surface_hook(s: ptr<function, Surface>, i: SurfaceIn) {{ {} }}\nconst GAME_FOG: f32 = {};\nconst GAME_OWN_MATERIAL: bool = {};",
        vertex,
        if o.has_surface { "surface(s, i);" } else { "" },
        if o.no_fog { "0.0" } else { "1.0" },
        o.own_material,
    );
    let mut slots = String::new();
    for (k, layers) in o.layers.iter().enumerate().take(o.texture_slots()) {
        let kind = if *layers {
            "texture_2d_array<f32>"
        } else {
            "texture_2d<f32>"
        };
        slots.push_str(&format!("@group(3) @binding({}) var tex{k}: {kind};\n", k + 1));
    }
    let depth = if o.scene_depth { SCENE_DEPTH_PRELUDE } else { "" };
    let head = format!(
        "{}{hooks}{}{PRELUDE_HEAD}{slots}{depth}{PRELUDE}",
        &PBR[..begin],
        &PBR[end..]
    );
    let block_line = head.lines().count() + 1;
    let line = block_line + snippets.lines().count();
    Ok((format!("{head}{snippets}{source}\n"), line, block_line))
}

/// Materials kept before unused ones go, see `GameShading::evict`.
const SPARE_MATERIALS: usize = 128;
/// Frames a material outlives its last use past that: the views of one frame (eyes, camera
/// images) are synced one after another and must not evict each other's.
const RECENT: u64 = 16;

/// A hash of what tells materials apart: shader name, param bits and texture names (decision
/// 0902). Made without allocating; `Material::is` checks a hit in full.
fn material_hash(m: &ShaderMaterial) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    m.shader.hash(&mut h);
    for p in m.params.iter().take(MAX_SHADER_PARAMS) {
        h.write_u32(p.to_bits());
    }
    h.write_u8(0xff);
    for t in m.textures.iter().take(MAX_SHADER_TEXTURES) {
        t.hash(&mut h);
    }
    h.finish()
}

/// Where a [`ShaderSteps`] is: each step makes one module or pipeline, in the order a build
/// in one go makes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Module,
    /// The lit pipeline into the final target, then the HDR one.
    Lit(u8),
    Shadow,
    CutShadow,
    SkinnedModule,
    /// The skinned lit pipeline into the final target, then the HDR one.
    Skinned(u8),
    Done,
}

/// A game shader being built one module or pipeline at a time (decision 0919), so a loading
/// frame's step budget can stop between them. Built in one go ([`Renderer::build_game_shader`])
/// it makes the same module and pipelines in the same order, with the same errors: a rigid
/// part that does not compile fails the shader; a skinned part that does not leaves it without
/// a skinned form. Each step has its own error scope, so nothing made between steps (another
/// frame's work) is taken for its error.
///
/// Ownership: the game shading keeps at most [`MAX_BUILDING`] of these, one per shader name,
/// while they are built over several frames; the handles inside are wgpu reference counts.
pub(super) struct ShaderSteps {
    options: ShaderOptions,
    blend: Option<wgpu::BlendState>,
    samples: u32,
    format: wgpu::TextureFormat,
    wgsl: String,
    skinned_wgsl: String,
    /// The snippets the source includes, to name the one a compile error is in.
    included: shader_lib::Included,
    /// Lines of the composed shader where the game source and the snippets start.
    lines: (usize, usize),
    /// Lit, skinned lit, shadow and cut-shadow layouts.
    layouts: [wgpu::PipelineLayout; 4],
    stereo_layout: wgpu::PipelineLayout,
    next: Step,
    module: Option<wgpu::ShaderModule>,
    lit: Vec<wgpu::RenderPipeline>,
    shadow: Option<wgpu::RenderPipeline>,
    cut_shadow: Option<wgpu::RenderPipeline>,
    skinned_module: Option<wgpu::ShaderModule>,
    skinned: Vec<wgpu::RenderPipeline>,
    /// A rigid step that did not compile: the shader fails with this.
    error: Option<String>,
}

/// Most game shaders built over several loading frames at once; past it a shader is built in
/// one go.
const MAX_BUILDING: usize = 64;

impl ShaderSteps {
    pub(super) fn done(&self) -> bool {
        self.next == Step::Done
    }

    /// Makes the next module or pipeline.
    pub(super) fn step(&mut self, device: &wgpu::Device, pipes: &crate::pipeline_maker::PipelineMaker) {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let step = self.next;
        let rigid = rigid_buffers();
        let skinned_buffers = skinned_buffers();
        match step {
            Step::Module => {
                self.module = Some(device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("game shader"),
                    source: wgpu::ShaderSource::Wgsl(self.wgsl.as_str().into()),
                }));
            }
            Step::Lit(i) => {
                if let Some(module) = &self.module {
                    let spec = self.spec(&self.layouts[0]);
                    let format = if i == 0 {
                        self.format
                    } else {
                        crate::post::HDR_FORMAT
                    };
                    self.lit
                        .push(spec.pipeline(pipes, module, "vs_hooked", &rigid, format, None));
                }
            }
            Step::Shadow => {
                if let Some(module) = &self.module {
                    self.shadow = Some(pipes.render(&wgpu::RenderPipelineDescriptor {
                        label: Some("game shader depth"),
                        layout: Some(&self.layouts[2]),
                        vertex: wgpu::VertexState {
                            module,
                            entry_point: Some("vs_shadow_hooked"),
                            compilation_options: Default::default(),
                            buffers: &rigid,
                        },
                        primitive: wgpu::PrimitiveState::default(),
                        depth_stencil: Some(super::shadow_depth_state()),
                        multisample: wgpu::MultisampleState::default(),
                        fragment: None,
                        multiview_mask: None,
                        cache: None,
                    }));
                }
            }
            // Cut shadows (decision 0596): the lit vertex stage (it moves vertices and passes
            // what `surface` reads), then a fragment stage that keeps what the surface keeps.
            // Both faces cast, as in the plain shadow pass.
            Step::CutShadow => {
                if let Some(module) = &self.module {
                    self.cut_shadow = Some(pipes.render(&wgpu::RenderPipelineDescriptor {
                        label: Some("game shader cut shadow"),
                        layout: Some(&self.layouts[3]),
                        vertex: wgpu::VertexState {
                            module,
                            entry_point: Some("vs_hooked"),
                            compilation_options: Default::default(),
                            buffers: &rigid,
                        },
                        primitive: wgpu::PrimitiveState::default(),
                        depth_stencil: Some(super::shadow_depth_state()),
                        multisample: wgpu::MultisampleState::default(),
                        fragment: Some(wgpu::FragmentState {
                            module,
                            entry_point: Some("fs_shadow_cut"),
                            compilation_options: Default::default(),
                            targets: &[],
                        }),
                        multiview_mask: None,
                        cache: None,
                    }));
                }
            }
            Step::SkinnedModule => {
                self.skinned_module = Some(device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("skinned game shader"),
                    source: wgpu::ShaderSource::Wgsl(self.skinned_wgsl.as_str().into()),
                }));
            }
            Step::Skinned(i) => {
                if let Some(module) = &self.skinned_module {
                    let spec = self.spec(&self.layouts[1]);
                    let format = if i == 0 {
                        self.format
                    } else {
                        crate::post::HDR_FORMAT
                    };
                    let entry = "vs_skinned_hooked";
                    self.skinned
                        .push(spec.pipeline(pipes, module, entry, &skinned_buffers, format, None));
                }
            }
            Step::Done => {}
        }
        let failed = crate::gpu::scope_error(scope);
        self.next = self.after(step, failed);
    }

    /// The step after `step`, given the error it made.
    fn after(&mut self, step: Step, failed: Option<wgpu::Error>) -> Step {
        let skinned_part = matches!(step, Step::SkinnedModule | Step::Skinned(_));
        if let Some(err) = failed {
            if skinned_part {
                // The rigid form still draws; skinned draws use the standard skinned shader.
                self.skinned_module = None;
                self.skinned.clear();
                return Step::Done;
            }
            let (line, block_line) = self.lines;
            self.error = Some(self.included.explain(
                &format!("{err} (the game source starts at line {line} of the composed shader)"),
                block_line,
            ));
            return Step::Done;
        }
        let o = &self.options;
        let shadow = o.moves_vertices() && o.casts_shadows();
        // Skinned draws of a shader that reads the scene's depth use the standard skinned
        // shader: their per-frame groups do not carry the depth copy.
        let skinned = !o.scene_depth;
        match step {
            Step::Module => Step::Lit(0),
            Step::Lit(0) => Step::Lit(1),
            Step::Lit(_) if shadow => Step::Shadow,
            Step::Lit(_) | Step::Shadow if o.cut_shadows => Step::CutShadow,
            Step::Lit(_) | Step::Shadow | Step::CutShadow if skinned => Step::SkinnedModule,
            Step::SkinnedModule => Step::Skinned(0),
            Step::Skinned(0) => Step::Skinned(1),
            _ => Step::Done,
        }
    }

    fn spec<'a>(&'a self, layout: &'a wgpu::PipelineLayout) -> LitSpec<'a> {
        LitSpec {
            layout,
            options: &self.options,
            blend: self.blend,
            samples: self.samples,
            coverage: false,
        }
    }

    /// The built shader, once [`ShaderSteps::done`].
    pub(super) fn finish(self, shared: &super::shared::Shared) -> Result<GameShaderGpu, String> {
        if let Some(e) = self.error {
            return Err(e);
        }
        let mut lit = self.lit.into_iter();
        let (Some(module), Some(final_lit), Some(hdr_lit)) = (self.module, lit.next(), lit.next()) else {
            return Err("the game shader was not built".into());
        };
        let mut skinned = self.skinned.into_iter();
        let skinned = match (skinned.next(), skinned.next()) {
            (Some(a), Some(b)) => Some([a, b]),
            _ => None,
        };
        let [lit_layout, skinned_lit_layout, _, _] = self.layouts;
        let stereo = shared.multiview.then(|| StereoRecipe {
            device: shared.device.clone(), // a handle
            pipes: shared.pipes.clone(),   // a handle and the shared counter
            rigid: (self.stereo_layout, stereo_source(&self.wgsl, &self.options)),
            skinned: skinned
                .is_some()
                .then(|| (skinned_lit_layout, super::multiview::source(&self.skinned_wgsl))),
            blend: self.blend,
            samples: self.samples,
            format: self.format,
            made: Default::default(),
        });
        // Cut-out parts under multisampling get coverage pipelines when a frame asks (REN-2),
        // unless the shader ignores the material and so its cutoff (decision 0994).
        let cuts = self.options.blend == ShaderBlend::Opaque && !self.options.own_material;
        let coverage = (cuts && self.samples > 1).then(|| CoverageRecipe {
            pipes: shared.pipes.clone(), // a handle and the shared counter
            module,
            layout: lit_layout,
            samples: self.samples,
            format: self.format,
            made: Default::default(),
        });
        Ok(GameShaderGpu {
            options: self.options,
            cut_shadow: self.cut_shadow,
            lit: [final_lit, hdr_lit],
            shadow: self.shadow,
            skinned,
            stereo,
            coverage,
        })
    }
}

impl Renderer {
    /// Compiles new or changed game shaders and builds material groups for the frame.
    /// Returns (shader or material, message) for each problem.
    pub(super) fn sync_game_shaders(&mut self, frame: &FrameData) -> Vec<(String, String)> {
        let (carried, part_slots) = self.carried_shaders(frame);
        let any = !frame.shader_materials.is_empty()
            || frame.bulk.iter().any(|b| b.shader.is_some())
            || !carried.is_empty();
        if !any {
            if let Some(g) = self.game.as_mut() {
                g.frame.clear();
                g.part_slots.clear();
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
        if let Some(g) = self.game.as_mut()
            && !Arc::ptr_eq(&g.stored, &frame.game_shaders)
        {
            g.stored = Arc::clone(&frame.game_shaders);
        }
        let mut problems = Vec::new();
        // Last frame's list, refilled: its room is kept.
        let mut slots = self
            .game
            .as_mut()
            .map(|g| std::mem::take(&mut g.frame))
            .unwrap_or_default();
        slots.clear();
        let now = self.game.as_mut().map_or(0, |g| {
            g.now += 1;
            g.now
        });
        let materials = frame
            .shader_materials
            .iter()
            .map(Some)
            .chain(frame.bulk.iter().map(|b| b.shader.as_ref()))
            .chain(carried.iter().map(Some));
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
                Ok(built) => built,
                Err(msg) => {
                    problems.push((m.shader.clone(), msg));
                    false
                }
            };
            if !ok {
                slots.push(None);
                continue;
            }
            let hash = material_hash(m);
            let found = self.game.as_mut().and_then(|g| {
                let known = g.materials.get_mut(&hash)?.iter_mut().find(|k| k.is(m))?;
                known.used = now;
                Some(known.id)
            });
            if let Some(id) = found {
                slots.push(Some((hash, id)));
                continue;
            }
            match self.make_game_group(hash, m, now) {
                Ok(id) => slots.push(Some((hash, id))),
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
            g.part_slots = part_slots;
            g.evict();
        }
        problems
    }

    /// The game shaders this frame's mapped models carry (decision 0795), each once, and the
    /// slot of every (model serial, material) that has one; their slots follow the bulk
    /// draws'. Only models drawn through a map are looked at.
    fn carried_shaders(
        &self,
        frame: &FrameData,
    ) -> (Vec<ShaderMaterial>, std::collections::HashMap<(u64, usize), u32>) {
        let mut carried: Vec<ShaderMaterial> = Vec::new();
        let mut slots = std::collections::HashMap::new();
        let first = frame.shader_materials.len() + frame.bulk.len();
        let mut seen: Vec<u64> = Vec::new();
        for draw in &frame.meshes {
            if !draw.asset.contains(engine_core::shader::MAP_MARK) {
                continue;
            }
            let Some(Ok(model)) = self.models.get(&*draw.asset) else {
                continue;
            };
            if seen.contains(&model.serial) {
                continue;
            }
            seen.push(model.serial);
            for (i, (_, md)) in model.materials.iter().enumerate() {
                let Some(look) = &md.shader else { continue };
                let m = ShaderMaterial {
                    shader: look.shader.clone(),
                    params: look.params.clone(),
                    textures: look.textures.clone(),
                };
                let k = match carried.iter().position(|c| *c == m) {
                    Some(k) => k,
                    None => {
                        carried.push(m);
                        carried.len() - 1
                    }
                };
                slots.insert((model.serial, i), (first + k) as u32);
            }
        }
        (carried, slots)
    }

    /// Builds every game shader stored in `GameShaders` that is new or changed since the store
    /// was last looked at, so a shader first drawn in play compiles nothing then (decision
    /// 0722); their stereo and coverage forms are warm-up's (`warm.rs`). The shaders compile
    /// on warm-up's threads (decision 0904) and are kept in name order. A shader that does
    /// not compile is reported where it is drawn, as before.
    pub(super) fn warm_game_sources(&mut self, frame: &FrameData) {
        // A loading frame's step builds them one unit at a time instead (decision 0919).
        if self.step.is_some() {
            return;
        }
        let store = &frame.game_shaders;
        let seen = self
            .warm
            .game_built
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, store));
        if seen || store.is_empty() {
            return;
        }
        // A reference count: the store this look built.
        self.warm.game_built = Some(Arc::clone(store));
        if self.game.is_none() {
            self.game = Some(GameShading::new(self));
        }
        // In name order: what is new or changed, with what it compiles from.
        let mut todo = Vec::new();
        for name in store.keys() {
            // A source that cannot be had is reported by the frame that draws it.
            let Ok(Some(source)) = self.game_shader_wanted(name, frame) else {
                continue;
            };
            let stamp = shader_lib::stamp(&source, store);
            // What an earlier step began goes on when it is of the same source.
            let begun = self
                .game
                .as_mut()
                .and_then(|g| g.building.remove(name))
                .filter(|(src, st, _)| **src == *source && *st == stamp)
                .and_then(|(.., steps)| steps);
            let steps = match begun {
                Some(steps) => Ok(steps),
                None => self.plan_game_shader(&source, store).map(Box::new),
            };
            todo.push((name, source, stamp, Mutex::new(steps)));
        }
        if todo.is_empty() {
            return;
        }
        let (device, pipes) = (&self.shared.device, &self.shared.pipes);
        // Each item is locked once, by the worker that took it: the lock only lends the steps
        // out mutably.
        super::warm::build_all(&todo, self.warm_workers(), &self.warm.progress, |(.., steps)| {
            if let Ok(steps) = steps.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
                while !steps.done() {
                    steps.step(device, pipes);
                }
            }
        });
        let Some(game) = self.game.as_mut() else {
            return;
        };
        for (name, source, stamp, steps) in todo {
            let steps = steps.into_inner().unwrap_or_else(PoisonError::into_inner);
            let built = steps.and_then(|s| s.finish(&self.shared));
            game.replace_shader(name, source, built, stamp);
        }
    }

    /// Builds every game shader stored in `GameShaders` that is not built yet, with the forms
    /// the renderer's targets need: the one-pass stereo forms while `stereo`, the coverage
    /// forms for the targets in `coverage` ([final, HDR]). So a shader first drawn in play
    /// compiles nothing then (decision 0722). A shader that does not compile is reported
    /// where it is drawn, as before.
    pub(super) fn warm_game_shaders(&mut self, frame: &FrameData, stereo: bool, coverage: [bool; 2]) -> bool {
        if frame.game_shaders.is_empty() {
            return true;
        }
        if self.game.is_none() {
            self.game = Some(GameShading::new(self));
        }
        // A loading frame's step may leave some for later (decision 0919): false then.
        let mut complete = true;
        for name in frame.game_shaders.keys() {
            // An error is kept with the shader and reported by the frame that draws it.
            if let Ok(false) = self.ensure_game_shader(name, frame) {
                complete = false;
            }
        }
        // The forms not made yet, in name order, each a step's unit.
        let mut forms: Vec<(String, Form)> = Vec::new();
        if let Some(game) = self.game.as_ref() {
            for (name, (_, built, _)) in &game.shaders {
                let Ok(shader) = built.as_ref() else { continue };
                for form in shader.forms_left(stereo, coverage) {
                    forms.push((name.clone(), form)); // a short name per form left
                }
            }
        }
        for (name, form) in forms {
            if self.step_spent() {
                complete = false;
                break;
            }
            let shader = self
                .game
                .as_ref()
                .and_then(|g| g.shaders.get(&name))
                .and_then(|(_, b, _)| b.as_ref().ok());
            if let Some(shader) = shader {
                shader.make_form(form);
            }
        }
        complete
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

    /// The source to build shader `name` from when it is not built from its current source
    /// yet, `None` when it is.
    fn game_shader_wanted(&self, name: &str, frame: &FrameData) -> Result<Option<Arc<str>>, String> {
        let cached = self.game.as_ref().and_then(|g| g.shaders.get(name));
        let stored = &frame.game_shaders;
        // Stored sources are compared every frame (a pointer check, rarely a text compare);
        // a file is read once. Either way, a changed `game:` snippet rebuilds (decision 0751).
        match (cached, stored.get(name)) {
            (Some((old, _, stamp)), Some(src))
                if (Arc::ptr_eq(old, src) || **old == **src) && stamp_is_current(stamp, stored) =>
            {
                Ok(None)
            }
            (Some((_, _, stamp)), None) if name.ends_with(".wgsl") && stamp_is_current(stamp, stored) => {
                Ok(None)
            }
            // The file as read before; only a snippet it includes changed. A reference count.
            (Some((old, _, _)), None) if name.ends_with(".wgsl") => Ok(Some(Arc::clone(old))),
            _ => self.shader_source(name, frame).map(Some),
        }
    }

    /// Builds shader `name` if it is new or changed: `Ok(true)` once it is built, `Ok(false)`
    /// while a loading frame's step left some of it for later (decision 0919).
    fn ensure_game_shader(&mut self, name: &str, frame: &FrameData) -> Result<bool, String> {
        if let Some(source) = self.game_shader_wanted(name, frame)? {
            let stored = &frame.game_shaders;
            let stamp = shader_lib::stamp(&source, stored);
            // A build an earlier step began goes on when it is of the same source.
            let begun = self
                .game
                .as_mut()
                .and_then(|g| g.building.remove(name))
                .filter(|(src, st, _)| (Arc::ptr_eq(src, &source) || **src == *source) && *st == stamp);
            let mut steps = match begun {
                // On the loading worker: it comes back in a later step (a prepare outside a
                // step waited for it at its start).
                Some((src, st, None)) => {
                    if let Some(g) = self.game.as_mut() {
                        g.building.insert(name.to_string(), (src, st, None));
                    }
                    self.step_wait();
                    return Ok(false);
                }
                Some((_, _, Some(steps))) => Ok(steps),
                None => self.plan_game_shader(&source, stored).map(Box::new),
            };
            let room = self
                .game
                .as_ref()
                .is_some_and(|g| g.building.len() < MAX_BUILDING);
            if let Ok(s) = steps.as_mut() {
                while !s.done() {
                    if !room || !self.step_spent_or_ahead() {
                        s.step(&self.shared.device, &self.shared.pipes);
                        continue;
                    }
                    break;
                }
            }
            match steps {
                Ok(s) if !s.done() => {
                    self.shader_later(name, source, stamp, s);
                    return Ok(false);
                }
                steps => {
                    let built = steps.and_then(|s| s.finish(&self.shared));
                    if let Some(game) = self.game.as_mut() {
                        game.replace_shader(name, source, built, stamp);
                    }
                }
            }
        }
        match self.game.as_ref().and_then(|g| g.shaders.get(name)) {
            Some((_, Ok(_), _)) => Ok(true),
            Some((_, Err(msg), _)) => Err(msg.clone()),
            None => Err(format!("no game shader named `{name}`")),
        }
    }

    /// During a step, whether the next module or pipeline of a game shader waits: true when
    /// the loading worker takes it (it is handed over by `shader_later`) or the budget is spent.
    fn step_spent_or_ahead(&mut self) -> bool {
        if self.ahead_usable() {
            return true;
        }
        self.step_spent()
    }

    /// Keeps a shader whose build goes on in a later step: handed to the loading worker for its
    /// next module or pipeline when the worker is free, else kept here (decision 0919).
    fn shader_later(&mut self, name: &str, source: Arc<str>, stamp: Stamp, steps: Box<ShaderSteps>) {
        let job = super::ahead::Job::Shader {
            name: name.to_string(),
            source: Arc::clone(&source), // a reference count, for the entry kept here
            stamp: stamp.clone(),        // empty unless the source includes snippets
            steps,
            device: self.shared.device.clone(), // a handle
            pipes: self.shared.pipes.clone(),   // a handle and the shared counters
        };
        let kept = match self.hand_off(job) {
            Ok(()) => None,
            Err(super::ahead::Job::Shader { steps, .. }) => {
                self.step_wait();
                Some(steps)
            }
            // Never another kind: the job comes back as it went. Planned again next look.
            Err(_) => return,
        };
        if let Some(g) = self.game.as_mut() {
            g.building.insert(name.to_string(), (source, stamp, kept));
        }
    }

    /// A shader's step back from the loading worker: kept for the next look.
    pub(super) fn shader_back(
        &mut self,
        name: String,
        source: Arc<str>,
        stamp: Stamp,
        steps: Box<ShaderSteps>,
    ) {
        if let Some(g) = self.game.as_mut() {
            g.building.insert(name, (source, stamp, Some(steps)));
        }
    }

    /// `stored` is the frame's `GameShaders`, for `// @include game:` snippets. Builds the
    /// whole shader now: every step of [`ShaderSteps`] in turn.
    pub(super) fn build_game_shader(
        &mut self,
        source: &str,
        stored: &BTreeMap<String, Arc<str>>,
    ) -> Result<GameShaderGpu, String> {
        let mut steps = self.plan_game_shader(source, stored)?;
        while !steps.done() {
            steps.step(&self.shared.device, &self.shared.pipes);
        }
        steps.finish(&self.shared)
    }

    /// What building `source` takes, made on this thread (options, the composed source, the
    /// layouts); the module and pipelines are made by [`ShaderSteps::step`].
    fn plan_game_shader(
        &mut self,
        source: &str,
        stored: &BTreeMap<String, Arc<str>>,
    ) -> Result<ShaderSteps, String> {
        let options = ShaderOptions::parse(source)?;
        let included = shader_lib::resolve(source, stored, &self.base_dir)?;
        let (wgsl, line, block_line) = compose(source, &included.block, &options)?;
        let shared = &self.shared;
        let game = self.game.as_mut().ok_or(NOT_SET_UP)?;
        let key = layout_key(&options);
        let l = game.layouts(shared, key);
        // Handles (reference counted): the layouts stay with the shading.
        let (lit, skinned_lit, shadow, cut) = (
            l.lit.clone(),
            l.skinned_lit.clone(),
            l.shadow.clone(),
            l.cut_shadow.clone(),
        );
        // Only devices that can draw both eyes in one pass keep what the stereo form needs
        // (decision 0710). A shader that reads the scene's depth reads both eyes' copy in its
        // stereo form.
        let stereo_layout = if shared.multiview && options.scene_depth {
            game.layouts(shared, key | SCENE_DEPTH_EYES_KEY).lit.clone() // a handle
        } else {
            lit.clone() // a handle
        };
        let skinned_wgsl = crate::skinning::skinned_game_source(&wgsl);
        Ok(ShaderSteps {
            options,
            blend: blend_state(options.blend),
            samples: self.sample_count,
            format: self.color_format,
            wgsl,
            skinned_wgsl,
            included,
            lines: (line, block_line),
            layouts: [lit, skinned_lit, shadow, cut],
            stereo_layout,
            next: Step::Module,
            module: None,
            lit: Vec::new(),
            shadow: None,
            cut_shadow: None,
            skinned_module: None,
            skinned: Vec::new(),
            error: None,
        })
    }

    /// Makes the group of material `m` (hash `hash`, not made yet) and returns its id.
    fn make_game_group(&mut self, hash: u64, m: &ShaderMaterial, now: u64) -> Result<u64, String> {
        for t in m.textures.iter().take(MAX_SHADER_TEXTURES) {
            if !self.game.as_ref().is_some_and(|g| g.textures.contains_key(t)) {
                let image = match self.game_image_tex(t) {
                    Some(found) => found,
                    None => super::images::load_for_texture(t, &self.base_dir).map(|img| {
                        super::game_image::SlotImage {
                            flat: Some(super::create_texture_view(
                                &self.shared.device,
                                &self.shared.queue,
                                &img,
                            )),
                            array: None,
                            filterable: true,
                        }
                    }),
                };
                if let Some(g) = self.game.as_mut() {
                    g.textures.insert(t.clone(), image);
                }
            }
        }
        let game = self.game.as_mut().ok_or(NOT_SET_UP)?;
        // The shader compiled (the caller checked): its slots say which view each image needs.
        let options = match game.shaders.get(&m.shader) {
            Some((_, Ok(gpu), _)) => gpu.options,
            _ => return Err(format!("game shader `{}` is not built", m.shader)),
        };
        if m.textures.len() > options.texture_slots() {
            return Err(format!(
                "game shader `{}` reads the scene's depth in place of tex3: give at most {} textures",
                m.shader,
                options.texture_slots()
            ));
        }
        if options.scene_depth && game.far_depth.is_none() {
            game.far_depth = Some(far_depth_view(&self.shared));
        }
        let mut views = Vec::with_capacity(MAX_SHADER_TEXTURES);
        for k in 0..MAX_SHADER_TEXTURES {
            let (data, layers) = (options.data[k], options.layers[k]);
            let Some(t) = m.textures.get(k) else {
                views.push(if layers { &game.white_array } else { &game.white });
                continue;
            };
            let image = match &game.textures[t] {
                Ok(image) => image,
                Err(msg) => return Err(format!("texture {t}: {msg}")),
            };
            views.push(slot_view(image, k, data, layers).map_err(|msg| format!("texture {t}: {msg}"))?);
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
        let layout = &game
            .layouts
            .get(&layout_key(&options))
            .ok_or("the shader's layout was not made (an engine bug)")?
            .game;
        let entries = [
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
        ];
        let mut entries = entries.to_vec();
        if let (true, Some(far)) = (options.scene_depth, &game.far_depth) {
            entries.retain(|e| e.binding != 4);
            entries.push(tex(SCENE_DEPTH_BINDING, far));
        }
        let group = self.shared.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("game shader material"),
            layout,
            entries: &entries,
        });
        // Kept to make the skinned groups of a frame (decision 0185); views are reference
        // counted handles.
        let views = views.into_iter().cloned().collect();
        let id = game.next_id;
        game.next_id += 1;
        let material = Material {
            id,
            shader: m.shader.clone(),
            params: m
                .params
                .iter()
                .take(MAX_SHADER_PARAMS)
                .map(|p| p.to_bits())
                .collect(),
            textures: m.textures.iter().take(MAX_SHADER_TEXTURES).cloned().collect(),
            group,
            uniform,
            views,
            used: now,
        };
        game.materials.entry(hash).or_default().push(material);
        Ok(id)
    }
}

/// The view of `image` that slot `k` binds (decision 0596), or why it cannot: a layered image
/// needs a `layers` slot, and 32-bit numbers a `data` slot (no filtering sampler reads them).
fn slot_view(
    image: &super::game_image::SlotImage,
    k: usize,
    data: bool,
    layers: bool,
) -> Result<&wgpu::TextureView, String> {
    if !data && !image.filterable {
        return Err(format!(
            "it holds 32-bit numbers: declare `// @texture tex{k} data` and read it with textureLoad"
        ));
    }
    let view = if layers {
        image.array.as_ref()
    } else {
        image.flat.as_ref()
    };
    view.ok_or_else(|| {
        if layers {
            format!("an image file has one layer: tex{k} is declared `layers`, so bind a game image")
        } else {
            format!("it has several layers: declare `// @texture tex{k} layers`")
        }
    })
}

/// A white pixel as a 2D image and as a one-layer array (empty slots).
fn white_views(shared: &super::shared::Shared) -> (wgpu::TextureView, wgpu::TextureView) {
    let texture = shared.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("game shader white"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    shared.queue.write_texture(
        texture.as_image_copy(),
        &[255; 4],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    let view = |dimension| {
        texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(dimension),
            ..Default::default()
        })
    };
    (
        view(wgpu::TextureViewDimension::D2),
        view(wgpu::TextureViewDimension::D2Array),
    )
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

/// One texel of depth at the far plane: `scene_gap` reads "nothing behind" from it.
fn far_depth_view(shared: &super::shared::Shared) -> wgpu::TextureView {
    let texture = shared.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("game shader far depth"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: super::DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    // Depth images cannot be written from the CPU everywhere (WebGPU): a pass clears it.
    let mut encoder = shared
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("far depth"),
        });
    drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("far depth"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    }));
    shared.queue.submit([encoder.finish()]);
    view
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

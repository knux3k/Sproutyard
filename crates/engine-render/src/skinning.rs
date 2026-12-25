//! GPU skinning and morph targets (blend shapes) for animated glTF models.
//!
//! Deformed mesh parts (skinned, or with morph targets) are drawn instanced like static
//! ones: one draw per (model, part, material source), whatever the number of characters.
//! Each instance carries where its joint palette and its morph weights start; all palettes
//! and weights of a frame live in two storage buffers (group 3), built once per frame and
//! shared by every view. A palette entry is the pose's model-space node matrix times the
//! joint's inverse bind matrix, so the vertex shader only blends four matrices per vertex.
//! Morph target deltas live in one storage buffer per part. A part with morph targets but no
//! skin gets a one-entry palette (its node's matrix). The fragment stage is the PBR
//! shader's, unchanged.

use crate::assets::Part;
use crate::extract::FrameData;
use crate::renderer::variants::VariantPipelines;
use crate::renderer::{GpuModel, GpuPart, InstanceData};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use std::collections::BTreeMap;
use std::num::NonZeroU64;
use wgpu::util::DeviceExt;

/// Per-vertex skin attributes (vertex buffer slot 2).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct SkinVertex {
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}

/// Per-instance data of a deformed draw (vertex buffer slot 1): the static instance data
/// plus (first palette entry, first morph weight, morph target count, vertex count).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct SkinnedInstance {
    pub inst: InstanceData,
    pub deform: [u32; 4],
}

/// A skin as the renderer needs it: joint node indices and inverse bind matrices.
pub(crate) struct GpuSkin {
    pub joints: Vec<usize>,
    pub inverse_bind: Vec<Mat4>,
}

/// GPU data of a part the vertex shader deforms.
pub(crate) struct Deform {
    /// Skin index in the model, or `None` for a morph-only part.
    pub skin: Option<usize>,
    pub skin_vertices: wgpu::Buffer,
    /// Morph deltas (position then normal, per vertex, per target) and the target count.
    pub morph: Option<(wgpu::Buffer, u32)>,
    pub vertex_count: u32,
}

impl Deform {
    /// Uploads skin and morph data of `part`; `None` for a part drawn by the static path.
    pub fn upload(device: &wgpu::Device, part: &Part, skins: usize) -> Option<Self> {
        let n = part.mesh.positions.len();
        let skin = part.skin.filter(|&s| s < skins && part.mesh.joints.len() == n);
        let targets: Vec<&crate::assets::MorphTarget> = part
            .mesh
            .morph_targets
            .iter()
            .filter(|t| t.positions.len() == n)
            .collect();
        if skin.is_none() && targets.is_empty() {
            return None;
        }
        let skin_vertices: Vec<SkinVertex> = (0..n)
            .map(|i| match skin {
                Some(_) => SkinVertex {
                    joints: part.mesh.joints[i],
                    weights: part.mesh.weights[i],
                },
                None => SkinVertex {
                    joints: [0; 4],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
            })
            .collect();
        let skin_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin vertices"),
            contents: bytemuck::cast_slice(&skin_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let morph = (!targets.is_empty()).then(|| {
            let mut deltas: Vec<[f32; 4]> = Vec::with_capacity(targets.len() * n * 2);
            for t in &targets {
                for v in 0..n {
                    let p = t.positions[v];
                    let q = t.normals.get(v).copied().unwrap_or([0.0; 3]);
                    deltas.push([p[0], p[1], p[2], 0.0]);
                    deltas.push([q[0], q[1], q[2], 0.0]);
                }
            }
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("morph deltas"),
                contents: bytemuck::cast_slice(&deltas),
                usage: wgpu::BufferUsages::STORAGE,
            });
            (buffer, targets.len() as u32)
        });
        Some(Self {
            skin,
            skin_vertices,
            morph,
            vertex_count: n as u32,
        })
    }
}

impl Deform {
    /// Skin data of a game mesh (decision 0185); `None` for a rigid one.
    pub fn for_game_mesh(device: &wgpu::Device, mesh: &engine_core::mesh::GameMesh) -> Option<Self> {
        let n = mesh.positions.len();
        if mesh.joints.len() != n || mesh.weights.len() != n || n == 0 {
            return None;
        }
        let skin_vertices: Vec<SkinVertex> = mesh
            .joints
            .iter()
            .zip(&mesh.weights)
            .map(|(&joints, &weights)| SkinVertex { joints, weights })
            .collect();
        let skin_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("game mesh skin vertices"),
            contents: bytemuck::cast_slice(&skin_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        Some(Self {
            skin: Some(0),
            skin_vertices,
            morph: None,
            vertex_count: n as u32,
        })
    }
}

pub(crate) struct SkinnedCall<'a> {
    pub part: &'a GpuPart,
    pub material: &'a wgpu::BindGroup,
    /// Pipeline variant of the material (decision 0280).
    pub look: crate::renderer::variants::Look,
    pub instances: std::ops::Range<u32>,
    /// Game shader material slot (decision 0185), as in `MeshDraw::shader`; drawn with the
    /// standard skinned shader while that shader cannot draw.
    pub game: Option<u32>,
    /// Render layers of its instances (decision 0414), as `DrawCall::layers`.
    pub layers: u32,
}

pub(crate) struct Skinning {
    /// Lit pipelines per material variant (decision 0280), final and floating-point target
    /// (bloom, decision 0064).
    pub lit: VariantPipelines,
    /// Depth-only pass from the shadow-casting light (decision 0063).
    pub shadow_pipeline: wgpu::RenderPipeline,
    pub layout: wgpu::BindGroupLayout,
    palettes: wgpu::Buffer,
    weights: wgpu::Buffer,
    /// Stand-in delta buffer for parts without morph targets.
    no_deltas: wgpu::Buffer,
    /// Bind group for parts without morph targets (rebuilt when the frame buffers grow).
    plain: wgpu::BindGroup,
    pub instances: Option<wgpu::Buffer>,
}

const MAT_SIZE: u64 = 64;

fn storage(binding: u32, min: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(min),
        },
        count: None,
    }
}

fn storage_buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(crate) const INSTANCE_ATTRS: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
    3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
    7 => Float32x4, 8 => Float32x4, 12 => Float32x4, 9 => Uint32x4
];
pub(crate) const SKIN_ATTRS: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![10 => Uint16x4, 11 => Float32x4];

/// The skinned shader: a PBR shader source (plain, or the ray tracing variant) with the
/// deforming vertex stage appended.
pub(crate) fn skinned_source(pbr: &str) -> String {
    [
        pbr,
        include_str!("shaders/skinned.wgsl"),
        include_str!("shaders/skin_core.wgsl"),
    ]
    .join("\n")
}

/// A skinned game shader (decision 0185): a composed game shader with the deforming vertex
/// stage `vs_skinned_hooked` appended, its skin buffers at group 3 bindings 6 to 8.
pub(crate) fn skinned_game_source(composed: &str) -> String {
    [
        composed,
        include_str!("shaders/skin_core.wgsl"),
        include_str!("shaders/skinned_game.wgsl"),
    ]
    .join("\n")
}

/// A depth-only skinned pipeline (groups view and deform) from vertex entry `entry`:
/// shadow maps, or the depth prepass of ray-traced frames (decision 0093).
pub(crate) fn depth_pipeline(
    pipes: &crate::pipeline_maker::PipelineMaker,
    shader: &wgpu::ShaderModule,
    [view, deform]: [&wgpu::BindGroupLayout; 2],
    entry: &str,
    depth: wgpu::DepthStencilState,
    multisample: wgpu::MultisampleState,
    (mesh_stride, cull_mode, color): (u64, Option<wgpu::Face>, Option<wgpu::TextureFormat>),
) -> wgpu::RenderPipeline {
    depth_pipeline_in(
        pipes,
        shader,
        [view, deform],
        entry,
        depth,
        multisample,
        (mesh_stride, cull_mode, color),
        None,
    )
}

/// [`depth_pipeline`] into `mask`'s layers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn depth_pipeline_in(
    pipes: &crate::pipeline_maker::PipelineMaker,
    shader: &wgpu::ShaderModule,
    [view, deform]: [&wgpu::BindGroupLayout; 2],
    entry: &str,
    depth: wgpu::DepthStencilState,
    multisample: wgpu::MultisampleState,
    (mesh_stride, cull_mode, color): (u64, Option<wgpu::Face>, Option<wgpu::TextureFormat>),
    // `Some` draws both eyes at once (single-pass stereo, decision 0285).
    mask: Option<std::num::NonZeroU32>,
) -> wgpu::RenderPipeline {
    let device = &pipes.device;
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("pbr skinned depth"),
        bind_group_layouts: &[Some(view), None, None, Some(deform)],
        immediate_size: 0,
    });
    let mesh_attrs = crate::renderer::MESH_ATTRS;
    let targets = crate::renderer::depth_targets(color);
    pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("pbr skinned depth"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: mesh_stride,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &mesh_attrs,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<SkinnedInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &INSTANCE_ATTRS,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<SkinVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &SKIN_ATTRS,
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(depth),
        multisample,
        fragment: color.map(|_| crate::renderer::depth_fragment(shader, &targets)),
        multiview_mask: mask,
        cache: None,
    })
}

/// Lit skinned pipelines into the final and the floating-point target, from `shader` (made
/// with [`skinned_source`]) and groups view, lights, material, deform.
pub(crate) fn lit_pipelines(
    pipes: &crate::pipeline_maker::PipelineMaker,
    (shader, source): (&wgpu::ShaderModule, &str),
    groups: [&wgpu::BindGroupLayout; 4],
    color_format: wgpu::TextureFormat,
    depth: wgpu::DepthStencilState,
    multisample: wgpu::MultisampleState,
    mesh_stride: u64,
) -> VariantPipelines {
    let device = &pipes.device;
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("pbr skinned"),
        bind_group_layouts: &[Some(groups[0]), Some(groups[1]), Some(groups[2]), Some(groups[3])],
        immediate_size: 0,
    });
    // The lazy builder keeps its own maker handle (a shared counter, not a copy of state).
    let (dev, plain) = (pipes.clone(), shader.clone());
    let formats = [color_format, crate::post::HDR_FORMAT, color_format];
    let stereo = crate::renderer::multiview::LazyModule::new(source, "pbr skinned (stereo)");
    VariantPipelines::new(Box::new(move |variant, target| {
        let (cull_mode, blend, depth) = crate::renderer::variants::state(variant, &depth);
        let (fragment_entry, multisample) = crate::renderer::variants::fragment(variant, multisample);
        let module = if target == crate::renderer::variants::STEREO {
            stereo.get(&dev.device)
        } else {
            &plain
        };
        let mesh_attrs = crate::renderer::MESH_ATTRS;
        dev.render(&wgpu::RenderPipelineDescriptor {
            label: Some("pbr skinned"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_skinned"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: mesh_stride,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &mesh_attrs,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<SkinnedInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &INSTANCE_ATTRS,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<SkinVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &SKIN_ATTRS,
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode,
                ..Default::default()
            },
            depth_stencil: Some(depth),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: formats[target],
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: crate::renderer::multiview::mask(target),
            cache: None,
        })
    }))
}

impl Skinning {
    /// The deforming pipeline: the PBR shader with `vs_skinned` as vertex entry point.
    pub fn new(
        pipes: &crate::pipeline_maker::PipelineMaker,
        groups: [&wgpu::BindGroupLayout; 3],
        color_format: wgpu::TextureFormat,
        depth: wgpu::DepthStencilState,
        multisample: wgpu::MultisampleState,
        mesh_stride: u64,
    ) -> Self {
        let device = &pipes.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("deform"),
            entries: &[storage(0, MAT_SIZE), storage(1, 4), storage(2, 16)],
        });
        let source = skinned_source(include_str!("shaders/pbr.wgsl"));
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pbr skinned"),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        let lit = lit_pipelines(
            pipes,
            (&shader, &source),
            [groups[0], groups[1], groups[2], &layout],
            color_format,
            depth,
            multisample,
            mesh_stride,
        );
        let shadow_pipeline = depth_pipeline(
            pipes,
            &shader,
            [groups[0], &layout],
            "vs_skinned_shadow",
            crate::renderer::shadow_depth_state(),
            wgpu::MultisampleState::default(),
            (mesh_stride, None, None), // both faces cast shadows
        );
        let palettes = storage_buffer(device, "joint palettes", 64 * MAT_SIZE);
        let weights = storage_buffer(device, "morph weights", 256);
        let no_deltas = storage_buffer(device, "no morph deltas", 16);
        let plain = Self::bind(device, &layout, &palettes, &weights, &no_deltas);
        Self {
            lit,
            shadow_pipeline,
            layout,
            palettes,
            weights,
            no_deltas,
            plain,
            instances: None,
        }
    }

    fn bind(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        palettes: &wgpu::Buffer,
        weights: &wgpu::Buffer,
        deltas: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }
        }
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("deform"),
            layout,
            entries: &[entry(0, palettes), entry(1, weights), entry(2, deltas)],
        })
    }

    /// The palette, morph weight and morph delta buffers `call` reads this frame (bound at
    /// group 3 bindings 6 to 8 by skinned game shaders, decision 0185).
    pub fn buffers<'b>(&'b self, call: &'b SkinnedCall) -> [&'b wgpu::Buffer; 3] {
        let deltas = match call.part.deform.as_ref().and_then(|d| d.morph.as_ref()) {
            Some((deltas, _)) => deltas,
            None => &self.no_deltas,
        };
        [&self.palettes, &self.weights, deltas]
    }

    /// Uploads this frame's palettes, morph weights and instances (growing buffers when
    /// needed) and returns the group-3 bind group of each call.
    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        palettes: &[[[f32; 4]; 4]],
        weights: &[f32],
        instances: &[SkinnedInstance],
        calls: &[SkinnedCall],
    ) -> Vec<wgpu::BindGroup> {
        if instances.is_empty() {
            return Vec::new();
        }
        let mut grown = false;
        let p_bytes = palettes.len() as u64 * MAT_SIZE;
        if self.palettes.size() < p_bytes {
            self.palettes = storage_buffer(device, "joint palettes", p_bytes.next_power_of_two());
            grown = true;
        }
        let w_bytes = weights.len() as u64 * 4;
        if self.weights.size() < w_bytes {
            self.weights = storage_buffer(device, "morph weights", w_bytes.next_power_of_two());
            grown = true;
        }
        if grown {
            self.plain = Self::bind(
                device,
                &self.layout,
                &self.palettes,
                &self.weights,
                &self.no_deltas,
            );
        }
        if !palettes.is_empty() {
            queue.write_buffer(&self.palettes, 0, bytemuck::cast_slice(palettes));
        }
        if !weights.is_empty() {
            queue.write_buffer(&self.weights, 0, bytemuck::cast_slice(weights));
        }
        crate::renderer::write_growable(
            device,
            queue,
            &mut self.instances,
            instances,
            wgpu::BufferUsages::VERTEX,
        );
        calls
            .iter()
            .map(|c| match c.part.deform.as_ref().and_then(|d| d.morph.as_ref()) {
                Some((deltas, _)) => Self::bind(device, &self.layout, &self.palettes, &self.weights, deltas),
                None => self.plain.clone(),
            })
            .collect()
    }
}

/// One frame of deformed draws.
pub(crate) struct Built<'a> {
    pub palettes: Vec<[[f32; 4]; 4]>,
    pub morph_weights: Vec<f32>,
    pub instances: Vec<SkinnedInstance>,
    pub calls: Vec<SkinnedCall<'a>>,
}

/// Builds this frame's joint palettes, morph weights, deformed instances (grouped by model,
/// part and material source, in key order, entities in id order within a group) and draw
/// calls.
pub(crate) fn build<'a>(
    frame: &FrameData,
    models: &'a BTreeMap<String, Result<GpuModel, String>>,
    plain_material: &'a wgpu::BindGroup,
) -> Built<'a> {
    let mut palettes: Vec<[[f32; 4]; 4]> = Vec::new();
    let mut morph_weights: Vec<f32> = Vec::new();
    // The layers last (decision 0414), so a frame without `RenderLayers` keeps its order.
    type GroupKey<'k> = (
        &'k str,
        usize,
        bool,
        crate::renderer::variants::Look,
        Option<u32>,
        u32,
    );
    let mut groups: BTreeMap<GroupKey<'_>, Vec<SkinnedInstance>> = BTreeMap::new();
    // The last name looked up and its model, when that model has deforming parts: draws of
    // one model share one name and mostly come together, so most draws skip the lookup, and
    // the draws of models without such parts stop here (decision 0416).
    let mut last: Option<(&str, Option<&GpuModel>)> = None;
    for draw in &frame.meshes {
        let found = match last {
            Some((name, found)) if std::ptr::eq(name, &*draw.asset) => found,
            _ => {
                let found = match models.get(&*draw.asset) {
                    Some(Ok(m)) if m.parts.iter().any(|p| p.deform.is_some()) => Some(m),
                    _ => None,
                };
                last = Some((&*draw.asset, found));
                found
            }
        };
        let Some(model) = found else {
            continue;
        };
        let node_matrix = |node: usize| {
            draw.pose
                .as_ref()
                .and_then(|pose| pose.nodes.get(node).map(Mat4::from_cols_array))
                .or_else(|| model.rest.get(node).copied())
                .unwrap_or(Mat4::IDENTITY)
        };
        // One palette per skin this draw uses, in skin order.
        let mut base_of: Vec<Option<u32>> = vec![None; model.skins.len()];
        for (p, part) in model.parts.iter().enumerate() {
            let Some(deform) = &part.deform else {
                continue;
            };
            let base = match deform.skin {
                Some(s) => match base_of[s] {
                    Some(b) => b,
                    None => {
                        let b = palettes.len() as u32;
                        let skin = &model.skins[s];
                        for (j, &node) in skin.joints.iter().enumerate() {
                            palettes.push((node_matrix(node) * skin.inverse_bind[j]).to_cols_array_2d());
                        }
                        base_of[s] = Some(b);
                        b
                    }
                },
                None => {
                    // Morph-only part: one palette entry, its node's matrix.
                    let b = palettes.len() as u32;
                    let m = part.node.map_or(part.transform, node_matrix);
                    palettes.push(m.to_cols_array_2d());
                    b
                }
            };
            let (weight_base, count) = match (&deform.morph, part.node) {
                (Some((_, targets)), Some(node)) => {
                    let w = draw
                        .pose
                        .as_ref()
                        .and_then(|pose| pose.morph_weights.get(node))
                        .or_else(|| model.rest_morph.get(node));
                    let b = morph_weights.len() as u32;
                    for t in 0..*targets as usize {
                        morph_weights.push(w.and_then(|w| w.get(t)).copied().unwrap_or(0.0));
                    }
                    (b, *targets)
                }
                _ => (0, 0),
            };
            let (base_color, mut params) =
                crate::renderer::instance_material(model, part, draw.material, draw.tint);
            params[3] += crate::renderer::decal_bit(frame, draw.entity);
            let look = crate::renderer::part_look(model, part, draw.material.as_ref(), draw.tint);
            groups
                .entry((
                    &*draw.asset,
                    p,
                    draw.material.is_some(),
                    look,
                    draw.shader,
                    draw.layers,
                ))
                .or_default()
                .push(SkinnedInstance {
                    inst: InstanceData {
                        model: draw.world.to_cols_array_2d(),
                        base_color,
                        params,
                        emissive: draw.emissive.extend(0.0).to_array(),
                    },
                    deform: [base, weight_base, count, deform.vertex_count],
                });
        }
    }
    // Bulk draws of skinned game meshes (decision 0185): one palette per copy, given by the
    // hook, in the mesh's model space (inverse bind matrices already applied).
    for (bi, bulk) in frame.bulk.iter().enumerate() {
        let Some(Ok(model)) = models.get(bulk.asset.as_str()) else {
            continue;
        };
        let slot = bulk
            .shader
            .as_ref()
            .map(|_| crate::renderer::game_shader::bulk_slot(frame, bi));
        for (p, part) in model.parts.iter().enumerate() {
            let Some(deform) = &part.deform else {
                continue;
            };
            let joints = deform
                .skin
                .and_then(|s| model.skins.get(s))
                .map_or(1, |s| s.joints.len().max(1));
            let (base_color, params) = crate::renderer::instance_material(model, part, bulk.material, None);
            let look = crate::renderer::part_look(model, part, bulk.material.as_ref(), None);
            let list = groups
                .entry((
                    bulk.asset.as_str(),
                    p,
                    bulk.material.is_some(),
                    look,
                    slot,
                    engine_core::spatial::RenderLayers::MODEL_DEFAULT,
                ))
                .or_default();
            list.reserve(bulk.transforms.len());
            for (i, t) in bulk.transforms.iter().enumerate() {
                let base = palettes.len() as u32;
                let given = bulk.palettes.get(i * joints..(i + 1) * joints);
                for j in 0..joints {
                    palettes.push(match given {
                        Some(g) => affine(&g[j]),
                        None => Mat4::IDENTITY.to_cols_array_2d(),
                    });
                }
                let (emissive, bit) = crate::renderer::copy_value(bulk, i);
                list.push(SkinnedInstance {
                    inst: InstanceData {
                        model: affine(t),
                        base_color,
                        params: [params[0], params[1], params[2], params[3] + bit],
                        emissive,
                    },
                    deform: [base, 0, 0, deform.vertex_count],
                });
            }
        }
    }
    let mut instances = Vec::new();
    let mut calls = Vec::with_capacity(groups.len());
    for ((asset, p, overridden, look, game, layers), list) in groups {
        let Some(Ok(model)) = models.get(asset) else {
            continue;
        };
        let part = &model.parts[p];
        let material = if overridden {
            plain_material
        } else {
            &model.materials[part.material.min(model.materials.len() - 1)].0
        };
        let start = instances.len() as u32;
        instances.extend(list);
        calls.push(SkinnedCall {
            part,
            material,
            look,
            instances: start..instances.len() as u32,
            game,
            layers,
        });
    }
    Built {
        palettes,
        morph_weights,
        instances,
        calls,
    }
}

/// A 12-float affine transform (columns x, y, z, translation) as a 4x4 column matrix.
fn affine(t: &[f32; 12]) -> [[f32; 4]; 4] {
    [
        [t[0], t[1], t[2], 0.0],
        [t[3], t[4], t[5], 0.0],
        [t[6], t[7], t[8], 0.0],
        [t[9], t[10], t[11], 1.0],
    ]
}

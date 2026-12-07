//! Crowds drawn from baked poses (decisions 0465 and 0466).
//!
//! A `CrowdDraw` names a bake file (`anim_bake_crowd`) that names its model. The bake's pose
//! image goes to the GPU once, as one storage buffer per bake; every frame the CPU only writes
//! one instance per copy (its transform, tint, the pose image frames it shows and how to blend
//! them), which every mesh part draws, plus one small uniform per part (its material and first
//! slot, at a dynamic offset), and the vertex stage (`shaders/crowd.wgsl`) reads and blends the
//! joint matrices. Copies are sorted by distance from the camera into three levels: near (full
//! mesh, two clips), mid (reduced mesh, one clip) and far (a more reduced mesh, one clip). The
//! two reduced meshes are index lists over the model's own vertices, built with the
//! renderer's simplifier when the bake is first drawn.
//!
//! Ownership: `Crowds` (a field of the `Renderer`) owns every buffer here, the bakes by file
//! name and the instance buffer of the frame. Draws borrow the model cache only while they are
//! recorded; a call names its crowd, part and level by index, so nothing is reference counted.
//! Scenes without a `CrowdDraw` never build the pipelines (`Crowds::pass` stays `None`).

use super::models::ModelCache;
use super::{FramePlan, RenderStats, Renderer, codes, variants};
use crate::assets::crowd::CrowdBake;
use crate::extract::{CameraData, FrameData};
use crate::skinning::{SKIN_ATTRS, SkinVertex};
use bytemuck::{Pod, Zeroable};
use engine_core::Diagnostic;
use engine_core::spatial::{
    BulkDrawContext, CrowdCopies, CrowdCopy, CrowdDraw, CrowdDrawHooks, RenderLayers,
};
use std::collections::BTreeMap;
use wgpu::util::DeviceExt;

/// One `CrowdDraw` as this frame draws it: its settings and every copy (the scene's, then
/// those its hooks added).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CrowdFrame {
    pub entity: u64,
    pub bake: String,
    pub near: f32,
    pub mid: f32,
    pub far: f32,
    pub shadows: bool,
    pub copies: Vec<CrowdCopy>,
}

/// Collects every shown `CrowdDraw` in scene-id order, then runs the crowd hooks with the
/// same frame context bulk draws get. Copies a hook gives for an entity without a shown
/// `CrowdDraw` are dropped.
pub(crate) fn extract(
    world: &bevy_ecs::world::World,
    cameras: &[CameraData],
    alpha: f32,
    out: &mut Vec<CrowdFrame>,
) {
    use engine_core::active::Off;
    use engine_core::scene::SceneId;
    use engine_core::spatial::Hidden;
    let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &CrowdDraw)>() else {
        return;
    };
    let hides = world.components().component_id::<Hidden>().is_some();
    let offs = world.components().component_id::<Off>().is_some();
    for (e, id, draw) in q.iter(world) {
        if (hides && world.get::<Hidden>(e).is_some()) || (offs && world.get::<Off>(e).is_some()) {
            continue;
        }
        out.push(CrowdFrame {
            entity: id.0,
            bake: draw.bake.clone(),
            near: draw.near,
            mid: draw.mid,
            far: draw.far,
            shadows: draw.shadows,
            // A scene's own list is short (large crowds come from hooks), so copying it is cheap.
            copies: draw.copies.clone(),
        });
    }
    out.sort_by_key(|c| c.entity);
    let Some(hooks) = world.get_resource::<CrowdDrawHooks>() else {
        return;
    };
    let camera = cameras.first().map(|c| c.world);
    let context = BulkDrawContext {
        alpha,
        eye: camera.map(|m| m.w_axis.truncate().to_array()),
        forward: camera.map(|m| (-m.z_axis.truncate()).normalize_or(glam::Vec3::NEG_Z).to_array()),
    };
    let mut added: Vec<CrowdCopies> = Vec::new();
    for hook in &hooks.0 {
        hook(world, &context, &mut added);
    }
    for batch in added {
        if let Ok(i) = out.binary_search_by_key(&batch.entity, |c| c.entity) {
            if out[i].copies.is_empty() {
                out[i].copies = batch.copies;
            } else {
                out[i].copies.extend_from_slice(&batch.copies);
            }
        }
    }
}

/// One instance: one copy, drawn by every mesh part (matches `CrowdIn` in `crowd.wgsl`).
/// 52 bytes, so 10,000 copies upload about 0.5 MB a frame: the vertex stage builds the
/// transform from position, scale and yaw, so the CPU does no trigonometry per copy.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub(crate) struct CrowdInstance {
    /// Position x, y, z and uniform scale.
    place: [f32; 4],
    /// Yaw in radians, A's frame blend, B's frame blend, B's weight.
    motion: [f32; 4],
    frames: [u32; 4],
    /// Tint as 8-bit unsigned normalized red, green, blue (alpha unused).
    tint: [u8; 4],
}

const CROWD_ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    3 => Float32x4, 4 => Float32x4, 9 => Uint32x4, 7 => Unorm8x4
];

/// What differs per mesh part (matches `CrowdPartU` in `crowd.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct PartUniform {
    base_color: [f32; 4],
    params: [f32; 4],
    slot: [u32; 4],
}

/// Bytes between two parts' uniforms: the dynamic offset alignment every device accepts.
const PART_STRIDE: u64 = 256;

/// Share of a mesh's size the simplifier may move the mid mesh's surface.
const MID_ERROR: f32 = 0.03;
/// The same for the far mesh, seen only small.
const FAR_ERROR: f32 = 0.08;

/// How one mesh part of a crowd model is drawn.
struct CrowdPart {
    /// First pose image slot of the part: its skin's first joint, or its rigid node's slot.
    /// `None`: the bake does not move it (a rigid part on a node the bake left out), not drawn.
    slot: Option<u32>,
    /// Skin attributes of a rigid part (every vertex fully on slot offset 0); skinned parts
    /// use their own from the model cache.
    rigid_skin: Option<wgpu::Buffer>,
    /// Index buffers and counts of the mid and far meshes; `None` draws the full mesh.
    levels: [Option<(wgpu::Buffer, u32)>; 2],
}

/// A bake on the GPU.
struct GpuBake {
    /// The bake's clip table, rate and slots; its pose image is dropped once uploaded.
    bake: CrowdBake,
    /// The model's name in the model cache: the bake file's folder joined with its model.
    model: String,
    /// The pose image and the part uniforms (one `PART_STRIDE` entry per part).
    group: wgpu::BindGroup,
    part_uniforms: wgpu::Buffer,
    parts: Vec<CrowdPart>,
}

/// The pipelines, built on the first frame that has a crowd.
struct CrowdPass {
    layout: wgpu::BindGroupLayout,
    lit: variants::VariantPipelines,
    shadow: wgpu::RenderPipeline,
}

/// What a frame draws: crowd `crowd` of the frame, part `part` of its model, at `level`
/// (0 near, 1 mid, 2 far), instances `instances` (the crowd's copies at that level).
struct CrowdCall {
    crowd: usize,
    part: usize,
    level: usize,
    instances: std::ops::Range<u32>,
    shadow: bool,
}

/// Every crowd's GPU data (a field of the `Renderer`).
#[derive(Default)]
pub(crate) struct Crowds {
    bakes: BTreeMap<String, Result<GpuBake, String>>,
    pass: Option<CrowdPass>,
    instances: Option<wgpu::Buffer>,
    calls: Vec<CrowdCall>,
    /// Bake file of each crowd of the frame (calls name crowds by index).
    frame_bakes: Vec<String>,
    // Scratch kept between frames so a steady crowd allocates nothing.
    built: Vec<CrowdInstance>,
    levels: [Vec<u32>; 3],
    clocks: Vec<ClipClock>,
}

/// The model cache name of a bake's model: `model` seen from the bake file's folder.
fn model_key(bake_file: &str, model: &str) -> String {
    match bake_file.rsplit_once('/') {
        Some((dir, _)) if !dir.is_empty() => format!("{dir}/{model}"),
        _ => model.to_string(),
    }
}

/// Indices of a reduced mesh keeping about `share` of the triangles, or `None` when the part
/// is small, the `lod` feature is off or the simplifier saves under a tenth.
#[cfg(feature = "lod")]
fn reduced(indices: &[u32], positions: &[[f32; 3]], share: f32, error: f32) -> Option<Vec<u32>> {
    if indices.len() / 3 < crate::cull::LOD_MIN_TRIANGLES || positions.is_empty() {
        return None;
    }
    let adapter = meshopt::VertexDataAdapter::new(bytemuck::cast_slice(positions), 12, 0).ok()?;
    let target = ((indices.len() / 3) as f32 * share) as usize * 3;
    let out = meshopt::simplify(
        indices,
        &adapter,
        target,
        error,
        meshopt::SimplifyOptions::None,
        None,
    );
    if out.is_empty() || out.len() * 10 > indices.len() * 9 {
        return None;
    }
    Some(meshopt::optimize_vertex_cache(&out, positions.len()))
}

#[cfg(not(feature = "lod"))]
fn reduced(_: &[u32], _: &[[f32; 3]], _: f32, _: f32) -> Option<Vec<u32>> {
    None
}

impl Crowds {
    /// Reads and uploads a bake and its reduced meshes (once per file); the error a bad file
    /// or a model that does not match it gives.
    fn load(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        file: &str,
        base: &std::path::Path,
    ) -> Result<GpuBake, String> {
        let mut bake = crate::assets::crowd::load_crowd_bake(file, base)?;
        let model = model_key(file, &bake.model);
        let data = crate::assets::load_model(&model, base)?;
        if data.rig.skins.len() != bake.skin_first.len() {
            return Err(format!(
                "`{file}` was baked for {} skins and `{model}` has {}: bake it again with anim_bake_crowd",
                bake.skin_first.len(),
                data.rig.skins.len()
            ));
        }
        let mut parts = Vec::with_capacity(data.parts.len());
        for p in &data.parts {
            let n = p.mesh.positions.len();
            let (slot, rigid_skin) = match p.skin {
                Some(s) => {
                    let first = bake.skin_first[s];
                    let count = data.rig.skins[s].joints.len() as u32;
                    if first + count > bake.joints || p.mesh.joints.len() != n {
                        return Err(format!(
                            "`{file}` does not match the joints of `{model}`: bake it again with anim_bake_crowd"
                        ));
                    }
                    (Some(first), None)
                }
                None => match p.node.and_then(|node| bake.node_slot(node)) {
                    Some(slot) => {
                        let skin = vec![
                            SkinVertex {
                                joints: [0; 4],
                                weights: [1.0, 0.0, 0.0, 0.0],
                            };
                            n
                        ];
                        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("crowd rigid skin"),
                            contents: bytemuck::cast_slice(&skin),
                            usage: wgpu::BufferUsages::VERTEX,
                        });
                        (Some(slot), Some(buffer))
                    }
                    None => (None, None),
                },
            };
            // The same vertex cache order as the model cache's own indices (decision 0301).
            let mut indices = p.mesh.indices.clone();
            crate::cull::cache_order(&mut indices, n);
            let level = |share: f32, error: f32| {
                reduced(&indices, &p.mesh.positions, share, error).map(|ix| {
                    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("crowd level indices"),
                        contents: bytemuck::cast_slice(&ix),
                        usage: wgpu::BufferUsages::INDEX,
                    });
                    (buffer, ix.len() as u32)
                })
            };
            let levels = [level(bake.mid_share, MID_ERROR), level(bake.far_share, FAR_ERROR)];
            parts.push(CrowdPart {
                slot,
                rigid_skin,
                levels,
            });
        }
        let poses = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("crowd pose image"),
            contents: bytemuck::cast_slice(&bake.poses),
            usage: wgpu::BufferUsages::STORAGE,
        });
        // Written each frame the crowd draws (materials come from the model cache's copy).
        let part_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("crowd parts"),
            size: PART_STRIDE * parts.len().max(1) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("crowd pose image"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: poses.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &part_uniforms,
                        offset: 0,
                        size: std::num::NonZeroU64::new(size_of::<PartUniform>() as u64),
                    }),
                },
            ],
        });
        // The GPU has it now; the clip table is all the frames need.
        bake.poses = Vec::new();
        Ok(GpuBake {
            bake,
            model,
            group,
            part_uniforms,
            parts,
        })
    }
}

impl Renderer {
    /// Loads (once) every bake and crowd model `frame` draws; one diagnostic per crowd whose
    /// bake or model failed.
    pub(super) fn ensure_crowds(&mut self, frame: &FrameData, stream: bool) -> Vec<Diagnostic> {
        let mut errors = Vec::new();
        if frame.crowds.is_empty() {
            return errors;
        }
        self.crowd_pass();
        let Some(pass) = self.crowds.pass.as_ref() else {
            return errors;
        };
        for c in &frame.crowds {
            if !self.crowds.bakes.contains_key(&c.bake) {
                let loaded = Crowds::load(&self.shared.device, &pass.layout, &c.bake, &self.base_dir);
                self.crowds.bakes.insert(c.bake.clone(), loaded);
            }
        }
        let models: Vec<String> = frame
            .crowds
            .iter()
            .filter_map(|c| {
                self.crowds
                    .bakes
                    .get(&c.bake)?
                    .as_ref()
                    .ok()
                    .map(|b| b.model.clone())
            })
            .collect();
        for m in models {
            self.ensure_model(&m, stream);
        }
        for c in &frame.crowds {
            let msg = match self.crowds.bakes.get(&c.bake) {
                Some(Err(msg)) => msg.clone(),
                Some(Ok(b)) => match self.models.get(&b.model) {
                    Some(Err(msg)) => msg.clone(),
                    _ => continue,
                },
                None => continue,
            };
            errors.push(
                Diagnostic::error(codes::ASSET, msg)
                    .entity(c.entity)
                    .component("CrowdDraw")
                    .fix("make the bake with anim_bake_crowd and set its path relative to the scene file"),
            );
        }
        errors
    }

    /// Model cache names of the crowds `frame` draws (kept by `trim`).
    pub(super) fn crowd_models<'a>(&'a self, frame: &'a FrameData) -> impl Iterator<Item = &'a str> + 'a {
        frame.crowds.iter().filter_map(|c| {
            self.crowds
                .bakes
                .get(&c.bake)?
                .as_ref()
                .ok()
                .map(|b| b.model.as_str())
        })
    }

    /// Builds the crowd pipelines on first use.
    fn crowd_pass(&mut self) {
        if self.crowds.pass.is_some() {
            return;
        }
        let shared = &self.shared;
        let device = &shared.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("crowd pose image"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(48),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: std::num::NonZeroU64::new(size_of::<PartUniform>() as u64),
                    },
                    count: None,
                },
            ],
        });
        let source = [
            include_str!("../shaders/pbr.wgsl"),
            include_str!("../shaders/crowd.wgsl"),
        ]
        .join("\n");
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("crowd"),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        let multisample = wgpu::MultisampleState {
            count: self.sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        };
        let lit = lit_pipelines(
            &shared.pipes,
            (&shader, &source),
            [
                &shared.view_layout,
                &shared.lights_layout,
                &shared.material_layout,
                &layout,
            ],
            self.color_format,
            multisample,
        );
        let shadow = shadow_pipeline(&shared.pipes, &shader, [&shared.view_layout, &layout]);
        self.crowds.pass = Some(CrowdPass { layout, lit, shadow });
    }

    /// Frees bakes `frame` does not draw (they load again when a later frame needs them).
    pub(super) fn trim_crowds(&mut self, frame: &FrameData) {
        self.crowds
            .bakes
            .retain(|file, _| frame.crowds.iter().any(|c| &c.bake == file));
    }
}

/// Writes this frame's crowd instances: per crowd, copies sorted into levels by distance from
/// the first camera, then per part and level one run of instances.
pub(super) fn prepare(
    crowds: &mut Crowds,
    shared: &super::shared::Shared,
    models: &ModelCache,
    frame: &FrameData,
    stats: &mut RenderStats,
) {
    {
        crowds.calls.clear();
        crowds.built.clear();
        crowds.frame_bakes.clear();
        if frame.crowds.is_empty() {
            return;
        }
        let eye = frame.cameras.first().map(|c| c.world.w_axis.truncate());
        for (ci, c) in frame.crowds.iter().enumerate() {
            crowds.frame_bakes.push(c.bake.clone());
            let Some(Ok(bake)) = crowds.bakes.get(&c.bake) else {
                continue;
            };
            let Some(Ok(model)) = models.get(&bake.model) else {
                continue;
            };
            if model.parts.len() != bake.parts.len() {
                continue; // a reloaded model that no longer matches: drawn again once rebaked
            }
            sort_levels(c, eye, &mut crowds.levels);
            clip_clocks(&bake.bake, frame.time_f64, &mut crowds.clocks);
            let slots = bake.bake.slots();
            // The crowd's copies in level order: near, mid, far.
            let first = crowds.built.len() as u32;
            let mut ranges = [0..0u32, 0..0, 0..0];
            for (level, list) in crowds.levels.iter().enumerate() {
                let start = crowds.built.len() as u32;
                push_copies(
                    &crowds.clocks,
                    slots,
                    c,
                    frame.time_f64,
                    level,
                    list,
                    &mut crowds.built,
                );
                ranges[level] = start..crowds.built.len() as u32;
            }
            if crowds.built.len() as u32 == first {
                continue;
            }
            let mut uniforms = Vec::with_capacity(bake.parts.len() * PART_STRIDE as usize);
            for (pi, (part, cp)) in model.parts.iter().zip(&bake.parts).enumerate() {
                let (base_color, params) = super::instance_material(model, part, None, None);
                let u = PartUniform {
                    base_color,
                    params,
                    slot: [cp.slot.unwrap_or(0), 0, 0, 0],
                };
                uniforms.extend_from_slice(bytemuck::bytes_of(&u));
                uniforms.resize((pi + 1) * PART_STRIDE as usize, 0);
                if cp.slot.is_none() {
                    continue;
                }
                for (level, range) in ranges.iter().enumerate() {
                    let n = range.end - range.start;
                    if n == 0 {
                        continue;
                    }
                    let count = match (level, &cp.levels) {
                        (1, [Some((_, k)), _]) | (2, [_, Some((_, k))]) => *k,
                        _ => part.index_count,
                    };
                    stats.instances += n;
                    stats.triangles += u64::from(count / 3) * u64::from(n);
                    crowds.calls.push(CrowdCall {
                        crowd: ci,
                        part: pi,
                        level,
                        instances: range.clone(),
                        shadow: c.shadows && level < 2,
                    });
                }
            }
            shared.queue.write_buffer(&bake.part_uniforms, 0, &uniforms);
        }
        if !crowds.built.is_empty() {
            super::write_growable(
                &shared.device,
                &shared.queue,
                &mut crowds.instances,
                &crowds.built,
                wgpu::BufferUsages::VERTEX,
            );
        }
    }
}

/// Copy indices of `c` by level: nearer than `near`, nearer than `mid`, nearer than `far`
/// (or any distance when `far` is 0). Without a camera every copy is near.
fn sort_levels(c: &CrowdFrame, eye: Option<glam::Vec3>, levels: &mut [Vec<u32>; 3]) {
    for l in levels.iter_mut() {
        l.clear();
    }
    let near2 = c.near * c.near;
    let mid2 = c.mid * c.mid;
    let far2 = if c.far > 0.0 { c.far * c.far } else { f32::INFINITY };
    for (i, copy) in c.copies.iter().enumerate() {
        let d2 = eye.map_or(0.0, |e| {
            let p = copy.position;
            glam::Vec3::new(p.x, p.y, p.z).distance_squared(e)
        });
        let level = if d2 < near2 {
            0
        } else if d2 < mid2 {
            1
        } else if d2 < far2 {
            2
        } else {
            continue;
        };
        levels[level].push(i as u32);
    }
}

/// One clip's timing for this frame, worked out once per crowd so a copy needs no division
/// and no 64-bit arithmetic when it plays at normal speed.
#[derive(Clone, Copy, Default)]
struct ClipClock {
    /// Seconds per loop as a reciprocal (0 for an empty clip).
    per_second: f64,
    /// How far through its loop the clip is now at speed 1 (0 to 1).
    share: f32,
    /// Frames in one loop at the bake's rate (`seconds * fps`).
    span: f32,
    /// First pose image frame of the clip and the last frame index within it.
    first: u32,
    last: u32,
}

/// The clocks of every clip of `bake` at `time` seconds, into `out` (reused each frame).
fn clip_clocks(bake: &CrowdBake, time: f64, out: &mut Vec<ClipClock>) {
    out.clear();
    out.extend(bake.clips.iter().map(|c| {
        if c.seconds <= 0.0 {
            return ClipClock {
                first: c.first,
                ..ClipClock::default()
            };
        }
        let per_second = 1.0 / f64::from(c.seconds);
        let share = time * per_second;
        ClipClock {
            per_second,
            share: (share - share.floor()) as f32,
            span: c.seconds * bake.fps,
            first: c.first,
            last: c.frames.saturating_sub(1),
        }
    }));
}

/// Appends the instances of `c`'s copies `list`, all at `level`.
fn push_copies(
    clocks: &[ClipClock],
    slots: u32,
    c: &CrowdFrame,
    time: f64,
    level: usize,
    list: &[u32],
    out: &mut Vec<CrowdInstance>,
) {
    out.extend(
        list.iter()
            .map(|&i| instance(clocks, slots, &c.copies[i as usize], time, level)),
    );
}

/// The two pose image rows (first slots) around a copy's time in clip `clip` and the blend
/// between them: `CrowdBake::clip_time` then `frames_at`, from the frame's clocks.
fn clip_frames(clocks: &[ClipClock], slots: u32, clip: u32, copy: &CrowdCopy, time: f64) -> (u32, u32, f32) {
    let Some(k) = clocks.get(clip as usize) else {
        return (0, 0, 0.0);
    };
    let share = if copy.speed == 1.0 {
        k.share + copy.phase
    } else {
        // Another speed scales the whole clock, so the shared share cannot be reused.
        let s = time * f64::from(copy.speed) * k.per_second;
        (s - s.floor()) as f32 + copy.phase
    };
    let x = ((share - share.floor()) * k.span).clamp(0.0, k.last as f32);
    let f0 = (x as u32).min(k.last);
    let f1 = (f0 + 1).min(k.last);
    ((k.first + f0) * slots, (k.first + f1) * slots, x - f0 as f32)
}

/// One copy's instance at `level`: place, tint and pose image frames (without a part's slot).
fn instance(clocks: &[ClipClock], slots: u32, copy: &CrowdCopy, time: f64, level: usize) -> CrowdInstance {
    let blend = copy.blend.clamp(0.0, 1.0);
    let has_b = (copy.blend_clip as usize) < clocks.len() && blend > 0.0;
    // Near copies blend both clips; the others play whichever weighs more.
    let (a, b) = if level == 0 && has_b {
        (copy.clip, Some((copy.blend_clip, blend)))
    } else if has_b && blend > 0.5 {
        (copy.blend_clip, None)
    } else {
        (copy.clip, None)
    };
    let (a0, a1, ka) = clip_frames(clocks, slots, a, copy, time);
    let (b0, b1, kb, wb) = match b {
        Some((clip, w)) => {
            let (b0, b1, kb) = clip_frames(clocks, slots, clip, copy, time);
            (b0, b1, kb, w)
        }
        None => (a0, a1, 0.0, 0.0),
    };
    let p = copy.position;
    let t = copy.tint;
    let unorm = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    CrowdInstance {
        place: [p.x, p.y, p.z, copy.scale],
        motion: [copy.yaw_degrees.to_radians(), ka, kb, wb],
        frames: [a0, a1, b0, b1],
        tint: [unorm(t.r), unorm(t.g), unorm(t.b), 255],
    }
}

/// Lit crowd pipelines per variant and target, from `shader` (pbr.wgsl with crowd.wgsl) and
/// groups view, lights, material, pose image.
fn lit_pipelines(
    pipes: &crate::pipeline_maker::PipelineMaker,
    (shader, source): (&wgpu::ShaderModule, &str),
    groups: [&wgpu::BindGroupLayout; 4],
    color_format: wgpu::TextureFormat,
    multisample: wgpu::MultisampleState,
) -> variants::VariantPipelines {
    let layout = pipes
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("crowd"),
            bind_group_layouts: &[Some(groups[0]), Some(groups[1]), Some(groups[2]), Some(groups[3])],
            immediate_size: 0,
        });
    // The lazy builder keeps its own maker handle (a shared counter, not a copy of state).
    let (dev, plain) = (pipes.clone(), shader.clone());
    let depth = super::depth_stencil(true);
    let formats = [color_format, crate::post::HDR_FORMAT, color_format];
    let stereo = super::multiview::LazyModule::new(source, "crowd (stereo)");
    variants::VariantPipelines::new(Box::new(move |variant, target| {
        let (cull_mode, blend, depth) = variants::state(variant, &depth);
        let (fragment_entry, multisample) = variants::fragment(variant, multisample);
        let module = if target == variants::STEREO {
            stereo.get(&dev.device)
        } else {
            &plain
        };
        let mesh_attrs = super::MESH_ATTRS;
        dev.render(&wgpu::RenderPipelineDescriptor {
            label: Some("crowd"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_crowd"),
                compilation_options: Default::default(),
                buffers: &buffers(&mesh_attrs),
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
            multiview_mask: super::multiview::mask(target),
            cache: None,
        })
    }))
}

/// Vertex buffers of a crowd draw: mesh vertices, instances, skin attributes.
fn buffers(mesh_attrs: &[wgpu::VertexAttribute]) -> [Option<wgpu::VertexBufferLayout<'_>>; 3] {
    [
        Some(wgpu::VertexBufferLayout {
            array_stride: super::MESH_VERTEX_STRIDE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: mesh_attrs,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<CrowdInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &CROWD_ATTRS,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<SkinVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &SKIN_ATTRS,
        }),
    ]
}

/// The depth-only pipeline of shadow maps (groups view and pose image); both faces cast.
fn shadow_pipeline(
    pipes: &crate::pipeline_maker::PipelineMaker,
    shader: &wgpu::ShaderModule,
    [view, poses]: [&wgpu::BindGroupLayout; 2],
) -> wgpu::RenderPipeline {
    let layout = pipes
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("crowd shadow"),
            bind_group_layouts: &[Some(view), None, None, Some(poses)],
            immediate_size: 0,
        });
    let mesh_attrs = super::MESH_ATTRS;
    pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("crowd shadow"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_crowd_shadow"),
            compilation_options: Default::default(),
            buffers: &buffers(&mesh_attrs),
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(super::shadow_depth_state()),
        multisample: wgpu::MultisampleState::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    })
}

/// The buffers and counts one call draws with, when its bake and model are loaded.
struct Bound<'a> {
    part: &'a super::GpuPart,
    material: &'a wgpu::BindGroup,
    double_sided: bool,
    group: &'a wgpu::BindGroup,
    skin: &'a wgpu::Buffer,
    indices: (&'a wgpu::Buffer, u32),
}

fn bind<'a>(crowds: &'a Crowds, models: &'a ModelCache, call: &CrowdCall) -> Option<Bound<'a>> {
    let file = crowds.frame_bakes.get(call.crowd)?;
    let Some(Ok(bake)) = crowds.bakes.get(file) else {
        return None;
    };
    let Some(Ok(model)) = models.get(&bake.model) else {
        return None;
    };
    let part = model.parts.get(call.part)?;
    let cp = bake.parts.get(call.part)?;
    let skin = match (&cp.rigid_skin, &part.deform) {
        (Some(b), _) => b,
        (None, Some(d)) => &d.skin_vertices,
        (None, None) => return None,
    };
    let indices = match (call.level, &cp.levels) {
        (1, [Some((b, n)), _]) | (2, [_, Some((b, n))]) => (b, *n),
        _ => (&part.indices, part.index_count),
    };
    let (material, md) = &model.materials[part.material.min(model.materials.len() - 1)];
    Some(Bound {
        part,
        material,
        double_sided: md.double_sided,
        group: &bake.group,
        skin,
        indices,
    })
}

/// The crowds, lit, into a view (after the opaque meshes).
pub(super) fn draw(
    r: &Renderer,
    _plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &super::At,
    stats: &mut RenderStats,
) {
    let crowds = &r.crowds;
    let (Some(gpu), Some(ib)) = (crowds.pass.as_ref(), crowds.instances.as_ref()) else {
        return;
    };
    if crowds.calls.is_empty() || at.layers & RenderLayers::MODEL_DEFAULT == 0 {
        return;
    }
    pass.set_bind_group(0, at.group, &[at.offset]);
    // The standard lights group even in ray-traced frames: crowds are not in the traced scene.
    pass.set_bind_group(1, &r.lighting.group, &[]);
    pass.set_vertex_buffer(1, ib.slice(..));
    for call in &crowds.calls {
        let Some(b) = bind(crowds, &r.models, call) else {
            continue;
        };
        let variant = if b.double_sided { variants::DOUBLE_SIDED } else { 0 };
        pass.set_pipeline(gpu.lit.get(variant, at.target));
        pass.set_bind_group(2, b.material, &[]);
        pass.set_bind_group(3, b.group, &[(call.part as u64 * PART_STRIDE) as u32]);
        pass.set_vertex_buffer(0, b.part.vertices.slice(..));
        pass.set_vertex_buffer(2, b.skin.slice(..));
        pass.set_index_buffer(b.indices.0.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..b.indices.1, 0, call.instances.clone());
        stats.draw_calls += 1;
    }
}

/// Near and mid copies of crowds with `shadows` into a shadow map.
pub(super) fn draw_shadow(
    r: &Renderer,
    pass: &mut wgpu::RenderPass,
    view_group: &wgpu::BindGroup,
    offset: u32,
    stats: &mut RenderStats,
) {
    let crowds = &r.crowds;
    let (Some(gpu), Some(ib)) = (crowds.pass.as_ref(), crowds.instances.as_ref()) else {
        return;
    };
    if !crowds.calls.iter().any(|c| c.shadow) {
        return;
    }
    pass.set_pipeline(&gpu.shadow);
    pass.set_bind_group(0, view_group, &[offset]);
    pass.set_vertex_buffer(1, ib.slice(..));
    for call in crowds.calls.iter().filter(|c| c.shadow) {
        let Some(b) = bind(crowds, &r.models, call) else {
            continue;
        };
        pass.set_bind_group(3, b.group, &[(call.part as u64 * PART_STRIDE) as u32]);
        pass.set_vertex_buffer(0, b.part.vertices.slice(..));
        pass.set_vertex_buffer(2, b.skin.slice(..));
        pass.set_index_buffer(b.indices.0.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..b.indices.1, 0, call.instances.clone());
        stats.draw_calls += 1;
        stats.shadow_instances += call.instances.len() as u32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bake_names_its_model_from_its_own_folder() {
        assert_eq!(
            model_key("assets/knight.crowd", "knight.glb"),
            "assets/knight.glb"
        );
        assert_eq!(model_key("knight.crowd", "knight.glb"), "knight.glb");
    }

    #[test]
    fn copies_sort_into_levels_by_distance() {
        let at = |z: f32| CrowdCopy {
            position: engine_core::spatial::Vec3::new(0.0, 0.0, z),
            ..CrowdCopy::default()
        };
        let c = CrowdFrame {
            near: 10.0,
            mid: 40.0,
            far: 100.0,
            copies: vec![at(5.0), at(20.0), at(60.0), at(200.0), at(-9.0)],
            ..CrowdFrame::default()
        };
        let mut levels: [Vec<u32>; 3] = Default::default();
        sort_levels(&c, Some(glam::Vec3::ZERO), &mut levels);
        assert_eq!(levels, [vec![0, 4], vec![1], vec![2]]);
        sort_levels(&c, None, &mut levels);
        assert_eq!(levels[0].len(), 5);
    }
}

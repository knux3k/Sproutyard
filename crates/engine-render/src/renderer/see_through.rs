//! See-through models (decision 0280, file split by decision 0405, scene copies by REN-9,
//! decisions 0395 and 0396): drawn after everything opaque and after the sky, one instance
//! per draw, farthest first.
//!
//! A frame with a `SeeThrough` model splits each view's world pass after the opaque phase
//! ([`world_pass`]): the opaque half lands in the colour copy (resolved into it when the
//! renderer multisamples; drawn into it and drawn back when it does not), a depth-only pass
//! of the opaque models fills the depth copy, `crossing` surfaces go through the
//! order-independent blend into two images of their own, and the second half draws the
//! see-through models, the composite of the crossing ones, particles and debug views. A frame
//! without one records exactly the passes it did before.
//!
//! Soft particles (REN-13, `ParticleSoft`) need only the depth copy: a frame with one and no
//! surface that reads the colour splits the world pass the same way, but keeps drawing into
//! the view's own target (no colour copy, resolve or draw-back), and the copies it makes are
//! the depth copy alone.
//!
//! [`SceneCopies`] owns the pipelines (made on the first frame that needs each) and, per world
//! image size and target, the images and their bind groups ([`Images`]); views of one size
//! share them, since views are recorded one after the other and each finishes with them
//! before the next. The frame's [`Plan`] holds plain ranges into the frame's draw calls.

use super::meshes::{DrawCall, MeshCalls, Phase};
use super::opaque::{Instances, Meshes};
use super::shared::{Shared, sampler_entry, texture_entry};
use super::{At, FramePlan, RenderStats, Renderer, Target, View, post_chain::PostPlan, variants};
use crate::extract::FrameData;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use std::collections::BTreeMap;
use std::ops::Range;

/// Weighted colour of the crossing blend: half floats hold the weighted sums.
const ACCUM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// What the crossing surfaces let through, multiplied together.
const REVEAL: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// One `SeeThrough` as the shader reads it (`SeeThroughU` in `see_through.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, PartialEq, Debug)]
struct SettingsGpu {
    bend: [f32; 4],
    tint: [f32; 4],
    /// Water (WLD-5): zero for other surfaces; see `water_settings`.
    water: [[f32; 4]; 3],
}

fn settings_of(s: &engine_core::see_through::SeeThrough) -> SettingsGpu {
    SettingsGpu {
        bend: [s.refraction, s.thickness, s.blur, s.fade],
        tint: [s.tint.r, s.tint.g, s.tint.b, f32::from(u8::from(s.crossing))],
        water: [[0.0; 4]; 3],
    }
}

/// The settings of entity `id`: its water's when it has `Water` (decision 0433), else its
/// `SeeThrough`'s.
fn settings_for(frame: &FrameData, id: u64, s: &engine_core::see_through::SeeThrough) -> SettingsGpu {
    let mut out = settings_of(s);
    if let Some(w) = crate::water::water_of(frame, id) {
        out.water = crate::water::gpu_words(w);
    }
    out
}

/// The slot an instance of `entity` carries in its emissive w: 1 and up for an entity with
/// `SeeThrough` (its place in `FrameData::see_through` plus one), 0 for any other.
pub(crate) fn slot(frame: &FrameData, entity: u64) -> f32 {
    match frame.see_through.binary_search_by_key(&entity, |(id, _)| *id) {
        Ok(i) => (i + 1) as f32,
        Err(_) => 0.0,
    }
}

/// Slot `slot` (1 and up) belongs to an entity with `Water`.
fn is_water(frame: &FrameData, slot: u32) -> bool {
    (slot as usize)
        .checked_sub(1)
        .and_then(|i| frame.see_through.get(i))
        .is_some_and(|(id, _)| crate::water::water_of(frame, *id).is_some())
}

/// The sidedness index of a draw's scene pipeline: its material's, or both sides for water.
fn sides_of(call: &DrawCall, water: bool) -> usize {
    if water {
        variants::DOUBLE_SIDED
    } else {
        call.look.variant as usize & variants::DOUBLE_SIDED
    }
}

/// What the frame's see-through draws are, made by [`prepare`], read by the draws.
#[derive(Default)]
pub(super) struct Plan {
    /// The world passes split and the copies are made this frame.
    pub active: bool,
    /// Draw calls of the crossing blend (one instance each).
    crossing: Range<usize>,
    /// See-through draw calls, farthest first (one instance each) ...
    sorted: Range<usize>,
    /// ... and the slot of each (0: plain alpha) ...
    slots: Vec<u32>,
    /// ... and whether it is water, drawn from both sides whatever its material says, so
    /// the surface shows from below (WLD-5, decision 0433).
    water: Vec<bool>,
    /// Blended game shaders follow from here.
    first_game: usize,
    /// The images are those of this target (`variants::FINAL` or `variants::HDR`).
    target: usize,
    /// The split also copies the colour: a surface reads it, or crossing ones blend. False
    /// when only soft particles split the frame (they read the depth copy alone).
    colour: bool,
    /// Only game shaders with `// @scene_depth` and soft particles split the frame, and both
    /// eyes' two-layer copy is ready: one-pass stereo stays one pass, split in three
    /// (decision 0872).
    pub stereo_games: bool,
}

/// Pipelines and images of the scene copies; nothing until a frame needs them.
#[derive(Default)]
pub(super) struct SceneCopies {
    gpu: Option<Gpu>,
}

/// Both eyes' depth copy for one-pass stereo (decision 0872): made the first time a stereo
/// frame's game shaders read the scene's depth.
struct EyesCopy {
    /// Depth pipelines that draw both eyes at once: static, skinned.
    depth_static: wgpu::RenderPipeline,
    depth_skinned: wgpu::RenderPipeline,
    /// The copy of the eyes' size, if made.
    images: Option<EyesImages>,
}

struct EyesImages {
    size: (u32, u32),
    /// Both layers, as the copy pass draws into them and the shaders read them.
    depth: wgpu::TextureView,
    /// The frame's material groups over `depth` (as `Images::game_depth`).
    game_depth: Vec<(usize, wgpu::BindGroup)>,
    /// `depth` as soft particles read it in one pass (their group 3).
    particle_depth: wgpu::BindGroup,
}

struct Gpu {
    layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    /// Groups view, lights, material and the copies.
    lit_layout: wgpu::PipelineLayout,
    /// Only the copies in group 3 (the draw-back), or only the crossing images (composite).
    blit_layout: wgpu::PipelineLayout,
    composite_pipeline_layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    /// Lit surfaces that read the scene: per sidedness (0 one-sided) and target.
    scene: [[Option<wgpu::RenderPipeline>; 2]; 2],
    /// Crossing blend surfaces per sidedness.
    crossing: [Option<wgpu::RenderPipeline>; 2],
    /// Crossing composite and draw-back per target.
    composite: [Option<wgpu::RenderPipeline>; 2],
    blit: [Option<wgpu::RenderPipeline>; 2],
    depth_static: wgpu::RenderPipeline,
    depth_skinned: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    settings: wgpu::Buffer,
    /// Per world image size, target and whether the colour is copied.
    images: BTreeMap<ImagesKey, Images>,
    color_format: wgpu::TextureFormat,
    samples: u32,
    /// The renderer's pipeline maker (a shared handle): pipelines are made on first use.
    pipes: crate::pipeline_maker::PipelineMaker,
    eyes: Option<EyesCopy>,
}

/// Width, height, target and whether the colour is copied.
type ImagesKey = (u32, u32, usize, bool);

/// The images of one world image size and target. Without the colour copy, the colour
/// images are one pixel each: the groups that bind them are never drawn with.
pub(super) struct Images {
    /// The colour copy: the opaque half's resolve target, or its single-sampled target.
    scene: wgpu::TextureView,
    /// Depth of the opaque models, one sample, readable.
    depth: wgpu::TextureView,
    accum: wgpu::TextureView,
    reveal: wgpu::TextureView,
    /// Group 3 of the lit see-through and crossing pipelines and the draw-back.
    group: wgpu::BindGroup,
    /// Group 3 of the crossing composite.
    composite_group: wgpu::BindGroup,
    /// The depth copy as soft particles read it (their group 3, REN-13).
    particle_depth: wgpu::BindGroup,
    /// The frame's material groups of game shaders with `// @scene_depth`, over `depth`.
    game_depth: Vec<(usize, wgpu::BindGroup)>,
}

fn image(
    device: &wgpu::Device,
    label: &str,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

/// The frame's views with their targets, how many are screens (the rest are shots), and the
/// window view of several cameras, if any.
type Views<'v> = (&'v [(View, &'v Target<'v>)], usize, Option<usize>);

/// The world image sizes of the frame's views: render scale shrinks screen views (not shots);
/// the window view of several cameras draws no world.
fn world_sizes((views, ui_views, window): Views, post: &PostPlan) -> Vec<(u32, u32)> {
    let mut sizes: Vec<(u32, u32)> = views
        .iter()
        .enumerate()
        .filter(|(i, _)| window != Some(*i))
        .map(|(i, (_, t))| match post.scaled.filter(|_| i < ui_views) {
            Some(s) => s.internal((t.width, t.height)),
            None => (t.width, t.height),
        })
        .collect();
    sizes.sort_unstable();
    sizes.dedup();
    sizes
}

/// Orders the frame's draws: opaque and cut-out ones, then crossing ones, then see-through
/// ones by distance from `eye`, then blended game shaders, and makes what the frame's
/// `SeeThrough` models need. Runs before the instances are uploaded.
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    meshes: &mut Meshes,
    inst: &Instances,
    eye: Vec3,
    (copies, shared, deform_layout, (particle_depth, particle_eyes), game): (
        &mut SceneCopies,
        &Shared,
        &wgpu::BindGroupLayout,
        (&wgpu::BindGroupLayout, &wgpu::BindGroupLayout),
        Option<&super::game_shader::GameShading>,
    ),
    (color_format, samples): (wgpu::TextureFormat, u32),
    frame: &FrameData,
    (views, post): (Views, &PostPlan),
) -> Plan {
    // See-through materials (decision 0280) draw after everything opaque, one instance per
    // draw, farthest from the first view first, so what is behind shows through what is in
    // front. They cast no shadows, so their shadow-only instances are dropped. Blended game
    // shaders with `// @sorted` (REN-15, decision 0596) are sorted with them; the other
    // blended game shaders follow them, in group order (instance ranges stay put).
    let reads = !post.capture && !frame.see_through.is_empty();
    let placed = inst.placed();
    let sorted_game = |c: &DrawCall| c.game.is_some_and(|(g, _)| g.options.sorted);
    let (mut opaque, mut blended): (Vec<DrawCall>, Vec<DrawCall>) = std::mem::take(&mut meshes.calls)
        .into_iter()
        .partition(|c| (!c.look.blended() || c.game.is_some()) && !sorted_game(c));
    let mut sorted: Vec<(f32, u32, DrawCall)> = Vec::new();
    let mut crossing: Vec<DrawCall> = Vec::new();
    for c in blended.drain(..) {
        for k in c.instances.start..c.instances.start + c.seen {
            let i = placed.get(k);
            let m = &i.model;
            let d = Vec3::new(m[3][0], m[3][1], m[3][2]).distance_squared(eye);
            let one = DrawCall {
                instances: k..k + 1,
                seen: 1,
                // The call holds borrows and small ranges: a copy per instance is the draw.
                ..c.clone()
            };
            // A game-shaded copy's emissive w is its own value (decision 0402), not a slot.
            let slot = if reads && c.game.is_none() {
                i.emissive[3].max(0.0) as u32
            } else {
                0
            };
            let settings = (slot as usize)
                .checked_sub(1)
                .and_then(|s| frame.see_through.get(s))
                .map(|(_, s)| s);
            match settings {
                Some(s) if s.crossing => crossing.push(one),
                Some(_) => sorted.push((d, slot, one)),
                None => sorted.push((d, 0, one)),
            }
        }
    }
    // Stable: equal distances keep the order the draws were made in (group, then instance),
    // so frames are reproducible.
    sorted.sort_by(|a, b| b.0.total_cmp(&a.0));
    let game_blended = |c: &DrawCall| {
        c.game
            .is_some_and(|(g, _)| g.options.blend != engine_core::shader::ShaderBlend::Opaque)
    };
    opaque.sort_by_key(game_blended);
    let first_game_blended = opaque.iter().position(game_blended).unwrap_or(opaque.len());
    let game_tail = opaque.split_off(first_game_blended);
    let first_crossing = opaque.len();
    let first_sorted = first_crossing + crossing.len();
    let first_game = first_sorted + sorted.len();
    let any_scene = sorted.iter().any(|(_, s, _)| *s > 0);
    let colour = reads && (any_scene || !crossing.is_empty());
    // Soft particles (REN-13) read the depth copy; none go into probe captures.
    let soft = !post.capture && frame.particles.iter().any(|p| p.parts.soft.is_some());
    // So do blended game shaders with `// @scene_depth`; a probe capture draws them over
    // the far texel instead.
    let reads_depth = |c: &DrawCall| c.game.is_some_and(|(g, _)| g.options.scene_depth);
    let scene_depth =
        !post.capture && (game_tail.iter().any(reads_depth) || sorted.iter().any(|(_, _, c)| reads_depth(c)));
    let mut plan = Plan {
        active: colour || soft || scene_depth,
        colour,
        stereo_games: false,
        crossing: first_crossing..first_sorted,
        sorted: first_sorted..first_game,
        slots: sorted.iter().map(|(_, s, _)| *s).collect(),
        water: sorted.iter().map(|(_, s, _)| is_water(frame, *s)).collect(),
        first_game,
        target: if post.hdr() {
            variants::HDR
        } else {
            variants::FINAL
        },
    };
    // Crossing draws are drawn in their own pass, before the second half of the world.
    meshes.first_blended = first_crossing;
    meshes.calls = opaque;
    meshes.calls.extend(crossing);
    meshes.calls.extend(sorted.into_iter().map(|(_, _, c)| c));
    meshes.calls.extend(game_tail);
    if !plan.active {
        if !post.capture {
            // Frees the images of earlier frames that used them.
            if let Some(g) = copies.gpu.as_mut() {
                g.images.clear();
            }
        }
        plan.active = false;
        return plan;
    }
    let gpu = copies
        .gpu
        .get_or_insert_with(|| Gpu::new(shared, deform_layout, color_format, samples));
    let settings: Vec<SettingsGpu> = frame
        .see_through
        .iter()
        .map(|(id, s)| settings_for(frame, *id, s))
        .collect();
    if gpu.settings.size() < (settings.len() * size_of::<SettingsGpu>()) as u64 {
        // Grown: every group binds the buffer, so the images are made again with it.
        gpu.settings = settings_buffer(&shared.device, settings.len());
        gpu.images.clear();
    }
    shared
        .queue
        .write_buffer(&gpu.settings, 0, bytemuck::cast_slice(&settings));
    // The pipelines this frame draws with.
    let calls = &meshes.calls;
    let target = plan.target;
    for (j, call) in calls[plan.sorted.clone()].iter().enumerate() {
        if plan.slots[j] > 0 {
            let sides = sides_of(call, plan.water[j]);
            gpu.make_scene(sides, target);
        }
    }
    for call in &calls[plan.crossing.clone()] {
        gpu.make_crossing(call.look.variant as usize & variants::DOUBLE_SIDED);
    }
    if !plan.crossing.is_empty() {
        gpu.make_composite(target);
    }
    if samples == 1 && colour {
        gpu.make_blit(target);
    }
    let sizes = world_sizes(views, post);
    gpu.images
        .retain(|k, _| k.2 == target && k.3 == colour && sizes.contains(&(k.0, k.1)));
    for size in sizes {
        let key = (size.0, size.1, target, colour);
        if !gpu.images.contains_key(&key) {
            let images = gpu.images_of(&shared.device, key, particle_depth);
            gpu.images.insert(key, images);
        }
    }
    // Material groups over each depth copy, made again every frame: a material's group can
    // be made again between frames (a changed image or shader), and so can its address.
    for images in gpu.images.values_mut() {
        images.game_depth.clear();
        let Some(game) = game.filter(|_| scene_depth) else {
            continue;
        };
        for (_, group) in meshes
            .calls
            .iter()
            .filter_map(|c| c.game.filter(|(g, _)| g.options.scene_depth))
        {
            let at = group as *const wgpu::BindGroup as usize;
            if images.game_depth.iter().any(|(a, _)| *a == at) {
                continue;
            }
            if let Some(with_depth) = game.scene_depth_group(&shared.device, group, (&images.depth, false)) {
                images.game_depth.push((at, with_depth));
            }
        }
    }
    // A headset's two eyes of one size, where only game shaders and soft particles read the
    // depth: both eyes' copy, so the frame can stay one pass (decision 0872).
    let eyes = match views.0 {
        [(_, a), (_, b)] if (a.width, a.height) == (b.width, b.height) => Some((a.width, a.height)),
        _ => None,
    };
    if let (Some(size), true) = (eyes, (scene_depth || soft) && !colour && shared.multiview) {
        gpu.prepare_eyes(shared, (deform_layout, particle_eyes), size);
        if let Some(e) = gpu.eyes.as_mut().and_then(|e| e.images.as_mut()) {
            e.game_depth.clear();
            let game = game.filter(|_| scene_depth);
            for (_, group) in meshes
                .calls
                .iter()
                .filter_map(|c| c.game.filter(|(g, _)| g.options.scene_depth))
            {
                let at = group as *const wgpu::BindGroup as usize;
                if e.game_depth.iter().any(|(a, _)| *a == at) {
                    continue;
                }
                if let Some(with_depth) =
                    game.and_then(|g| g.scene_depth_group(&shared.device, group, (&e.depth, true)))
                {
                    e.game_depth.push((at, with_depth));
                }
            }
            plan.stereo_games = true;
        }
    }
    plan
}

fn settings_buffer(device: &wgpu::Device, n: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("see-through settings"),
        size: (n.next_power_of_two().max(16) * size_of::<SettingsGpu>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Gpu {
    fn new(
        shared: &Shared,
        deform_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
        samples: u32,
    ) -> Self {
        let device = &shared.device;
        let pbr_source = include_str!("../shaders/pbr.wgsl");
        let source = format!(
            "{pbr_source}\n{}\n{}",
            include_str!("../shaders/see_through.wgsl"),
            include_str!("../shaders/water.wgsl")
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pbr (see-through)"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pbr = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pbr (scene depth)"),
            source: wgpu::ShaderSource::Wgsl(pbr_source.into()),
        });
        let skinned = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pbr skinned (scene depth)"),
            source: wgpu::ShaderSource::Wgsl(crate::skinning::skinned_source(pbr_source).into()),
        });
        // The depth copy is drawn where the lit pass draws: no bias, one sample.
        let depth = super::depth_stencil(true);
        let single = wgpu::MultisampleState::default();
        let back = Some(wgpu::Face::Back);
        let depth_static = super::depth_pipeline(
            &shared.pipes,
            &pbr,
            &shared.view_layout,
            "vs_shadow",
            depth.clone(),
            single,
            (back, None),
        );
        let depth_skinned = crate::skinning::depth_pipeline(
            &shared.pipes,
            &skinned,
            [&shared.view_layout, deform_layout],
            "vs_skinned_shadow",
            depth,
            single,
            (super::MESH_VERTEX_STRIDE, back, None),
        );
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("see-through"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: fragment,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                sampler_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: fragment,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let unfiltered = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: fragment,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("see-through composite"),
            entries: &[unfiltered(4), unfiltered(5)],
        });
        let lit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pbr (see-through)"),
            bind_group_layouts: &[
                Some(&shared.view_layout),
                Some(&shared.lights_layout),
                Some(&shared.material_layout),
                Some(&layout),
            ],
            immediate_size: 0,
        });
        let blit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("see-through draw-back"),
            bind_group_layouts: &[None, None, None, Some(&layout)],
            immediate_size: 0,
        });
        let composite_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("see-through composite"),
            bind_group_layouts: &[None, None, None, Some(&composite_layout)],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("see-through"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            layout,
            composite_layout,
            lit_layout,
            blit_layout,
            composite_pipeline_layout,
            module,
            scene: Default::default(),
            crossing: Default::default(),
            composite: Default::default(),
            blit: Default::default(),
            depth_static,
            depth_skinned,
            sampler,
            settings: settings_buffer(device, 16),
            images: BTreeMap::new(),
            color_format,
            samples,
            pipes: shared.pipes.clone(),
            eyes: None,
        }
    }

    fn format(&self, target: usize) -> wgpu::TextureFormat {
        if target == variants::HDR {
            crate::post::HDR_FORMAT
        } else {
            self.color_format
        }
    }

    /// A lit pipeline from `see_through.wgsl` entry `entry` into `targets`.
    fn lit(
        &self,
        (entry, sides, samples): (&str, usize, u32),
        targets: &[Option<wgpu::ColorTargetState>],
    ) -> wgpu::RenderPipeline {
        let mesh_attrs = super::MESH_ATTRS;
        self.pipes.render(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: Some(&self.lit_layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: super::MESH_VERTEX_STRIDE,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &mesh_attrs,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<super::InstanceData>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &super::INSTANCE_ATTRS,
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: (sides == 0).then_some(wgpu::Face::Back),
                ..Default::default()
            },
            // Tested against the opaque depth, never written: what is behind stays readable.
            depth_stencil: Some(super::depth_stencil(false)),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets,
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    fn make_scene(&mut self, sides: usize, target: usize) {
        if self.scene[sides][target].is_some() {
            return;
        }
        let targets = [Some(wgpu::ColorTargetState {
            format: self.format(target),
            // The shader puts the surface over the copy itself.
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let p = self.lit(("fs_see_through", sides, self.samples), &targets);
        self.scene[sides][target] = Some(p);
    }

    fn make_crossing(&mut self, sides: usize) {
        if self.crossing[sides].is_some() {
            return;
        }
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let through = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::OneMinusSrc,
            operation: wgpu::BlendOperation::Add,
        };
        let targets = [
            Some(wgpu::ColorTargetState {
                format: ACCUM,
                blend: Some(wgpu::BlendState {
                    color: add,
                    alpha: add,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            }),
            Some(wgpu::ColorTargetState {
                format: REVEAL,
                blend: Some(wgpu::BlendState {
                    color: through,
                    alpha: through,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            }),
        ];
        let p = self.lit(("fs_crossing", sides, 1), &targets);
        self.crossing[sides] = Some(p);
    }

    fn full_screen(
        &self,
        (label, entry, layout): (&str, &str, &wgpu::PipelineLayout),
        target: usize,
        blend: Option<wgpu::BlendState>,
    ) -> wgpu::RenderPipeline {
        self.pipes.render(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs_st_full"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            // In the world pass, whose depth it neither tests nor changes.
            depth_stencil: Some(wgpu::DepthStencilState {
                depth_compare: Some(wgpu::CompareFunction::Always),
                ..super::depth_stencil(false)
            }),
            multisample: wgpu::MultisampleState {
                count: self.samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.format(target),
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    fn make_composite(&mut self, target: usize) {
        if self.composite[target].is_none() {
            let layout = &self.composite_pipeline_layout;
            let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
            let p = self.full_screen(
                ("see-through composite", "fs_crossing_composite", layout),
                target,
                blend,
            );
            self.composite[target] = Some(p);
        }
    }

    fn make_blit(&mut self, target: usize) {
        if self.blit[target].is_none() {
            let p = self.full_screen(
                ("see-through draw-back", "fs_scene_blit", &self.blit_layout),
                target,
                None,
            );
            self.blit[target] = Some(p);
        }
    }

    /// Makes both eyes' copy of `size` and its pipelines, if not made.
    fn prepare_eyes(
        &mut self,
        shared: &Shared,
        (deform_layout, particle_eyes): (&wgpu::BindGroupLayout, &wgpu::BindGroupLayout),
        size: (u32, u32),
    ) {
        let device = &shared.device;
        let eyes = self.eyes.get_or_insert_with(|| {
            let pbr_source = include_str!("../shaders/pbr.wgsl");
            let module = |label, src: String| {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(super::multiview::source(&src).into()),
                })
            };
            let pbr = module("pbr (eyes' depth)", pbr_source.to_string());
            let skinned = module(
                "pbr skinned (eyes' depth)",
                crate::skinning::skinned_source(pbr_source),
            );
            let depth = super::depth_stencil(true);
            let single = wgpu::MultisampleState::default();
            let back = Some(wgpu::Face::Back);
            let mask = super::multiview::MASK;
            EyesCopy {
                depth_static: super::pipelines::depth_pipeline_in(
                    &shared.pipes,
                    &pbr,
                    &shared.view_layout,
                    "vs_shadow",
                    depth.clone(),
                    single,
                    (back, None),
                    mask,
                ),
                depth_skinned: crate::skinning::depth_pipeline_in(
                    &shared.pipes,
                    &skinned,
                    [&shared.view_layout, deform_layout],
                    "vs_skinned_shadow",
                    depth,
                    single,
                    (super::MESH_VERTEX_STRIDE, back, None),
                    mask,
                ),
                images: None,
            }
        });
        if eyes.images.as_ref().is_some_and(|i| i.size == size) {
            return;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("eyes' depth"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 2,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: super::DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let particle_depth = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("soft particle eyes' depth"),
            layout: particle_eyes,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&depth),
            }],
        });
        eyes.images = Some(EyesImages {
            size,
            depth,
            game_depth: Vec::new(),
            particle_depth,
        });
    }

    fn images_of(
        &self,
        device: &wgpu::Device,
        (w, h, target, colour): ImagesKey,
        particle_depth: &wgpu::BindGroupLayout,
    ) -> Images {
        let size = (w, h);
        let colour_size = if colour { size } else { (1, 1) };
        let scene = image(device, "see-through scene", colour_size, self.format(target));
        let depth = image(device, "see-through depth", size, super::DEPTH_FORMAT);
        let accum = image(device, "see-through accum", colour_size, ACCUM);
        let reveal = image(device, "see-through reveal", colour_size, REVEAL);
        let tex = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("see-through"),
            layout: &self.layout,
            entries: &[
                tex(0, &scene),
                tex(1, &depth),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.settings.as_entire_binding(),
                },
            ],
        });
        let composite_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("see-through composite"),
            layout: &self.composite_layout,
            entries: &[tex(4, &accum), tex(5, &reveal)],
        });
        let particle_depth = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("soft particle depth"),
            layout: particle_depth,
            entries: &[tex(0, &depth)],
        });
        Images {
            scene,
            depth,
            accum,
            reveal,
            group,
            composite_group,
            particle_depth,
            game_depth: Vec::new(),
        }
    }
}

/// The attachments of one view's world pass, as the post chain chose them.
pub(super) struct WorldTargets<'t> {
    pub label: &'static str,
    /// Colour (multisampled when `resolve` is set), cleared to `clear`.
    pub color: &'t wgpu::TextureView,
    pub resolve: Option<&'t wgpu::TextureView>,
    pub clear: wgpu::Color,
    pub depth: &'t wgpu::TextureView,
    pub depth_load: wgpu::LoadOp<f32>,
    pub depth_store: wgpu::StoreOp,
    /// Size of the world image in pixels.
    pub size: (u32, u32),
}

fn begin<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &str,
    (color, resolve, load, store): (
        &wgpu::TextureView,
        Option<&wgpu::TextureView>,
        wgpu::LoadOp<wgpu::Color>,
        wgpu::StoreOp,
    ),
    (depth, depth_load, depth_store): (&wgpu::TextureView, wgpu::LoadOp<f32>, wgpu::StoreOp),
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: resolve,
            ops: wgpu::Operations { load, store },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations {
                load: depth_load,
                store: depth_store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// Records a view's world: one pass as before, or, when the frame reads the scene, the
/// opaque half into the copies, the depth copy, the crossing blend and the second half.
/// Returns the open pass, which ends with the world's colour and depth as the post chain
/// asked, for what it draws next (overlays).
pub(super) fn world_pass<'e>(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &'e mut wgpu::CommandEncoder,
    t: WorldTargets,
    at: &At,
    stats: &mut RenderStats,
) -> wgpu::RenderPass<'e> {
    let timer = r.pass_timer.as_ref().and_then(|p| p.writes(t.label));
    let color_store = if t.resolve.is_some() {
        wgpu::StoreOp::Discard
    } else {
        wgpu::StoreOp::Store
    };
    let found = r.see_through.gpu.as_ref().and_then(|g| {
        let st = &plan.see_through;
        let key = (t.size.0, t.size.1, st.target, st.colour);
        Some((g, g.images.get(&key)?))
    });
    let (gpu, images) = match found {
        Some(f) if plan.see_through.active && at.target == plan.see_through.target => f,
        _ => {
            let color = (t.color, t.resolve, wgpu::LoadOp::Clear(t.clear), color_store);
            let depth = (t.depth, t.depth_load, t.depth_store);
            let mut pass = begin(encoder, t.label, color, depth, timer);
            super::draw_world(r, plan, &mut pass, at, stats);
            super::draw_world_see_through(r, plan, &mut pass, at, stats);
            return pass;
        }
    };
    if !plan.see_through.colour {
        return depth_only_split(r, plan, encoder, t, at, (gpu, images), stats);
    }
    // Opaque half: multisampled, it keeps its samples for the second half and resolves into
    // the copy; single-sampled, it draws into the copy, which the second half draws back.
    let keep = wgpu::StoreOp::Store;
    let clear = wgpu::LoadOp::Clear(t.clear);
    let color = match t.resolve {
        Some(_) => (t.color, Some(&images.scene), clear, keep),
        None => (&images.scene, None, clear, keep),
    };
    let mut pass = begin(encoder, t.label, color, (t.depth, t.depth_load, keep), timer);
    super::draw_world(r, plan, &mut pass, at, stats);
    drop(pass);
    // Depth copy: the opaque models again, depth only, one sample.
    depth_copy(r, plan, encoder, at, (gpu, images), stats);
    if !plan.see_through.crossing.is_empty() {
        let timer = r
            .pass_timer
            .as_ref()
            .and_then(|p| p.writes("see-through crossing"));
        draw_crossing((gpu, images), plan, encoder, (at, timer), stats);
    }
    // Second half: the opaque world again in the target, then what is see-through.
    let color = match t.resolve {
        Some(resolve) => (t.color, Some(resolve), wgpu::LoadOp::Load, color_store),
        // Every pixel is drawn back from the copy.
        None => (
            t.color,
            None,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            color_store,
        ),
    };
    let timer = r.pass_timer.as_ref().and_then(|p| p.writes("see-through"));
    let mut pass = begin(
        encoder,
        "see-through",
        color,
        (t.depth, wgpu::LoadOp::Load, t.depth_store),
        timer,
    );
    if t.resolve.is_none()
        && let Some(blit) = &gpu.blit[at.target]
    {
        pass.set_pipeline(blit);
        pass.set_bind_group(3, &images.group, &[]);
        pass.draw(0..3, 0..1);
        stats.draw_calls += 1;
    }
    if let (false, Some(composite)) = (plan.see_through.crossing.is_empty(), &gpu.composite[at.target]) {
        pass.set_pipeline(composite);
        pass.set_bind_group(3, &images.composite_group, &[]);
        pass.draw(0..3, 0..1);
        stats.draw_calls += 1;
    }
    let scene = Scene { gpu, images };
    draw_blended(r, plan, &mut pass, at, (Some(&scene), &images.game_depth), stats);
    let soft = Some(&images.particle_depth);
    super::draw_world_after_see_through(r, plan, &mut pass, at, soft, stats);
    pass
}

/// The depth copy of the opaque models, one sample: what the second half reads.
fn depth_copy(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    at: &At,
    (gpu, images): (&Gpu, &Images),
    stats: &mut RenderStats,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("see-through depth"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &images.depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: r.pass_timer.as_ref().and_then(|p| p.writes("see-through depth")),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    plan.meshes.draw_prepass(
        &mut pass,
        (&gpu.depth_static, &gpu.depth_skinned),
        (at.group, at.offset, at.layers),
        stats,
    );
}

/// A split for soft particles alone (REN-13): the opaque half stays in the view's own target
/// (kept, multisampled or not), the depth copy is drawn, and the second half loads the
/// target again. No colour copy, resolve or draw-back.
fn depth_only_split<'e>(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &'e mut wgpu::CommandEncoder,
    t: WorldTargets,
    at: &At,
    (gpu, images): (&Gpu, &Images),
    stats: &mut RenderStats,
) -> wgpu::RenderPass<'e> {
    let timer = r.pass_timer.as_ref().and_then(|p| p.writes(t.label));
    let keep = wgpu::StoreOp::Store;
    let color = (t.color, None, wgpu::LoadOp::Clear(t.clear), keep);
    let mut pass = begin(encoder, t.label, color, (t.depth, t.depth_load, keep), timer);
    super::draw_world(r, plan, &mut pass, at, stats);
    drop(pass);
    depth_copy(r, plan, encoder, at, (gpu, images), stats);
    let color_store = if t.resolve.is_some() {
        wgpu::StoreOp::Discard
    } else {
        keep
    };
    let color = (t.color, t.resolve, wgpu::LoadOp::Load, color_store);
    let timer = r.pass_timer.as_ref().and_then(|p| p.writes("see-through"));
    let depth = (t.depth, wgpu::LoadOp::Load, t.depth_store);
    let mut pass = begin(encoder, "see-through", color, depth, timer);
    // Every see-through draw with plain alpha: none reads the copies on such a frame.
    draw_blended(r, plan, &mut pass, at, (None, &images.game_depth), stats);
    let soft = Some(&images.particle_depth);
    super::draw_world_after_see_through(r, plan, &mut pass, at, soft, stats);
    pass
}

/// The crossing surfaces into their two images, tested against the depth copy (bound
/// read-only, so the shader reads it too for `fade`).
fn draw_crossing(
    (gpu, images): (&Gpu, &Images),
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    (at, timer): (&At, Option<wgpu::RenderPassTimestampWrites>),
    stats: &mut RenderStats,
) {
    let target = |view, clear| {
        Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear),
                store: wgpu::StoreOp::Store,
            },
        })
    };
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("see-through crossing"),
        color_attachments: &[
            target(&images.accum, wgpu::Color::TRANSPARENT),
            target(&images.reveal, wgpu::Color::WHITE),
        ],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &images.depth,
            depth_ops: None,
            stencil_ops: None,
        }),
        timestamp_writes: timer,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let Some(ib) = plan.meshes.instances else {
        return;
    };
    let calls = &plan.meshes.calls[plan.see_through.crossing.clone()];
    pass.set_bind_group(0, at.group, &[at.offset]);
    if let Some(lights) = plan.meshes.game_lights {
        pass.set_bind_group(1, lights, &[]);
    }
    pass.set_bind_group(3, &images.group, &[]);
    pass.set_vertex_buffer(1, ib.slice(..));
    for call in calls.iter().filter(|c| c.layers & at.layers != 0 && c.seen > 0) {
        let Some(pipeline) = &gpu.crossing[call.look.variant as usize & variants::DOUBLE_SIDED] else {
            continue;
        };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(2, call.material, &[]);
        pass.set_vertex_buffer(0, call.part.vertices.slice(..));
        pass.set_index_buffer(call.indices.0.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(
            0..call.indices.1,
            0,
            call.instances.start..call.instances.start + 1,
        );
        stats.draw_calls += 1;
    }
}

/// The copies a view's second half reads.
struct Scene<'s> {
    gpu: &'s Gpu,
    images: &'s Images,
}

/// The see-through draws, lit, into a view: static ones farthest first (those reading the
/// scene through `scene`, the others with plain alpha), then blended game shaders and
/// skinned see-through parts as before.
fn draw_blended(
    _r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    (scene, depth_groups): (Option<&Scene>, &super::meshes::SceneGroups),
    stats: &mut RenderStats,
) {
    let st = &plan.see_through;
    if let (Some(ib), false) = (plan.meshes.instances, st.sorted.is_empty()) {
        let mut current: *const wgpu::RenderPipeline = std::ptr::null();
        let mut bound_lights: *const wgpu::BindGroup = std::ptr::null();
        pass.set_bind_group(0, at.group, &[at.offset]);
        pass.set_vertex_buffer(1, ib.slice(..));
        let calls = &plan.meshes.calls[st.sorted.clone()];
        for ((call, slot), water) in calls.iter().zip(&st.slots).zip(&st.water) {
            if call.layers & at.layers == 0 || call.seen == 0 {
                continue;
            }
            // A sorted blended game shader (decision 0596): its own pipeline, the standard
            // lights group and its material's group 3.
            if let Some((g, game_group)) = call.game {
                let pipeline = match at.target {
                    variants::STEREO => match g.stereo() {
                        Some(p) => p,
                        None => continue,
                    },
                    target => &g.lit[usize::from(target == variants::HDR)],
                };
                let lights = plan.meshes.game_lights.unwrap_or(plan.lights_group);
                if !std::ptr::eq(current, pipeline) {
                    pass.set_pipeline(pipeline);
                    current = pipeline;
                }
                if !std::ptr::eq(bound_lights, lights) {
                    pass.set_bind_group(1, lights, &[]);
                    bound_lights = lights;
                }
                pass.set_bind_group(2, call.material, &[]);
                pass.set_bind_group(3, super::meshes::scene_group(depth_groups, game_group), &[]);
                pass.set_vertex_buffer(0, call.part.vertices.slice(..));
                pass.set_index_buffer(call.indices.0.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(
                    0..call.indices.1,
                    0,
                    call.instances.start..call.instances.start + 1,
                );
                stats.draw_calls += 1;
                continue;
            }
            let sides = sides_of(call, *water);
            // A surface reading the scene: its own pipeline, the standard lights group (which
            // its pipeline is built against, also in ray-traced frames) and the copies.
            let reads = scene
                .filter(|_| *slot > 0)
                .and_then(|s| Some((s, s.gpu.scene[sides][at.target].as_ref()?)));
            let (pipeline, lights) = match (reads, plan.meshes.game_lights) {
                (Some((s, p)), Some(std)) => {
                    pass.set_bind_group(3, &s.images.group, &[]);
                    (p, std)
                }
                _ => (
                    plan.lit.pbr.get(call.look.variant_with(false), at.target),
                    plan.lights_group,
                ),
            };
            if !std::ptr::eq(current, pipeline) {
                pass.set_pipeline(pipeline);
                current = pipeline;
            }
            if !std::ptr::eq(bound_lights, lights) {
                pass.set_bind_group(1, lights, &[]);
                bound_lights = lights;
            }
            pass.set_bind_group(2, call.material, &[]);
            pass.set_vertex_buffer(0, call.part.vertices.slice(..));
            pass.set_index_buffer(call.indices.0.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(
                0..call.indices.1,
                0,
                call.instances.start..call.instances.start + 1,
            );
            stats.draw_calls += 1;
        }
    }
    // Blended game shaders and skinned see-through parts: the shared draw, from the game
    // tail on (every field is a borrow or a number).
    let rest = MeshCalls {
        first_blended: st.first_game,
        scene_groups: depth_groups,
        ..plan.meshes
    };
    rest.draw_lit(
        pass,
        (&plan.lit.pbr, plan.skinned_lit),
        at.group,
        at.offset,
        plan.lights_group,
        (at.target, Phase::Blended, at.layers),
        stats,
    );
}

/// The see-through draws of a world pass that is not split (no `SeeThrough` this frame, a
/// probe capture, single-pass stereo): every one with plain alpha, as before REN-9.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    // Crossing draws exist only on frames that split, which never come here; plain alpha
    // otherwise.
    draw_blended(r, plan, pass, at, (None, &[]), stats);
}

/// The one-pass stereo frame when only game shaders and soft particles read the scene's
/// depth (decision 0872):
/// the opaque half of both eyes, both eyes' depth copy, then the see-through half, each one
/// multiview pass. Returns false (nothing drawn) when the copy is not ready.
pub(super) fn stereo_split(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    (target, clear): (&super::Target, wgpu::Color),
    at: &At,
    stats: &mut RenderStats,
) -> bool {
    let Some((eyes, images)) = r
        .see_through
        .gpu
        .as_ref()
        .and_then(|g| g.eyes.as_ref())
        .and_then(|e| Some((e, e.images.as_ref()?)))
    else {
        return false;
    };
    let keep = wgpu::StoreOp::Store;
    let mask = super::multiview::MASK;
    let timer = |label| r.pass_timer.as_ref().and_then(|t| t.writes(label));
    // Opaque half: samples and depth are kept for the second half, which resolves.
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("main (stereo)"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target.color,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear),
                store: keep,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: target.depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: keep,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: timer("main (stereo)"),
        occlusion_query_set: None,
        multiview_mask: mask,
    });
    super::draw_world(r, plan, &mut pass, at, stats);
    drop(pass);
    // Both eyes' copy: the opaque models again, depth only, one sample.
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("eyes' depth"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &images.depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: keep,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: timer("eyes' depth"),
        occlusion_query_set: None,
        multiview_mask: mask,
    });
    plan.meshes.draw_prepass(
        &mut pass,
        (&eyes.depth_static, &eyes.depth_skinned),
        (at.group, at.offset, at.layers),
        stats,
    );
    drop(pass);
    let store = if target.resolve.is_some() {
        wgpu::StoreOp::Discard
    } else {
        keep
    };
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("see-through (stereo)"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target.color,
            depth_slice: None,
            resolve_target: target.resolve,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: target.depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: timer("see-through (stereo)"),
        occlusion_query_set: None,
        multiview_mask: mask,
    });
    draw_blended(r, plan, &mut pass, at, (None, &images.game_depth), stats);
    super::draw_world_after_see_through(r, plan, &mut pass, at, Some(&images.particle_depth), stats);
    true
}

#[cfg(test)]
mod tests {
    use crate::{Gpu, Offscreen, extract};
    use engine_core::{Sim, default_registry};
    use std::path::Path;

    /// Off costs nothing (decision 0395): a frame without `SeeThrough` makes no pipelines or
    /// images and records the draws it did before; the images go with the last frame that
    /// used them.
    #[test]
    fn copies_exist_only_while_a_frame_reads_the_scene() {
        let gpu = match Gpu::headless() {
            Ok(g) => g,
            Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
            Err(e) => panic!("GPU required but unavailable: {e}"),
        };
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let text = std::fs::read_to_string(examples.join("see-through.scene.json")).unwrap();
        let sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
        let frame = extract(&sim.world);
        let mut plain = frame.clone();
        plain.see_through.clear();
        let mut off = Offscreen::new(&gpu, 64, 36, 4, examples);
        let before = off.render(&gpu, &plain, None).unwrap();
        let pixels = off.read_pixels(&gpu).unwrap();
        assert!(
            off.renderer.see_through.gpu.is_none(),
            "nothing made while unused"
        );

        let with = off.render(&gpu, &frame, None).unwrap();
        let gpu_state = off.renderer.see_through.gpu.as_ref().unwrap();
        assert_eq!(gpu_state.images.len(), 1, "one set of images for the one view");
        assert!(
            with.draw_calls > before.draw_calls,
            "the depth copy draws the models again"
        );

        let after = off.render(&gpu, &plain, None).unwrap();
        let gpu_state = off.renderer.see_through.gpu.as_ref().unwrap();
        assert!(
            gpu_state.images.is_empty(),
            "the images go with the frames using them"
        );
        assert_eq!(after, before, "the same draws as before");
        assert_eq!(
            off.read_pixels(&gpu).unwrap(),
            pixels,
            "the same pixels as before"
        );
    }
}

//! Shadow maps (decision 0405): the sun's map or cascades (decisions 0090, 0102) and point and
//! spot light maps (decision 0065), each a depth-only pass over the frame's casters.
//!
//! `Shadows` owns the depth texture arrays and the depth pipelines. `prepare` sizes the maps
//! for the frame and writes their view-projections; `draw` records one depth pass per map
//! layer, before any view is drawn.

use super::lights::{FLAG_SHADOWS, LightsUniform};
use super::models::{INSTANCE_ATTRS, InstanceData, MESH_ATTRS, MeshVertex};
use super::shared::{LOCAL_SHADOW_SLOT, SUN_SHADOW_SLOT, Shared, VIEW_STRIDE, mat};
use super::{
    FramePlan, MAX_CASCADES, MAX_LOCAL_LIGHTS, MAX_LOCAL_SHADOW_LAYERS, RenderStats, Renderer, Target,
};
use crate::extract::{FrameData, View};
use glam::{Mat4, Vec3};

/// Depth format of the shadow map.
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Shadow maps (point and spot lights, or the sun's cascades): one depth texture array, one
/// layer per map.
pub(super) struct LocalShadowMaps {
    pub resolution: u32,
    pub layers: u32,
    pub array: wgpu::TextureView,
    pub per_layer: Vec<wgpu::TextureView>,
}

/// The shadow maps and the pipelines that draw them.
pub(super) struct Shadows {
    /// Sun shadow map, one layer per cascade, while a scene asks for shadows; 1x1 otherwise.
    pub sun: LocalShadowMaps,
    /// Point and spot light shadow maps (decision 0065); one 1x1 layer when none cast.
    pub local: LocalShadowMaps,
    pub sampler: wgpu::Sampler,
    pipeline: wgpu::RenderPipeline,
    /// Shadow maps of one-sided materials: back faces skipped (decision 0302).
    one_sided: wgpu::RenderPipeline,
    /// Shadows of cut-out parts (alpha tested against the material) and the empty group 1
    /// their layout skips (decision 0280).
    pub masked: (wgpu::RenderPipeline, wgpu::BindGroup),
    /// Per frame point or spot light: its shadow slot (first layer, < 0 none; normal offset;
    /// texel size; softness) and strength, and whether it got maps (decision 0381). Kept
    /// across frames so a steady frame does not allocate.
    pub local_info: Vec<[f32; 4]>,
    pub local_fade: Vec<f32>,
    picked: Vec<bool>,
}

/// What `prepare` decided for one frame.
pub(super) struct ShadowPlan {
    /// View-projection of each sun map (one per cascade); empty without sun shadows.
    pub sun: Vec<Mat4>,
    /// Point and spot light shadow layers drawn this frame.
    pub layers: usize,
    /// Position and range of each point or spot light that got maps, for culling.
    pub lamps: Vec<(Vec3, f32)>,
}

/// Picks which point and spot lights get shadow maps (decision 0381). When every light that
/// asks fits in [`MAX_LOCAL_SHADOW_LAYERS`], all do, as before. Otherwise lights are taken
/// nearest and brightest first (`light_lists::score`, ties in id order) while they fit, and
/// each picked light's shadow strength (`fade`) rises from 0 at the score of the best light
/// left out to 1 at half again that score: a light about to lose or win its map has a faint
/// shadow, so nothing pops when the set changes.
pub(super) fn choose_casters(
    lights: &[crate::extract::LocalLightData],
    rt_shadows: bool,
    eye: Vec3,
    picked: &mut Vec<bool>,
    fade: &mut [f32],
) {
    let layers = |l: &crate::extract::LocalLightData| if l.cos_outer < -1.0 { 6 } else { 1 };
    picked.clear();
    picked.extend(lights.iter().map(|l| l.shadow.is_some() && !rt_shadows));
    let wanted: usize = lights
        .iter()
        .zip(picked.iter())
        .filter(|(_, p)| **p)
        .map(|(l, _)| layers(l))
        .sum();
    if wanted <= MAX_LOCAL_SHADOW_LAYERS {
        return;
    }
    let mut order = Vec::new();
    super::light_lists::priority_order(lights, eye, &mut order);
    let mut used = 0;
    let mut cut = 0.0f32;
    for &i in &order {
        let i = i as usize;
        if !picked[i] {
            continue;
        }
        let need = layers(&lights[i]);
        if used + need <= MAX_LOCAL_SHADOW_LAYERS {
            used += need;
        } else {
            picked[i] = false;
            cut = cut.max(super::light_lists::score(&lights[i], eye));
        }
    }
    if cut > 0.0 {
        for (i, f) in fade.iter_mut().enumerate().filter(|(i, _)| picked[*i]) {
            let x = (super::light_lists::score(&lights[i], eye) / cut - 1.0) / 0.5;
            let x = x.clamp(0.0, 1.0);
            *f = x * x * (3.0 - 2.0 * x);
        }
    }
}

impl Shadows {
    pub fn new(shared: &Shared, pbr_shader: &wgpu::ShaderModule) -> Self {
        let device = &shared.device;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        // Depth-only pass from the shadow-casting light: only the view group is used.
        let pipeline = super::pipelines::depth_pipeline(
            &shared.pipes,
            pbr_shader,
            &shared.view_layout,
            "vs_shadow",
            shadow_depth_state(),
            wgpu::MultisampleState::default(),
            (None, None), // both faces cast shadows; no color target
        );
        let one_sided = super::pipelines::depth_pipeline(
            &shared.pipes,
            pbr_shader,
            &shared.view_layout,
            "vs_shadow",
            shadow_depth_state(),
            wgpu::MultisampleState::default(),
            (Some(wgpu::Face::Back), None),
        );
        let masked = masked_shadow_pipeline(
            &shared.pipes,
            pbr_shader,
            &shared.view_layout,
            &shared.material_layout,
        );
        Self {
            sun: local_shadow_maps(device, 1, 1),
            local: local_shadow_maps(device, 1, 1),
            sampler,
            pipeline,
            one_sided,
            masked,
            local_info: Vec::new(),
            local_fade: Vec::new(),
            picked: Vec::new(),
        }
    }
}

impl Shadows {
    /// The depth pipelines a caster pass draws with (plain, one-sided, cut-out, and the given
    /// skinned one), for depth images other than the shadow maps (the roof map of REN-14).
    pub fn depth_pipelines<'a>(
        &'a self,
        skinned: &'a wgpu::RenderPipeline,
    ) -> (
        &'a wgpu::RenderPipeline,
        &'a wgpu::RenderPipeline,
        &'a wgpu::RenderPipeline,
        &'a wgpu::RenderPipeline,
    ) {
        (&self.pipeline, &self.one_sided, &self.masked.0, skinned)
    }
}

/// Sizes the maps for `frame`, writes their view-projections into the view buffer and `lu`.
/// Returns the plan and whether a map texture was replaced (group 1 must then be rebuilt).
pub(super) fn prepare(
    shadows: &mut Shadows,
    shared: &Shared,
    frame: &FrameData,
    views: &[(View, &Target)],
    rt_shadows: bool,
    lu: &mut LightsUniform,
) -> (ShadowPlan, bool) {
    let mut replaced = false;
    // Shadows: the first directional light, seen from the first view; one map, or
    // cascades split along the view (decision 0090).
    let sun: Vec<Mat4> = match (frame.shadows, frame.lights.first(), views.first()) {
        (Some(s), Some(light), Some((view, _))) if s.distance > 0.0 && !rt_shadows => {
            let resolution = s.resolution.clamp(256, 4096);
            let split = frame
                .cascades
                .and_then(|(count, far)| cascade_view_projs(light.direction, view, count, far, resolution));
            let maps: Vec<(Mat4, f32)> = split.unwrap_or_else(|| {
                let vp = shadow_view_proj(light.direction, view, s.distance, resolution);
                vec![(vp, 2.0 * s.distance / resolution as f32)]
            });
            lu.shadow_view_proj = mat(maps[0].0);
            for (k, (m, texel)) in maps.iter().enumerate() {
                if k > 0 {
                    lu.cascade_mats[k - 1] = mat(*m);
                }
                lu.cascade_offsets[k] = texel * 1.5;
            }
            lu.count[3] = maps.len() as u32;
            lu.post[1] = 1.0 / resolution as f32;
            lu.post[2] = s.softness.clamp(0.0, 4.0);
            lu.post[3] = maps[0].1 * 1.5;
            lu.count[2] |= FLAG_SHADOWS;
            let layers = maps.len() as u32;
            if shadows.sun.resolution != resolution || shadows.sun.layers != layers {
                shadows.sun = local_shadow_maps(&shared.device, resolution, layers);
                replaced = true;
            }
            let mats: Vec<Mat4> = maps.into_iter().map(|(m, _)| m).collect();
            shared.write_views(SUN_SHADOW_SLOT, &mats, frame.time);
            mats
        }
        _ => Vec::new(),
    };
    if sun.is_empty() && shadows.sun.resolution > 1 {
        // No sun shadows any more: give the map back.
        shadows.sun = local_shadow_maps(&shared.device, 1, 1);
        replaced = true;
    }
    // Point and spot light shadows (decisions 0065, 0381): which lights get maps, then
    // layers in light order; a point light needs six (one per cube face), a spot light one.
    let eye = views.first().map_or(Vec3::ZERO, |(v, _)| v.eye);
    let n = frame.local_lights.len();
    shadows.local_info.clear();
    shadows.local_info.resize(n, [-1.0, 0.0, 0.0, 0.0]);
    shadows.local_fade.clear();
    shadows.local_fade.resize(n, 1.0);
    choose_casters(
        &frame.local_lights,
        rt_shadows,
        eye,
        &mut shadows.picked,
        &mut shadows.local_fade,
    );
    let mut layer_mats: Vec<Mat4> = Vec::new();
    let mut layer_res = 0u32;
    let mut lamps = Vec::new();
    for (j, l) in frame.local_lights.iter().enumerate() {
        let Some((resolution, softness)) = l.shadow.filter(|_| shadows.picked[j]) else {
            continue;
        };
        let point = l.cos_outer < -1.0;
        let faces = local_shadow_view_projs(l, resolution);
        // Normal offset per meter of distance: about one texel of the map there.
        let half_tan = if point {
            1.0
        } else {
            l.cos_outer.clamp(0.01, 1.0).acos().tan()
        };
        shadows.local_info[j] = [
            layer_mats.len() as f32,
            2.0 * half_tan / resolution as f32,
            0.0,
            softness,
        ];
        layer_mats.extend(faces);
        layer_res = layer_res.max(resolution);
        lamps.push((l.position, l.range));
    }
    for ls in shadows.local_info.iter_mut().filter(|ls| ls[0] >= 0.0) {
        ls[2] = 1.0 / layer_res as f32;
    }
    // The uniform path's slots (16 or fewer lights; the clustered path reads `local_info`).
    for (j, info) in shadows.local_info.iter().take(MAX_LOCAL_LIGHTS).enumerate() {
        lu.local_shadow[j] = *info;
        lu.local_fade[j / 4][j % 4] = shadows.local_fade[j];
    }
    for (k, m) in layer_mats.iter().enumerate() {
        lu.shadow_mats[k] = mat(*m);
    }
    if layer_mats.is_empty() && shadows.local.resolution > 1 {
        // No light casts any more: give the maps back.
        shadows.local = local_shadow_maps(&shared.device, 1, 1);
        replaced = true;
    }
    if !layer_mats.is_empty() {
        let layers = layer_mats.len() as u32;
        if shadows.local.resolution != layer_res || shadows.local.layers < layers {
            shadows.local = local_shadow_maps(&shared.device, layer_res, layers);
            replaced = true;
        }
        shared.write_views(LOCAL_SHADOW_SLOT, &layer_mats, frame.time);
    }
    let plan = ShadowPlan {
        sun,
        layers: layer_mats.len(),
        lamps,
    };
    (plan, replaced)
}

/// One depth pass per sun map layer, then one per local light layer.
pub(super) fn draw(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    stats: &mut RenderStats,
) {
    let shadows = &r.shadows;
    let depth_pipelines = (
        &shadows.pipeline,
        &shadows.one_sided,
        &shadows.masked.0,
        &r.skinning.shadow_pipeline,
    );
    // Shadow maps keep their model draws as reused bundles (decision 0417) where indirect
    // draws may start past the first instance.
    let bundles = r.bundles_on.then_some((
        &r.bundles,
        &r.shared,
        super::bundles::BundleTarget {
            color: None,
            depth: SHADOW_FORMAT,
            depth_read_only: false,
            samples: 1,
            multiview: None,
        },
    ));
    let depth_pass = |encoder: &mut wgpu::CommandEncoder,
                      view: &wgpu::TextureView,
                      offset: u32,
                      sun_map: Option<usize>,
                      timer_label: &'static str,
                      stats: &mut RenderStats| {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: r.pass_timer.as_ref().and_then(|t| t.writes(timer_label)),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        plan.meshes.draw_depth(
            &mut pass,
            depth_pipelines,
            &r.shared.view_group,
            offset,
            sun_map,
            bundles,
            stats,
        );
        super::crowd::draw_shadow(r, &mut pass, &r.shared.view_group, offset, stats);
    };
    for (k, layer) in shadows
        .sun
        .per_layer
        .iter()
        .take(plan.shadows.sun.len())
        .enumerate()
    {
        let offset = ((SUN_SHADOW_SLOT + k as u64) * VIEW_STRIDE) as u32;
        const SUN: [&str; MAX_CASCADES] = ["sun shadow 0", "sun shadow 1", "sun shadow 2", "sun shadow 3"];
        depth_pass(encoder, layer, offset, Some(k), SUN[k], stats);
    }
    for (k, layer) in shadows
        .local
        .per_layer
        .iter()
        .take(plan.shadows.layers)
        .enumerate()
    {
        let offset = ((LOCAL_SHADOW_SLOT + k as u64) * VIEW_STRIDE) as u32;
        depth_pass(encoder, layer, offset, None, "local shadow", stats);
    }
}

/// Depth state of the shadow pass: biased against self-shadowing ("acne").
pub(crate) fn shadow_depth_state() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: SHADOW_FORMAT,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::LessEqual),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState {
            constant: 2,
            slope_scale: 2.0,
            clamp: 0.0,
        },
    }
}

/// A depth texture array of `layers` square maps of `resolution` texels.
pub(super) fn local_shadow_maps(device: &wgpu::Device, resolution: u32, layers: u32) -> LocalShadowMaps {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("local shadow maps"),
        size: wgpu::Extent3d {
            width: resolution,
            height: resolution,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SHADOW_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let array = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let per_layer = (0..layers)
        .map(|i| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: i,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    LocalShadowMaps {
        resolution,
        layers,
        array,
        per_layer,
    }
}

/// View-projection of the shadow-casting light: an orthographic box `distance` meters each
/// side of a point ahead of the camera, snapped to whole shadow texels so edges do not
/// shimmer as the camera moves.
pub(crate) fn shadow_view_proj(light_dir: Vec3, view: &View, distance: f32, resolution: u32) -> Mat4 {
    let d = light_dir.normalize_or(Vec3::NEG_Y);
    let forward = -view.view.inverse().z_axis.truncate().normalize_or(Vec3::NEG_Z);
    let center = view.eye + forward * distance * 0.5;
    let up = if d.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let rot = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, d, up);
    let c = rot.transform_point3(center);
    let texel = 2.0 * distance / resolution as f32;
    let (sx, sy) = ((c.x / texel).floor() * texel, (c.y / texel).floor() * texel);
    // Room behind the area for tall casters, in front for the area's depth.
    let depth = distance * 4.0;
    let light_view = Mat4::from_translation(-Vec3::new(sx, sy, c.z + depth)) * rot;
    let proj = glam::camera::rh::proj::directx::orthographic(
        -distance,
        distance,
        -distance,
        distance,
        0.0,
        2.0 * depth,
    );
    proj * light_view
}

/// Sun shadow cascades (decision 0090): the view from the camera's near plane to `far` is cut
/// into `count` slices (a blend of even and logarithmic splits), and each slice gets an
/// orthographic map around the sphere holding it. The sphere's size depends only on the slice,
/// not on where the camera looks, and its center snaps to whole texels, so edges do not
/// shimmer as the camera turns or moves. Returns each cascade's view-projection and the world
/// size of one texel, or `None` for a camera that is not a perspective one.
pub(crate) fn cascade_view_projs(
    light_dir: Vec3,
    view: &View,
    count: u32,
    far: f32,
    resolution: u32,
) -> Option<Vec<(Mat4, f32)>> {
    if view.proj.z_axis.w.abs() < 0.5 {
        return None; // orthographic: one map
    }
    let count = (count as usize).clamp(2, MAX_CASCADES);
    let inv = (view.proj * view.view).inverse();
    let corners = |z: f32| {
        [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
            .map(|(x, y)| inv.project_point3(Vec3::new(x, y, z)))
    };
    let (near_c, far_c) = (corners(0.0), corners(1.0));
    let depth = |p: Vec3| -view.view.transform_point3(p).z;
    let (near, cam_far) = (depth(near_c[0]), depth(far_c[0]));
    if !(near > 0.0 && cam_far > near) {
        return None;
    }
    // Not `clamp`: a camera whose far plane is under twice its near plane has no such range.
    let far = far.max(near * 2.0).min(cam_far);
    let split = |i: usize| {
        let f = i as f32 / count as f32;
        let log = near * (far / near).powf(f);
        let even = near + (far - near) * f;
        0.75 * log + 0.25 * even
    };
    let at = |d: f32| {
        let t = (d - near) / (cam_far - near);
        [0, 1, 2, 3].map(|k| near_c[k].lerp(far_c[k], t))
    };
    let d = light_dir.normalize_or(Vec3::NEG_Y);
    let up = if d.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let rot = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, d, up);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let (a, b) = (at(split(i)), at(split(i + 1)));
        let pts = [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]];
        let center = pts.iter().copied().sum::<Vec3>() / 8.0;
        let radius = pts.iter().map(|p| p.distance(center)).fold(0.0f32, f32::max);
        // Round up so float noise in the corners cannot change the size frame to frame.
        let radius = (radius * 16.0).ceil() / 16.0;
        let texel = 2.0 * radius / resolution as f32;
        let c = rot.transform_point3(center);
        let (sx, sy) = ((c.x / texel).floor() * texel, (c.y / texel).floor() * texel);
        // Room behind the slice for casters between it and the sun.
        let back = radius + far;
        let light_view = Mat4::from_translation(-Vec3::new(sx, sy, c.z + back)) * rot;
        let proj = glam::camera::rh::proj::directx::orthographic(
            -radius,
            radius,
            -radius,
            radius,
            0.0,
            back + radius,
        );
        out.push((proj * light_view, texel));
    }
    Some(out)
}

/// View-projections of a local light's shadow maps (decision 0065): six 90-degree faces
/// for a point light (+x, -x, +y, -y, +z, -z, matching `local_shadow_factor` in
/// `pbr.wgsl`), one cone-wide perspective for a spot light. Faces are widened by two texels
/// so the 3x3 filter does not run off their edges.
pub(crate) fn local_shadow_view_projs(light: &crate::extract::LocalLightData, resolution: u32) -> Vec<Mat4> {
    let near = (light.range * 0.002).clamp(0.02, 0.1);
    let pad = 1.0 + 4.0 / resolution as f32;
    let eye = light.position;
    let look = |dir: Vec3, up: Vec3, half_tan: f32| {
        let proj = glam::camera::rh::proj::directx::perspective(
            2.0 * (half_tan * pad).atan(),
            1.0,
            near,
            light.range,
        );
        proj * glam::camera::rh::view::look_at_mat4(eye, eye + dir, up)
    };
    if light.cos_outer < -1.0 {
        [
            (Vec3::X, Vec3::Y),
            (Vec3::NEG_X, Vec3::Y),
            (Vec3::Y, Vec3::Z),
            (Vec3::NEG_Y, Vec3::Z),
            (Vec3::Z, Vec3::Y),
            (Vec3::NEG_Z, Vec3::Y),
        ]
        .into_iter()
        .map(|(d, up)| look(d, up, 1.0))
        .collect()
    } else {
        let d = light.direction.normalize_or(Vec3::NEG_Y);
        let up = if d.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
        let half_tan = light.cos_outer.clamp(0.01, 1.0).acos().tan();
        vec![look(d, up, half_tan)]
    }
}

/// Shadow pipeline of cut-out parts (decision 0280): like the plain one, plus a fragment
/// stage that drops texels under the material's cutoff. Groups: view, empty, material.
fn masked_shadow_pipeline(
    pipes: &crate::pipeline_maker::PipelineMaker,
    shader: &wgpu::ShaderModule,
    view_layout: &wgpu::BindGroupLayout,
    material_layout: &wgpu::BindGroupLayout,
) -> (wgpu::RenderPipeline, wgpu::BindGroup) {
    let device = &pipes.device;
    let empty_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("empty"),
        entries: &[],
    });
    let empty = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("empty"),
        layout: &empty_layout,
        entries: &[],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("cut-out shadow"),
        bind_group_layouts: &[Some(view_layout), Some(&empty_layout), Some(material_layout)],
        immediate_size: 0,
    });
    let mesh_attrs = MESH_ATTRS;
    let pipeline = pipes.render(&wgpu::RenderPipelineDescriptor {
        label: Some("cut-out shadow"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_shadow_masked"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<MeshVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &mesh_attrs,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<InstanceData>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &INSTANCE_ATTRS,
                }),
            ],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(shadow_depth_state()),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_shadow_masked"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        multiview_mask: None,
        cache: None,
    });
    (pipeline, empty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::LocalLightData;

    fn lamp(x: f32, point: bool, shadow: bool) -> LocalLightData {
        LocalLightData {
            position: Vec3::new(x, 1.0, 0.0),
            radiance: Vec3::ONE,
            range: 5.0,
            direction: Vec3::NEG_Y,
            cos_inner: if point { -2.0 } else { 0.9 },
            cos_outer: if point { -3.0 } else { 0.8 },
            shadow: shadow.then_some((256, 1.0)),
        }
    }

    fn choose(lights: &[LocalLightData], eye: Vec3) -> (Vec<bool>, Vec<f32>) {
        let (mut picked, mut fade) = (Vec::new(), vec![1.0; lights.len()]);
        choose_casters(lights, false, eye, &mut picked, &mut fade);
        (picked, fade)
    }

    #[test]
    fn every_caster_that_fits_casts_at_full_strength() {
        // Four point lights (24 layers) and a light without CastShadows.
        let lights: Vec<_> = (0..4)
            .map(|i| lamp(i as f32 * 10.0, true, true))
            .chain([lamp(50.0, true, false)])
            .collect();
        let (picked, fade) = choose(&lights, Vec3::new(100.0, 0.0, 0.0));
        assert_eq!(picked, vec![true, true, true, true, false]);
        assert!(fade.iter().all(|f| *f == 1.0));
    }

    #[test]
    fn over_budget_the_nearest_win_and_the_last_ones_fade() {
        // Six point lights want 36 layers: the four nearest the eye get maps. The fifth is
        // only a little farther than the fourth.
        let lights: Vec<_> = [0.0, 3.0, 6.0, 9.0, 9.5, 15.0]
            .iter()
            .map(|&x| lamp(x, true, true))
            .collect();
        let eye = Vec3::new(0.0, 1.0, 0.0);
        let (picked, fade) = choose(&lights, eye);
        assert_eq!(picked, vec![true, true, true, true, false, false]);
        // The nearest are far above the cut and cast fully; the fourth is close to the fifth
        // and casts a faint shadow, so nothing pops when they swap.
        assert_eq!(fade[0], 1.0);
        assert!(fade[3] < fade[2] && fade[3] < 1.0, "{fade:?}");
        // Spot lights take one layer each, so they fill what point lights leave: three points
        // and two spots take 20 layers, the next point does not fit, the far spot does.
        let mixed: Vec<_> = [
            (0.0, true),
            (3.0, true),
            (6.0, true),
            (7.0, false),
            (8.0, false),
            (9.0, true),
            (40.0, false),
        ]
        .iter()
        .map(|&(x, point)| lamp(x, point, true))
        .collect();
        let (picked, _) = choose(&mixed, eye);
        assert_eq!(picked, vec![true, true, true, true, true, false, true]);
    }

    #[test]
    fn ray_traced_shadows_need_no_maps() {
        let lights = [lamp(0.0, true, true)];
        let (mut picked, mut fade) = (Vec::new(), vec![1.0]);
        choose_casters(&lights, true, Vec3::ZERO, &mut picked, &mut fade);
        assert_eq!(picked, vec![false]);
    }
}

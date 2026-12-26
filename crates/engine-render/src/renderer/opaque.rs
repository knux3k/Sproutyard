//! Opaque and cut-out models (decision 0405). `prepare` culls and groups the frame's static
//! instances (decision 0300: in parallel chunks) into one instanced [`DrawCall`] per group,
//! `upload` writes them to the instance buffer once see-through draws are ordered, and `draw`
//! records the opaque draws into a view.
//!
//! `Instances` owns the instance buffer and every array reused from frame to frame. The draw
//! calls `prepare` returns borrow only the model cache, so the renderer can keep changing
//! other passes' state while it holds them.

use super::meshes::{DrawCall, Phase};
use super::models::{
    GpuModel, InstanceData, ModelCache, PARAM_NORMAL_MAP, copy_value, instance_material, part_look,
};
use super::shadows::ShadowPlan;
use super::shared::{BuildFast, Shared, mat, write_gathered};
use super::surfaces::gives_normal_map;
use super::{At, FramePlan, MAX_CASCADES, RenderStats, Renderer, Target, game_shader, variants};
use crate::extract::{FrameData, View};
use engine_core::spatial::RenderLayers;
use glam::{Mat4, Vec3};
use std::collections::HashMap;

/// Mesh draws are split into about this many chunks, shared out over the thread pool.
const PREPARE_CHUNKS: usize = 16;
/// ... but never fewer draws per chunk than this: below it handing a chunk over costs more
/// than it saves.
const PREPARE_MIN_DRAWS: usize = 128;

/// Which shadow maps a draw group casts into: every one, the sun's only (a model on a
/// shadow-casting lamp's entity, which would block its own light), or none
/// (`BulkDraw.no_shadows`). In this order, so groups sort as when this was a lamp flag.
pub(super) const CASTS_ALL: u8 = 0;
pub(super) const CASTS_NO_LAMPS: u8 = 1;
pub(super) const CASTS_NONE: u8 = 2;

/// Draw group lookup key: model address, part, material overridden, shadow maps it casts
/// into, level of detail, game shader slot, look (decision 0107), entity surface (decision
/// 0401), render layers (decision 0414).
type FastKey = (
    usize,
    usize,
    bool,
    u8,
    usize,
    Option<u32>,
    variants::Look,
    Option<u32>,
    u32,
);

/// Where a frame's static instances live (decision 0304): each prepare chunk's own array, then
/// the bulk draws' array. An instance is named by one `u32`, the source number in the top
/// [`Sources::SOURCE_BITS`] bits and the index in that source below them.
struct Sources<'a>(Vec<&'a [InstanceData]>);

impl Sources<'_> {
    /// Bits for the source number: room for `PREPARE_CHUNKS` chunks and the bulk array.
    const SOURCE_BITS: u32 = 5;
    const INDEX_BITS: u32 = 32 - Self::SOURCE_BITS;
    const INDEX_MASK: u32 = (1 << Self::INDEX_BITS) - 1;

    /// The name of instance `index` of source `source`. An index needs at most 27 bits: 2^27
    /// instances of 112 bytes would be a 15 GB buffer, past every device's buffer limit.
    fn tag(source: usize, index: usize) -> u32 {
        ((source as u32) << Self::INDEX_BITS) | (index as u32 & Self::INDEX_MASK)
    }

    fn get(&self, tag: u32) -> &InstanceData {
        &self.0[(tag >> Self::INDEX_BITS) as usize][(tag & Self::INDEX_MASK) as usize]
    }
}

const _: () = assert!(PREPARE_CHUNKS < 1 << Sources::SOURCE_BITS);

/// One chunk of prepared mesh instances, in draw order, with the chunk's own group numbers.
#[derive(Default)]
struct Chunk {
    insts: Vec<InstanceData>,
    meta: Vec<ChunkMeta>,
    /// The chunk's groups in first-seen order: key, and the draw (within the chunk) that
    /// first used it, for the asset name.
    groups: Vec<(FastKey, u32)>,
    group_of: HashMap<FastKey, u32, BuildFast>,
    culled: u32,
    /// Of `culled` and the shadow-only instances, those hidden by occluders (decision 0418).
    occluded: u32,
    /// What part `p` of the last draw that had one worked out, by part number (decision
    /// 0416): runs of draws of one model repeat it part by part, so most parts skip the
    /// material lookup and the group map.
    memo: Vec<Option<PartMemo>>,
}

impl Chunk {
    fn clear(&mut self) {
        self.insts.clear();
        self.meta.clear();
        self.groups.clear();
        self.group_of.clear();
        self.culled = 0;
        self.occluded = 0;
        self.memo.clear();
    }
}

/// See [`Chunk::memo`]: a part's material and group for a model, `Material` and `Tint`.
#[derive(Clone, Copy)]
struct PartMemo {
    model: usize,
    material: Option<engine_core::spatial::Material>,
    tint: Option<[f32; 4]>,
    base_color: [f32; 4],
    params: [f32; 4],
    look: variants::Look,
    /// The group the part last went into, with its key (chunk group numbers).
    group: (FastKey, u32),
}

/// Grouping and culling facts of one prepared instance.
struct ChunkMeta {
    /// Index into the chunk's `groups`.
    group: u32,
    class: crate::cull::Class,
    maps: u8,
}

/// The instance buffer and the arrays reused from frame to frame: fresh multi-megabyte
/// allocations every frame cost more in page faults than filling them does.
#[derive(Default)]
pub(super) struct Instances {
    pub buffer: Option<wgpu::Buffer>,
    /// Bulk draws' instances in frame order (the last of the `Sources`).
    raw: Vec<InstanceData>,
    /// The group of each instance, in frame order.
    gid: Vec<u32>,
    /// For each place in the instance buffer, the frame-order instance that goes there
    /// (decision 0108).
    src_of: Vec<u32>,
    /// Instances by group, gathered only for ray-traced frames, which read them on the CPU.
    pub traced: Vec<InstanceData>,
    /// Per-chunk results of preparing mesh instances in parallel; the first `used` are this
    /// frame's.
    chunks: Vec<Chunk>,
    used: usize,
    /// The culling class of each instance, in frame order, with the sun shadow maps it
    /// touches (bit per map, decision 0102).
    class_of: Vec<(crate::cull::Class, u8)>,
    /// Upload memory for `buffer`, kept from frame to frame (decision 0416).
    staging: super::staging::Staging,
    /// This frame's bulk draw parts' copies, measured in parallel, one list per part in
    /// frame order.
    bulk_parts: Vec<Vec<BulkCopy>>,
    /// One draw's instances in view while they are put near to far (decision 0905): sort
    /// key, instance name, sun shadow map bits; and the arrays that keep tied ones in frame
    /// order.
    near_first: NearFirst,
    /// Opaque draws put their instances near to far (decision 0905; off by default).
    pub sort_near_first: bool,
}

/// A draw's instances while they are put near to far (sort key, instance name, sun shadow
/// map bits) and the arrays that keep tied ones in frame order (decision 0905).
type NearFirst = (Vec<(u64, u32, u8)>, super::near_first::Ties);

/// One copy of a bulk draw's part, measured on a job thread before it is grouped.
#[derive(Clone, Copy)]
struct BulkCopy {
    occluded: bool,
    /// Its level of detail, instance data, culling class and sun shadow maps; `None` when
    /// it draws nowhere.
    place: Option<(usize, InstanceData, (crate::cull::Class, u8))>,
}

/// Fewer bulk copies than this in a frame are measured on this thread: waking the pool
/// costs more than they do.
const BULK_PARALLEL_MIN: usize = 2048;

/// A draw with more instances in view than this keeps them in frame order (decision 0905):
/// sorting a meadow's tens of thousands of grass copies would cost milliseconds a frame.
const NEAR_FIRST_MAX: u32 = 4096;

impl Instances {
    /// Empty arrays; `near_first` puts opaque draws' instances near to far (decision 0905).
    pub fn new(near_first: bool) -> Self {
        Self {
            sort_near_first: near_first,
            ..Default::default()
        }
    }

    /// This frame's instances by their place in the instance buffer, read on the CPU.
    pub fn placed(&self) -> Placed<'_> {
        Placed {
            sources: sources(&self.chunks[..self.used], &self.raw),
            src_of: &self.src_of,
        }
    }
}

/// See [`Instances::placed`].
pub(super) struct Placed<'s> {
    sources: Sources<'s>,
    src_of: &'s [u32],
}

impl Placed<'_> {
    /// The instance at place `k` of the instance buffer.
    pub fn get(&self, k: u32) -> &InstanceData {
        self.sources.get(self.src_of[k as usize])
    }
}

fn sources<'s>(chunks: &'s [Chunk], raw: &'s [InstanceData]) -> Sources<'s> {
    Sources(
        chunks
            .iter()
            .map(|c| c.insts.as_slice())
            .chain(std::iter::once(raw))
            .collect(),
    )
}

/// A frame's static mesh draws.
pub(super) struct Meshes<'a> {
    pub calls: Vec<DrawCall<'a>>,
    /// `calls[..first_blended]` are opaque or cut out; the rest are see-through.
    pub first_blended: usize,
}

/// Depth images of the frame's largest occluders, one per view, in view order (decision 0418).
///
/// An occluder is a static part of a mesh draw with an occluder shape, drawn exactly as its
/// shape says: its own opaque material or an opaque override (no cut-out, no blending), no game
/// shader (which may move vertices or discard), no entity surface or `SeeThrough`, default
/// render layers, inside a view at full detail. The `most` largest on screen are drawn, in a
/// stable order. `game_slot` is `prepare`'s filter of game shader slots.
fn occlusion_maps(
    models: &ModelCache,
    frame: &FrameData,
    (views, view_layers): (&[(View, &Target)], &[u32]),
    culler: &crate::cull::Culler,
    (width, min_size, most): (u32, f32, u32),
    game_slot: &dyn Fn(Option<u32>) -> Option<u32>,
) -> Vec<crate::occlusion::DepthMap> {
    // (screen size, draw, part, part to world, both faces drawn)
    let mut found: Vec<(f32, u32, u32, Mat4, bool)> = Vec::new();
    let mut last_model: Option<(&str, &GpuModel)> = None;
    for (d, draw) in frame.meshes.iter().enumerate() {
        if game_slot(draw.shader).is_some()
            || draw.surface.is_some()
            || draw.layers != RenderLayers::MODEL_DEFAULT
            || super::see_through::slot(frame, draw.entity) != 0.0
        {
            continue;
        }
        let model = match last_model {
            Some((name, m)) if std::ptr::eq(name.as_ptr(), draw.asset.as_ptr()) || name == &*draw.asset => m,
            _ => match models.get(&*draw.asset) {
                Some(Ok(m)) => {
                    last_model = Some((&*draw.asset, m));
                    m
                }
                _ => continue,
            },
        };
        for (p, part) in model.parts.iter().enumerate() {
            if part.occluder.is_none() || part.deform.is_some() {
                continue;
            }
            let look = part_look(model, part, draw.material.as_ref(), draw.tint);
            if look.blended() || look.masked {
                continue;
            }
            let local = match (&draw.pose, part.node) {
                (Some(pose), Some(n)) if n < pose.nodes.len() => Mat4::from_cols_array(&pose.nodes[n]),
                _ => part.transform,
            };
            let model_m = draw.world * local;
            let sphere = part.bounds.transformed(&model_m);
            // Level 0 only: a reduced level's surface is not the shape's.
            if culler.classify(&sphere, 1 + part.lods.len()) != (crate::cull::Class::Seen, 0) {
                continue;
            }
            let size = culler.screen_size(&sphere);
            if size >= min_size {
                let both = look.variant as usize & variants::DOUBLE_SIDED != 0;
                found.push((size, d as u32, p as u32, model_m, both));
            }
        }
    }
    // Largest first; ties in frame order, so the same occluders are drawn on every run.
    found.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    found.truncate(most as usize);
    let mut clip = crate::occlusion::Clip::default();
    views
        .iter()
        .enumerate()
        .map(|(i, (v, _))| {
            let mut map = crate::occlusion::DepthMap::new(v.proj * v.view, &v.proj, width);
            if view_layers
                .get(i)
                .is_none_or(|l| l & RenderLayers::MODEL_DEFAULT != 0)
            {
                for &(_, d, p, model_m, both) in &found {
                    let shape = models
                        .get(&*frame.meshes[d as usize].asset)
                        .and_then(|m| m.as_ref().ok())
                        .and_then(|m| m.parts[p as usize].occluder.as_ref());
                    if let Some(shape) = shape {
                        map.draw(shape, &model_m, both, &mut clip);
                    }
                }
            }
            map.finish();
            map
        })
        .collect()
}

/// Culls and groups the frame's static instances; the draw calls borrow the model cache.
/// `settings`: culling on, levels of detail wanted, ray-traced frame, and the level of detail
/// debug view (decision 0420: each instance's level goes into its flag bits).
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare<'a>(
    inst: &mut Instances,
    (models, plain_material, game, surfaces): (
        &'a ModelCache,
        &'a wgpu::BindGroup,
        Option<&'a game_shader::GameShading>,
        &'a super::surfaces::Surfaces,
    ),
    frame: &FrameData,
    (views, view_layers): (&[(View, &Target)], &[u32]),
    shadows: &ShadowPlan,
    (culling, lod_wanted, rt, debug_lod): (bool, bool, bool, bool),
    stats: &mut RenderStats,
) -> Meshes<'a> {
    let Instances {
        raw,
        gid,
        src_of,
        chunks,
        used,
        class_of,
        bulk_parts,
        near_first,
        sort_near_first: sorted,
        ..
    } = inst;
    // Instances, grouped by (model, part, material source) so every group is one
    // instanced draw. Groups are kept in a stable order (key order) and instances within
    // a group in entity order (with `sort_near_first`, those in view near to far where
    // that cannot change a pixel, decision 0905), so frames are reproducible.
    // Pass 1 writes every instance once, in frame order, with its group number; pass 2
    // scatters them into one buffer ordered by group key. The model lookup and the group
    // lookup are skipped while the key repeats (entities come sorted by id, so runs of
    // the same model are the common case).
    // (asset, part, material overridden, shadow maps it casts into (`CASTS_*`), level of
    // detail) ..., game shader material slot (decision 0181), material look (decision 0280),
    // entity surface (decision 0401), render layers (decision 0414; last, so a frame without
    // `RenderLayers` groups and orders its draws as before)
    type Key<'k> = (
        &'k str,
        usize,
        bool,
        u8,
        usize,
        Option<u32>,
        variants::Look,
        Option<u32>,
        u32,
    );
    let game_slot = |slot: Option<u32>| slot.filter(|&s| game.is_some_and(|g| g.draw(s).is_some()));
    // Lookup by model address (no string compares or hashing per instance); `keys[g]` keeps
    // each group's full key, and groups are put in key order after the loop, so draw order
    // is the same as before and the same on every run.
    type Fast = FastKey;
    let mut group_of: HashMap<Fast, u32, BuildFast> = HashMap::default();
    let mut keys: Vec<Key> = Vec::new();
    let culler = {
        let vps: Vec<Mat4> = views.iter().map(|(v, _)| v.proj * v.view).collect();
        // Lights with shadow maps this frame (decision 0381); cloned because the culler
        // owns its list and the plan is read again by the shadow pass.
        let lamps = shadows.lamps.clone();
        let lod = frame.lod.filter(|_| lod_wanted);
        // Filter taps (softness texels), the normal offset (1.5 texels), the 3x3 filter's
        // own texel and a margin, in clip units (2 per map width).
        let pad = frame.shadows.map_or(0.0, |s| {
            (2.0 * s.softness.clamp(0.0, 4.0) + 8.0) / s.resolution.clamp(256, 4096) as f32
        });
        crate::cull::Culler::new(culling, &vps, &shadows.sun, lamps, lod)
            .with_shadow_receivers(&vps, &shadows.sun, pad)
            .keeping_all(rt)
            .with_projection_scale(views.first().map_or(1.0, |(v, _)| v.proj.y_axis.y))
    };
    // Occlusion culling (decision 0418): the frame's largest occluders into one small depth
    // image per view, before the chunks test against them.
    let culler = match frame.occlusion {
        Some(settings) if culler.culls_shadow_maps() => {
            let maps = occlusion_maps(models, frame, (views, view_layers), &culler, settings, &game_slot);
            culler.with_occlusion(maps)
        }
        _ => culler,
    };
    // Which passes draw each instance (`cull::Class`), parallel to `gid`.
    class_of.clear();
    // Scratch arrays live across frames: fresh multi-megabyte allocations every frame
    // cost more in page faults than filling them does.
    raw.clear();
    gid.clear();
    // Mesh instances are prepared in parallel (decision 0300): each chunk of draws is culled,
    // transformed, given its material and grouped on rayon's pool of long-lived threads
    // (decision 0303: starting threads every frame cost more than the work) into its own
    // reused arrays; then the chunks are appended in order and their groups mapped to the
    // frame's on this thread, so the result is the same as one pass in draw order.
    let chunk_len = frame.meshes.len().div_ceil(PREPARE_CHUNKS).max(PREPARE_MIN_DRAWS);
    let wanted = frame.meshes.len().div_ceil(chunk_len);
    chunks.resize_with(wanted.max(chunks.len()), Chunk::default);
    *used = wanted;
    let prepare = |chunk: &mut Chunk, draws: &[crate::extract::MeshDraw]| {
        // Work on a local copy and store it back at the end: the chunks sit next to each
        // other in memory, and pushing through `chunk` from several threads would make them
        // fight over the same cache lines.
        let mut out = std::mem::take(chunk);
        out.clear();
        let mut last_model: Option<(&str, &GpuModel)> = None;
        for (d, draw) in draws.iter().enumerate() {
            let model = match last_model {
                Some((name, m))
                    if std::ptr::eq(name.as_ptr(), draw.asset.as_ptr()) || name == &*draw.asset =>
                {
                    m
                }
                _ => match models.get(&*draw.asset) {
                    Some(Ok(m)) => {
                        last_model = Some((&*draw.asset, m));
                        m
                    }
                    _ => continue,
                },
            };
            let shader = game_slot(draw.shader);
            for (p, part) in model.parts.iter().enumerate() {
                if part.deform.is_some() {
                    continue; // skinned or morphed: drawn by the deforming pass
                }
                // An animated pose moves parts hanging from animated nodes (props on bones).
                let local = match (&draw.pose, part.node) {
                    (Some(pose), Some(n)) if n < pose.nodes.len() => Mat4::from_cols_array(&pose.nodes[n]),
                    _ => part.transform,
                };
                let model_m = draw.world * local;
                let sphere = part.bounds.transformed(&model_m);
                let (class, level, occluded) = culler.classify_occluded(&sphere, 1 + part.lods.len(), || {
                    crate::occlusion::box_corners(part.extent.0, part.extent.1, &model_m)
                });
                out.occluded += u32::from(occluded);
                if class == crate::cull::Class::Hidden {
                    out.culled += 1;
                    continue;
                }
                let model_at = std::ptr::from_ref(model) as usize;
                if out.memo.len() <= p {
                    out.memo.resize(p + 1, None);
                }
                // The part's material and look depend only on the model, part, `Material`
                // and `Tint`: reuse them while those repeat.
                let memo = match out.memo[p] {
                    Some(m) if m.model == model_at && m.material == draw.material && m.tint == draw.tint => m,
                    _ => {
                        let (base_color, params) = instance_material(model, part, draw.material, draw.tint);
                        PartMemo {
                            model: model_at,
                            material: draw.material,
                            tint: draw.tint,
                            base_color,
                            params,
                            look: part_look(model, part, draw.material.as_ref(), draw.tint),
                            group: (Default::default(), u32::MAX),
                        }
                    }
                };
                let (base_color, mut params) = (memo.base_color, memo.params);
                if draw.surface.is_some() && gives_normal_map(frame, draw.surface) {
                    params[3] = (params[3] as u32 | PARAM_NORMAL_MAP as u32) as f32;
                }
                if debug_lod {
                    params[3] += lod_bits(level);
                }
                params[3] += super::models::decal_bit(frame, draw.entity);
                out.insts.push(InstanceData {
                    model: mat(model_m),
                    base_color,
                    params,
                    // w: the `SeeThrough` slot (REN-9), 0 for most instances.
                    emissive: draw
                        .emissive
                        .extend(super::see_through::slot(frame, draw.entity))
                        .to_array(),
                });
                let fast = (
                    model_at,
                    p,
                    draw.material.is_some(),
                    if draw.lamp { CASTS_NO_LAMPS } else { CASTS_ALL },
                    level,
                    shader,
                    memo.look,
                    draw.surface,
                    draw.layers,
                );
                // Groups numbered within the chunk; the merge maps them to frame groups.
                let local = match memo.group {
                    (f, g) if g != u32::MAX && f == fast => g,
                    _ => {
                        let n = out.groups.len() as u32;
                        *out.group_of.entry(fast).or_insert_with(|| {
                            out.groups.push((fast, d as u32));
                            n
                        })
                    }
                };
                out.memo[p] = Some(PartMemo {
                    group: (fast, local),
                    ..memo
                });
                out.meta.push(ChunkMeta {
                    group: local,
                    class,
                    maps: culler.shadow_maps(&sphere, class == crate::cull::Class::Seen),
                });
            }
        }
        *chunk = out;
    };
    let parts = &mut chunks[..wanted];
    if wanted > 1 {
        use rayon::prelude::*;
        parts
            .par_iter_mut()
            .zip(frame.meshes.par_chunks(chunk_len))
            .for_each(|(out, draws)| prepare(out, draws));
    } else if let Some(out) = parts.first_mut() {
        prepare(out, &frame.meshes);
    }
    let mut to_frame: Vec<u32> = Vec::new();
    for (c, chunk) in chunks[..wanted].iter().enumerate() {
        stats.culled += chunk.culled;
        stats.occluded += chunk.occluded;
        to_frame.clear();
        for &(fast, d) in &chunk.groups {
            let n = group_of.len() as u32;
            to_frame.push(*group_of.entry(fast).or_insert_with(|| {
                let asset = &*frame.meshes[c * chunk_len + d as usize].asset;
                let (_, p, o, l, lv, sl, lk, sf, ly) = fast;
                keys.push((asset, p, o, l, lv, sl, lk, sf, ly));
                n
            }));
        }
        gid.extend(chunk.meta.iter().map(|m| to_frame[m.group as usize]));
        class_of.extend(chunk.meta.iter().map(|m| (m.class, m.maps)));
    }
    // Bulk copies are measured (placed, culled, given a level and shadow maps) on rayon's
    // pool, one list per bulk draw part, and grouped on this thread in frame order, so the
    // instance buffer is the same as from one pass: a meadow's 58,000 grass copies took
    // 7 ms of one thread to measure.
    // (bulk draw, its model, part)
    let mut items: Vec<(usize, &GpuModel, usize)> = Vec::new();
    let mut copies = 0;
    for (bi, bulk) in frame.bulk.iter().enumerate() {
        let Some(Ok(model)) = models.get(&bulk.asset) else {
            continue;
        };
        for (p, part) in model.parts.iter().enumerate() {
            // A skinned game mesh is drawn by the deforming pass (decision 0185).
            if part.deform.is_none() {
                items.push((bi, model, p));
                copies += bulk.transforms.len();
            }
        }
    }
    let measure = |out: &mut Vec<BulkCopy>, &(bi, model, p): &(usize, &GpuModel, usize)| {
        out.clear();
        let bulk = &frame.bulk[bi];
        let part = &model.parts[p];
        let (base_color, params) = instance_material(model, part, bulk.material, None);
        let identity = part.transform == Mat4::IDENTITY;
        let levels = 1 + part.lods.len();
        out.reserve(bulk.transforms.len());
        for (i, t) in bulk.transforms.iter().enumerate() {
            let world = Mat4::from_cols_array(&[
                t[0], t[1], t[2], 0.0, t[3], t[4], t[5], 0.0, t[6], t[7], t[8], 0.0, t[9], t[10], t[11], 1.0,
            ]);
            let model_m = if identity { world } else { world * part.transform };
            let sphere = part.bounds.transformed(&model_m);
            let (class, level, occluded) = culler.classify_occluded(&sphere, levels, || {
                crate::occlusion::box_corners(part.extent.0, part.extent.1, &model_m)
            });
            // A copy that casts no shadow and is outside every view draws nowhere.
            if class == crate::cull::Class::Hidden
                || (bulk.no_shadows && class == crate::cull::Class::ShadowOnly)
            {
                out.push(BulkCopy {
                    occluded,
                    place: None,
                });
                continue;
            }
            let (emissive, bit) = copy_value(bulk, i);
            let data = InstanceData {
                model: mat(model_m),
                base_color,
                params: [
                    params[0],
                    params[1],
                    params[2],
                    params[3] + bit + if debug_lod { lod_bits(level) } else { 0.0 },
                ],
                emissive,
            };
            let maps = if bulk.no_shadows {
                0
            } else {
                culler.shadow_maps(&sphere, class == crate::cull::Class::Seen)
            };
            out.push(BulkCopy {
                occluded,
                place: Some((level, data, (class, maps))),
            });
        }
    };
    // As many lists as this frame has parts: a scene with fewer keeps no lists it no longer
    // uses (each list keeps its capacity, the size of its part's copies, between frames).
    bulk_parts.truncate(items.len());
    bulk_parts.resize_with(items.len(), Vec::new);
    let lists = &mut bulk_parts[..];
    if items.len() > 1 && copies >= BULK_PARALLEL_MIN {
        use rayon::prelude::*;
        lists
            .par_iter_mut()
            .zip(items.par_iter())
            .for_each(|(out, item)| measure(out, item));
    } else {
        for (out, item) in lists.iter_mut().zip(&items) {
            measure(out, item);
        }
    }
    raw.reserve(copies);
    gid.reserve(copies);
    class_of.reserve(copies);
    for (list, &(bi, model, p)) in lists.iter().zip(&items) {
        let bulk = &frame.bulk[bi];
        let part = &model.parts[p];
        let shader = game_slot(bulk.shader.as_ref().map(|_| game_shader::bulk_slot(frame, bi)));
        let look = part_look(model, part, bulk.material.as_ref(), None);
        let mut last: Option<(usize, u32)> = None;
        for copy in list {
            stats.occluded += u32::from(copy.occluded);
            let Some((level, data, class)) = copy.place else {
                stats.culled += 1;
                continue;
            };
            let g = match last {
                Some((l, g)) if l == level => g,
                _ => {
                    let key = (
                        bulk.asset.as_str(),
                        p,
                        bulk.material.is_some(),
                        if bulk.no_shadows { CASTS_NONE } else { CASTS_ALL },
                        level,
                        shader,
                        look,
                        None,
                        RenderLayers::MODEL_DEFAULT,
                    );
                    let fast = (
                        std::ptr::from_ref(model) as usize,
                        p,
                        key.2,
                        key.3,
                        level,
                        shader,
                        look,
                        None,
                        RenderLayers::MODEL_DEFAULT,
                    );
                    let n = group_of.len() as u32;
                    let g = *group_of.entry(fast).or_insert_with(|| {
                        keys.push(key);
                        n
                    });
                    last = Some((level, g));
                    g
                }
            };
            raw.push(data);
            gid.push(g);
            class_of.push(class);
        }
    }
    // Group order = key order; counts give each group's start in the final buffer.
    // Within a group, instances inside a view come first (views draw that prefix) and
    // shadow-only casters after them.
    let mut counts = vec![0u32; group_of.len()];
    let mut seen_counts = vec![0u32; group_of.len()];
    for (&g, &(c, _)) in gid.iter().zip(class_of.iter()) {
        counts[g as usize] += 1;
        if c == crate::cull::Class::Seen {
            seen_counts[g as usize] += 1;
        }
    }
    let mut start_of = vec![0u32; group_of.len()];
    let mut shadow_start_of = vec![0u32; group_of.len()];
    let mut calls = Vec::with_capacity(group_of.len());
    let mut at = 0u32;
    // Backdrop game shaders (`// @backdrop`, decision 0714) go after every other group, so
    // the depth test drops their hidden pixels before their shader runs.
    let backdrop: Vec<bool> = keys
        .iter()
        .map(|k| {
            k.5.and_then(|s| game.and_then(|gs| gs.draw(s)))
                .is_some_and(|(g, _)| g.options.backdrop)
        })
        .collect();
    let order = draw_order(&keys, &backdrop);
    for g in order {
        let (asset, p, overridden, casts_into, level, slot, look, surface, layers) = keys[g as usize];
        let Some(Ok(model)) = models.get(asset) else {
            continue;
        };
        let part = &model.parts[p];
        let m = part.material.min(model.materials.len() - 1);
        let own = surface
            .and_then(|s| frame.surfaces.get(s as usize))
            .and_then(|look| surfaces.group(model, m, overridden, look));
        let material = match own {
            Some(group) => group,
            None if overridden => plain_material,
            None => &model.materials[m].0,
        };
        let (n, seen) = (counts[g as usize], seen_counts[g as usize]);
        start_of[g as usize] = at;
        shadow_start_of[g as usize] = at + seen;
        let indices = match level.checked_sub(1).and_then(|l| part.lods.get(l)) {
            Some((buffer, count)) => (buffer, *count),
            None => (&part.indices, part.index_count),
        };
        stats.instances += seen;
        stats.triangles += (indices.1 / 3) as u64 * seen as u64;
        stats.culled += n - seen;
        calls.push(DrawCall {
            lamp: casts_into == CASTS_NO_LAMPS,
            casts: casts_into != CASTS_NONE,
            part,
            material,
            indices,
            instances: at..at + n,
            seen,
            cascades: Default::default(),
            game: slot.and_then(|s| game.and_then(|gs| gs.draw(s))),
            look,
            layers,
        });
        at += n;
    }
    // Only indices move here (decision 0108): `src_of[place]` names the instance for each
    // place in the buffer, and the instances themselves are copied once, in buffer order,
    // straight into the upload memory below. The shadow map bits follow their instance into
    // its final place. The instances stay where they were made (decision 0304): each chunk's
    // own array, then `raw` for bulk draws; a `src_of` entry is a source number and an index
    // in it (`Sources`), so nothing is gathered into one array first.
    let sources = sources(&chunks[..wanted], raw);
    src_of.clear();
    src_of.resize(gid.len(), 0);
    let mut maps_at = vec![0u8; gid.len()];
    let (mut next, mut next_shadow) = (start_of, shadow_start_of);
    // Frame order runs through the sources in turn; `source` and `base` follow it.
    let (mut source, mut base) = (0usize, 0usize);
    for (i, (&g, &(c, maps))) in gid.iter().zip(class_of.iter()).enumerate() {
        while i - base >= sources.0.get(source).map_or(usize::MAX, |s| s.len()) {
            base += sources.0[source].len();
            source += 1;
        }
        let slot = if c == crate::cull::Class::Seen {
            &mut next[g as usize]
        } else {
            &mut next_shadow[g as usize]
        };
        src_of[*slot as usize] = Sources::tag(source, i - base);
        maps_at[*slot as usize] = maps;
        *slot += 1;
    }
    if *sorted {
        sort_near_first(&calls, (src_of, &mut maps_at), (&sources, near_first), views);
    }
    // Sun shadow maps draw only the casters inside them (decision 0102): each map gets a copy
    // of those instances after the main ones, one range per draw. Without this every map drew
    // every caster, so four cascades cost about four times the scene's triangles. The test is
    // against the map's own clip volume, so the maps come out the same texel for texel.
    // Only draws that cast into the sun maps get copies (see `MeshCalls::draw`).
    let casts = |c: &DrawCall| match c.game {
        _ if !c.casts => false,
        Some((g, _)) => {
            g.options.blend == engine_core::shader::ShaderBlend::Opaque && g.options.casts_shadows()
        }
        None => !c.look.blended(),
    };
    let maps = shadows.sun.len().min(MAX_CASCADES);
    // Each casting draw's casters per map, (first, last, count), found in one sweep over its
    // instances for all maps at once (decision 0416) rather than one sweep per map.
    let mut runs: Vec<[(u32, u32, u32); MAX_CASCADES]> = Vec::with_capacity(calls.len());
    if culler.culls_shadow_maps() {
        for call in calls.iter() {
            let mut r = [(u32::MAX, 0u32, 0u32); MAX_CASCADES];
            if casts(call) {
                for i in call.instances.clone() {
                    let bits = maps_at[i as usize];
                    for (k, run) in r.iter_mut().enumerate().take(maps) {
                        if bits & (1u8 << k) != 0 {
                            run.0 = run.0.min(i);
                            run.1 = i;
                            run.2 += 1;
                        }
                    }
                }
            }
            runs.push(r);
        }
    }
    for (k, bit) in (0..maps).map(|k| (k, 1u8 << k)) {
        for (c, call) in calls.iter_mut().enumerate().filter(|(_, c)| casts(c)) {
            if !culler.culls_shadow_maps() {
                call.cascades[k] = call.instances.clone();
                continue;
            }
            // A map whose casters in this draw are one unbroken run of its instances draws
            // that run where it already is (decision 0303); otherwise they are copied after
            // the main ones. Same instances in the same order either way.
            let (first, last, count) = runs[c][k];
            if count == 0 {
                call.cascades[k] = 0..0;
            } else if last - first + 1 == count {
                call.cascades[k] = first..last + 1;
            } else {
                let start = src_of.len() as u32;
                for i in first..last + 1 {
                    if maps_at[i as usize] & bit != 0 {
                        src_of.push(src_of[i as usize]);
                    }
                }
                call.cascades[k] = start..src_of.len() as u32;
            }
        }
    }
    let first_blended = calls.len();
    Meshes { calls, first_blended }
}

/// Puts each opaque or cut-out draw's instances in view near to far (decision 0905), so the
/// depth test drops more hidden pixels before the lit shader runs. Depth is along the mean
/// forward axis of the views that look the first one's way (the centre of the eyes for a
/// stereo pair; camera shots after the eyes do not count), of each instance's bounding
/// sphere centre; equal depths keep frame order, and so do instances whose boxes can meet
/// (`near_first::Ties`), so pictures are the ones frame order draws. Draw order, ranges and batching stay as
/// they are; see-through and blended game shader draws keep frame order (their own sort and
/// ties depend on it), and so do shadow-only instances.
fn sort_near_first(
    calls: &[DrawCall],
    (src_of, maps_at): (&mut [u32], &mut [u8]),
    (sources, (scratch, ties)): (&Sources, &mut NearFirst),
    views: &[(View, &Target)],
) {
    let Some(((first, _), rest)) = views.split_first() else {
        return;
    };
    // The eyes of a pair look nearly the same way; views that look elsewhere (camera shots,
    // another camera) would bend the mean axis, so only views within about 25 degrees of the
    // first count.
    let forward = |v: &View| v.view.row(2).truncate();
    let (sum, n) = rest
        .iter()
        .filter(|(v, _)| forward(v).dot(forward(first)) > 0.9)
        .fold((first.view.row(2), 1.0f32), |(a, n), (v, _)| {
            (a + v.view.row(2), n + 1.0)
        });
    let axis = sum / n;
    // How far apart along the view two surfaces at depth `d` can be and still get the same
    // depth value (a few steps of `Depth32Float`, decision 0905): `d * d / near` per unit of
    // the buffer in perspective, the depth range in orthographic views.
    let p = first.proj;
    let steps = 4.0 * f32::EPSILON;
    let depth_step = |d: f32| {
        if p.z_axis.w != 0.0 {
            steps * d * d * (p.z_axis.z / p.w_axis.z).abs()
        } else {
            steps / p.z_axis.z.abs().max(f32::MIN_POSITIVE)
        }
    };
    for call in calls {
        let opaque = match call.game {
            Some((g, _)) => g.options.blend == engine_core::shader::ShaderBlend::Opaque,
            None => !call.look.blended(),
        };
        if !opaque || call.seen < 2 || call.seen > NEAR_FIRST_MAX {
            continue;
        }
        let seen = call.instances.start as usize..(call.instances.start + call.seen) as usize;
        let c = call.part.bounds.center.extend(1.0);
        scratch.clear();
        scratch.extend(seen.clone().map(|k| {
            let tag = src_of[k];
            let centre = Mat4::from_cols_array_2d(&sources.get(tag).model) * c;
            // View space looks down -z: the depth grows away from the eyes.
            let depth = -axis.dot(centre);
            // Names grow in frame order, so they break ties as before.
            (
                (u64::from(super::near_first::sortable(depth)) << 32) | u64::from(tag),
                tag,
                maps_at[k],
            )
        }));
        scratch.sort_unstable_by_key(|e| e.0);
        // Instances whose surfaces can meet keep frame order between them, so the depth test
        // keeps the same one where they share a depth. Each box grows by a few steps of the
        // depth buffer at its far side, so surfaces too close to tell apart there count.
        let extent = call.part.extent;
        ties.keep(scratch, |tag| {
            let m = Mat4::from_cols_array_2d(&sources.get(tag).model);
            let (lo, hi) = super::near_first::world_box(extent, &m);
            let far = -axis.dot(((lo + hi) * 0.5).extend(1.0)) + (hi - lo).length() * 0.5;
            let grow = Vec3::splat(depth_step(far));
            (lo - grow, hi + grow)
        });
        for (k, &(_, tag, maps)) in seen.zip(scratch.iter()) {
            src_of[k] = tag;
            maps_at[k] = maps;
        }
    }
}

/// Level `level` in an instance's flag bits for the level of detail view (decision 0420):
/// above the flags, at `PARAM_LOD_SHIFT` in `pbr.wgsl`, at most 7.
fn lod_bits(level: usize) -> f32 {
    (level.min(7) << 3) as f32
}

/// Group draw order: key order, with backdrop groups after all the others (decision 0714).
fn draw_order<K: Ord>(keys: &[K], backdrop: &[bool]) -> Vec<u32> {
    let mut order: Vec<u32> = (0..keys.len() as u32).collect();
    order.sort_unstable_by(|&a, &b| {
        let (a, b) = (a as usize, b as usize);
        (backdrop[a], &keys[a]).cmp(&(backdrop[b], &keys[b]))
    });
    order
}

/// Starts writing the instances to the instance buffer in buffer order (and, for ray-traced
/// frames, keeps a gathered copy the tracer reads on the CPU). The copy into the buffer is
/// recorded into `encoder` now; the returned upload's parts are filled with [`fill`], on the
/// thread pool while the passes are recorded (decision 0416), and finished before submit.
/// `None` when there is nothing left to fill.
pub(super) fn upload(
    inst: &mut Instances,
    shared: &Shared,
    rt: bool,
    encoder: &mut wgpu::CommandEncoder,
) -> Option<super::staging::Upload> {
    let Instances {
        buffer,
        raw,
        src_of,
        traced,
        chunks,
        used,
        staging,
        ..
    } = inst;
    traced.clear();
    let sources = sources(&chunks[..*used], raw);
    if rt {
        traced.extend(src_of.iter().map(|&i| *sources.get(i)));
    }
    // Storage too: ray-traced hits read the hit instance's material (decision 0093).
    let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE;
    const SIZE: usize = size_of::<InstanceData>();
    let started = staging.start(&shared.device, encoder, buffer, (src_of.len(), SIZE), usage);
    if started.is_none() && !src_of.is_empty() {
        // Upload memory that cannot be mapped (not expected): the queue's own keeps the
        // frame right.
        let bytes = |i| bytemuck::cast::<_, [u8; SIZE]>(*sources.get(i));
        write_gathered(&shared.device, &shared.queue, buffer, (src_of, bytes), usage);
    }
    started
}

/// Fills part `k` of this frame's instance upload: the instances at places
/// `k * FILL_PART ..` of the buffer.
pub(super) fn fill(mut part: wgpu::BufferViewMut, k: usize, placed: &Placed) {
    const SIZE: usize = size_of::<InstanceData>();
    let first = k * super::staging::FILL_PART;
    let (slots, _) = part.slice(..).into_chunks::<SIZE>();
    for (n, dst) in slots.into_iter().enumerate() {
        dst.write(bytemuck::cast::<_, [u8; SIZE]>(*placed.get((first + n) as u32)));
    }
}

/// The opaque and cut-out draws, lit, into a view.
pub(super) fn draw(
    _r: &Renderer,
    plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    plan.meshes.draw_lit(
        pass,
        (&plan.lit.pbr, plan.skinned_lit),
        at.group,
        at.offset,
        plan.lights_group,
        (at.target, Phase::Opaque, at.layers),
        stats,
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn backdrop_groups_draw_after_every_other_group_in_key_order() {
        // Names that sort before the others still draw last when they are backdrops.
        let keys = ["a_sky", "b_ground", "c_far_hills", "d_crate"];
        let backdrop = [true, false, true, false];
        assert_eq!(super::draw_order(&keys, &backdrop), vec![1, 3, 0, 2]);
        assert_eq!(super::draw_order(&keys, &[false; 4]), vec![0, 1, 2, 3]);
    }
}

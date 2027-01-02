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
//! renderer's simplifier when the bake is first drawn. Past the mid edge copies are image
//! cards (decision 0469, `crowd_atlas.rs`): two triangles each from an atlas drawn from the bake
//! on its first frame, cross-faded with the mid mesh over [`CARD_FADE`] past `mid`. A crowd
//! with `CrowdFarMesh`, or whose atlas does not fit, keeps the far mesh.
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
    BulkDrawContext, CrowdCopies, CrowdCopy, CrowdDraw, CrowdDrawHooks, CrowdLooks, RenderLayers,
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
    /// Far copies are image cards (no `CrowdFarMesh`).
    pub cards: bool,
    /// What its copies' look values mean (`CrowdLooks`, decision 0824), if it has one.
    pub looks: Option<CrowdLooks>,
    /// The part library its near and mid copies draw with (`CrowdParts`, decision 0834).
    pub parts: Option<String>,
    /// The library its mid copies draw with instead (`CrowdMidParts`, decision 0993).
    pub mid_parts: Option<String>,
    pub copies: Vec<CrowdCopy>,
    /// Its bodies up close (`BodyCharacter`, decision 0839): always near copies, each posed by
    /// its own character.
    pub characters: Vec<CharacterDraw>,
}

/// A full character drawn as a near copy of its crowd.
#[derive(Debug, Clone, PartialEq)]
pub struct CharacterDraw {
    /// The entity itself.
    pub entity: u64,
    pub world: glam::Mat4,
    pub pose: std::sync::Arc<engine_core::spatial::Pose>,
    pub character: engine_core::spatial::BodyCharacter,
    /// Its parts held off it (decision 0840).
    pub eased: Vec<engine_core::spatial::EasedPart>,
}

impl CharacterDraw {
    /// Its look as a copy's. Where it stands is in its palette.
    fn copy(&self) -> CrowdCopy {
        let c = &self.character;
        CrowdCopy {
            tint: c.tint,
            second: c.second,
            patch: c.patch,
            patch_place: c.patch_place,
            hide: c.hide,
            body: c.body,
            ..CrowdCopy::default()
        }
    }
}

/// Gives each character to its crowd; those of a crowd that is not shown are dropped with it.
pub(crate) fn place_characters(crowds: &mut [CrowdFrame], characters: Vec<CharacterDraw>) {
    for c in characters {
        if let Ok(i) = crowds.binary_search_by_key(&c.character.crowd.0, |f| f.entity) {
            crowds[i].characters.push(c);
        }
    }
}

/// Collects every shown `CrowdDraw` in scene-id order, then runs the crowd hooks with the
/// same frame context bulk draws get. Copies a hook gives for an entity without a shown
/// `CrowdDraw` are dropped.
pub(crate) fn extract(
    world: &bevy_ecs::world::World,
    camera: Option<&CameraData>,
    alpha: f32,
    out: &mut Vec<CrowdFrame>,
) {
    use engine_core::active::Off;
    use engine_core::scene::SceneId;
    use engine_core::spatial::{CrowdFarMesh, Hidden};
    let Some(mut q) = world.try_query::<(bevy_ecs::entity::Entity, &SceneId, &CrowdDraw)>() else {
        return;
    };
    let hides = world.components().component_id::<Hidden>().is_some();
    let offs = world.components().component_id::<Off>().is_some();
    let far_meshes = world.components().component_id::<CrowdFarMesh>().is_some();
    let with_looks = world.components().component_id::<CrowdLooks>().is_some();
    let with_parts = world
        .components()
        .component_id::<engine_core::spatial::CrowdParts>()
        .is_some();
    let with_mid_parts = world
        .components()
        .component_id::<engine_core::spatial::CrowdMidParts>()
        .is_some();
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
            cards: !(far_meshes && world.get::<CrowdFarMesh>(e).is_some()),
            // A few names and rectangles: copied so the frame owns what it draws.
            looks: if with_looks {
                world.get::<CrowdLooks>(e).cloned()
            } else {
                None
            },
            parts: if with_parts {
                world
                    .get::<engine_core::spatial::CrowdParts>(e)
                    .map(|p| p.library.clone())
            } else {
                None
            },
            mid_parts: if with_mid_parts {
                world
                    .get::<engine_core::spatial::CrowdMidParts>(e)
                    .map(|p| p.library.clone())
            } else {
                None
            },
            // A scene's own list is short (large crowds come from hooks), so copying it is cheap.
            copies: draw.copies.clone(),
            characters: Vec::new(),
        });
    }
    out.sort_by_key(|c| c.entity);
    let Some(hooks) = world.get_resource::<CrowdDrawHooks>() else {
        return;
    };
    let camera = camera.map(|c| c.world);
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
/// 76 bytes, so 10,000 copies upload about 0.76 MB a frame: the vertex stage builds the
/// transform from position, scale, up and yaw, so the CPU does no trigonometry per copy.
/// Today's fields (60 bytes), then the look block (decision 0824): 4-byte lanes with fixed
/// meanings, so later per-copy values are new lanes after these, never moved ones.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub(crate) struct CrowdInstance {
    /// Position x, y, z and uniform scale.
    pub(super) place: [f32; 4],
    /// Yaw in radians, A's frame blend, B's frame blend, B's weight. A card: yaw, frame blend,
    /// unused, how much of the card shows.
    pub(super) motion: [f32; 4],
    /// Pose image first slots (A before, A after, B before, B after). A card: the atlas cells
    /// of its two frames from direction 0. An atlas cell being drawn: A's two, then the cell's
    /// top-left pixel.
    pub(super) frames: [u32; 4],
    /// Tint as 8-bit unsigned normalized red, green, blue; alpha is how much of a mid copy
    /// shows while it cross-fades into its card (255: all).
    pub(super) tint: [u8; 4],
    /// The way the copy stands, a unit vector as 16-bit signed normalized x, y, z (decision
    /// 0763; 16 bits keep the feet within a fraction of a millimetre of the ground); w unused.
    pub(super) up: [i16; 4],
    /// The look block, lanes: 0 the second colour as 8-bit red, green, blue and strength;
    /// 1 the fade (bits 0 to 7, 255 all shown), the patch number (8 to 15, 0 none) and its
    /// place (16 to 23), how strongly its edges shine (24 to 31, a held part, decision 0840); 2 on meshes the model parts hidden (bit per part, the first 32), on
    /// cards the parts the second colour takes; 3 on meshes a shaped copy's first palette entry
    /// plus one (0 not shaped, decision 0832), on cards the body index.
    pub(super) look: [u32; 4],
}

pub(super) const CROWD_ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    3 => Float32x4, 4 => Float32x4, 9 => Uint32x4, 7 => Unorm8x4, 14 => Snorm16x4, 15 => Uint32x4
];

/// The look block of a copy with no look: white at strength 0, all shown, no patch, nothing
/// hidden. Its draw is today's, pixel for pixel.
pub(super) const PLAIN_LOOK: [u32; 4] = [0x00ff_ffff, 255, 0, 0];

/// Most model parts a look can name (one bit each in a 32-bit lane).
pub(crate) const LOOK_PARTS: usize = 32;

/// A copy's look block. `looks` is its crowd's meaning of the values: without it only the fade
/// is drawn. `hidden` turns the copy's hide bits into part bits; `second` is the lane-2 value
/// of a card (the parts the second colour takes), `None` on meshes.
fn look_lanes(copy: &CrowdCopy, looks: Option<&LooksMeaning>, card: bool) -> [u32; 4] {
    let unorm = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let fade = unorm(1.0 - copy.faded);
    let Some(m) = looks else {
        return [PLAIN_LOOK[0], fade, 0, copy.body];
    };
    let c = copy.second;
    let second = unorm(c.r) | unorm(c.g) << 8 | unorm(c.b) << 16 | unorm(c.a) << 24;
    if card {
        return [second, fade, m.second_parts, copy.body];
    }
    let mut hidden = 0u32;
    let mut bits = copy.hide;
    while bits != 0 {
        let k = bits.trailing_zeros() as usize;
        hidden |= m.hide_map.get(k).copied().unwrap_or(0);
        bits &= bits - 1;
    }
    [
        second,
        fade | copy.patch.min(255) << 8 | copy.patch_place.min(255) << 16,
        hidden,
        copy.body,
    ]
}

/// `up` as the instance holds it: normalized, +Y when it has no length.
pub(super) fn packed_up(up: engine_core::spatial::Vec3) -> [i16; 4] {
    let len = (up.x * up.x + up.y * up.y + up.z * up.z).sqrt();
    // NaN fails the comparison too, so a broken up stands on +Y.
    if len.partial_cmp(&1e-12) != Some(std::cmp::Ordering::Greater) {
        return [0, i16::MAX, 0, 0];
    }
    let q = |v: f32| ((v / len).clamp(-1.0, 1.0) * 32767.0).round() as i16;
    [q(up.x), q(up.y), q(up.z), 0]
}

/// What differs per mesh part (matches `CrowdPartU` in `crowd.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct PartUniform {
    base_color: [f32; 4],
    params: [f32; 4],
    slot: [u32; 4],
}

/// A crowd's `CrowdLooks` on the GPU (matches `CrowdLooksU` in `crowd.wgsl`): the patch strip's
/// count, the parts the second colour takes (bits), the places' count, and the places as
/// rectangles of texture coordinates (corner, size). 272 bytes per crowd with looks.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct LooksUniform {
    info: [u32; 4],
    places: [[f32; 4]; engine_core::spatial::CROWD_PATCH_PLACES],
}

/// What a crowd's `CrowdLooks` means for its bake's model: part bits, worked out when the
/// looks or the bake change, not per copy.
#[derive(Debug, Default, PartialEq)]
pub(super) struct LooksMeaning {
    /// The parts (of the first [`LOOK_PARTS`]) the second colour takes.
    pub(super) second_parts: u32,
    /// Per hide bit, the parts it hides.
    hide_map: [u32; engine_core::spatial::CROWD_HIDE_PARTS],
}

/// The part bits of `looks` over a model whose parts are named `names` (in part order), and
/// the names it gives that no part of the first [`LOOK_PARTS`] has.
fn looks_meaning(looks: &CrowdLooks, names: &[String]) -> (LooksMeaning, Vec<String>) {
    let mut missing = Vec::new();
    let mut bits = |name: &str| -> u32 {
        let m = names
            .iter()
            .take(LOOK_PARTS)
            .enumerate()
            .filter(|(_, n)| n.as_str() == name)
            .fold(0u32, |m, (i, _)| m | 1 << i);
        if m == 0 {
            missing.push(name.to_string());
        }
        m
    };
    let second_parts = looks.second_parts.iter().fold(0, |m, n| m | bits(n));
    let mut hide_map = [0u32; engine_core::spatial::CROWD_HIDE_PARTS];
    for (slot, name) in hide_map.iter_mut().zip(&looks.hide_parts) {
        *slot = bits(name);
    }
    (
        LooksMeaning {
            second_parts,
            hide_map,
        },
        missing,
    )
}

/// A crowd's looks on the GPU: its pose image group with its patches and places.
pub(super) struct GpuLooks {
    /// The bake and looks it was made for; made again when either changes.
    bake: String,
    looks: CrowdLooks,
    pub(super) meaning: LooksMeaning,
    /// Group 3 of the crowd pipelines with this crowd's patches and places.
    group: wgpu::BindGroup,
    /// Kept with the group that reads them.
    _patches: wgpu::TextureView,
    _uniform: wgpu::Buffer,
}

/// Group 3 of the crowd pipelines: the bake's pose image and part uniforms, a patch strip and
/// a looks uniform.
fn pose_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    (poses, parts): (&wgpu::Buffer, &wgpu::Buffer),
    patches: &wgpu::TextureView,
    looks: &wgpu::Buffer,
    palette: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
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
                    buffer: parts,
                    offset: 0,
                    size: std::num::NonZeroU64::new(size_of::<PartUniform>() as u64),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(patches),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: looks.as_entire_binding(),
            },
            // Shaped copies' palette (decision 0831); a blank one for bakes without a body.
            wgpu::BindGroupEntry {
                binding: 4,
                resource: palette.as_entire_binding(),
            },
        ],
    })
}

/// Bytes between two parts' uniforms: the dynamic offset alignment every device accepts.
pub(super) const PART_STRIDE: u64 = 256;

/// Share of `mid` past it over which a mid copy cross-fades into its image card (decision
/// 0469): a copy at `mid * (1 + CARD_FADE)` or farther is only a card.
pub(crate) const CARD_FADE: f32 = 0.1;

/// Share of a mesh's size the simplifier may move the mid mesh's surface.
const MID_ERROR: f32 = 0.03;
/// The same for the far mesh, seen only small.
const FAR_ERROR: f32 = 0.08;

/// How one mesh part of a crowd model is drawn.
pub(super) struct CrowdPart {
    /// First pose image slot of the part: its skin's first joint, or its rigid node's slot.
    /// `None`: the bake does not move it (a rigid part on a node the bake left out), not drawn.
    pub(super) slot: Option<u32>,
    /// Skin attributes of a rigid part (every vertex fully on slot offset 0); skinned parts
    /// use their own from the model cache.
    rigid_skin: Option<wgpu::Buffer>,
    /// Index buffers and counts of the mid and far meshes; `None` draws the full mesh.
    levels: [Option<(wgpu::Buffer, u32)>; 2],
}

/// A bake on the GPU.
pub(super) struct GpuBake {
    /// The bake's clip table, rate and slots; its pose image is dropped once uploaded.
    pub(super) bake: CrowdBake,
    /// The model's name in the model cache: the bake file's folder joined with its model.
    model: String,
    /// The pose image and the part uniforms (one `PART_STRIDE` entry per part), with no
    /// patches and no looks: what crowds without `CrowdLooks` draw with.
    pub(super) group: wgpu::BindGroup,
    poses: wgpu::Buffer,
    part_uniforms: wgpu::Buffer,
    pub(super) parts: Vec<CrowdPart>,
    /// Each part's glTF node name, which `CrowdLooks` names parts by (empty: none).
    part_names: Vec<String>,
    /// Where its image cards lie (`None`: they do not fit, far copies keep the far mesh), and
    /// the atlas once drawn (on the first frame its model is loaded).
    pub(super) plan: Option<engine_assets::crowd::CardAtlas>,
    /// Why it has no card layout (said in a warning while a crowd that wants cards draws it).
    miss: Option<engine_assets::crowd::CardMiss>,
    pub(super) cards: Option<super::crowd_atlas::GpuCards>,
    /// The body section on the GPU (`anim_bake_body`), whose copies may be shaped.
    pub(super) body: Option<super::bodies::GpuBody>,
    /// Per clip, the same clip at other stances ([`CrowdBake::stance_bands`]).
    bands: Vec<Vec<(f32, u32)>>,
    /// A clip of each baked cycle: standing, walking, running.
    cycles: [Option<u32>; 3],
    /// Per slot, the node of the model it follows.
    slot_nodes: Vec<u32>,
}

impl GpuBake {
    /// The legs its copies may step, when it was baked with them.
    fn legs(&self) -> Option<&engine_assets::body_walk::BodyGait> {
        self.bake.body.as_ref()?.gait.as_ref()
    }

    /// `copy` playing its clip at the two baked stances round its own (decision 0838), or `None`
    /// when the clip has one stance only or the copy blends two clips already.
    fn by_stance(&self, copy: &CrowdCopy, stance: f32) -> Option<CrowdCopy> {
        if copy.blend > 0.0 {
            return None;
        }
        let bands = self.bands.get(copy.clip as usize)?;
        let (clip, blend_clip, blend) = engine_assets::crowd::stances_around(bands, stance)?;
        Some(CrowdCopy {
            clip,
            blend_clip,
            blend,
            ..*copy
        })
    }

    /// `copy` as a copy without a palette of its own shows it: a walking one plays the baked
    /// cycle nearest to how it steps at the same place in the stride, any other its clip at the
    /// nearest stance. `None`: as it is.
    fn by_clip(&self, copy: &CrowdCopy, stance: f32) -> Option<CrowdCopy> {
        let nearest = |clip: u32| {
            self.bands
                .get(clip as usize)?
                .iter()
                .min_by(|a, b| (a.0 - stance).abs().total_cmp(&(b.0 - stance).abs()))
        };
        if let Some(w) = copy.walk.as_ref().filter(|_| self.legs().is_some()) {
            let rank = usize::from(w.froude > 0.003) + usize::from(w.froude > 0.9);
            let &(_, clip) = nearest(self.cycles[rank]?)?;
            return Some(CrowdCopy {
                clip,
                blend: 0.0,
                phase: w.cycle,
                speed: 0.0,
                ..*copy
            });
        }
        let &(_, clip) = nearest(copy.clip)?;
        (clip != copy.clip).then_some(CrowdCopy { clip, ..*copy })
    }
}

/// The stance of a copy with body `body`: the table's, or the bake's own.
fn stance_of(
    bake: &GpuBake,
    table: Option<&std::sync::Arc<Vec<engine_core::spatial::Body>>>,
    body: u32,
) -> f32 {
    match table.and_then(|t| t.get(body as usize)).filter(|_| body != 0) {
        Some(b) => f32::from(b.stance) / 65535.0,
        None => bake.legs().map_or(0.0, |g| g.stance),
    }
}

/// How a copy that walks steps, as the shaping pass is told.
fn walk_step(
    copy: &CrowdCopy,
    w: &engine_core::spatial::CrowdWalk,
    weight: f32,
    stance: f32,
) -> engine_assets::body_walk::WalkStep {
    let c = engine_core::gait::cycle_at(w.froude, weight);
    engine_assets::body_walk::WalkStep {
        cycle: w.cycle,
        stride: w.stride,
        spin: w.spin,
        froude: w.froude,
        duty: c.duty,
        shift: c.shift,
        lift: c.lift,
        crouch: c.crouch,
        bob: c.bob,
        arms: w.arms,
        stance,
        slope: copy.slope(w.ground),
        // The pass makes it from the body's own record.
        plan: None,
    }
}

/// The pipelines, built on the first frame that has a crowd.
pub(super) struct CrowdPass {
    pub(super) layout: wgpu::BindGroupLayout,
    /// What a group without looks binds: a white texel and a looks uniform of zeros.
    blank_patches: wgpu::TextureView,
    plain_looks: wgpu::Buffer,
    /// What bakes without a body bind as their palette (never read).
    blank_palette: wgpu::Buffer,
    lit: variants::VariantPipelines,
    shadow: wgpu::RenderPipeline,
    /// Group 3 of the parts pipelines: the crowd group plus the frame's copies in storage, and
    /// the pipelines whose instances are copy indices (decision 0848).
    parts_layout: wgpu::BindGroupLayout,
    parts_lit: variants::VariantPipelines,
    parts_shadow: wgpu::RenderPipeline,
    /// The crowd shader (pbr.wgsl with crowd.wgsl), kept for the atlas pipeline.
    pub(super) shader: wgpu::ShaderModule,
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
    /// This frame's characters (decision 0839): each one's first palette entry, over all crowds,
    /// and the look and entry of those of the crowd being prepared. Kept for their room.
    character_palettes: Vec<Option<u32>>,
    near_characters: Vec<(CrowdCopy, u32, u32)>,
    /// Part bytes of a character with parts held off it (scratch).
    eased_row: Vec<u8>,
    bakes: BTreeMap<String, Result<GpuBake, String>>,
    pass: Option<CrowdPass>,
    /// The atlas and card pipelines (decision 0469), built when a bake's atlas is first drawn.
    cards: Option<super::crowd_atlas::CardPass>,
    instances: Option<wgpu::Buffer>,
    calls: Vec<CrowdCall>,
    /// Per crowd of the frame with cards: its index and its cards' instances.
    card_calls: Vec<(usize, std::ops::Range<u32>)>,
    /// Bake file of each crowd of the frame (calls name crowds by index).
    frame_bakes: Vec<String>,
    /// Per crowd of the frame, its entity when it draws with looks of its own.
    frame_looks: Vec<Option<u64>>,
    /// Crowds with `CrowdLooks`, by entity.
    looks: BTreeMap<u64, GpuLooks>,
    /// Shaped copies (decision 0831): the palette, the records and this frame's jobs.
    pub(super) bodies: super::bodies::Bodies,
    /// Part libraries (decision 0834), by file.
    libraries: BTreeMap<String, Result<super::body_parts::GpuLibrary, String>>,
    /// Per crowd of the frame, the library it draws its near and mid copies with, and its
    /// middle library if it has one (decision 0993).
    frame_libraries: Vec<[Option<String>; 2]>,
    /// This frame's part draws, and the buffer their instances are drawn from.
    parts: super::body_parts::PartLists,
    part_buffer: Option<wgpu::Buffer>,
    mid_row: super::body_parts::MidRow,
    // Scratch kept between frames so a steady crowd allocates nothing.
    built: Vec<CrowdInstance>,
    levels: Levels,
    clocks: Vec<ClipClock>,
}

/// Copies of one crowd by level: near, mid, far mesh, card. Each entry is a copy's index and
/// how much of it shows, 0 to 255: a mid copy fading out keeps that share, and its card in
/// the card list (the same copy) carries the same number and shows the rest.
type Levels = [Vec<(u32, u8)>; 4];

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
pub(super) fn reduced(
    indices: &[u32],
    positions: &[[f32; 3]],
    share: f32,
    error: f32,
    lock_border: bool,
) -> Option<Vec<u32>> {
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
        if lock_border {
            meshopt::SimplifyOptions::LockBorder
        } else {
            meshopt::SimplifyOptions::None
        },
        None,
    );
    if out.is_empty() || out.len() * 10 > indices.len() * 9 {
        return None;
    }
    Some(meshopt::optimize_vertex_cache(&out, positions.len()))
}

#[cfg(not(feature = "lod"))]
pub(super) fn reduced(_: &[u32], _: &[[f32; 3]], _: f32, _: f32, _: bool) -> Option<Vec<u32>> {
    None
}

impl Crowds {
    /// Records the shaping pass for this frame's body copies (decision 0831).
    pub(super) fn shape(
        &mut self,
        shared: &super::shared::Shared,
        timer: Option<&crate::pass_timer::PassTimer>,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let bakes = &self.bakes;
        let lookup = |file: &str| {
            bakes
                .get(file)
                .and_then(|b| b.as_ref().ok())
                .and_then(|b| b.body.as_ref())
        };
        self.bodies
            .dispatch(&shared.pipes, &shared.queue, lookup, timer, encoder);
    }

    /// Reads and uploads a bake and its reduced meshes (once per file); the error a bad file
    /// or a model that does not match it gives.
    fn load(
        device: &wgpu::Device,
        pass: &CrowdPass,
        bodies: &mut super::bodies::Bodies,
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
                reduced(&indices, &p.mesh.positions, share, error, false).map(|ix| {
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
        let body = bake.body.as_ref().map(|b| super::bodies::GpuBody::new(device, b));
        let palette = if body.is_some() {
            bodies.palette(device)
        } else {
            &pass.blank_palette
        };
        let group = pose_group(
            device,
            &pass.layout,
            (&poses, &part_uniforms),
            &pass.blank_patches,
            &pass.plain_looks,
            palette,
        );
        let part_names = data
            .parts
            .iter()
            .map(|p| {
                p.node
                    .and_then(|n| data.rig.nodes.get(n))
                    .map(|n| n.name.clone())
                    .unwrap_or_default()
            })
            .collect();
        // The card atlas's layout needs every posed vertex, so it is worked out before the
        // pose image is dropped; it is drawn once the model is on the GPU.
        let (plan, miss) = match engine_assets::crowd::card_atlas(&bake, &data.parts) {
            Ok(plan) => (Some(plan), None),
            Err(miss) => (None, Some(miss)),
        };
        let joints = data.rig.skins.iter().flat_map(|s| &s.joints).map(|&j| j as u32);
        let slot_nodes = joints.chain(bake.nodes.iter().copied()).collect();
        let bands = bake.stance_bands();
        let cycles = ["gait.stand@", "gait.walk@", "gait.run@"].map(|name| {
            let i = bake.clips.iter().position(|c| c.name.starts_with(name))?;
            Some(i as u32)
        });
        // The GPU has it now; the clip table is all the frames need.
        bake.poses = Vec::new();
        if let Some(b) = bake.body.as_mut() {
            b.local = Vec::new();
        }
        Ok(GpuBake {
            bake,
            model,
            group,
            poses,
            part_uniforms,
            parts,
            part_names,
            plan,
            miss,
            cards: None,
            body,
            bands,
            cycles,
            slot_nodes,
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
                let loaded = Crowds::load(
                    &self.shared.device,
                    pass,
                    &mut self.crowds.bodies,
                    &c.bake,
                    &self.base_dir,
                );
                self.crowds.bakes.insert(c.bake.clone(), loaded);
            }
            let mid = c.mid_parts.as_ref().filter(|_| c.parts.is_some());
            for file in c.parts.iter().chain(mid) {
                if self.crowds.libraries.contains_key(file) {
                    continue;
                }
                let mut loaded =
                    super::body_parts::GpuLibrary::load(&self.shared.device, file, &self.base_dir);
                if let Ok(lib) = loaded.as_mut() {
                    library_materials(lib, &self.shared, &self.material_sampler, &self.defaults);
                }
                self.crowds.libraries.insert(file.clone(), loaded);
            }
            if let (Some(full), Some(file)) = (&c.parts, mid)
                && let Some(Ok(lib)) = self.crowds.libraries.get_mut(file)
                && !lib.homes.contains_key(full)
            {
                let homes = super::body_parts::read_homes(full, file, &self.base_dir);
                lib.homes.insert(full.clone(), homes);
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
        self.ensure_cards(frame);
        errors.extend(self.ensure_looks(frame));
        for c in &frame.crowds {
            for (component, file) in [("CrowdParts", &c.parts), ("CrowdMidParts", &c.mid_parts)] {
                let Some(file) = file else { continue };
                let msg = match (self.crowds.libraries.get(file), self.crowds.bakes.get(&c.bake)) {
                    _ if c.parts.is_none() => {
                        format!("`{file}` draws nothing: CrowdMidParts goes beside CrowdParts")
                    }
                    (Some(Err(m)), _) => m.clone(),
                    (Some(Ok(lib)), _) if lib.bake != c.bake => format!(
                        "`{file}` was made for `{}`, and the crowd draws `{}`",
                        lib.bake, c.bake
                    ),
                    (Some(Ok(_)), Some(Ok(b))) if b.body.is_none() => {
                        format!("`{}` has no body section, so `{file}` cannot draw on it", c.bake)
                    }
                    (Some(Ok(lib)), _) if component == "CrowdMidParts" => {
                        match c.parts.as_ref().and_then(|full| lib.homes.get(full)) {
                            Some(Err(m)) => m.clone(),
                            _ => continue,
                        }
                    }
                    _ => continue,
                };
                errors.push(
                    Diagnostic::error(codes::ASSET, msg)
                        .entity(c.entity)
                        .component(component)
                        .fix("make the library with anim_bake_parts for the crowd's bake, baked with `channels`"),
                );
            }
        }
        for c in &frame.crowds {
            let msg = match self.crowds.bakes.get(&c.bake) {
                Some(Ok(GpuBake { miss: Some(miss), .. })) if c.cards => {
                    errors.push(
                        Diagnostic::warning(
                            codes::CROWD_CARDS,
                            format!(
                                "`{}` has no image cards: {miss}; far copies draw the far mesh",
                                c.bake
                            ),
                        )
                        .entity(c.entity)
                        .component("CrowdDraw")
                        .fix("anim_bake_crowd reports the atlas; bake fewer clips so it fits"),
                    );
                    continue;
                }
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
        let entries = [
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
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(size_of::<PartUniform>() as u64),
                },
                count: None,
            },
            // A crowd's patch strip and looks (decision 0824).
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(size_of::<LooksUniform>() as u64),
                },
                count: None,
            },
            // Shaped copies' palette (decision 0831).
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(super::bodies::ENTRY_BYTES),
                },
                count: None,
            },
            // The frame's copies, which part instances name by index (decision 0848).
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(size_of::<CrowdInstance>() as u64),
                },
                count: None,
            },
        ];
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("crowd pose image"),
            entries: &entries[..5],
        });
        let parts_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("crowd parts"),
            entries: &entries,
        });
        let blank_patches = super::create_texture_view(
            device,
            &shared.queue,
            &crate::assets::Image::solid([255; 4], true),
        );
        let plain_looks = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("crowd plain looks"),
            contents: bytemuck::bytes_of(&LooksUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let source = crowd_source();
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
            Instances::Copies,
        );
        let parts_lit = lit_pipelines(
            &shared.pipes,
            (&shader, &source),
            [
                &shared.view_layout,
                &shared.lights_layout,
                &shared.material_layout,
                &parts_layout,
            ],
            self.color_format,
            multisample,
            Instances::Parts,
        );
        let shadow = shadow_pipeline(
            &shared.pipes,
            &shader,
            [&shared.view_layout, &layout],
            Instances::Copies,
        );
        let parts_shadow = shadow_pipeline(
            &shared.pipes,
            &shader,
            [&shared.view_layout, &parts_layout],
            Instances::Parts,
        );
        let blank_palette = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("crowd blank palette"),
            size: super::bodies::ENTRY_BYTES,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        self.crowds.pass = Some(CrowdPass {
            layout,
            blank_patches,
            plain_looks,
            blank_palette,
            lit,
            shadow,
            parts_layout,
            parts_lit,
            parts_shadow,
            shader,
        });
    }

    /// Draws the card atlas of every bake `frame` shows with cards whose model is loaded and
    /// whose atlas is not drawn yet (once per bake).
    fn ensure_cards(&mut self, frame: &FrameData) {
        for c in frame.crowds.iter().filter(|c| c.cards) {
            let ready = match self.crowds.bakes.get(&c.bake) {
                Some(Ok(b)) => {
                    b.plan.is_some() && b.cards.is_none() && matches!(self.models.get(&b.model), Some(Ok(_)))
                }
                _ => false,
            };
            if !ready {
                continue;
            }
            let (Some(pass), Some(Ok(bake))) =
                (self.crowds.pass.as_ref(), self.crowds.bakes.get_mut(&c.bake))
            else {
                continue;
            };
            let Some(Ok(model)) = self.models.get(&bake.model) else {
                continue;
            };
            let cards = self.crowds.cards.get_or_insert_with(|| {
                super::crowd_atlas::CardPass::new(&self.shared, pass, self.color_format, self.sample_count)
            });
            bake.cards = super::crowd_atlas::draw_atlas(&self.shared, cards, bake, model);
        }
    }

    /// Makes (once per change) the looks group of every crowd `frame` draws with `CrowdLooks`
    /// whose bake is loaded, and drops those of crowds without; a warning per crowd whose
    /// looks name parts its model lacks or whose patch image does not load.
    fn ensure_looks(&mut self, frame: &FrameData) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        self.crowds
            .looks
            .retain(|e, _| frame.crowds.iter().any(|c| c.entity == *e && c.looks.is_some()));
        let Some(pass) = self.crowds.pass.as_ref() else {
            return out;
        };
        for c in &frame.crowds {
            let Some(looks) = &c.looks else { continue };
            let Some(Ok(bake)) = self.crowds.bakes.get(&c.bake) else {
                continue;
            };
            if self
                .crowds
                .looks
                .get(&c.entity)
                .is_some_and(|l| l.bake == c.bake && &l.looks == looks)
            {
                continue;
            }
            let warn = |msg: String| {
                Diagnostic::warning(codes::ASSET, msg)
                    .entity(c.entity)
                    .component("CrowdLooks")
            };
            let (meaning, missing) = looks_meaning(looks, &bake.part_names);
            if !missing.is_empty() {
                let known: Vec<&str> = bake
                    .part_names
                    .iter()
                    .take(LOOK_PARTS)
                    .map(String::as_str)
                    .filter(|n| !n.is_empty())
                    .collect();
                out.push(
                    warn(format!(
                        "no part of the first {LOOK_PARTS} of `{}` is named {}",
                        bake.model,
                        missing.join(", ")
                    ))
                    .fix(format!("parts: {}", known.join(", "))),
                );
            }
            let patches = if looks.patches.is_empty() {
                None
            } else {
                match super::images::load_for_texture(&looks.patches, &self.base_dir) {
                    Ok(img) => Some(super::create_texture_view(
                        &self.shared.device,
                        &self.shared.queue,
                        &img,
                    )),
                    Err(e) => {
                        out.push(warn(format!("patches `{}`: {e}", looks.patches)));
                        None
                    }
                }
            };
            let mut u = LooksUniform {
                info: [
                    if patches.is_some() { looks.patch_count } else { 0 },
                    meaning.second_parts,
                    looks.places.len().min(engine_core::spatial::CROWD_PATCH_PLACES) as u32,
                    0,
                ],
                ..LooksUniform::default()
            };
            for (slot, p) in u.places.iter_mut().zip(&looks.places) {
                *slot = [p.u, p.v, p.width, p.height];
            }
            let device = &self.shared.device;
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("crowd looks"),
                contents: bytemuck::bytes_of(&u),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            // Without a patch image the blank texel; a view keeps its texture alive.
            let patches = patches.unwrap_or_else(|| pass.blank_patches.clone());
            let palette = match (&bake.body, &self.crowds.bodies.palette) {
                (Some(_), Some(p)) => p,
                _ => &pass.blank_palette,
            };
            let group = pose_group(
                device,
                &pass.layout,
                (&bake.poses, &bake.part_uniforms),
                &patches,
                &uniform,
                palette,
            );
            self.crowds.looks.insert(
                c.entity,
                GpuLooks {
                    bake: c.bake.clone(),
                    // A few names: kept to tell when the component changes.
                    looks: looks.clone(),
                    meaning,
                    group,
                    _patches: patches,
                    _uniform: uniform,
                },
            );
        }
        out
    }

    /// Frees bakes `frame` does not draw (they load again when a later frame needs them).
    pub(super) fn trim_crowds(&mut self, frame: &FrameData) {
        self.crowds
            .bakes
            .retain(|file, _| frame.crowds.iter().any(|c| &c.bake == file));
        self.crowds
            .looks
            .retain(|_, l| frame.crowds.iter().any(|c| c.bake == l.bake));
    }
}

/// The crowd shader: pbr.wgsl with crowd.wgsl, its surface hook laying a copy's patch over the
/// base colour (decision 0824; game shaders on crowds are not drawn here).
pub(super) fn crowd_source() -> String {
    let pbr = include_str!("../shaders/pbr.wgsl");
    let hooks = "fn vertex_hook(v: ptr<function, Vertex>) {}\n\
                 fn surface_hook(s: ptr<function, Surface>, i: SurfaceIn) { crowd_patch(s, i); }\n\
                 const GAME_FOG: f32 = 1.0;\n\
                 const GAME_OWN_MATERIAL: bool = false;\n";
    let pbr = match (pbr.find("// @hooks-begin"), pbr.find("// @hooks-end")) {
        (Some(a), Some(b)) if a < b => format!("{}{hooks}{}", &pbr[..a], &pbr[b..]),
        _ => pbr.to_string(),
    };
    [pbr.as_str(), include_str!("../shaders/crowd.wgsl")].join("\n")
}

/// The part uniforms of `bake` drawn with `model`'s materials, one [`PART_STRIDE`] entry per part.
pub(super) fn part_uniforms(bake: &GpuBake, model: &super::GpuModel) -> Vec<u8> {
    let mut out = Vec::with_capacity(bake.parts.len() * PART_STRIDE as usize);
    for (pi, (part, cp)) in model.parts.iter().zip(&bake.parts).enumerate() {
        let (base_color, params) = super::instance_material(model, part, None, None);
        // y: the part's index, which look bits name (decision 0824).
        let u = PartUniform {
            base_color,
            params,
            slot: [cp.slot.unwrap_or(0), pi as u32, 0, 0],
        };
        out.extend_from_slice(bytemuck::bytes_of(&u));
        out.resize((pi + 1) * PART_STRIDE as usize, 0);
    }
    out
}

/// Writes `bake`'s part uniforms (`part_uniforms`).
pub(super) fn write_part_uniforms(queue: &wgpu::Queue, bake: &GpuBake, model: &super::GpuModel) {
    queue.write_buffer(&bake.part_uniforms, 0, &part_uniforms(bake, model));
}

/// Writes this frame's crowd instances: per crowd, copies sorted into levels by distance from
/// the first camera, then per part and level one run of instances, and one run of cards.
pub(super) fn prepare(
    crowds: &mut Crowds,
    shared: &super::shared::Shared,
    models: &ModelCache,
    frame: &FrameData,
    stats: &mut RenderStats,
) {
    crowds.calls.clear();
    crowds.card_calls.clear();
    crowds.built.clear();
    crowds.frame_bakes.clear();
    crowds.frame_looks.clear();
    crowds.frame_libraries.clear();
    crowds.parts.begin();
    crowds.bodies.begin();
    if frame.crowds.is_empty() {
        return;
    }
    let walkers = |c: &CrowdFrame| matches!(crowds.bakes.get(&c.bake), Some(Ok(b)) if b.legs().is_some());
    if frame.bodies.is_some() || frame.crowds.iter().any(walkers) {
        crowds
            .bodies
            .upload_records(&shared.device, &shared.queue, frame.bodies.as_ref());
    }
    // Full characters first: palette room that runs out is missed less far away.
    let mut first_palettes = std::mem::take(&mut crowds.character_palettes);
    first_palettes.clear();
    for c in &frame.crowds {
        let bake = crowds.bakes.get(&c.bake).and_then(|b| b.as_ref().ok());
        first_palettes.extend(c.characters.iter().map(|ch| {
            let bake = bake?;
            let body = bake.bake.body.as_ref()?;
            let record = super::bodies::character_record(body, &ch.character);
            crowds
                .bodies
                .write_character(body, &bake.slot_nodes, &record, ch.world, &ch.pose.nodes)
        }));
    }
    crowds.bodies.upload_characters(&shared.queue);
    let mut palettes = first_palettes.iter();
    let table = frame.bodies.as_ref().map(|(_, list)| list);
    let eye = frame.eye_camera().map(|c| c.world.w_axis.truncate());
    for (ci, c) in frame.crowds.iter().enumerate() {
        // Taken here, so a crowd skipped below leaves the next one its own.
        crowds.near_characters.clear();
        crowds.near_characters.extend(
            (0u32..)
                .zip(&c.characters)
                .zip(&mut palettes)
                .filter_map(|((i, ch), p)| Some((ch.copy(), (*p)?, i))),
        );
        crowds.frame_bakes.push(c.bake.clone());
        let looks = crowds
            .looks
            .get(&c.entity)
            .filter(|l| c.looks.is_some() && l.bake == c.bake);
        crowds.frame_looks.push(looks.map(|_| c.entity));
        let shapes = body_bake(&crowds.bakes, &c.bake);
        let usable = |f| usable_library(&crowds.libraries, f, &c.bake).filter(|_| shapes);
        let full = usable(c.parts.as_ref());
        // The middle library only where it goes with the full one; else mid draws from that.
        let mid = full.and_then(|(name, _)| {
            let (file, lib) = usable(c.mid_parts.as_ref())?;
            Some((file, lib, lib.homes.get(name)?.as_ref().ok()?))
        });
        crowds
            .frame_libraries
            .push([full.map(|(f, _)| f.clone()), mid.map(|(f, _, _)| f.clone())]);
        let lib = full.map(|(_, l)| l);
        let meaning = looks.map(|l| &l.meaning);
        let Some(Ok(bake)) = crowds.bakes.get(&c.bake) else {
            continue;
        };
        let Some(Ok(model)) = models.get(&bake.model) else {
            continue;
        };
        if model.parts.len() != bake.parts.len() {
            continue; // a reloaded model that no longer matches: drawn again once rebaked
        }
        // Cards only once the atlas is drawn; until then (and without one) the far mesh.
        let cards = match (&bake.plan, &bake.cards) {
            (Some(plan), Some(_)) if c.cards => Some(plan),
            _ => None,
        };
        sort_levels(c, eye, cards.is_some(), &mut crowds.levels);
        clip_clocks(&bake.bake, frame.time_f64, &mut crowds.clocks);
        let slots = bake.bake.slots();
        // The crowd's copies in level order: near, mid, far, cards.
        let first = crowds.built.len() as u32;
        let mut ranges = [0..0u32, 0..0, 0..0, 0..0];
        for (level, list) in crowds.levels.iter().enumerate() {
            let start = crowds.built.len() as u32;
            match (level, cards) {
                (3, Some(plan)) => crowds.built.extend(list.iter().map(|&(i, shown)| {
                    let copy = &c.copies[i as usize];
                    let look = look_lanes(copy, meaning, true);
                    let flat = bake.by_clip(copy, stance_of(bake, table, copy.body));
                    let copy = flat.as_ref().unwrap_or(copy);
                    card_instance(&crowds.clocks, plan, copy, frame.time_f64, shown, look)
                })),
                (3, None) => {}
                _ => {
                    let shaped = bake.body.as_ref().map(|b| b.slots);
                    let jobs_from = crowds.bodies.jobs.len() as u32;
                    for &(i, shown) in list {
                        let copy = &c.copies[i as usize];
                        let look = look_lanes(copy, meaning, false);
                        // A copy with a body, or one whose legs step, is shaped into palette
                        // entries of its own (decisions 0832, 0838); lane 3 then holds its
                        // first entry plus one.
                        let walk = copy.walk.as_ref().zip(bake.legs());
                        let stance = stance_of(bake, table, copy.body);
                        if let Some(n) = shaped
                            && (copy.body != 0 || walk.is_some())
                            && let Some(first) = crowds.bodies.take(table, copy.body, n)
                        {
                            let both = bake.by_stance(copy, stance);
                            let (at, l) = both.as_ref().map_or((copy, level), |b| (b, 0));
                            let mut inst = instance(&crowds.clocks, slots, at, frame.time_f64, l, shown);
                            inst.look = look;
                            inst.look[3] = first + 1;
                            let s = slots.max(1);
                            let job = super::bodies::Job {
                                frames: inst.frames.map(|f| f / s),
                                blends: [inst.motion[1], inst.motion[2], inst.motion[3], 0.0],
                                body: [copy.body, first, 0, 0],
                                ..Default::default()
                            };
                            crowds.bodies.jobs.push(match walk {
                                Some((w, legs)) => job.walking(&walk_step(copy, w, legs.weight, stance)),
                                None => job,
                            });
                            crowds.built.push(inst);
                            continue;
                        }
                        let flat = bake.by_clip(copy, stance);
                        let copy = flat.as_ref().unwrap_or(copy);
                        let mut inst = instance(&crowds.clocks, slots, copy, frame.time_f64, level, shown);
                        inst.look = look;
                        crowds.built.push(inst);
                    }
                    if level == 0 {
                        for (copy, first, _) in &crowds.near_characters {
                            let mut look = look_lanes(copy, meaning, false);
                            look[3] = first + 1;
                            crowds.built.push(CrowdInstance {
                                look,
                                ..instance(&[], 0, copy, 0.0, 0, 255)
                            });
                        }
                    }
                    let jobs_to = crowds.bodies.jobs.len() as u32;
                    if jobs_to > jobs_from {
                        crowds.bodies.runs.push((c.bake.clone(), jobs_from..jobs_to));
                    }
                }
            }
            ranges[level] = start..crowds.built.len() as u32;
        }
        if crowds.built.len() as u32 == first {
            continue;
        }
        // Near and mid copies of a crowd with a part library draw as parts (decision 0834):
        // per place the mesh its body names, grouped by mesh in copy order.
        // At mid from the middle library where the crowd has one (decision 0993), whose pieces
        // are made for that distance: all of them draw, as given, as near ones do.
        if let Some(lib) = lib {
            let parts = frame.body_parts.as_deref().map(Vec::as_slice);
            let mid_parts = frame.body_mid_parts.as_deref().map(Vec::as_slice);
            for (level, range) in ranges.iter().take(2).enumerate() {
                let mid = mid.filter(|_| level == 1);
                for k in range.clone() {
                    let k_here = (k - range.start) as usize;
                    // A level's copies, then (near) the characters.
                    let copy = match crowds.levels[level].get(k_here) {
                        Some(&(i, _)) => &c.copies[i as usize],
                        None => match crowds.near_characters.get(k_here - crowds.levels[level].len()) {
                            Some((copy, first, i)) => {
                                let ch = &c.characters[*i as usize];
                                let row = bytes_of(parts, copy.body as usize);
                                if level == 0 && !ch.eased.is_empty() {
                                    crowds.eased_row.clear();
                                    crowds.eased_row.extend_from_slice(row);
                                    for part in &ch.eased {
                                        let Some((m, by)) = ease(
                                            lib,
                                            &bake.bake,
                                            &crowds.bodies,
                                            *first,
                                            part,
                                            &mut crowds.eased_row,
                                        ) else {
                                            continue;
                                        };
                                        let mut held = crowds.built[k as usize];
                                        for (at, d) in held.place.iter_mut().zip(by) {
                                            *at += d;
                                        }
                                        held.look[1] |= ((part.mark * 255.0 + 0.5) as u32) << 24;
                                        crowds.parts.add_mesh(crowds.built.len() as u32, m);
                                        crowds.built.push(held);
                                    }
                                    crowds.parts.add(lib, 0, k, &crowds.eased_row, false, None);
                                    continue;
                                }
                                copy
                            }
                            None => continue,
                        },
                    };
                    let body = copy.body as usize;
                    let chosen = bytes_of(parts, body);
                    let named = bytes_of(mid_parts, body);
                    match mid {
                        // A body with parts but no middle row: as without a middle library.
                        Some((_, coarse, homes)) if chosen.is_empty() || !named.is_empty() => {
                            if !chosen.contains(&engine_assets::parts::NOTHING) {
                                crowds.parts.add(coarse, 1, k, named, false, None);
                                continue;
                            }
                            let ends = &mut crowds.mid_row;
                            let whole = ends.end_limbs(&lib.places, &coarse.places, homes, chosen, named);
                            crowds.parts.add(coarse, 1, k, &ends.row, false, None);
                            if whole {
                                crowds.parts.add(lib, 0, k, chosen, true, Some(&ends.keep));
                            }
                        }
                        _ => crowds.parts.add(lib, 0, k, chosen, level == 1, None),
                    }
                }
                crowds.parts.push_calls(lib, ci, 0, c.shadows, stats);
                if let Some((_, coarse, _)) = mid {
                    crowds.parts.push_calls(coarse, ci, 1, c.shadows, stats);
                }
            }
            for lib in std::iter::once(lib).chain(mid.map(|m| m.1)) {
                if let Some(mp) = model.parts.first()
                    && lib.materials.is_empty()
                {
                    let (base_color, params) = super::instance_material(model, mp, None, None);
                    let u = PartUniform {
                        base_color,
                        params,
                        slot: [0, 254, 0, 0],
                    };
                    shared
                        .queue
                        .write_buffer(&lib.part_uniform, 0, bytemuck::bytes_of(&u));
                }
            }
        }
        if !ranges[3].is_empty() {
            stats.instances += ranges[3].len() as u32;
            stats.triangles += 2 * ranges[3].len() as u64;
            crowds.card_calls.push((ci, ranges[3].clone()));
        }
        for (pi, (part, cp)) in model.parts.iter().zip(&bake.parts).enumerate() {
            if cp.slot.is_none() {
                continue;
            }
            for (level, range) in ranges.iter().take(3).enumerate() {
                let n = range.end - range.start;
                if n == 0 || (lib.is_some() && level < 2) {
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
        write_part_uniforms(&shared.queue, bake, model);
    }
    crowds.character_palettes = first_palettes;
    super::body_parts::write_args(&shared.device, &shared.queue, &mut crowds.parts.args);
    if !crowds.built.is_empty() {
        super::write_growable(
            &shared.device,
            &shared.queue,
            &mut crowds.instances,
            &crowds.built,
            // Part instances read the copies from storage (decision 0848).
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
        );
    }
    if !crowds.parts.copies.is_empty() {
        super::write_growable(
            &shared.device,
            &shared.queue,
            &mut crowds.part_buffer,
            &crowds.parts.copies,
            wgpu::BufferUsages::VERTEX,
        );
        parts_groups(crowds, &shared.device);
    }
}

/// Makes a library's slot materials from its atlas (decision 0849): every texture is the
/// atlas, every factor 1 (the atlas holds them), and each slot's uniform at its
/// [`PART_STRIDE`] entry. A library without an atlas keeps none and draws with its bake
/// model's first material.
fn library_materials(
    lib: &mut super::body_parts::GpuLibrary,
    shared: &super::shared::Shared,
    sampler: &wgpu::Sampler,
    defaults: &[wgpu::TextureView; 3],
) {
    use crate::assets::mips::{MipKind, chain};
    let Some(look) = lib.look.take() else {
        return;
    };
    let kinds = [
        MipKind::Color { coverage: None },
        MipKind::Linear,
        MipKind::Normal,
        MipKind::Color { coverage: None },
    ];
    // Views at fixed places (0 colour, 1 surface, 2 normal, 3 glow); a missing image takes
    // the colour's place and no material names it.
    let images = [
        Some(&look.color),
        Some(&look.surface),
        look.normal.as_ref(),
        look.glow.as_ref(),
    ];
    let views: Vec<wgpu::TextureView> = images
        .iter()
        .zip(kinds)
        .map(|(img, kind)| {
            let img = img.unwrap_or(&look.color);
            let mut mips = chain(img, kind);
            // Past the smallest cell's levels a texel would mix two materials.
            mips.truncate(crate::assets::part_look::MIP_LEVELS - 1);
            super::create_texture_view_mips(&shared.device, &shared.queue, img, &mips)
        })
        .collect();
    for (k, slot) in look.slots.iter().enumerate() {
        let md = crate::assets::MaterialData {
            base_color: [1.0; 4],
            metallic: 1.0,
            roughness: 1.0,
            base_color_texture: Some(0),
            metallic_roughness_texture: Some(1),
            normal_texture: look.normal.as_ref().map(|_| 2),
            emissive: [slot.glow; 3],
            emissive_texture: look.glow.as_ref().map(|_| 3),
            alpha_mode: slot.alpha,
            double_sided: slot.double_sided,
            unlit: slot.unlit,
            ..Default::default()
        };
        let group = super::models::material_textures(
            &shared.device,
            &shared.material_layout,
            sampler,
            defaults,
            &md,
            &views,
        );
        let u = PartUniform {
            base_color: [1.0; 4],
            params: [
                1.0,
                1.0,
                1.0,
                if look.normal.is_some() {
                    super::models::PARAM_NORMAL_MAP
                } else {
                    0.0
                },
            ],
            slot: [0, 254, 0, 0],
        };
        shared
            .queue
            .write_buffer(&lib.part_uniform, k as u64 * PART_STRIDE, bytemuck::bytes_of(&u));
        lib.materials.push((group, md));
    }
}

/// Library `file` and its name, when it loaded and was made for `bake`.
fn usable_library<'a>(
    libraries: &'a BTreeMap<String, Result<super::body_parts::GpuLibrary, String>>,
    file: Option<&'a String>,
    bake: &str,
) -> Option<(&'a String, &'a super::body_parts::GpuLibrary)> {
    let file = file?;
    let lib = libraries.get(file)?.as_ref().ok()?;
    (lib.bake == bake).then_some((file, lib))
}

/// Takes `part` out of a character's part bytes: its mesh, and how far from its place it is
/// drawn, in the world. `first` is the character's first palette entry.
fn ease(
    lib: &super::body_parts::GpuLibrary,
    bake: &engine_assets::crowd::CrowdBake,
    bodies: &super::bodies::Bodies,
    first: u32,
    part: &engine_core::spatial::EasedPart,
    row: &mut Vec<u8>,
) -> Option<(u32, [f32; 3])> {
    let i = lib.places.iter().position(|p| p.name == part.place)?;
    let s = part.shift;
    let still = part.lift == 0.0 && [s.x, s.y, s.z] == [0.0; 3];
    let mesh = engine_assets::part_draw::take_out(&lib.places, row, i, part.layer as usize, still)?;
    let way = lib.ways.get(mesh as usize)?;
    let bind = bake.body.as_ref()?.slot_bind.get(way.slot as usize)?;
    let out = way.out(&bodies.character_slot(first + u32::from(way.slot))?, bind);
    Some((
        mesh,
        std::array::from_fn(|k| out[k] * part.lift + [s.x, s.y, s.z][k]),
    ))
}

/// Body `body`'s bytes in `rows` (empty when it has none).
fn bytes_of(rows: Option<&[Vec<u8>]>, body: usize) -> &[u8] {
    rows.and_then(|r| r.get(body)).map_or(&[], Vec::as_slice)
}

/// Whether bake `file` is loaded and shapes its copies (part libraries draw only on those).
fn body_bake(bakes: &BTreeMap<String, Result<GpuBake, String>>, file: &str) -> bool {
    matches!(bakes.get(file), Some(Ok(b)) if b.body.is_some())
}

/// Makes the group 3 of each library this frame draws, again when the crowd instances moved
/// to a new buffer: the bake's pose image, the library's part uniform, plain looks, the body
/// palette and the copies.
fn parts_groups(crowds: &mut Crowds, device: &wgpu::Device) {
    let (Some(pass), Some(copies)) = (crowds.pass.as_ref(), crowds.instances.as_ref()) else {
        return;
    };
    let palette = crowds.bodies.palette(device);
    for file in crowds.frame_libraries.iter().flatten().flatten() {
        let Some(Ok(lib)) = crowds.libraries.get_mut(file) else {
            continue;
        };
        if lib.group.as_ref().is_some_and(|(_, on)| on == copies) {
            continue;
        }
        let Some(Ok(bake)) = crowds.bakes.get(&lib.bake) else {
            continue;
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("crowd parts"),
            layout: &pass.parts_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: bake.poses.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &lib.part_uniform,
                        offset: 0,
                        size: std::num::NonZeroU64::new(size_of::<PartUniform>() as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&pass.blank_patches),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: pass.plain_looks.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: palette.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: copies.as_entire_binding(),
                },
            ],
        });
        // The handle (a reference count, not the buffer) marks which buffer the group reads.
        lib.group = Some((group, copies.clone()));
    }
}

/// Copies of `c` by level (see [`Levels`]): nearer than `near`, nearer than `mid`, then with
/// `cards` cards (and, within [`CARD_FADE`] past `mid`, also the mid mesh fading out), or
/// without the far mesh; none past `far` (when not 0). Without a camera every copy is near.
fn sort_levels(c: &CrowdFrame, eye: Option<glam::Vec3>, cards: bool, levels: &mut Levels) {
    for l in levels.iter_mut() {
        l.clear();
    }
    let near2 = c.near * c.near;
    let mid2 = c.mid * c.mid;
    let fade_end = c.mid * (1.0 + CARD_FADE);
    let fade2 = fade_end * fade_end;
    let far2 = if c.far > 0.0 { c.far * c.far } else { f32::INFINITY };
    for (i, copy) in c.copies.iter().enumerate() {
        let i = i as u32;
        let d2 = eye.map_or(0.0, |e| {
            let p = copy.position;
            glam::Vec3::new(p.x, p.y, p.z).distance_squared(e)
        });
        if d2 < near2 {
            levels[0].push((i, 255));
        } else if d2 < mid2 {
            levels[1].push((i, 255));
        } else if d2 >= far2 {
            continue;
        } else if !cards {
            levels[2].push((i, 255));
        } else if d2 < fade2 && fade_end > c.mid {
            // Shares in 255ths, so the mid copy and its card split each pixel exactly.
            let t = (d2.sqrt() - c.mid) / (fade_end - c.mid);
            let mesh = ((1.0 - t).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            if mesh > 0 {
                levels[1].push((i, mesh));
            }
            levels[3].push((i, mesh));
        } else {
            levels[3].push((i, 0));
        }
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

/// How far through its loop clip `clip` of `copy` is (0 to 1), from the frame's clocks.
fn clip_share(clocks: &[ClipClock], clip: u32, copy: &CrowdCopy, time: f64) -> f32 {
    let Some(k) = clocks.get(clip as usize) else {
        return 0.0;
    };
    let share = if copy.speed == 1.0 {
        k.share + copy.phase
    } else {
        // Another speed scales the whole clock, so the shared share cannot be reused.
        let s = time * f64::from(copy.speed) * k.per_second;
        (s - s.floor()) as f32 + copy.phase
    };
    share - share.floor()
}

/// The two pose image rows (first slots) around a copy's time in clip `clip` and the blend
/// between them: `CrowdBake::clip_time` then `frames_at`, from the frame's clocks.
fn clip_frames(clocks: &[ClipClock], slots: u32, clip: u32, copy: &CrowdCopy, time: f64) -> (u32, u32, f32) {
    let Some(k) = clocks.get(clip as usize) else {
        return (0, 0, 0.0);
    };
    let x = (clip_share(clocks, clip, copy, time) * k.span).clamp(0.0, k.last as f32);
    let f0 = (x as u32).min(k.last);
    let f1 = (f0 + 1).min(k.last);
    ((k.first + f0) * slots, (k.first + f1) * slots, x - f0 as f32)
}

/// One copy's instance at `level`: place, tint and pose image frames (without a part's slot);
/// `shown` is how much of a mid copy is left as it fades into its card (255: all).
fn instance(
    clocks: &[ClipClock],
    slots: u32,
    copy: &CrowdCopy,
    time: f64,
    level: usize,
    shown: u8,
) -> CrowdInstance {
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
        tint: [unorm(t.r), unorm(t.g), unorm(t.b), shown],
        up: packed_up(copy.up),
        look: PLAIN_LOOK,
    }
}

/// The clip a mid or far copy plays: whichever of its two weighs more.
fn single_clip(copy: &CrowdCopy, clips: usize) -> u32 {
    let has_b = (copy.blend_clip as usize) < clips && copy.blend.clamp(0.0, 1.0) > 0.5;
    if has_b { copy.blend_clip } else { copy.clip }
}

/// One copy's card: place, tint, the atlas cells of the two atlas frames around its clip time
/// and the blend between them; `mesh` is the share its mid copy still shows (the card shows
/// the rest).
fn card_instance(
    clocks: &[ClipClock],
    plan: &engine_assets::crowd::CardAtlas,
    copy: &CrowdCopy,
    time: f64,
    mesh: u8,
    look: [u32; 4],
) -> CrowdInstance {
    let clip = single_clip(copy, clocks.len()) as usize;
    let (first, frames) = match (
        plan.clip_first.get(clip),
        plan.clip_frames.get(clip),
        clocks.get(clip),
    ) {
        (Some(&f), Some(&n), Some(_)) => (f, n.max(1)),
        _ => (0, 1),
    };
    let share = clip_share(clocks, clip as u32, copy, time);
    // Atlas frames are evenly spread over the loop, so the last blends back into the first.
    let x = share * frames as f32;
    let f0 = (x as u32).min(frames - 1);
    let f1 = (f0 + 1) % frames;
    let p = copy.position;
    let t = copy.tint;
    let unorm = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    CrowdInstance {
        place: [p.x, p.y, p.z, copy.scale],
        motion: [
            copy.yaw_degrees.to_radians(),
            x - f0 as f32,
            0.0,
            1.0 - f32::from(mesh) / 255.0,
        ],
        // Atlas frames: the card shader finds the cell of the elevation and direction it shows.
        frames: [first + f0, first + f1, 0, 0],
        tint: [unorm(t.r), unorm(t.g), unorm(t.b), 255],
        up: packed_up(copy.up),
        look,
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
    instances: Instances,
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
        // Mid copies cross-fading into their cards drop pixels (decision 0469).
        let fragment_entry = if fragment_entry == "fs_main" {
            "fs_crowd"
        } else {
            fragment_entry
        };
        let module = if target == variants::STEREO {
            stereo.get(&dev.device)
        } else {
            &plain
        };
        let mesh_attrs = super::MESH_ATTRS;
        dev.render(&wgpu::RenderPipelineDescriptor {
            label: Some(instances.label()),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(instances.entry(false)),
                compilation_options: Default::default(),
                buffers: &instances.buffers(&mesh_attrs),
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

/// What a crowd pipeline's instances are: whole copies, or part instances naming copies by
/// index (decision 0848).
#[derive(Clone, Copy)]
enum Instances {
    Copies,
    Parts,
}

/// A part instance: the index of its copy in the frame's crowd instances.
const PART_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![3 => Uint32];

impl Instances {
    fn label(self) -> &'static str {
        match self {
            Instances::Copies => "crowd",
            Instances::Parts => "crowd parts",
        }
    }

    fn entry(self, shadow: bool) -> &'static str {
        match (self, shadow) {
            (Instances::Copies, false) => "vs_crowd",
            (Instances::Copies, true) => "vs_crowd_shadow",
            (Instances::Parts, false) => "vs_part",
            (Instances::Parts, true) => "vs_part_shadow",
        }
    }

    fn buffers(self, mesh_attrs: &[wgpu::VertexAttribute]) -> [Option<wgpu::VertexBufferLayout<'_>>; 3] {
        let mut b = buffers(mesh_attrs);
        if let Instances::Parts = self {
            b[1] = Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<u32>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &PART_ATTRS,
            });
        }
        b
    }
}

/// Vertex buffers of a crowd draw: mesh vertices, instances, skin attributes.
pub(super) fn buffers(mesh_attrs: &[wgpu::VertexAttribute]) -> [Option<wgpu::VertexBufferLayout<'_>>; 3] {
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
    instances: Instances,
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
            entry_point: Some(instances.entry(true)),
            compilation_options: Default::default(),
            buffers: &instances.buffers(&mesh_attrs),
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
pub(super) struct Bound<'a> {
    pub(super) part: &'a super::GpuPart,
    pub(super) material: &'a wgpu::BindGroup,
    double_sided: bool,
    pub(super) group: &'a wgpu::BindGroup,
    pub(super) skin: &'a wgpu::Buffer,
    pub(super) indices: (&'a wgpu::Buffer, u32),
}

fn bind<'a>(crowds: &'a Crowds, models: &'a ModelCache, call: &CrowdCall) -> Option<Bound<'a>> {
    let file = crowds.frame_bakes.get(call.crowd)?;
    let Some(Ok(bake)) = crowds.bakes.get(file) else {
        return None;
    };
    let Some(Ok(model)) = models.get(&bake.model) else {
        return None;
    };
    let mut b = bind_part(bake, model, call.part, call.level)?;
    // A crowd with looks binds its own group: the same pose image, its patches and places.
    if let Some(l) = crowds
        .frame_looks
        .get(call.crowd)
        .copied()
        .flatten()
        .and_then(|e| crowds.looks.get(&e))
    {
        b.group = &l.group;
    }
    Some(b)
}

/// The buffers part `pi` of `bake` draws with at `level`.
pub(super) fn bind_part<'a>(
    bake: &'a GpuBake,
    model: &'a super::GpuModel,
    pi: usize,
    level: usize,
) -> Option<Bound<'a>> {
    let part = model.parts.get(pi)?;
    let cp = bake.parts.get(pi)?;
    let skin = match (&cp.rigid_skin, &part.deform) {
        (Some(b), _) => b,
        (None, Some(d)) => &d.skin_vertices,
        (None, None) => return None,
    };
    let indices = match (level, &cp.levels) {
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
    if (crowds.calls.is_empty() && crowds.card_calls.is_empty() && crowds.parts.calls.is_empty())
        || at.layers & RenderLayers::MODEL_DEFAULT == 0
    {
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
    for call in &crowds.parts.calls {
        let Some((lib, group, args)) = bind_parts(crowds, call) else {
            continue;
        };
        let variant = match lib.materials.get(call.slot as usize) {
            Some((material, md)) => {
                pass.set_bind_group(2, material, &[]);
                variants::Look::of(md, None).variant_with(r.sample_count > 1)
            }
            None => {
                let Some(material) = part_material(crowds, &r.models, call.crowd) else {
                    continue;
                };
                pass.set_bind_group(2, material.0, &[]);
                if material.1 { variants::DOUBLE_SIDED } else { 0 }
            }
        };
        pass.set_pipeline(gpu.parts_lit.get(variant, at.target));
        pass.set_bind_group(3, group, &[call.slot as u32 * PART_STRIDE as u32]);
        draw_parts(r, pass, lib, args, call, stats);
    }
    if !crowds.parts.calls.is_empty() {
        // The cards below draw from the copies again.
        pass.set_vertex_buffer(1, ib.slice(..));
    }
    if let Some(cards) = crowds.cards.as_ref() {
        super::crowd_atlas::draw_cards(r, cards, pass, at.target, ib, stats);
    }
}

/// The card atlas of each crowd of the frame drawn with cards, with its instances.
pub(super) fn card_runs(
    crowds: &Crowds,
) -> impl Iterator<Item = (&super::crowd_atlas::GpuCards, std::ops::Range<u32>)> {
    crowds.card_calls.iter().filter_map(|(ci, range)| {
        let file = crowds.frame_bakes.get(*ci)?;
        let Some(Ok(bake)) = crowds.bakes.get(file) else {
            return None;
        };
        Some((bake.cards.as_ref()?, range.clone()))
    })
}

/// A parts call's library, its group and the argument buffer.
fn bind_parts<'a>(
    crowds: &'a Crowds,
    call: &super::body_parts::PartsCall,
) -> Option<(
    &'a super::body_parts::GpuLibrary,
    &'a wgpu::BindGroup,
    &'a wgpu::Buffer,
)> {
    let file = crowds.frame_libraries.get(call.crowd)?[call.library].as_ref()?;
    let lib = crowds.libraries.get(file)?.as_ref().ok()?;
    Some((lib, &lib.group.as_ref()?.0, crowds.parts.args.buffer.as_ref()?))
}

/// The material a crowd's parts draw with: its bake model's first (one per library).
fn part_material<'a>(
    crowds: &'a Crowds,
    models: &'a ModelCache,
    crowd: usize,
) -> Option<(&'a wgpu::BindGroup, bool)> {
    let file = crowds.frame_bakes.get(crowd)?;
    let Some(Ok(bake)) = crowds.bakes.get(file) else {
        return None;
    };
    let Some(Ok(model)) = models.get(&bake.model) else {
        return None;
    };
    let (group, md) = model.materials.first()?;
    Some((group, md.double_sided))
}

/// Draws one parts call: one indirect multi-draw where the device draws indirect instances
/// from a first instance past zero, else one draw per mesh (the same image).
fn draw_parts(
    r: &Renderer,
    pass: &mut wgpu::RenderPass,
    lib: &super::body_parts::GpuLibrary,
    args: &wgpu::Buffer,
    call: &super::body_parts::PartsCall,
    stats: &mut RenderStats,
) {
    let Some(part_copies) = r.crowds.part_buffer.as_ref() else {
        return;
    };
    pass.set_vertex_buffer(0, lib.vertices.slice(..));
    pass.set_vertex_buffer(1, part_copies.slice(..));
    pass.set_vertex_buffer(2, lib.skin.slice(..));
    pass.set_index_buffer(lib.indices.slice(..), wgpu::IndexFormat::Uint32);
    let n = call.args.end - call.args.start;
    if r.shared
        .device
        .features()
        .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
    {
        let offset = u64::from(call.args.start) * size_of::<wgpu::util::DrawIndexedIndirectArgs>() as u64;
        pass.multi_draw_indexed_indirect(args, offset, n);
        stats.draw_calls += 1;
    } else {
        for a in &r.crowds.parts.args.list[call.args.start as usize..call.args.end as usize] {
            pass.draw_indexed(
                a.first_index..a.first_index + a.index_count,
                a.base_vertex,
                a.first_instance..a.first_instance + a.instance_count,
            );
            stats.draw_calls += 1;
        }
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
    if !crowds.calls.iter().any(|c| c.shadow) && !crowds.parts.calls.iter().any(|c| c.shadow) {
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
    let mut parts = crowds.parts.calls.iter().filter(|c| c.shadow).peekable();
    if parts.peek().is_some() {
        pass.set_pipeline(&gpu.parts_shadow);
    }
    for call in parts {
        let Some((lib, group, args)) = bind_parts(crowds, call) else {
            continue;
        };
        pass.set_bind_group(3, group, &[call.slot as u32 * PART_STRIDE as u32]);
        draw_parts(r, pass, lib, args, call, stats);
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
        let mut levels: Levels = Default::default();
        sort_levels(&c, Some(glam::Vec3::ZERO), false, &mut levels);
        let solid = |v: &[u32]| v.iter().map(|&i| (i, 255)).collect::<Vec<_>>();
        assert_eq!(levels, [solid(&[0, 4]), solid(&[1]), solid(&[2]), vec![]]);
        sort_levels(&c, None, false, &mut levels);
        assert_eq!(levels[0].len(), 5);
    }

    #[test]
    fn mid_copies_cross_fade_into_cards_just_past_the_mid_edge() {
        let at = |z: f32| CrowdCopy {
            position: engine_core::spatial::Vec3::new(0.0, 0.0, z),
            ..CrowdCopy::default()
        };
        // Fade from 40 to 44 m: at 41 a quarter is card, at 43 three quarters.
        let c = CrowdFrame {
            near: 10.0,
            mid: 40.0,
            far: 100.0,
            cards: true,
            copies: vec![at(39.0), at(41.0), at(43.0), at(45.0), at(150.0)],
            ..CrowdFrame::default()
        };
        let mut levels: Levels = Default::default();
        sort_levels(&c, Some(glam::Vec3::ZERO), true, &mut levels);
        assert_eq!(levels[1], vec![(0, 255), (1, 191), (2, 64)]);
        assert!(levels[2].is_empty());
        assert_eq!(levels[3], vec![(1, 191), (2, 64), (3, 0)]);
    }
}

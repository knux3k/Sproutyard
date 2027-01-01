//! The model cache (decision 0405): mesh and material data on the GPU, loading models from
//! files (in place or on a background thread while streaming, decision 0068) and uploading
//! them.
//!
//! The `Renderer` owns every `GpuModel` in its `models` map (asset name to model or load
//! error). Passes borrow parts and material groups from that map for one frame (`DrawCall`
//! holds `&GpuPart` and `&wgpu::BindGroup`), so nothing here is reference counted.

use super::images::{create_block_texture_view, create_texture_view_mips};
use super::{Renderer, variants};
use crate::assets::{self, MaterialData, ModelData, compress::Codec};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc;
use wgpu::util::DeviceExt;

/// Models by asset name: uploaded, or the reason they failed to load.
type Models = BTreeMap<String, Result<GpuModel, String>>;

/// The models by asset name. `changes` counts every borrow that could have changed them
/// (insert, remove, trim, clear, a shape added in place), so work that only follows from their
/// contents can be skipped without a lookup per name (decision 1000).
#[derive(Default)]
pub(crate) struct ModelCache {
    map: Models,
    changes: u64,
}

impl ModelCache {
    pub(super) fn changes(&self) -> u64 {
        self.changes
    }
}

impl std::ops::Deref for ModelCache {
    type Target = Models;
    fn deref(&self) -> &Models {
        &self.map
    }
}

impl std::ops::DerefMut for ModelCache {
    fn deref_mut(&mut self) -> &mut Models {
        self.changes += 1;
        &mut self.map
    }
}

/// Per-material uniform (group 2, binding 0).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct MaterialUniform {
    /// rgb = emissive factor, w = alpha cutoff of a cut-out material (0: none).
    pub emissive: [f32; 4],
    /// Tiling (xy) and offset (zw) of texture coordinates (decision 0401).
    pub uv: [f32; 4],
    /// x = metres per repeat in world tiling (0: mesh coordinates), y = `SURFACE_*` bits,
    /// z = 1 - occlusion strength, w = rotation of texture coordinates in radians.
    pub surface: [f32; 4],
}

/// Bit in `MaterialUniform::surface[1]`: texture coordinates go through `uv` and world
/// tiling. Off for every model's own material, so those draw exactly as before.
pub(crate) const SURFACE_UV: f32 = 1.0;
/// Bit in `MaterialUniform::surface[1]`: the occlusion texture darkens ambient light.
pub(crate) const SURFACE_OCCLUSION: f32 = 2.0;
/// Bit in `MaterialUniform::surface[1]`: no lighting, base color plus emissive (decision 0385).
pub(crate) const SURFACE_UNLIT: f32 = 4.0;

impl MaterialUniform {
    /// The uniform of a model's own material: its texture transform, occlusion texture and
    /// unlit flag (decision 0385). A material with none of them sets no bit, so it draws
    /// exactly as before them.
    pub fn of(m: &MaterialData) -> Self {
        let e = m.emissive;
        // A cutoff of exactly zero would keep every fragment anyway.
        let cutoff = match m.alpha_mode {
            assets::AlphaMode::Mask { cutoff } => cutoff.clamp(1e-4, 1.0),
            _ => 0.0,
        };
        let mut bits = 0.0;
        let mut uv = [1.0, 1.0, 0.0, 0.0];
        let mut rotation = 0.0;
        if let Some(t) = m.uv_transform {
            bits += SURFACE_UV;
            uv = [t.scale[0], t.scale[1], t.offset[0], t.offset[1]];
            rotation = t.rotation;
        }
        if m.occlusion_texture.is_some() {
            bits += SURFACE_OCCLUSION;
        }
        if m.unlit {
            bits += SURFACE_UNLIT;
        }
        Self {
            emissive: [e[0].max(0.0), e[1].max(0.0), e[2].max(0.0), cutoff],
            uv,
            surface: [0.0, bits, 1.0 - m.occlusion_strength.clamp(0.0, 1.0), rotation],
        }
    }
}

/// Per-instance vertex data: one per drawn copy of a mesh part.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct InstanceData {
    /// World matrix; the shader derives the normal matrix from it.
    pub model: [[f32; 4]; 4],
    pub base_color: [f32; 4],
    /// metallic, roughness, normal_scale, has_normal_map (0/1)
    pub params: [f32; 4],
    /// Light given off (rgb); zero for most instances.
    pub emissive: [f32; 4],
}

/// Bytes per mesh vertex (position first, as ray tracing structures read it).
pub(crate) const MESH_VERTEX_STRIDE: u64 = size_of::<MeshVertex>() as u64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct MeshVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// Vertex color (sRGB-free linear 0..1 in 8 bits); white when the mesh has none. Read
    /// only when the instance's `params.w` has `PARAM_VERTEX_COLORS` (decision 0180).
    pub color: [u8; 4],
}

/// Bit in `InstanceData::params[3]` (as an integer): the part has a normal map.
pub(crate) const PARAM_NORMAL_MAP: f32 = 1.0;
/// Bit in `InstanceData::params[3]`: multiply the base color by the vertex colors.
pub(crate) const PARAM_VERTEX_COLORS: f32 = 2.0;
/// Bit in `InstanceData::params[3]`: `emissive` holds the copy's `BulkDraw::values` entry for
/// its game shader, not light (decision 0402). Set only on game-shaded bulk copies, so the
/// standard entry points never see it.
pub(crate) const PARAM_COPY_VALUE: f32 = 4.0;
/// Bit in `InstanceData::params[3]`: no decal lands on it (`RefuseDecals`, decision 0392).
/// Bits 8 to 32 hold the debug view's level of detail.
pub(crate) const PARAM_NO_DECALS: f32 = 64.0;

/// The `params[3]` bit of a model drawn for `entity`: [`PARAM_NO_DECALS`] when it refuses
/// decals and the frame has some.
pub(crate) fn decal_bit(frame: &crate::extract::FrameData, entity: u64) -> f32 {
    if !frame.decals.is_empty() && frame.refuse_decals.binary_search(&entity).is_ok() {
        PARAM_NO_DECALS
    } else {
        0.0
    }
}

/// Instance `emissive` and the `params[3]` bit of copy `i` of a bulk draw: its per-copy value
/// when it has a game shader and values, otherwise no light (decision 0402).
pub(crate) fn copy_value(bulk: &engine_core::spatial::BulkDraw, i: usize) -> ([f32; 4], f32) {
    if bulk.shader.is_none() || bulk.values.is_empty() {
        return ([0.0; 4], 0.0);
    }
    (bulk.values.get(i).copied().unwrap_or([0.0; 4]), PARAM_COPY_VALUE)
}

/// Vertex buffer layout of [`MeshVertex`] (shared by every mesh pipeline).
pub(crate) const MESH_ATTRS: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 13 => Unorm8x4];

/// One vertex color as stored on the GPU.
pub(crate) fn color8(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

/// Per-instance vertex attributes of [`InstanceData`] (matches `InstIn` in `pbr.wgsl`).
pub(crate) const INSTANCE_ATTRS: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
    7 => Float32x4, 8 => Float32x4, 12 => Float32x4
];

pub(crate) struct GpuPart {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub index_count: u32,
    pub material: usize,
    pub transform: Mat4,
    /// The glTF node the part hangs from; an animated pose moves it.
    pub node: Option<usize>,
    /// Skin and morph target data for parts the GPU deforms (drawn by `skinning.rs`, not
    /// the static path).
    pub deform: Option<crate::skinning::Deform>,
    /// The mesh has vertex colors (decision 0180).
    pub colors: bool,
    /// Bounding sphere of the vertices (part space), for culling (decision 0080).
    pub bounds: crate::cull::Sphere,
    /// Box of the vertices (part space, min and max), for occlusion culling (decision 0418):
    /// much tighter than the sphere for long walls and flat floors.
    pub extent: (glam::Vec3, glam::Vec3),
    /// Reduced levels of detail (index buffer, index count); empty unless a scene asked
    /// for `LevelOfDetail` when the model was uploaded.
    pub lods: Vec<(wgpu::Buffer, u32)>,
    /// Ray tracing data (decision 0093), on devices that can trace rays.
    pub rt: Option<crate::raytrace::RtPart>,
    /// Convex polygons for occlusion culling (decision 0418); `None` for skinned, morphed or
    /// dense parts, which never occlude.
    pub occluder: Option<crate::occlusion::Shape>,
}

pub(crate) struct GpuModel {
    pub parts: Vec<GpuPart>,
    /// Texture bind group and factors per material.
    pub materials: Vec<(wgpu::BindGroup, MaterialData)>,
    pub skins: Vec<crate::skinning::GpuSkin>,
    /// Model-space rest matrix of every node (used when an entity has no pose).
    pub rest: Vec<Mat4>,
    /// Default morph target weights per node (used when an entity has no pose).
    pub rest_morph: Vec<Vec<f32>>,
    /// Model-space bounding box of the rest pose (min, max); `None` for an empty model.
    pub bounds: Option<(glam::Vec3, glam::Vec3)>,
    /// Bytes of its textures on the GPU, all mip levels.
    pub texture_bytes: u64,
    /// Bytes of its vertex and index buffers (reduced levels included).
    pub buffer_bytes: u64,
    /// Every image of the model (handles; the textures are shared with `materials`), for
    /// entity textures that replace only some of a material's (decision 0401).
    pub views: Vec<wgpu::TextureView>,
    /// Number of this upload, different for every upload in the process, so bind groups made
    /// from a model are never mistaken for those of a reloaded one.
    pub serial: u64,
}

static NEXT_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The next [`GpuModel::serial`].
pub(crate) fn next_serial() -> u64 {
    // Relaxed: the counter orders nothing else, it only has to hand out distinct numbers.
    NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// How many serials were handed out: it changes whenever a model is uploaded.
pub(crate) fn serials_handed() -> u64 {
    NEXT_SERIAL.load(std::sync::atomic::Ordering::Relaxed)
}

/// Pipeline variant and cut-out of `part` drawn with its material or an override
/// (decision 0280), under an optional `Tint` (see-through below alpha 1, decision 0401).
pub(crate) fn part_look(
    model: &GpuModel,
    part: &GpuPart,
    over: Option<&engine_core::spatial::Material>,
    tint: Option<[f32; 4]>,
) -> variants::Look {
    let (_, md) = &model.materials[part.material.min(model.materials.len() - 1)];
    let mut look = variants::Look::of(md, over);
    if tint.is_some_and(|t| t[3] < 1.0) {
        look.variant |= variants::BLENDED as u8;
    }
    look
}

/// Base color and (metallic, roughness, normal scale, has normal map) of one instance, its
/// base color multiplied by an optional `Tint` (decision 0401).
pub(crate) fn instance_material(
    model: &GpuModel,
    part: &GpuPart,
    over: Option<engine_core::spatial::Material>,
    tint: Option<[f32; 4]>,
) -> ([f32; 4], [f32; 4]) {
    let (base, params) = untinted_material(model, part, over);
    match tint {
        Some(t) => ([0, 1, 2, 3].map(|k| base[k] * t[k]), params),
        None => (base, params),
    }
}

fn untinted_material(
    model: &GpuModel,
    part: &GpuPart,
    over: Option<engine_core::spatial::Material>,
) -> ([f32; 4], [f32; 4]) {
    match over {
        Some(m) => {
            let c = m.base_color;
            (
                [c.r, c.g, c.b, c.a],
                [m.metallic, m.roughness, 1.0, color_bit(part)],
            )
        }
        None => {
            let (_, md) = &model.materials[part.material.min(model.materials.len() - 1)];
            let has_normal = if md.normal_texture.is_some() {
                PARAM_NORMAL_MAP
            } else {
                0.0
            };
            (
                md.base_color,
                [
                    md.metallic,
                    md.roughness,
                    md.normal_scale,
                    has_normal + color_bit(part),
                ],
            )
        }
    }
}

fn color_bit(part: &GpuPart) -> f32 {
    if part.colors { PARAM_VERTEX_COLORS } else { 0.0 }
}

/// One background thread decoding model files (decision 0068). It ends when the renderer
/// drops its sender; at most one request per distinct asset is in flight, so the queues are
/// bounded by the scene's asset count.
pub(super) struct ModelLoader {
    /// (asset, base folder, what to build beside the model)
    ask: mpsc::Sender<(String, PathBuf, Want)>,
    done: mpsc::Receiver<(String, Result<Decoded, String>)>,
    pending: BTreeSet<String>,
}

impl ModelLoader {
    pub(super) fn start() -> Self {
        let (ask, requests) = mpsc::channel::<(String, PathBuf, Want)>();
        let (reply, done) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("sproutyard-model-loader".into())
            .spawn(move || {
                for (asset, base, want) in requests {
                    // A panic inside a decoder fails that model only; the thread goes on.
                    let loaded = std::panic::catch_unwind(|| decode_model(&asset, &base, want))
                        .unwrap_or_else(|_| Err(format!("cannot load model {asset}: its decoder panicked")));
                    if reply.send((asset, loaded)).is_err() {
                        break;
                    }
                }
            });
        // Without a thread the request channel is closed, so `ensure_model` loads in place.
        drop(spawned);
        Self {
            ask,
            done,
            pending: BTreeSet::new(),
        }
    }

    /// The next model the thread finished, waiting for it when `wait`; `None` when nothing
    /// is ready or nothing is pending. When the thread is gone, each model still pending
    /// comes back as an error, so nothing (a loading screen) waits for it for ever.
    fn next(&mut self, wait: bool) -> Option<(String, Result<Decoded, String>)> {
        let got = if wait {
            self.done.recv().map_err(|_| mpsc::TryRecvError::Disconnected)
        } else {
            self.done.try_recv()
        };
        match got {
            Ok((asset, loaded)) => {
                self.pending.remove(&asset);
                Some((asset, loaded))
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                let asset = self.pending.pop_first()?;
                let why = format!("cannot load model {asset}: the model loader stopped while decoding it");
                Some((asset, Err(why)))
            }
        }
    }
}

/// A decoded model and, when asked for, the reduced levels of each part (decision 0080),
/// both made off the render thread while streaming.
pub(super) struct Decoded {
    model: ModelData,
    /// Per part, the index lists of its reduced levels (empty for parts that keep one).
    lods: Vec<Vec<Vec<u32>>>,
    /// Per image, its mipmap levels below the full size (decision 0280).
    mips: Vec<Vec<Vec<u8>>>,
    /// Per image, its blocks in [`Want::codec`], level 0 first, when compressed (0283, 0593).
    packed: Vec<Option<Vec<Vec<u8>>>>,
    /// The codec of `packed`.
    codec: Codec,
}

/// What a model decode builds beside the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Want {
    /// Reduced levels of detail (decision 0080).
    lod: bool,
    /// Compressed textures, `Some(normal maps too)` (decision 0283).
    compress: Option<bool>,
    /// The block codec the device samples (decision 0593).
    codec: Codec,
}

/// Blocks of the images worth compressing (decisions 0283, 0593): those with a size in whole
/// blocks; normal maps only when `normal_maps`. Read from a mounted pack, else the disk cache,
/// else encoded when this build can (a phone build only reads what its pack prepared).
fn pack_images(
    model: &ModelData,
    mips: &[Vec<Vec<u8>>],
    normal_maps: bool,
    codec: Codec,
) -> Vec<Option<Vec<Vec<u8>>>> {
    use assets::compress::{CACHE_LIMIT, cache_dir, compress_cached};
    let normals: BTreeSet<usize> = model.materials.iter().filter_map(|m| m.normal_texture).collect();
    let dir = cache_dir();
    model
        .images
        .iter()
        .enumerate()
        .map(|(i, img)| {
            if !normal_maps && normals.contains(&i) {
                return None;
            }
            let m = mips.get(i).map_or(&[][..], Vec::as_slice);
            compress_cached(img, m, codec, dir.as_deref(), CACHE_LIMIT).map(|b| b.levels)
        })
        .collect()
}

/// Mipmap chains of a model's images, each averaged as [`mip_kinds`] says; prepared chains
/// come from a mounted pack (decision 0559).
fn texture_mips(model: &ModelData) -> Vec<Vec<Vec<u8>>> {
    model
        .images
        .iter()
        .zip(mip_kinds(model))
        .map(|(img, kind)| assets::mips::chain_prepared(img, kind))
        .collect()
}

/// How each of a model's images is averaged the way its materials use it: normal maps as
/// vectors, data as numbers, colors in linear light keeping cut-out coverage.
pub(crate) fn mip_kinds(model: &ModelData) -> Vec<assets::mips::MipKind> {
    use assets::mips::MipKind;
    let mut kinds: Vec<Option<MipKind>> = vec![None; model.images.len()];
    let mut set = |i: Option<usize>, kind: MipKind| {
        if let Some(k) = i.and_then(|i| kinds.get_mut(i)) {
            *k = Some(match (*k, kind) {
                // A texture shared by a cut-out and another material keeps the coverage.
                (Some(MipKind::Color { coverage: Some(c) }), MipKind::Color { .. }) => {
                    MipKind::Color { coverage: Some(c) }
                }
                _ => kind,
            });
        }
    };
    for m in &model.materials {
        let coverage = match m.alpha_mode {
            assets::AlphaMode::Mask { cutoff } => Some(cutoff),
            _ => None,
        };
        set(m.base_color_texture, MipKind::Color { coverage });
        set(m.emissive_texture, MipKind::Color { coverage: None });
        set(m.metallic_roughness_texture, MipKind::Linear);
        set(m.normal_texture, MipKind::Normal);
        set(m.occlusion_texture, MipKind::Linear);
    }
    model
        .images
        .iter()
        .zip(kinds)
        .map(|(img, kind)| {
            kind.unwrap_or(if img.srgb {
                MipKind::Color { coverage: None }
            } else {
                MipKind::Linear
            })
        })
        .collect()
}

pub(super) fn decode_model(asset: &str, base: &std::path::Path, want: Want) -> Result<Decoded, String> {
    let mut model = assets::load_model(asset, base)?;
    // Vertex-cache order and reduced levels, prepared in a pack or made here (decision 0559).
    let lods: Vec<Vec<Vec<u32>>> = model
        .parts
        .iter_mut()
        .map(|p| {
            let lod = want.lod && p.skin.is_none() && p.mesh.morph_targets.is_empty();
            if p.mesh.levels.is_empty() {
                return crate::prepared::mesh(&mut p.mesh.indices, &p.mesh.positions, lod);
            }
            // Levels the loader made (a STEP model's surfaces, decision 0798): their vertices
            // follow the finest mesh's in one vertex buffer (see `upload_model`), so their indices move
            // past it.
            crate::cull::cache_order(&mut p.mesh.indices, p.mesh.positions.len());
            if !lod {
                return Vec::new();
            }
            let mut base = p.mesh.positions.len() as u32;
            p.mesh
                .levels
                .iter_mut()
                .map(|l| {
                    crate::cull::cache_order(&mut l.indices, l.positions.len());
                    let moved = l.indices.iter().map(|i| base + i).collect();
                    base += l.positions.len() as u32;
                    moved
                })
                .collect()
        })
        .collect();
    let lods = if want.lod { lods } else { Vec::new() };
    let mips = texture_mips(&model);
    // A sidecar `compression: none` keeps the model's textures as they are (decision 0551).
    let keep = assets::import_settings::load_or_default(&base.join(assets::piece::file_of(asset)))
        .compression
        == Some(assets::import_settings::Compression::None);
    let packed = want.compress.filter(|_| !keep).map_or_else(Vec::new, |normals| {
        pack_images(&model, &mips, normals, want.codec)
    });
    Ok(Decoded {
        model,
        lods,
        mips,
        packed,
        codec: want.codec,
    })
}

impl Renderer {
    /// Streaming (decision 0068): after the first prepared frame, a model no earlier frame
    /// needed is decoded on a background thread and drawn from the first frame after it
    /// arrives, instead of stalling the frame that first needs it (a generated model takes
    /// about 30 ms to decode). Off by default so offscreen pictures are exact; the window
    /// loop and render stability modes turn it on.
    pub fn set_streaming(&mut self, on: bool) {
        self.streaming = on;
    }

    /// The block codec of compressed textures (decision 0593); the device's best one is chosen
    /// at start. Another one is taken only when the device samples it (a test draws ASTC and
    /// ETC2 on a desktop GPU that has them too); returns whether it was taken. Models loaded
    /// so far load again.
    pub fn set_block_codec(&mut self, codec: Codec) -> bool {
        if !self
            .shared
            .device
            .features()
            .contains(super::images::codec_feature(codec))
        {
            return false;
        }
        self.finish_loading();
        self.models.clear();
        self.block_codec = Some(codec);
        true
    }

    /// The block codec compressed textures use, if the device has one.
    pub fn block_codec(&self) -> Option<Codec> {
        self.block_codec
    }

    /// Models still decoding in the background.
    pub fn models_loading(&self) -> usize {
        self.loader.as_ref().map_or(0, |l| l.pending.len())
    }

    /// Blocks until every model being decoded in the background is uploaded.
    pub fn finish_loading(&mut self) {
        while self.models_loading() > 0 {
            let Some(loader) = self.loader.as_mut() else {
                return;
            };
            match loader.next(true) {
                Some((asset, loaded)) => {
                    let gpu = loaded.map(|m| self.upload_model(&m));
                    self.models.insert(asset, gpu);
                }
                None => {
                    self.loader = None; // the thread is gone; later loads start a new one
                    return;
                }
            }
        }
    }

    pub(super) fn want(&self) -> Want {
        Want {
            lod: self.lod_wanted,
            compress: self.compress_wanted,
            codec: self.block_codec.unwrap_or(Codec::Bc7),
        }
    }

    /// Bytes of model textures on the GPU (all mip levels), for memory checks.
    pub fn texture_bytes(&self) -> u64 {
        self.models
            .values()
            .filter_map(|m| m.as_ref().ok())
            .map(|m| m.texture_bytes)
            .sum()
    }

    /// Textures the GPU cache holds (decision 0420): per loaded model, its images and their
    /// bytes over all mip levels; per sprite or UI image, one texture of width x height x 4
    /// bytes. Sorted by bytes, largest first, then by name. Camera and shot images count
    /// their stand-in, not the picture they show.
    pub fn textures(&self) -> Vec<super::TextureUse> {
        let models = self.models.iter().filter_map(|(name, m)| {
            let m = m.as_ref().ok()?;
            (!m.views.is_empty()).then(|| super::TextureUse {
                name: name.clone(),
                textures: m.views.len() as u32,
                bytes: m.texture_bytes,
            })
        });
        let images = self.sprite_textures.iter().filter_map(|(name, t)| {
            let t = t.as_ref().ok()?;
            Some(super::TextureUse {
                name: name.clone(),
                textures: 1,
                bytes: u64::from(t.width) * u64::from(t.height) * 4,
            })
        });
        let mut all: Vec<super::TextureUse> = models.chain(images).collect();
        all.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        all
    }

    /// Loads a model now, or (streaming) asks the background thread for it.
    pub(super) fn ensure_model(&mut self, asset: &str, stream: bool) {
        // Game meshes are uploaded by `sync_game_meshes`, never loaded from files.
        if engine_core::mesh::mesh_name(asset).is_some() || self.models.contains_key(asset) {
            return;
        }
        // Built-in shapes are cheap; only files go to the background.
        if stream && !asset.starts_with("primitive:") {
            let base = self.base_dir.clone();
            let want = self.want();
            let loader = self.loader.get_or_insert_with(ModelLoader::start);
            if loader.pending.contains(asset) {
                return;
            }
            if loader.ask.send((asset.to_string(), base, want)).is_ok() {
                loader.pending.insert(asset.to_string());
                return;
            }
            self.loader = None; // thread gone: load in place below
        }
        let loaded = decode_model(asset, &self.base_dir, self.want()).map(|m| self.upload_model(&m));
        self.models.insert(asset.to_string(), loaded);
    }

    /// Uploads models the background thread finished, without waiting, until the frame's
    /// upload budget is spent (decision 0412). At least one model goes per call, so a model
    /// bigger than the budget still arrives; the rest wait in the channel for later frames.
    /// In a loading step whose GPU is behind, all of them wait (decision 0919).
    pub(super) fn receive_models(&mut self) {
        if self.step_holds_uploads() {
            return;
        }
        let start = engine_host::time::Instant::now();
        loop {
            let Some(loader) = self.loader.as_mut() else {
                return;
            };
            let Some((asset, loaded)) = loader.next(false) else {
                return;
            };
            let gpu = loaded.map(|m| self.upload_model(&m));
            self.models.insert(asset, gpu);
            self.step_uploaded();
            if start.elapsed() >= self.upload_budget {
                return;
            }
        }
    }

    /// Most time a frame's `prepare` spends uploading models decoded in the background
    /// (decision 0412; default [`UPLOAD_BUDGET`]). One model always goes per frame.
    pub fn set_upload_budget(&mut self, budget: std::time::Duration) {
        self.upload_budget = budget;
    }

    pub(super) fn upload_model(&self, decoded: &Decoded) -> GpuModel {
        let (model, lod_indices) = (&decoded.model, &decoded.lods);
        let mut texture_bytes = 0u64;
        let views: Vec<wgpu::TextureView> = model
            .images
            .iter()
            .enumerate()
            .map(|(i, img)| {
                if let Some(Some(levels)) = decoded.packed.get(i) {
                    texture_bytes += levels.iter().map(|l| l.len() as u64).sum::<u64>();
                    return create_block_texture_view(
                        &self.shared.device,
                        &self.shared.queue,
                        img,
                        levels,
                        decoded.codec,
                    );
                }
                let mips = decoded.mips.get(i).map_or(&[][..], Vec::as_slice);
                texture_bytes += img.rgba.len() as u64 + mips.iter().map(|m| m.len() as u64).sum::<u64>();
                create_texture_view_mips(&self.shared.device, &self.shared.queue, img, mips)
            })
            .collect();
        let materials = model
            .materials
            .iter()
            .map(|m| {
                let group = material_textures(
                    &self.shared.device,
                    &self.shared.material_layout,
                    &self.material_sampler,
                    &self.defaults,
                    m,
                    &views,
                );
                let mut m = m.clone();
                // A normal texture index that points nowhere means "no normal map".
                m.normal_texture = m.normal_texture.filter(|&i| i < views.len());
                m.occlusion_texture = m.occlusion_texture.filter(|&i| i < views.len());
                (group, m)
            })
            .collect();
        let rt = self
            .shared
            .device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY);
        // Ray tracing structures read vertex and index buffers directly.
        let blas_input = if rt {
            wgpu::BufferUsages::BLAS_INPUT
        } else {
            wgpu::BufferUsages::empty()
        };
        let parts: Vec<GpuPart> = model
            .parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                // The finest mesh, then each level the loader made (decision 0798).
                let vertices: Vec<MeshVertex> = std::iter::once(&p.mesh)
                    .chain(&p.mesh.levels)
                    .flat_map(|m| {
                        (0..m.positions.len()).map(|i| MeshVertex {
                            position: m.positions[i],
                            normal: m.normals[i],
                            uv: m.uvs[i],
                            color: m.colors.get(i).map_or([255; 4], |&c| color8(c)),
                        })
                    })
                    .collect();
                GpuPart {
                    vertices: self
                        .shared
                        .device
                        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("mesh vertices"),
                            contents: bytemuck::cast_slice(&vertices),
                            usage: wgpu::BufferUsages::VERTEX | blas_input,
                        }),
                    indices: self
                        .shared
                        .device
                        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("mesh indices"),
                            contents: bytemuck::cast_slice(&p.mesh.indices),
                            usage: wgpu::BufferUsages::INDEX | blas_input,
                        }),
                    index_count: p.mesh.indices.len() as u32,
                    material: p.material,
                    transform: p.transform,
                    node: p.node,
                    deform: crate::skinning::Deform::upload(&self.shared.device, p, model.rig.skins.len()),
                    // Colours that are data (baked wear, decision 0797) reach game shaders
                    // only: the engine's own shading does not tint by them.
                    colors: !p.mesh.colors.is_empty()
                        && !model.materials.get(p.material).is_some_and(|m| m.vertex_data),
                    bounds: crate::cull::Sphere::around(&p.mesh.positions),
                    extent: crate::occlusion::extent(&p.mesh.positions),
                    lods: lod_indices
                        .get(i)
                        .into_iter()
                        .flatten()
                        .map(|idx| {
                            let buffer =
                                self.shared
                                    .device
                                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                        label: Some("mesh lod indices"),
                                        contents: bytemuck::cast_slice(idx),
                                        usage: wgpu::BufferUsages::INDEX,
                                    });
                            (buffer, idx.len() as u32)
                        })
                        .collect(),
                    rt: (rt && p.mesh.joints.is_empty()).then(|| {
                        crate::raytrace::RtPart::new(&p.mesh, model.materials.get(p.material), &model.images)
                    }),
                    occluder: (p.mesh.joints.is_empty() && p.mesh.morph_targets.is_empty())
                        .then(|| crate::occlusion::Shape::from_mesh(&p.mesh.positions, &p.mesh.indices))
                        .flatten(),
                }
            })
            .collect();
        let skins = model
            .rig
            .skins
            .iter()
            .map(|s| crate::skinning::GpuSkin {
                // Joints outside the node list (a broken file) fall back to the rest pose.
                joints: s.joints.clone(),
                inverse_bind: s.inverse_bind.iter().map(Mat4::from_cols_array).collect(),
            })
            .collect();
        let rest = model.rig.rest_pose().iter().map(Mat4::from_cols_array).collect();
        let buffer_bytes = parts
            .iter()
            .map(|p| p.vertices.size() + p.indices.size() + p.lods.iter().map(|(b, _)| b.size()).sum::<u64>())
            .sum();
        GpuModel {
            parts,
            materials,
            skins,
            rest,
            rest_morph: model.rig.morph_weights.clone(),
            bounds: model_bounds(model),
            texture_bytes,
            buffer_bytes,
            views,
            serial: next_serial(),
        }
    }

    /// Bytes of every model in the cache: buffers and textures.
    pub(super) fn model_bytes(&self) -> u64 {
        self.models
            .values()
            .filter_map(|m| m.as_ref().ok())
            .map(|m| m.texture_bytes + m.buffer_bytes)
            .sum()
    }

    /// Most bytes the model cache keeps (decision 0553; default [`super::MODEL_CACHE_CAP`]).
    /// Past it, the models no frame drew for the longest go first; a model the current frame
    /// draws is never dropped, so one frame's models can exceed the cap.
    pub fn set_model_cap(&mut self, bytes: u64) {
        self.model_cap = bytes;
    }

    /// Notes which cached models `frame` draws.
    pub(super) fn mark_used(&mut self, frame: &crate::extract::FrameData) {
        let now = self.prepared_frames;
        let crowds: Vec<String> = self.crowd_models(frame).map(str::to_string).collect();
        let names = frame
            .meshes
            .iter()
            .map(|d| &*d.asset)
            .chain(frame.bulk.iter().map(|b| b.asset.as_str()))
            .chain(crowds.iter().map(String::as_str));
        // A repeat of the name just marked (draws of one model share one name, decision 0416)
        // changes nothing.
        let mut last: Option<&str> = None;
        for name in names {
            if last.is_some_and(|l| std::ptr::eq(l, name)) {
                continue;
            }
            last = Some(name);
            match self.model_used.get_mut(name) {
                Some(at) => *at = now,
                None => {
                    self.model_used.insert(name.to_string(), now);
                }
            }
        }
    }

    /// Drops models not drawn this frame, least recently drawn first, until the cache is
    /// under its cap. Cheap while under it: one sum over the cache.
    pub(super) fn keep_under_cap(&mut self) {
        let mut bytes = self.model_bytes();
        if bytes <= self.model_cap {
            return;
        }
        let now = self.prepared_frames;
        let mut old: Vec<(u64, &String)> = self
            .models
            .keys()
            // Game meshes are uploaded once per version and never loaded again from a file.
            .filter(|k| engine_core::mesh::mesh_name(k).is_none())
            .map(|k| (self.model_used.get(k).copied().unwrap_or(0), k))
            .filter(|(at, _)| *at < now)
            .collect();
        old.sort_unstable();
        // Owned names, since the map they borrow from is changed below.
        let names: Vec<String> = old.into_iter().map(|(_, k)| k.clone()).collect();
        for name in names {
            if bytes <= self.model_cap {
                break;
            }
            if let Some(Ok(m)) = self.models.remove(&name) {
                bytes = bytes.saturating_sub(m.texture_bytes + m.buffer_bytes);
            }
            self.model_used.remove(&name);
        }
        // Names of models dropped elsewhere (trim, reloads) go too, so the map stays bounded.
        let models = &self.models;
        self.model_used.retain(|k, _| models.contains_key(k));
    }

    /// Model-space bounding box (min, max) of a model this renderer has loaded, for picking
    /// and framing. `None` while the model is not loaded (or still streaming) or failed.
    pub fn model_bounds(&self, asset: &str) -> Option<(glam::Vec3, glam::Vec3)> {
        self.models.get(asset)?.as_ref().ok()?.bounds
    }
}

/// Rest-pose bounding box of a model: every part's positions through its node transform.
fn model_bounds(model: &ModelData) -> Option<(glam::Vec3, glam::Vec3)> {
    let mut b: Option<(glam::Vec3, glam::Vec3)> = None;
    for part in &model.parts {
        for p in &part.mesh.positions {
            let v = part.transform.transform_point3(glam::Vec3::from_array(*p));
            b = Some(b.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))));
        }
    }
    b
}

/// The textures of one material bind group, in `pbr.wgsl` order: base color, metallic and
/// roughness, normal, emissive, occlusion.
pub(super) struct MaterialViews<'v> {
    pub base_color: &'v wgpu::TextureView,
    pub metallic_roughness: &'v wgpu::TextureView,
    pub normal: &'v wgpu::TextureView,
    pub emissive: &'v wgpu::TextureView,
    pub occlusion: &'v wgpu::TextureView,
}

impl<'v> MaterialViews<'v> {
    /// A model material's own textures (defaults where it has none).
    pub fn of(
        m: &MaterialData,
        views: &'v [wgpu::TextureView],
        defaults: &'v [wgpu::TextureView; 3],
    ) -> Self {
        let pick =
            |idx: Option<usize>, default: usize| idx.and_then(|i| views.get(i)).unwrap_or(&defaults[default]);
        Self {
            base_color: pick(m.base_color_texture, 0),
            metallic_roughness: pick(m.metallic_roughness_texture, 1),
            normal: pick(m.normal_texture, 2),
            emissive: pick(m.emissive_texture, 0),
            occlusion: pick(m.occlusion_texture, 1),
        }
    }
}

/// Bind group with a material's textures (defaults where it has none).
pub(super) fn material_textures(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    defaults: &[wgpu::TextureView; 3],
    m: &MaterialData,
    views: &[wgpu::TextureView],
) -> wgpu::BindGroup {
    material_group(
        device,
        layout,
        sampler,
        &MaterialUniform::of(m),
        &MaterialViews::of(m, views, defaults),
    )
}

/// Bind group of one material uniform and its textures.
pub(super) fn material_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    uniform: &MaterialUniform,
    v: &MaterialViews<'_>,
) -> wgpu::BindGroup {
    let tex = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("material"),
        contents: bytemuck::bytes_of(uniform),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("material"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            tex(1, v.base_color),
            tex(2, v.metallic_roughness),
            tex(3, v.normal),
            tex(5, v.emissive),
            tex(6, v.occlusion),
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

#[cfg(test)]
mod loader_tests {
    use super::*;

    /// A loader thread that is gone (a panic while decoding) answers every model still
    /// pending with an error, so a loading screen waiting for them ends.
    #[test]
    fn a_gone_loader_answers_its_pending_models() {
        let (ask, _requests) = mpsc::channel();
        let (reply, done) = mpsc::channel::<(String, Result<Decoded, String>)>();
        drop(reply);
        let mut loader = ModelLoader {
            ask,
            done,
            pending: ["a.glb", "b.glb"].map(String::from).into(),
        };
        for wait in [false, true] {
            let (asset, got) = loader.next(wait).unwrap();
            assert!(asset.ends_with(".glb") && got.is_err());
        }
        assert!(loader.pending.is_empty());
        assert!(loader.next(true).is_none());
    }
}

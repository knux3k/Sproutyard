//! CPU-side assets: meshes, materials and images, from glTF files, PNG files, or built in.
//! Nothing here touches the GPU: the renderer uploads these, and physics builds mesh and
//! convex colliders from the same meshes.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub use glam;

pub mod body;
pub mod body_walk;
#[cfg(feature = "text")]
pub mod card_image;
#[cfg(feature = "blocks")]
pub mod compress;
pub mod crowd;
pub mod disk_cache;
pub mod file_scene;
pub mod font;
pub mod formats;
pub mod glb_clips;
mod gltf_file;
pub mod hdr;
pub mod import_settings;
pub mod inspect;
pub mod material_map;
pub mod mips;
pub mod model_detail;
pub mod part_draw;
pub mod part_look;
pub mod part_mid;
pub mod parts;
pub mod piece;
#[cfg(feature = "text")]
pub mod prompts;
mod quant;
pub mod rig;
#[cfg(feature = "text")]
pub mod sdf;
pub mod step_cache;
#[cfg(feature = "step")]
mod step_file;
#[cfg(feature = "text")]
pub mod text;
use glam::{Mat4, Vec2, Vec3};
pub use hdr::{HdrImage, is_hdr_name, load_hdr_image};
pub use rig::{Rig, load_rig};
use std::path::Path;

/// RGBA8 image. `srgb` says how the color bytes are encoded (true for colors, false for
/// data such as normal maps).
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub srgb: bool,
}

impl Image {
    pub fn solid(rgba: [u8; 4], srgb: bool) -> Self {
        Self {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
            srgb,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Linear RGBA per vertex, multiplied into the base color. Empty means white (no
    /// vertex colors). Filled for meshes a game builds in code (decision 0180) and from
    /// glTF `COLOR_0` (decision 0385).
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    /// Up to four joints per vertex (indices into the part's skin). Empty when not skinned.
    pub joints: Vec<[u16; 4]>,
    /// Weights of `joints`, summing to 1. Empty when not skinned.
    pub weights: Vec<[f32; 4]>,
    /// Morph targets (blend shapes): per-vertex deltas added with the node's morph weights.
    pub morph_targets: Vec<MorphTarget>,
    /// Coarser levels of detail made by the loader, finest first (a STEP model's surfaces
    /// meshed again, decision 0798): each its own vertices and triangles. Empty: the renderer
    /// makes reduced levels from this mesh itself.
    pub levels: Vec<MeshData>,
}

/// One morph target: position and normal offsets per vertex (normals may be empty).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MorphTarget {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaterialData {
    /// Linear RGBA factor.
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// Indices into `ModelData::images`.
    pub base_color_texture: Option<usize>,
    pub metallic_roughness_texture: Option<usize>,
    pub normal_texture: Option<usize>,
    pub normal_scale: f32,
    /// Light given off (linear RGB): glTF `emissiveFactor` times
    /// `KHR_materials_emissive_strength` (decision 0067). Zero for most materials.
    pub emissive: [f32; 3],
    /// sRGB image multiplying `emissive`.
    pub emissive_texture: Option<usize>,
    /// How alpha is used: ignored, cut out at a threshold, or blended (glTF `alphaMode`,
    /// decision 0280).
    pub alpha_mode: AlphaMode,
    /// Both faces drawn (glTF `doubleSided`); single-sided materials cull back faces.
    pub double_sided: bool,
    /// Linear image whose red channel darkens ambient and environment light (glTF
    /// `occlusionTexture`, decision 0385).
    pub occlusion_texture: Option<usize>,
    /// How much of the occlusion applies: 0 none, 1 all (glTF `strength`).
    pub occlusion_strength: f32,
    /// Offset, rotation and scale of texture coordinates (`KHR_texture_transform`), for every
    /// texture of the material. `None` leaves them as the mesh has them.
    pub uv_transform: Option<UvTransform>,
    /// Drawn without lighting: base color (times vertex colors) plus emissive
    /// (`KHR_materials_unlit`).
    pub unlit: bool,
    /// The material's name in its file (glTF `name`; for STEP, the part name before its first
    /// `.`), which a material map looks entries up by (decision 0795). Empty when unnamed.
    pub name: String,
    /// A game shader a material map gave it (decision 0795); `None` draws the engine's own.
    pub shader: Option<material_map::ShaderLook>,
    /// The meshes' vertex colours are data (a STEP model's baked wear, decision 0797) that game
    /// shaders read as `color`, not a tint: the engine's own shading leaves them out.
    pub vertex_data: bool,
}

/// A texture coordinate transform (`KHR_texture_transform`): scale first, then a rotation
/// about the origin, then the offset. `uv' = offset + R(rotation) * (scale * uv)`, with
/// `R` turning (1, 0) toward (cos, -sin) as the extension's own example draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvTransform {
    pub offset: [f32; 2],
    /// Radians.
    pub rotation: f32,
    pub scale: [f32; 2],
}

impl UvTransform {
    /// Where `uv` lands (the same sum the lit shader does).
    pub fn apply(&self, uv: [f32; 2]) -> [f32; 2] {
        let (s, c) = self.rotation.sin_cos();
        let (x, y) = (uv[0] * self.scale[0], uv[1] * self.scale[1]);
        [self.offset[0] + c * x + s * y, self.offset[1] - s * x + c * y]
    }
}

/// How a material's alpha is used (glTF `alphaMode`, decision 0280).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AlphaMode {
    /// Alpha is ignored; the surface is fully opaque.
    #[default]
    Opaque,
    /// Cut-out: fragments with alpha below `cutoff` are not drawn (leaves, fences, hair).
    Mask { cutoff: f32 },
    /// See-through: blended over what is behind it, drawn after opaque surfaces, back to
    /// front (glass, water, smoke).
    Blend,
}

impl Default for MaterialData {
    fn default() -> Self {
        Self {
            base_color: [1.0; 4],
            metallic: 0.0,
            roughness: 0.5,
            base_color_texture: None,
            metallic_roughness_texture: None,
            normal_texture: None,
            normal_scale: 1.0,
            emissive: [0.0; 3],
            emissive_texture: None,
            alpha_mode: AlphaMode::Opaque,
            double_sided: false,
            occlusion_texture: None,
            occlusion_strength: 1.0,
            uv_transform: None,
            unlit: false,
            name: String::new(),
            shader: None,
            vertex_data: false,
        }
    }
}

/// One drawable piece of a model: a mesh, its material, and its transform within the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub mesh: MeshData,
    pub material: usize,
    /// Rest-pose model-space transform of the part's node.
    pub transform: Mat4,
    /// The glTF node this part hangs from (index into `ModelData::rig.nodes`); `None` for
    /// built-in shapes. An animated pose replaces `transform` with that node's matrix.
    pub node: Option<usize>,
    /// Skin (index into `ModelData::rig.skins`) when the mesh is skinned. A skinned part
    /// ignores its node transform: joints place every vertex.
    pub skin: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelData {
    pub parts: Vec<Part>,
    pub materials: Vec<MaterialData>,
    pub images: Vec<Image>,
    /// Nodes, skins and animation clips.
    pub rig: Rig,
    /// What the loader read but does not apply, one short line each, at most
    /// [`NOTES_LIMIT`] (decision 0385). Empty when everything in the file is drawn.
    pub notes: Vec<String>,
}

/// Longest side of a texture the renderer makes: the limit every GPU the engine runs on
/// keeps, and the one its device is opened with.
pub const MAX_TEXTURE_SIDE: u32 = 8192;

/// Most notes one model load keeps; the last says how many more there were.
pub const NOTES_LIMIT: usize = 8;

/// glTF extensions the loader applies; any other extension a file uses gets a note.
pub const GLTF_EXTENSIONS: &[&str] = &[
    "KHR_materials_emissive_strength",
    "KHR_materials_unlit",
    "KHR_texture_transform",
];

impl ModelData {
    fn single(mesh: MeshData) -> Self {
        Self {
            parts: vec![Part {
                mesh,
                material: 0,
                transform: Mat4::IDENTITY,
                node: None,
                skin: None,
            }],
            materials: vec![MaterialData::default()],
            images: Vec::new(),
            rig: Rig::default(),
            notes: Vec::new(),
        }
    }
}

/// Loads a model by its scene `asset` string (see `engine_core::spatial::Model`). A glTF
/// path may name one piece of the file after `#` ([`piece`], decision 0548).
pub fn load_model(asset: &str, base_dir: &Path) -> Result<ModelData, String> {
    // A material map (decision 0795) applies to the model as it would load without it.
    if let (model, Some(map)) = material_map::split(asset) {
        let map = material_map::MaterialMap::load(map, base_dir).map_err(|e| e.to_string())?;
        return Ok(material_map::apply(load_model(model, base_dir)?, &map));
    }
    if let Some(shape) = asset.strip_prefix("primitive:") {
        return primitive(shape).ok_or_else(|| {
            format!("unknown primitive `{shape}`; built-in shapes are cube, sphere, plane, grid, cylinder, cone, capsule and capsule:<radius>:<half_height>")
        });
    }
    match piece::split(asset) {
        (file, Some(p)) => piece::pick(load_file(&base_dir.join(file))?, p, file),
        (_, None) => load_file(&base_dir.join(asset)),
    }
}

/// A model file by its extension: STEP from CAD (decision 0790) or glTF.
fn load_file(path: &Path) -> Result<ModelData, String> {
    if step_cache::is_step(path) {
        return step_cache::load(path);
    }
    load_gltf(path)
}

/// The matrix a model's sidecar asks for (scale, then Z up turned to Y up), or `None` when it
/// asks for nothing (decision 0551).
fn import_root(path: &Path) -> Result<Option<Mat4>, String> {
    let s = import_settings::load_for(path)?;
    if s.scale.is_none() && s.up_axis != Some(import_settings::UpAxis::Z) {
        return Ok(None);
    }
    let scale = Mat4::from_scale(Vec3::splat(s.scale.unwrap_or(1.0)));
    // Z up to Y up: (x, y, z) -> (x, z, -y), a quarter turn about X.
    let up = if s.up_axis == Some(import_settings::UpAxis::Z) {
        Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2)
    } else {
        Mat4::IDENTITY
    };
    Ok(Some(up * scale))
}

/// A node's placement in the space the import settings' matrix `root` (C) puts the vertices in.
/// The file places a vertex at `L v`, so the settings ask for `C L v`; the vertices are kept as
/// `C v` already, which makes the placement `C L C^-1`.
pub(crate) fn settled(root: Mat4, local: Mat4) -> Mat4 {
    root * local * root.inverse()
}

/// The box (min, max) around every triangle mesh of a model at rest, in the model's own
/// space (each part's node transform applied). Reads the file's structure and vertex
/// buffers only: no image is decoded, so it is cheap beside `load_model`. A skinned part
/// counts in its rest pose, before any clip runs. Built-in shapes answer from their mesh.
pub fn load_bounds(asset: &str, base_dir: &Path) -> Result<(Vec3, Vec3), String> {
    gltf_file::guarded(&base_dir.join(asset), || load_bounds_checked(asset, base_dir))
}

fn load_bounds_checked(asset: &str, base_dir: &Path) -> Result<(Vec3, Vec3), String> {
    // A material map moves no vertex.
    let asset = material_map::strip(asset);
    if step_cache::is_step(&base_dir.join(piece::file_of(asset))) {
        // A STEP file has no structure to read apart from its geometry: the bounds come from
        // the loaded model, which the model cache makes cheap after the first load.
        let model = load_model(asset, base_dir)?;
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for part in &model.parts {
            for p in &part.mesh.positions {
                let v = part.transform.transform_point3(Vec3::from(*p));
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        return Ok((lo, hi));
    }
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    let mut grow = |m: Mat4, p: [f32; 3]| {
        let v = m.transform_point3(Vec3::from(p));
        lo = lo.min(v);
        hi = hi.max(v);
    };
    if let Some(shape) = asset.strip_prefix("primitive:") {
        let model = primitive(shape).ok_or_else(|| format!("unknown primitive `{shape}`"))?;
        for part in &model.parts {
            part.mesh.positions.iter().for_each(|p| grow(part.transform, *p));
        }
    } else if let (file, Some(p)) = piece::split(asset) {
        return piece::bounds(&base_dir.join(file), p, file);
    } else {
        let path = base_dir.join(asset);
        let (document, buffers) = gltf_file::open(&path)?;
        let scene = document
            .default_scene()
            .or_else(|| document.scenes().next())
            .ok_or("glTF file has no scene")?;
        let root = import_root(&path)?.unwrap_or(Mat4::IDENTITY);
        let mut stack: Vec<(gltf::Node, Mat4)> = scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
        while let Some((node, parent)) = stack.pop() {
            let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
            for prim in node.mesh().into_iter().flat_map(|m| m.primitives()) {
                if prim.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                quant::positions(&prim, &buffers)?
                    .into_iter()
                    .for_each(|p| grow(root * world, p));
            }
            stack.extend(node.children().map(|c| (c, world)));
        }
    }
    if lo.x > hi.x {
        return Err(format!("model {asset} has no triangle meshes"));
    }
    Ok((lo, hi))
}

/// Built-in shapes, all centered on the origin. `cube`, `sphere`, `plane` and `grid` have 1 m
/// extent; `cylinder` and `cone` have radius 0.5 and height 1 along Y; `capsule` has radius
/// 0.5, a straight part of 1 and so a total height of 2. A capsule that must keep round ends
/// cannot be sized by scale, so `capsule:<radius>:<half_height>` takes the same two numbers as
/// the `Capsule` collider.
pub fn primitive(name: &str) -> Option<ModelData> {
    let mesh = match name {
        "cube" => cube(),
        "sphere" => uv_sphere(32, 16),
        "plane" => plane(),
        "grid" => grid(64),
        "cylinder" => cylinder(),
        "cone" => cone(),
        "capsule" => capsule(0.5, 0.5),
        _ => {
            let mut parts = name.strip_prefix("capsule:")?.split(':');
            let radius: f32 = parts.next()?.parse().ok()?;
            let half_height: f32 = parts.next()?.parse().ok()?;
            // Bounded so a typo cannot ask for a mesh of NaN or infinite size.
            let ok = |v: f32, max: f32| v.is_finite() && v > 0.0 && v <= max;
            if parts.next().is_some() || !ok(radius, 1.0e4) || !(half_height == 0.0 || ok(half_height, 1.0e4))
            {
                return None;
            }
            capsule(radius, half_height)
        }
    };
    Some(ModelData::single(mesh))
}

const ROUND_SEGMENTS: u32 = 32;
const CAP_RINGS: u32 = 8;

/// Rings of vertices stacked along Y, joined into quads like `uv_sphere` does.
fn push_ring_strip(m: &mut MeshData, rings: u32, stride: u32) {
    for r in 0..rings {
        for s in 0..stride - 1 {
            let a = r * stride + s;
            let b = a + stride;
            m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
}

/// A flat disc facing `up` (+1 or -1) at height `y`: one center vertex and a ring.
fn push_disc(m: &mut MeshData, radius: f32, y: f32, up: f32) {
    let center = m.positions.len() as u32;
    m.positions.push([0.0, y, 0.0]);
    m.normals.push([0.0, up, 0.0]);
    m.uvs.push([0.5, 0.5]);
    for s in 0..=ROUND_SEGMENTS {
        let phi = s as f32 / ROUND_SEGMENTS as f32 * std::f32::consts::TAU;
        let (x, z) = (phi.cos(), -phi.sin());
        m.positions.push([x * radius, y, z * radius]);
        m.normals.push([0.0, up, 0.0]);
        m.uvs.push([0.5 + 0.5 * x, 0.5 + 0.5 * z]);
    }
    for s in 0..ROUND_SEGMENTS {
        let (a, b) = (center + 1 + s, center + 2 + s);
        if up > 0.0 {
            m.indices.extend_from_slice(&[center, a, b]);
        } else {
            m.indices.extend_from_slice(&[center, b, a]);
        }
    }
}

fn cylinder() -> MeshData {
    let mut m = MeshData::default();
    for (y, v) in [(0.5, 0.0), (-0.5, 1.0)] {
        for s in 0..=ROUND_SEGMENTS {
            let u = s as f32 / ROUND_SEGMENTS as f32;
            let phi = u * std::f32::consts::TAU;
            let n = Vec3::new(phi.cos(), 0.0, -phi.sin());
            m.positions.push([n.x * 0.5, y, n.z * 0.5]);
            m.normals.push(n.to_array());
            m.uvs.push([u, v]);
        }
    }
    push_ring_strip(&mut m, 1, ROUND_SEGMENTS + 1);
    push_disc(&mut m, 0.5, 0.5, 1.0);
    push_disc(&mut m, 0.5, -0.5, -1.0);
    m
}

/// Base at y = -0.5, apex at y = 0.5. Each segment has its own apex vertex so the normals
/// along the slope stay smooth.
fn cone() -> MeshData {
    let mut m = MeshData::default();
    let (radius, height) = (0.5f32, 1.0f32);
    for (y, r, v) in [(0.5, 0.0, 0.0), (-0.5, radius, 1.0)] {
        for s in 0..=ROUND_SEGMENTS {
            let u = s as f32 / ROUND_SEGMENTS as f32;
            let phi = u * std::f32::consts::TAU;
            let (c, sn) = (phi.cos(), -phi.sin());
            let n = Vec3::new(height * c, radius, height * sn).normalize();
            m.positions.push([c * r, y, sn * r]);
            m.normals.push(n.to_array());
            m.uvs.push([u, v]);
        }
    }
    push_ring_strip(&mut m, 1, ROUND_SEGMENTS + 1);
    push_disc(&mut m, radius, -0.5, -1.0);
    m
}

/// Capsule along Y: a cylinder of `half_height` either side of the origin, closed by two
/// hemispheres of `radius`. `v` follows the distance along the surface.
fn capsule(radius: f32, half_height: f32) -> MeshData {
    let mut m = MeshData::default();
    let quarter = std::f32::consts::FRAC_PI_2;
    let total = 2.0 * (half_height + quarter * radius);
    let mut along = 0.0;
    for k in 0..=2 * CAP_RINGS + 1 {
        let (theta, shift) = if k <= CAP_RINGS {
            (quarter * k as f32 / CAP_RINGS as f32, half_height)
        } else {
            (
                quarter + quarter * (k - CAP_RINGS - 1) as f32 / CAP_RINGS as f32,
                -half_height,
            )
        };
        // Distance from the previous ring: the straight part between the two equators,
        // otherwise one step of arc.
        if k == CAP_RINGS + 1 {
            along += 2.0 * half_height;
        } else if k > 0 {
            along += quarter * radius / CAP_RINGS as f32;
        }
        for s in 0..=ROUND_SEGMENTS {
            let u = s as f32 / ROUND_SEGMENTS as f32;
            let phi = u * std::f32::consts::TAU;
            let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), -theta.sin() * phi.sin());
            m.positions
                .push([n.x * radius, n.y * radius + shift, n.z * radius]);
            m.normals.push(n.to_array());
            m.uvs.push([u, along / total]);
        }
    }
    push_ring_strip(&mut m, 2 * CAP_RINGS + 1, ROUND_SEGMENTS + 1);
    m
}

fn cube() -> MeshData {
    let mut m = MeshData::default();
    // (normal, u axis, v axis) for each face.
    let faces = [
        (Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::NEG_Y),
        (Vec3::Y, Vec3::X, Vec3::Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::Z, Vec3::X, Vec3::NEG_Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::NEG_Y),
    ];
    for (n, u, v) in faces {
        let base = m.positions.len() as u32;
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = (n + u * su + v * sv) * 0.5;
            m.positions.push(p.to_array());
            m.normals.push(n.to_array());
            m.uvs.push([(su + 1.0) * 0.5, (sv + 1.0) * 0.5]);
        }
        // Counter-clockwise when seen from outside.
        let (a, b, c) = if u.cross(v).dot(n) > 0.0 {
            (1, 2, 3)
        } else {
            (3, 2, 1)
        };
        m.indices
            .extend_from_slice(&[base, base + a, base + b, base, base + b, base + c]);
    }
    m
}

fn plane() -> MeshData {
    MeshData {
        positions: vec![
            [-0.5, 0.0, 0.5],
            [0.5, 0.0, 0.5],
            [0.5, 0.0, -0.5],
            [-0.5, 0.0, -0.5],
        ],
        normals: vec![[0.0, 1.0, 0.0]; 4],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    }
}

/// `plane` split into `cells` x `cells` squares, for shaders that move vertices (water,
/// flags, wind). Same size, facing and UVs as `plane`.
fn grid(cells: u32) -> MeshData {
    let mut m = MeshData::default();
    for j in 0..=cells {
        for i in 0..=cells {
            let (u, v) = (i as f32 / cells as f32, j as f32 / cells as f32);
            m.positions.push([u - 0.5, 0.0, v - 0.5]);
            m.normals.push([0.0, 1.0, 0.0]);
            m.uvs.push([u, v]);
        }
    }
    let row = cells + 1;
    for j in 0..cells {
        for i in 0..cells {
            let a = j * row + i;
            m.indices
                .extend_from_slice(&[a, a + row, a + 1, a + 1, a + row, a + row + 1]);
        }
    }
    m
}

fn uv_sphere(segments: u32, rings: u32) -> MeshData {
    let mut m = MeshData::default();
    for r in 0..=rings {
        let v = r as f32 / rings as f32;
        let theta = v * std::f32::consts::PI;
        for s in 0..=segments {
            let u = s as f32 / segments as f32;
            let phi = u * std::f32::consts::TAU;
            let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), -theta.sin() * phi.sin());
            m.positions.push((n * 0.5).to_array());
            m.normals.push(n.to_array());
            m.uvs.push([u, v]);
        }
    }
    let stride = segments + 1;
    for r in 0..rings {
        for s in 0..segments {
            let a = r * stride + s;
            let b = a + stride;
            m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    m
}

/// Loads every mesh of the default scene of a glTF 2.0 file (`.gltf` or `.glb`). A file the
/// `gltf` crate panics on (TLS-8) is an error sentence.
pub fn load_gltf(path: &Path) -> Result<ModelData, String> {
    gltf_file::guarded(path, || load_gltf_checked(path))
}

/// Loads every mesh of the default scene of a glTF 2.0 file (`.gltf` or `.glb`).
fn load_gltf_checked(path: &Path) -> Result<ModelData, String> {
    let mut model = load_gltf_plain(path)?;
    if let Some(root) = import_root(path)? {
        // Baked into the vertices. A skin, a clip or a morph target moves vertices by
        // matrices of the file's own, which this would not follow: refused, not half done.
        if !model.rig.skins.is_empty()
            || !model.rig.clips.is_empty()
            || model.parts.iter().any(|p| !p.mesh.morph_targets.is_empty())
        {
            return Err(format!(
                "{}: scale and up_axis in the import settings do not work on a model with skins, clips or morph targets; set them on the instance's Transform",
                path.display()
            ));
        }
        let turn = glam::Mat3::from_mat4(root);
        model.rig.settle(root);
        for part in &mut model.parts {
            part.transform = settled(root, part.transform);
            for p in &mut part.mesh.positions {
                *p = root.transform_point3(Vec3::from(*p)).to_array();
            }
            for n in &mut part.mesh.normals {
                *n = (turn * Vec3::from(*n)).normalize_or_zero().to_array();
            }
        }
    }
    Ok(model)
}

fn load_gltf_plain(path: &Path) -> Result<ModelData, String> {
    let (doc, buffers, images) = gltf_file::import(path)?;

    // An image can be used as color (sRGB) or as data (linear); record which.
    let mut srgb = vec![false; images.len()];
    for mat in doc.materials() {
        if let Some(info) = mat.pbr_metallic_roughness().base_color_texture() {
            srgb[info.texture().source().index()] = true;
        }
        if let Some(info) = mat.emissive_texture() {
            srgb[info.texture().source().index()] = true;
        }
    }
    let mut notes = Notes::default();
    let mut images: Vec<Image> = images.iter().zip(srgb).map(|(d, s)| gltf_image(d, s)).collect();
    for (i, img) in images.iter_mut().enumerate() {
        let (w, h) = (img.width, img.height);
        import_settings::limit_size(img, MAX_TEXTURE_SIDE);
        if (img.width, img.height) != (w, h) {
            notes.push(format!(
                "image {i} is {w}x{h}, over the {MAX_TEXTURE_SIDE} pixels a texture side may have: drawn at {}x{}",
                img.width, img.height
            ));
        }
    }

    let mut model = ModelData {
        images,
        rig: rig::rig_from(&doc, &buffers)?,
        ..Default::default()
    };
    for ext in doc.extensions_used() {
        if !GLTF_EXTENSIONS.contains(&ext) {
            notes.push(format!("extension {ext} ignored"));
        }
    }
    // Per material, the texture coordinate set its textures read (the mesh carries one).
    let mut uv_sets = Vec::new();
    for mat in doc.materials() {
        let (data, set) = gltf_material(&mat, &mut notes);
        model.materials.push(data);
        uv_sets.push(set);
    }
    let default_material = model.materials.len();
    model.materials.push(MaterialData::default());

    let scene = doc
        .default_scene()
        .or_else(|| doc.scenes().next())
        .ok_or("glTF file has no scene")?;
    let mut stack: Vec<(gltf::Node, Mat4)> = scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
    while let Some((node, parent)) = stack.pop() {
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        if let Some(mesh) = node.mesh() {
            for prim in mesh.primitives() {
                if prim.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
                let positions = quant::positions(&prim, &buffers)?;
                let indices: Vec<u32> = match reader.read_indices() {
                    Some(i) => i.into_u32().collect(),
                    None => (0..positions.len() as u32).collect(),
                };
                let normals = match quant::normals(&prim, &buffers)? {
                    Some(n) if n.len() == positions.len() => n,
                    _ => flat_normals(&positions, &indices),
                };
                let set = prim
                    .material()
                    .index()
                    .and_then(|m| uv_sets.get(m).copied())
                    .unwrap_or(0);
                let uvs = match quant::tex_coords(&prim, set, &buffers)? {
                    Some(t) => t,
                    None => {
                        if set > 0 {
                            notes.push(format!("a mesh has no TEXCOORD_{set} for its material"));
                        }
                        vec![[0.0, 0.0]; positions.len()]
                    }
                };
                let colors: Vec<[f32; 4]> = reader
                    .read_colors(0)
                    .map_or_else(Vec::new, |c| c.into_rgba_f32().collect());
                // A broken file with too few colors draws without them.
                let colors = if colors.len() == positions.len() {
                    colors
                } else {
                    Vec::new()
                };
                let skin = node.skin().map(|s| s.index());
                let (mut joints, mut weights) = (Vec::new(), Vec::new());
                if skin.is_some()
                    && let (Some(j), Some(w)) = (reader.read_joints(0), reader.read_weights(0))
                {
                    joints = j.into_u16().collect();
                    weights = w.into_f32().map(normalize_weights).collect();
                }
                let skin =
                    skin.filter(|_| joints.len() == positions.len() && weights.len() == positions.len());
                if skin.is_none() {
                    joints.clear();
                    weights.clear();
                }
                let n = positions.len();
                let morph_targets = reader
                    .read_morph_targets()
                    .map(|(p, nrm, _)| MorphTarget {
                        positions: p.map_or_else(|| vec![[0.0; 3]; n], Iterator::collect),
                        normals: nrm.map_or_else(Vec::new, Iterator::collect),
                    })
                    .collect();
                model.parts.push(Part {
                    mesh: MeshData {
                        positions,
                        normals,
                        uvs,
                        colors,
                        indices,
                        joints,
                        weights,
                        morph_targets,
                        levels: Vec::new(),
                    },
                    material: prim.material().index().unwrap_or(default_material),
                    transform: world,
                    node: Some(node.index()),
                    skin,
                });
            }
        }
        stack.extend(node.children().map(|c| (c, world)));
    }
    if model.parts.is_empty() {
        return Err(format!("glTF {} has no triangle meshes", path.display()));
    }
    model.notes = notes.finish();
    Ok(model)
}

/// Notes of one load, without repeats, bounded by [`NOTES_LIMIT`].
#[derive(Default)]
struct Notes {
    kept: Vec<String>,
    more: usize,
}

impl Notes {
    fn push(&mut self, note: String) {
        if self.kept.contains(&note) {
            return;
        }
        if self.kept.len() < NOTES_LIMIT {
            self.kept.push(note);
        } else {
            self.more += 1;
        }
    }

    fn finish(mut self) -> Vec<String> {
        if self.more > 0 {
            self.kept.truncate(NOTES_LIMIT - 1);
            self.kept.push(format!("{} more notes", self.more + 1));
        }
        self.kept
    }
}

/// One glTF material and the texture coordinate set its textures read (decision 0385). A
/// mesh carries one set, so a texture on another set than the base color's (or the first
/// texture's) is left out with a note. The transform comes from the same texture; one that
/// differs on another texture gets a note.
fn gltf_material(mat: &gltf::Material, notes: &mut Notes) -> (MaterialData, u32) {
    let pbr = mat.pbr_metallic_roughness();
    let named = |name: &'static str, info: Option<gltf::texture::Info>| {
        info.map(|t| {
            let tr = t.texture_transform();
            let set = tr.as_ref().and_then(|x| x.tex_coord()).unwrap_or(t.tex_coord());
            let transform = tr.map(|x| UvTransform {
                offset: x.offset(),
                rotation: x.rotation(),
                scale: x.scale(),
            });
            (name, t.texture().source().index(), set, transform)
        })
    };
    let base = named("base color", pbr.base_color_texture());
    let mr = named("metallic-roughness", pbr.metallic_roughness_texture());
    let emissive = named("emissive", mat.emissive_texture());
    // The crate reads no transform on normal and occlusion textures: they follow the rest.
    let normal = mat
        .normal_texture()
        .map(|t| ("normal", t.texture().source().index(), t.tex_coord(), None));
    let occlusion = mat
        .occlusion_texture()
        .map(|t| ("occlusion", t.texture().source().index(), t.tex_coord(), None));
    let all = [base, mr, emissive, normal, occlusion];
    let lead = all.iter().flatten().next();
    let set = lead.map_or(0, |l| l.2);
    let transform = lead.and_then(|l| l.3);
    let mut keep = |t: Option<(&str, usize, u32, Option<UvTransform>)>| -> Option<usize> {
        let (name, image, s, tr) = t?;
        if s != set {
            notes.push(format!(
                "{name} texture on TEXCOORD_{s} left out (the others use TEXCOORD_{set})"
            ));
            return None;
        }
        // Normal and occlusion textures carry no readable transform of their own.
        if tr.is_some() && tr != transform {
            notes.push(format!(
                "{name} texture's own transform ignored (the material uses one)"
            ));
        }
        Some(image)
    };
    let data = MaterialData {
        base_color: pbr.base_color_factor(),
        metallic: pbr.metallic_factor(),
        roughness: pbr.roughness_factor(),
        base_color_texture: keep(base),
        metallic_roughness_texture: keep(mr),
        normal_texture: keep(normal),
        normal_scale: mat.normal_texture().map_or(1.0, |t| t.scale()),
        emissive: {
            let strength = mat.emissive_strength().unwrap_or(1.0).max(0.0);
            mat.emissive_factor().map(|c| c * strength)
        },
        emissive_texture: keep(emissive),
        alpha_mode: match mat.alpha_mode() {
            gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
            gltf::material::AlphaMode::Mask => AlphaMode::Mask {
                cutoff: mat.alpha_cutoff().unwrap_or(0.5),
            },
            gltf::material::AlphaMode::Blend => AlphaMode::Blend,
        },
        double_sided: mat.double_sided(),
        occlusion_texture: keep(occlusion),
        occlusion_strength: mat
            .occlusion_texture()
            .map_or(1.0, |t| t.strength().clamp(0.0, 1.0)),
        // An identity transform is left out, so such a material draws as one without it.
        uv_transform: transform.filter(|t| {
            *t != UvTransform {
                offset: [0.0; 2],
                rotation: 0.0,
                scale: [1.0; 2],
            }
        }),
        unlit: mat.unlit(),
        name: mat.name().unwrap_or("").to_string(),
        shader: None,
        vertex_data: false,
    };
    (data, set)
}

/// Scales skin weights to sum to 1 (files are allowed to be slightly off).
fn normalize_weights(w: [f32; 4]) -> [f32; 4] {
    let sum = w[0] + w[1] + w[2] + w[3];
    if sum > 0.0 {
        w.map(|x| x / sum)
    } else {
        [1.0, 0.0, 0.0, 0.0]
    }
}

/// Per-vertex normals averaged from faces (used when a glTF mesh has none).
fn flat_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![Vec3::ZERO; positions.len()];
    for tri in indices.as_chunks::<3>().0.iter() {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| Vec3::from(positions[i as usize]));
        let n = (b - a).cross(c - a);
        for &i in tri {
            acc[i as usize] += n;
        }
    }
    acc.into_iter()
        .map(|n| n.normalize_or(Vec3::Y).to_array())
        .collect()
}

/// A glTF image as RGBA8. 16-bit samples keep their high byte and float samples are clamped
/// to 0..1 (decision 0886); two channels are grey and alpha, as the decoder names them.
fn gltf_image(d: &gltf::image::Data, srgb: bool) -> Image {
    use gltf::image::Format;
    let n = (d.width as usize).saturating_mul(d.height as usize);
    let mut rgba = Vec::with_capacity(n.saturating_mul(4));
    let px = &d.pixels;
    // The decoder hands wider samples over in this machine's byte order.
    let wide: Vec<u8> = match d.format {
        Format::R16 | Format::R16G16 | Format::R16G16B16 | Format::R16G16B16A16 => px
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| (u16::from_ne_bytes(*b) >> 8) as u8)
            .collect(),
        Format::R32G32B32FLOAT | Format::R32G32B32A32FLOAT => px
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| (f32::from_ne_bytes(*b).clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect(),
        _ => Vec::new(),
    };
    match d.format {
        Format::R8 => px.iter().for_each(|&r| rgba.extend_from_slice(&[r, r, r, 255])),
        Format::R8G8 => px
            .as_chunks::<2>()
            .0
            .iter()
            .for_each(|c| rgba.extend_from_slice(&[c[0], c[1], 0, 255])),
        Format::R8G8B8 => px
            .as_chunks::<3>()
            .0
            .iter()
            .for_each(|c| rgba.extend_from_slice(&[c[0], c[1], c[2], 255])),
        Format::R8G8B8A8 => rgba.extend_from_slice(px),
        Format::R16 => wide.iter().for_each(|&r| rgba.extend_from_slice(&[r, r, r, 255])),
        Format::R16G16 => wide
            .as_chunks::<2>()
            .0
            .iter()
            .for_each(|c| rgba.extend_from_slice(&[c[0], c[0], c[0], c[1]])),
        Format::R16G16B16 | Format::R32G32B32FLOAT => wide
            .as_chunks::<3>()
            .0
            .iter()
            .for_each(|c| rgba.extend_from_slice(&[c[0], c[1], c[2], 255])),
        Format::R16G16B16A16 | Format::R32G32B32A32FLOAT => rgba.extend_from_slice(&wide),
    }
    // Short pixel data (never from the decoder) draws white rather than out of bounds.
    rgba.resize(n.saturating_mul(4), 255);
    Image {
        width: d.width,
        height: d.height,
        rgba,
        srgb,
    }
}

/// Images that modules make at run time (for example a distance-field font atlas), found by
/// the name `generated:<key>`. The registry holds at most [`generated::LIMIT`] images; the
/// oldest is dropped first, so it cannot grow without bound. Keys should name the content
/// (a hash), so two scenes never clash.
pub mod generated {
    use super::Image;
    use std::sync::{Arc, Mutex};

    pub const LIMIT: usize = 8;
    static IMAGES: Mutex<Vec<(String, Arc<Image>)>> = Mutex::new(Vec::new());

    /// Stores `image` under `key` (replacing an older one with that key).
    pub fn put(key: &str, image: Arc<Image>) {
        let mut all = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|(k, _)| k != key);
        all.push((key.to_string(), image));
        if all.len() > LIMIT {
            all.remove(0);
        }
    }

    pub fn get(key: &str) -> Option<Image> {
        let all = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
        all.iter().find(|(k, _)| k == key).map(|(_, i)| (**i).clone())
    }

    pub fn contains(key: &str) -> bool {
        let all = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
        all.iter().any(|(k, _)| k == key)
    }
}

/// Loads a sprite image by its scene `image` string (see `engine_core::spatial::Sprite`).
pub fn load_image(name: &str, base_dir: &Path) -> Result<Image, String> {
    if let Some(key) = name.strip_prefix("generated:") {
        return generated::get(key)
            .ok_or_else(|| format!("no generated image `{key}` (it was replaced or never made)"));
    }
    if let Some(builtin) = name.strip_prefix("builtin:") {
        return builtin_image(builtin).ok_or_else(|| {
            format!(
                "unknown built-in image `{builtin}`; built-ins are white, circle, soft, round, checker, atlas, font"
            )
        });
    }
    let path = base_dir.join(name);
    let bytes =
        engine_host::files::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut img =
        formats::decode_image(&bytes).map_err(|e| format!("cannot decode {}: {e}", path.display()))?;
    // The sidecar `<file>.import.json` (decision 0551).
    let settings = import_settings::load_for(&path)?;
    if let Some(space) = settings.colour_space {
        img.srgb = space == import_settings::ColourSpace::Srgb;
    }
    if let Some(max) = settings.max_size {
        import_settings::limit_size(&mut img, max);
    }
    Ok(img)
}

/// Refuses a PNG naming more than [`formats::MAX_PIXELS`] before its pixels are allocated
/// (decision 0886), as every other decoder does.
fn png_size_ok(info: &png::Info) -> Result<(), String> {
    let (w, h) = (u64::from(info.width), u64::from(info.height));
    if w.saturating_mul(h) > formats::MAX_PIXELS {
        return Err(format!(
            "image is {w} x {h}; the limit is {} pixels",
            formats::MAX_PIXELS
        ));
    }
    Ok(())
}

/// A grid of heights from 0 to 1, row after row (decision 0475, height field colliders).
#[derive(Debug, Clone, PartialEq)]
pub struct HeightGrid {
    pub width: u32,
    pub height: u32,
    /// `width * height` values, row 0 first.
    pub values: Vec<f32>,
}

/// Loads an image's first channel as heights from 0 to 1, by the same names as
/// [`load_image`]. A 16-bit PNG keeps its 65,536 levels; every other image gives 256.
pub fn load_heights(name: &str, base_dir: &Path) -> Result<HeightGrid, String> {
    if name.starts_with("generated:") || name.starts_with("builtin:") {
        let img = load_image(name, base_dir)?;
        let values = img
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| f32::from(p[0]) / 255.0)
            .collect();
        return Ok(HeightGrid {
            width: img.width,
            height: img.height,
            values,
        });
    }
    let path = base_dir.join(name);
    let bytes =
        engine_host::files::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    decode_png_heights(&bytes).map_err(|e| format!("cannot decode {}: {e}", path.display()))
}

/// The first channel of a PNG as heights from 0 to 1, keeping 16 bits where the file has them.
/// Integer samples map to floats exactly the same way on every machine.
pub fn decode_png_heights(bytes: &[u8]) -> Result<HeightGrid, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // Palettes and 1, 2 or 4-bit samples expand to 8 bits; 16-bit samples stay 16 bits.
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    png_size_ok(reader.info())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let buf = &buf[..info.buffer_size()];
    let channels = info.color_type.samples();
    let pixels = info.width as usize * info.height as usize;
    let values: Vec<f32> = match info.bit_depth {
        png::BitDepth::Sixteen => buf
            .chunks_exact(2 * channels)
            .map(|p| f32::from(u16::from_be_bytes([p[0], p[1]])) / 65535.0)
            .collect(),
        _ => buf
            .chunks_exact(channels)
            .map(|p| f32::from(p[0]) / 255.0)
            .collect(),
    };
    if values.len() != pixels {
        return Err(format!("expected {pixels} samples, found {}", values.len()));
    }
    Ok(HeightGrid {
        width: info.width,
        height: info.height,
        values,
    })
}

/// Decodes a PNG into sRGB RGBA8.
pub fn decode_png(bytes: &[u8]) -> Result<Image, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    png_size_ok(reader.info())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let buf = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf.to_vec(),
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
    };
    Ok(Image {
        width: info.width,
        height: info.height,
        rgba,
        srgb: true,
    })
}

/// Encodes RGBA8 pixels as PNG. Deterministic: same pixels, same bytes.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let ok = {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .and_then(|mut w| w.write_image_data(rgba))
            .is_ok()
    };
    // Writing to memory fails only when `rgba` does not hold width x height pixels; an
    // empty result is the answer then.
    if !ok {
        out.clear();
    }
    out
}

/// Procedural images, so examples need no binary files.
/// Radius in pixels of the disc of `builtin:round` (64 pixels wide): its edge is at
/// `ROUND_RADIUS / 64` from the centre in texture coordinates.
pub const ROUND_RADIUS: f32 = 24.0;

pub fn builtin_image(name: &str) -> Option<Image> {
    let make = |w: u32, h: u32, f: &dyn Fn(u32, u32) -> [u8; 4]| {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&f(x, y));
            }
        }
        Image {
            width: w,
            height: h,
            rgba,
            srgb: true,
        }
    };
    Some(match name {
        "white" => Image::solid([255; 4], true),
        "circle" => make(64, 64, &|x, y| disc(x, y, 32.0, 31.0, [255, 255, 255])),
        // White dot fading smoothly to clear at its edge (particles, glows).
        "soft" => make(64, 64, &|x, y| {
            let (dx, dy) = ((x as f32 + 0.5) / 32.0 - 1.0, (y as f32 + 0.5) / 32.0 - 1.0);
            let t = (1.0 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            [255, 255, 255, (t * t * (3.0 - 2.0 * t) * 255.0).round() as u8]
        }),
        // A disc as a distance field (0.5 on its edge, radius 24 of 64 pixels, fading over 8),
        // for the distance-field shader of panels: rounded corners and round marks (decision
        // 0533). Linear, not sRGB, like the font atlas.
        "round" => {
            let mut img = make(64, 64, &|x, y| {
                let d = Vec2::new(x as f32 + 0.5 - 32.0, y as f32 + 0.5 - 32.0).length();
                let v = ((0.5 + (ROUND_RADIUS - d) / 16.0).clamp(0.0, 1.0) * 255.0).round() as u8;
                [v, v, v, 255]
            });
            img.srgb = false;
            img
        }
        "checker" => make(256, 256, &|x, y| {
            if (x / 32 + y / 32) % 2 == 0 {
                [235, 235, 235, 255]
            } else {
                [60, 60, 70, 255]
            }
        }),
        "font" => font::atlas(),
        // 4x2 atlas of 32x32 cells: row 0 = colored discs, row 1 = framed tiles.
        "atlas" => make(128, 64, &|x, y| {
            const COLORS: [[u8; 3]; 4] = [[230, 80, 70], [90, 190, 90], [80, 140, 230], [240, 200, 60]];
            let (cx, cy) = (x / 32, y / 32);
            let (lx, ly) = (x % 32, y % 32);
            let c = COLORS[cx as usize];
            if cy == 0 {
                disc(lx, ly, 16.0, 14.0, c)
            } else if lx < 2 || ly < 2 || lx > 29 || ly > 29 {
                [20, 20, 30, 255]
            } else {
                [c[0] / 2 + 60, c[1] / 2 + 60, c[2] / 2 + 60, 255]
            }
        }),
        _ => return None,
    })
}

/// Anti-aliased disc of radius `r` centered in a cell of size `2 * half`.
fn disc(x: u32, y: u32, half: f32, r: f32, c: [u8; 3]) -> [u8; 4] {
    let d = Vec2::new(x as f32 + 0.5 - half, y as f32 + 0.5 - half).length();
    let a = (r + 0.5 - d).clamp(0.0, 1.0);
    [c[0], c[1], c[2], (a * 255.0).round() as u8]
}

#[cfg(test)]
mod tests {
    #[test]
    fn heights_keep_sixteen_bits() {
        // A 3 x 1 greyscale 16-bit image: 0, 1 and 65535.
        let mut bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bytes, 3, 1);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Sixteen);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[0, 0, 0, 1, 255, 255]).unwrap();
        }
        let g = super::decode_png_heights(&bytes).unwrap();
        assert_eq!((g.width, g.height), (3, 1));
        assert_eq!(g.values, vec![0.0, 1.0 / 65535.0, 1.0]);
        // 8-bit RGBA: the red channel.
        let g = super::decode_png_heights(&super::encode_png(2, 1, &[51, 0, 0, 255, 255, 9, 9, 0])).unwrap();
        assert_eq!(g.values, vec![0.2, 1.0]);
    }

    use super::*;

    /// CRC-32 of a PNG chunk's type and data.
    fn crc(bytes: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }

    /// A one-pixel PNG whose header says `w` x `h` (its pixel data is far too short).
    fn png_header(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&[0; 4]).unwrap();
        }
        // IHDR follows the 8-byte signature: length (4), type (4), width, height ... CRC.
        out[16..20].copy_from_slice(&w.to_be_bytes());
        out[20..24].copy_from_slice(&h.to_be_bytes());
        let sum = crc(&out[12..29]);
        out[29..33].copy_from_slice(&sum.to_be_bytes());
        out
    }

    #[test]
    fn a_png_over_the_pixel_limit_is_refused_before_it_is_allocated() {
        let big = png_header(8193, 8193);
        let e = decode_png(&big).unwrap_err();
        assert!(e.contains("limit"), "{e}");
        let e = decode_png_heights(&big).unwrap_err();
        assert!(e.contains("limit"), "{e}");
    }

    #[test]
    fn sixteen_bit_and_float_gltf_images_keep_their_colours() {
        let rgba16: Vec<u8> = [0xff00u16, 0x8000, 0x0000, 0xffff]
            .iter()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        let d = gltf::image::Data {
            pixels: rgba16,
            format: gltf::image::Format::R16G16B16A16,
            width: 1,
            height: 1,
        };
        assert_eq!(gltf_image(&d, true).rgba, [255, 128, 0, 255]);
        let grey: Vec<u8> = [0x4000u16, 0x8000].iter().flat_map(|v| v.to_ne_bytes()).collect();
        let d = gltf::image::Data {
            pixels: grey,
            format: gltf::image::Format::R16G16,
            width: 1,
            height: 1,
        };
        assert_eq!(gltf_image(&d, false).rgba, [64, 64, 64, 128]);
        let float: Vec<u8> = [0.5f32, 2.0, -1.0].iter().flat_map(|v| v.to_ne_bytes()).collect();
        let d = gltf::image::Data {
            pixels: float,
            format: gltf::image::Format::R32G32B32FLOAT,
            width: 1,
            height: 1,
        };
        assert_eq!(gltf_image(&d, false).rgba, [128, 255, 0, 255]);
    }

    #[test]
    fn primitives_are_well_formed() {
        for name in [
            "cube",
            "sphere",
            "plane",
            "cylinder",
            "cone",
            "capsule",
            "capsule:0.3:0.9",
        ] {
            let m = primitive(name).unwrap();
            let mesh = &m.parts[0].mesh;
            assert_eq!(mesh.positions.len(), mesh.normals.len());
            assert_eq!(mesh.positions.len(), mesh.uvs.len());
            assert_eq!(mesh.indices.len() % 3, 0);
            assert!(mesh.indices.iter().all(|&i| (i as usize) < mesh.positions.len()));
        }
    }

    #[test]
    fn cube_faces_point_outward() {
        let m = cube();
        for tri in m.indices.as_chunks::<3>().0.iter() {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| Vec3::from(m.positions[i as usize]));
            let n = (b - a).cross(c - a);
            assert!(n.dot(a) > 0.0, "inward-facing triangle");
        }
    }

    fn bounds(name: &str) -> (Vec3, Vec3) {
        let m = primitive(name).unwrap();
        let mesh = &m.parts[0].mesh;
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for p in &mesh.positions {
            lo = lo.min(Vec3::from(*p));
            hi = hi.max(Vec3::from(*p));
        }
        (lo, hi)
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn round_shapes_have_pinned_counts_and_bounds() {
        // (name, vertices, triangles, min, max)
        let cases = [
            (
                "cylinder",
                33 * 2 + 2 * 34,
                32 * 2 + 2 * 32,
                [-0.5, -0.5, -0.5],
                [0.5, 0.5, 0.5],
            ),
            (
                "cone",
                33 * 2 + 34,
                32 * 2 + 32,
                [-0.5, -0.5, -0.5],
                [0.5, 0.5, 0.5],
            ),
            (
                "capsule",
                33 * 18,
                32 * 17 * 2,
                [-0.5, -1.0, -0.5],
                [0.5, 1.0, 0.5],
            ),
            (
                "capsule:0.25:1.5",
                33 * 18,
                32 * 17 * 2,
                [-0.25, -1.75, -0.25],
                [0.25, 1.75, 0.25],
            ),
        ];
        for (name, verts, tris, lo, hi) in cases {
            let m = primitive(name).unwrap();
            let mesh = &m.parts[0].mesh;
            assert_eq!(mesh.positions.len(), verts, "{name} vertices");
            assert_eq!(mesh.indices.len() / 3, tris, "{name} triangles");
            let (l, h) = bounds(name);
            assert!(
                near(l, Vec3::from(lo)) && near(h, Vec3::from(hi)),
                "{name} bounds {l} {h}"
            );
        }
    }

    #[test]
    fn round_shapes_face_outward() {
        for name in ["cylinder", "cone", "capsule", "capsule:0.2:0.7"] {
            let m = primitive(name).unwrap();
            let mesh = &m.parts[0].mesh;
            for tri in mesh.indices.as_chunks::<3>().0.iter() {
                let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| i as usize);
                let (pa, pb, pc) = (
                    Vec3::from(mesh.positions[a]),
                    Vec3::from(mesh.positions[b]),
                    Vec3::from(mesh.positions[c]),
                );
                let face = (pb - pa).cross(pc - pa);
                if face.length() < 1e-6 {
                    continue; // a triangle collapsed at a pole or the apex
                }
                let vertex_normal =
                    Vec3::from(mesh.normals[a]) + Vec3::from(mesh.normals[b]) + Vec3::from(mesh.normals[c]);
                assert!(
                    face.dot(vertex_normal) > 0.0,
                    "{name}: triangle {a} {b} {c} faces against its normals"
                );
            }
        }
    }

    #[test]
    fn capsule_with_arguments_matches_collider_fields() {
        assert!(primitive("capsule:0:1").is_none());
        assert!(primitive("capsule:-1:1").is_none());
        assert!(primitive("capsule:nan:1").is_none());
        assert!(primitive("capsule:0.5").is_none());
        assert!(primitive("capsule:0.5:1:2").is_none());
        assert!(primitive("capsule:0.5:0").is_some()); // a ball
        assert!(primitive("cone:1").is_none());
    }

    #[test]
    fn png_round_trip() {
        let img = builtin_image("atlas").unwrap();
        let bytes = encode_png(img.width, img.height, &img.rgba);
        assert_eq!(decode_png(&bytes).unwrap(), img);
        assert_eq!(bytes, encode_png(img.width, img.height, &img.rgba));
    }
}

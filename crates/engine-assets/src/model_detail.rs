//! What one glTF model is made of, part by part, for the asset bench (package AST-16,
//! decision 0564): triangles and vertices per drawn part, authored detail levels (`_LOD<n>`
//! node names), materials and the sizes of their textures, missing texture files, vertex
//! colours, skins and clips, and the triangles whose winding disagrees with their normals.
//!
//! Ownership, for readers from C: [`model_detail`] returns one owned [`ModelDetail`]; each
//! [`PartDetail`] owns copies of its positions and indices so a caller can measure the levels
//! the renderer would make (the simplifier lives in the render crate). Image pixels are never
//! decoded: sizes come from the PNG or JPEG header.

use std::path::Path;

/// One drawn part: a triangle primitive under a node of the default scene. A mesh used by two
/// nodes is two parts, as the renderer draws it twice.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PartDetail {
    /// The node's name, else the mesh's, else `@<node index>` (the piece syntax, decision 0548).
    pub name: String,
    /// The node index, for `file#@n` pieces.
    pub node: usize,
    /// Authored detail level from a `_LOD<n>` (or `-LOD<n>`, `.LOD<n>`) suffix of the node or
    /// mesh name; `None` when the name has none.
    pub level: Option<u32>,
    /// Material index into [`ModelDetail::materials`]; `None` uses the default material.
    pub material: Option<usize>,
    pub vertices: u32,
    pub triangles: u32,
    pub normals: bool,
    pub colours: bool,
    pub uvs: bool,
    pub skinned: bool,
    /// Triangles whose winding normal points against the mean of their vertex normals: a
    /// flipped face (dark or see-through from outside). 0 without normals.
    pub flipped: u32,
    /// Positions in the mesh's own space, for measuring reduced levels.
    pub positions: Vec<[f32; 3]>,
    /// Triangle list (made 0, 1, 2, ... for unindexed meshes).
    pub indices: Vec<u32>,
}

/// One material and the images its texture slots read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MaterialDetail {
    pub name: String,
    /// (slot, image index) for each slot that has a texture: `base_color`,
    /// `metallic_roughness`, `normal`, `occlusion`, `emissive`.
    pub textures: Vec<(&'static str, usize)>,
}

/// One image of the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImageDetail {
    /// The file it names, or `image <n>` for an embedded image.
    pub name: String,
    /// Pixel size from the header; `None` when missing or not PNG/JPEG.
    pub size: Option<(u32, u32)>,
    /// The file it names is not there.
    pub missing: bool,
    /// Bytes of the encoded image (file or buffer view).
    pub bytes: u64,
}

/// What [`model_detail`] found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelDetail {
    pub parts: Vec<PartDetail>,
    pub materials: Vec<MaterialDetail>,
    pub images: Vec<ImageDetail>,
    pub skins: u32,
    /// Joints over every skin.
    pub joints: u32,
    /// Clip names (`#<index>` for unnamed clips, as `Rig::clip` takes them).
    pub clips: Vec<String>,
}

/// The authored detail level a node or mesh name declares: `Rock_LOD1` is level 1. Case is
/// ignored; the suffix must follow `_`, `-`, `.` or a space and end the name.
pub fn level_of(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let at = lower.rfind("lod")?;
    let digits = &lower[at + 3..];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || digits.len() > 3 {
        return None;
    }
    let before = lower[..at].chars().last()?;
    if !matches!(before, '_' | '-' | '.' | ' ') {
        return None;
    }
    digits.parse().ok()
}

/// Reads the structure and vertex buffers of a `.gltf` or `.glb` file through the file layer.
/// A missing image file is reported, not an error (the whole point is to name it).
pub fn model_detail(path: &Path) -> Result<ModelDetail, String> {
    crate::gltf_file::guarded(path, || model_detail_checked(path))
}

fn model_detail_checked(path: &Path) -> Result<ModelDetail, String> {
    let (doc, buffers) = crate::gltf_file::open(path)?;
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut out = ModelDetail {
        skins: doc.skins().len() as u32,
        joints: doc.skins().map(|s| s.joints().len() as u32).sum(),
        clips: doc
            .animations()
            .map(|a| a.name().map_or_else(|| format!("#{}", a.index()), str::to_string))
            .collect(),
        ..Default::default()
    };
    for mat in doc.materials() {
        let pbr = mat.pbr_metallic_roughness();
        let mut textures = Vec::new();
        let slots = [
            ("base_color", pbr.base_color_texture().map(|t| t.texture())),
            (
                "metallic_roughness",
                pbr.metallic_roughness_texture().map(|t| t.texture()),
            ),
            ("normal", mat.normal_texture().map(|t| t.texture())),
            ("occlusion", mat.occlusion_texture().map(|t| t.texture())),
            ("emissive", mat.emissive_texture().map(|t| t.texture())),
        ];
        for (slot, tex) in slots {
            if let Some(tex) = tex {
                textures.push((slot, tex.source().index()));
            }
        }
        out.materials.push(MaterialDetail {
            name: mat.name().map_or_else(
                || format!("material {}", mat.index().unwrap_or(0)),
                str::to_string,
            ),
            textures,
        });
    }
    for image in doc.images() {
        out.images.push(image_detail(&image, dir, &buffers));
    }
    let Some(scene) = doc.default_scene().or_else(|| doc.scenes().next()) else {
        return Ok(out);
    };
    // Depth-first, children after their parent; a node used twice is reached twice.
    let mut stack: Vec<gltf::Node> = scene.nodes().collect();
    stack.reverse();
    let mut visited = 0usize;
    while let Some(node) = stack.pop() {
        visited += 1;
        // A cycle cannot occur in a valid file, but a bad file must not loop forever.
        if visited > 1_000_000 {
            return Err(format!("{}: node graph too deep or cyclic", path.display()));
        }
        if let Some(mesh) = node.mesh() {
            let name = node
                .name()
                .or(mesh.name())
                .map_or_else(|| format!("@{}", node.index()), str::to_string);
            let level = node
                .name()
                .and_then(level_of)
                .or_else(|| mesh.name().and_then(level_of));
            for prim in mesh.primitives() {
                if prim.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                out.parts.push(part_detail(
                    &prim,
                    &buffers,
                    &name,
                    node.index(),
                    level,
                    node.skin().is_some(),
                ));
            }
        }
        let children: Vec<gltf::Node> = node.children().collect();
        stack.extend(children.into_iter().rev());
    }
    Ok(out)
}

fn part_detail(
    prim: &gltf::Primitive,
    buffers: &[gltf::buffer::Data],
    name: &str,
    node: usize,
    level: Option<u32>,
    skinned: bool,
) -> PartDetail {
    let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
    // An attribute this build cannot read is shown as missing: the report still lists the part.
    let positions = crate::quant::positions(prim, buffers).unwrap_or_default();
    let normals = crate::quant::normals(prim, buffers)
        .ok()
        .flatten()
        .unwrap_or_default();
    let mut indices: Vec<u32> = match reader.read_indices() {
        Some(i) => i.into_u32().collect(),
        None => (0..positions.len() as u32).collect(),
    };
    // A bad index would make every later step read past the vertex list: drop the triangle
    // list of such a part instead (the loader refuses it too).
    if indices.iter().any(|&i| i as usize >= positions.len()) {
        indices.clear();
    }
    indices.truncate(indices.len() / 3 * 3);
    let mut flipped = 0u32;
    if normals.len() == positions.len() {
        for t in indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| positions[i as usize]);
            let face = cross(sub(b, a), sub(c, a));
            let n = t.iter().fold([0.0f32; 3], |s, &i| add(s, normals[i as usize]));
            if dot(face, n) < 0.0 {
                flipped += 1;
            }
        }
    }
    PartDetail {
        name: name.to_string(),
        node,
        level,
        material: prim.material().index(),
        vertices: positions.len() as u32,
        triangles: (indices.len() / 3) as u32,
        normals: !normals.is_empty(),
        colours: prim.get(&gltf::Semantic::Colors(0)).is_some(),
        uvs: prim.get(&gltf::Semantic::TexCoords(0)).is_some(),
        skinned,
        flipped,
        positions,
        indices,
    }
}

fn image_detail(image: &gltf::Image, dir: &Path, buffers: &[gltf::buffer::Data]) -> ImageDetail {
    match image.source() {
        gltf::image::Source::Uri { uri, .. } => {
            let Some(file) = crate::gltf_file::named_file(dir, uri) else {
                return ImageDetail {
                    name: format!("image {}", image.index()),
                    ..Default::default()
                };
            };
            let name = uri.to_string();
            match engine_host::files::read(&file) {
                Ok(bytes) => ImageDetail {
                    name,
                    size: header_size(&bytes),
                    missing: false,
                    bytes: bytes.len() as u64,
                },
                Err(_) => ImageDetail {
                    name,
                    size: None,
                    missing: true,
                    bytes: 0,
                },
            }
        }
        gltf::image::Source::View { view, .. } => {
            let bytes = buffers
                .get(view.buffer().index())
                .and_then(|b| b.0.get(view.offset()..view.offset() + view.length()))
                .unwrap_or(&[]);
            ImageDetail {
                name: image
                    .name()
                    .map_or_else(|| format!("image {}", image.index()), str::to_string),
                size: header_size(bytes),
                missing: false,
                bytes: view.length() as u64,
            }
        }
    }
}

/// Pixel size of a PNG or baseline/progressive JPEG from its header bytes.
pub fn header_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() >= 24 && b[..8] == [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] && &b[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
        let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
        return Some((w, h));
    }
    if b.len() < 4 || b[0] != 0xff || b[1] != 0xd8 {
        return None;
    }
    // JPEG: walk the segments to the first start-of-frame marker.
    let mut at = 2usize;
    while at + 4 <= b.len() {
        if b[at] != 0xff {
            return None;
        }
        let marker = b[at + 1];
        let len = usize::from(u16::from_be_bytes([b[at + 2], b[at + 3]]));
        let sof = matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc);
        if sof && at + 9 <= b.len() {
            let h = u32::from(u16::from_be_bytes([b[at + 5], b[at + 6]]));
            let w = u32::from(u16::from_be_bytes([b[at + 7], b[at + 8]]));
            return Some((w, h));
        }
        if len < 2 {
            return None;
        }
        at += 2 + len;
    }
    None
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_names() {
        assert_eq!(level_of("Rock_LOD1"), Some(1));
        assert_eq!(level_of("rock.lod0"), Some(0));
        assert_eq!(level_of("Rock LOD12"), Some(12));
        assert_eq!(level_of("Rock_LOD"), None);
        assert_eq!(level_of("Clod1"), None);
        assert_eq!(level_of("LOD1"), None);
    }

    #[test]
    fn jpeg_and_png_headers() {
        let png = crate::encode_png(5, 3, &[0; 5 * 3 * 4]);
        assert_eq!(header_size(&png), Some((5, 3)));
        // SOI, an APP0 of 4 bytes, then SOF0 with height 7 and width 9.
        let jpg = [
            0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 11, 8, 0, 7, 0, 9, 3,
        ];
        assert_eq!(header_size(&jpg), Some((9, 7)));
        assert_eq!(header_size(b"nope"), None);
    }
}

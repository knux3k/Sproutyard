//! Cheap facts about asset files for the asset list and checks (decision 0551): the pixel size
//! of a PNG from its header, and the counts of a glTF model without decoding its images.
//! Nothing here keeps what it reads; every answer is a handful of numbers.

use std::path::Path;

/// Pixel size of a PNG from its first 24 bytes, or `None` when the file is not a PNG.
pub fn png_size(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = [0u8; 24];
    let mut file = engine_host::files::open(path).ok()?;
    file.read_exact(&mut head).ok()?;
    if head[..8] != [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] || &head[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
    let h = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
    Some((w, h))
}

/// What a glTF model holds, counted from its structure.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelStats {
    /// Triangle meshes (primitives in triangle mode).
    pub meshes: u32,
    pub triangles: u64,
    /// Triangle primitives with no `NORMAL` attribute.
    pub without_normals: u32,
    pub materials: u32,
    pub images: u32,
    pub skins: u32,
    pub clips: u32,
}

/// Counts a `.gltf` or `.glb` file. Reads the file and its buffers through the file layer;
/// decodes no image.
pub fn inspect_model(path: &Path) -> Result<ModelStats, String> {
    crate::gltf_file::guarded(path, || inspect_checked(path))
}

fn inspect_checked(path: &Path) -> Result<ModelStats, String> {
    let (doc, buffers) = crate::gltf_file::open(path)?;
    let mut s = ModelStats {
        materials: doc.materials().len() as u32,
        images: doc.images().len() as u32,
        skins: doc.skins().len() as u32,
        clips: doc.animations().len() as u32,
        ..Default::default()
    };
    for mesh in doc.meshes() {
        for prim in mesh.primitives() {
            if prim.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            s.meshes += 1;
            if prim.get(&gltf::Semantic::Normals).is_none() {
                s.without_normals += 1;
            }
            let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
            let n = match reader.read_indices() {
                Some(i) => i.into_u32().count(),
                None => prim.get(&gltf::Semantic::Positions).map_or(0, |a| a.count()),
            };
            s.triangles += (n / 3) as u64;
        }
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_png_header() {
        let dir = engine_host::temp_dir("inspect").unwrap();
        let f = dir.path().join("a.png");
        std::fs::write(&f, crate::encode_png(6, 3, &[255; 6 * 3 * 4])).unwrap();
        assert_eq!(png_size(&f), Some((6, 3)));
        std::fs::write(&f, b"not a png at all, no").unwrap();
        assert_eq!(png_size(&f), None);
    }
}

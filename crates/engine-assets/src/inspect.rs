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

/// Pixel size of a PNG, JPEG, WebP or KTX2 file from its header, by content (decision 0550);
/// `None` for anything else or a header that does not parse. Reads at most 64 KiB, and needs
/// none of the decoder features: sizes are plain header fields.
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = Vec::new();
    engine_host::files::open(path)
        .ok()?
        .take(1 << 16)
        .read_to_end(&mut head)
        .ok()?;
    header_size(&head)
}

/// [`image_size`] over the first bytes of a file.
pub fn header_size(h: &[u8]) -> Option<(u32, u32)> {
    use crate::formats::{Format, sniff};
    let be32 = |at: usize| {
        h.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let le32 = |at: usize| {
        h.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let le24 = |at: usize| {
        h.get(at..at + 3)
            .map(|b| u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
    };
    match sniff(h)? {
        Format::Png => (h.get(12..16)? == b"IHDR").then(|| Some((be32(16)?, be32(20)?)))?,
        Format::Ktx2 => Some((le32(20)?, le32(24)?.max(1))),
        Format::WebP => match h.get(12..16)? {
            b"VP8X" => Some((le24(24)? + 1, le24(27)? + 1)),
            b"VP8L" => {
                // 14 bits each, minus one, after the 0x2F signature byte.
                let bits = le32(21)?;
                Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
            }
            b"VP8 " => {
                let w = u32::from(*h.get(26)?) | u32::from(*h.get(27)?) << 8;
                let ht = u32::from(*h.get(28)?) | u32::from(*h.get(29)?) << 8;
                Some((w & 0x3FFF, ht & 0x3FFF))
            }
            _ => None,
        },
        Format::Jpeg => {
            // Walk the marker segments to the first start-of-frame (SOF0..SOF15 but not
            // DHT, JPG, DAC).
            let mut at = 2;
            while at + 4 <= h.len() {
                if h[at] != 0xFF {
                    return None;
                }
                let marker = h[at + 1];
                if marker == 0xFF {
                    at += 1;
                    continue;
                }
                let len = usize::from(h[at + 2]) << 8 | usize::from(h[at + 3]);
                if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                    let ht = u32::from(*h.get(at + 5)?) << 8 | u32::from(*h.get(at + 6)?);
                    let w = u32::from(*h.get(at + 7)?) << 8 | u32::from(*h.get(at + 8)?);
                    return Some((w, ht));
                }
                at += 2 + len;
            }
            None
        }
    }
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

    #[test]
    fn reads_the_size_of_every_format_from_its_header() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/formats");
        for name in [
            "quad.jpg",
            "quad.webp",
            "quad-alpha.webp",
            "quad-rgba8.ktx2",
            "quad-bc1.ktx2",
        ] {
            assert_eq!(image_size(&dir.join(name)), Some((16, 16)), "{name}");
        }
        assert_eq!(header_size(b"not an image at all"), None);
        assert_eq!(header_size(&[0xFF, 0xD8, 0xFF]), None);
    }
}

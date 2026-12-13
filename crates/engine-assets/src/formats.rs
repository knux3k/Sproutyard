//! Image file formats found by content (decision 0550).
//!
//! `load_image` reads a file's first bytes, not its name, to choose a decoder, so a JPEG
//! called `a.png` still loads. Every format past PNG is a cargo feature of this crate (`jpeg`,
//! `webp`, `ktx2`); a build without one answers a file of that format with a sentence that
//! names the format and the feature, never with a PNG error. Every decoder here is handed the
//! whole file as a slice and a pixel bound ([`MAX_PIXELS`]) taken before it allocates.
//!
//! C comparison: [`sniff`] is the `switch` on magic bytes a loader does before picking a
//! `decode_*` function; each decoder returns `Result<Image, String>` where C would return NULL
//! and set a message. The decoded pixels are an owned `Vec<u8>` (RGBA8) the caller keeps.

use crate::Image;

/// Most pixels one decoded image may hold (an 8192 x 8192 texture). A file naming more is
/// refused before its pixels are allocated.
pub const MAX_PIXELS: u64 = 1 << 26;

/// An image file format, told apart by its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    WebP,
    Ktx2,
}

impl Format {
    /// Name as shown in messages.
    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
            Format::WebP => "WebP",
            Format::Ktx2 => "KTX2",
        }
    }

    /// Cargo feature of this crate that decodes it (`None` for PNG, always built).
    pub fn feature(self) -> Option<&'static str> {
        match self {
            Format::Png => None,
            Format::Jpeg => Some("jpeg"),
            Format::WebP => Some("webp"),
            Format::Ktx2 => Some("ktx2"),
        }
    }

    /// True when this build can decode the format.
    pub fn built(self) -> bool {
        match self {
            Format::Png => true,
            Format::Jpeg => cfg!(feature = "jpeg"),
            Format::WebP => cfg!(feature = "webp"),
            Format::Ktx2 => cfg!(feature = "ktx2"),
        }
    }
}

/// The format of `bytes` by its magic number, or `None` when it is none of the four.
pub fn sniff(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(Format::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Format::Jpeg)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(Format::WebP)
    } else if bytes.starts_with(&[
        0xAB, b'K', b'T', b'X', b' ', b'2', b'0', 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
    ]) {
        Some(Format::Ktx2)
    } else {
        None
    }
}

/// Decodes an image file of any supported format into RGBA8.
pub fn decode_image(bytes: &[u8]) -> Result<Image, String> {
    let format = sniff(bytes)
        .ok_or_else(|| "unknown image format (not PNG, JPEG, WebP or KTX2 by its first bytes)".to_string())?;
    if !format.built() {
        return Err(format!(
            "{} image: this build has no {} decoder (cargo feature `{}` of engine-assets)",
            format.name(),
            format.name(),
            format.feature().unwrap_or("")
        ));
    }
    match format {
        Format::Png => crate::decode_png(bytes),
        Format::Jpeg => decode_jpeg(bytes),
        Format::WebP => decode_webp(bytes),
        Format::Ktx2 => decode_ktx2(bytes),
    }
}

/// Refuses sizes that are zero or past [`MAX_PIXELS`].
#[cfg(any(feature = "jpeg", feature = "webp", feature = "ktx2"))]
fn check_size(width: u64, height: u64) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("image has no pixels".into());
    }
    if width.saturating_mul(height) > MAX_PIXELS {
        return Err(format!(
            "image is {width} x {height}; the limit is {MAX_PIXELS} pixels"
        ));
    }
    Ok(())
}

#[cfg(feature = "jpeg")]
fn decode_jpeg(bytes: &[u8]) -> Result<Image, String> {
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;

    // The side limit keeps `width * height` from overflowing before `check_size` looks.
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(1 << 15)
        .set_max_height(1 << 15);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(|e| format!("JPEG: {e:?}"))?;
    let info = decoder.info().ok_or("JPEG: no image header")?;
    check_size(u64::from(info.width), u64::from(info.height))?;
    let rgba = decoder.decode().map_err(|e| format!("JPEG: {e:?}"))?;
    let want = info.width as usize * info.height as usize * 4;
    if rgba.len() != want {
        return Err(format!(
            "JPEG: expected {want} bytes of pixels, got {}",
            rgba.len()
        ));
    }
    Ok(Image {
        width: u32::from(info.width),
        height: u32::from(info.height),
        rgba,
        srgb: true,
    })
}

#[cfg(not(feature = "jpeg"))]
fn decode_jpeg(_: &[u8]) -> Result<Image, String> {
    Err("JPEG decoding is not built".into())
}

#[cfg(feature = "webp")]
fn decode_webp(bytes: &[u8]) -> Result<Image, String> {
    let mut decoder =
        image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).map_err(|e| format!("WebP: {e}"))?;
    let (width, height) = decoder.dimensions();
    check_size(u64::from(width), u64::from(height))?;
    // Chunks the decoder reads besides pixels (metadata) stay inside the file's own size.
    decoder.set_memory_limit(bytes.len().saturating_mul(4).max(1 << 20));
    let size = decoder.output_buffer_size().ok_or("WebP: image too large")?;
    let mut buf = vec![0u8; size];
    decoder.read_image(&mut buf).map_err(|e| format!("WebP: {e}"))?;
    let rgba = if decoder.has_alpha() {
        buf
    } else {
        buf.as_chunks::<3>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect()
    };
    Ok(Image {
        width,
        height,
        rgba,
        srgb: true,
    })
}

#[cfg(not(feature = "webp"))]
fn decode_webp(_: &[u8]) -> Result<Image, String> {
    Err("WebP decoding is not built".into())
}

#[cfg(feature = "ktx2")]
fn decode_ktx2(bytes: &[u8]) -> Result<Image, String> {
    use ktx2::Format as F;

    let reader = ktx2::Reader::new(bytes).map_err(|e| format!("KTX2: {e}"))?;
    let head = reader.header();
    if let Some(scheme) = head.supercompression_scheme {
        return Err(format!(
            "KTX2: supercompression {scheme:?} is not supported; save the file with no supercompression"
        ));
    }
    if head.layer_count > 1 || head.face_count != 1 || head.pixel_depth > 1 {
        return Err("KTX2: arrays, cube maps and 3D textures are not supported; only one 2D image".into());
    }
    let (width, height) = (head.pixel_width, head.pixel_height.max(1));
    check_size(u64::from(width), u64::from(height))?;
    let format = head
        .format
        .ok_or("KTX2: the file holds Basis Universal data, which is not supported")?;
    // Level 0 is the full-size image; smaller levels are rebuilt by the renderer when needed.
    let level = reader
        .levels()
        .next()
        .ok_or("KTX2: the file has no image level")?;
    let data = level.data;
    let (w, h) = (width as usize, height as usize);
    let need = |bytes_per_pixel: usize| -> Result<(), String> {
        let want = w * h * bytes_per_pixel;
        if data.len() < want {
            return Err(format!(
                "KTX2: level 0 has {} bytes, {want} are needed",
                data.len()
            ));
        }
        Ok(())
    };
    // `true` when the format names sRGB encoding.
    let (rgba, srgb) = match format {
        F::R8G8B8A8_UNORM | F::R8G8B8A8_SRGB => {
            need(4)?;
            (data[..w * h * 4].to_vec(), format == F::R8G8B8A8_SRGB)
        }
        F::B8G8R8A8_UNORM | F::B8G8R8A8_SRGB => {
            need(4)?;
            let px = data[..w * h * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|c| [c[2], c[1], c[0], c[3]])
                .collect();
            (px, format == F::B8G8R8A8_SRGB)
        }
        F::R8G8B8_UNORM | F::R8G8B8_SRGB => {
            need(3)?;
            let px = data[..w * h * 3]
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|c| [c[0], c[1], c[2], 255])
                .collect();
            (px, format == F::R8G8B8_SRGB)
        }
        F::R8G8_UNORM => {
            need(2)?;
            let px = data[..w * h * 2]
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|c| [c[0], c[1], 0, 255])
                .collect();
            (px, false)
        }
        F::R8_UNORM | F::R8_SRGB => {
            need(1)?;
            let px = data[..w * h].iter().flat_map(|&r| [r, r, r, 255]).collect();
            (px, format == F::R8_SRGB)
        }
        F::BC1_RGB_UNORM_BLOCK | F::BC1_RGB_SRGB_BLOCK => (
            blocks(data, w, h, 8, texture2ddecoder::decode_bc1)?,
            format == F::BC1_RGB_SRGB_BLOCK,
        ),
        F::BC1_RGBA_UNORM_BLOCK | F::BC1_RGBA_SRGB_BLOCK => (
            blocks(data, w, h, 8, texture2ddecoder::decode_bc1a)?,
            format == F::BC1_RGBA_SRGB_BLOCK,
        ),
        F::BC3_UNORM_BLOCK | F::BC3_SRGB_BLOCK => (
            blocks(data, w, h, 16, texture2ddecoder::decode_bc3)?,
            format == F::BC3_SRGB_BLOCK,
        ),
        F::BC7_UNORM_BLOCK | F::BC7_SRGB_BLOCK => (
            blocks(data, w, h, 16, texture2ddecoder::decode_bc7)?,
            format == F::BC7_SRGB_BLOCK,
        ),
        other => {
            return Err(format!(
                "KTX2: pixel format {other:?} is not supported (supported: R8, R8G8, R8G8B8, R8G8B8A8, B8G8R8A8, BC1, BC3, BC7)"
            ));
        }
    };
    Ok(Image {
        width,
        height,
        rgba,
        srgb,
    })
}

/// A `texture2ddecoder` block decoder: data, width, height, one `u32` per texel out.
#[cfg(feature = "ktx2")]
type BlockDecoder = fn(&[u8], usize, usize, &mut [u32]) -> Result<(), &'static str>;

/// Decodes 4 x 4 texel blocks of `block_bytes` each into RGBA8. `decode` writes one `u32` per
/// texel, blue in the lowest byte.
#[cfg(feature = "ktx2")]
fn blocks(
    data: &[u8],
    w: usize,
    h: usize,
    block_bytes: usize,
    decode: BlockDecoder,
) -> Result<Vec<u8>, String> {
    let want = w.div_ceil(4) * h.div_ceil(4) * block_bytes;
    if data.len() < want {
        return Err(format!(
            "KTX2: level 0 has {} bytes, {want} are needed",
            data.len()
        ));
    }
    let mut texels = vec![0u32; w * h];
    decode(&data[..want], w, h, &mut texels).map_err(|e| format!("KTX2: {e}"))?;
    Ok(texels
        .iter()
        .flat_map(|t| {
            let [b, g, r, a] = t.to_le_bytes();
            [r, g, b, a]
        })
        .collect())
}

#[cfg(not(feature = "ktx2"))]
fn decode_ktx2(_: &[u8]) -> Result<Image, String> {
    Err("KTX2 decoding is not built".into())
}

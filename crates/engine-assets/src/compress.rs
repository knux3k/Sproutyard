//! GPU block compression of model textures (decisions 0283 and 0593). BC7 for desktop GPUs
//! and the Steam Deck; ASTC 4x4 and ETC2 RGBA for phone and standalone-headset GPUs, which
//! have no BC formats. Each stores 8 bits per texel instead of 32, so textures take a quarter
//! of the memory and bandwidth. GPUs with none of these keep uncompressed textures.
//!
//! Encoding is slow, so results are kept in a bounded disk cache keyed by the texels, and a
//! package prepares them into its pack (decision 0559). Feature `blocks` is this module with
//! no encoder, for builds that only read what a pack prepared (a phone build); `compress`
//! adds the BC7 encoder and `phone-blocks` the ASTC and ETC2 ones.

use crate::Image;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};

/// A block format the GPU samples directly. All three use 4x4 texels in 16 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    /// BC7 (BPTC): desktop GPUs.
    Bc7,
    /// ASTC LDR with 4x4 blocks: nearly every phone GPU with Vulkan.
    Astc,
    /// ETC2 RGBA8 (ETC2 colour with EAC alpha): phone GPUs without ASTC.
    Etc2,
}

impl Codec {
    /// Every codec, in the order a renderer prefers them when a GPU has several.
    pub const ALL: [Codec; 3] = [Codec::Bc7, Codec::Astc, Codec::Etc2];

    fn tag(self) -> u8 {
        match self {
            Codec::Bc7 => 1,
            Codec::Astc => 2,
            Codec::Etc2 => 3,
        }
    }

    /// What a pack names this codec's prepared blocks (`<name>/<key>`, decision 0559).
    pub fn prepared_name(self) -> &'static str {
        match self {
            Codec::Bc7 => PREPARED,
            Codec::Astc => "astc",
            Codec::Etc2 => "etc2",
        }
    }

    /// True when this build can encode the codec (not just read prepared blocks).
    pub fn can_encode(self) -> bool {
        match self {
            Codec::Bc7 => cfg!(all(feature = "compress", not(target_os = "android"))),
            Codec::Astc | Codec::Etc2 => cfg!(all(feature = "phone-blocks", not(target_os = "android"))),
        }
    }
}

/// Block width and height, in texels.
pub const BLOCK: u32 = 4;
/// Bytes per block (the same for every [`Codec`]).
pub const BLOCK_BYTES: u32 = 16;

/// A compressed texture: blocks of level 0 first, then each mip level.
#[derive(Debug, Clone, PartialEq)]
pub struct Blocks {
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub levels: Vec<Vec<u8>>,
}

impl Blocks {
    /// Bytes on the GPU.
    pub fn bytes(&self) -> usize {
        self.levels.iter().map(Vec::len).sum()
    }
}

/// Size of level `level` of a `width` x `height` texture, at least 1.
pub fn level_size(width: u32, height: u32, level: usize) -> (u32, u32) {
    ((width >> level).max(1), (height >> level).max(1))
}

/// Blocks across and down of a level (its size rounded up to whole blocks).
pub fn blocks_of(w: u32, h: u32) -> (u32, u32) {
    (w.div_ceil(BLOCK), h.div_ceil(BLOCK))
}

/// Compresses `image` and its mip levels (`mips`, largest first, as [`crate::mips::chain`]
/// makes them). `None` when level 0 is not a whole number of blocks (GPUs need that, and such
/// textures stay uncompressed) or when this build has no encoder for `codec`.
pub fn compress(image: &Image, mips: &[Vec<u8>], codec: Codec) -> Option<Blocks> {
    if !codec.can_encode()
        || image.width == 0
        || image.height == 0
        || !image.width.is_multiple_of(BLOCK)
        || !image.height.is_multiple_of(BLOCK)
        || image.rgba.len() != (4 * image.width * image.height) as usize
    {
        return None;
    }
    let alpha = image.rgba.as_chunks::<4>().0.iter().any(|t| t[3] != 255);
    let mut sizes = vec![(image.width, image.height, image.rgba.as_slice())];
    for (i, texels) in mips.iter().enumerate() {
        let (w, h) = level_size(image.width, image.height, i + 1);
        if texels.len() != (4 * w * h) as usize {
            break;
        }
        sizes.push((w, h, texels.as_slice()));
    }
    let levels = encode_levels(&sizes, codec, alpha, image.srgb)?;
    Some(Blocks {
        codec,
        width: image.width,
        height: image.height,
        levels,
    })
}

/// Encodes every level, or `None` when the encoder refused (only ASTC can).
#[cfg_attr(
    any(not(feature = "phone-blocks"), target_os = "android"),
    allow(unused_variables)
)]
fn encode_levels(
    levels: &[(u32, u32, &[u8])],
    codec: Codec,
    alpha: bool,
    srgb: bool,
) -> Option<Vec<Vec<u8>>> {
    match codec {
        #[cfg(all(feature = "phone-blocks", not(target_os = "android")))]
        Codec::Astc => astc::encode_levels(levels, alpha, srgb),
        _ => Some(
            levels
                .iter()
                .map(|&(w, h, texels)| {
                    let (pw, ph, padded) = pad(texels, w, h);
                    encode_strips(&padded, pw, ph, codec, alpha)
                })
                .collect(),
        ),
    }
}

/// `texels` padded to whole blocks by repeating the last row and column (small mips are not
/// whole blocks). Borrows when nothing needs padding.
fn pad(texels: &[u8], w: u32, h: u32) -> (u32, u32, std::borrow::Cow<'_, [u8]>) {
    let (bw, bh) = blocks_of(w, h);
    let (pw, ph) = (bw * BLOCK, bh * BLOCK);
    if (pw, ph) == (w, h) {
        return (pw, ph, std::borrow::Cow::Borrowed(texels));
    }
    let mut p = vec![0u8; (4 * pw * ph) as usize];
    for y in 0..ph {
        for x in 0..pw {
            let s = (4 * (y.min(h - 1) * w + x.min(w - 1))) as usize;
            let d = (4 * (y * pw + x)) as usize;
            p[d..d + 4].copy_from_slice(&texels[s..s + 4]);
        }
    }
    (pw, ph, std::borrow::Cow::Owned(p))
}

/// Encodes one padded level (`pw` x `ph`, whole blocks) with a block-at-a-time encoder.
/// Rows of blocks are split across the CPU's threads.
#[cfg_attr(
    any(
        not(any(feature = "compress", feature = "phone-blocks")),
        target_os = "android"
    ),
    allow(unused_variables)
)]
fn encode_strips(data: &[u8], pw: u32, ph: u32, codec: Codec, alpha: bool) -> Vec<u8> {
    let (bw, bh) = (pw / BLOCK, ph / BLOCK);
    let row_bytes = (bw * BLOCK_BYTES) as usize;
    let mut out = vec![0u8; row_bytes * bh as usize];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as u32;
    let rows_per = bh.div_ceil(threads.clamp(1, bh));
    std::thread::scope(|scope| {
        for (i, chunk) in out.chunks_mut(row_bytes * rows_per as usize).enumerate() {
            let first = i as u32 * rows_per * BLOCK;
            let rows = (chunk.len() / row_bytes) as u32 * BLOCK;
            let start = (4 * first * pw) as usize;
            let strip = &data[start..start + (4 * rows * pw) as usize];
            scope.spawn(move || encode_strip(strip, pw, rows, codec, alpha, chunk));
        }
    });
    out
}

#[cfg_attr(
    any(
        not(any(feature = "compress", feature = "phone-blocks")),
        target_os = "android"
    ),
    allow(unused_variables)
)]
fn encode_strip(strip: &[u8], width: u32, rows: u32, codec: Codec, alpha: bool, out: &mut [u8]) {
    match codec {
        #[cfg(all(feature = "compress", not(target_os = "android")))]
        Codec::Bc7 => {
            let surface = intel_tex_2::RgbaSurface {
                data: strip,
                width,
                height: rows,
                stride: 4 * width,
            };
            let settings = if alpha {
                intel_tex_2::bc7::alpha_basic_settings()
            } else {
                intel_tex_2::bc7::opaque_basic_settings()
            };
            intel_tex_2::bc7::compress_blocks_into(&settings, &surface, out);
        }
        #[cfg(all(feature = "phone-blocks", not(target_os = "android")))]
        Codec::Etc2 => {
            // etcpak reads ETC texels as BGRA (blue in the lowest byte): a swapped copy.
            let mut bgra = strip.to_vec();
            for t in bgra.as_chunks_mut::<4>().0 {
                t.swap(0, 2);
            }
            let surface = ctt_etcpak::Surface::new(&bgra, width, rows);
            ctt_etcpak::etc2_rgba::compress_blocks_into(&surface, true, out);
        }
        // No encoder in this build: `compress` returned `None` before getting here.
        _ => {}
    }
}

/// ASTC through Arm's astcenc (decision 0593).
#[cfg(all(feature = "phone-blocks", not(target_os = "android")))]
mod astc {
    use ctt_astcenc as enc;

    /// Encodes each level with one context, spread over the rayon pool by astcenc itself.
    /// `None` when astcenc refuses (it reports a bad configuration or image as an error).
    pub(super) fn encode_levels(
        levels: &[(u32, u32, &[u8])],
        alpha: bool,
        srgb: bool,
    ) -> Option<Vec<Vec<u8>>> {
        let profile = if srgb {
            enc::Profile::LdrSrgb
        } else {
            enc::Profile::Ldr
        };
        let mut flags = enc::Flags::USE_DECODE_UNORM8;
        if alpha {
            flags |= enc::Flags::USE_ALPHA_WEIGHT;
        }
        let config = enc::config_init(profile, 4, 4, 1, enc::Preset::Medium, flags).ok()?;
        let mut ctx = enc::Context::new_parallel(&config).ok()?;
        let mut out = Vec::with_capacity(levels.len());
        for &(w, h, texels) in levels {
            let (bw, bh) = super::blocks_of(w, h);
            let mut blocks = vec![0u8; (bw * bh * super::BLOCK_BYTES) as usize];
            // astcenc reads but never writes the texels; its image struct only has a mutable
            // pointer type. The copy keeps `texels` (borrowed from the caller) untouched.
            let mut copy = texels.to_vec();
            // One slice per depth layer: the image is 2D, so one pointer, to `copy`, which
            // outlives the call below. No `unsafe` here: taking a raw pointer is safe, and
            // the crate's `compress` is the C call (its own SAFETY notes cover it).
            let mut layers = [copy.as_mut_ptr().cast::<std::ffi::c_void>()];
            let mut image = enc::bindings::astcenc_image {
                dim_x: w,
                dim_y: h,
                dim_z: 1,
                data_type: enc::bindings::astcenc_type_ASTCENC_TYPE_U8,
                data: layers.as_mut_ptr(),
            };
            ctx.compress(&mut image, enc::Swizzle::IDENTITY, &mut blocks)
                .ok()?;
            ctx.compress_reset().ok()?;
            out.push(blocks);
        }
        Some(out)
    }
}

/// Format version of cache files; bump when the encoder or its settings change.
const VERSION: u32 = 1;
const MAGIC: &[u8; 4] = b"MTXC";

/// Default size limit of the texture cache.
pub const CACHE_LIMIT: u64 = 2 << 30;

/// The texture cache folder: `SPROUTYARD_TEXTURE_CACHE` if set (`off` turns the cache off),
/// else `sproutyard/textures` in the user's cache folder (`%LOCALAPPDATA%` on Windows,
/// `$XDG_CACHE_HOME` or `~/.cache` elsewhere).
pub fn cache_dir() -> Option<PathBuf> {
    let var = |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(v) = var("SPROUTYARD_TEXTURE_CACHE") {
        return (v != Path::new("off")).then_some(v);
    }
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))
    }?;
    Some(base.join("sproutyard").join("textures"))
}

/// What a pack names prepared BC7 blocks (`bc7/<key>`, decision 0559); see
/// [`Codec::prepared_name`] for the others.
pub const PREPARED: &str = "bc7";

/// [`compress`] through the blocks a mounted pack prepared at build time (decision 0559),
/// then the disk cache in `dir` (none: no cache), which is kept under `limit` bytes by
/// deleting the least recently used files.
pub fn compress_cached(
    image: &Image,
    mips: &[Vec<u8>],
    codec: Codec,
    dir: Option<&Path>,
    limit: u64,
) -> Option<Blocks> {
    let packed = engine_host::files::mounted();
    if dir.is_none() && !packed {
        return compress(image, mips, codec);
    }
    let key = key(image, mips, codec);
    if packed
        && let Some(b) =
            engine_host::files::prepared(codec.prepared_name(), &key).and_then(|b| parse(&b, image, codec))
    {
        return Some(b);
    }
    let Some(dir) = dir else {
        return compress(image, mips, codec);
    };
    let path = dir.join(format!("{key}.mtxc"));
    if let Some(b) = std::fs::read(&path).ok().and_then(|b| parse(&b, image, codec)) {
        // Mark it used, so eviction keeps it.
        if let Ok(f) = std::fs::File::options().write(true).open(&path) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        return Some(b);
    }
    let blocks = compress(image, mips, codec)?;
    if write(dir, &path, &blocks).is_ok() {
        evict(dir, limit);
    }
    Some(blocks)
}

/// The prepared form of `image` for a pack (decision 0559): its key and the bytes
/// [`compress_cached`] finds under `<codec>/<key>` ([`Codec::prepared_name`]), or `None` when
/// it stays uncompressed.
pub fn prepare(image: &Image, mips: &[Vec<u8>], codec: Codec) -> Option<(String, Vec<u8>)> {
    let blocks = compress(image, mips, codec)?;
    Some((key(image, mips, codec), to_bytes(&blocks)))
}

fn key(image: &Image, mips: &[Vec<u8>], codec: Codec) -> String {
    let mut h = Sha256::new();
    h.update(VERSION.to_le_bytes());
    h.update([codec.tag(), image.srgb as u8]);
    h.update(image.width.to_le_bytes());
    h.update(image.height.to_le_bytes());
    h.update(&image.rgba);
    for m in mips {
        h.update((m.len() as u64).to_le_bytes());
        h.update(m);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn parse(bytes: &[u8], image: &Image, codec: Codec) -> Option<Blocks> {
    let (head, mut rest) = bytes.split_at_checked(13)?;
    if &head[..4] != MAGIC
        || u32::from_le_bytes(head[4..8].try_into().ok()?) != VERSION
        || head[8] != codec.tag()
    {
        return None;
    }
    let count = u32::from_le_bytes(head[9..13].try_into().ok()?) as usize;
    let mut levels = Vec::with_capacity(count.min(32));
    for level in 0..count {
        let (w, h) = level_size(image.width, image.height, level);
        let (bw, bh) = blocks_of(w, h);
        let (data, more) = rest.split_at_checked((bw * bh * BLOCK_BYTES) as usize)?;
        levels.push(data.to_vec());
        rest = more;
    }
    (rest.is_empty() && !levels.is_empty()).then_some(Blocks {
        codec,
        width: image.width,
        height: image.height,
        levels,
    })
}

/// The cache file's bytes: magic, version, codec, level count, then the levels.
fn to_bytes(b: &Blocks) -> Vec<u8> {
    let mut out = Vec::with_capacity(13 + b.bytes());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.push(b.codec.tag());
    out.extend_from_slice(&(b.levels.len() as u32).to_le_bytes());
    for l in &b.levels {
        out.extend_from_slice(l);
    }
    out
}

/// Writes to a temporary name, then renames, so a crash never leaves a half file.
fn write(dir: &Path, path: &Path, b: &Blocks) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&to_bytes(b))?;
    drop(f);
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Deletes the least recently used cache files until the folder is under three quarters
/// of `limit`, once it is over `limit`.
fn evict(dir: &Path, limit: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "mtxc"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= limit {
        return;
    }
    files.sort();
    for (_, len, path) in files {
        if total <= limit / 4 * 3 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32, alpha: bool) -> Image {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let a = if alpha { (x * 255 / w) as u8 } else { 255 };
                rgba.extend([(x * 255 / w) as u8, (y * 255 / h) as u8, 128, a]);
            }
        }
        Image {
            width: w,
            height: h,
            rgba,
            srgb: true,
        }
    }

    #[cfg(all(feature = "compress", not(target_os = "android")))]
    #[test]
    fn levels_are_whole_blocks_and_odd_sizes_are_refused() {
        let img = image(16, 8, false);
        let mips = crate::mips::chain(&img, crate::mips::MipKind::Linear);
        let b = compress(&img, &mips, Codec::Bc7).unwrap();
        let sizes: Vec<usize> = b.levels.iter().map(Vec::len).collect();
        // 16x8, 8x4, 4x2, 2x1, 1x1: 8, 2, 1, 1, 1 blocks.
        assert_eq!(sizes, [128, 32, 16, 16, 16]);
        assert!(compress(&image(10, 8, false), &[], Codec::Bc7).is_none());
    }

    /// Mean absolute error per channel between `rgba` and what the blocks decode to.
    #[cfg(all(feature = "phone-blocks", not(target_os = "android")))]
    fn error(rgba: &[u8], w: u32, h: u32, blocks: &[u8], codec: Codec) -> f64 {
        let mut texels = vec![0u32; (w * h) as usize];
        let (w, h) = (w as usize, h as usize);
        match codec {
            Codec::Astc => texture2ddecoder::decode_astc(blocks, w, h, 4, 4, &mut texels).unwrap(),
            Codec::Etc2 => texture2ddecoder::decode_etc2_rgba8(blocks, w, h, &mut texels).unwrap(),
            Codec::Bc7 => texture2ddecoder::decode_bc7(blocks, w, h, &mut texels).unwrap(),
        }
        // The decoder writes BGRA (blue in the lowest byte).
        let mut sum = 0u64;
        for (t, want) in texels.iter().zip(rgba.as_chunks::<4>().0) {
            let [b, g, r, a] = t.to_le_bytes();
            for (x, y) in [r, g, b, a].iter().zip(want) {
                sum += u64::from(x.abs_diff(*y));
            }
        }
        sum as f64 / (w * h * 4) as f64
    }

    /// Phone blocks decode back close to the texels, with alpha, for every level; the
    /// prepared name keeps them apart from BC7 in a pack (decision 0593).
    #[cfg(all(feature = "phone-blocks", not(target_os = "android")))]
    #[test]
    fn astc_and_etc2_decode_back_to_the_image() {
        let img = image(32, 16, true);
        let mips = crate::mips::chain(&img, crate::mips::MipKind::Linear);
        // ETC2 is the coarser of the two: one base colour per half block, so this test's steep
        // two-way gradient (32 levels a texel at level 1) costs it more. Alpha stays within 2.
        for (codec, most) in [(Codec::Astc, 3.0), (Codec::Etc2, 10.0)] {
            let b = compress(&img, &mips, codec).unwrap();
            let sizes: Vec<usize> = b.levels.iter().map(Vec::len).collect();
            // 32x16, 16x8, 8x4, 4x2, 2x1, 1x1: 32, 8, 2, 1, 1, 1 blocks of 16 bytes.
            assert_eq!(sizes, [512, 128, 32, 16, 16, 16], "{codec:?}");
            let e = error(&img.rgba, 32, 16, &b.levels[0], codec);
            assert!(e < most, "{codec:?} mean error {e}");
            let e1 = error(&mips[0], 16, 8, &b.levels[1], codec);
            assert!(e1 < most, "{codec:?} level 1 mean error {e1}");
        }
        let names: Vec<&str> = Codec::ALL.iter().map(|c| c.prepared_name()).collect();
        assert_eq!(names, ["bc7", "astc", "etc2"]);
        let (ka, _) = prepare(&img, &mips, Codec::Astc).unwrap();
        let (ke, _) = prepare(&img, &mips, Codec::Etc2).unwrap();
        assert_ne!(ka, ke, "the key names the codec");
    }

    /// A build that only reads blocks encodes nothing and says so.
    #[test]
    fn codecs_without_an_encoder_give_none() {
        let img = image(16, 16, false);
        for codec in Codec::ALL {
            assert_eq!(
                compress(&img, &[], codec).is_some(),
                codec.can_encode(),
                "{codec:?}"
            );
        }
    }

    #[cfg(all(feature = "compress", not(target_os = "android")))]
    #[test]
    fn cache_returns_the_same_blocks_and_stays_under_its_limit() {
        let tmp = engine_host::temp_dir("mtxc").unwrap();
        let dir = tmp.path().join("cache");
        let img = image(32, 32, true);
        let fresh = compress(&img, &[], Codec::Bc7).unwrap();
        let a = compress_cached(&img, &[], Codec::Bc7, Some(&dir), CACHE_LIMIT).unwrap();
        let b = compress_cached(&img, &[], Codec::Bc7, Some(&dir), CACHE_LIMIT).unwrap();
        assert_eq!(a, fresh);
        assert_eq!(b, fresh);
        // Over the limit, old files go.
        for i in 0..8u8 {
            let mut other = image(32, 32, false);
            other.rgba[0] = i;
            compress_cached(&other, &[], Codec::Bc7, Some(&dir), 4 * 1040).unwrap();
        }
        let total: u64 = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.metadata().unwrap().len())
            .sum();
        assert!(total <= 4 * 1040, "cache holds {total} bytes");
    }
}

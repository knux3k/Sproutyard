//! Images made by game code that may change every frame (decision 0184): a screen inside the
//! world, a minimap, a painted canvas. Drawn wherever an image name goes (`Sprite::image`,
//! `UiImage`, world quads, `ShaderMaterial::textures`) as `game:<name>`.
//!
//! Like [`crate::mesh::GameMeshes`], the store is versioned: the renderer uploads an image when
//! the version it holds differs, into the same GPU texture when the size is unchanged (no new
//! allocation, no new bind groups), and frees it with the next frame after [`GameImages::remove`].
//! Render data: not in scenes or the state hash.
//!
//! An image is 8-bit colour by default. [`GameImages::set_layout`] stores one with another
//! [`ImageLayout`] (REN-15, decision 0596): numbers (16-bit or 32-bit floats, one, two or four
//! channels) that a game shader reads as values and never as colour, several layers of one
//! size (a `texture_2d_array` in the shader), and smaller levels made on the GPU when it is
//! stored, so a far-off image does not shimmer.

use std::collections::BTreeMap;
use std::sync::Arc;

/// Largest side of a game image in pixels (the smallest texture limit wgpu guarantees).
pub const MAX_SIDE: u32 = 2048;

/// Most layers one game image may hold (the smallest array limit wgpu guarantees).
pub const MAX_LAYERS: u32 = 256;

/// Most bytes one game image may hold, all layers together (256 MiB, the largest buffer wgpu
/// guarantees, which an upload goes through).
pub const MAX_BYTES: usize = 1 << 28;

/// What each pixel of a game image holds (decision 0596). The float formats are numbers:
/// never sRGB, never tone mapped, read in a shader as they were stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum ImageFormat {
    /// RGBA, 8 bits each, sRGB colour (the default; every image before decision 0596).
    #[default]
    Rgba8,
    /// One 16-bit float (half): heights, masks, distances to about three digits.
    R16Float,
    Rg16Float,
    Rgba16Float,
    /// One 32-bit float: exact heights and other numbers. Not filtered: a shader reads it
    /// with `textureLoad` (declare its slot `data`, SHADERS.md).
    R32Float,
    Rg32Float,
    Rgba32Float,
}

impl ImageFormat {
    /// Bytes of one pixel.
    pub fn texel_bytes(self) -> usize {
        match self {
            Self::R16Float => 2,
            Self::Rgba8 | Self::Rg16Float | Self::R32Float => 4,
            Self::Rgba16Float | Self::Rg32Float => 8,
            Self::Rgba32Float => 16,
        }
    }

    /// Channels of one pixel.
    pub fn channels(self) -> usize {
        match self {
            Self::R16Float | Self::R32Float => 1,
            Self::Rg16Float | Self::Rg32Float => 2,
            Self::Rgba8 | Self::Rgba16Float | Self::Rgba32Float => 4,
        }
    }

    /// Whether a sampler may blend between its pixels (false for 32-bit floats, which only
    /// some GPUs filter).
    pub fn filterable(self) -> bool {
        !matches!(self, Self::R32Float | Self::Rg32Float | Self::Rgba32Float)
    }

    /// The format of `channels` 16-bit (`bits` 16) or 32-bit floats.
    pub fn float(bits: u32, channels: usize) -> Option<Self> {
        Some(match (bits, channels) {
            (16, 1) => Self::R16Float,
            (16, 2) => Self::Rg16Float,
            (16, 4) => Self::Rgba16Float,
            (32, 1) => Self::R32Float,
            (32, 2) => Self::Rg32Float,
            (32, 4) => Self::Rgba32Float,
            _ => return None,
        })
    }
}

/// How a game image lies on the GPU (decision 0596). The default is what every image had
/// before: one layer of 8-bit colour, no smaller levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLayout {
    pub format: ImageFormat,
    /// Layers of the same size, one after the other in the bytes (1 to [`MAX_LAYERS`]).
    pub layers: u32,
    /// Make smaller levels on the GPU each time the image is stored or updated.
    pub levels: bool,
}

impl Default for ImageLayout {
    fn default() -> Self {
        Self {
            format: ImageFormat::Rgba8,
            layers: 1,
            levels: false,
        }
    }
}

impl ImageLayout {
    /// One layer of numbers in `format`, no smaller levels.
    pub fn data(format: ImageFormat) -> Self {
        Self {
            format,
            ..Self::default()
        }
    }

    /// How many levels an image of `width` by `height` has in this layout.
    pub fn level_count(&self, width: u32, height: u32) -> u32 {
        if self.levels {
            32 - width.max(height).max(1).leading_zeros()
        } else {
            1
        }
    }
}

/// RGBA8 pixels, sRGB, row 0 at the top. Stored with [`GameImages::set_layout`], `rgba` holds
/// the bytes of the layout's format instead (little-endian floats, layer after layer).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GameImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Sample the nearest texel (pixel art) instead of blending; sprites, UI and world quads
    /// honour it. A `ShaderMaterial` shares one sampler, so pixel-exact shaders read the
    /// image with `textureLoad`.
    pub nearest: bool,
}

impl GameImage {
    /// Checks the size and the pixel count.
    pub fn validate(&self) -> Result<(), String> {
        self.validate_layout(&ImageLayout::default())
    }

    /// Checks the size, layer count, total size and byte count for `layout`.
    pub fn validate_layout(&self, layout: &ImageLayout) -> Result<(), String> {
        if self.width == 0 || self.height == 0 || self.width > MAX_SIDE || self.height > MAX_SIDE {
            return Err(format!(
                "a game image is {}x{}; each side must be 1 to {MAX_SIDE}",
                self.width, self.height
            ));
        }
        if layout.layers == 0 || layout.layers > MAX_LAYERS {
            return Err(format!(
                "a game image has {} layers; it may have 1 to {MAX_LAYERS}",
                layout.layers
            ));
        }
        let want =
            self.width as usize * self.height as usize * layout.layers as usize * layout.format.texel_bytes();
        if want > MAX_BYTES {
            return Err(format!(
                "a {}x{} game image of {} layers of {:?} is {want} bytes; at most {MAX_BYTES}",
                self.width, self.height, layout.layers, layout.format
            ));
        }
        if self.rgba.len() != want {
            return Err(format!(
                "a {}x{} game image of {} layer(s) of {:?} needs {want} bytes, got {}",
                self.width,
                self.height,
                layout.layers,
                layout.format,
                self.rgba.len()
            ));
        }
        Ok(())
    }

    /// An image of numbers from `values` (`channels` per pixel, row 0 at the top, layer after
    /// layer), stored as 32-bit floats for a 32-bit `format`, as halves for a 16-bit one, and
    /// as 0 to 255 (from 0 to 1) for `Rgba8`. The size is checked when the image is stored.
    pub fn from_f32(width: u32, height: u32, format: ImageFormat, values: &[f32]) -> Self {
        let per = format.texel_bytes() / format.channels();
        let mut rgba = Vec::with_capacity(values.len() * per);
        for v in values {
            match per {
                4 => rgba.extend_from_slice(&v.to_le_bytes()),
                2 => rgba.extend_from_slice(&f32_to_f16(*v).to_le_bytes()),
                _ => rgba.push((v.clamp(0.0, 1.0) * 255.0).round() as u8),
            }
        }
        Self {
            width,
            height,
            rgba,
            nearest: false,
        }
    }
}

/// The nearest half-precision float to `v` (round to nearest even), as its bits. Values past
/// the half range become infinity; tiny ones flush through the subnormals to zero.
pub fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let man = bits & 0x007f_ffff;
    if exp == 0xff {
        // Infinity stays infinity; NaN stays a NaN.
        return sign | 0x7c00 | if man != 0 { 0x0200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        // Subnormal: shift the mantissa with its hidden bit in, rounding to nearest even.
        let m = man | 0x0080_0000;
        let shift = (14 - e) as u32;
        let half = 1u32 << (shift - 1);
        let rest = m & ((1u32 << shift) - 1);
        let mut out = m >> shift;
        if rest > half || (rest == half && out & 1 == 1) {
            out += 1;
        }
        return sign | out as u16;
    }
    let mut out = ((e as u32) << 10) | (man >> 13);
    let rest = man & 0x1fff;
    if rest > 0x1000 || (rest == 0x1000 && out & 1 == 1) {
        // A carry into the exponent is the right answer (up to infinity).
        out += 1;
    }
    sign | out as u16
}

/// A stored image and the version it was stored at.
#[derive(Debug, Clone)]
pub struct ImageEntry {
    pub version: u64,
    pub image: Arc<GameImage>,
    /// Format, layers and levels (decision 0596); the default for [`GameImages::set`].
    pub layout: ImageLayout,
}

/// The current game images. Cloning is one reference count.
pub type ImageMap = Arc<BTreeMap<String, ImageEntry>>;

/// Prefix of a game image's name where an image name is expected.
pub const PREFIX: &str = "game:";

/// Game images by name (decision 0184).
#[derive(bevy_ecs::prelude::Resource, Debug, Clone, Default)]
pub struct GameImages {
    map: ImageMap,
}

impl GameImages {
    /// Stores `image` under `name` (replacing any earlier one), after checking it.
    pub fn set(&mut self, name: &str, image: GameImage) -> Result<(), String> {
        self.set_layout(name, image, ImageLayout::default())
    }

    /// Stores `image` in `layout` (numbers, layers, smaller levels; decision 0596) under
    /// `name`, after checking its size against the layout.
    pub fn set_layout(&mut self, name: &str, image: GameImage, layout: ImageLayout) -> Result<(), String> {
        if name.is_empty() {
            return Err("a game image needs a name".into());
        }
        image.validate_layout(&layout)?;
        let entry = ImageEntry {
            version: crate::mesh::next_version(),
            image: Arc::new(image),
            layout,
        };
        Arc::make_mut(&mut self.map).insert(name.to_string(), entry);
        Ok(())
    }

    /// Replaces the pixels of an image already stored at the same size, reusing its buffer
    /// when no frame still holds the old copy (the common case: one write per frame).
    pub fn update(&mut self, name: &str, write: impl FnOnce(&mut [u8])) -> Result<(), String> {
        let version = crate::mesh::next_version();
        let entry = Arc::make_mut(&mut self.map)
            .get_mut(name)
            .ok_or_else(|| format!("no game image named `{name}` (store one with GameImages::set)"))?;
        write(&mut Arc::make_mut(&mut entry.image).rgba);
        entry.version = version;
        Ok(())
    }

    /// Removes an image; its GPU copy is freed with the next frame. Returns whether it existed.
    pub fn remove(&mut self, name: &str) -> bool {
        self.map.contains_key(name) && Arc::make_mut(&mut self.map).remove(name).is_some()
    }

    pub fn get(&self, name: &str) -> Option<&Arc<GameImage>> {
        self.map.get(name).map(|e| &e.image)
    }

    /// The layout an image was stored with.
    pub fn layout(&self, name: &str) -> Option<ImageLayout> {
        self.map.get(name).map(|e| e.layout)
    }

    /// The version an image was last stored at; it grows on every `set` and `update`.
    pub fn version(&self, name: &str) -> Option<u64> {
        self.map.get(name).map(|e| e.version)
    }

    /// Names in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.map.keys().map(String::as_str)
    }

    /// A cheap copy of every image for one frame.
    pub fn snapshot(&self) -> ImageMap {
        Arc::clone(&self.map)
    }

    /// Convenience for modules: stores into the world's resource, creating it.
    pub fn set_in(world: &mut bevy_ecs::world::World, name: &str, image: GameImage) -> Result<(), String> {
        world
            .get_resource_or_insert_with(GameImages::default)
            .set(name, image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32) -> GameImage {
        GameImage {
            width: w,
            height: h,
            rgba: vec![255; (w * h * 4) as usize],
            nearest: true,
        }
    }

    #[test]
    fn versions_grow_and_frames_keep_their_copy() {
        let mut g = GameImages::default();
        g.set("screen", img(4, 2)).unwrap();
        let v1 = g.version("screen").unwrap();
        let held = g.snapshot();
        g.update("screen", |px| px[0] = 7).unwrap();
        assert!(g.version("screen").unwrap() > v1);
        assert_eq!(g.get("screen").unwrap().rgba[0], 7);
        assert_eq!(held["screen"].image.rgba[0], 255);
        assert!(g.update("nope", |_| ()).is_err());
        assert!(
            g.set(
                "bad",
                GameImage {
                    rgba: vec![0; 3],
                    ..img(1, 1)
                }
            )
            .is_err()
        );
        assert!(g.set("huge", img(MAX_SIDE + 1, 1)).is_err());
        assert!(g.remove("screen") && !g.remove("screen"));
    }

    #[test]
    fn layouts_are_checked_when_stored() {
        let mut g = GameImages::default();
        let heights = GameImage::from_f32(3, 2, ImageFormat::R32Float, &[0.5, 1.0, 2.0, -3.0, 4.25, 1e6]);
        g.set_layout("h", heights.clone(), ImageLayout::data(ImageFormat::R32Float))
            .unwrap();
        assert_eq!(g.get("h").unwrap().rgba[..4], 0.5f32.to_le_bytes());
        assert_eq!(g.layout("h").unwrap().format, ImageFormat::R32Float);
        // The same bytes are too few for four channels or two layers.
        assert!(
            g.set_layout("x", heights.clone(), ImageLayout::data(ImageFormat::Rgba32Float))
                .is_err()
        );
        let two = ImageLayout {
            layers: 2,
            ..ImageLayout::data(ImageFormat::R32Float)
        };
        assert!(g.set_layout("x", heights.clone(), two).is_err());
        let zero = ImageLayout { layers: 0, ..two };
        assert!(g.set_layout("x", heights, zero).is_err());
        // Halves: two bytes a value.
        let half = GameImage::from_f32(2, 1, ImageFormat::R16Float, &[1.0, -2.0]);
        assert_eq!(half.rgba, [0x00, 0x3c, 0x00, 0xc0]);
        g.set_layout("half", half, ImageLayout::data(ImageFormat::R16Float))
            .unwrap();
        // Too large in all: 2048 x 2048 x 5 layers of 16-byte pixels.
        let huge = GameImage {
            width: MAX_SIDE,
            height: MAX_SIDE,
            rgba: Vec::new(),
            nearest: false,
        };
        let deep = ImageLayout {
            layers: 5,
            ..ImageLayout::data(ImageFormat::Rgba32Float)
        };
        assert!(huge.validate_layout(&deep).unwrap_err().contains("at most"));
        assert_eq!(ImageLayout::default().level_count(256, 3), 1);
        let levels = ImageLayout {
            levels: true,
            ..ImageLayout::default()
        };
        assert_eq!(levels.level_count(256, 3), 9);
        assert_eq!(levels.level_count(1, 1), 1);
    }

    #[test]
    fn halves_round_to_nearest() {
        for (v, bits) in [
            (0.0f32, 0x0000u16),
            (1.0, 0x3c00),
            (65504.0, 0x7bff),
            (1e6, 0x7c00),
            (-0.5, 0xb800),
            (6.0e-8, 0x0001),
            (1.0 + 1.0 / 2048.0, 0x3c00), // halfway: to even
            (f32::INFINITY, 0x7c00),
        ] {
            assert_eq!(f32_to_f16(v), bits, "{v}");
        }
        assert!(f32_to_f16(f32::NAN) & 0x7fff > 0x7c00);
    }

    #[test]
    fn each_float_layout_has_its_format() {
        for (bits, channels, want) in [
            (16, 1, ImageFormat::R16Float),
            (16, 2, ImageFormat::Rg16Float),
            (16, 4, ImageFormat::Rgba16Float),
            (32, 1, ImageFormat::R32Float),
            (32, 2, ImageFormat::Rg32Float),
            (32, 4, ImageFormat::Rgba32Float),
        ] {
            assert_eq!(ImageFormat::float(bits, channels), Some(want));
        }
        assert_eq!(ImageFormat::float(8, 4), None);
    }

    #[test]
    fn the_largest_side_is_allowed_and_a_half_rounds_to_nearest() {
        assert!(img(MAX_SIDE, 1).validate().is_ok());
        assert!(img(1, MAX_SIDE).validate().is_ok());
        assert!(img(MAX_SIDE + 1, 1).validate().is_err());
        assert!(img(1, MAX_SIDE + 1).validate().is_err());
        // 2^-24 is the smallest half: 1.75 of it is nearer to 2 than to 1.
        assert_eq!(f32_to_f16(1.75 * 2f32.powi(-24)), 2);
    }

    #[test]
    fn a_module_cannot_store_a_bad_image() {
        let mut world = bevy_ecs::world::World::new();
        assert!(GameImages::set_in(&mut world, "bad", img(0, 1)).is_err());
        GameImages::set_in(&mut world, "good", img(2, 2)).unwrap();
        assert!(world.resource::<GameImages>().get("good").is_some());
        assert!(world.resource::<GameImages>().get("bad").is_none());
    }

    #[test]
    fn layers_and_bytes_are_allowed_up_to_their_limits() {
        let one = |layers| ImageLayout {
            layers,
            ..ImageLayout::default()
        };
        let mut g = img(1, 1);
        assert!(g.validate_layout(&one(0)).unwrap_err().contains("layers"));
        assert!(
            g.validate_layout(&one(MAX_LAYERS + 1))
                .unwrap_err()
                .contains("may have")
        );
        g.rgba = vec![0; 4 * MAX_LAYERS as usize];
        assert!(g.validate_layout(&one(MAX_LAYERS)).is_ok());
        // Exactly the byte limit gets past the limit and fails only for its missing bytes.
        let full = GameImage {
            width: MAX_SIDE,
            height: MAX_SIDE,
            ..GameImage::default()
        };
        let layout = ImageLayout {
            format: ImageFormat::Rgba32Float,
            layers: 4,
            levels: false,
        };
        assert!(full.validate_layout(&layout).unwrap_err().contains("needs"));
    }

    #[test]
    fn the_smallest_halves_round_to_even() {
        let unit = 2f32.powi(-24);
        for (v, want) in [(0.5, 0), (0.75, 1), (1.5, 2), (2.5, 2)] {
            assert_eq!(f32_to_f16(v * unit), want, "{v} units");
        }
    }
}

//! Uploading images a game makes in code (decision 0184).
//!
//! A `game:<name>` image name resolves to the frame's `GameImages` entry. The first draw that
//! needs it creates one GPU texture; every later version of the same size and layout is written
//! into that texture, so the bind groups that point at it stay valid and nothing is allocated
//! per frame. A new size or layout, a changed `nearest` flag or a removed image drops the GPU
//! copy and every cached bind group that used it; the next draw makes them again.
//!
//! An image stored with a layout (REN-15, decision 0596) may hold numbers, several layers and
//! smaller levels. Sprites, UI and world quads take only one layer of colour; a game shader's
//! texture slots take every layout ([`Renderer::game_image_tex`]). Smaller levels are made on
//! the GPU each time the image is written (`image_levels.rs`).

use super::Renderer;
use crate::extract::FrameData;
use engine_core::image::{GameImage, ImageFormat, ImageLayout, PREFIX};
use std::sync::Arc;

/// The GPU copy of one game image. The renderer owns it in `live_images`; views and bind
/// groups hold reference-counted handles to `texture`.
pub(crate) struct LiveImage {
    version: u64,
    width: u32,
    height: u32,
    nearest: bool,
    layout: ImageLayout,
    texture: wgpu::Texture,
}

/// A view of a game image: (view, width, height, sample nearest).
pub(crate) type ImageView = (wgpu::TextureView, u32, u32, bool);

/// A game image as a shader slot binds it (decision 0596): a 2D view when it has one layer,
/// an array view always, and whether a filtering sampler may read it.
#[derive(Clone)]
pub(crate) struct SlotImage {
    pub flat: Option<wgpu::TextureView>,
    /// `None` for an image file (one layer, loaded without its texture handle).
    pub array: Option<wgpu::TextureView>,
    pub filterable: bool,
}

/// The GPU format of an image format; 8-bit colour is sRGB.
pub(crate) fn gpu_format(format: ImageFormat) -> wgpu::TextureFormat {
    use wgpu::TextureFormat as F;
    match format {
        ImageFormat::Rgba8 => F::Rgba8UnormSrgb,
        ImageFormat::R16Float => F::R16Float,
        ImageFormat::Rg16Float => F::Rg16Float,
        ImageFormat::Rgba16Float => F::Rgba16Float,
        ImageFormat::R32Float => F::R32Float,
        ImageFormat::Rg32Float => F::Rg32Float,
        ImageFormat::Rgba32Float => F::Rgba32Float,
    }
}

impl Renderer {
    /// Keeps the frame's images, writes changed ones into their textures and drops the GPU
    /// copies of images that were removed or changed size.
    pub(super) fn sync_game_images(&mut self, frame: &FrameData) {
        self.game_images = Arc::clone(&frame.game_images);
        let mut stale = Vec::new();
        let mut rewritten = Vec::new();
        for (name, live) in &mut self.live_images {
            match self.game_images.get(name) {
                Some(e) if e.version == live.version => {}
                Some(e)
                    if e.image.width == live.width
                        && e.image.height == live.height
                        && e.image.nearest == live.nearest
                        && e.layout == live.layout =>
                {
                    write(&self.shared.queue, &live.texture, &e.image, &e.layout);
                    live.version = e.version;
                    if e.layout.levels {
                        rewritten.push(name.clone());
                    }
                }
                _ => stale.push(name.clone()),
            }
        }
        for name in rewritten {
            self.make_image_levels(&name);
        }
        for name in stale {
            self.drop_game_image(&name);
        }
        // A name that failed (not stored yet) is tried again once the game stores it.
        let images = &self.game_images;
        let stored = |k: &String| k.strip_prefix(PREFIX).is_some_and(|n| images.contains_key(n));
        self.sprite_textures.retain(|k, v| v.is_ok() || !stored(k));
        if let Some(g) = self.game.as_mut() {
            g.textures.retain(|k, v| v.is_ok() || !stored(k));
        }
    }

    fn drop_game_image(&mut self, name: &str) {
        self.live_images.remove(name);
        let full = format!("{PREFIX}{name}");
        self.sprite_textures.remove(&full);
        if let Some(g) = self.game.as_mut() {
            g.textures.remove(&full);
            // Material keys end with `#tex|tex|`: drop the groups that bound this image.
            g.groups.retain(|key, _| {
                key.rsplit_once('#')
                    .is_none_or(|(_, textures)| !textures.split('|').any(|t| t == full))
            });
        }
    }

    /// A view of `image` when it names a game image (`None` for every other name), making
    /// its texture on first use. Only one layer of colour can be drawn this way (sprites, UI,
    /// world quads); numbers and layers are refused.
    pub(super) fn game_image_view(&mut self, image: &str) -> Option<Result<ImageView, String>> {
        let name = image.strip_prefix(PREFIX)?;
        let layout = self.game_images.get(name).map(|e| e.layout);
        if let Some(l) = layout.filter(|l| l.format != ImageFormat::Rgba8 || l.layers != 1) {
            return Some(Err(format!(
                "game image `{name}` holds {} layer(s) of {:?}: only a ShaderMaterial texture slot reads numbers or layers",
                l.layers, l.format
            )));
        }
        Some(self.live_image(name).map(|live| {
            let view = live.texture.create_view(&wgpu::TextureViewDescriptor::default());
            (view, live.width, live.height, live.nearest)
        }))
    }

    /// A game image as a shader's texture slot binds it (any layout, decision 0596); `None`
    /// when `image` names no game image.
    pub(super) fn game_image_tex(&mut self, image: &str) -> Option<Result<SlotImage, String>> {
        let name = image.strip_prefix(PREFIX)?;
        Some(self.live_image(name).map(|live| {
            let view = |dimension| {
                live.texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(dimension),
                    ..Default::default()
                })
            };
            SlotImage {
                flat: (live.layout.layers == 1).then(|| view(wgpu::TextureViewDimension::D2)),
                array: Some(view(wgpu::TextureViewDimension::D2Array)),
                filterable: live.layout.format.filterable(),
            }
        }))
    }

    /// The GPU copy of game image `name`, made (and its levels with it) on first use.
    fn live_image(&mut self, name: &str) -> Result<&LiveImage, String> {
        let Some(entry) = self.game_images.get(name) else {
            return Err(format!(
                "no game image named `{name}` (store one with GameImages::set)"
            ));
        };
        if !self.live_images.contains_key(name) {
            let (img, layout) = (&entry.image, entry.layout);
            let levels = layout.level_count(img.width, img.height);
            let mut usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
            if levels > 1 {
                // Each level is drawn from the one above it.
                usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
            }
            let texture = self.shared.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("game image"),
                size: extent(img, &layout),
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: gpu_format(layout.format),
                usage,
                view_formats: &[],
            });
            write(&self.shared.queue, &texture, img, &layout);
            let live = LiveImage {
                version: entry.version,
                width: img.width,
                height: img.height,
                nearest: img.nearest,
                layout,
                texture,
            };
            self.live_images.insert(name.to_string(), live);
            if levels > 1 {
                self.make_image_levels(name);
            }
        }
        self.live_images
            .get(name)
            .ok_or_else(|| format!("game image `{name}` was not kept (an engine bug)"))
    }

    /// Draws every smaller level of game image `name` from level 0 (decision 0596).
    fn make_image_levels(&mut self, name: &str) {
        let Some(live) = self.live_images.get(name) else {
            return;
        };
        let maker = self
            .image_levels
            .get_or_insert_with(|| super::image_levels::LevelMaker::new(&self.shared.device));
        maker.make(&self.shared, &live.texture);
    }

    /// Game images with a GPU copy (tests and the asset count).
    pub fn live_game_images(&self) -> usize {
        self.live_images.len()
    }
}

fn extent(img: &GameImage, layout: &ImageLayout) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: img.width,
        height: img.height,
        depth_or_array_layers: layout.layers,
    }
}

/// Writes every layer of level 0.
fn write(queue: &wgpu::Queue, texture: &wgpu::Texture, img: &GameImage, layout: &ImageLayout) {
    queue.write_texture(
        texture.as_image_copy(),
        &img.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(layout.format.texel_bytes() as u32 * img.width),
            rows_per_image: Some(img.height),
        },
        extent(img, layout),
    );
}

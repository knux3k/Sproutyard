//! The image cache (decision 0405): sprite, UI, particle and panel textures by name, and the
//! helpers that upload images as textures.
//!
//! The `Renderer` owns each texture's bind group in `sprite_textures`; draws borrow the group
//! for one frame through [`Renderer::image_group`].

use super::Renderer;
use crate::assets::{self, Image, compress::Codec};

pub(crate) struct GpuTexture {
    pub bind_group: wgpu::BindGroup,
    /// The same texture with nearest sampling, for `PixelArt` (decision 0443).
    pub nearest: wgpu::BindGroup,
    pub width: u32,
    pub height: u32,
}

/// [`assets::load_image`] for an image that becomes one texture: a side the GPU cannot hold is
/// an error naming the file, where making the texture would end the process.
pub(super) fn load_for_texture(name: &str, base: &std::path::Path) -> Result<Image, String> {
    let img = assets::load_image(name, base)?;
    let most = assets::MAX_TEXTURE_SIDE;
    if img.width == 0 || img.height == 0 || img.width > most || img.height > most {
        return Err(format!(
            "{name} is {}x{} pixels; a texture side may be 1 to {most}: make the image smaller, or put {{\"max_size\": {most}}} in {name}.import.json",
            img.width, img.height
        ));
    }
    Ok(img)
}

impl Renderer {
    /// Shows `view` (a texture this renderer can sample, `width` x `height`) wherever the
    /// image `name` is used: camera screens drawn by shots (decision 0286), camera images and
    /// camera views (decision 0413). A camera image (`camera:<name>`) is also shown by models
    /// (`MaterialTextures`), whose bind groups are made again on the next prepare.
    pub fn set_image_view(&mut self, name: &str, view: &wgpu::TextureView, width: u32, height: u32) {
        if name.starts_with(engine_core::spatial::CameraTarget::IMAGE_PREFIX) {
            // wgpu handles are reference counted: the clone shares the caller's texture.
            self.live_views.insert(name.to_string(), view.clone());
            self.live_serial += 1;
        }
        let bind_group = self.texture_group(view, &self.sprite_sampler);
        let nearest = self.texture_group(view, &self.nearest_sampler);
        self.sprite_textures.insert(
            name.to_string(),
            Ok(GpuTexture {
                bind_group,
                nearest,
                width,
                height,
            }),
        );
    }

    /// Loads an image (once) as a sprite/UI texture. A `game:<name>` image comes from the
    /// frame's `GameImages` and is kept current by `sync_game_images`.
    pub(super) fn ensure_texture(&mut self, image: &str) -> Option<&String> {
        const GENERATED: &str = "generated:";
        // The player's language changed: image files are read again, so one with a version for
        // the new language (`logo.ar.png`, decision 0683) shows from the next frame.
        let serial = engine_host::files::language_serial();
        if serial != self.language_serial {
            self.language_serial = serial;
            let live = &self.live_views;
            self.sprite_textures.retain(|k, _| {
                live.contains_key(k)
                    || !engine_host::files::per_language_kind(std::path::Path::new(k.as_str()))
            });
        }
        if !self.sprite_textures.contains_key(image) {
            // A loading frame's budget is spent: this image loads in a later step (decision
            // 0919).
            if self.step_spent() {
                return None;
            }
            // A new run-time image: GPU copies of generated images the registry has dropped go
            // too, so the cache stays within the registry's bound (decision 0286).
            if image.starts_with(GENERATED) {
                self.sprite_textures
                    .retain(|k, _| k.strip_prefix(GENERATED).is_none_or(assets::generated::contains));
            }
            // A camera screen (decision 0286) is black until its first shot is drawn.
            // A camera image (decision 0413) likewise until its camera has drawn.
            let shot = image.starts_with(engine_core::shots::Shots::IMAGE_PREFIX)
                || image.starts_with(engine_core::spatial::CameraTarget::IMAGE_PREFIX);
            let loaded = match self.game_image_view(image) {
                Some(found) => found,
                None if shot => {
                    let img = Image::solid([0, 0, 0, 255], true);
                    let view = create_texture_view(&self.shared.device, &self.shared.queue, &img);
                    Ok((view, img.width, img.height, false))
                }
                None => load_for_texture(image, &self.base_dir).map(|img| {
                    let view = create_texture_view(&self.shared.device, &self.shared.queue, &img);
                    // A sidecar `filter` of `nearest` (decision 0551) samples without blending.
                    let nearest = image == "builtin:font"
                        || assets::import_settings::load_or_default(&self.base_dir.join(image)).filter
                            == Some(assets::import_settings::Filter::Nearest);
                    (view, img.width, img.height, nearest)
                }),
            };
            let loaded = loaded.map(|(view, width, height, nearest)| {
                let sampler = if nearest {
                    &self.nearest_sampler
                } else {
                    &self.sprite_sampler
                };
                GpuTexture {
                    bind_group: self.texture_group(&view, sampler),
                    nearest: self.texture_group(&view, &self.nearest_sampler),
                    width,
                    height,
                }
            });
            self.sprite_textures.insert(image.to_string(), loaded);
        }
        self.sprite_textures[image].as_ref().err()
    }

    /// The bind group of a loaded image, for draws; `None` while it is missing or failed.
    /// True when the image `name` has a texture (loaded or set).
    pub fn has_image(&self, name: &str) -> bool {
        matches!(self.sprite_textures.get(name), Some(Ok(_)))
    }

    /// Forgets an image set by [`Renderer::set_image_view`] (its texture is gone).
    pub fn forget_image(&mut self, name: &str) {
        self.sprite_textures.remove(name);
        if self.live_views.remove(name).is_some() {
            self.live_serial += 1;
        }
    }

    pub(super) fn image_group(&self, image: &str) -> Option<&wgpu::BindGroup> {
        self.sprite_textures
            .get(image)
            .and_then(|t| t.as_ref().ok())
            .map(|t| &t.bind_group)
    }

    /// The bind group of a loaded image, with nearest sampling when `nearest` (`PixelArt`,
    /// decision 0443).
    pub(super) fn image_group_for(&self, image: &str, nearest: bool) -> Option<&wgpu::BindGroup> {
        self.sprite_textures
            .get(image)
            .and_then(|t| t.as_ref().ok())
            .map(|t| if nearest { &t.nearest } else { &t.bind_group })
    }

    /// A sprite texture bind group of `view` with `sampler`.
    fn texture_group(&self, view: &wgpu::TextureView, sampler: &wgpu::Sampler) -> wgpu::BindGroup {
        self.shared.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sprite texture"),
            layout: &self.shared.sprite_tex_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }
}

/// The block codec a device samples, best first (decisions 0283 and 0593): BC7 on desktop
/// GPUs, ASTC 4x4 on most phone GPUs, ETC2 on the rest; `None` without any.
pub fn block_codec(features: wgpu::Features) -> Option<Codec> {
    Codec::ALL
        .into_iter()
        .find(|c| features.contains(codec_feature(*c)))
}

pub(super) fn codec_feature(codec: Codec) -> wgpu::Features {
    match codec {
        Codec::Bc7 => wgpu::Features::TEXTURE_COMPRESSION_BC,
        Codec::Astc => wgpu::Features::TEXTURE_COMPRESSION_ASTC,
        Codec::Etc2 => wgpu::Features::TEXTURE_COMPRESSION_ETC2,
    }
}

/// The texture format of `codec`'s blocks, sRGB or linear as the image is.
fn block_format(codec: Codec, srgb: bool) -> wgpu::TextureFormat {
    use wgpu::TextureFormat as F;
    match (codec, srgb) {
        (Codec::Bc7, true) => F::Bc7RgbaUnormSrgb,
        (Codec::Bc7, false) => F::Bc7RgbaUnorm,
        (Codec::Astc, true) => F::Astc {
            block: wgpu::AstcBlock::B4x4,
            channel: wgpu::AstcChannel::UnormSrgb,
        },
        (Codec::Astc, false) => F::Astc {
            block: wgpu::AstcBlock::B4x4,
            channel: wgpu::AstcChannel::Unorm,
        },
        (Codec::Etc2, true) => F::Etc2Rgba8UnormSrgb,
        (Codec::Etc2, false) => F::Etc2Rgba8Unorm,
    }
}

/// Uploads `codec` blocks of `img` (`levels`, level 0 first, as [`assets::compress`] makes
/// them; decisions 0283 and 0593) and returns a view of every level. Every codec has 4x4
/// blocks of 16 bytes.
pub(super) fn create_block_texture_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    img: &Image,
    levels: &[Vec<u8>],
    codec: Codec,
) -> wgpu::TextureView {
    let format = block_format(codec, img.srgb);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("image blocks"),
        size: wgpu::Extent3d {
            width: img.width,
            height: img.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, blocks) in levels.iter().enumerate() {
        let (w, h) = ((img.width >> level).max(1), (img.height >> level).max(1));
        // Copies cover whole blocks: the level's size rounded up to 4.
        let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            blocks,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(16 * bw),
                rows_per_image: Some(bh),
            },
            wgpu::Extent3d {
                width: 4 * bw,
                height: 4 * bh,
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Uploads an RGBA8 image (no mipmaps: sprites, UI, fonts) and returns a view of it.
pub fn create_texture_view(device: &wgpu::Device, queue: &wgpu::Queue, img: &Image) -> wgpu::TextureView {
    create_texture_view_mips(device, queue, img, &[])
}

/// Uploads an RGBA8 image with the mipmap levels below it (`mips`, largest first, as
/// [`assets::mips::chain`] makes them) and returns a view of every level.
pub fn create_texture_view_mips(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    img: &Image,
    mips: &[Vec<u8>],
) -> wgpu::TextureView {
    let size = wgpu::Extent3d {
        width: img.width,
        height: img.height,
        depth_or_array_layers: 1,
    };
    let format = if img.srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("image"),
        size,
        mip_level_count: 1 + mips.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        &img.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * img.width),
            rows_per_image: Some(img.height),
        },
        size,
    );
    let (mut w, mut h) = (img.width, img.height);
    for (level, texels) in mips.iter().enumerate() {
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
        if texels.len() != (4 * w * h) as usize {
            break;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 1 + level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

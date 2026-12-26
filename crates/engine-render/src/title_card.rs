//! The engine's start card (decision 0940): "Made with Sproutyard" for about two seconds
//! when a packaged game starts, in a window or a headset. Any key, click, touch or button
//! skips it, and a game can turn it off (`package.title_card: false`).
//!
//! Two parts:
//! - [`CardTimer`]: when the card fades in, holds and fades out, and the skip. Plain numbers,
//!   no GPU, so it is tested on its own. The hold lasts while the game's first frame is not
//!   ready (models still streaming in), up to [`LONGEST`], so the card covers start-up work
//!   instead of adding to it.
//! - [`CardPicture`]: the painted picture (`engine_assets::card_image`) on the GPU and the one
//!   pipeline that draws it over a target, with the fade.
//!
//! The loops that show it (`window.rs`, the headset loop) run no tick while it shows: the
//! world is still prepared and drawn underneath in a window, so pipelines and models are
//! ready when it lifts, but nothing in the game happens until then.
//!
//! Ownership: the loop owns one `CardTimer` and one `CardPicture` on its own stack frame (in
//! C terms, two structs in the loop's locals). The picture owns its texture, buffer and
//! pipeline; dropping it frees them, which the loop does as soon as the card is done.

use std::time::{Duration, Instant};

/// Fading in, from the ground colour to the full card.
pub const FADE_IN: Duration = Duration::from_millis(400);
/// The full card.
pub const HOLD: Duration = Duration::from_millis(1400);
/// Fading out, revealing the game.
pub const FADE_OUT: Duration = Duration::from_millis(400);
/// Fading out after a skip.
pub const SKIP_FADE: Duration = Duration::from_millis(200);
/// While the first frame is not ready the hold lasts, but never past this (wall time) from
/// the card's first frame.
pub const LONGEST: Duration = Duration::from_secs(8);
/// The card's own clock moves at most this much per frame, so a slow frame (pipelines built
/// on the first frames, a slow GPU) holds the card instead of skipping its fade.
pub const MOST_STEP: Duration = Duration::from_millis(50);

/// How the card looks this frame: `content` mixes the ground (0) into the picture (1),
/// `cover` is how much of the game it hides (1 hides it all).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardLook {
    pub content: f32,
    pub cover: f32,
}

/// The fade out: when it began on the card's clock, the content then, and how long it lasts.
#[derive(Debug, Clone, Copy)]
struct Out {
    from: Duration,
    content: f32,
    lasts: Duration,
}

/// When the card shows; see the module docs.
#[derive(Debug, Default)]
pub struct CardTimer {
    /// The card's first frame, and the frame before this one (wall time).
    first: Option<Instant>,
    last: Option<Instant>,
    /// The card's own clock: wall time with each frame's step capped at [`MOST_STEP`].
    shown: Duration,
    out: Option<Out>,
}

/// Eased 0 to 1 (smoothstep), so fades start and end without a jump in speed.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn share(part: Duration, whole: Duration) -> f32 {
    part.as_secs_f32() / whole.as_secs_f32().max(1e-6)
}

impl CardTimer {
    pub fn new() -> Self {
        Self::default()
    }

    /// The look for the frame drawn at `now`, or `None` once the card is done. `ready` says
    /// the game's first frame is ready (nothing left loading); the hold waits for it, up to
    /// [`LONGEST`]. Call once per frame; the first call starts the clock.
    pub fn look(&mut self, now: Instant, ready: bool) -> Option<CardLook> {
        let first = *self.first.get_or_insert(now);
        if let Some(last) = self.last {
            self.shown += now.saturating_duration_since(last).min(MOST_STEP);
        }
        self.last = Some(now);
        if self.out.is_none() {
            let t = self.shown;
            if t < FADE_IN {
                return Some(CardLook {
                    content: ease(share(t, FADE_IN)),
                    cover: 1.0,
                });
            }
            let waiting = !ready && now.saturating_duration_since(first) < LONGEST;
            if t < FADE_IN + HOLD || waiting {
                return Some(CardLook {
                    content: 1.0,
                    cover: 1.0,
                });
            }
            self.out = Some(Out {
                from: t,
                content: 1.0,
                lasts: FADE_OUT,
            });
        }
        let out = self.out?;
        if out.lasts.is_zero() {
            return None;
        }
        let u = share(self.shown.saturating_sub(out.from), out.lasts);
        (u < 1.0).then(|| CardLook {
            content: out.content,
            cover: 1.0 - ease(u),
        })
    }

    /// The player pressed something: the card fades out quickly from where it is. A skip
    /// during the fade out changes nothing; a skip before the first frame shows no card.
    pub fn skip(&mut self) {
        if self.out.is_some() {
            return;
        }
        let content = if self.first.is_some() {
            ease(share(self.shown, FADE_IN))
        } else {
            0.0
        };
        self.out = Some(Out {
            from: self.shown,
            content,
            lasts: if content > 0.0 { SKIP_FADE } else { Duration::ZERO },
        });
    }
}

const SHADER: &str = r#"
// The start card (decision 0940): the painted picture over the whole target, mixed from the
// ground colour by `look.x` and laid over what is there by `look.y`.
struct Params { ground: vec4<f32>, look: vec4<f32> };
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> params: Params;

struct Out { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let c = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Out;
    o.pos = vec4<f32>(c * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(c.x, 1.0 - c.y);
    return o;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let px = textureSample(tex, samp, in.uv).rgb;
    return vec4<f32>(mix(params.ground.rgb, px, params.look.x), params.look.y);
}
"#;

/// sRGB byte to linear light.
fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The card's picture on the GPU, for targets of one format and size.
pub struct CardPicture {
    /// Kept so rows can be painted again ([`CardPicture::write_rows`]).
    texture: wgpu::Texture,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    params: wgpu::Buffer,
    ground: [f32; 4],
    size: (u32, u32),
}

impl CardPicture {
    /// Paints the card for a `size` target of `format` and uploads it. Fails only when the
    /// built-in font cannot be read; the caller then shows no card.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> Result<Self, String> {
        let img = engine_assets::card_image::paint(size.0, size.1, engine_core::brand::NAME)?;
        Ok(Self::from_image(
            device,
            queue,
            format,
            &img,
            engine_assets::card_image::GROUND,
        ))
    }

    /// The picture `img` (sRGB bytes) on the GPU over a `ground` colour (sRGB bytes), for
    /// targets of `format` the picture's size: a scene's loading card (decision 0918).
    pub fn from_image(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        img: &engine_assets::Image,
        g: [u8; 3],
    ) -> Self {
        // As the splash does: an sRGB target gets an sRGB texture and the hardware converts.
        let srgb = format.is_srgb();
        let tex_format = if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let ground = if srgb {
            [linear(g[0]), linear(g[1]), linear(g[2]), 1.0]
        } else {
            [
                f32::from(g[0]) / 255.0,
                f32::from(g[1]) / 255.0,
                f32::from(g[2]) / 255.0,
                1.0,
            ]
        };
        let extent = wgpu::Extent3d {
            width: img.width,
            height: img.height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("title card"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: tex_format,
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
            extent,
        );
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("title card"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("title card"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        // The picture is the target's size, so plain linear sampling maps texel to pixel.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("title card"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("title card"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("title card"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("title card"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline =
            crate::pipeline_maker::PipelineMaker::new(device).render(&wgpu::RenderPipelineDescriptor {
                label: Some("title card"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        Self {
            texture,
            pipeline,
            group,
            params,
            ground,
            size: (img.width, img.height),
        }
    }

    /// Uploads rows `first..first + count` of `img` (the picture this was made from, painted
    /// again there) so only they change: a loading bar's few rows.
    pub fn write_rows(&self, queue: &wgpu::Queue, img: &engine_assets::Image, first: u32, count: u32) {
        let (w, h) = (img.width, img.height);
        if (w, h) != self.size || count == 0 || first + count > h {
            return;
        }
        let from = first as usize * w as usize * 4;
        let to = (first + count) as usize * w as usize * 4;
        let Some(bytes) = img.rgba.get(from..to) else {
            return;
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: first, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(count),
            },
            wgpu::Extent3d {
                width: w,
                height: count,
                depth_or_array_layers: 1,
            },
        );
    }

    /// The target size the picture was painted for.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Records the card over `view` (single-sampled, the picture's size and format). With
    /// `clear` the target is cleared to black first (a headset's card layer); without, the
    /// card is laid over the frame already drawn there (a window).
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        look: CardLook,
        clear: bool,
    ) {
        let values = [
            self.ground[0],
            self.ground[1],
            self.ground[2],
            1.0,
            look.content.clamp(0.0, 1.0),
            look.cover.clamp(0.0, 1.0),
            0.0,
            0.0,
        ];
        queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&values));
        let load = if clear {
            wgpu::LoadOp::Clear(wgpu::Color::BLACK)
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("title card"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the card in 10 ms frames from `t0` up to `ms`, the last frame at `ms`.
    fn run(card: &mut CardTimer, t0: Instant, from_ms: u64, ms: u64, ready: bool) -> Option<CardLook> {
        let mut look = None;
        let mut t = from_ms;
        while t <= ms {
            look = card.look(t0 + Duration::from_millis(t), ready);
            t += 10;
        }
        look
    }

    #[test]
    fn the_card_fades_in_holds_and_fades_out() {
        let t0 = Instant::now();
        let mut card = CardTimer::new();
        assert_eq!(
            card.look(t0, true).unwrap(),
            CardLook {
                content: 0.0,
                cover: 1.0
            }
        );
        let half = run(&mut card, t0, 10, 200, true).unwrap();
        assert!((half.content - 0.5).abs() < 1e-3 && half.cover == 1.0, "{half:?}");
        let full = run(&mut card, t0, 210, 1000, true).unwrap();
        assert_eq!(
            full,
            CardLook {
                content: 1.0,
                cover: 1.0
            }
        );
        // The hold ends at 1.8 s; the fade out runs 0.4 s from there.
        let mid = run(&mut card, t0, 1010, 2000, true).unwrap();
        assert!(mid.content == 1.0 && (mid.cover - 0.5).abs() < 1e-3, "{mid:?}");
        assert!(run(&mut card, t0, 2010, 2200, true).is_none());
        assert!(card.look(t0 + Duration::from_secs(9), true).is_none());
    }

    #[test]
    fn a_slow_frame_holds_the_card_instead_of_eating_it() {
        let t0 = Instant::now();
        let mut card = CardTimer::new();
        card.look(t0, true);
        // A first frame of five seconds (pipelines built on a slow GPU): the clock moves 50 ms.
        let after = card.look(t0 + Duration::from_secs(5), true).unwrap();
        assert!(after.content > 0.0 && after.content < 0.5, "{after:?}");
        assert!(run(&mut card, t0, 5010, 6000, true).is_some());
    }

    #[test]
    fn the_hold_waits_for_the_first_frame_up_to_a_limit() {
        let t0 = Instant::now();
        let mut card = CardTimer::new();
        assert_eq!(run(&mut card, t0, 0, 5000, false).unwrap().cover, 1.0);
        // Ready at 5 s: the fade out starts then.
        assert_eq!(
            card.look(t0 + Duration::from_millis(5010), true).unwrap().cover,
            1.0
        );
        assert!(run(&mut card, t0, 5020, 5420, true).is_none());
        // Never ready: it lifts at the limit anyway.
        let mut stuck = CardTimer::new();
        assert!(run(&mut stuck, t0, 0, 7990, false).is_some());
        assert!(run(&mut stuck, t0, 8000, 8410, false).is_none());
    }

    #[test]
    fn a_skip_fades_out_quickly_from_where_the_card_is() {
        let t0 = Instant::now();
        let mut card = CardTimer::new();
        run(&mut card, t0, 0, 200, true);
        card.skip();
        let look = run(&mut card, t0, 210, 300, true).unwrap();
        assert!(
            (look.content - 0.5).abs() < 1e-3 && (look.cover - 0.5).abs() < 1e-3,
            "{look:?}"
        );
        assert!(run(&mut card, t0, 310, 400, true).is_none());
        // A second press during the fade out does not restart it.
        let mut held = CardTimer::new();
        run(&mut held, t0, 0, 1000, true);
        held.skip();
        run(&mut held, t0, 1010, 1150, true);
        held.skip();
        assert!(run(&mut held, t0, 1160, 1200, true).is_none());
    }

    #[test]
    fn a_skip_before_the_first_frame_shows_nothing() {
        let mut card = CardTimer::new();
        card.skip();
        assert!(card.look(Instant::now(), false).is_none());
    }

    #[test]
    fn the_ground_is_converted_for_srgb_targets() {
        assert_eq!(linear(0), 0.0);
        assert!((linear(255) - 1.0).abs() < 1e-6);
        assert!((linear(128) - 0.2158).abs() < 1e-3);
    }
}

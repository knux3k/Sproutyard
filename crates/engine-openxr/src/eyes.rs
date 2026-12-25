//! The eyes' images and how both eyes are drawn (decision 0906).
//!
//! Where the device has multiview, both eyes are drawn by one render pass
//! ([`Renderer::render_stereo_shots`]): culling, the draw list and every draw happen once for
//! the pair. The pass draws into two-layer attachments and resolves either straight into the
//! runtime's two-layer image ([`Stereo::ArrayImage`]) or into the engine's own two-layer
//! image, copied into the runtime's image of each eye ([`Stereo::Copied`]). Otherwise each
//! eye gets its own pass as before ([`Stereo::PerEye`]).
//!
//! Nothing here knows about OpenXR: the runtime's images come in as wgpu textures, so tests
//! and benchmarks draw the same path into plain textures.

use engine_render::extract::{FrameData, View};
use engine_render::renderer::{DEPTH_FORMAT, RenderStats, Renderer, Target};

/// How the eyes are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stereo {
    /// One pass for both eyes, resolved into the runtime's two-layer image.
    ArrayImage,
    /// One pass for both eyes into the engine's two-layer image, copied into each eye's image.
    Copied,
    /// One pass per eye.
    PerEye,
}

impl Stereo {
    /// The name in a run's report.
    pub fn name(self) -> &'static str {
        match self {
            Stereo::ArrayImage => "one_pass",
            Stereo::Copied => "one_pass_copied",
            Stereo::PerEye => "pass_per_eye",
        }
    }
}

/// One attachment seen as both layers (one-pass modes) and as each eye.
struct Layers {
    both: Option<wgpu::TextureView>,
    eye: [wgpu::TextureView; 2],
}

fn texture(
    device: &wgpu::Device,
    (width, height, layers): (u32, u32, u32),
    format: wgpu::TextureFormat,
    samples: u32,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("xr eye attachment"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

fn layer(t: &wgpu::Texture, base: u32, count: u32) -> wgpu::TextureView {
    let dimension = if count == 1 {
        wgpu::TextureViewDimension::D2
    } else {
        wgpu::TextureViewDimension::D2Array
    };
    t.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(dimension),
        base_array_layer: base,
        array_layer_count: Some(count),
        ..Default::default()
    })
}

impl Layers {
    /// Two layers of one texture (`one_pass`) or one texture per eye.
    fn new(
        device: &wgpu::Device,
        size: (u32, u32),
        (format, samples, usage): (wgpu::TextureFormat, u32, wgpu::TextureUsages),
        one_pass: bool,
    ) -> Self {
        if one_pass {
            let t = texture(device, (size.0, size.1, 2), format, samples, usage);
            return Self {
                both: Some(layer(&t, 0, 2)),
                eye: [layer(&t, 0, 1), layer(&t, 1, 1)],
            };
        }
        let one =
            || texture(device, (size.0, size.1, 1), format, samples, usage).create_view(&Default::default());
        Self {
            both: None,
            eye: [one(), one()],
        }
    }
}

/// Everything both eyes draw into, and the runtime's images they end in.
pub struct EyeImages {
    stereo: Stereo,
    width: u32,
    height: u32,
    /// The runtime's images: one two-layer list (`ArrayImage`) or one list per eye.
    images: Vec<Vec<wgpu::Texture>>,
    /// Per eye, per image: the eye's final image.
    finals: [Vec<wgpu::TextureView>; 2],
    /// `ArrayImage`: per image, both layers.
    arrays: Vec<wgpu::TextureView>,
    msaa: Option<Layers>,
    depth: Layers,
    /// `Copied`: the engine's two-layer image the pass resolves into.
    own: Option<(wgpu::Texture, Layers)>,
}

impl EyeImages {
    /// `images` holds the runtime's images: one list of two-layer textures for
    /// [`Stereo::ArrayImage`], else one list of one-layer textures per eye (for
    /// [`Stereo::Copied`] made with `COPY_DST`). Every eye has `size`.
    pub fn new(
        device: &wgpu::Device,
        size: (u32, u32),
        (format, samples): (wgpu::TextureFormat, u32),
        stereo: Stereo,
        images: Vec<Vec<wgpu::Texture>>,
    ) -> Self {
        let one_pass = stereo != Stereo::PerEye;
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let msaa = (samples > 1).then(|| Layers::new(device, size, (format, samples, attach), one_pass));
        let depth = Layers::new(device, size, (DEPTH_FORMAT, samples, attach), one_pass);
        let own = (stereo == Stereo::Copied).then(|| {
            let t = texture(
                device,
                (size.0, size.1, 2),
                format,
                1,
                attach | wgpu::TextureUsages::COPY_SRC,
            );
            let views = Layers {
                both: Some(layer(&t, 0, 2)),
                eye: [layer(&t, 0, 1), layer(&t, 1, 1)],
            };
            (t, views)
        });
        let of_eye = |e: usize| -> Vec<wgpu::TextureView> {
            match stereo {
                Stereo::ArrayImage => images
                    .first()
                    .map(|list| list.iter().map(|t| layer(t, e as u32, 1)).collect())
                    .unwrap_or_default(),
                _ => images
                    .get(e)
                    .map(|list| list.iter().map(|t| t.create_view(&Default::default())).collect())
                    .unwrap_or_default(),
            }
        };
        let finals = [of_eye(0), of_eye(1)];
        let arrays = match (stereo, images.first()) {
            (Stereo::ArrayImage, Some(list)) => list.iter().map(|t| layer(t, 0, 2)).collect(),
            _ => Vec::new(),
        };
        Self {
            stereo,
            width: size.0,
            height: size.1,
            images,
            finals,
            arrays,
            msaa,
            depth,
            own,
        }
    }

    pub fn stereo(&self) -> Stereo {
        self.stereo
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The final image of eye `eye` at runtime image `index`, once drawn.
    pub fn final_view(&self, eye: usize, index: usize) -> Option<&wgpu::TextureView> {
        self.finals.get(eye)?.get(index)
    }

    /// The runtime's textures (`ArrayImage`: one two-layer list), for reading back in tests.
    pub fn images(&self) -> &[Vec<wgpu::Texture>] {
        &self.images
    }

    fn target<'a>(
        &'a self,
        color: &'a wgpu::TextureView,
        msaa: Option<&'a wgpu::TextureView>,
        depth: &'a wgpu::TextureView,
    ) -> Target<'a> {
        Target {
            color: msaa.unwrap_or(color),
            resolve: msaa.map(|_| color),
            depth,
            width: self.width,
            height: self.height,
        }
    }

    /// Draws both eyes (`index`: each eye's runtime image) and `shots` after them. Returns
    /// the stats and whether the eyes shared one pass. `None` when an index is out of range.
    pub fn draw(
        &self,
        renderer: &mut Renderer,
        frame: &FrameData,
        (eyes, index): ([View; 2], [usize; 2]),
        shots: &[(View, &Target)],
        encoder: &mut wgpu::CommandEncoder,
    ) -> Option<(RenderStats, bool)> {
        let msaa = |e: usize| self.msaa.as_ref().map(|m| &m.eye[e]);
        let resolved = |e: usize| match &self.own {
            Some((_, own)) => Some(&own.eye[e]),
            None => self.final_view(e, index[e]),
        };
        let left = self.target(resolved(0)?, msaa(0), &self.depth.eye[0]);
        let right = self.target(resolved(1)?, msaa(1), &self.depth.eye[1]);
        let both_resolve = match (&self.own, self.stereo) {
            (Some((_, own)), _) => own.both.as_ref(),
            (None, Stereo::ArrayImage) => self.arrays.get(index[0]),
            _ => None,
        };
        let both = match (both_resolve, &self.depth.both) {
            (Some(r), Some(d)) => Some(self.target(r, self.msaa.as_ref().and_then(|m| m.both.as_ref()), d)),
            _ => None,
        };
        let (stats, one_pass) = match both {
            Some(both) => {
                let stats = renderer.render_stereo_shots(frame, eyes, &both, [&left, &right], shots, encoder);
                // One pass for the eyes, one per shot (`render_stereo_shots`).
                (stats, stats.views as usize == 1 + shots.len())
            }
            None => {
                let mut pairs = Vec::with_capacity(2 + shots.len());
                pairs.extend([(eyes[0], &left), (eyes[1], &right)]);
                pairs.extend_from_slice(shots);
                (renderer.render_views_ui(frame, &pairs, 2, encoder), false)
            }
        };
        if let Some((own, _)) = &self.own {
            for (e, list) in self.images.iter().enumerate().take(2) {
                let Some(dst) = list.get(index[e]) else {
                    continue;
                };
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: own,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: e as u32,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    dst.as_image_copy(),
                    wgpu::Extent3d {
                        width: self.width,
                        height: self.height,
                        depth_or_array_layers: 1,
                    },
                );
                // The runtime takes a released colour image back in the colour-attachment
                // layout (XR_KHR_vulkan_enable); after the copy it is a transfer
                // destination. A pass that loads and stores it puts it back.
                if let Some(view) = self.final_view(e, index[e]) {
                    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("xr eye back to attachment"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                }
            }
        }
        Some((stats, one_pass))
    }
}

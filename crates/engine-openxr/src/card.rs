//! Cards in a headset: the engine's start card (decision 0940) and a scene's loading card
//! (decision 0918).
//!
//! A card is a quad layer of its own ([`QuadLayer`]): the runtime places it in the play space
//! at every display refresh, so it stays still in the world while the head moves, even when a
//! frame of ours is late (or while a world is being built). While one shows, the frame holds
//! only this layer (dark all around), no tick runs and the eyes are not drawn; the world is
//! still prepared once it is there, so its models stream in behind the card.
//!
//! Ownership: the headset loop owns at most one [`CardLayer`] and one [`LoadingLayer`] on its
//! stack frame and drops each when it is done (after the GPU is idle, since the runtime's
//! images go with the swapchain).

use crate::{XrError, codes, gpu, session_err};
use engine_render::loading::LoadingPicture;
use engine_render::title_card::{CardLook, CardPicture, CardTimer};
use openxr as xr;

/// A card's picture size in pixels (16:9, sharp at the distance below).
const PX: (u32, u32) = (1280, 720);
/// Its width in metres and how far ahead of the head it hangs: about 33 degrees wide, inside
/// the comfortable middle of the view.
const WIDTH_M: f32 = 1.2;
const DISTANCE_M: f32 = 2.0;

/// Buttons, triggers and pinches that skip the card when pressed past half way.
const SKIPS: [&str; 7] = [
    "trigger",
    "squeeze",
    "primary",
    "secondary",
    "thumbstick_click",
    "menu",
    "pinch",
];

/// Whether an input event from the controllers is a press that skips the card.
pub(crate) fn skips(event: &engine_input::InputEvent) -> bool {
    event.value >= 0.5
        && event
            .input
            .as_deref()
            .and_then(|i| i.strip_prefix("xr:"))
            .and_then(|i| i.split_once('/'))
            .is_some_and(|(_, name)| SKIPS.contains(&name))
}

/// One card's quad layer: its swapchain, the runtime's images wrapped for wgpu, and where it
/// hangs in the play space.
pub(crate) struct QuadLayer {
    swapchain: xr::Swapchain<xr::Vulkan>,
    /// The runtime's images wrapped for wgpu; the views borrow nothing (wgpu keeps its own
    /// reference to the texture), the textures are kept so their wrappers live as long.
    _textures: Vec<wgpu::Texture>,
    views: Vec<wgpu::TextureView>,
    /// Where the card hangs in the play space: set on its first drawn frame from the head.
    pose: Option<xr::Posef>,
}

impl QuadLayer {
    fn new(
        session: &xr::Session<xr::Vulkan>,
        gpu_: &engine_render::Gpu,
        format: wgpu::TextureFormat,
    ) -> Result<Self, XrError> {
        let swapchain = session
            .create_swapchain(&xr::SwapchainCreateInfo {
                create_flags: xr::SwapchainCreateFlags::EMPTY,
                usage_flags: xr::SwapchainUsageFlags::COLOR_ATTACHMENT,
                format: gpu::vk_format(format),
                sample_count: 1,
                width: PX.0,
                height: PX.1,
                face_count: 1,
                array_size: 1,
                mip_count: 1,
            })
            .map_err(session_err("card swapchain"))?;
        let images = swapchain.enumerate_images().map_err(session_err("card images"))?;
        let textures = images
            .iter()
            .map(|&img| gpu::wrap_image(gpu_, img, format, PX.0, PX.1))
            .collect::<Result<Vec<_>, _>>()?;
        let views = textures
            .iter()
            .map(|t| t.create_view(&Default::default()))
            .collect();
        Ok(Self {
            swapchain,
            _textures: textures,
            views,
            pose: None,
        })
    }

    /// Places the card, once, ahead of the head and level with it: `views` are the eyes'
    /// poses in the play space. Only the head's turn about the vertical counts, so a head
    /// tilted down does not put the card in the floor.
    pub(crate) fn place(&mut self, views: &[xr::View]) {
        if self.pose.is_some() || views.is_empty() {
            return;
        }
        let n = views.len() as f32;
        let mid = views.iter().fold(glam::Vec3::ZERO, |a, v| {
            a + glam::Vec3::new(v.pose.position.x, v.pose.position.y, v.pose.position.z)
        }) / n;
        let o = views[0].pose.orientation;
        let look = glam::Quat::from_xyzw(o.x, o.y, o.z, o.w) * glam::Vec3::NEG_Z;
        let yaw = level_yaw(look);
        let turn = glam::Quat::from_rotation_y(yaw);
        let at = mid + turn * glam::Vec3::new(0.0, 0.0, -DISTANCE_M);
        self.pose = Some(xr::Posef {
            orientation: xr::Quaternionf {
                x: turn.x,
                y: turn.y,
                z: turn.z,
                w: turn.w,
            },
            position: xr::Vector3f {
                x: at.x,
                y: at.y,
                z: at.z,
            },
        });
    }

    /// Records `paint` into the layer's next image and hands it back to the runtime.
    fn draw(
        &mut self,
        gpu_: &engine_render::Gpu,
        paint: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    ) -> Result<(), XrError> {
        let i = self
            .swapchain
            .acquire_image()
            .map_err(session_err("acquire card image"))? as usize;
        self.swapchain
            .wait_image(xr::Duration::INFINITE)
            .map_err(session_err("wait card image"))?;
        if let Some(view) = self.views.get(i) {
            let mut encoder = gpu_.device.create_command_encoder(&Default::default());
            paint(&mut encoder, view);
            gpu_.queue.submit([encoder.finish()]);
        }
        self.swapchain
            .release_image()
            .map_err(session_err("release card image"))
    }

    /// The layer for this frame, or `None` before the card is placed.
    pub(crate) fn layer<'a>(
        &'a self,
        space: &'a xr::Space,
    ) -> Option<xr::CompositionLayerQuad<'a, xr::Vulkan>> {
        let pose = self.pose?;
        Some(
            xr::CompositionLayerQuad::new()
                .space(space)
                .eye_visibility(xr::EyeVisibility::BOTH)
                .sub_image(
                    xr::SwapchainSubImage::new()
                        .swapchain(&self.swapchain)
                        .image_array_index(0)
                        .image_rect(xr::Rect2Di {
                            offset: xr::Offset2Di { x: 0, y: 0 },
                            extent: xr::Extent2Di {
                                width: PX.0 as i32,
                                height: PX.1 as i32,
                            },
                        }),
                )
                .pose(pose)
                .size(xr::Extent2Df {
                    width: WIDTH_M,
                    height: WIDTH_M * PX.1 as f32 / PX.0 as f32,
                }),
        )
    }
}

/// The engine's start card (decision 0940).
pub(crate) struct CardLayer {
    pub(crate) quad: QuadLayer,
    picture: CardPicture,
    pub(crate) timer: CardTimer,
}

impl CardLayer {
    pub(crate) fn new(
        session: &xr::Session<xr::Vulkan>,
        gpu_: &engine_render::Gpu,
        format: wgpu::TextureFormat,
    ) -> Result<Self, XrError> {
        let quad = QuadLayer::new(session, gpu_, format)?;
        let picture = CardPicture::new(&gpu_.device, &gpu_.queue, format, PX)
            .map_err(|e| XrError::new(codes::SESSION, format!("start card: {e}")))?;
        Ok(Self {
            quad,
            picture,
            timer: CardTimer::new(),
        })
    }

    /// Draws the card's look into the layer's next image.
    pub(crate) fn draw(&mut self, gpu_: &engine_render::Gpu, look: CardLook) -> Result<(), XrError> {
        let picture = &self.picture;
        // Cleared to black, then the card over it: its fades go to the dark around it.
        self.quad.draw(gpu_, |encoder, view| {
            picture.draw(&gpu_.queue, encoder, view, look, true)
        })
    }
}

/// A scene's loading card while its world is built and its models stream in (decision
/// 0918): the `LoadingCard` of the world that asked, painted once per loading.
pub(crate) struct LoadingLayer {
    pub(crate) quad: QuadLayer,
    picture: LoadingPicture,
    /// The loading it was painted for ([`engine_render::loading::SceneLoading::count`]).
    pub(crate) loading: u32,
}

impl LoadingLayer {
    pub(crate) fn new(
        session: &xr::Session<xr::Vulkan>,
        gpu_: &engine_render::Gpu,
        format: wgpu::TextureFormat,
        loading: &engine_render::loading::SceneLoading,
        base_dir: &std::path::Path,
    ) -> Result<Self, XrError> {
        let quad = QuadLayer::new(session, gpu_, format)?;
        let (card, tip, _) = loading.card();
        let picture = LoadingPicture::new(&gpu_.device, &gpu_.queue, format, PX, (card, tip), base_dir)
            .map_err(|e| XrError::new(codes::SESSION, format!("loading card: {e}")))?;
        Ok(Self {
            quad,
            picture,
            loading: loading.count(),
        })
    }

    /// Draws the card with its bar at `progress` into the layer's next image.
    pub(crate) fn draw(&mut self, gpu_: &engine_render::Gpu, progress: f32) -> Result<(), XrError> {
        let picture = &mut self.picture;
        self.quad.draw(gpu_, |encoder, view| {
            picture.draw(&gpu_.queue, encoder, view, progress)
        })
    }
}

/// The turn about the vertical (radians, counter-clockwise seen from above) that points -Z
/// along `look` flattened onto the floor; straight ahead (0) when looking straight up or down.
fn level_yaw(look: glam::Vec3) -> f32 {
    let flat = glam::Vec2::new(look.x, look.z);
    if flat.length_squared() < 1e-6 {
        return 0.0;
    }
    (-flat.x).atan2(-flat.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(input: &str, value: f32) -> engine_input::InputEvent {
        engine_input::InputEvent {
            input: Some(input.into()),
            value,
            ..Default::default()
        }
    }

    #[test]
    fn presses_skip_but_sticks_and_poses_do_not() {
        assert!(skips(&event("xr:right/trigger", 1.0)));
        assert!(skips(&event("xr:left/primary", 1.0)));
        assert!(skips(&event("xr:left/pinch", 0.8)));
        assert!(!skips(&event("xr:right/trigger", 0.2)));
        assert!(!skips(&event("xr:right/thumbstick_x", 1.0)));
        assert!(!skips(&event("key:Space", 1.0)));
        assert!(!skips(&engine_input::InputEvent::default()));
    }

    #[test]
    fn the_card_faces_the_way_the_head_looks_along_the_floor() {
        let ahead = level_yaw(glam::Vec3::NEG_Z);
        assert!(ahead.abs() < 1e-6);
        // Looking left (-X) is a quarter turn counter-clockwise from above.
        let left = level_yaw(glam::Vec3::NEG_X);
        assert!((left - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        // Tilted down, the card still hangs straight ahead, not in the floor.
        let down = level_yaw(glam::Vec3::new(0.0, -0.9, -0.1).normalize());
        assert!(down.abs() < 1e-5);
        assert_eq!(level_yaw(glam::Vec3::NEG_Y), 0.0);
        // The card's centre lands DISTANCE_M ahead along that direction.
        let at = glam::Quat::from_rotation_y(left) * glam::Vec3::new(0.0, 0.0, -DISTANCE_M);
        assert!((at - glam::Vec3::new(-DISTANCE_M, 0.0, 0.0)).length() < 1e-5);
    }
}

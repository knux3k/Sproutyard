//! Several cameras in one frame (decisions 0413 and 0414): cameras drawn into parts of the
//! window (`CameraView`), cameras drawn into images (`CameraTarget`) and what each camera
//! sees (`RenderLayers`). The window, the offscreen renderer (screenshots, reference images)
//! and tests use the same [`CameraViews`] steps:
//!
//! 1. [`CameraViews::begin`], before `Renderer::prepare`: makes or resizes the textures, and
//!    draws camera images seen for the first time in a submission of their own, so the first
//!    frame already shows them.
//! 2. [`CameraViews::record`]: one `Renderer::render_layout` call draws every camera view into
//!    its own image, every camera image, and the window view, whose screen UI starts with the
//!    camera views' images placed in their rectangles (lowest order first, alpha blended).
//! 3. [`CameraViews::finish`], after the record: shows each camera image's new picture.
//!
//! Ownership: this struct owns every texture it makes; `record` lends them to the renderer as
//! `Target`s for the length of one call. Camera images keep two textures and alternate, as
//! camera screens do (decision 0286): a frame draws one while models and UI show the other,
//! so no pass samples the image it draws into, and an image may show itself (a monitor seen
//! by its own camera).
//!
//! A frame of one camera with no camera images and no `RenderLayers` on that camera never
//! comes here: it costs what it cost before (`begin` returns false).

use crate::extract::{CameraData, FrameData, View};
use crate::renderer::{DEPTH_FORMAT, MAX_VIEWS, RenderStats, Renderer, Target};
use engine_core::spatial::RenderLayers;
use std::collections::BTreeMap;

/// Most camera views in the window at once; cameras past it (by order) are not drawn.
pub const MAX_CAMERA_VIEWS: usize = 4;
/// Largest side of a camera image in pixels.
pub const MAX_SIDE: u32 = 4096;
/// Image name prefix of a camera view's picture, as the window view's UI draws it.
const VIEW_IMAGE: &str = "view:";

/// Which screen UI a view of a layout draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiFor {
    /// Every node (the one camera of a frame without camera views).
    All,
    /// The camera views' images, then the nodes tied to no camera (`UiView`).
    Window,
    /// The nodes tied to this camera by `UiView`.
    Camera(u64),
    /// None (camera images).
    Nothing,
}

/// A camera view's picture placed in the window: its image name and its rectangle in window
/// pixels (x, y, width, height).
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub image: String,
    pub rect: [f32; 4],
}

/// What [`Renderer::render_layout`] needs beyond the views: per view its render layers, its
/// screen UI and its camera, and which view is the window view.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewLayout {
    pub layers: Vec<u32>,
    pub ui: Vec<UiFor>,
    pub cameras: Vec<u64>,
    /// The window view: it draws no world, only `placed` and the UI tied to no camera.
    pub window: Option<usize>,
    pub placed: Vec<Placed>,
}

impl ViewLayout {
    /// Render layers view `i` sees (all when not given).
    pub fn layers_of(&self, i: usize) -> u32 {
        self.layers.get(i).copied().unwrap_or(u32::MAX)
    }

    /// Screen UI of view `i` (none when not given).
    pub fn ui_of(&self, i: usize) -> UiFor {
        self.ui.get(i).copied().unwrap_or(UiFor::Nothing)
    }

    /// Camera of view `i`; 0 for the window view.
    pub fn camera_of(&self, i: usize) -> u64 {
        self.cameras.get(i).copied().unwrap_or(0)
    }
}

/// Color (single-sampled, shown as an image), multisampled color and depth of one size.
struct Images {
    width: u32,
    height: u32,
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
}

/// A camera view's picture.
struct ViewImage {
    images: Images,
    color: wgpu::TextureView,
}

/// A camera image's two pictures; `front` is the one shown.
struct TargetImage {
    images: Images,
    colors: [wgpu::TextureView; 2],
    front: usize,
}

pub struct CameraViews {
    format: wgpu::TextureFormat,
    samples: u32,
    /// Camera views are drawn (off while a caller asks for one camera by id).
    views_on: bool,
    views: BTreeMap<u64, ViewImage>,
    targets: BTreeMap<String, TargetImage>,
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::TextureView {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if samples == 1 && format != DEPTH_FORMAT {
        usage |= wgpu::TextureUsages::TEXTURE_BINDING;
    }
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

impl Images {
    fn new(device: &wgpu::Device, size: (u32, u32), format: wgpu::TextureFormat, samples: u32) -> Self {
        Self {
            width: size.0,
            height: size.1,
            msaa: (samples > 1).then(|| texture(device, "camera msaa", size, format, samples)),
            depth: texture(device, "camera depth", size, DEPTH_FORMAT, samples),
        }
    }

    fn target<'a>(&'a self, color: &'a wgpu::TextureView) -> Target<'a> {
        Target {
            color: self.msaa.as_ref().unwrap_or(color),
            resolve: self.msaa.as_ref().map(|_| color),
            depth: &self.depth,
            width: self.width,
            height: self.height,
        }
    }
}

/// A camera view's rectangle in pixels of a `width` by `height` window: whole pixels, at
/// least one, inside the window.
pub fn pixel_rect(rect: engine_core::spatial::ViewRect, (width, height): (u32, u32)) -> [u32; 4] {
    let (w, h) = (width as f32, height as f32);
    let clamp01 = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let x0 = (clamp01(rect.x) * w).round() as u32;
    let y0 = (clamp01(rect.y) * h).round() as u32;
    let x1 = (clamp01(rect.x + rect.width) * w).round() as u32;
    let y1 = (clamp01(rect.y + rect.height) * h).round() as u32;
    let x0 = x0.min(width.saturating_sub(1));
    let y0 = y0.min(height.saturating_sub(1));
    [x0, y0, x1.max(x0 + 1) - x0, y1.max(y0 + 1) - y0]
}

/// A camera image's size as drawn.
pub fn target_size(width: u32, height: u32) -> (u32, u32) {
    (width.clamp(16, MAX_SIDE), height.clamp(16, MAX_SIDE))
}

impl CameraViews {
    /// For a renderer drawing in `format` with `samples` per pixel.
    pub fn new(format: wgpu::TextureFormat, samples: u32) -> Self {
        Self {
            format,
            samples,
            views_on: true,
            views: BTreeMap::new(),
            targets: BTreeMap::new(),
        }
    }

    /// For the renderer `r`.
    pub fn for_renderer(r: &Renderer) -> Self {
        Self::new(r.color_format, r.sample_count)
    }

    /// Draws camera views (the default) or, when off, only `main` on the whole window (a
    /// caller that asks for one camera by id).
    pub fn set_views_on(&mut self, on: bool) {
        self.views_on = on;
    }

    /// True when `frame` needs this path rather than one plain view of `main`.
    pub fn wanted(&self, frame: &FrameData, main: Option<&CameraData>) -> bool {
        (self.views_on && !frame.camera_views.is_empty())
            || !frame.camera_targets.is_empty()
            || main.is_some_and(|c| c.layers != RenderLayers::CAMERA_DEFAULT)
    }

    /// The camera views this frame draws, lowest order first.
    fn camera_views<'f>(
        &self,
        frame: &'f FrameData,
    ) -> impl Iterator<Item = (&'f CameraData, engine_core::spatial::ViewRect)> {
        let on = self.views_on;
        frame
            .camera_views
            .iter()
            .filter(move |_| on)
            .filter_map(|v| Some((frame.camera(v.entity)?, v.rect)))
            .take(MAX_CAMERA_VIEWS)
    }

    /// How many shots (decision 0286) fit after the views this frame draws of its own (decision
    /// 0886): each camera view and the window view, or the one view of `main` without them.
    /// Camera images make room for shots, not the other way round ([`CameraViews::begin`]).
    pub fn shot_room(&self, frame: &FrameData, main: Option<&CameraData>) -> usize {
        let own = if self.wanted(frame, main) {
            self.camera_views(frame).count() + 1
        } else {
            1
        };
        MAX_VIEWS.saturating_sub(own)
    }

    /// How many camera images fit beside `views` camera views (and their window view) and
    /// `extra` views of the caller's own.
    fn target_room(views: usize, extra: usize) -> usize {
        // One more view: the window view, or the one camera of a frame without camera views.
        MAX_VIEWS.saturating_sub(views + 1 + extra)
    }

    /// Before `Renderer::prepare`: makes the textures this frame needs for a `window`-sized
    /// screen, drops those of cameras gone, and draws camera images new this frame in a
    /// submission of their own (prepared and recorded here) so they are not black. `extra` is
    /// how many views the caller adds after the layout's. Returns false when the frame needs
    /// none of this (see [`CameraViews::wanted`]); the caller then draws its one view as usual.
    pub fn begin(
        &mut self,
        gpu: &crate::Gpu,
        renderer: &mut Renderer,
        frame: &FrameData,
        main: Option<&CameraData>,
        (window, extra): ((u32, u32), usize),
    ) -> bool {
        if !self.wanted(frame, main) {
            self.release(renderer);
            return false;
        }
        let device = &gpu.device;
        let (format, samples) = (self.format, self.samples);
        // Camera views: one picture each, at the size of its rectangle.
        let mut kept = Vec::new();
        let mut count = 0;
        let wanted: Vec<_> = self.camera_views(frame).collect();
        for (cam, rect) in wanted {
            count += 1;
            let [_, _, w, h] = pixel_rect(rect, window);
            let name = format!("{VIEW_IMAGE}{}", cam.entity);
            let make = || ViewImage {
                images: Images::new(device, (w, h), format, samples),
                color: texture(device, "camera view", (w, h), format, 1),
            };
            let made = match self.views.get_mut(&cam.entity) {
                Some(image) if (image.images.width, image.images.height) == (w, h) => false,
                Some(image) => {
                    *image = make();
                    true
                }
                None => {
                    self.views.insert(cam.entity, make());
                    true
                }
            };
            // A new picture, or one a renderer trim forgot, is shown under the view's name.
            if let Some(image) = self.views.get(&cam.entity)
                && (made || !renderer.has_image(&name))
            {
                renderer.set_image_view(&name, &image.color, w, h);
            }
            kept.push(cam.entity);
        }
        let gone: Vec<u64> = self.views.keys().filter(|k| !kept.contains(k)).copied().collect();
        for k in gone {
            self.views.remove(&k);
            renderer.forget_image(&format!("{VIEW_IMAGE}{k}"));
        }
        // Camera images: two pictures each.
        let room = Self::target_room(count, extra);
        let mut fresh = Vec::new();
        let mut kept = Vec::new();
        for t in frame
            .camera_targets
            .iter()
            .filter(|t| frame.camera(t.entity).is_some())
            .take(room)
        {
            let size = target_size(t.width, t.height);
            let make = || TargetImage {
                images: Images::new(device, size, format, samples),
                colors: [
                    texture(device, "camera image", size, format, 1),
                    texture(device, "camera image", size, format, 1),
                ],
                front: 0,
            };
            match self.targets.get_mut(&t.image) {
                Some(image) if (image.images.width, image.images.height) == size => {}
                Some(image) => {
                    *image = make();
                    fresh.push(t.image.clone());
                }
                None => {
                    self.targets.insert(t.image.clone(), make());
                    fresh.push(t.image.clone());
                }
            }
            kept.push(t.image.as_str());
        }
        let gone: Vec<String> = self
            .targets
            .keys()
            .filter(|k| !kept.contains(&k.as_str()))
            .cloned()
            .collect();
        for k in gone {
            self.targets.remove(&k);
            renderer.forget_image(&k);
        }
        if !fresh.is_empty() {
            self.draw_fresh(gpu, renderer, frame, &fresh);
        }
        true
    }

    /// Draws the camera images named in `fresh` on their own and shows them.
    fn draw_fresh(&mut self, gpu: &crate::Gpu, renderer: &mut Renderer, frame: &FrameData, fresh: &[String]) {
        // Asset errors come back from the caller's own prepare of the same frame.
        let _ = renderer.prepare(frame);
        let mut views = Vec::new();
        let mut layout = ViewLayout::default();
        for t in frame.camera_targets.iter().filter(|t| fresh.contains(&t.image)) {
            let (Some(cam), Some(image)) = (frame.camera(t.entity), self.targets.get(&t.image)) else {
                continue;
            };
            let back = &image.colors[1 - image.front];
            let target = image.images.target(back);
            views.push((cam.view(target.width as f32 / target.height as f32), target));
            layout.layers.push(cam.layers);
            layout.ui.push(UiFor::Nothing);
            layout.cameras.push(cam.entity);
        }
        if views.is_empty() {
            return;
        }
        let pairs: Vec<(View, &Target)> = views.iter().map(|(v, t)| (*v, t)).collect();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        renderer.render_layout(frame, &pairs, 0, &layout, &mut encoder);
        drop(pairs);
        drop(views);
        gpu.queue.submit([encoder.finish()]);
        for name in fresh {
            self.show_back(renderer, name);
        }
    }

    /// Swaps camera image `name`'s pictures and shows the one just drawn.
    fn show_back(&mut self, renderer: &mut Renderer, name: &str) {
        if let Some(image) = self.targets.get_mut(name) {
            image.front = 1 - image.front;
            let view = &image.colors[image.front];
            renderer.set_image_view(name, view, image.images.width, image.images.height);
        }
    }

    /// Records the frame: the camera views (or `main` on the whole window when there are
    /// none), the window view, the camera images, then `extra` (the caller's own views, such
    /// as camera shots, which get no UI and see every layer). Call after `begin` returned true
    /// and `Renderer::prepare`; call `finish` after.
    pub fn record(
        &self,
        renderer: &mut Renderer,
        frame: &FrameData,
        main: Option<&CameraData>,
        (window, extra): (&Target, &[(View, &Target)]),
        encoder: &mut wgpu::CommandEncoder,
    ) -> RenderStats {
        let size = (window.width, window.height);
        let mut views: Vec<(View, Target)> = Vec::new();
        let mut layout = ViewLayout::default();
        for (cam, rect) in self.camera_views(frame) {
            let Some(image) = self.views.get(&cam.entity) else {
                continue;
            };
            let target = image.images.target(&image.color);
            views.push((cam.view(target.width as f32 / target.height as f32), target));
            layout.layers.push(cam.layers);
            layout.ui.push(UiFor::Camera(cam.entity));
            layout.cameras.push(cam.entity);
            let [x, y, w, h] = pixel_rect(rect, size);
            layout.placed.push(Placed {
                image: format!("{VIEW_IMAGE}{}", cam.entity),
                rect: [x as f32, y as f32, w as f32, h as f32],
            });
        }
        let aspect = window.width as f32 / window.height.max(1) as f32;
        let window_view = match (views.first(), main) {
            // The window view draws no world: the first view's camera keeps culling and light
            // lists as they are for it.
            (Some((v, _)), _) => {
                layout.window = Some(views.len());
                layout.layers.push(0);
                layout.ui.push(UiFor::Window);
                layout.cameras.push(0);
                Some(*v)
            }
            (None, Some(cam)) => {
                layout.layers.push(cam.layers);
                layout.ui.push(UiFor::All);
                layout.cameras.push(cam.entity);
                Some(cam.view(aspect))
            }
            (None, None) => None,
        };
        let mut pairs: Vec<(View, &Target)> = views.iter().map(|(v, t)| (*v, t)).collect();
        if let Some(v) = window_view {
            pairs.push((v, window));
        }
        let ui_views = pairs.len();
        let targets: Vec<(View, Target, u32, u64)> = frame
            .camera_targets
            .iter()
            .filter_map(|t| {
                let cam = frame.camera(t.entity)?;
                let image = self.targets.get(&t.image)?;
                let target = image.images.target(&image.colors[1 - image.front]);
                let view = cam.view(target.width as f32 / target.height as f32);
                Some((view, target, cam.layers, cam.entity))
            })
            .collect();
        for (view, target, layers, entity) in &targets {
            pairs.push((*view, target));
            layout.layers.push(*layers);
            layout.ui.push(UiFor::Nothing);
            layout.cameras.push(*entity);
        }
        let room = MAX_VIEWS.saturating_sub(pairs.len());
        for &(view, target) in extra.iter().take(room) {
            pairs.push((view, target));
            layout.layers.push(u32::MAX);
            layout.ui.push(UiFor::Nothing);
            layout.cameras.push(0);
        }
        renderer.render_layout(frame, &pairs, ui_views, &layout, encoder)
    }

    /// After `record`: shows each camera image's new picture.
    pub fn finish(&mut self, renderer: &mut Renderer, frame: &FrameData) {
        for t in &frame.camera_targets {
            self.show_back(renderer, &t.image);
        }
    }

    /// Drops every texture (a frame that needs none of this, or a scene change).
    pub fn release(&mut self, renderer: &mut Renderer) {
        for k in std::mem::take(&mut self.views).into_keys() {
            renderer.forget_image(&format!("{VIEW_IMAGE}{k}"));
        }
        for k in std::mem::take(&mut self.targets).into_keys() {
            renderer.forget_image(&k);
        }
    }

    /// Textures held: camera views and camera images (tests and leak checks).
    pub fn held(&self) -> (usize, usize) {
        (self.views.len(), self.targets.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::spatial::ViewRect;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> ViewRect {
        ViewRect { x, y, width, height }
    }

    #[test]
    fn halves_of_a_window_meet_without_a_gap_or_overlap() {
        let left = pixel_rect(rect(0.0, 0.0, 0.5, 1.0), (641, 360));
        let right = pixel_rect(rect(0.5, 0.0, 0.5, 1.0), (641, 360));
        assert_eq!(left[0] + left[2], right[0]);
        assert_eq!(right[0] + right[2], 641);
        assert_eq!((left[3], right[3]), (360, 360));
    }

    #[test]
    fn rectangles_stay_inside_the_window_and_never_empty() {
        assert_eq!(
            pixel_rect(rect(-1.0, 2.0, 0.0, f32::NAN), (100, 50)),
            [0, 49, 1, 1]
        );
        assert_eq!(pixel_rect(rect(0.9, 0.9, 0.5, 0.5), (100, 50)), [90, 45, 10, 5]);
        assert_eq!(target_size(0, 100_000), (16, MAX_SIDE));
    }

    #[test]
    fn room_for_shots_leaves_every_split_screen_view() {
        let mut frame = FrameData::default();
        for entity in 1..=4 {
            frame.cameras.push(CameraData {
                entity,
                camera: engine_core::spatial::Camera {
                    projection: engine_core::spatial::Projection::Perspective {
                        fov_y_degrees: 60.0,
                        near: 0.1,
                        far: 100.0,
                    },
                    clear_color: engine_core::spatial::Color::default(),
                },
                world: glam::Mat4::IDENTITY,
                layers: RenderLayers::CAMERA_DEFAULT,
            });
            frame.camera_views.push(crate::extract::CameraViewData {
                entity,
                rect: rect(0.0, 0.0, 0.5, 0.5),
                order: 0,
            });
        }
        let views = CameraViews::new(wgpu::TextureFormat::Rgba8UnormSrgb, 1);
        // Four views and the window view: three shots fit, not MAX_VIEWS - 2.
        assert_eq!(views.shot_room(&frame, None), MAX_VIEWS - 5);
        frame.camera_views.clear();
        assert_eq!(views.shot_room(&frame, None), MAX_VIEWS - 1);
    }

    #[test]
    fn room_for_camera_images_leaves_the_window_view_and_extra_views() {
        assert_eq!(CameraViews::target_room(0, 0), MAX_VIEWS - 1);
        assert_eq!(CameraViews::target_room(2, 0), MAX_VIEWS - 3);
        assert_eq!(CameraViews::target_room(4, 2), MAX_VIEWS - 7);
    }
}

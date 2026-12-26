//! Entity surfaces (decision 0401): the material bind groups of models drawn with
//! `MaterialTextures` or `WorldTiling`.
//!
//! The `Renderer` owns one `Surfaces`: the textures loaded by path and one bind group per
//! (model, material, override, look). `sync` fills both before a frame is prepared (it needs
//! `&mut`); the opaque pass then borrows bind groups from it for the frame, as it does from the
//! model cache. Both maps are bounded: past their limit, what the frame does not use goes, so a
//! game that keeps changing textures cannot grow them without end, and a frame that needs more
//! than the limit keeps all of it (decision 0774).

use super::Renderer;
use super::models::{
    GpuModel, MaterialUniform, MaterialViews, SURFACE_OCCLUSION, SURFACE_UV, material_group,
};
use crate::assets::{self, MaterialData};
use crate::extract::{FrameData, SurfaceLook};
use engine_core::Diagnostic;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Textures kept loaded for entity surfaces before unused ones go.
const MAX_TEXTURES: usize = 256;
/// Bind groups kept before unused ones go.
const MAX_GROUPS: usize = 1024;
/// Frames an entry outlives its last use past the limits: the views of one frame (eyes, camera
/// images) are synced one after another and must not evict each other's.
const RECENT: u64 = 16;

/// How one texture slot is stored and averaged into mipmaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Slot {
    BaseColor,
    MetallicRoughness,
    Normal,
    Emissive,
    Occlusion,
}

impl Slot {
    const ALL: [Slot; 5] = [
        Slot::BaseColor,
        Slot::MetallicRoughness,
        Slot::Normal,
        Slot::Emissive,
        Slot::Occlusion,
    ];

    fn srgb(self) -> bool {
        matches!(self, Slot::BaseColor | Slot::Emissive)
    }

    fn mips(self) -> assets::mips::MipKind {
        use assets::mips::MipKind;
        match self {
            Slot::BaseColor | Slot::Emissive => MipKind::Color { coverage: None },
            Slot::Normal => MipKind::Normal,
            Slot::MetallicRoughness | Slot::Occlusion => MipKind::Linear,
        }
    }

    fn path(self, t: &engine_core::spatial::MaterialTextures) -> &str {
        match self {
            Slot::BaseColor => &t.base_color,
            Slot::MetallicRoughness => &t.metallic_roughness,
            Slot::Normal => &t.normal,
            Slot::Emissive => &t.emissive,
            Slot::Occlusion => &t.occlusion,
        }
    }
}

/// What makes two surface bind groups the same: the model upload, its material, whether a
/// `Material` override replaces it, and the look (texture paths, tiling and offset bits,
/// world metres bits).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    model: u64,
    material: usize,
    overridden: bool,
    paths: [String; 5],
    numbers: [u32; 5],
}

impl Key {
    fn new(model: &GpuModel, material: usize, overridden: bool, look: &SurfaceLook) -> Self {
        let t = look.textures.as_ref();
        let paths = Slot::ALL.map(|s| t.map_or(String::new(), |t| s.path(t).to_string()));
        let (tiling, offset) = t.map_or(([1.0, 1.0], [0.0, 0.0]), |t| {
            ([t.tiling.x, t.tiling.y], [t.offset.x, t.offset.y])
        });
        Self {
            model: model.serial,
            material,
            overridden,
            paths,
            numbers: [tiling[0], tiling[1], offset[0], offset[1], look.world_metres].map(f32::to_bits),
        }
    }
}

#[derive(Default)]
pub(super) struct Surfaces {
    /// Loaded textures by slot and path, or why they failed.
    /// The number beside each entry is the `now` it was last drawn at.
    textures: BTreeMap<(Slot, String), (Result<wgpu::TextureView, String>, u64)>,
    groups: HashMap<Key, (wgpu::BindGroup, u64)>,
    /// Counts the frames synced.
    now: u64,
    /// Entries left by the last [`Surfaces::evict`]. The next one waits until there are twice
    /// as many, so a frame that needs more than the limit does not look through them each time.
    kept: (usize, usize),
    /// `Renderer::live_serial` when camera images were last bound (decision 0413).
    live_serial: u64,
}

/// True for a camera image's name (decision 0413): its picture moves between two textures.
fn is_camera_image(path: &str) -> bool {
    path.starts_with(engine_core::spatial::CameraTarget::IMAGE_PREFIX)
}

impl Surfaces {
    /// The bind group for part material `material` of `model` drawn with `look`, made by the
    /// last `sync`; `None` when it was not (the caller draws the model's own material).
    pub fn group(
        &self,
        model: &GpuModel,
        material: usize,
        overridden: bool,
        look: &SurfaceLook,
    ) -> Option<&wgpu::BindGroup> {
        if self.groups.is_empty() {
            return None;
        }
        self.groups
            .get(&Key::new(model, material, overridden, look))
            .map(|(group, _)| group)
    }

    /// Past the limits, lets go of what no recent frame drew.
    fn evict(&mut self) {
        let oldest = self.now.saturating_sub(RECENT);
        if self.groups.len() > MAX_GROUPS.max(self.kept.1 * 2) {
            self.groups.retain(|_, (_, used)| *used >= oldest);
            self.kept.1 = self.groups.len();
        }
        if self.textures.len() > MAX_TEXTURES.max(self.kept.0 * 2) {
            // Groups first: a group holds its textures, so they would stay in memory.
            self.groups.retain(|_, (_, used)| *used >= oldest);
            self.textures.retain(|_, (_, used)| *used >= oldest);
            self.kept.0 = self.textures.len();
        }
    }

    /// Forgets the textures loaded from a path `stale` accepts and the bind groups that bound
    /// them (decision 0886): a `game:` image dropped or resized, or a file changed on disk.
    /// They are loaded again when drawn. True when any went.
    pub fn forget(&mut self, stale: impl Fn(&str) -> bool) -> bool {
        let before = self.textures.len();
        self.textures.retain(|(_, p), _| !stale(p));
        self.groups.retain(|key, _| !key.paths.iter().any(|p| stale(p)));
        self.textures.len() != before
    }

    /// Forgets the textures that failed to load from a path `retry` accepts, and the bind
    /// groups made without them, so they are tried again.
    pub fn retry_failed(&mut self, retry: impl Fn(&str) -> bool) {
        let failed: BTreeSet<String> = self
            .textures
            .iter()
            .filter(|((_, p), (loaded, _))| loaded.is_err() && retry(p))
            .map(|((_, p), _)| p.to_string())
            .collect();
        if !failed.is_empty() {
            self.forget(|p| failed.contains(p));
        }
    }

    /// Forgets every texture and bind group (they are made again when drawn).
    pub fn clear(&mut self) {
        self.textures.clear();
        self.groups.clear();
        self.kept = (0, 0);
    }
}

/// The normal map bit an entity's own textures add to its instances (decision 0401).
pub(super) fn gives_normal_map(frame: &FrameData, surface: Option<u32>) -> bool {
    surface
        .and_then(|s| frame.surfaces.get(s as usize))
        .and_then(|l| l.textures.as_ref())
        .is_some_and(|t| !t.normal.is_empty())
}

impl Renderer {
    /// Loads the textures and makes the bind groups this frame's entity surfaces need.
    /// Returns a diagnostic per texture that failed to load (the slot then draws as if empty).
    pub(super) fn sync_surfaces(&mut self, frame: &FrameData) -> Vec<Diagnostic> {
        let mut errors = Vec::new();
        if frame.surfaces.is_empty() {
            return errors;
        }
        self.surfaces.now += 1;
        if self.surfaces.live_serial != self.live_serial {
            // A camera image shows another picture: what bound the old one is made again.
            self.surfaces.live_serial = self.live_serial;
            self.surfaces
                .textures
                .retain(|(_, path), _| !is_camera_image(path));
            self.surfaces
                .groups
                .retain(|key, _| !key.paths.iter().any(|p| is_camera_image(p)));
        }
        // Textures first, once per path; a failure is reported once per entity and path.
        let left = self.step_left();
        let mut reported: BTreeSet<(u64, Slot)> = BTreeSet::new();
        for draw in &frame.meshes {
            let Some(look) = draw.surface.and_then(|s| frame.surfaces.get(s as usize)) else {
                continue;
            };
            let Some(t) = look.textures.as_ref() else {
                continue;
            };
            for slot in Slot::ALL {
                let path = slot.path(t);
                if path.is_empty() {
                    continue;
                }
                if let Err(msg) = self.surface_texture(slot, path)
                    && reported.insert((draw.entity, slot))
                {
                    errors.push(
                        Diagnostic::error(super::codes::ASSET, msg)
                            .entity(draw.entity)
                            .component("MaterialTextures")
                            .fix("check the PNG path (relative to the scene file) or use a builtin: image; the slot draws as if empty until then"),
                    );
                }
            }
        }
        // A loading frame's step left textures for later (decision 0919): no group yet, or
        // one would bind a stand-in for good.
        if self.step_left() > left {
            return errors;
        }
        // Then one bind group per model, material, override and look.
        let mut wanted: BTreeSet<(&str, bool, u32)> = BTreeSet::new();
        for draw in &frame.meshes {
            if let Some(s) = draw.surface {
                wanted.insert((&*draw.asset, draw.material.is_some(), s));
            }
        }
        for (asset, overridden, s) in wanted {
            let (Some(Ok(model)), Some(look)) = (self.models.get(asset), frame.surfaces.get(s as usize))
            else {
                continue;
            };
            let materials: BTreeSet<usize> = model
                .parts
                .iter()
                .filter(|p| p.deform.is_none())
                .map(|p| p.material.min(model.materials.len().saturating_sub(1)))
                .collect();
            for m in materials {
                let key = Key::new(model, m, overridden, look);
                let now = self.surfaces.now;
                if let Some((_, used)) = self.surfaces.groups.get_mut(&key) {
                    *used = now;
                    continue;
                }
                let group = self.surface_group(model, m, overridden, look);
                self.surfaces.groups.insert(key, (group, now));
            }
        }
        self.surfaces.evict();
        errors
    }

    /// Loads (once) the texture at `path` for `slot`, or says why it cannot.
    fn surface_texture(&mut self, slot: Slot, path: &str) -> Result<(), String> {
        let key = (slot, path.to_string());
        let now = self.surfaces.now;
        // The message is copied out: the caller reports it while the cache keeps it.
        let told =
            |loaded: &Result<wgpu::TextureView, String>| loaded.as_ref().map(|_| ()).map_err(String::clone);
        if let Some((loaded, used)) = self.surfaces.textures.get_mut(&key) {
            *used = now;
            return told(loaded);
        }
        // Loaded in a later step of a loading frame (decision 0919).
        if self.step_spent() {
            return Ok(());
        }
        let camera = is_camera_image(path).then(|| match self.live_views.get(path) {
            Some(view) => view.clone(),
            // Black until its camera has drawn (the next serial change binds it again).
            None => super::images::create_texture_view(
                &self.shared.device,
                &self.shared.queue,
                &assets::Image::solid([0, 0, 0, 255], true),
            ),
        });
        let loaded = match (camera, self.game_image_view(path)) {
            (Some(view), _) => Ok(view),
            (None, Some(found)) => found.map(|(view, ..)| view),
            (None, None) => super::images::load_for_texture(path, &self.base_dir).map(|mut img| {
                img.srgb = slot.srgb();
                let mips = assets::mips::chain(&img, slot.mips());
                super::images::create_texture_view_mips(&self.shared.device, &self.shared.queue, &img, &mips)
            }),
        };
        let result = told(&loaded);
        self.surfaces.textures.insert(key, (loaded, now));
        result
    }

    /// The bind group of material `m` of `model` under `look`: given textures replace the
    /// material's own (or the defaults under a `Material` override), and the uniform turns on
    /// tiling, world tiling and occlusion.
    fn surface_group(
        &self,
        model: &GpuModel,
        m: usize,
        overridden: bool,
        look: &SurfaceLook,
    ) -> wgpu::BindGroup {
        let plain = MaterialData::default();
        let md = match model.materials.get(m) {
            Some((_, md)) if !overridden => md,
            _ => &plain,
        };
        let own = MaterialViews::of(md, &model.views, &self.defaults);
        let given = |slot: Slot| -> Option<&wgpu::TextureView> {
            let t = look.textures.as_ref()?;
            let path = slot.path(t);
            if path.is_empty() {
                return None;
            }
            self.surfaces
                .textures
                .get(&(slot, path.to_string()))?
                .0
                .as_ref()
                .ok()
        };
        let views = MaterialViews {
            base_color: given(Slot::BaseColor).unwrap_or(own.base_color),
            metallic_roughness: given(Slot::MetallicRoughness).unwrap_or(own.metallic_roughness),
            normal: given(Slot::Normal).unwrap_or(own.normal),
            emissive: given(Slot::Emissive).unwrap_or(own.emissive),
            occlusion: given(Slot::Occlusion).unwrap_or(own.occlusion),
        };
        let mut uniform = MaterialUniform::of(md);
        // A given emissive texture on a material that gives off no light glows at full
        // strength; on one that does, it is multiplied by the material's factor.
        if given(Slot::Emissive).is_some() && uniform.emissive[..3].iter().all(|&e| e == 0.0) {
            uniform.emissive[..3].copy_from_slice(&[1.0; 3]);
        }
        // Entity tiling replaces the model's own texture transform (decision 0385).
        let mut rotation = uniform.surface[3];
        if let Some(t) = look.textures.as_ref() {
            uniform.uv = [t.tiling.x, t.tiling.y, t.offset.x, t.offset.y];
            rotation = 0.0;
        }
        // The material's own occlusion and unlit bits stay; a given occlusion texture applies
        // in full.
        let own = uniform.surface[1] as u32 & !(SURFACE_UV as u32);
        let (bits, keep) = if given(Slot::Occlusion).is_some() {
            (own | SURFACE_OCCLUSION as u32, 0.0)
        } else {
            (own, uniform.surface[2])
        };
        uniform.surface = [
            look.world_metres.max(0.0),
            (bits | SURFACE_UV as u32) as f32,
            keep,
            rotation,
        ];
        material_group(
            &self.shared.device,
            &self.shared.material_layout,
            &self.material_sampler,
            &uniform,
            &views,
        )
    }
}

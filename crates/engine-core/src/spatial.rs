//! Plain-data math types and the components a renderer reads.
//!
//! These are data only (no graphics code), so the core can load, validate and simulate any
//! scene, including ones with cameras and sprites, without linking a GPU crate. The
//! renderer (`engine-render`) reads them and never writes them.
//!
//! Conventions: right-handed, +Y up, cameras look down their local -Z. Distances in meters.
//! Colors are linear RGBA in 0..1 (the same convention as glTF material factors).

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// A 2D vector (`x`, `y`).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
#[deny(missing_docs)]
pub struct Vec2 {
    #[allow(missing_docs)]
    pub x: f32,
    #[allow(missing_docs)]
    pub y: f32,
}

/// A 3D vector (`x`, `y`, `z`).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
#[deny(missing_docs)]
pub struct Vec3 {
    #[allow(missing_docs)]
    pub x: f32,
    #[allow(missing_docs)]
    pub y: f32,
    #[allow(missing_docs)]
    pub z: f32,
}

#[deny(missing_docs)]
impl Vec3 {
    /// The vector (`x`, `y`, `z`).
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
}

/// Rotation as a unit quaternion (x, y, z, w). Identity is (0, 0, 0, 1).
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
#[deny(missing_docs)]
pub struct Quat {
    #[allow(missing_docs)]
    pub x: f32,
    #[allow(missing_docs)]
    pub y: f32,
    #[allow(missing_docs)]
    pub z: f32,
    #[allow(missing_docs)]
    pub w: f32,
}

impl Default for Quat {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        }
    }
}

/// Linear RGBA color, each channel 0..1.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Default for Color {
    fn default() -> Self {
        Self {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        }
    }
}

/// Placement of an entity: translation, rotation, scale. If the entity also has a
/// `Position` (moved by the simulation), `Position` is used as the translation.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            translation: Vec3::default(),
            rotation: Quat::default(),
            scale: Vec3::new(1.0, 1.0, 1.0),
        }
    }
}

/// Points the entity's -Z axis at `target` (world space), keeping `up` as close to its +Y
/// as possible. Overrides `Transform.rotation`. Useful for cameras.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct LookAt {
    pub target: Vec3,
    pub up: Vec3,
}

/// How a camera projects the world onto the image.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum Projection {
    /// Perspective projection. `fov_y_degrees` is the vertical field of view.
    Perspective { fov_y_degrees: f32, near: f32, far: f32 },
    /// Orthographic projection showing `height` world units vertically; width follows the
    /// image aspect ratio.
    Orthographic { height: f32, near: f32, far: f32 },
}

/// A viewpoint that can be rendered. Placement comes from `Transform` (and `LookAt`).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub projection: Projection,
    /// Background color.
    pub clear_color: Color,
}

/// A rectangle of the window as fractions of its width and height, from the top-left corner
/// (`x` right, `y` down): `{0, 0, 1, 1}` is the whole window, `{0.5, 0, 0.5, 1}` its right half.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ViewRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Draws the camera into part of the window (decision 0413). Once any camera has one, the
/// window shows every camera with a `CameraView`, each in its `rect`, lowest `order` first, and
/// no other camera; later views are drawn over earlier ones, so a view whose camera clears with
/// alpha 0 shows only what it draws (a first-person weapon over the world). Presentation only:
/// no system reads it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct CameraView {
    pub rect: ViewRect,
    pub order: i32,
}

/// Draws the camera every frame into an image of `width` by `height` pixels (clamped to
/// 16..4096) called `camera:<image>`, which models (`MaterialTextures`), sprites and screen or
/// world UI show like any image (decision 0413): a monitor, a mirror, a minimap. The camera is
/// then not the window's own camera. The picture is the one drawn the frame before (the first
/// frame draws it before the frame's own views), so an image may show itself without harm.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct CameraTarget {
    pub image: String,
    pub width: u32,
    pub height: u32,
}

impl CameraTarget {
    /// Image names of camera targets start with this.
    pub const IMAGE_PREFIX: &'static str = "camera:";
}

/// Which cameras see a model (decision 0414). On a model: the layers it is in, as bits (a
/// model without one is in layer 0, mask 1). On a camera: the layers it sees (a camera without
/// one sees all). A camera draws a model when the masks share a bit. Shadows, sprites,
/// particles and UI are seen by every camera.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderLayers {
    pub mask: u32,
}

impl RenderLayers {
    /// Layers of a model without `RenderLayers`.
    pub const MODEL_DEFAULT: u32 = 1;
    /// Layers a camera without `RenderLayers` sees.
    pub const CAMERA_DEFAULT: u32 = u32::MAX;
}

/// A 3D model. `asset` is a glTF 2.0 file (`.gltf` or `.glb`) relative to the scene file,
/// or a built-in shape: `primitive:cube` (1 m), `primitive:sphere` (1 m diameter),
/// `primitive:plane` (1 m square, facing +Y), `primitive:grid` (the plane split into 64 x 64
/// squares, for shaders that move vertices), `primitive:cylinder` and `primitive:cone`
/// (radius 0.5, height 1, along Y), `primitive:capsule` (radius 0.5, straight part 1, total
/// height 2) and `primitive:capsule:<radius>:<half_height>`, the same two numbers as the
/// `Capsule` collider (scale would bend the round ends). Meshes built in game code are `mesh:<name>`
/// (decision 0180).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Model {
    pub asset: String,
}

/// Where a `Model` is drawn relative to its entity, for models that do not match the entity's
/// collider: the model is moved by `offset` (in the entity's rotated frame, unscaled), turned
/// by `rotation` and sized by `scale`, which replaces the entity's `Transform.scale` for
/// drawing. Physics and scripts still see the entity's own `Transform`. Typical use: a
/// generated model whose origin is at its feet on a character whose origin is at the center of
/// its capsule.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ModelPlacement {
    pub offset: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for ModelPlacement {
    fn default() -> Self {
        Self {
            offset: Vec3::default(),
            rotation: Quat::default(),
            scale: Vec3::new(1.0, 1.0, 1.0),
        }
    }
}

/// Overrides the material of a `Model` (all of its parts) with simple PBR values. A base
/// color alpha below 1 draws it see-through (decision 0281); the parts keep their sidedness.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Material {
    pub base_color: Color,
    pub metallic: f32,
    pub roughness: f32,
}

/// Multiplies the base color of a `Model` (every part) by `color` and keeps the model's own
/// textures, unlike `Material`, which replaces its whole look (decision 0401). With `Material`
/// the tint multiplies that color. Alpha below 1 draws the model see-through. White changes
/// nothing.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Tint {
    /// Linear RGBA factor.
    pub color: Color,
}

/// Textures for a `Model`: on a built-in shape (`primitive:cube`, `primitive:plane`, ...)
/// they give it a look, on a model file they replace its own textures for every part
/// (decision 0401). Each is a PNG path relative to the scene file or a `builtin:` image; an
/// empty string keeps the model's own texture (none on a built-in shape). Texture
/// coordinates are scaled by `tiling` and then moved by `offset` (1, 1 and 0, 0 change
/// nothing). `Material` and `Tint` still set the factors the textures are multiplied by.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct MaterialTextures {
    /// Color (sRGB, alpha used by see-through and cut-out materials).
    pub base_color: String,
    /// Tangent-space normal map (linear).
    pub normal: String,
    /// glTF layout: roughness in green, metallic in blue (linear).
    pub metallic_roughness: String,
    /// Light given off (sRGB), times `Emissive` or the model's emissive factor; with neither
    /// it glows at full strength.
    pub emissive: String,
    /// Ambient occlusion in red (linear): darkens sky and ambient light only.
    pub occlusion: String,
    /// Repeats per texture coordinate unit (per `WorldTiling::metres` with that component).
    pub tiling: Vec2,
    /// Added to texture coordinates after `tiling`.
    pub offset: Vec2,
}

impl Default for MaterialTextures {
    fn default() -> Self {
        Self {
            base_color: String::new(),
            normal: String::new(),
            metallic_roughness: String::new(),
            emissive: String::new(),
            occlusion: String::new(),
            tiling: Vec2 { x: 1.0, y: 1.0 },
            offset: Vec2::default(),
        }
    }
}

/// Textures repeat by world size instead of the mesh's texture coordinates: one repeat
/// every `metres` along the surface, projected along the world axis the surface faces most
/// (decision 0401). A stretched blockout box keeps square bricks. Works with the model's own
/// textures and with `MaterialTextures` (whose `tiling` and `offset` apply on top).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct WorldTiling {
    /// Size of one texture repeat in metres (greater than 0).
    pub metres: f32,
}

/// Scene check of [`WorldTiling`]: `metres` must be a finite number above zero.
pub fn check_world_tiling(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(t) = value.downcast_mut::<WorldTiling>() else {
        return Err("a value of another type was given for `WorldTiling`".to_string());
    };
    if !(t.metres.is_finite() && t.metres > 0.0) {
        return Err(format!(
            "metres is {}; give the size of one repeat in metres, above 0",
            t.metres
        ));
    }
    Ok(())
}

/// A textured, camera-independent quad in the XY plane at the entity's translation.
/// `image` is a PNG file relative to the scene file or a built-in image (`builtin:white`,
/// `builtin:circle`, `builtin:checker`, `builtin:atlas`). Higher `layer` draws on top;
/// equal layers draw in entity-id order.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Sprite {
    pub image: String,
    /// Size in world units.
    pub size: Vec2,
    /// Multiplies the image color (including alpha).
    pub color: Color,
    pub layer: i32,
}

/// Uses only part of a sprite's image (a texture atlas cell), in pixels from the top-left.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SpriteRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Sunlight: parallel rays travelling along `direction`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct DirectionalLight {
    pub direction: Vec3,
    pub color: Color,
    /// Brightness multiplier (1.0 = a bright, unclipped sun on a white surface).
    pub illuminance: f32,
}

/// Light that reaches every surface equally, from all directions.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct AmbientLight {
    pub color: Color,
    pub intensity: f32,
}

/// A light at the entity's position shining in every direction (a lamp, a torch, a glowing
/// crystal). Brightness falls off with the square of the distance and reaches zero at
/// `range`. Any number of point and spot lights may be lit: each pixel adds only the lights
/// that reach it (decision 0380). Keep `range` as small as looks right; it sets the cost.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct PointLight {
    pub color: Color,
    /// Brightness at 1 m (same scale as `DirectionalLight::illuminance`).
    pub intensity: f32,
    /// Distance in meters where the light has faded to nothing.
    pub range: f32,
}

/// A cone of light from the entity's position along `direction` (a flashlight, a street
/// lamp). Full brightness inside `inner_angle_degrees` from the axis, fading to zero at
/// `outer_angle_degrees`. Costs like a `PointLight` whose range covers only the cone.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SpotLight {
    pub direction: Vec3,
    pub color: Color,
    /// Brightness at 1 m on the axis.
    pub intensity: f32,
    pub range: f32,
    pub inner_angle_degrees: f32,
    pub outer_angle_degrees: f32,
}

/// Light a model gives off by itself (screens, lava, lit windows), added on top of its
/// lit color. Not a light source: it does not light other objects. With `ToneMapping`,
/// intensities above 1 stay bright instead of clipping.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Emissive {
    pub color: Color,
    pub intensity: f32,
}

/// Camera-facing particles (fire, sparks, smoke, dust, magic), computed on the GPU from game
/// time alone (decision 0282): no particle state is stored or simulated, so they cost no tick
/// time, never change the state hash, and the same tick always draws the same picture.
/// Particles leave from the entity within `radius`, along its +Y within `spread_degrees`, and
/// stay attached to it (they move when it moves). At most [`ParticleEmitter::MAX`] are alive.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct ParticleEmitter {
    /// Particles started per second.
    pub rate: f32,
    /// Seconds each particle lives.
    pub lifetime: f32,
    /// Start speed in m/s.
    pub speed: f32,
    /// Half-angle of the cone around the entity's +Y they leave in (180 = every direction).
    pub spread_degrees: f32,
    /// Radius in meters of the ball they start in.
    pub radius: f32,
    /// Acceleration toward world -Y in m/s² (9.8 falls like sparks; negative rises like smoke).
    pub gravity: f32,
    /// Size in meters at birth and at death.
    pub start_size: f32,
    pub end_size: f32,
    /// Linear color and opacity at birth and at death. Above 1 glows with `Bloom`.
    pub start_color: Color,
    pub end_color: Color,
    /// Image: a PNG relative to the scene or a built-in (`builtin:circle` is a soft dot).
    pub image: String,
    pub blend: ParticleBlend,
    /// Changes the random pattern, so emitters side by side do not look alike.
    pub seed: u32,
}

impl ParticleEmitter {
    /// Most particles one emitter keeps alive (`rate` times `lifetime` is capped here).
    pub const MAX: u32 = 100_000;
}

/// How particles combine with what is behind them.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParticleBlend {
    /// Light added to the scene (fire, sparks, magic): order does not matter.
    #[default]
    Additive,
    /// Covers what is behind by its opacity (smoke, dust).
    Alpha,
}

/// Turns on shadows cast by the first `DirectionalLight` (lowest entity id). Shadows cover
/// a square `distance` meters on each side of the camera; farther objects are unshadowed.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Shadows {
    /// Half the width of the shadowed area around the camera, in meters.
    pub distance: f32,
    /// Shadow map size in texels (256 to 4096; 2048 is a good default).
    pub resolution: u32,
    /// Edge blur in texels (0 = hard edges, 1 to 2 = soft).
    pub softness: f32,
}

/// Splits the sun's shadow (`Shadows`) into `count` cascades (2 to 4) reaching `far` meters
/// from the camera: near cascades are small and sharp, far ones large, so shadows stay crisp
/// up close and still reach the horizon (decision 0090). Each cascade is a `Shadows.resolution`
/// map; `Shadows.distance` is ignored while cascades are on. Perspective cameras only (an
/// orthographic camera keeps one map).
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ShadowCascades {
    pub count: u32,
    /// Distance from the camera where shadows end, in meters (capped at the camera's far plane).
    pub far: f32,
}

/// Turns on filmic tone mapping: lit colors are multiplied by `exposure`, then mapped so
/// bright light rolls off smoothly instead of clipping at white. Without it, colors clamp
/// at 1.0.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ToneMapping {
    pub exposure: f32,
}

/// Which curve `ToneMapping` maps light with (REN-15, decision 0597).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToneCurveKind {
    /// Narkowicz's fit of ACES (the default, as without `ToneCurve`): rich mid-tones, bright
    /// colours shift toward white and yellow.
    #[default]
    Filmic,
    /// Khronos PBR Neutral: colours below about 0.8 pass unchanged, highlights roll off with
    /// no shift of hue. For stylised games whose colours were chosen by hand.
    Neutral,
    /// No curve: exposure, then a clamp at 1 (flat-shaded and UI-like scenes).
    Off,
}

/// Picks the curve of `ToneMapping` (REN-15, decision 0597). Does nothing without
/// `ToneMapping`. A curve other than filmic draws the world through the floating-point
/// target (as bloom does), where the curve is applied once to the whole picture.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ToneCurve {
    pub kind: ToneCurveKind,
}

/// Turns on distance fog for models: surfaces fade toward `color` with distance from the
/// camera (exponential squared). Set the camera's `clear_color` to the same color so the
/// horizon matches.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    pub color: Color,
    /// Higher is thicker; about 2 / density meters is where fog is nearly opaque.
    pub density: f32,
}

/// Makes `Fog` thin out with height and warm toward the sun (decision 0397): below `base`
/// the fog has its full `Fog.density`; above, it thins by a factor of e every `1 / falloff`
/// meters, so low ground and valleys fill while hills and sky stay clear. Looking toward the
/// first `DirectionalLight` (the sun), the fog color turns toward `sun_tint`; set it to
/// `Fog.color` for no warming. Does nothing without `Fog`. Also fogs particles.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FogHeight {
    /// World height (meters) below which fog has its full density.
    pub base: f32,
    /// How fast fog thins above `base`, per meter: 0.1 halves it every 7 m. Must be above 0.
    pub falloff: f32,
    /// Fog color looking straight at the sun (linear RGB; alpha is ignored).
    pub sun_tint: Color,
}

/// Refuses a `FogHeight` whose numbers are not finite or whose `falloff` is not above 0
/// (a falloff of 0 is plain `Fog`: leave `FogHeight` out instead).
pub fn check_fog_height(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(f) = value.downcast_mut::<FogHeight>() else {
        return Err("a value of another type was given for `FogHeight`".to_string());
    };
    if !f.base.is_finite() {
        return Err(format!("base is {}; give a height in meters", f.base));
    }
    if !(f.falloff.is_finite() && f.falloff > 0.0) {
        return Err(format!(
            "falloff is {}; give how fast fog thins per meter, above 0 (0.1 halves it every 7 m)",
            f.falloff
        ));
    }
    let c = f.sun_tint;
    if ![c.r, c.g, c.b].iter().all(|v| v.is_finite() && *v >= 0.0) {
        return Err("sun_tint needs finite color values of 0 or more".to_string());
    }
    Ok(())
}

/// Replaces flat `AmbientLight` with sky light: surfaces facing up get `sky`, surfaces
/// facing down get `ground`, blended by the surface direction, times `intensity`.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SkyLight {
    pub sky: Color,
    pub ground: Color,
    pub intensity: f32,
}

/// Turns on bloom: light brighter than `threshold` spills into a soft glow around it
/// (lamps, emissive screens, the sun on metal). Works best with `ToneMapping`, which keeps
/// colors above 1.0 for the glow to pick up. Renders models into a floating-point target
/// first (decision 0064).
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Bloom {
    /// Brightness (linear, before exposure) where glow starts; 1.0 is a good default.
    pub threshold: f32,
    /// How strong the glow is; 0.05 to 0.3 is subtle to strong.
    pub intensity: f32,
}

/// Turns on level of detail (decision 0080): a model part far enough away to look small
/// draws a reduced version of its mesh (about half, then a quarter of the triangles, made
/// when the model loads), and one smaller than `hide_below` is not drawn in views at all.
/// Sizes are the part's bounding sphere diameter as a share of the screen height (1.0 fills
/// it). Good start: 0.2, 0.06, 0.0 (never hide); 0.004 hides bolts at a distance. Parts under
/// 64 triangles and skinned parts keep one level. Shadow maps keep far casters.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct LevelOfDetail {
    /// Below this size, the first reduced level (half the triangles).
    pub medium_below: f32,
    /// Below this size, the second reduced level (a quarter).
    pub low_below: f32,
    /// Below this size, not drawn in views (0 = never).
    pub hide_below: f32,
}

/// Turns on occlusion culling (decision 0418): large opaque models are drawn into a small
/// depth image on the CPU each frame, and a model part whose bounds lie behind it is not drawn
/// in the view. Conservative, so the picture is the same as without it; it pays off indoors and
/// in towns, where walls hide most of the scene. Occluders are parts of at most 512 triangles
/// with an opaque material, no game shader and default render layers, at full detail. Shadow
/// maps are not occlusion culled. Good start: 128, 0.1, 64.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct OcclusionCulling {
    /// Width of the depth image in pixels, 32 to 512; the height follows the view.
    pub resolution: u32,
    /// Smallest occluder: bounding sphere diameter as a share of the screen height.
    pub min_size: f32,
    /// Most occluders drawn per frame, the largest on screen first (1 to 1024).
    pub max_occluders: u32,
}

/// Stores model textures block-compressed on the GPU (BC7, decision 0283): a quarter of the
/// memory and bandwidth of plain RGBA8, at a small loss of detail (mean error about one level
/// in 255 on photos and normal maps). Each texture is encoded once on first load and kept in
/// a bounded per-user disk cache. GPUs without BC formats, and textures whose size is not a
/// multiple of 4, stay uncompressed. Sprites, UI and fonts are never compressed.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct TextureCompression {
    /// Also compress normal maps (false keeps them exact, for smooth mirror-like surfaces).
    pub normal_maps: bool,
}

/// Draws the 3D world at `scale` times the output size and resizes it to the output
/// (decision 0081); UI stays at full resolution. Below 1 it trades sharpness for speed:
/// edge-preserving Catmull-Rom upscaling, `sharpness` 0 to 1 restores fine detail (0.3 is a
/// good start). Above 1 (up to 2) it supersamples for the cleanest edges at a GPU cost.
/// Range 0.5 to 2.0.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct RenderScale {
    pub scale: f32,
    pub sharpness: f32,
}

/// Foveated rendering for headsets (decision 0082): outside an inner ellipse, every other
/// 2x2 pixel block is not shaded and is filled in from its neighbours, which the eye does
/// not notice in a headset lens's blurry edge. `inner_radius` is the ellipse size as a share
/// of the half width and height (1.0 touches the edges; 0.6 to 0.8 for a headset). Meant for
/// stereo views; on a flat screen the edges look slightly soft.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Foveation {
    pub inner_radius: f32,
}

/// Smooth motion between ticks (decision 0410): the window and headset loops draw each frame
/// part of the way from the tick before to the latest tick, so motion is even on screens
/// faster or slower than the tick rate and in slow motion. Adds up to one tick of display
/// delay (16.7 ms at 60 ticks per second). Presentation only: what a tick computes and the
/// state hash do not change, and headless screenshots draw the exact tick.
///
/// - `on`: false draws the latest tick, as without the resource.
/// - `snap_distance`: an entity that moved farther than this in one tick (a teleport) is drawn
///   at its new place at once; 0 or less never snaps by distance. 5 suits most games.
///
/// New entities, entities that were off and entities whose `MotionSnap` changed are not
/// blended either.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FrameInterpolation {
    pub on: bool,
    pub snap_distance: f32,
}

/// Draws this entity at its latest place with no blend from the tick before, under
/// `FrameInterpolation` (decision 0410). Adding it, or adding 1 to `count`, snaps for one
/// tick: a script that moves something on purpose (respawn, portal) does
/// `self.set("MotionSnap", {count: (self.get("MotionSnap")?.count ?? 0) + 1})`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MotionSnap {
    pub count: u32,
}

/// Put on an entity to stop drawing it without removing it: its model, sprite, particles and
/// lights are skipped until the component is taken off again (decision 0320). Physics,
/// scripts and children are untouched; a child is hidden only if it has its own `Hidden`.
/// To switch an entity and its children off entirely, use `Inactive` (decision 0342).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Hidden;

/// Put on an entity with a `PointLight` or `SpotLight` to make that light cast shadows.
/// A spot light uses one shadow map, a point light six (one per cube face); at most 24
/// maps per frame, given to lights in entity id order (decision 0065). A model on the same
/// entity (a lantern around its light) does not block its own light.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct CastShadows {
    /// Size of each shadow map in texels (128 to 1024; 512 is a good default). All maps
    /// share the largest size asked for (24 maps of 1024 take 100 MB of GPU memory).
    pub resolution: u32,
    /// Edge blur in texels (0 = hard edges, 1 to 2 = soft).
    pub softness: f32,
}

/// Turns on environment lighting and reflections: surfaces are lit by, and shiny surfaces
/// reflect, a surrounding image (decision 0066). `image` is an equirectangular image (2:1,
/// relative to the scene file): a PNG, or a Radiance `.hdr` or OpenEXR `.exr` file whose
/// values above 1.0 keep real sun and sky brightness (decision 0091). Empty makes one from
/// `SkyLight` colors (or a default sky). Replaces `AmbientLight` and `SkyLight` ambient for
/// models. An image with a bright sun also lights surfaces through it: with a
/// `DirectionalLight` for the same sun, keep the image's sun small or lower `intensity`.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct Environment {
    pub image: String,
    /// Strength of the light and reflections from the environment.
    pub intensity: f32,
    /// Draw the environment behind everything instead of the camera's clear color.
    pub background: bool,
}

/// A box where shiny surfaces reflect a picture of the scene taken from the entity's position
/// instead of the environment alone: rooms, halls, a car park (decision 0092). The picture is
/// taken when the probe first appears and again when it moves or changes; objects that move
/// later are not in it (`RayTracing` reflections show those). Up to 16 probes (the lowest
/// entity ids); a point inside several blends them, the one it is deepest inside most
/// (decision 0400).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ReflectionProbe {
    /// Half size of the box in meters along x, y and z, centered on the entity. Reflections
    /// are corrected for the box's walls, so match it to the room.
    pub extent: Vec3,
    /// Size of each of the six captured faces in texels (32 to 512; 128 is a good default).
    pub resolution: u32,
}

/// Turns on ray-traced lighting on GPUs that support ray queries (decision 0093): exact
/// shadows from every light, and reflections of other objects on smooth surfaces. Elsewhere
/// the scene keeps its other looks (`Shadows`, `CastShadows`, `ReflectionProbe`,
/// `Environment`), so add those as the fallback. Skinned models are not in the ray-traced
/// scene yet.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct RayTracing {
    /// Ray-traced shadows for every directional, point and spot light, replacing shadow maps.
    pub shadows: bool,
    /// Ray-traced reflections of other objects on surfaces smoother than `max_roughness`.
    pub reflections: bool,
    /// Roughness (0 to 1) above which reflections fade back to the environment; 0.5 is a
    /// good default.
    pub max_roughness: f32,
    /// Size of the sun's disc in degrees for soft sun shadows (0 = hard; the real sun is 0.5).
    pub sun_size_degrees: f32,
}

/// Many copies of one model drawn from a module's own arrays (belt items, crowds,
/// particles), without one entity per copy. Built at render time by a [`BulkDrawHooks`]
/// function, so the simulation pays nothing for it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BulkDraw {
    /// Model asset, as in [`Model::asset`].
    pub asset: String,
    /// One material for every copy (`None` uses the model's own).
    pub material: Option<Material>,
    /// One affine transform per copy: the first three rows of the column-major world
    /// matrix, as `[x_axis.xyz, y_axis.xyz, z_axis.xyz, translation.xyz]`.
    pub transforms: Vec<[f32; 12]>,
    /// A game shader for every copy (decision 0181); `None` uses the standard shader.
    pub shader: Option<crate::shader::ShaderMaterial>,
    /// Joint palettes of a skinned game mesh (decision 0185): for copy `i`, entries
    /// `i * J .. (i + 1) * J` where `J` is the mesh's `joint_count()`, each the joint's
    /// current matrix in the mesh's model space times its inverse bind matrix, in the same
    /// 12-float layout as `transforms`. Empty, or for a rigid mesh: ignored (copies draw in
    /// the bind pose). Copies past the end of the list draw in the bind pose.
    pub palettes: Vec<[f32; 12]>,
    /// One value per copy that a game shader reads (decision 0402): copy `i` gets `values[i]`
    /// as `v.value` in its `vertex` function and `i.value` in `surface`; copies past the end
    /// read zero. What the four numbers mean is the game's (a colour, a glow, a state, an
    /// animation phase). Ignored without `shader`: the standard shader does not read it.
    pub values: Vec<[f32; 4]>,
    /// True: the copies cast no shadow (far stand-ins, decision 0448): they are left out of
    /// every shadow map, so they never change the shading of what is near the camera.
    pub no_shadows: bool,
}

/// What a bulk draw hook knows about the frame being drawn. Not simulation state.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BulkDrawContext {
    /// How far (0..1) the frame is between the last tick and the next, for smooth motion
    /// at display rate. Under `FrameInterpolation` (decision 0410) entities are drawn this far
    /// from the tick before to the latest tick; a hook that keeps its copies' previous places
    /// blends them the same way. Without it frames draw the latest tick and `alpha` is 1.
    pub alpha: f32,
    /// World position of the camera the frame is drawn from (the one named to the tool, else
    /// the first by scene id that draws into the window, decision 1002), or `None` without a camera. Lets a hook skip far copies,
    /// pick a level of detail or turn flat copies toward the viewer.
    pub eye: Option<[f32; 3]>,
    /// The direction that camera looks (unit length), when there is one.
    pub forward: Option<[f32; 3]>,
}

/// A function that adds bulk draws for the current world and frame.
pub type BulkDrawHook = fn(&bevy_ecs::world::World, &BulkDrawContext, &mut Vec<BulkDraw>);

/// Bulk draw hooks registered by modules in `Module::init`. Not simulation state: not in
/// the scene, the schema or the state hash.
#[derive(bevy_ecs::prelude::Resource, Default, Clone)]
pub struct BulkDrawHooks(pub Vec<BulkDrawHook>);

impl BulkDrawHooks {
    /// Adds `hook` to the world's hooks (once).
    pub fn add(world: &mut bevy_ecs::world::World, hook: BulkDrawHook) {
        let mut hooks = world.get_resource_or_insert_with(BulkDrawHooks::default);
        if !hooks.0.iter().any(|h| std::ptr::fn_addr_eq(*h, hook)) {
            hooks.0.push(hook);
        }
    }
}

/// One drawn copy of a crowd model (decision 0466): where it stands, which baked clip it plays
/// and how it is coloured. Presentation only: copies are drawn, never simulated or hashed.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct CrowdCopy {
    /// World position of the model's origin (its feet for most characters).
    pub position: Vec3,
    /// Turn about +Y in degrees; 0 faces the way the model faces in its file.
    pub yaw_degrees: f32,
    /// Size; 1 is the model's own.
    pub scale: f32,
    /// Clip, by its index in the bake (`anim_bake_crowd` lists them in order).
    pub clip: u32,
    /// Where the clip is at time zero, as a share of its length (0 to 1), so copies that play
    /// one clip do not move in step.
    pub phase: f32,
    /// Playback rate; 1 is normal speed.
    pub speed: f32,
    /// Multiplies the model's base colour (alpha is ignored: copies are opaque).
    pub tint: Color,
    /// A second clip that near copies blend in, by `blend` (0 to 1, 0 is none), at the same
    /// phase and speed. Mid and far copies play whichever of the two weighs more.
    pub blend_clip: u32,
    pub blend: f32,
    /// The way the copy stands (decision 0763): its model's +Y turns onto this direction by
    /// [`up_frame`], then `yaw_degrees` turns it about it. Zero (the default) is +Y. Set by
    /// crowd hooks on round worlds; not part of scene files.
    #[reflect(ignore)]
    pub up: Vec3,
    /// How this copy looks beside its tint (decision 0824), with its crowd's [`CrowdLooks`]
    /// saying what the values mean. Set by crowd hooks, like `up`; not part of scene files.
    /// The second colour multiplies the base colour of the parts `CrowdLooks::second_parts`
    /// names; its alpha is how strongly (0: not at all, the default).
    #[reflect(ignore)]
    pub second: Color,
    /// How much of the copy has faded away, 0 to 1 (0, the default: none; 1: gone); a fixed
    /// screen pattern drops that share of its pixels, as the mid level does when it gives way
    /// to cards. Zero is the plain value so copies built any way (a scene file, a hook) draw
    /// as before.
    #[reflect(ignore)]
    pub faded: f32,
    /// Patch `patch - 1` of `CrowdLooks::patches` laid over the base colour in place
    /// `CrowdLooks::places[patch_place]`; 0 (the default) lays none. Near and mid copies only.
    #[reflect(ignore)]
    pub patch: u32,
    #[reflect(ignore)]
    pub patch_place: u32,
    /// Bit `k` hides the parts named `CrowdLooks::hide_parts[k]`. Near and mid copies only.
    #[reflect(ignore)]
    pub hide: u32,
    /// The copy's body in the [`BodyTable`] (0: none, the default): with a bake that has a body
    /// section (`anim_bake_body`), near, mid and far mesh copies are shaped by it (decision
    /// 0832). Set by crowd hooks, like `up`.
    #[reflect(ignore)]
    pub body: u32,
    /// Steps the copy's legs by themselves (decision 0838), with a bake made with `gait`; the
    /// copy's clip then moves only the bones the walk leaves alone. `None` (the default) plays
    /// clips alone. Set by crowd hooks, like `up`.
    #[reflect(ignore)]
    pub walk: Option<CrowdWalk>,
}

impl CrowdCopy {
    /// How the ground that faces `normal` in the world rises along the copy's own X and Z, in
    /// metres a metre (decision 0838). Zero is level; steeper than 60 degrees counts as 60,
    /// since no leg stands on more.
    pub fn slope(&self, normal: Vec3) -> [f32; 2] {
        use crate::vmath::{cross, dot, len};
        let n = [normal.x, normal.y, normal.z];
        let l = len(n);
        if l.partial_cmp(&1e-12) != Some(std::cmp::Ordering::Greater) {
            return [0.0; 2];
        }
        let [fx, fz] = up_frame(self.up);
        let (x, y, z) = (dot(n, fx), dot(n, cross(fz, fx)).max(0.5 * l), dot(n, fz));
        let (sin, cos) = libm::sincosf(self.yaw_degrees.to_radians());
        [-(x * cos - z * sin) / y, -(x * sin + z * cos) / y]
    }

    /// The copy's transform, column-major: its yaw about its up, stood on that up, its scale,
    /// then its position, as the vertex stage places it.
    pub fn transform(&self) -> [f32; 16] {
        let [fx, fz] = up_frame(self.up);
        let up = crate::vmath::cross(fz, fx);
        let (sin, cos) = libm::sincosf(self.yaw_degrees.to_radians());
        let s = self.scale;
        let x = |i: usize| s * (fx[i] * cos - fz[i] * sin);
        let z = |i: usize| s * (fx[i] * sin + fz[i] * cos);
        let p = self.position;
        [
            x(0),
            x(1),
            x(2),
            0.0, //
            s * up[0],
            s * up[1],
            s * up[2],
            0.0, //
            z(0),
            z(1),
            z(2),
            0.0, //
            p.x,
            p.y,
            p.z,
            1.0,
        ]
    }
}

/// Where a crowd copy is in its stride (decision 0838), in its model's units; made by
/// [`crate::gait::GaitClock::walk`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CrowdWalk {
    /// Share of the stride done, 0 to 1.
    pub cycle: f32,
    /// Ground covered forward, and radians turned, in one stride.
    pub stride: f32,
    pub spin: f32,
    /// Froude number: picks how it steps, from standing to running.
    pub froude: f32,
    /// How much the front pair of legs plays the clip, 0 to 1, in place of stepping or swinging
    /// with the stride: 1 for a copy that holds something. They still go along with the body.
    pub arms: f32,
    /// Which way the ground under the copy faces, in the world; zero (the default) is flat, along
    /// the copy's `up`. Feet go onto that plane through the copy's position, so `up` stays free to
    /// lean the body. Steps and edges are not seen.
    pub ground: Vec3,
}

/// One body (package ANI-13, decision 0832): a byte per shape channel of the bake that draws
/// it, a bit per channel saying it is set (a clear bit is the channel's neutral value, so a
/// new body is the bake's own shape), and a stance (0 all legs carry, 65,535 only the back
/// pair), which the stepping packages read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Body {
    pub set: u32,
    pub channels: [u8; 32],
    pub stance: u16,
    /// Per leg of a bake made with `gait`, in its order (decision 0846): 0 whole, 1 to 99 a peg
    /// that long in percent of the whole leg, [`Self::GONE`] no leg. The others share its work.
    /// What the body shows there is its parts' matter.
    pub legs: [u8; 8],
}

impl Body {
    /// No leg there.
    pub const GONE: u8 = 255;

    /// The byte of [`Self::legs`] for a leg `length` of its whole self long: 1 whole, 0 gone.
    pub fn leg_byte(length: f32) -> u8 {
        if length >= 1.0 {
            0
        } else if length > 0.0 {
            (length * 100.0).round().clamp(1.0, 99.0) as u8
        } else {
            Self::GONE
        }
    }

    /// Sets [`Self::legs`] from lengths, 0 to 1 each; legs past the list are whole.
    pub fn set_legs(&mut self, lengths: &[f32]) -> std::result::Result<(), String> {
        if lengths.len() > self.legs.len() {
            return Err(format!("at most {} legs", self.legs.len()));
        }
        self.legs = [0; 8];
        for (b, &l) in self.legs.iter_mut().zip(lengths) {
            if !(0.0..=1.0).contains(&l) {
                return Err(format!("leg length {l} is outside 0 to 1"));
            }
            *b = Self::leg_byte(l);
        }
        Ok(())
    }
}

/// One part of a full character held off its body (decision 0840).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EasedPart {
    /// The place of the crowd's part library, and the layer there: 0 the body's own part, 1
    /// under it, 2 over it.
    pub place: String,
    pub layer: u32,
    /// Metres out of the body: along the part's normal, or along the limb for one that goes
    /// round it (a sleeve).
    pub lift: f32,
    /// Metres from there in the world: where a hand holds it.
    pub shift: Vec3,
    /// How strongly its edges shine, 0 to 1.
    pub mark: f32,
}

/// Parts of full characters ([`BodyCharacter`]) lifted off or marked, by the character's scene
/// id. Looks only: a runtime resource, never saved or hashed, that may change every frame and
/// shows on that frame. Parts a body does not show are left out.
#[derive(Resource, Debug, Clone, Default)]
pub struct EasedParts(std::collections::BTreeMap<u64, Vec<EasedPart>>);

impl EasedParts {
    /// Most parts of one body.
    pub const MAX: usize = 16;

    /// The parts of `entity` that are held off it now (none: all go back).
    pub fn set(&mut self, entity: u64, parts: Vec<EasedPart>) -> std::result::Result<(), String> {
        if parts.len() > Self::MAX {
            return Err(format!(
                "{} parts; a body holds at most {}",
                parts.len(),
                Self::MAX
            ));
        }
        for p in &parts {
            let size = [p.lift, p.shift.x, p.shift.y, p.shift.z];
            if p.layer > 2 || !(0.0..=1.0).contains(&p.mark) || size.iter().any(|v| !v.is_finite()) {
                return Err(format!(
                    "part `{}`: the layer is 0, 1 or 2, the mark 0 to 1 and the rest numbers",
                    p.place
                ));
            }
        }
        if parts.is_empty() {
            self.0.remove(&entity);
        } else {
            self.0.insert(entity, parts);
        }
        Ok(())
    }

    /// Those of `entity`.
    pub fn of(&self, entity: u64) -> &[EasedPart] {
        self.0.get(&entity).map_or(&[], Vec::as_slice)
    }
}

/// Every body by index (package ANI-13, decision 0832). Presentation, like the copies that
/// name them: a runtime resource, never saved in scenes and never in the state hash; a game
/// rebuilds it from its own numbers after a load. Index 0 is no body. The list is shared with
/// the renderer by reference count, and a write copies it only while a frame still holds the
/// previous one, so a frame always draws one consistent table.
#[derive(Resource, Debug, Clone, Default)]
pub struct BodyTable {
    bodies: std::sync::Arc<Vec<Body>>,
    /// Per body its variant byte per place of a part library (decision 0834): 0 the place's
    /// own piece of the body surface, `k` its `k`-th variant in name order. Empty: every place
    /// draws the surface.
    parts: std::sync::Arc<Vec<Vec<u8>>>,
    /// The same for the crowd's middle library (decision 0993); empty: the body draws at mid
    /// as its `parts` say.
    mid_parts: std::sync::Arc<Vec<Vec<u8>>>,
    version: u64,
}

impl BodyTable {
    /// Highest body index.
    pub const MAX: u32 = 65_535;

    /// Sets body `index` (1 to [`Self::MAX`]); the table grows to hold it.
    pub fn set(&mut self, index: u32, body: Body) -> std::result::Result<(), String> {
        if index == 0 || index > Self::MAX {
            return Err(format!("body index {index} is outside 1 to {}", Self::MAX));
        }
        let list = std::sync::Arc::make_mut(&mut self.bodies);
        if list.len() <= index as usize {
            list.resize(index as usize + 1, Body::default());
        }
        list[index as usize] = body;
        self.version += 1;
        Ok(())
    }

    /// Body `index`, when it was set.
    pub fn get(&self, index: u32) -> Option<&Body> {
        self.bodies.get(index as usize).filter(|_| index != 0)
    }

    /// Bodies held, index 0 included (unused).
    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bodies.len() <= 1 && self.parts.len() <= 1 && self.mid_parts.len() <= 1
    }

    /// Changes on every write: the renderer sends the table again when it differs.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The list, shared (no copy).
    pub fn shared(&self) -> std::sync::Arc<Vec<Body>> {
        std::sync::Arc::clone(&self.bodies)
    }

    /// Most places a body names a variant for (a part library's limit).
    pub const MAX_PLACES: usize = 512;

    /// Sets body `index`'s part bytes (1 to [`Self::MAX`]): a variant per place (0 the
    /// surface, 255 nothing), then a byte per place for each of the two worn layers (0 none),
    /// so at most three times [`Self::MAX_PLACES`] bytes (decision 0847). The body's shape is
    /// set apart with [`Self::set`].
    pub fn set_parts(&mut self, index: u32, variants: &[u8]) -> std::result::Result<(), String> {
        Self::set_row(&mut self.parts, index, variants)?;
        self.version += 1;
        Ok(())
    }

    /// Sets body `index`'s bytes over the places of its crowd's middle library
    /// ([`CrowdMidParts`], decision 0993), laid out as [`Self::set_parts`] lays them out. No
    /// bytes take the row away: the body then draws at mid from [`CrowdParts`]' library.
    pub fn set_mid_parts(&mut self, index: u32, variants: &[u8]) -> std::result::Result<(), String> {
        Self::set_row(&mut self.mid_parts, index, variants)?;
        self.version += 1;
        Ok(())
    }

    fn set_row(
        rows: &mut std::sync::Arc<Vec<Vec<u8>>>,
        index: u32,
        variants: &[u8],
    ) -> std::result::Result<(), String> {
        if index == 0 || index > Self::MAX {
            return Err(format!("body index {index} is outside 1 to {}", Self::MAX));
        }
        if variants.len() > 3 * Self::MAX_PLACES {
            return Err(format!(
                "{} bytes; a body names at most {} places on three layers",
                variants.len(),
                Self::MAX_PLACES
            ));
        }
        let list = std::sync::Arc::make_mut(rows);
        if list.len() <= index as usize {
            list.resize(index as usize + 1, Vec::new());
        }
        list[index as usize].clear();
        list[index as usize].extend_from_slice(variants);
        Ok(())
    }

    /// Body `index`'s variant bytes (empty when none were set).
    pub fn parts(&self, index: u32) -> &[u8] {
        self.parts.get(index as usize).map_or(&[], Vec::as_slice)
    }

    /// The variant lists, shared (no copy).
    pub fn shared_parts(&self) -> std::sync::Arc<Vec<Vec<u8>>> {
        std::sync::Arc::clone(&self.parts)
    }

    /// Body `index`'s bytes for the middle library (empty when none were set).
    pub fn mid_parts(&self, index: u32) -> &[u8] {
        self.mid_parts.get(index as usize).map_or(&[], Vec::as_slice)
    }

    /// The middle library's lists, shared (no copy).
    pub fn shared_mid_parts(&self) -> std::sync::Arc<Vec<Vec<u8>>> {
        std::sync::Arc::clone(&self.mid_parts)
    }
}

/// Put beside a [`CrowdDraw`] whose bake has a body (decision 0834): its near and mid copies
/// draw as the parts of `library` (a `*.parts` file made by `anim_bake_parts` for that bake,
/// relative to the scene), each place the variant its body names, all in a few draws. Far
/// copies keep the bake's model.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct CrowdParts {
    pub library: String,
}

/// One shape value of a [`BodyCharacter`]: a channel of its crowd's bake, by name.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct BodyShape {
    pub channel: String,
    /// In the channel's own unit (a scale, a turn in degrees); rounded to the byte a copy holds.
    pub value: f32,
}

/// Put on an entity with an `Animator` and a `Model` (the crowd's own model) to make it a body of
/// a crowd up close (decision 0839): its bones take the shape before stepping and inverse
/// kinematics, so legs, reaches and looks work on the stretched body, and it is drawn as a copy
/// of `crowd` is, with its parts, looks and shadows, by its own pose. Saved and hashed: the shape
/// moves the legs, so it is the character's own and never read from the [`BodyTable`].
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct BodyCharacter {
    /// The entity with the [`CrowdDraw`] it belongs to, whose bake was made with `channels`.
    pub crowd: crate::builtin::SceneRef,
    /// Channels that are not at their neutral value.
    pub shape: Vec<BodyShape>,
    /// 0 all legs carry, 1 only the back pair: read in place of `AnimGait::stance`, and to choose
    /// between a clip's stances (`walk@0`, `walk@1`).
    pub stance: f32,
    /// Index in the [`BodyTable`] of the body whose parts it wears (0: none). Looks only.
    pub body: u32,
    /// As the same fields of a [`CrowdCopy`].
    pub tint: Color,
    pub second: Color,
    pub patch: u32,
    pub patch_place: u32,
    pub hide: u32,
}

impl Default for BodyCharacter {
    fn default() -> Self {
        let plain = CrowdCopy::default();
        Self {
            crowd: crate::builtin::SceneRef(0),
            shape: Vec::new(),
            stance: 0.0,
            body: 0,
            tint: plain.tint,
            second: plain.second,
            patch: 0,
            patch_place: 0,
            hide: 0,
        }
    }
}

/// Put beside [`CrowdParts`] (decision 0993): copies between `near` and `mid` draw from this
/// library instead, made for the same bake with fewer, larger places (a whole limb), so they
/// cost fewer instances; its pieces draw as given, small ones too. Each body names its variants there in a row of its own
/// ([`BodyTable::set_mid_parts`]); a body with parts and no such row draws as without this
/// component. A limb a body ends stays ended.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct CrowdMidParts {
    pub library: String,
}

/// The second colour a copy has when it has none: white at strength 0.
pub const NO_SECOND_COLOR: Color = Color {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 0.0,
};

/// The turn that stands a crowd copy on `up` (decision 0763): where the model's +X and +Z go
/// (its +Y goes to `up` normalized). It is the shortest turn from +Y, so +Y itself (and a zero
/// `up`) changes nothing; straight down it is a half turn about +X. A hook turns a walking
/// direction `v` into `yaw_degrees` as `atan2(v . x, v . z)`. `crowd.wgsl` turns the same way.
pub fn up_frame(up: Vec3) -> [[f32; 3]; 2] {
    let len = (up.x * up.x + up.y * up.y + up.z * up.z).sqrt();
    // NaN fails the comparison too, so a broken up stands on +Y.
    if len.partial_cmp(&1e-12) != Some(std::cmp::Ordering::Greater) {
        return [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let (x, y, z) = (up.x / len, up.y / len, up.z / len);
    if 1.0 + y < 1e-6 {
        return [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0]];
    }
    let k = 1.0 / (1.0 + y);
    [
        [1.0 - k * x * x, -x, -k * x * z],
        [-k * x * z, -z, 1.0 - k * z * z],
    ]
}

impl Default for CrowdCopy {
    fn default() -> Self {
        Self {
            position: Vec3::default(),
            yaw_degrees: 0.0,
            scale: 1.0,
            clip: 0,
            phase: 0.0,
            speed: 1.0,
            tint: Color::default(),
            blend_clip: 0,
            blend: 0.0,
            up: Vec3::default(),
            second: NO_SECOND_COLOR,
            faded: 0.0,
            patch: 0,
            patch_place: 0,
            hide: 0,
            body: 0,
            walk: None,
        }
    }
}

/// Many copies of one skinned model drawn from a crowd bake (decision 0466): the vertex stage
/// reads each copy's pose from the bake's pose image, so the CPU skins nothing. By distance from
/// the camera, copies nearer than `near` blend two clips on the full mesh, copies nearer than
/// `mid` play one clip on the mid mesh, and the rest are image cards (decision 0469; the far
/// mesh with [`CrowdFarMesh`] or when the bake's atlas does not fit). The copies are `copies` plus those that game code or a crowd
/// module adds for this entity through [`CrowdDrawHooks`]. Presentation only: what it draws
/// never enters the state hash, and no system reads it.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct CrowdDraw {
    /// Bake file made by `anim_bake_crowd`, relative to the scene file. It names its model.
    pub bake: String,
    /// Metres from the camera within which copies blend two clips on the full mesh.
    pub near: f32,
    /// Metres from the camera within which copies use the mid mesh; past it, image cards.
    pub mid: f32,
    /// Metres from the camera past which copies are not drawn (0: no limit).
    pub far: f32,
    /// Near and mid copies cast shadows (far ones never do).
    pub shadows: bool,
    /// Copies written in the scene; keep this short and add large crowds from code.
    pub copies: Vec<CrowdCopy>,
}

impl Default for CrowdDraw {
    fn default() -> Self {
        Self {
            bake: String::new(),
            near: 12.0,
            mid: 40.0,
            far: 0.0,
            shadows: false,
            copies: Vec::new(),
        }
    }
}

/// Put beside a [`CrowdDraw`] to draw its far copies with the far mesh instead of image cards
/// (decision 0469). Without it, copies past `mid` are two-triangle cards from an atlas the
/// renderer draws from the bake, cross-faded with the mid mesh just past `mid`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CrowdFarMesh;

/// Put beside a [`CrowdDraw`] whose bake was made with `gait` (decision 0838): its navigation
/// rows step their own legs, at the length and stance of each one's body, and play their idle
/// clip on the rest. Copies that game code adds do the same with `CrowdCopy::walk`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CrowdGait {
    /// How much the front legs of an upright body, its arms, follow the clip, 0 (they swing with
    /// the stride) to 1. Less the more the front legs carry; `set_row_walk` overrides it by row.
    pub arms: f32,
}

/// Put beside a [`CrowdDraw`] to say what its copies' look values mean (decision 0824): which
/// of the model's parts (glTF node names) take a copy's second colour, the parts each bit of a
/// copy's hide mask hides, and the patches a copy may wear. Without it, a copy draws only its
/// fade; its second colour, patch and hide mask are ignored.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct CrowdLooks {
    /// Parts whose base colour a copy's second colour multiplies. Far image cards keep it.
    pub second_parts: Vec<String>,
    /// Up to 32 part names: bit `k` of a copy's `hide` hides the parts named here at `k`.
    pub hide_parts: Vec<String>,
    /// An image, relative to the scene file, of `patch_count` square patches side by side;
    /// empty for none.
    pub patches: String,
    pub patch_count: u32,
    /// Up to 16 places a patch may go, as rectangles of the model's texture coordinates.
    pub places: Vec<CrowdPatchPlace>,
}

/// A rectangle of a model's texture coordinates (decision 0824): `u`, `v` its corner with the
/// smaller numbers, `width` and `height` its size.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CrowdPatchPlace {
    pub u: f32,
    pub v: f32,
    pub width: f32,
    pub height: f32,
}

/// Most names in [`CrowdLooks::hide_parts`] (bits of a copy's `hide`).
pub const CROWD_HIDE_PARTS: usize = 32;
/// Most places in [`CrowdLooks::places`].
pub const CROWD_PATCH_PLACES: usize = 16;

/// Copies a [`CrowdDrawHook`] adds to the `CrowdDraw` of the entity with scene id `entity`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CrowdCopies {
    pub entity: u64,
    pub copies: Vec<CrowdCopy>,
}

/// A function that adds crowd copies for the current world and frame (decision 0466).
pub type CrowdDrawHook = fn(&bevy_ecs::world::World, &BulkDrawContext, &mut Vec<CrowdCopies>);

/// Crowd draw hooks registered by modules or game code. Not simulation state: not in the scene,
/// the schema or the state hash.
#[derive(bevy_ecs::prelude::Resource, Default, Clone)]
pub struct CrowdDrawHooks(pub Vec<CrowdDrawHook>);

impl CrowdDrawHooks {
    /// Adds `hook` to the world's hooks (once).
    pub fn add(world: &mut bevy_ecs::world::World, hook: CrowdDrawHook) {
        let mut hooks = world.get_resource_or_insert_with(CrowdDrawHooks::default);
        if !hooks.0.iter().any(|h| std::ptr::fn_addr_eq(*h, hook)) {
            hooks.0.push(hook);
        }
    }
}

/// One corner of a world-space quad drawn by a [`QuadDrawHook`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadVertex {
    /// World position.
    pub position: [f32; 3],
    pub uv: [f32; 2],
    /// Linear RGBA.
    pub color: [f32; 4],
}

/// Quads in world space that share one texture, four vertices per quad in counter-clockwise
/// order seen from the front (the back is not drawn). The red channel of the texture is a
/// signed distance field (0.5 on the edge): the result stays crisp at any size and distance,
/// so a solid area is a texel that holds 1.0. Alpha blended, depth tested, no depth write,
/// drawn in list order after the sprites and before the screen UI. Used for text and panels
/// placed in the 3D world.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldQuads {
    /// Image name as for [`Sprite::image`], or `generated:<key>` for an image a module made.
    pub image: String,
    pub vertices: Vec<QuadVertex>,
}

/// Camera information given to a [`QuadDrawHook`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadContext {
    pub alpha: f32,
    /// World position of the camera the frame is drawn from (as
    /// [`BulkDrawContext::eye`]; zero without one), for sorting and range checks.
    pub eye: [f32; 3],
}

/// A function that adds world-space quads for the current world.
pub type QuadDrawHook = fn(&bevy_ecs::world::World, &QuadContext, &mut Vec<WorldQuads>);

/// Quad draw hooks registered by modules in `Module::init`. Not simulation state.
#[derive(bevy_ecs::prelude::Resource, Default, Clone)]
pub struct QuadDrawHooks(pub Vec<QuadDrawHook>);

impl QuadDrawHooks {
    /// Adds `hook` to the world's hooks (once).
    pub fn add(world: &mut bevy_ecs::world::World, hook: QuadDrawHook) {
        let mut hooks = world.get_resource_or_insert_with(QuadDrawHooks::default);
        if !hooks.0.iter().any(|h| std::ptr::fn_addr_eq(*h, hook)) {
            hooks.0.push(hook);
        }
    }
}

/// Sprites a module draws from its own data instead of one entity each (tile maps, decision
/// 0441): quads in world space that share one image, drawn in the sprite pass with the same
/// blending and depth rules as [`Sprite`]. Batches and sprites draw in order of `layer`, then
/// `order` (a scene id), sprites before batches on a tie; a batch whose `bounds` are outside
/// every view is skipped. Built by a [`SpriteDrawHook`] at render time: not simulation state.
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteBatch {
    /// Image name as for [`Sprite::image`].
    pub image: String,
    pub layer: i32,
    /// Draw order inside a layer; normally the scene id of the entity that owns the batch.
    pub order: u64,
    /// World-space box around every vertex (minimum, maximum), for culling.
    pub bounds: [[f32; 3]; 2],
    /// Added to every vertex and to `bounds` when the frame is drawn (parallax, decision
    /// 0446), so the shared `vertices` are never copied. `[0.0; 3]` for none.
    pub offset: [f32; 3],
    /// Four corners per quad, counter-clockwise seen from the front, `uv` in 0..1 of the
    /// image. Shared (`Arc`) so a module can keep built batches and hand them to every
    /// frame without copying the vertices.
    pub vertices: std::sync::Arc<[QuadVertex]>,
}

/// A function that adds sprite batches for the current world (decision 0441).
pub type SpriteDrawHook = fn(&bevy_ecs::world::World, &QuadContext, &mut Vec<SpriteBatch>);

/// Sprite batch hooks registered by modules in `Module::init`. Not simulation state.
#[derive(bevy_ecs::prelude::Resource, Default, Clone)]
pub struct SpriteDrawHooks(pub Vec<SpriteDrawHook>);

impl SpriteDrawHooks {
    /// Adds `hook` to the world's hooks (once).
    pub fn add(world: &mut bevy_ecs::world::World, hook: SpriteDrawHook) {
        let mut hooks = world.get_resource_or_insert_with(SpriteDrawHooks::default);
        if !hooks.0.iter().any(|h| std::ptr::fn_addr_eq(*h, hook)) {
            hooks.0.push(hook);
        }
    }
}

/// Animated node matrices of a `Model`: one model-space, column-major matrix per glTF node,
/// plus morph target weights per node. Written by the animation module every tick and read
/// by the renderer. Derived data: not saved in scenes and not part of the state hash (it
/// follows from the `Animator` component, which is).
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct Pose {
    pub nodes: Vec<[f32; 16]>,
    /// Morph target (blend shape) weights per node; empty for nodes without morph targets.
    pub morph_weights: Vec<Vec<f32>>,
}

/// Holds a `Dynamic` physics body to its `Transform`, as a `Kinematic` one is moved, until the
/// component goes away; then gravity, contacts and joints move it again from where it is, at
/// the speed it had (decision 0461). Ragdolls use it: their bodies follow the animation while
/// it is on and fall when it is taken off. Defined here so modules other than physics can add
/// it; the physics module registers it. No effect on other bodies.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct KinematicHold {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_frame_is_the_shortest_turn_onto_up() {
        // +Y and no length change nothing: flat crowds draw as before.
        let id = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        assert_eq!(up_frame(Vec3::new(0.0, 1.0, 0.0)), id);
        assert_eq!(up_frame(Vec3::default()), id);
        assert_eq!(up_frame(Vec3::new(f32::NAN, 0.0, 0.0)), id);
        // Straight down: a half turn about +X.
        assert_eq!(
            up_frame(Vec3::new(0.0, -2.0, 0.0)),
            [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0]]
        );
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        for up in [
            [0.6, 0.8, 0.0],
            [0.3, -0.5, 0.81],
            [-0.9, 0.1, -0.42],
            [0.0, 0.0, 1.0],
        ] {
            let n = dot(up, up).sqrt();
            let u = [up[0] / n, up[1] / n, up[2] / n];
            let [x, z] = up_frame(Vec3::new(up[0], up[1], up[2]));
            // A turn: x, up and z are unit, square to each other and right-handed (z cross x = up).
            for (a, b) in [(x, x), (z, z)] {
                assert!((dot(a, b) - 1.0).abs() < 1e-5);
            }
            for (a, b) in [(x, u), (z, u), (x, z)] {
                assert!(dot(a, b).abs() < 1e-5, "{up:?}");
            }
            let zx = [
                z[1] * x[2] - z[2] * x[1],
                z[2] * x[0] - z[0] * x[2],
                z[0] * x[1] - z[1] * x[0],
            ];
            assert!(dot(zx, u) > 0.9999, "{up:?}");
            // Shortest: the axis of the turn lies in the level plane, so x keeps no +Z part
            // when up leans only toward +X, and z none of +X.
            if up[2] == 0.0 {
                assert!(x[2].abs() < 1e-6 && z[0].abs() < 1e-6, "{up:?}");
            }
        }
    }
}

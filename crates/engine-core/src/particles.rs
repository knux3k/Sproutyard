//! Optional parts of a [`ParticleEmitter`] (REN-13, decisions 0403, 0404, 0406, 0407).
//!
//! Each is a component of its own beside the emitter, so a scene without one draws and
//! hashes as before. Particles stay stateless (decision 0282): every part below changes the
//! closed formula the vertex shader evaluates from game time, never stored state.
//!
//! View-only emitters and lights (decision 0407) come from [`ParticleDrawHooks`] and
//! [`LightDrawHooks`]: a module adds them for one frame, and they are in neither the scene,
//! a snapshot nor the state hash.

use crate::spatial::{Color, ParticleEmitter, QuadContext, Vec3};
use bevy_ecs::prelude::{Component, Resource};
use bevy_reflect::Reflect;

/// Most keys in one curve of [`ParticleCurves`].
pub const MAX_CURVE_KEYS: usize = 8;
/// Most segments of one [`ParticleTrail`].
pub const MAX_TRAIL_SEGMENTS: u32 = 32;
/// Most bursts of one [`ParticleBursts`] drawn in a frame (the newest win).
pub const MAX_BURSTS: usize = 32;

/// What a particle starts in. Without it particles start in a ball of the emitter's
/// `radius`. Directions stay the emitter's cone (`spread_degrees` around +Y), except on a
/// `Sphere`, where the cone is around the outward normal.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleShape {
    pub kind: ParticleShapeKind,
    /// `Ball` and `Sphere`: `x` is the radius. `Box`: half the size on each axis. `Ring`:
    /// `x` is the radius, `y` the thickness across the ring. In the entity's own axes.
    pub size: Vec3,
    /// `Box` only: particles are kept in the box by wrapping round its faces, and the field
    /// stays still in the world while the box moves (rain or snow round a moving viewer).
    /// They fade out near the faces, so none pops.
    pub wrap: bool,
}

/// The kinds of [`ParticleShape`].
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParticleShapeKind {
    /// Anywhere inside a ball.
    #[default]
    Ball,
    /// On the surface of a sphere, leaving outward.
    Sphere,
    /// Anywhere inside a box.
    Box,
    /// On a circle in the entity's XZ plane.
    Ring,
}

/// How particles move besides their start speed.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleMotion {
    /// Slowing per second (0 = none; 2 loses most of the start speed in a second). Gravity
    /// then gives a top speed of `gravity / drag`.
    pub drag: f32,
    /// Size of the slow wander each particle adds, in meters (0 = none).
    pub noise: f32,
    /// Wanders per second, roughly (0.5 is a slow drift, 3 a flutter).
    pub noise_frequency: f32,
    /// `true`: the emitter's `gravity` pulls along the entity's own -Y instead of the
    /// world's -Y, so "down" follows the entity on a round world.
    pub gravity_along_emitter: bool,
}

/// A random size for each particle: its size is multiplied by a number between `min` and
/// `max`, chosen once per particle.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleSizeRange {
    pub min: f32,
    pub max: f32,
}

/// Colour and size over a particle's life, replacing the emitter's start and end values.
/// An empty list keeps the emitter's own. At most [`MAX_CURVE_KEYS`] keys each; keys are
/// sorted by `at`, and a life before the first or after the last key holds that key.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct ParticleCurves {
    pub colors: Vec<ParticleColorKey>,
    pub sizes: Vec<ParticleSizeKey>,
}

/// One key of a colour curve.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleColorKey {
    /// Share of the life, 0 (birth) to 1 (death).
    pub at: f32,
    /// Linear colour and opacity; above 1 glows with `Bloom`.
    pub color: Color,
}

/// One key of a size curve.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleSizeKey {
    /// Share of the life, 0 (birth) to 1 (death).
    pub at: f32,
    /// Size in meters.
    pub size: f32,
}

/// Particles drawn as streaks along the way they move (rain, sparks): a particle is as long
/// as its size plus the distance it moves in `seconds`. Ignored with a [`ParticleTrail`].
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleStretch {
    pub seconds: f32,
}

/// Each particle draws a ribbon along the path it took over the last `seconds`, in
/// `segments` pieces (1 to [`MAX_TRAIL_SEGMENTS`]). The path is worked out from the same
/// formula, so a trail costs vertices, not state. The ribbon narrows to `end_width` times
/// the particle's size and fades out at its tail.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleTrail {
    pub seconds: f32,
    pub segments: u32,
    pub end_width: f32,
}

/// The image is a sheet of `columns` by `rows` frames, read left to right and top to
/// bottom. `fps` above 0 plays them at that speed; 0 plays the sheet once over each life.
/// `random_start` starts each particle at a random frame.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleFrames {
    pub columns: u32,
    pub rows: u32,
    pub fps: f32,
    pub random_start: bool,
}

/// Particles started all at once at chosen ticks, besides (or instead of) the emitter's
/// `rate`: a splash, a spark, a puff. Each burst uses the emitter's shape, speed and look.
/// A burst ends when its particles die; remove old bursts when convenient (only the newest
/// [`MAX_BURSTS`] are drawn).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct ParticleBursts {
    pub bursts: Vec<ParticleBurst>,
}

/// One burst of [`ParticleBursts`].
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleBurst {
    /// Simulation tick it starts at: the value of `SimClock.tick` that a system reads while
    /// that tick runs, so "now" is the current tick (`engine.tick` in a script that never
    /// pauses: game time stops during a pause, the tick counter does not).
    pub tick: u64,
    /// Particles it starts.
    pub count: u32,
    /// Where it starts, from the entity, in the entity's own axes (meters).
    pub offset: Vec3,
}

/// Draws only a share of the particles (0 to 1). Each particle is kept or skipped by a hash
/// of its number, so changing `share` adds or removes particles without moving the ones
/// already in the air: weather that thickens, an effect a quality setting thins. Skipped
/// particles still cost their slot in the vertex stage, so keep `rate` near the most needed.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleDensity {
    pub share: f32,
}

/// Lights the particles by the scene's lights: the sun, the ambient or sky light and the
/// point and spot lights, as seen at the emitter (one light value per emitter per frame).
/// `amount` 0 is unlit (the default look), 1 fully lit. For smoke and dust; leave glowing
/// effects unlit.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleLit {
    pub amount: f32,
}

/// Soft particles (REN-13, decision 0403): each particle fades out over the last `distance`
/// meters before it meets a surface behind it, so smoke, dust and fog cards no longer cut a
/// hard line where they cross the ground or a wall. Reads the scene's depth, which a frame
/// with a soft emitter copies once per view (about the cost of a depth-only pass of the
/// opaque models). Without it particles draw exactly as before.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ParticleSoft {
    pub distance: f32,
}

/// Every optional part of one emitter, as the renderer reads them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParticleParts {
    pub shape: Option<ParticleShape>,
    pub motion: Option<ParticleMotion>,
    pub size_range: Option<ParticleSizeRange>,
    pub curves: Option<ParticleCurves>,
    pub stretch: Option<ParticleStretch>,
    pub trail: Option<ParticleTrail>,
    pub frames: Option<ParticleFrames>,
    pub bursts: Option<ParticleBursts>,
    pub density: Option<ParticleDensity>,
    pub lit: Option<ParticleLit>,
    pub soft: Option<ParticleSoft>,
}

impl ParticleParts {
    /// The parts on entity `e`.
    pub fn of(world: &bevy_ecs::world::World, e: bevy_ecs::entity::Entity) -> Self {
        Self {
            shape: world.get::<ParticleShape>(e).copied(),
            motion: world.get::<ParticleMotion>(e).copied(),
            size_range: world.get::<ParticleSizeRange>(e).copied(),
            // Cloned: the frame outlives this borrow of the world.
            curves: world.get::<ParticleCurves>(e).cloned(),
            stretch: world.get::<ParticleStretch>(e).copied(),
            trail: world.get::<ParticleTrail>(e).copied(),
            frames: world.get::<ParticleFrames>(e).copied(),
            bursts: world.get::<ParticleBursts>(e).cloned(),
            density: world.get::<ParticleDensity>(e).copied(),
            lit: world.get::<ParticleLit>(e).copied(),
            soft: world.get::<ParticleSoft>(e).copied(),
        }
    }
}

/// An emitter a module draws for one frame (decision 0407): not an entity, so not in the
/// scene, a snapshot or the state hash.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewParticles {
    /// World matrix (column-major), as an entity's placement would give.
    pub world: [[f32; 4]; 4],
    pub emitter: ParticleEmitter,
    pub parts: ParticleParts,
}

/// A function that adds view-only emitters for the current world and frame.
pub type ParticleDrawHook = fn(&bevy_ecs::world::World, &QuadContext, &mut Vec<ViewParticles>);

/// Particle hooks registered by modules in `Module::init`. Not simulation state: not in the
/// scene, the schema or the state hash.
#[derive(Resource, Default, Clone)]
pub struct ParticleDrawHooks(pub Vec<ParticleDrawHook>);

impl ParticleDrawHooks {
    /// Adds `hook` to the world's hooks (once).
    pub fn add(world: &mut bevy_ecs::world::World, hook: ParticleDrawHook) {
        let mut hooks = world.get_resource_or_insert_with(ParticleDrawHooks::default);
        if !hooks.0.iter().any(|h| std::ptr::fn_addr_eq(*h, hook)) {
            hooks.0.push(hook);
        }
    }
}

/// A point light (`spot` is `None`) or a spot light a module draws for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewLight {
    pub position: [f32; 3],
    /// Linear colour times intensity, as `PointLight.color * intensity`.
    pub radiance: [f32; 3],
    /// Meters at which the light reaches zero.
    pub range: f32,
    pub spot: Option<ViewSpot>,
}

/// The cone of a spot [`ViewLight`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewSpot {
    /// Direction the light travels.
    pub direction: [f32; 3],
    pub inner_angle_degrees: f32,
    pub outer_angle_degrees: f32,
}

/// A function that adds view-only lights for the current world and frame.
pub type LightDrawHook = fn(&bevy_ecs::world::World, &QuadContext, &mut Vec<ViewLight>);

/// Light hooks registered by modules in `Module::init` (decision 0407). Not simulation
/// state. Their lights come after the scene's point and spot lights and cast no shadow.
#[derive(Resource, Default, Clone)]
pub struct LightDrawHooks(pub Vec<LightDrawHook>);

impl LightDrawHooks {
    /// Adds `hook` to the world's hooks (once).
    pub fn add(world: &mut bevy_ecs::world::World, hook: LightDrawHook) {
        let mut hooks = world.get_resource_or_insert_with(LightDrawHooks::default);
        if !hooks.0.iter().any(|h| std::ptr::fn_addr_eq(*h, hook)) {
            hooks.0.push(hook);
        }
    }
}

fn finite(name: &str, field: &str, v: f32) -> Result<(), String> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(format!("`{name}.{field}` must be a number, got {v}"))
    }
}

/// Load-time checks: refuses values the shader cannot use and puts curve keys in order.
pub fn check_curves(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(c) = value.downcast_mut::<ParticleCurves>() else {
        return Err("a value of another type was given for `ParticleCurves`".to_string());
    };
    if c.colors.len() > MAX_CURVE_KEYS || c.sizes.len() > MAX_CURVE_KEYS {
        return Err(format!(
            "`ParticleCurves` takes at most {MAX_CURVE_KEYS} colour keys and {MAX_CURVE_KEYS} size keys, got {} and {}",
            c.colors.len(),
            c.sizes.len()
        ));
    }
    for k in &c.colors {
        finite("ParticleCurves", "colors.at", k.at)?;
    }
    for k in &c.sizes {
        finite("ParticleCurves", "sizes.at", k.at)?;
        finite("ParticleCurves", "sizes.size", k.size)?;
    }
    c.colors.sort_by(|a, b| a.at.total_cmp(&b.at));
    c.sizes.sort_by(|a, b| a.at.total_cmp(&b.at));
    Ok(())
}

/// Load-time check of [`ParticleTrail`].
pub fn check_trail(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(t) = value.downcast_mut::<ParticleTrail>() else {
        return Err("a value of another type was given for `ParticleTrail`".to_string());
    };
    if !(1..=MAX_TRAIL_SEGMENTS).contains(&t.segments) {
        return Err(format!(
            "`ParticleTrail.segments` must be 1 to {MAX_TRAIL_SEGMENTS}, got {}",
            t.segments
        ));
    }
    finite("ParticleTrail", "seconds", t.seconds)?;
    finite("ParticleTrail", "end_width", t.end_width)
}

/// Load-time check of [`ParticleFrames`].
pub fn check_frames(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(f) = value.downcast_mut::<ParticleFrames>() else {
        return Err("a value of another type was given for `ParticleFrames`".to_string());
    };
    if f.columns == 0 || f.rows == 0 || f.columns.saturating_mul(f.rows) > 4096 {
        return Err(format!(
            "`ParticleFrames` needs 1 to 4096 frames (columns times rows), got {} by {}",
            f.columns, f.rows
        ));
    }
    finite("ParticleFrames", "fps", f.fps)
}

/// Load-time check of [`ParticleSoft`]: a distance the shader can divide by.
pub fn check_soft(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(s) = value.downcast_mut::<ParticleSoft>() else {
        return Err("a value of another type was given for `ParticleSoft`".to_string());
    };
    if !(s.distance.is_finite() && s.distance > 0.0) {
        return Err(format!(
            "`ParticleSoft.distance` must be a number of meters above 0, got {}",
            s.distance
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_are_sorted_and_capped() {
        let key = |at| ParticleSizeKey { at, size: 1.0 };
        let mut c = ParticleCurves {
            colors: Vec::new(),
            sizes: vec![key(0.9), key(0.1), key(0.5)],
        };
        check_curves(&mut c).unwrap();
        let ats: Vec<f32> = c.sizes.iter().map(|k| k.at).collect();
        assert_eq!(ats, [0.1, 0.5, 0.9]);
        c.sizes = (0..9).map(|i| key(i as f32)).collect();
        assert!(check_curves(&mut c).is_err());
    }

    #[test]
    fn trails_and_frames_are_bounded() {
        let mut t = ParticleTrail {
            seconds: 0.2,
            segments: 0,
            end_width: 0.0,
        };
        assert!(check_trail(&mut t).is_err());
        t.segments = 8;
        assert!(check_trail(&mut t).is_ok());
        let mut f = ParticleFrames {
            columns: 4,
            rows: 0,
            fps: 0.0,
            random_start: false,
        };
        assert!(check_frames(&mut f).is_err());
        let mut s = ParticleSoft { distance: 0.0 };
        assert!(check_soft(&mut s).is_err());
        s.distance = f32::NAN;
        assert!(check_soft(&mut s).is_err());
        s.distance = 0.5;
        assert!(check_soft(&mut s).is_ok());
    }
}

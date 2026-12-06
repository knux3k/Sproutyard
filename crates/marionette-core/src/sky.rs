//! Sky and time of day (REN-8, decisions 0393 and 0394).
//!
//! - [`Sky`] is presentation: the renderer draws it as the background and, with an
//!   `Environment` whose image is empty, lights and reflects with it. No system reads it.
//! - [`TimeOfDay`] is simulation state: [`advance`] moves its clock each tick and turns the
//!   first `DirectionalLight` (lowest scene id) to follow the sun, then the moon.
//!
//! Without either resource nothing here runs or writes, so a scene hashes and draws as before.
//! Per-tick math is `libm` (ARCHITECTURE.md, "Determinism"), so every machine gets the same
//! bits; the renderer calls the same [`sun_direction`] to place the sun in the sky.

use crate::active::Off;
use crate::builtin::FixedStep;
use crate::module::Stage;
use crate::scene::SceneId;
use crate::spatial::{Color, DirectionalLight, Vec3};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// How a [`Sky`] is drawn.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SkyKind {
    /// `zenith` overhead, `horizon` at the horizon, `ground` below; darker when the sun is
    /// down.
    #[default]
    Gradient,
    /// Air that scatters the sun's light: blue overhead, pale at the horizon, orange and red
    /// when the sun is low, dark with stars at night. `haze` thickens it.
    Atmosphere,
    /// The game's own WGSL function `sky` in the file or stored shader named by `shader`.
    Shader,
}

/// Draws a sky behind everything (REN-8, decision 0393), in place of the camera's clear
/// colour. The sun is the first `DirectionalLight` (lowest entity id), or the sun of
/// `TimeOfDay` when the scene has one. With `Environment { image: "" }` the sky also lights
/// and reflects on surfaces, and that light follows the sun as it moves (decision 0394).
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct Sky {
    pub kind: SkyKind,
    /// Colour straight up (`Gradient`; also the environment light of a `Shader` sky).
    pub zenith: Color,
    /// Colour at the horizon (`Gradient`, `Shader` environment light).
    pub horizon: Color,
    /// Colour of the ground below the horizon (every kind).
    pub ground: Color,
    /// `Atmosphere`: 0 is clear mountain air, 1 a hazy summer day.
    pub haze: f32,
    /// Size of the sun's disc in degrees (the real sun is 0.53; 0 hides it).
    pub sun_size_degrees: f32,
    /// Brightness of the stars at night (0 none, 1 normal).
    pub stars: f32,
    /// `Shader`: a `.wgsl` file relative to the scene, or a name stored in `GameShaders`.
    pub shader: String,
    /// Brightness of the whole sky, background and environment light alike.
    pub intensity: f32,
}

/// A clock that turns the sun (REN-8, decision 0393). Each tick adds
/// `24 * dt / day_length_seconds` to `hours` (wrapping at 24) and points the first
/// `DirectionalLight` (lowest entity id) along the sun of an equinox day at `latitude`:
/// rising due east at 6, highest at 12, setting due west at 18. The light's colour follows
/// the air the sunlight crosses (white at noon, orange when low); below the horizon the same
/// light becomes a dim blue moon opposite the sun. Its `illuminance` is left as set: the
/// brightness at noon. Stopped while the game is paused.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct TimeOfDay {
    /// Hour of the day, 0 to 24 (12.5 is half past noon).
    pub hours: f32,
    /// Real seconds one whole day takes; 0 stops the clock.
    pub day_length_seconds: f32,
    /// Degrees north (positive) or south of the equator, -90 to 90.
    pub latitude: f32,
}

/// Refuses a `Sky` with numbers that are not finite, out of range, or a `Shader` sky
/// without a shader.
pub fn check_sky(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(s) = value.downcast_mut::<Sky>() else {
        return Err("a value of another type was given for `Sky`".to_string());
    };
    for (name, c) in [("zenith", s.zenith), ("horizon", s.horizon), ("ground", s.ground)] {
        if ![c.r, c.g, c.b].iter().all(|v| v.is_finite() && *v >= 0.0) {
            return Err(format!("{name} needs finite color values of 0 or more"));
        }
    }
    if !(s.haze.is_finite() && (0.0..=1.0).contains(&s.haze)) {
        return Err(format!("haze is {}; give 0 (clear) to 1 (hazy)", s.haze));
    }
    if !(s.sun_size_degrees.is_finite() && (0.0..=20.0).contains(&s.sun_size_degrees)) {
        return Err(format!(
            "sun_size_degrees is {}; give 0 to 20 (the real sun is 0.53)",
            s.sun_size_degrees
        ));
    }
    if !(s.stars.is_finite() && s.stars >= 0.0) {
        return Err(format!("stars is {}; give 0 or more (1 is normal)", s.stars));
    }
    if !(s.intensity.is_finite() && s.intensity >= 0.0) {
        return Err(format!(
            "intensity is {}; give 0 or more (1 is normal)",
            s.intensity
        ));
    }
    if s.kind == SkyKind::Shader && s.shader.trim().is_empty() {
        return Err("kind is Shader but shader is empty; name a .wgsl file or a stored shader".to_string());
    }
    Ok(())
}

/// Refuses a `TimeOfDay` whose numbers are not finite or out of range; `hours` is wrapped
/// into 0 to 24.
pub fn check_time_of_day(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(t) = value.downcast_mut::<TimeOfDay>() else {
        return Err("a value of another type was given for `TimeOfDay`".to_string());
    };
    if !t.hours.is_finite() {
        return Err(format!("hours is {}; give the hour of the day, 0 to 24", t.hours));
    }
    if !(t.day_length_seconds.is_finite() && t.day_length_seconds >= 0.0) {
        return Err(format!(
            "day_length_seconds is {}; give real seconds per day (0 stops the clock)",
            t.day_length_seconds
        ));
    }
    if !(t.latitude.is_finite() && (-90.0..=90.0).contains(&t.latitude)) {
        return Err(format!("latitude is {}; give -90 to 90 degrees", t.latitude));
    }
    t.hours = wrap_hours(t.hours);
    Ok(())
}

fn wrap_hours(h: f32) -> f32 {
    let w = h - 24.0 * libm::floorf(h / 24.0);
    // `h` just below 0 can round to exactly 24.
    if w >= 24.0 { 0.0 } else { w }
}

/// Unit vector from the ground toward the sun at `hours` on an equinox day at `latitude`
/// degrees (x east, y up, -z north).
pub fn sun_direction(hours: f32, latitude: f32) -> [f32; 3] {
    let hour_angle = (hours - 12.0) * (std::f32::consts::PI / 12.0);
    let lat = latitude.to_radians();
    let (sin_h, cos_h) = (libm::sinf(hour_angle), libm::cosf(hour_angle));
    let (sin_l, cos_l) = (libm::sinf(lat), libm::cosf(lat));
    // Equator coordinates turned into the horizon frame, declination 0: east is -sin H, up is
    // cos(lat) cos H, and north is -sin(lat) cos H (so the noon sun stands toward the equator).
    [-sin_h, cos_l * cos_h, sin_l * cos_h]
}

/// Sine of the elevation where the sun's light has faded out and the moon takes over
/// (3 degrees below the horizon).
const HANDOVER: f32 = -0.052;
/// Width (in sine of elevation) of the fade on each side of the handover.
const FADE: f32 = 0.09;
/// Rayleigh optical depth straight up per channel, shared with the renderer's atmosphere.
pub const RAYLEIGH_DEPTH: [f32; 3] = [0.05, 0.12, 0.30];
/// Moonlight colour relative to the noon sun.
const MOON: [f32; 3] = [0.035, 0.05, 0.085];

/// Air mass along a direction whose sine of elevation is `h`: 1 straight up, about 40 at the
/// horizon (a smooth stand-in for the curved atmosphere). Below the horizon it stays 40.
pub fn air_mass(h: f32) -> f32 {
    let h = h.max(0.0);
    1.0 / (h + 0.025 * libm::expf(-11.0 * h))
}

/// The light that `TimeOfDay` gives at `hours`: the direction it travels and its colour
/// (relative to the noon sun, before `illuminance`).
pub fn day_light(hours: f32, latitude: f32) -> ([f32; 3], [f32; 3]) {
    let s = sun_direction(hours, latitude);
    let smooth = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    if s[1] >= HANDOVER {
        // Transmittance through the air mass, relative to noon (white at the zenith).
        let m = air_mass(s[1]) - 1.0;
        let fade = smooth(HANDOVER, HANDOVER + FADE, s[1]);
        let c = RAYLEIGH_DEPTH.map(|tau| libm::expf(-tau * m) * fade);
        ([-s[0], -s[1], -s[2]], c)
    } else {
        // The moon stands opposite the sun; its light travels toward the sun's side.
        let fade = smooth(HANDOVER, HANDOVER - FADE, s[1]);
        (s, MOON.map(|v| v * fade))
    }
}

/// Moves the clock and turns the sun light (decision 0393). Runs in `Stage::Logic`, after
/// scripts, so a script that sets `hours` sees the light follow in the same tick.
pub fn advance(
    step: Option<Res<FixedStep>>,
    time: Option<ResMut<TimeOfDay>>,
    mut lights: Query<(&SceneId, &mut DirectionalLight), Without<Off>>,
) {
    let Some(mut time) = time else {
        return;
    };
    let dt = step.as_ref().map_or(crate::builtin::DEFAULT_DT, |s| s.dt);
    if time.day_length_seconds > 0.0 {
        let hours = wrap_hours(time.hours + 24.0 * dt / time.day_length_seconds);
        // Written only when it changes, so change detection stays quiet while stopped.
        if hours != time.hours {
            time.hours = hours;
        }
    }
    let (direction, color) = day_light(time.hours, time.latitude);
    // The sun is the light with the lowest scene id, as shadows and fog pick it.
    let Some((_, mut light)) = lights.iter_mut().min_by_key(|(id, _)| id.0) else {
        return;
    };
    let want_dir = Vec3::new(direction[0], direction[1], direction[2]);
    let want_color = Color {
        r: color[0],
        g: color[1],
        b: color[2],
        a: 1.0,
    };
    if light.direction != want_dir || light.color != want_color {
        light.direction = want_dir;
        light.color = want_color;
    }
}

/// Adds [`advance`] to the schedule.
pub fn add_systems(schedule: &mut Schedule) {
    schedule.add_systems(advance.in_set(Stage::Logic));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn sun_rises_east_stands_toward_the_equator_and_sets_west() {
        // Equator: overhead at noon, due east at 6, due west at 18.
        assert!(close(sun_direction(12.0, 0.0), [0.0, 1.0, 0.0]));
        assert!(close(sun_direction(6.0, 0.0), [1.0, 0.0, 0.0]));
        assert!(close(sun_direction(18.0, 0.0), [-1.0, 0.0, 0.0]));
        // 45 degrees north: at noon 45 degrees up, toward the south (+z).
        let s = sun_direction(12.0, 45.0);
        assert!(close(s, [0.0, 0.70710677, 0.70710677]), "{s:?}");
        // 45 degrees south: toward the north (-z).
        assert!(sun_direction(12.0, -45.0)[2] < -0.7);
        // Midnight: straight down at the equator.
        assert!(sun_direction(0.0, 0.0)[1] < -0.999);
    }

    #[test]
    fn light_direction_at_an_hour_is_pinned() {
        // 9:00 at 30 degrees north: the bits every machine must agree on.
        let (dir, color) = day_light(9.0, 30.0);
        let bits = dir.map(f32::to_bits);
        assert_eq!(bits, [3207922931, 3206333552, 3199534323], "{dir:?}");
        // Morning sun travels west (-x), down, and north (-z) from a southern sky.
        assert!(dir[0] < 0.0 && dir[1] < 0.0 && dir[2] < 0.0);
        assert!(color[0] > color[1] && color[1] > color[2] && color[0] < 1.0);
    }

    #[test]
    fn light_is_white_at_noon_warm_when_low_and_a_dim_moon_at_night() {
        let (_, noon) = day_light(12.0, 0.0);
        assert!(close(noon, [1.0, 1.0, 1.0]), "{noon:?}");
        let (_, low) = day_light(6.4, 0.0);
        assert!(low[0] > 2.0 * low[2], "{low:?}");
        let (dir, night) = day_light(0.0, 0.0);
        // The moon is overhead at midnight: its light travels down.
        assert!(dir[1] < -0.99, "{dir:?}");
        assert!(night[2] > night[0] && night[2] < 0.1, "{night:?}");
        // At the handover the light is off from both sides, so the direction can jump.
        let h = 18.0 + libm::asinf(-HANDOVER) * 12.0 / std::f32::consts::PI;
        let (_, at) = day_light(h, 0.0);
        assert!(at.iter().all(|c| *c < 1e-3), "{at:?}");
    }

    #[test]
    fn hours_wrap_and_values_are_checked() {
        let mut t = TimeOfDay {
            hours: 25.5,
            day_length_seconds: 60.0,
            latitude: 10.0,
        };
        check_time_of_day(&mut t).unwrap();
        assert_eq!(t.hours, 1.5);
        t.hours = -1.0;
        check_time_of_day(&mut t).unwrap();
        assert_eq!(t.hours, 23.0);
        t.latitude = 91.0;
        assert!(check_time_of_day(&mut t).is_err());
        let mut sky = Sky {
            kind: SkyKind::Shader,
            zenith: Color::default(),
            horizon: Color::default(),
            ground: Color::default(),
            haze: 0.2,
            sun_size_degrees: 0.53,
            stars: 1.0,
            shader: String::new(),
            intensity: 1.0,
        };
        assert!(check_sky(&mut sky).is_err());
        sky.kind = SkyKind::Atmosphere;
        check_sky(&mut sky).unwrap();
        sky.haze = 2.0;
        assert!(check_sky(&mut sky).is_err());
    }

    #[test]
    fn clock_advances_and_turns_the_lowest_id_light() {
        let mut world = World::new();
        world.insert_resource(TimeOfDay {
            hours: 11.0,
            day_length_seconds: 24.0,
            latitude: 0.0,
        });
        world.insert_resource(FixedStep { dt: 0.5 });
        let light = |x| DirectionalLight {
            direction: Vec3::new(x, -1.0, 0.0),
            color: Color::default(),
            illuminance: 2.0,
        };
        let second = world.spawn((SceneId(7), light(1.0))).id();
        let first = world.spawn((SceneId(3), light(2.0))).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(advance);
        schedule.run(&mut world);
        // One hour a second, half a second: 11.5.
        assert_eq!(world.resource::<TimeOfDay>().hours, 11.5);
        let (dir, color) = day_light(11.5, 0.0);
        let lit = world.get::<DirectionalLight>(first).unwrap();
        assert_eq!(lit.direction, Vec3::new(dir[0], dir[1], dir[2]));
        assert_eq!(lit.color.r, color[0]);
        assert_eq!(lit.illuminance, 2.0);
        assert_eq!(world.get::<DirectionalLight>(second).unwrap().direction.x, 1.0);
    }
}

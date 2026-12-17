//! Clouds, rain and snow as the renderer reads them (REN-14, decisions 0408 and 0409).
//!
//! [`extract`] turns `Clouds` and `Precipitation` (engine core) into [`CloudsData`] and
//! [`PrecipitationData`] in the frame. Where the scene has a weather field (WLD-14), its cloud
//! cover is read as a square of [`CLOUD_CELLS`] by [`CLOUD_CELLS`] cells round the first camera
//! through `WeatherAccess`, and its rain or snow at the camera's cell: the renderer never
//! links the weather crate. Nothing here changes the world.
//!
//! Seen from inside or above (REN-16, decision 0598) the layer also needs cover far from the
//! camera: [`CloudFarData`], a grid of [`FAR_CELLS`] cells sampled from the field (cells that
//! grow with the camera's height on flat ground, the whole face strip on a round world), with
//! rain or snow per cell for the shafts under cloud.
//!
//! Round worlds (REN-20, decision 0654): up to [`CLOUD_WORLDS`] worlds each get their own
//! faces in the far grid, read from their own `WorldWeather` through `WorldWeatherAccess`
//! where they have one. Each face carries a ring of the cells across its edges, so the
//! shader blends over an edge as inside a face. Rain and snow fall along the eye's local up.
//!
//! Ownership: the layer and rain are plain `Copy` structs (the cover square is an inline array,
//! like a fixed-size C array in a struct), filled once per frame and owned by `FrameData`; the
//! far grid is one `Vec` (a `malloc`ed array) the frame owns.

use crate::extract::{FrameData, ViewShift};
use bevy_ecs::world::World;
use engine_core::clouds::{Clouds, Precipitation, PrecipitationKind};
use engine_core::weather::{
    NM_S_PER_MM_H, WeatherAccess, WeatherQuantity, WeatherRect, WeatherSample, WorldWeatherAccess,
};
use engine_core::wind::Wind;
use glam::{Vec2, Vec3};

/// Cells along each side of the cover square the cloud layer reads.
pub const CLOUD_CELLS: usize = 16;
/// Side of one cover cell, metres: the square reaches 16 km from the camera each way, past
/// where a layer at the usual heights meets the horizon haze.
pub const CLOUD_CELL_M: u32 = 2000;
/// Cloud aloft drifts faster than the wind near the ground: the factor on the weather's wind.
pub const ALOFT: f32 = 2.0;
/// Cells along each side of the far grid on flat ground (REN-16).
pub const FAR_SIDE: usize = 48;
/// Cells along a face side of the far grid on a round world without its own weather (six
/// faces side by side, each with a ring of the cells across its edges).
pub const FAR_FACE: usize = 19;
/// Most cells along a face side read from a world's own weather: a world of more cells is
/// sampled at this many (the far layer is seen from afar; 34 x 34 x 6 cells a world).
pub const FAR_FACE_MAX: usize = 32;
/// Round worlds a frame's clouds draw (REN-20): the first ones by scene id.
pub const CLOUD_WORLDS: usize = 2;
/// Cells of the far grid on flat ground.
pub const FAR_CELLS: usize = FAR_SIDE * FAR_SIDE;
/// Most cells of the far grid's buffer: flat ground's, or every world's faces with rings.
pub const FAR_BUFFER_CELLS: usize = {
    let round = CLOUD_WORLDS * 6 * (FAR_FACE_MAX + 2) * (FAR_FACE_MAX + 2);
    if round > FAR_CELLS { round } else { FAR_CELLS }
};
/// Smallest far cell on flat ground, metres; it doubles while the grid would not reach six
/// times the camera's height over the layer.
pub const FAR_MIN_CELL_M: u32 = 2000;
/// Largest power of two the far cell takes on flat ground (2 km times 1,024: the grid then
/// spans about 98,000 km).
const FAR_MAX_DOUBLINGS: u32 = 10;

/// The cloud layer of one frame (decision 0408).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudsData {
    /// Base height and depth of the layer, metres, in the view's frame (decision 0379).
    pub height: f32,
    pub thickness: f32,
    /// Drift of the layer, m/s along X and Z.
    pub velocity: Vec2,
    /// Corner of cover cell (0, 0) on the XZ plane, in the view's frame.
    pub corner: Vec2,
    /// Where the view's frame origin is in cell zero's frame (XZ), so the cloud shapes stay
    /// put in the world when the view's cell changes (decision 0379).
    pub origin: Vec2,
    /// Cover per cell, 0 to 1, rows along +X, from the weather field or `Clouds::cover`.
    pub cover: [f32; CLOUD_CELLS * CLOUD_CELLS],
    /// The round worlds the layer wraps (REN-16, REN-20), by scene id; all `None` over flat
    /// ground.
    pub worlds: [Option<CloudPlanet>; CLOUD_WORLDS],
}

/// A round world under a cloud layer (REN-16): `height` is then above its sphere.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudPlanet {
    /// Centre of the sphere in the view's frame.
    pub centre: Vec3,
    /// Radius of the sphere and side of a face of the strip the field is read on, metres.
    pub radius: f32,
    pub side: f32,
    /// The world's entity (its own weather is read through it).
    pub entity: bevy_ecs::entity::Entity,
}

/// Cover and rain far from the camera (REN-16, decision 0598): on flat ground a square of
/// `cols` by `rows` cells of `cell_m` from `corner`; on a round world the face strip, six
/// faces of `rows` by `rows` cells side by side along X (each face a ring of the cells across
/// its edges round `rows - 2` of its own), one such strip per world one after another.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CloudFarData {
    /// Corner of cell (0, 0) on the XZ plane in the view's frame (flat ground only).
    pub corner: Vec2,
    pub cell_m: f32,
    pub cols: u32,
    pub rows: u32,
    /// Round worlds in `cells` (0 on flat ground).
    pub worlds: u32,
    /// Rows of the second world's part (0: none); its faces are `rows2` square, after the
    /// first world's `cols * rows` cells.
    pub rows2: u32,
    /// Per cell, rows along +X: cover 0 to 1, and rain in mm/h of water (negative: snow).
    pub cells: Vec<[f32; 2]>,
}

impl CloudFarData {
    /// True when rain or snow falls in some cell: only then are shafts drawn from below.
    pub fn any_rain(&self) -> bool {
        self.cells.iter().any(|c| c[1] != 0.0)
    }
}

impl CloudsData {
    /// True when some cell has cloud: a clear square draws and shades nothing.
    pub fn any(&self) -> bool {
        self.cover.iter().any(|c| *c > 0.0)
    }

    /// The first round world under the layer, `None` over flat ground.
    pub fn planet(&self) -> Option<CloudPlanet> {
        self.worlds[0]
    }
}

/// Rain or snow of one frame (decision 0409).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrecipitationData {
    pub snow: bool,
    /// Liquid water, mm/h, above 0.
    pub rate: f32,
    /// The scene's wind, m/s (zero without `Wind`).
    pub wind: Vec3,
    /// The way down at the eye, unit: -Y, or toward the centre of the round world the eye is
    /// over (REN-20).
    pub down: Vec3,
}

impl PrecipitationData {
    /// How wet surfaces look, 0 to 1: full from steady rain (4 mm/h) on; snow does not wet.
    pub fn wetness(&self) -> f32 {
        if self.snow {
            return 0.0;
        }
        (self.rate / 4.0).clamp(0.0, 1.0)
    }
}

/// Fills `frame.clouds` and `frame.precipitation`. Clouds are drawn by the `Sky` pass, so they
/// are left out without a `Sky` (call after `frame.sky_dome` is set).
pub(crate) fn extract(world: &World, frame: &mut FrameData, shift: Option<&ViewShift>) {
    let clouds = world.get_resource::<Clouds>().copied();
    let precipitation = world.get_resource::<Precipitation>().copied();
    if clouds.is_none() && precipitation.is_none() {
        return;
    }
    let access = world.get_resource::<WeatherAccess>().copied();
    let wind = world.get_resource::<Wind>().copied();
    // The camera in the view's frame and in cell zero's, where the weather field lives.
    let eye_view = frame
        .cameras
        .first()
        .map_or(Vec3::ZERO, |c| c.world.w_axis.truncate());
    let eye = shift.map_or(eye_view, |s| Vec3::from(s.view_to_cell_zero(eye_view.to_array())));
    let worlds = planets(world, shift);
    let world_access = world.get_resource::<WorldWeatherAccess>().copied();
    if let Some(c) = clouds.filter(|_| frame.sky_dome.is_some()) {
        let flat = worlds[0].is_none();
        let mut layer = cloud_layer(world, &c, (access, flat), wind, eye, shift);
        if !flat {
            // Over a round world the base is above its sphere, not a height in the view's frame.
            layer.height = c.height;
        }
        layer.worlds = worlds;
        frame.cloud_far = far_grid(world, &c, (access, world_access), eye, &layer, shift);
        frame.cloud_half = world
            .get_resource::<engine_core::clouds::CloudQuality>()
            .is_some_and(|q| q.half_resolution);
        frame.clouds = Some(layer);
    }
    if let Some(p) = precipitation {
        let mut snow = p.kind == PrecipitationKind::Snow;
        let mut rate = p.rate;
        // Over a round world: its own weather at the eye, and down toward its centre.
        let under = beneath(&worlds, eye_view);
        let down = under.map_or(Vec3::NEG_Y, |w| (w.centre - eye_view).normalize_or(Vec3::NEG_Y));
        let own = under.and_then(|w| {
            let a = world_access?;
            let (f, u, v) = unit_sphere().locate((eye_view - w.centre).as_dvec3().to_array());
            (a.sample)(world, w.entity, f, u, v)
        });
        let read = own.or_else(|| access.and_then(|a| (a.sample)(world, f64::from(eye.x), f64::from(eye.z))));
        if let Some(s) = read {
            snow = s.snow;
            rate = (f64::from(s.rain.max(0)) / NM_S_PER_MM_H) as f32;
        }
        let wind = wind.map_or(Vec3::ZERO, |w| {
            Vec3::new(w.direction.x, w.direction.y, w.direction.z) * w.strength
        });
        if rate > 0.0 {
            frame.precipitation = Some(PrecipitationData {
                snow,
                rate: rate.min(engine_core::clouds::MAX_RATE),
                wind,
                down,
            });
        }
    }
}

fn cloud_layer(
    world: &World,
    c: &Clouds,
    (access, flat): (Option<WeatherAccess>, bool),
    wind: Option<Wind>,
    eye: Vec3,
    shift: Option<&ViewShift>,
) -> CloudsData {
    let cell = CLOUD_CELL_M as f32;
    let half = (CLOUD_CELLS / 2) as f32;
    // Snapped to whole cells, so the square does not swim as the camera moves.
    let corner = Vec2::new(
        (eye.x / cell).floor() * cell - half * cell,
        (eye.z / cell).floor() * cell - half * cell,
    );
    let mut cover = [c.cover; CLOUD_CELLS * CLOUD_CELLS];
    let dir = wind
        .map(|w| Vec2::new(w.direction.x, w.direction.z))
        .and_then(|d| d.try_normalize())
        .unwrap_or(Vec2::X);
    let mut velocity = dir * c.speed;
    // On a round world the square of the XZ plane means nothing: the far grid holds the cover.
    if let Some(a) = access.filter(|_| flat)
        && weather_cover(world, &a, corner, &mut cover)
    {
        velocity = match wind {
            Some(w) => Vec2::new(w.direction.x, w.direction.z) * w.strength * ALOFT,
            None => (a.wind)(world, f64::from(eye.x), f64::from(eye.z))
                .map_or(velocity, |w| Vec2::from(w) * ALOFT),
        };
    }
    let corner_view = shift.map_or(corner, |s| {
        let p = s.to_view([corner.x, 0.0, corner.y]);
        Vec2::new(p[0], p[2])
    });
    let base = shift.map_or(c.height, |s| s.to_view([0.0, c.height, 0.0])[1]);
    let origin = shift.map_or(Vec2::ZERO, |s| {
        let p = s.view_to_cell_zero([0.0; 3]);
        Vec2::new(p[0], p[2])
    });
    CloudsData {
        height: base,
        thickness: c.thickness,
        velocity,
        corner: corner_view,
        origin,
        cover,
        worlds: [None; CLOUD_WORLDS],
    }
}

/// The scene's round worlds as the layer sees them (the first [`CLOUD_WORLDS`] by scene id),
/// all `None` on flat ground.
fn planets(world: &World, shift: Option<&ViewShift>) -> [Option<CloudPlanet>; CLOUD_WORLDS] {
    let mut out = [None; CLOUD_WORLDS];
    for (slot, (_, e, round)) in out.iter_mut().zip(engine_core::round::round_worlds(world)) {
        let at = world
            .get::<engine_core::spatial::Transform>(e)
            .map_or([0.0; 3], |t| [t.translation.x, t.translation.y, t.translation.z]);
        let centre = Vec3::from(shift.map_or(at, |s| s.to_view(at)));
        // The face side is a quarter great circle to within 2% (decision 0605); the renderer
        // does not link the cells crate that holds the exact one.
        *slot = Some(CloudPlanet {
            centre,
            radius: round.radius_m,
            side: round.radius_m * std::f32::consts::FRAC_PI_2,
            entity: e,
        });
    }
    out
}

/// The round world whose ground is nearest `p` (view frame), `None` on flat ground.
fn beneath(worlds: &[Option<CloudPlanet>], p: Vec3) -> Option<CloudPlanet> {
    worlds
        .iter()
        .flatten()
        .min_by(|a, b| {
            let da = (p - a.centre).length() - a.radius;
            let db = (p - b.centre).length() - b.radius;
            da.total_cmp(&db)
        })
        .copied()
}

/// A unit sphere whose face side is 1: face points are fractions of a face.
fn unit_sphere() -> engine_core::round::Sphere {
    engine_core::round::Sphere::new(1.0, 1.0)
}

/// Cover 0 to 1 and rain in mm/h (negative: snow) of a weather sample.
fn far_cell(s: &WeatherSample) -> [f32; 2] {
    let rate = (f64::from(s.rain.max(0)) / NM_S_PER_MM_H) as f32;
    let rate = rate.min(engine_core::clouds::MAX_RATE);
    [
        (s.cloud as f32 / 1000.0).clamp(0.0, 1.0),
        if s.snow { -rate } else { rate },
    ]
}

/// Cells along a face side of world `w`'s part of the far grid: its own weather's (at most
/// [`FAR_FACE_MAX`]), else [`FAR_FACE`].
fn face_cells(world: &World, w: &CloudPlanet, wa: Option<WorldWeatherAccess>) -> usize {
    wa.and_then(|a| (a.cells)(world, w.entity))
        .map_or(FAR_FACE, |n| (n as usize).clamp(1, FAR_FACE_MAX))
}

/// The far grid: the weather field sampled at the centre of each cell, `None` on flat ground
/// without a field (the cover square then says everything). Off the map a cell keeps
/// `Clouds::cover` and no rain.
fn far_grid(
    world: &World,
    c: &Clouds,
    (access, wa): (Option<WeatherAccess>, Option<WorldWeatherAccess>),
    eye: Vec3,
    layer: &CloudsData,
    shift: Option<&ViewShift>,
) -> Option<CloudFarData> {
    let sample = |x: f64, z: f64| -> [f32; 2] {
        access
            .and_then(|a| (a.sample)(world, x, z))
            .map_or([c.cover, 0.0], |s| far_cell(&s))
    };
    if layer.worlds[0].is_some() {
        return Some(round_grid(world, c, (access, wa), &layer.worlds));
    }
    access?;
    // Cells double until the grid reaches six times the camera's height over the layer's top
    // each way from the camera, so a view from far above sees the field to its horizon haze.
    let above = (eye.y - c.height - c.thickness).max(0.0);
    let mut cell = FAR_MIN_CELL_M;
    for _ in 0..FAR_MAX_DOUBLINGS {
        if (FAR_SIDE as f32) * cell as f32 >= 12.0 * above {
            break;
        }
        cell *= 2;
    }
    let size = cell as f32;
    let half = (FAR_SIDE / 2) as f32;
    let corner = Vec2::new(
        (eye.x / size).floor() * size - half * size,
        (eye.z / size).floor() * size - half * size,
    );
    let mut cells = Vec::with_capacity(FAR_CELLS);
    for j in 0..FAR_SIDE {
        for i in 0..FAR_SIDE {
            let x = f64::from(corner.x) + (i as f64 + 0.5) * f64::from(cell);
            let z = f64::from(corner.y) + (j as f64 + 0.5) * f64::from(cell);
            cells.push(sample(x, z));
        }
    }
    let corner_view = shift.map_or(corner, |s| {
        let p = s.to_view([corner.x, 0.0, corner.y]);
        Vec2::new(p[0], p[2])
    });
    Some(CloudFarData {
        corner: corner_view,
        cell_m: size,
        cols: FAR_SIDE as u32,
        rows: FAR_SIDE as u32,
        worlds: 0,
        rows2: 0,
        cells,
    })
}

/// The far grid round each world (REN-16, REN-20): six faces of `n` cells a side, each with a
/// ring of the cells across its edges (the place one cell past the edge, carried onto the face
/// it lies on), so a cloud crossing an edge is blended there as inside a face. A world's own
/// weather fills its cells; without one, the first world reads the scene's weather field over
/// the face strip from metre (0, 0) (face f covers x from f * side, decision 0605), else
/// `Clouds::cover`.
fn round_grid(
    world: &World,
    c: &Clouds,
    (access, wa): (Option<WeatherAccess>, Option<WorldWeatherAccess>),
    worlds: &[Option<CloudPlanet>; CLOUD_WORLDS],
) -> CloudFarData {
    let unit = unit_sphere();
    // Each world at its own weather's cells a face (a moon of 8 reads 600 cells, not 6,936).
    let ns: Vec<usize> = worlds
        .iter()
        .flatten()
        .map(|w| face_cells(world, w, wa))
        .collect();
    let mut cells = Vec::with_capacity(ns.iter().map(|n| 6 * (n + 2) * (n + 2)).sum());
    let mut own = Vec::new();
    for ((k, w), &n) in worlds.iter().flatten().enumerate().zip(&ns) {
        let rows = n + 2;
        let per = 6 * rows * rows;
        // A world's own weather in one read; else the scene's field for the first world.
        if wa.is_some_and(|a| (a.grid)(world, w.entity, n, &mut own)) && own.len() == per {
            cells.extend(own.iter().map(far_cell));
            continue;
        }
        for j in 0..rows {
            for i in 0..6 * rows {
                let (f, a, b) = (i / rows, i % rows, j);
                // The cell's centre in fractions of the face; the ring lies past 0 and 1.
                let (u, v) = ((a as f64 - 0.5) / n as f64, (b as f64 - 0.5) / n as f64);
                let (f, u, v) = if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                    (f, u, v)
                } else {
                    unit.locate(unit.dir_at(f, u, v))
                };
                let side = f64::from(w.side);
                let s = access
                    .filter(|_| k == 0)
                    .and_then(|a| (a.sample)(world, (f as f64 + u) * side, v * side));
                cells.push(s.map_or([c.cover, 0.0], |s| far_cell(&s)));
            }
        }
    }
    let n0 = ns.first().copied().unwrap_or(FAR_FACE);
    CloudFarData {
        corner: Vec2::ZERO,
        cell_m: worlds[0].map_or(0.0, |w| w.side / n0 as f32),
        cols: (6 * (n0 + 2)) as u32,
        rows: (n0 + 2) as u32,
        worlds: ns.len() as u32,
        rows2: ns.get(1).map_or(0, |n| (n + 2) as u32),
        cells,
    }
}

/// Reads the weather's cloud over the square from `corner` into `cover`; cells off the field's
/// map keep the value they had. Returns false when the scene has no weather field.
fn weather_cover(world: &World, a: &WeatherAccess, corner: Vec2, cover: &mut [f32]) -> bool {
    let rect = WeatherRect {
        x: corner.x as i64,
        z: corner.y as i64,
        cell_m: CLOUD_CELL_M,
        nx: CLOUD_CELLS as u32,
        nz: CLOUD_CELLS as u32,
    };
    let mut mean = Vec::new();
    if (a.read)(world, rect, WeatherQuantity::Cloud, &mut mean).is_err() || mean.len() != cover.len() {
        return false;
    }
    let cell = f64::from(CLOUD_CELL_M);
    for (i, (out, m)) in cover.iter_mut().zip(&mean).enumerate() {
        // The mean counts only the part of a cell on the map: a centre off it keeps `cover`.
        let x = rect.x as f64 + ((i % CLOUD_CELLS) as f64 + 0.5) * cell;
        let z = rect.z as f64 + ((i / CLOUD_CELLS) as f64 + 0.5) * cell;
        if (a.sample)(world, x, z).is_some() {
            *out = (*m as f32 / 1000.0).clamp(0.0, 1.0);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_wets_and_snow_does_not() {
        let mut p = PrecipitationData {
            snow: false,
            rate: 2.0,
            wind: Vec3::ZERO,
            down: Vec3::NEG_Y,
        };
        assert_eq!(p.wetness(), 0.5);
        p.rate = 40.0;
        assert_eq!(p.wetness(), 1.0);
        p.snow = true;
        assert_eq!(p.wetness(), 0.0);
    }
}

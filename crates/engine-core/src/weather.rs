//! Weather reads and paints for code that must not depend on the weather module (package
//! WLD-14, decisions 0423 and 0424).
//!
//! The weather module (`engine-weather`) keeps a coarse grid of whole numbers per cell: wind,
//! cloud, rain, warmth and humidity. Core does not know it; it offers [`WeatherAccess`], the
//! pattern of [`FluidAccess`](crate::module::FluidAccess): function pointers the module
//! inserts in its `init`, which scripts' `engine.weather*` calls and other modules (airborne
//! fluids, grass, sound) use. Not simulation state. A world without the module has none.
//!
//! Units are those of the grid: wind in mm/s, cloud and humidity in thousandths, rain or snow
//! as liquid water in nm/s, warmth in hundredths of a degree C. Answers read the last finished
//! pass, so every reader in a tick sees the same numbers.

use bevy_ecs::prelude::*;

use crate::round::Sphere;
use crate::spatial::Transform;

/// What one weather cell holds, in the grid's whole-number units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WeatherSample {
    /// Wind along X and Z, mm/s.
    pub wind: [i32; 2],
    /// Cloud cover, thousandths (0 to 1000).
    pub cloud: i32,
    /// Rain or snow as liquid water, nm/s (1 mm an hour is about 278).
    pub rain: i32,
    /// Warmth, hundredths of a degree C.
    pub temperature: i32,
    /// Humidity, thousandths (0 to 1000).
    pub humidity: i32,
    /// True when what falls is snow (warmth at or below 0).
    pub snow: bool,
}

/// One quantity of the grid, for [`WeatherAccess::read`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeatherQuantity {
    WindX,
    WindZ,
    Cloud,
    Rain,
    Temperature,
    Humidity,
}

impl WeatherQuantity {
    /// Every quantity, in grid order.
    pub const ALL: [WeatherQuantity; 6] = [
        WeatherQuantity::WindX,
        WeatherQuantity::WindZ,
        WeatherQuantity::Cloud,
        WeatherQuantity::Rain,
        WeatherQuantity::Temperature,
        WeatherQuantity::Humidity,
    ];

    /// The word scripts and operations use.
    pub fn as_str(self) -> &'static str {
        match self {
            WeatherQuantity::WindX => "wind_x",
            WeatherQuantity::WindZ => "wind_z",
            WeatherQuantity::Cloud => "cloud",
            WeatherQuantity::Rain => "rain",
            WeatherQuantity::Temperature => "temperature",
            WeatherQuantity::Humidity => "humidity",
        }
    }

    /// The quantity a word names.
    pub fn parse(name: &str) -> Option<WeatherQuantity> {
        Self::ALL.into_iter().find(|q| q.as_str() == name)
    }

    /// Place in the grid's six numbers per cell.
    pub fn index(self) -> usize {
        self as usize
    }
}

/// A rectangle of read cells: corner (`x`, `z`) in whole metres, read cells of `cell_m` whole
/// metres, `nx` by `nz` of them, rows along +X.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeatherRect {
    pub x: i64,
    pub z: i64,
    pub cell_m: u32,
    pub nx: u32,
    pub nz: u32,
}

/// Most read cells one [`WeatherAccess::read`] returns.
pub const MAX_READ: u64 = 1 << 20;

/// Where a paint applies, in world metres on the XZ plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WeatherArea {
    /// Cells whose centre is within `radius` of (`x`, `z`); radius 0: the one cell under it.
    Circle { x: f64, z: f64, radius: f64 },
    /// Cells whose centre is inside the rectangle.
    Rect { x0: f64, z0: f64, x1: f64, z1: f64 },
    /// A front: cells whose centre is within `width / 2` of the segment.
    Line {
        x0: f64,
        z0: f64,
        x1: f64,
        z1: f64,
        width: f64,
    },
    /// Every cell.
    All,
}

/// Values a paint writes, in grid units, by [`WeatherQuantity::index`]; `None` leaves it.
pub type WeatherValues = [Option<i32>; 6];

/// [`WeatherAccess::sample`]: world, x, z. `None` outside the grid or without weather.
pub type WeatherSampleFn = fn(&World, f64, f64) -> Option<WeatherSample>;
/// [`WeatherAccess::read`]: world, rectangle, quantity, out (cleared, then `nx * nz` values,
/// rows along +X).
pub type WeatherReadFn = fn(&World, WeatherRect, WeatherQuantity, &mut Vec<i64>) -> Result<(), String>;
/// [`WeatherAccess::paint`]: world, area, values. Returns the cells painted.
pub type WeatherPaintFn = fn(&mut World, WeatherArea, &WeatherValues) -> Result<u64, String>;
/// [`WeatherAccess::wind`]: world, x, z. Wind in m/s; `None` outside the grid.
pub type WeatherWindFn = fn(&World, f64, f64) -> Option<[f32; 2]>;

impl WeatherAccess {
    /// The cell under a point of the scene's flat weather; `None` outside the grid or
    /// without the module.
    pub fn sample_at(world: &World, x: f64, z: f64) -> Option<WeatherSample> {
        let a = world.get_resource::<WeatherAccess>()?;
        (a.sample)(world, x, z)
    }

    /// Writes values into the cells of an area (what `weather_set` does). Returns the cells
    /// painted; `None` without the module.
    pub fn paint_area(
        world: &mut World,
        area: WeatherArea,
        values: &WeatherValues,
    ) -> Option<Result<u64, String>> {
        let a = *world.get_resource::<WeatherAccess>()?;
        Some((a.paint)(world, area, values))
    }
}

/// Weather reads and paints offered by the weather module (see the module text).
#[derive(Resource, Clone, Copy)]
pub struct WeatherAccess {
    /// The cell under a point.
    pub sample: WeatherSampleFn,
    /// A rectangle at the caller's cell size. Rain is the sum over each read cell of rate
    /// times area, in mm3/s (nm/s times m2), so reads at any cell size sum to the same rain;
    /// the other quantities are the mean over the part of the read cell inside the grid
    /// (rounded down; 0 where none of it is).
    pub read: WeatherReadFn,
    /// Writes values into the cells of an area: at once between passes, else when the pass
    /// that is under way ends.
    pub paint: WeatherPaintFn,
    /// Wind at a point, for modules that move with it (airborne fluids, grass, sound).
    pub wind: WeatherWindFn,
}

/// [`WorldWeatherAccess::sample`]: world, the round world's entity, face (0 to 5) and the
/// place on it as fractions of the face side (0 to 1 along its two axes).
pub type WorldWeatherSampleFn = fn(&World, Entity, usize, f64, f64) -> Option<WeatherSample>;
/// [`WorldWeatherAccess::cells`]: cells along a face side of a round world's own weather,
/// `None` when that world has none.
pub type WorldWeatherCellsFn = fn(&World, Entity) -> Option<u32>;
/// [`WorldWeatherAccess::grid`]: world, the round world's entity, cells along a face side `n`
/// and the samples out: six faces of `n + 2` cells side by side along X, `n + 2` rows, each
/// face's own `n` by `n` cells inside a ring of the cells across its edges (cell centres; a
/// ring cell is the place one cell past the edge, carried onto the face it lies on). False
/// when that world has no weather.
pub type WorldWeatherGridFn = fn(&World, Entity, usize, &mut Vec<WeatherSample>) -> bool;

/// [`WorldWeatherAccess::paint`]: world, the round world's entity, face, the place as
/// fractions of the face side, radius in metres, values. Returns the cells covered.
pub type WorldWeatherPaintFn =
    fn(&mut World, Entity, usize, [f64; 2], f64, &WeatherValues) -> Result<u64, String>;

/// Each round world's own weather (`WorldWeather`, PHY-15) offered by the weather module, for
/// crates that do not link it (the renderer's clouds, REN-20). Reads are from the last finished
/// pass and change nothing.
#[derive(Resource, Clone, Copy)]
pub struct WorldWeatherAccess {
    pub sample: WorldWeatherSampleFn,
    pub cells: WorldWeatherCellsFn,
    pub grid: WorldWeatherGridFn,
    /// Writes values into the cells whose centre is within `radius` metres of a place on one
    /// face (radius 0: the one cell under it): at once between passes, else (and before the
    /// first pass ends) when the pass that is under way ends.
    pub paint: WorldWeatherPaintFn,
}

/// The face and the fractions of its side under `p`, as seen from the world's centre. The
/// cube map's face and fractions do not depend on the planet's size.
fn face_place(world: &World, planet: Entity, p: [f64; 3]) -> Option<(usize, [f64; 2])> {
    let c = world.get::<Transform>(planet)?.translation;
    let d = [
        p[0] - f64::from(c.x),
        p[1] - f64::from(c.y),
        p[2] - f64::from(c.z),
    ];
    if d.iter().all(|v| *v == 0.0) || !d.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (face, u, v) = Sphere::new(1.0, 1.0).locate(d);
    Some((face, [u, v]))
}

impl WorldWeatherAccess {
    /// The weather of round world `planet` under a point in space; `None` when that world has
    /// no weather or at its centre.
    pub fn sample_at_point(world: &World, planet: Entity, p: [f64; 3]) -> Option<WeatherSample> {
        let a = world.get_resource::<WorldWeatherAccess>()?;
        let (face, [u, v]) = face_place(world, planet, p)?;
        (a.sample)(world, planet, face, u, v)
    }

    /// [`WorldWeatherAccess::paint`] round the place under a point in space. `None` without
    /// the module or at the world's centre.
    pub fn paint_at_point(
        world: &mut World,
        planet: Entity,
        p: [f64; 3],
        radius: f64,
        values: &WeatherValues,
    ) -> Option<Result<u64, String>> {
        let a = *world.get_resource::<WorldWeatherAccess>()?;
        let (face, at) = face_place(world, planet, p)?;
        Some((a.paint)(world, planet, face, at, radius, values))
    }
}

/// Warmth a game holds (package WLD-22, decision 0801), most either way: 50 degrees C, in
/// hundredths.
pub const MAX_HELD_C: i32 = 5000;

/// Where a held warmth change applies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WarmthPlace {
    /// The shift added to every cell.
    Shift,
    /// The field: the cells of an area of the flat weather, or with a round world, a circle
    /// (`x`, `z` metres on `face`) or every cell.
    Field { area: WeatherArea, face: usize },
}

/// [`WarmthAccess::set`]: world, the round world's scene id (`None`: the flat weather), where,
/// value in hundredths of a degree C ([`MAX_HELD_C`] either way). Applies at the end of the
/// pass under way (at once before its first row). Returns the cells it covers.
pub type WarmthSetFn = fn(&mut World, Option<u64>, WarmthPlace, i32) -> Result<u64, String>;
/// [`WarmthAccess::get`]: world, the round world's scene id or `None`, a point (metres, on
/// `face` for a round world). The held shift and the field's value there, in use now.
pub type WarmthGetFn = fn(&World, Option<u64>, usize, f64, f64) -> Option<[i32; 2]>;

/// Warmth a game holds over the weather: a shift for the whole world and a field per cell,
/// both added to the warmth every cell relaxes toward, so a game warms or cools a world
/// without repainting it. Offered by the weather module; not simulation state.
#[derive(Resource, Clone, Copy)]
pub struct WarmthAccess {
    pub set: WarmthSetFn,
    pub get: WarmthGetFn,
}

/// Nanometres a second in one millimetre an hour.
pub const NM_S_PER_MM_H: f64 = 1_000_000.0 / 3600.0;

/// A sample in the units scripts and operations show: wind m/s (X, Z), cloud 0 to 1, rain or
/// snow mm/h of liquid water, warmth degrees C, humidity 0 to 1, snow 1 or 0.
pub fn in_units(s: &WeatherSample) -> [f64; 7] {
    [
        f64::from(s.wind[0]) / 1000.0,
        f64::from(s.wind[1]) / 1000.0,
        f64::from(s.cloud) / 1000.0,
        f64::from(s.rain) / NM_S_PER_MM_H,
        f64::from(s.temperature) / 100.0,
        f64::from(s.humidity) / 1000.0,
        if s.snow { 1.0 } else { 0.0 },
    ]
}

/// Paint values from those units, in grid order (wind X, wind Z m/s, cloud 0 to 1, rain mm/h,
/// warmth degrees C, humidity 0 to 1); `None` leaves a quantity. Refuses numbers that are not
/// finite or are out of range.
pub fn values_from_units(v: [Option<f64>; 6]) -> Result<WeatherValues, String> {
    const SCALE: [f64; 6] = [1000.0, 1000.0, 1000.0, NM_S_PER_MM_H, 100.0, 1000.0];
    let mut out = [None; 6];
    for (i, value) in v.iter().enumerate() {
        let Some(value) = value else {
            continue;
        };
        let q = WeatherQuantity::ALL[i];
        let ok = value.is_finite()
            && match q {
                WeatherQuantity::Cloud | WeatherQuantity::Humidity => (0.0..=1.0).contains(value),
                WeatherQuantity::Rain => (0.0..=1000.0).contains(value),
                WeatherQuantity::Temperature => (-100.0..=100.0).contains(value),
                WeatherQuantity::WindX | WeatherQuantity::WindZ => value.abs() <= 200.0,
            };
        if !ok {
            return Err(format!(
                "`{}` is out of range (cloud and humidity 0 to 1, rain 0 to 1000 mm/h, warmth -100 to 100 C, wind within 200 m/s)",
                q.as_str()
            ));
        }
        // The products are within i32 by the ranges above; `as` rounds toward zero after the
        // half added away from zero.
        let g = value * SCALE[i];
        out[i] = Some(if g < 0.0 {
            (g - 0.5) as i32
        } else {
            (g + 0.5) as i32
        });
    }
    Ok(out)
}

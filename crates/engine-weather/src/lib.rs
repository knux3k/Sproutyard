//! Weather (package WLD-14, decisions 0423 and 0424): wind, cloud, rain and warmth as one
//! coarse field of whole numbers, moved a strip of rows per tick.
//!
//! - A scene opts in with the resource [`Weather`]: a grid of `size` cells of `cell_m` whole
//!   metres from `origin` in the XZ plane, a recipe ([`recipe`]) and a seed. Each cell holds
//!   six `i32` ([`Cell`]): wind along X and Z (mm/s), cloud (thousandths), rain or snow as
//!   liquid water (nm/s), warmth (hundredths of a degree C) and humidity (thousandths).
//! - The slow system `weather` (CORE-10) does `size.z / period` rows a tick. Every row of a
//!   pass reads the last finished grid ([`step`]), so the result does not depend on slices,
//!   threads or a load in the middle; at the end of a pass the grids swap, the pressure
//!   centres move, watched cells raise events and queued paints apply.
//! - Games read it with [`sample`] and [`read`] (a rectangle at any cell size; rain as a volume
//!   rate, so reads at two sizes sum to the same rain), paint it with [`paint`], and watch
//!   cells with [`WeatherWatch`]. Scripts and other modules use the same functions through
//!   `WeatherAccess` (engine core); agents through `weather_read` and `weather_set`.
//! - What rain does is the game's: the module adds no water and harms nothing.
//!
//! A scene without `Weather` gets no slow system, no state and no events: it runs, hashes and
//! draws as before.
//!
//! Ownership in C terms: [`WeatherState`] (scene data: the finished grid as text, centres,
//! where the pass stands) and the runtime [`WeatherGrid`] (the two grids as flat arrays, the
//! background and the parsed recipe) are structs the ECS world owns, like globals behind a
//! pointer the world hands out. A slice borrows the finished grid read-only and the rows of the
//! next grid it writes; nothing is shared between threads except read-only slices. The text in
//! `WeatherState::rows` is written only when the world is read as a scene (`BeforeExtract`).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod codec;
pub mod globe;
pub mod recipe;
pub mod step;
pub mod warmth;
pub mod water;

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::builtin::{FixedStep, Position, SimClock};
use engine_core::module::{BeforeExtract, EventLog, SceneDir};
use engine_core::noise;
use engine_core::scene::SceneId;
use engine_core::sky::TimeOfDay;
use engine_core::slow::{SlowRegistry, SlowSystem};
use engine_core::spatial::{Camera, Transform, Vec3};
use engine_core::weather::{
    MAX_READ, WeatherAccess, WeatherArea, WeatherQuantity, WeatherRect, WeatherSample, WeatherValues,
};
use engine_core::wind::Wind;
use engine_core::{Diagnostic, Errors, Module, Registry, Result};
use engine_jobs::Jobs;
use recipe::Recipe;
use step::Pass;

/// Stable error codes.
pub mod codes {
    /// `Weather` has a value it cannot run with (cell size, size, period, origin).
    pub const SETTINGS: &str = "weather.settings";
    /// The recipe file cannot be read or holds numbers the step refuses.
    pub const RECIPE: &str = "weather.recipe";
    /// `WeatherState` cannot be read back into the grid.
    pub const STATE: &str = "weather.state";
    /// A `WeatherWatch` names no quantity.
    pub const WATCH: &str = "weather.watch";
    /// `WeatherWarmth` or `WorldWeatherWarmth` cannot be read back (WLD-22).
    pub const WARMTH: &str = "weather.warmth";
    /// `WeatherWaterState` cannot be read back (WLD-23).
    pub const WATER: &str = "weather.water";
}

/// One cell: wind X, wind Z, cloud, rain, warmth, humidity ([`WeatherQuantity::index`]).
pub type Cell = [i32; 6];
pub const WX: usize = 0;
pub const WZ: usize = 1;
pub const CLOUD: usize = 2;
pub const RAIN: usize = 3;
pub const TEMP: usize = 4;
pub const HUMID: usize = 5;

/// Most cells along X or Z.
pub const MAX_SIDE: u32 = 1024;
/// Most paints waiting for the end of a pass; more are refused until it ends.
pub const MAX_PENDING: usize = 64;
/// Most `weather_above` and `weather_below` events one pass raises, the first by scene id.
pub const MAX_EVENTS: usize = 64;
/// Name of the slow system (its cursor is saved under it, so it never changes).
pub const SLOW_NAME: &str = "weather";

/// A weather field over the world. Cell (0, 0) has its corner at `origin`; columns run along
/// +X, rows along +Z.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct Weather {
    /// Side of a cell in whole metres (1 to 1,000,000; 1000 is usual).
    pub cell_m: u32,
    /// Cells along X and Z (1 to 1024 each).
    pub size: WeatherSize,
    /// Corner of cell (0, 0), whole metres.
    pub origin: WeatherOrigin,
    /// Recipe file (`*.weather.json`, relative to the scene), or "" for the built-in one.
    pub recipe: String,
    pub seed: u64,
    /// Ticks one pass over every row takes (at least 1). 16 on a 256-row grid: 16 rows a tick.
    pub period: u32,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeatherSize {
    pub x: u32,
    pub z: u32,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeatherOrigin {
    pub x: i64,
    pub z: i64,
}

/// Raises `weather_above` when the cell under the entity rises to `above` or past it at the
/// end of a pass, and `weather_below` when it falls under it again. `quantity` is one of
/// `wind_x`, `wind_z`, `cloud`, `rain`, `temperature`, `humidity`, in grid units.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct WeatherWatch {
    pub quantity: String,
    pub above: i32,
}

/// A pressure centre. Its strength rises over the first tenth of its life and falls over the
/// last, so wind never jumps when one ends and another begins.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WeatherCentre {
    pub x_mm: i64,
    pub z_mm: i64,
    /// Strength at its height, hundredths of a hPa (below 0: a low).
    pub hpa_c: i32,
    pub radius_m: i32,
    /// Weather time it has lived, ms.
    pub age_ms: u64,
}

/// A paint waiting for the end of the pass under way.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct WeatherPending {
    /// 0 circle `[x, z, radius]`, 1 rectangle `[x0, z0, x1, z1]`, 2 line `[x0, z0, x1, z1,
    /// width]`, 3 every cell.
    pub shape: u32,
    pub area: Vec<f64>,
    /// Six values in grid order; only those whose bit is set in `mask` are written.
    pub values: Vec<i32>,
    pub mask: u32,
}

/// The field's state: scene data, saved and hashed. Written by the module.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct WeatherState {
    /// Passes finished.
    pub pass: u64,
    /// Rows of the pass under way already done (they are done again after a load).
    pub row: u32,
    /// Centres made so far (draws the next one from the seed).
    pub spawned: u64,
    /// Day warmth this pass adds, hundredths of a degree C (set at the start of the pass).
    pub day_c: i32,
    pub centres: Vec<WeatherCentre>,
    pub pending: Vec<WeatherPending>,
    /// Paints made before the first pass ended, in order. While `pass` is 0 the grid is not
    /// saved: a load builds it from the seed and these, so an authored scene stays small.
    pub start: Vec<WeatherPending>,
    /// The finished grid, one string per 16 rows ([`codec`]); empty while `pass` is 0.
    pub rows: Vec<String>,
}

/// The working grids. Runtime, rebuilt from [`WeatherState`] at load; not simulation state.
#[derive(Resource, Debug, Clone)]
pub struct WeatherGrid {
    pub nx: usize,
    pub nz: usize,
    pub cell_m: u32,
    pub origin: [i64; 2],
    /// The last finished pass: what every read sees.
    pub cur: Vec<Cell>,
    /// The pass under way (rows `0..row` done).
    pub next: Vec<Cell>,
    /// Background humidity per cell, thousandths.
    pub bg: Vec<i32>,
    /// Warmth per cell above `temperature`, hundredths of a degree C, from a world recipe's
    /// climate (WLD-18); empty without one.
    pub warm: Vec<i32>,
    /// Warmth the game holds (WLD-22, `WeatherWarmth`).
    pub held: warmth::Held,
    /// Counted water in the air (WLD-23, `WeatherWater`); `None`: humidity and cloud as before.
    pub water: Option<water::Counted>,
    pub recipe: Recipe,
    /// Weather seconds one pass covers.
    pub dt: f64,
    seed: u64,
    /// `cur` changed since `WeatherState::rows` was last written.
    dirty: bool,
}

/// Scene ids and cells of watching entities, read at the end of a pass. Kept so the end of a
/// pass does not build a query (decision 0424). Runtime.
#[derive(Resource)]
struct Watches(
    QueryState<(
        &'static SceneId,
        &'static WeatherWatch,
        Option<&'static Position>,
        Option<&'static Transform>,
    )>,
);

pub struct WeatherModule;

impl Module for WeatherModule {
    fn name(&self) -> &'static str {
        "weather"
    }

    fn register(&self, r: &mut Registry) {
        r.register_resource::<Weather>();
        r.register_resource::<WeatherState>();
        r.register_component::<WeatherWatch>();
        r.register_component::<globe::WorldWeather>();
        r.register_component::<globe::WorldWeatherState>();
        r.register_resource::<warmth::WeatherWarmth>();
        r.register_component::<warmth::WorldWeatherWarmth>();
        r.register_resource::<water::WeatherWater>();
        r.register_resource::<water::WeatherWaterState>();
        r.register_component::<water::WorldWeatherWater>();
        r.register_component::<water::WorldWeatherWaterState>();
        r.set_check("Weather", check_weather);
        r.set_check("WorldWeather", globe::check);
    }

    /// The grid, recipe and slow system are built from `Weather` (and each world's from its
    /// `WorldWeather`) at load.
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &[
            "Weather",
            "WeatherState",
            "WeatherWarmth",
            "WeatherWater",
            "WeatherWaterState",
            "WorldWeather",
            "WorldWeatherState",
            "WorldWeatherWarmth",
            "WorldWeatherWater",
            "WorldWeatherWaterState",
        ]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<WeatherGrid>();
        world.insert_resource(WeatherAccess {
            sample: access_sample,
            read,
            paint,
            wind: access_wind,
        });
        world.insert_resource(engine_core::weather::WarmthAccess {
            set: warmth::set,
            get: warmth::get,
        });
        world.insert_resource(engine_core::weather::WorldWeatherAccess {
            sample: globe::access_sample,
            cells: globe::access_cells,
            grid: globe::access_grid,
            paint: globe::access_paint,
        });
        BeforeExtract::add(world, "weather", flush);
        // Each round world's own weather (PHY-15), beside or without the scene's.
        BeforeExtract::add(world, "weather.worlds", globe::flush);
        globe::init(world)?;
        let Some(weather) = world.get_resource::<Weather>().cloned() else {
            return Ok(());
        };
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        let recipe = load_recipe(&weather.recipe, &dir)?;
        let tick_dt = f64::from(world.get_resource::<FixedStep>().map_or(1.0 / 60.0, |f| f.dt));
        let (nx, nz) = (weather.size.x as usize, weather.size.z as usize);
        let mut grid = WeatherGrid {
            nx,
            nz,
            cell_m: weather.cell_m,
            origin: [weather.origin.x, weather.origin.z],
            cur: vec![[0; 6]; nx * nz],
            next: Vec::new(),
            bg: background(&weather, &recipe),
            warm: Vec::new(),
            held: warmth::Held::default(),
            water: None,
            dt: f64::from(weather.period) * tick_dt * recipe.time_scale,
            recipe,
            seed: weather.seed,
            dirty: false,
        };
        if grid.recipe.from_world {
            from_climate(world, &mut grid);
        }
        warmth::load_flat(world, &mut grid).map_err(|m| {
            Errors::from(
                Diagnostic::error(codes::WARMTH, format!("the held warmth cannot be read: {m}"))
                    .component("WeatherWarmth")
                    .fix("remove WeatherWarmth, or set it again with weather_set"),
            )
        })?;
        if let Some(state) = world.get_resource::<WeatherState>()
            && state.centres.len() > step::MAX_CENTRES
        {
            return Err(Diagnostic::error(
                codes::STATE,
                format!("more than {} pressure centres", step::MAX_CENTRES),
            )
            .component("WeatherState")
            .into());
        }
        let state = match world.remove_resource::<WeatherState>() {
            Some(state) if state.rows.is_empty() && state.pass == 0 => {
                calm(&mut grid, &state.centres);
                if state.start.len() > MAX_PENDING {
                    return Err(Diagnostic::error(
                        codes::STATE,
                        format!("more than {MAX_PENDING} start paints"),
                    )
                    .component("WeatherState")
                    .into());
                }
                for p in &state.start {
                    if let Some((area, values)) = unpack(p) {
                        paint_cells(&mut grid, area, &values);
                    }
                }
                state
            }
            Some(state) => {
                restore(&mut grid, &state).map_err(|m| {
                    Errors::from(
                        Diagnostic::error(codes::STATE, format!("the saved weather cannot be read: {m}"))
                            .component("WeatherState")
                            .fix("remove the WeatherState resource to start the weather afresh"),
                    )
                })?;
                state
            }
            None => fresh(world, &mut grid),
        };
        water::load_flat(world, &mut grid).map_err(|m| {
            Errors::from(
                Diagnostic::error(codes::WATER, format!("the counted water cannot be read: {m}"))
                    .component("WeatherWaterState")
                    .fix("remove WeatherWaterState to start the counted water from the humidity"),
            )
        })?;
        grid.next = vec![[0; 6]; nx * nz];
        redo_rows(&mut grid, &state, world.get_resource::<Jobs>());
        let mut errors = Vec::new();
        let mut q = world.query::<(&SceneId, &WeatherWatch)>();
        for (id, w) in q.iter(world) {
            if WeatherQuantity::parse(&w.quantity).is_none() {
                errors.push(
                    Diagnostic::error(codes::WATCH, format!("no weather quantity `{}`", w.quantity))
                        .entity(id.0)
                        .component("WeatherWatch")
                        .fix("use wind_x, wind_z, cloud, rain, temperature or humidity"),
                );
            }
        }
        if !errors.is_empty() {
            return Err(Errors(errors));
        }
        let watches = Watches(world.query());
        world.insert_resource(watches);
        world.insert_resource(state);
        world.insert_resource(grid);
        if !world.contains_resource::<Jobs>() {
            world.insert_resource(Jobs::shared());
        }
        SlowRegistry::add(
            world,
            SlowSystem {
                name: SLOW_NAME,
                period: u64::from(weather.period),
                units,
                run: slice,
            },
        )
        .map_err(|m| Errors::from(Diagnostic::error(codes::SETTINGS, m)))?;
        Ok(())
    }
}

/// The value rule for `Weather`.
pub fn check_weather(value: &mut dyn Reflect) -> std::result::Result<(), String> {
    let Some(w) = value.downcast_mut::<Weather>() else {
        return Err("a value of another type was given for `Weather`".into());
    };
    if !(1..=1_000_000).contains(&w.cell_m) {
        return Err("`cell_m` must be 1 to 1000000 whole metres".into());
    }
    if !(1..=MAX_SIDE).contains(&w.size.x) || !(1..=MAX_SIDE).contains(&w.size.z) {
        return Err(format!("`size` must be 1 to {MAX_SIDE} cells along each side"));
    }
    if w.period == 0 {
        return Err("`period` must be at least 1 tick".into());
    }
    // unsigned_abs: i64::MIN has no positive i64, so `abs` would overflow on it.
    let lim = 1_000_000_000_000u64;
    if w.origin.x.unsigned_abs() > lim || w.origin.z.unsigned_abs() > lim {
        return Err("`origin` must be within 1e12 metres".into());
    }
    Ok(())
}

fn load_recipe(file: &str, dir: &std::path::Path) -> Result<Recipe> {
    if file.is_empty() {
        return Ok(Recipe::default());
    }
    let bad = |m: String| {
        Errors::from(
            Diagnostic::error(codes::RECIPE, format!("weather recipe `{file}`: {m}"))
                .component("Weather")
                .fix("fix the file, or set `recipe` to \"\" for the built-in one"),
        )
    };
    let bytes = engine_host::files::read(&dir.join(file)).map_err(|e| bad(e.to_string()))?;
    let text = String::from_utf8(bytes).map_err(|_| bad("not UTF-8 text".into()))?;
    Recipe::parse(&text).map_err(bad)
}

/// Background humidity per cell from seeded noise (thousandths).
fn background(w: &Weather, r: &Recipe) -> Vec<i32> {
    let (nx, nz) = (w.size.x as usize, w.size.z as usize);
    let seed = (w.seed ^ (w.seed >> 32)) as u32;
    let cell = f64::from(w.cell_m);
    let mut bg = Vec::with_capacity(nx * nz);
    for z in 0..nz {
        let cz = w.origin.z as f64 + (z as f64 + 0.5) * cell;
        for x in 0..nx {
            let cx = w.origin.x as f64 + (x as f64 + 0.5) * cell;
            let n = noise::fbm2(
                noise::Kind::Gradient,
                seed,
                cx / r.noise_m,
                cz / r.noise_m,
                3.0,
                2.0,
                0.5,
            );
            bg.push(step::round(
                (r.humidity + r.humidity_noise * n).clamp(0.0, 1000.0),
            ));
        }
    }
    bg
}

/// Background humidity and warmth from a world recipe's climate (WLD-18), cell by cell where
/// the recipe covers the cell's centre. Without the climate seam nothing changes.
fn from_climate(world: &World, grid: &mut WeatherGrid) {
    let Some(access) = world
        .get_resource::<engine_core::climate::ClimateAccess>()
        .copied()
    else {
        return;
    };
    let cell = f64::from(grid.cell_m);
    let base = grid.recipe.temperature;
    let mut warm = vec![0; grid.nx * grid.nz];
    for z in 0..grid.nz {
        let cz = grid.origin[1] as f64 + (z as f64 + 0.5) * cell;
        for x in 0..grid.nx {
            let cx = grid.origin[0] as f64 + (x as f64 + 0.5) * cell;
            if let Some(c) = (access.at)(world, [cx, 0.0, cz]) {
                let i = z * grid.nx + x;
                grid.bg[i] = step::round(c.wet.clamp(0.0, 1000.0));
                warm[i] = step::round((c.warm_c - base) * 100.0);
            }
        }
    }
    grid.warm = warm;
}

/// SplitMix64: the next centre's numbers from the seed and how many came before.
fn mix(seed: u64, n: u64) -> u64 {
    let mut z = seed ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A fraction in [0, 1) from 24 bits of `h`.
fn unit(h: u64, shift: u32) -> f64 {
    ((h >> shift) & 0xFF_FFFF) as f64 / 16_777_216.0
}

fn new_centre(grid: &WeatherGrid, spawned: u64, age_ms: u64) -> WeatherCentre {
    let h = mix(grid.seed, spawned);
    let r = &grid.recipe;
    let w = f64::from(grid.cell_m) * grid.nx as f64;
    let d = f64::from(grid.cell_m) * grid.nz as f64;
    let sign = if h & 1 == 0 { -1.0 } else { 1.0 };
    WeatherCentre {
        x_mm: step::round64((grid.origin[0] as f64 + w * unit(h, 1)) * 1000.0),
        z_mm: step::round64((grid.origin[1] as f64 + d * unit(h, 25)) * 1000.0),
        hpa_c: step::round(sign * r.centre_hpa * (0.5 + 0.5 * unit(h, 40)) * 100.0),
        radius_m: step::round(r.centre_radius_m * (0.6 + 0.8 * unit(h, 16))),
        age_ms,
    }
}

/// A new field: centres from the seed at staggered ages, calm cells.
fn fresh(world: &World, grid: &mut WeatherGrid) -> WeatherState {
    let n = u64::from(grid.recipe.centres);
    let life_ms = grid.recipe.centre_life_s * 1000.0;
    let centres: Vec<WeatherCentre> = (0..n)
        .map(|i| {
            new_centre(
                grid,
                i,
                step::round64(life_ms * i as f64 / n as f64).max(0) as u64,
            )
        })
        .collect();
    calm(grid, &centres);
    WeatherState {
        pass: 0,
        row: 0,
        spawned: n,
        day_c: day_c(world, &grid.recipe),
        centres,
        pending: Vec::new(),
        start: Vec::new(),
        rows: Vec::new(),
    }
}

/// Every cell calm: background humidity, no cloud or rain, base warmth, wind from `centres`.
fn calm(grid: &mut WeatherGrid, centres: &[WeatherCentre]) {
    let airs = step::Airs::new(&grid.recipe, centres);
    let cell = f64::from(grid.cell_m);
    for z in 0..grid.nz {
        let cz = grid.origin[1] as f64 + (z as f64 + 0.5) * cell;
        for x in 0..grid.nx {
            let cx = grid.origin[0] as f64 + (x as f64 + 0.5) * cell;
            let i = z * grid.nx + x;
            grid.cur[i] = step::calm(&grid.recipe, &airs, grid.bg[i], cx, cz);
            if let Some(w) = grid.warm.get(i) {
                grid.cur[i][TEMP] += w;
            }
        }
    }
    grid.dirty = true;
}

fn day_c(world: &World, r: &Recipe) -> i32 {
    world.get_resource::<TimeOfDay>().map_or(0, |t| {
        step::round(step::day_warmth(f64::from(t.hours), r.day_swing) * 100.0)
    })
}

/// Reads the finished grid back from its text.
fn restore(grid: &mut WeatherGrid, state: &WeatherState) -> std::result::Result<(), String> {
    let want = codec::blocks(grid.nz);
    if state.rows.len() != want {
        return Err(format!(
            "{} row blocks for a grid that has {want}",
            state.rows.len()
        ));
    }
    let mut seen = vec![false; want];
    for text in &state.rows {
        let b = codec::decode(&mut grid.cur, grid.nx, text)?;
        if std::mem::replace(&mut seen[b], true) {
            return Err(format!("block {b} is there twice"));
        }
    }
    if state.row as usize > grid.nz {
        return Err(format!("`row` {} is past the last row", state.row));
    }
    if state.pending.len() > MAX_PENDING {
        return Err(format!("more than {MAX_PENDING} paints wait"));
    }
    Ok(())
}

/// Does rows `0..state.row` of the pass under way again (after a load).
fn redo_rows(grid: &mut WeatherGrid, state: &WeatherState, jobs: Option<&Jobs>) {
    let jobs = jobs.cloned().unwrap_or_default();
    rows(grid, state, 0, state.row as usize, &jobs);
}

/// Rows `from..to` of the next grid.
fn rows(grid: &mut WeatherGrid, state: &WeatherState, from: usize, to: usize, jobs: &Jobs) {
    if from >= to {
        return;
    }
    let nx = grid.nx;
    let pass = Pass {
        cur: &grid.cur,
        bg: &grid.bg,
        warm: &grid.warm,
        held: &grid.held,
        airs: step::Airs::new(&grid.recipe, &state.centres),
        recipe: &grid.recipe,
        nx,
        nz: grid.nz,
        cell_m: f64::from(grid.cell_m),
        x0: grid.origin[0] as f64,
        z0: grid.origin[1] as f64,
        dt: grid.dt,
        day: f64::from(state.day_c) / 100.0,
    };
    // Each row is its own piece: what it writes depends only on `cur`, so threads cannot
    // change a bit.
    jobs.for_each_chunk_mut(&mut grid.next[from * nx..to * nx], nx, |i, out| {
        pass.row(from + i, out);
    });
}

fn units(world: &World) -> u64 {
    world.get_resource::<WeatherGrid>().map_or(0, |g| g.nz as u64)
}

/// The slow system's slice: rows `from..to`; the last row ends the pass.
fn slice(world: &mut World, from: u64, to: u64) {
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    let Some(mut grid) = world.remove_resource::<WeatherGrid>() else {
        return;
    };
    let Some(mut state) = world.remove_resource::<WeatherState>() else {
        world.insert_resource(grid);
        return;
    };
    let to = (to as usize).min(grid.nz);
    rows(&mut grid, &state, from as usize, to, &jobs);
    state.row = to as u32;
    if to == grid.nz {
        finish(world, &mut grid, &mut state);
    }
    world.insert_resource(state);
    world.insert_resource(grid);
}

/// Ends a pass: events, swap, centres, day, queued paints.
fn finish(world: &mut World, grid: &mut WeatherGrid, state: &mut WeatherState) {
    // Counted water (WLD-23) first: the humidity, cloud and rain it derives are what watches
    // see.
    water::finish_flat(world, grid, state);
    watch_events(world, grid);
    std::mem::swap(&mut grid.cur, &mut grid.next);
    state.pass += 1;
    state.row = 0;
    state.start.clear();
    move_centres(grid, state);
    state.day_c = day_c(world, &grid.recipe);
    for p in std::mem::take(&mut state.pending) {
        if let Some((area, values)) = unpack(&p) {
            paint_cells(grid, area, &values);
        }
    }
    warmth::finish_flat(world, grid);
    grid.dirty = true;
    drive_wind(world, grid);
}

/// Writes the scene's global `Wind` (PHY-7, decision 0479) from the wind of the cell under the
/// main anchor: the lowest-id enabled camera, or the middle of the grid without one. Only when
/// the scene has a `Wind` resource (it is how a game says "weather drives my wind"): the
/// resource's `gustiness` is the game's and is kept, `direction` follows the cell and
/// `strength` is its speed in m/s; in dead calm the direction stays as it was. Runs once per
/// pass, so its query is built once per pass, never per tick. Only `sqrt` and `/` are used.
fn drive_wind(world: &mut World, grid: &WeatherGrid) {
    if !world.contains_resource::<Wind>() {
        return;
    }
    let anchor = world
        .query_filtered::<(&SceneId, &Transform), (With<Camera>, Without<Off>)>()
        .iter(world)
        .min_by_key(|(id, _)| id.0)
        .map(|(_, t)| [f64::from(t.translation.x), f64::from(t.translation.z)]);
    let [x, z] = anchor.unwrap_or_else(|| {
        let c = f64::from(grid.cell_m);
        [
            grid.origin[0] as f64 + c * grid.nx as f64 * 0.5,
            grid.origin[1] as f64 + c * grid.nz as f64 * 0.5,
        ]
    });
    // A camera off the map has no weather: the wind stays as it is.
    let Some(i) = grid.index(x, z) else {
        return;
    };
    let (wx, wz) = (grid.cur[i][WX] as f32 / 1000.0, grid.cur[i][WZ] as f32 / 1000.0);
    let speed = (wx * wx + wz * wz).sqrt();
    if let Some(mut w) = world.get_resource_mut::<Wind>() {
        w.strength = speed;
        if speed > 1e-3 {
            w.direction = Vec3::new(wx / speed, 0.0, wz / speed);
        }
    }
}

fn move_centres(grid: &WeatherGrid, state: &mut WeatherState) {
    let r = &grid.recipe;
    let dt_ms = grid.dt * 1000.0;
    let life_ms = r.centre_life_s * 1000.0;
    let step_x = step::round64(r.wind[0] * dt_ms);
    let step_z = step::round64(r.wind[1] * dt_ms);
    let dt_ms = step::round64(dt_ms).max(0) as u64;
    let (lo_x, lo_z) = (grid.origin[0] * 1000, grid.origin[1] * 1000);
    let (hi_x, hi_z) = (
        lo_x + i64::from(grid.cell_m) * grid.nx as i64 * 1000,
        lo_z + i64::from(grid.cell_m) * grid.nz as i64 * 1000,
    );
    for i in 0..state.centres.len() {
        let c = &mut state.centres[i];
        c.x_mm += step_x;
        c.z_mm += step_z;
        c.age_ms += dt_ms;
        let margin = i64::from(c.radius_m) * 2000;
        let gone = c.x_mm < lo_x - margin
            || c.x_mm > hi_x + margin
            || c.z_mm < lo_z - margin
            || c.z_mm > hi_z + margin;
        if c.age_ms as f64 >= life_ms || gone {
            state.centres[i] = new_centre(grid, state.spawned, 0);
            state.spawned += 1;
        }
    }
}

/// `weather_above` / `weather_below` for watched cells that crossed their line this pass.
fn watch_events(world: &mut World, grid: &WeatherGrid) {
    let Some(mut watches) = world.remove_resource::<Watches>() else {
        return;
    };
    let mut found: Vec<(u64, usize, i32, i32, &'static str)> = Vec::new();
    for (id, w, p, t) in watches.0.iter(world) {
        let Some(q) = WeatherQuantity::parse(&w.quantity) else {
            continue;
        };
        let (x, z) = match (t, p) {
            (Some(t), _) => (t.translation.x, t.translation.z),
            (None, Some(p)) => (p.x, p.z),
            (None, None) => (0.0, 0.0),
        };
        let Some(i) = grid.index(f64::from(x), f64::from(z)) else {
            continue;
        };
        let (old, new) = (grid.cur[i][q.index()], grid.next[i][q.index()]);
        if old < w.above && new >= w.above {
            found.push((id.0, q.index(), new, w.above, "weather_above"));
        } else if old >= w.above && new < w.above {
            found.push((id.0, q.index(), new, w.above, "weather_below"));
        }
    }
    world.insert_resource(watches);
    if found.is_empty() {
        return;
    }
    found.sort_by_key(|f| f.0);
    found.truncate(MAX_EVENTS);
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        for (id, q, value, above, kind) in found {
            log.push(
                tick,
                kind,
                Some(id),
                None,
                serde_json::json!({
                    "quantity": WeatherQuantity::ALL[q].as_str(),
                    "value": value,
                    "above": above,
                }),
            );
        }
    }
}

/// Writes `WeatherState::rows` from the finished grid when it changed.
fn flush(world: &mut World) {
    // Before the first pass ends the grid is the seed's plus `start`: nothing to write.
    if world.get_resource::<WeatherState>().is_none_or(|s| s.pass == 0) {
        return;
    }
    let Some(mut grid) = world.get_resource_mut::<WeatherGrid>() else {
        return;
    };
    if !grid.dirty {
        return;
    }
    grid.dirty = false;
    let grid = grid.into_inner();
    let rows: Vec<String> = (0..codec::blocks(grid.nz))
        .map(|b| codec::encode(&grid.cur, grid.nx, b))
        .collect();
    if let Some(mut state) = world.get_resource_mut::<WeatherState>() {
        state.rows = rows;
    }
    water::flush_flat(world);
}

impl WeatherGrid {
    /// The cell under world point (`x`, `z`), if inside.
    pub fn index(&self, x: f64, z: f64) -> Option<usize> {
        let c = f64::from(self.cell_m);
        let fx = (x - self.origin[0] as f64) / c;
        let fz = (z - self.origin[1] as f64) / c;
        if !(fx >= 0.0 && fz >= 0.0 && fx < self.nx as f64 && fz < self.nz as f64) {
            return None;
        }
        Some(fz as usize * self.nx + fx as usize)
    }
}

/// The cell under a point, from the last finished pass.
pub fn sample(world: &World, x: f64, z: f64) -> Option<WeatherSample> {
    let g = world.get_resource::<WeatherGrid>()?;
    let c = g.cur[g.index(x, z)?];
    Some(WeatherSample {
        wind: [c[WX], c[WZ]],
        cloud: c[CLOUD],
        rain: c[RAIN],
        temperature: c[TEMP],
        humidity: c[HUMID],
        snow: c[TEMP] <= 0 && c[RAIN] > 0,
    })
}

fn access_sample(world: &World, x: f64, z: f64) -> Option<WeatherSample> {
    sample(world, x, z)
}

fn access_wind(world: &World, x: f64, z: f64) -> Option<[f32; 2]> {
    let s = sample(world, x, z)?;
    Some([s.wind[0] as f32 / 1000.0, s.wind[1] as f32 / 1000.0])
}

/// Overlap in metres of `[a, a + len)` with grid cell `i` (edges `o + i * cell`).
fn overlap(a: i64, len: i64, o: i64, cell: i64, i: i64) -> i64 {
    let lo = o + i * cell;
    let hi = lo + cell;
    (hi.min(a + len) - lo.max(a)).max(0)
}

/// Grid cells along one axis that a read span `[a, a + len)` touches, clipped to `0..n`.
fn span(a: i64, len: i64, o: i64, cell: i64, n: usize) -> std::ops::Range<i64> {
    let first = (a - o).div_euclid(cell).max(0);
    let last = (a + len - o + cell - 1).div_euclid(cell).min(n as i64);
    first..last.max(first)
}

/// A rectangle of the last finished pass at the caller's cell size (see `WeatherAccess::read`).
/// `out` is cleared and filled with `nx * nz` values, rows along +X. Allocates nothing when
/// `out` already has room.
pub fn read(
    world: &World,
    rect: WeatherRect,
    q: WeatherQuantity,
    out: &mut Vec<i64>,
) -> std::result::Result<(), String> {
    let g = world
        .get_resource::<WeatherGrid>()
        .ok_or("the scene has no Weather")?;
    if rect.cell_m == 0 || rect.nx == 0 || rect.nz == 0 {
        return Err("`cell_m`, `nx` and `nz` must be at least 1".into());
    }
    if u64::from(rect.nx) * u64::from(rect.nz) > MAX_READ {
        return Err(format!("at most {MAX_READ} read cells at once"));
    }
    out.clear();
    let (cell, rc) = (i64::from(g.cell_m), i64::from(rect.cell_m));
    let [ox, oz] = g.origin;
    let qi = q.index();
    for k in 0..i64::from(rect.nz) {
        let az = rect.z.saturating_add(k * rc);
        let zs = span(az, rc, oz, cell, g.nz);
        for j in 0..i64::from(rect.nx) {
            let ax = rect.x.saturating_add(j * rc);
            let xs = span(ax, rc, ox, cell, g.nx);
            let (mut sum, mut area) = (0i128, 0i128);
            for gz in zs.clone() {
                let oz_m = i128::from(overlap(az, rc, oz, cell, gz));
                let row = gz as usize * g.nx;
                for gx in xs.clone() {
                    let a = oz_m * i128::from(overlap(ax, rc, ox, cell, gx));
                    sum += i128::from(g.cur[row + gx as usize][qi]) * a;
                    area += a;
                }
            }
            let v = if q == WeatherQuantity::Rain {
                sum
            } else if area > 0 {
                sum.div_euclid(area)
            } else {
                0
            };
            out.push(v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64);
        }
    }
    Ok(())
}

fn in_area(area: WeatherArea, x: f64, z: f64, half_cell: f64) -> bool {
    match area {
        WeatherArea::All => true,
        WeatherArea::Circle { x: ax, z: az, radius } => {
            let (dx, dz) = (x - ax, z - az);
            if radius <= 0.0 {
                dx.abs() <= half_cell && dz.abs() <= half_cell && dx < half_cell && dz < half_cell
            } else {
                dx * dx + dz * dz <= radius * radius
            }
        }
        WeatherArea::Rect { x0, z0, x1, z1 } => {
            x >= x0.min(x1) && x <= x0.max(x1) && z >= z0.min(z1) && z <= z0.max(z1)
        }
        WeatherArea::Line {
            x0,
            z0,
            x1,
            z1,
            width,
        } => {
            let (vx, vz) = (x1 - x0, z1 - z0);
            let len2 = vx * vx + vz * vz;
            let t = if len2 > 0.0 {
                (((x - x0) * vx + (z - z0) * vz) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (dx, dz) = (x - (x0 + vx * t), z - (z0 + vz * t));
            let h = width / 2.0;
            dx * dx + dz * dz <= h * h
        }
    }
}

fn paint_cells(grid: &mut WeatherGrid, area: WeatherArea, values: &WeatherValues) -> u64 {
    let cell = f64::from(grid.cell_m);
    let mut n = 0;
    for z in 0..grid.nz {
        let cz = grid.origin[1] as f64 + (z as f64 + 0.5) * cell;
        for x in 0..grid.nx {
            let cx = grid.origin[0] as f64 + (x as f64 + 0.5) * cell;
            if !in_area(area, cx, cz, cell / 2.0) {
                continue;
            }
            n += 1;
            let c = &mut grid.cur[z * grid.nx + x];
            for (q, v) in values.iter().enumerate() {
                if let Some(v) = v {
                    c[q] = *v;
                }
            }
        }
    }
    n
}

fn count_cells(grid: &WeatherGrid, area: WeatherArea) -> u64 {
    let cell = f64::from(grid.cell_m);
    let mut n = 0;
    for z in 0..grid.nz {
        let cz = grid.origin[1] as f64 + (z as f64 + 0.5) * cell;
        for x in 0..grid.nx {
            let cx = grid.origin[0] as f64 + (x as f64 + 0.5) * cell;
            n += u64::from(in_area(area, cx, cz, cell / 2.0));
        }
    }
    n
}

fn pack(area: WeatherArea, values: &WeatherValues) -> WeatherPending {
    let (shape, a) = match area {
        WeatherArea::Circle { x, z, radius } => (0, vec![x, z, radius]),
        WeatherArea::Rect { x0, z0, x1, z1 } => (1, vec![x0, z0, x1, z1]),
        WeatherArea::Line {
            x0,
            z0,
            x1,
            z1,
            width,
        } => (2, vec![x0, z0, x1, z1, width]),
        WeatherArea::All => (3, Vec::new()),
    };
    let mut mask = 0;
    let mut v = vec![0; 6];
    for (q, value) in values.iter().enumerate() {
        if let Some(value) = value {
            mask |= 1 << q;
            v[q] = *value;
        }
    }
    WeatherPending {
        shape,
        area: a,
        values: v,
        mask,
    }
}

/// The area a saved shape number and its numbers name: 0 circle `[x, z, radius]`, 1 rectangle
/// `[x0, z0, x1, z1]`, 2 line `[x0, z0, x1, z1, width]`, 3 every cell.
fn area_from(shape: u32, a: &[f64]) -> Option<WeatherArea> {
    Some(match (shape, a.len()) {
        (0, 3) => WeatherArea::Circle {
            x: a[0],
            z: a[1],
            radius: a[2],
        },
        (1, 4) => WeatherArea::Rect {
            x0: a[0],
            z0: a[1],
            x1: a[2],
            z1: a[3],
        },
        (2, 5) => WeatherArea::Line {
            x0: a[0],
            z0: a[1],
            x1: a[2],
            z1: a[3],
            width: a[4],
        },
        (3, _) => WeatherArea::All,
        _ => return None,
    })
}

fn unpack(p: &WeatherPending) -> Option<(WeatherArea, WeatherValues)> {
    let area = area_from(p.shape, &p.area)?;
    let mut values = [None; 6];
    for (q, v) in values.iter_mut().enumerate() {
        if p.mask & (1 << q) != 0 {
            *v = p.values.get(q).copied();
        }
    }
    Some((area, values))
}

/// Writes values into the cells of an area: at once when no pass is under way (its first row
/// not yet done), else queued for the end of the pass, so the rows already done stay a
/// function of the finished grid (decision 0423). Returns the cells the area covers.
pub fn paint(
    world: &mut World,
    area: WeatherArea,
    values: &WeatherValues,
) -> std::result::Result<u64, String> {
    let finite = match area {
        WeatherArea::Circle { x, z, radius } => [x, z, radius].iter().all(|v| v.is_finite()),
        WeatherArea::Rect { x0, z0, x1, z1 } => [x0, z0, x1, z1].iter().all(|v| v.is_finite()),
        WeatherArea::Line {
            x0,
            z0,
            x1,
            z1,
            width,
        } => [x0, z0, x1, z1, width].iter().all(|v| v.is_finite()),
        WeatherArea::All => true,
    };
    if !finite {
        return Err("the area's numbers must be finite".into());
    }
    let mut values = *values;
    for q in [CLOUD, HUMID] {
        values[q] = values[q].map(|v| v.clamp(0, 1000));
    }
    if let Some(r) = values[RAIN] {
        values[RAIN] = Some(r.max(0));
    }
    let mut grid = world
        .remove_resource::<WeatherGrid>()
        .ok_or("the scene has no Weather")?;
    let result = match world.get_resource_mut::<WeatherState>() {
        None => Err("the scene has no Weather".to_string()),
        Some(mut state) if state.row > 0 => {
            if state.pending.len() >= MAX_PENDING {
                Err(format!(
                    "{MAX_PENDING} paints already wait for the end of this pass"
                ))
            } else {
                state.pending.push(pack(area, &values));
                Ok(count_cells(&grid, area))
            }
        }
        Some(mut state) => {
            if state.pass == 0 {
                if state.start.len() >= MAX_PENDING {
                    world.insert_resource(grid);
                    return Err(format!("at most {MAX_PENDING} paints before the first pass ends"));
                }
                state.start.push(pack(area, &values));
            }
            let n = paint_cells(&mut grid, area, &values);
            grid.dirty = true;
            Ok(n)
        }
    };
    world.insert_resource(grid);
    result
}

/// Totals of the finished grid for summaries: cells, mean cloud (thousandths), rain in mm3/s
/// over the whole grid, cells where it rains, mean warmth (hundredths of a degree C).
pub fn totals(world: &World) -> Option<[i64; 5]> {
    let g = world.get_resource::<WeatherGrid>()?;
    let n = g.cur.len().max(1) as i64;
    let area = i64::from(g.cell_m) * i64::from(g.cell_m);
    let mut t = [g.cur.len() as i64, 0, 0, 0, 0];
    for c in &g.cur {
        t[1] += i64::from(c[CLOUD]);
        t[2] = t[2].saturating_add(i64::from(c[RAIN]).saturating_mul(area));
        t[3] += i64::from(c[RAIN] > 0);
        t[4] += i64::from(c[TEMP]);
    }
    t[1] /= n;
    t[4] /= n;
    Some(t)
}

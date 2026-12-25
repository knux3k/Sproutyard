//! Weather on round worlds, one field per world (package PHY-15, decision 0608).
//!
//! - [`WorldWeather`] on an entity that has `RoundWorld` gives that world its own weather:
//!   a grid over its six faces, `cells` by `cells` a face, side by side in the face strip as
//!   terrain tiles and world cells are (strip column `face * cells + i`). The world's centre
//!   is the entity's translation, so a planet and its moon in one scene each carry their own.
//!   The scene-wide [`crate::Weather`] resource stays the form for one flat world.
//! - A pass works as on flat ground (the same slow-system rows, the same cell rule,
//!   [`crate::step::local`]): each cell takes the values that were upwind one pass ago. Upwind
//!   is found on the sphere: the point is turned back by the prevailing wind, a turn of the
//!   whole sky about an axis that blows `recipe.wind` over the top of face 2 (+Y), then
//!   moved back along the pressure centres' winds, then found on whichever face it lies.
//!   Its four nearest cells come through the core edge rule (`across_cell`), so a front
//!   passes over an edge or a corner without a seam and the wind turns with the faces.
//! - Stored wind is in mm/s along the cell's own face axes (`s`, then `t`).
//! - State is scene data on the same entity ([`WorldWeatherState`]): saved, hashed and
//!   restored with it, rows written only when the world is read as a scene.
//!
//! Ownership in C terms: [`Globes`] is one struct the world owns (runtime, rebuilt from the
//! components at load); per world it owns the two grids, the background and each cell's
//! direction and face axes as flat arrays. A slice lends the finished grid read-only to the
//! job threads and writes rows of the next grid; nothing else is shared.

use crate::recipe::Recipe;
use crate::step::{self, Rates};
use crate::{CLOUD, Cell, HUMID, RAIN, TEMP, WX, WZ, WeatherCentre, WeatherPending, codec, codes};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::builtin::FixedStep;
use engine_core::noise;
pub(crate) use engine_core::round::FACES;
use engine_core::round::{RoundWorld, Sphere, across_cell};
use engine_core::scene::SceneId;
use engine_core::sky::TimeOfDay;
use engine_core::slow::{SlowRegistry, SlowSystem};
use engine_core::spatial::Transform;
use engine_core::weather::WeatherSample;
use engine_core::{Diagnostic, Errors, Result};
use engine_jobs::Jobs;
use std::collections::BTreeMap;

/// Name of the slow system that steps every world's weather (its cursor is saved under it).
pub const SLOW_NAME: &str = "weather.worlds";
/// Most cells along a face side.
pub const MAX_FACE_CELLS: u32 = 256;

/// Weather of one round world (on the entity with `RoundWorld`). See the module text.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct WorldWeather {
    /// Cells along a face side (1 to 256): six faces of `cells` by `cells`.
    pub cells: u32,
    /// Recipe file (`*.weather.json`, relative to the scene), or "" for the built-in one.
    pub recipe: String,
    pub seed: u64,
    /// Ticks one pass over every row takes (at least 1). Every world of a scene has the same.
    pub period: u32,
}

impl Default for WorldWeather {
    fn default() -> Self {
        WorldWeather {
            cells: 32,
            recipe: String::new(),
            seed: 1,
            period: 16,
        }
    }
}

/// A world's weather state: scene data, saved and hashed. Written by the module.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct WorldWeatherState {
    /// Passes finished.
    pub pass: u64,
    /// Rows of the pass under way already done (done again after a load).
    pub row: u32,
    /// Centres made so far (draws the next one from the seed).
    pub spawned: u64,
    /// Day warmth this pass adds, hundredths of a degree C.
    pub day_c: i32,
    /// Pressure centres; `x_mm` and `z_mm` are strip millimetres.
    pub centres: Vec<WeatherCentre>,
    /// Paints waiting for the end of the pass: circles `[x, z, radius]` in strip metres, kept
    /// on the face of their centre.
    pub pending: Vec<WeatherPending>,
    /// The finished grid, one string per 16 strip rows; empty while `pass` is 0.
    pub rows: Vec<String>,
}

/// One world's working grids. Runtime, rebuilt from the components at load.
pub struct Globe {
    pub entity: Entity,
    /// Cells along a face side; the strip is `6 * n` by `n`.
    pub n: usize,
    pub sphere: Sphere,
    pub cur: Vec<Cell>,
    pub next: Vec<Cell>,
    bg: Vec<i32>,
    /// Per cell: its unit direction from the centre and its face's `s` and `t` axes there.
    frames: Vec<[[f64; 3]; 3]>,
    pub recipe: Recipe,
    /// Weather seconds one pass covers.
    pub dt: f64,
    seed: u64,
    dirty: bool,
    /// For drawing (`WorldWeatherAccess::grid`): per cell of a grid of `n` cells a face with a
    /// ring round each face, the weather cell it reads, made on first read for that `n`. A
    /// mutex only because reads take `&World`; drawing state, never saved.
    grid_map: std::sync::Mutex<Option<(usize, Vec<u32>)>>,
    /// Warmth the game holds over this world (WLD-22).
    pub held: crate::warmth::Held,
    /// Counted water in the air (WLD-23, `WorldWeatherWater`); `None`: as before.
    pub water: Option<crate::water::Counted>,
    /// Scratch: hPa per cell from the centres, for the counted water's end of a pass.
    press: Vec<f64>,
}

/// Every world's weather, by the world entity's scene id. Runtime.
#[derive(Resource, Default)]
pub struct Globes {
    pub list: BTreeMap<u64, Globe>,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// `p` turned by `angle` radians about the unit axis `a` (Rodrigues; `libm` trigonometry).
fn turn(p: [f64; 3], a: [f64; 3], angle: f64) -> [f64; 3] {
    let (s, c) = (libm::sin(angle), libm::cos(angle));
    add(
        add(scale(p, c), scale(cross(a, p), s)),
        scale(a, dot(a, p) * (1.0 - c)),
    )
}

/// The prevailing wind as a turn of the whole sky: unit axis and radians a second. It blows
/// `wind` (m/s along X and Z) over the top of the +Y face.
fn spin(r: &Recipe, radius: f64) -> ([f64; 3], f64) {
    let w = [r.wind[1] / radius, 0.0, -r.wind[0] / radius];
    let rate = dot(w, w).sqrt();
    (unit(w), rate)
}

/// A pressure centre made ready on the sphere: unit direction, radius squared (m2),
/// strength (hPa) and turn factor, as `step::Air` on flat ground.
#[derive(Clone, Copy)]
struct Air3 {
    at: [f64; 3],
    r2: f64,
    hpa: f64,
    k: f64,
}

impl Globe {
    pub(crate) fn strip(&self) -> usize {
        FACES * self.n
    }

    pub(crate) fn cell_m(&self) -> f64 {
        self.sphere.side / self.n as f64
    }

    /// Unit direction of a strip point in metres (`x` along the strip, `z` along a face).
    fn dir_of(&self, x: f64, z: f64) -> [f64; 3] {
        let side = self.sphere.side;
        let f = ((x / side).floor().max(0.0) as usize).min(FACES - 1);
        self.sphere.dir_at(f, x - f as f64 * side, z)
    }

    /// Strip millimetres of a unit direction.
    fn strip_mm(&self, d: [f64; 3]) -> (i64, i64) {
        let (f, s, t) = self.sphere.locate(scale(d, self.sphere.radius));
        (
            step::round64((f as f64 * self.sphere.side + s) * 1000.0),
            step::round64(t * 1000.0),
        )
    }

    fn airs(&self, centres: &[WeatherCentre]) -> Vec<Air3> {
        centres
            .iter()
            .take(step::MAX_CENTRES)
            .map(|c| {
                let r = f64::from(c.radius_m.max(1));
                let hpa = f64::from(c.hpa_c) / 100.0 * step::strength(&self.recipe, c.age_ms);
                Air3 {
                    at: self.dir_of(c.x_mm as f64 / 1000.0, c.z_mm as f64 / 1000.0),
                    r2: r * r,
                    hpa,
                    k: -self.recipe.turn * hpa * 2.0 / r,
                }
            })
            .collect()
    }

    /// Pressure from the mean at every cell, hPa (the sum of `Globe::row`'s, alone).
    fn pressures(&self, airs: &[Air3], out: &mut Vec<f64>) {
        let radius = self.sphere.radius;
        out.clear();
        out.extend(self.frames.iter().map(|f| {
            airs.iter()
                .map(|a| {
                    let d = scale(sub(f[0], a.at), radius);
                    a.hpa * (a.r2 / (a.r2 + dot(d, d)))
                })
                .sum::<f64>()
        }));
    }

    /// The finished grid's `[humidity, cloud, warmth]` at a point on the sphere, blended
    /// between its four nearest cells, which may lie on other faces.
    fn blend(&self, d: [f64; 3]) -> [f64; 3] {
        let (f, s, t) = self.sphere.locate(scale(d, self.sphere.radius));
        let c = self.cell_m();
        let (fx, fz) = (s / c - 0.5, t / c - 0.5);
        let (ix, iz) = (fx.floor(), fz.floor());
        let (tx, tz) = (fx - ix, fz - iz);
        let n = self.n as i64;
        let w = self.strip();
        let mut v = [[0.0; 3]; 4];
        for (k, (a, b)) in [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().enumerate() {
            let (g, i, j) = across_cell(f, ix as i64 + a, iz as i64 + b, n);
            let cell = &self.cur[j as usize * w + g * self.n + i as usize];
            v[k] = [
                f64::from(cell[HUMID]),
                f64::from(cell[CLOUD]),
                f64::from(cell[TEMP]),
            ];
        }
        let mut out = [0.0; 3];
        for q in 0..3 {
            let lo = v[0][q] + (v[1][q] - v[0][q]) * tx;
            let hi = v[2][q] + (v[3][q] - v[2][q]) * tx;
            out[q] = lo + (hi - lo) * tz;
        }
        out
    }

    /// Strip row `z` of the next grid into `out` (`6 * n` cells).
    fn row(&self, z: usize, out: &mut [Cell], airs: &[Air3], day: f64) {
        let r = &self.recipe;
        let k = Rates::new(r, self.dt, day);
        let radius = self.sphere.radius;
        let (axis, rate) = spin(r, radius);
        let back = -rate * self.dt;
        let w = self.strip();
        for (x, cell) in out.iter_mut().enumerate() {
            let [p, es, et] = self.frames[z * w + x];
            // Pressure and the centres' wind at the cell (as `step::Airs::at`, on the sphere:
            // distances are chords, the turn is about the local up).
            let mut pressure = 0.0;
            let mut vc = [0.0; 3];
            for a in airs {
                let d = scale(sub(p, a.at), radius);
                let q = a.r2 / (a.r2 + dot(d, d));
                pressure += a.hpa * q;
                vc = sub(vc, scale(cross(p, d), a.k * q));
            }
            let v = add(scale(cross(scale(axis, rate), p), radius), vc);
            let from = unit(sub(turn(p, axis, back), scale(vc, self.dt / radius)));
            let carried = self.blend(from);
            let bg = f64::from(self.bg[z * w + x]);
            // Warmth the game holds (WLD-22); none: as before.
            let lift = self.held.lift(None, z * w + x);
            *cell = step::local(
                r,
                &k,
                day,
                (pressure, [dot(v, es), dot(v, et)]),
                (bg, lift),
                carried,
            );
        }
    }
}

/// Checks a `WorldWeather` value (cells and period).
pub fn check(value: &mut dyn Reflect) -> std::result::Result<(), String> {
    let Some(w) = value.downcast_mut::<WorldWeather>() else {
        return Err("a value of another type was given for `WorldWeather`".into());
    };
    if !(1..=MAX_FACE_CELLS).contains(&w.cells) {
        return Err(format!("`cells` must be 1 to {MAX_FACE_CELLS} along a face side"));
    }
    if w.period == 0 {
        return Err("`period` must be at least 1 tick".into());
    }
    Ok(())
}

fn bad(id: u64, m: String) -> Diagnostic {
    Diagnostic::error(codes::SETTINGS, m)
        .entity(id)
        .component("WorldWeather")
}

/// Builds every world's weather from its components and adds the slow system (module init).
pub(crate) fn init(world: &mut World) -> Result<()> {
    world.remove_resource::<Globes>();
    let Some(mut q) = world.try_query::<(
        Entity,
        &SceneId,
        &WorldWeather,
        Option<&RoundWorld>,
        Option<&Transform>,
        Option<&WorldWeatherState>,
        Option<&crate::warmth::WorldWeatherWarmth>,
    )>() else {
        return Ok(());
    };
    type Found = (
        Entity,
        u64,
        WorldWeather,
        Option<RoundWorld>,
        [f64; 3],
        Option<WorldWeatherState>,
        Option<crate::warmth::WorldWeatherWarmth>,
    );
    let mut found: Vec<Found> = q
        .iter(world)
        .map(|(e, id, w, rw, t, st, held)| {
            let c = t.map_or([0.0; 3], |t| {
                [
                    f64::from(t.translation.x),
                    f64::from(t.translation.y),
                    f64::from(t.translation.z),
                ]
            });
            (e, id.0, w.clone(), rw.copied(), c, st.cloned(), held.cloned())
        })
        .collect();
    if found.is_empty() {
        return Ok(());
    }
    found.sort_by_key(|f| f.1);
    let dir = world
        .get_resource::<engine_core::module::SceneDir>()
        .map(|d| d.0.clone())
        .unwrap_or_default();
    let tick_dt = f64::from(world.get_resource::<FixedStep>().map_or(1.0 / 60.0, |f| f.dt));
    let period = found[0].2.period;
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    // Read once, so the loop below may lend the world out (the calm bodies' first search).
    let hours = world.get_resource::<TimeOfDay>().map(|t| f64::from(t.hours));
    let day = |r: &Recipe| hours.map_or(0, |h| step::round(step::day_warmth(h, r.day_swing) * 100.0));
    let mut errors = Vec::new();
    let mut globes = Globes::default();
    let mut states: Vec<(Entity, WorldWeatherState)> = Vec::new();
    let mut counted: Vec<Entity> = Vec::new();
    for (entity, id, w, rw, _centre, st, held) in found {
        let mut v = w.clone();
        if let Err(m) = check(&mut v) {
            errors.push(bad(id, m));
            continue;
        }
        let Some(rw) = rw else {
            errors.push(
                bad(
                    id,
                    "`WorldWeather` needs a `RoundWorld` on the same entity".into(),
                )
                .fix(
                    "add RoundWorld to the world's entity, or use the `Weather` resource for one flat world",
                ),
            );
            continue;
        };
        if !(rw.radius_m.is_finite() && rw.radius_m > 0.0) {
            errors.push(bad(id, format!("RoundWorld.radius_m is {}", rw.radius_m)));
            continue;
        }
        if w.period != period {
            errors.push(bad(
                id,
                format!(
                    "every world's weather takes one `period`: {} here, {period} on the first",
                    w.period
                ),
            ));
            continue;
        }
        let recipe = match crate::load_recipe(&w.recipe, &dir) {
            Ok(r) => r,
            Err(e) => {
                errors.extend(e.0.into_iter().map(|d| d.entity(id).component("WorldWeather")));
                continue;
            }
        };
        let n = w.cells as usize;
        let radius = f64::from(rw.radius_m);
        let mut g = Globe {
            entity,
            n,
            sphere: Sphere::new(radius, radius * std::f64::consts::FRAC_PI_2),
            cur: vec![[0; 6]; FACES * n * n],
            next: vec![[0; 6]; FACES * n * n],
            bg: Vec::new(),
            frames: Vec::new(),
            dt: f64::from(w.period) * tick_dt * recipe.time_scale,
            recipe,
            seed: w.seed,
            dirty: false,
            grid_map: std::sync::Mutex::new(None),
            held: crate::warmth::Held::default(),
            water: None,
            press: Vec::new(),
        };
        make_frames(&mut g);
        if let Err(m) = crate::warmth::load_round(held.as_ref(), &mut g) {
            errors.push(
                Diagnostic::error(codes::WARMTH, format!("the held warmth cannot be read: {m}"))
                    .entity(id)
                    .component("WorldWeatherWarmth")
                    .fix("remove WorldWeatherWarmth, or set it again with weather_set"),
            );
            continue;
        }
        let state = match st {
            Some(s) if s.pass > 0 || !s.rows.is_empty() => {
                if let Err(m) = restore(&mut g, &s) {
                    errors.push(
                        Diagnostic::error(codes::STATE, format!("the saved weather cannot be read: {m}"))
                            .entity(id)
                            .component("WorldWeatherState")
                            .fix("remove WorldWeatherState to start the weather afresh"),
                    );
                    continue;
                }
                s
            }
            Some(s) => {
                calm(&mut g, &s.centres);
                s
            }
            None => {
                let d = day(&g.recipe);
                fresh(&mut g, d)
            }
        };
        rows(&g, &state, 0, state.row as usize, &jobs).apply(&mut g);
        // Counted water (WLD-23) from the finished grid's humidity or its saved stores.
        match crate::water::load_round(world, &g, id) {
            Ok(c) => {
                // The carry of the pass under way, planned as its start planned it and
                // caught up to the saved row (those sub-steps are in the saved stores).
                g.water = c;
                crate::water::plan_round(&mut g);
                if let Some(c) = g.water.as_mut() {
                    c.skip_to(state.row as usize, g.n);
                    let n = g.n as u32;
                    let grid = engine_core::module::BulkGrid {
                        origin: [0, 0],
                        cell_m: 0,
                        n: [6 * n, n],
                        faces: n,
                        calm: c.calm,
                    };
                    crate::water::prepare(world, c, &grid);
                }
            }
            Err(m) => {
                errors.push(
                    Diagnostic::error(codes::WATER, format!("the counted water cannot be read: {m}"))
                        .entity(id)
                        .component("WorldWeatherWaterState")
                        .fix("remove WorldWeatherWaterState to start the counted water from the humidity"),
                );
                continue;
            }
        }
        if g.water.is_some()
            && world
                .get::<crate::water::WorldWeatherWaterState>(entity)
                .is_none()
        {
            counted.push(entity);
        }
        states.push((entity, state));
        globes.list.insert(id, g);
    }
    if !errors.is_empty() {
        return Err(Errors(errors));
    }
    for (e, s) in states {
        world.entity_mut(e).insert(s);
    }
    for e in counted {
        world
            .entity_mut(e)
            .insert(crate::water::WorldWeatherWaterState::default());
    }
    world.insert_resource(globes);
    if !world.contains_resource::<Jobs>() {
        world.insert_resource(Jobs::shared());
    }
    SlowRegistry::add(
        world,
        SlowSystem {
            name: SLOW_NAME,
            period: u64::from(period),
            units,
            run: slice,
        },
    )
    .map_err(|m| Errors::from(Diagnostic::error(codes::SETTINGS, m)))?;
    Ok(())
}

fn make_frames(g: &mut Globe) {
    let (n, c) = (g.n, g.cell_m());
    let w = g.strip();
    let mut frames = Vec::with_capacity(w * n);
    let mut bg = Vec::with_capacity(w * n);
    let seed = (g.seed ^ (g.seed >> 32)) as u32;
    let r = &g.recipe;
    for z in 0..n {
        for x in 0..w {
            let (f, i) = (x / n, x % n);
            let p = g.sphere.dir_at(f, (i as f64 + 0.5) * c, (z as f64 + 0.5) * c);
            let ax = engine_core::round::AXES[f];
            let along = |a: [i8; 3]| {
                let a = a.map(f64::from);
                unit(sub(a, scale(p, dot(a, p))))
            };
            frames.push([p, along(ax[1]), along(ax[2])]);
            let q = scale(p, g.sphere.radius / r.noise_m);
            let v = noise::fbm3(noise::Kind::Gradient, seed, q, 3.0, 2.0, 0.5);
            bg.push(step::round(
                (r.humidity + r.humidity_noise * v).clamp(0.0, 1000.0),
            ));
        }
    }
    g.frames = frames;
    g.bg = bg;
}

/// Every cell calm: background humidity, no cloud or rain, base warmth, the centres' wind.
fn calm(g: &mut Globe, centres: &[WeatherCentre]) {
    let airs = g.airs(centres);
    let radius = g.sphere.radius;
    let (axis, rate) = spin(&g.recipe, radius);
    for (i, cell) in g.cur.iter_mut().enumerate() {
        let [p, es, et] = g.frames[i];
        let mut v = scale(cross(scale(axis, rate), p), radius);
        for a in &airs {
            let d = scale(sub(p, a.at), radius);
            let q = a.r2 / (a.r2 + dot(d, d));
            v = sub(v, scale(cross(p, d), a.k * q));
        }
        *cell = [
            step::round(dot(v, es) * 1000.0),
            step::round(dot(v, et) * 1000.0),
            0,
            0,
            step::round(g.recipe.temperature * 100.0),
            g.bg[i],
        ];
    }
    g.dirty = true;
}

fn new_centre(g: &Globe, spawned: u64, age_ms: u64) -> WeatherCentre {
    let h = crate::mix(g.seed, spawned);
    let r = &g.recipe;
    let side = g.sphere.side;
    let face = ((crate::unit(h, 1) * FACES as f64) as usize).min(FACES - 1);
    let sign = if h & 1 == 0 { -1.0 } else { 1.0 };
    WeatherCentre {
        x_mm: step::round64((face as f64 * side + side * crate::unit(h, 50)) * 1000.0),
        z_mm: step::round64(side * crate::unit(h, 25) * 1000.0),
        hpa_c: step::round(sign * r.centre_hpa * (0.5 + 0.5 * crate::unit(h, 40)) * 100.0),
        radius_m: step::round(r.centre_radius_m * (0.6 + 0.8 * crate::unit(h, 16))),
        age_ms,
    }
}

fn fresh(g: &mut Globe, day_c: i32) -> WorldWeatherState {
    let n = u64::from(g.recipe.centres);
    let life_ms = g.recipe.centre_life_s * 1000.0;
    let centres: Vec<WeatherCentre> = (0..n)
        .map(|i| new_centre(g, i, step::round64(life_ms * i as f64 / n as f64).max(0) as u64))
        .collect();
    calm(g, &centres);
    WorldWeatherState {
        spawned: n,
        day_c,
        centres,
        ..WorldWeatherState::default()
    }
}

fn restore(g: &mut Globe, s: &WorldWeatherState) -> std::result::Result<(), String> {
    let want = codec::blocks(g.n);
    if s.rows.len() != want {
        return Err(format!("{} row blocks for a grid that has {want}", s.rows.len()));
    }
    let mut seen = vec![false; want];
    let w = g.strip();
    for text in &s.rows {
        let b = codec::decode(&mut g.cur, w, text)?;
        if std::mem::replace(&mut seen[b], true) {
            return Err(format!("block {b} is there twice"));
        }
    }
    if s.row as usize > g.n {
        return Err(format!("`row` {} is past the last row", s.row));
    }
    if s.centres.len() > step::MAX_CENTRES || s.pending.len() > crate::MAX_PENDING {
        return Err("too many centres or paints".into());
    }
    Ok(())
}

/// Rows of the next grid worked out from the finished one, to be written in.
struct Rows {
    from: usize,
    cells: Vec<Cell>,
}

impl Rows {
    fn apply(self, g: &mut Globe) {
        let w = g.strip();
        g.next[self.from * w..self.from * w + self.cells.len()].copy_from_slice(&self.cells);
    }
}

/// Strip rows `from..to` of the next grid. Each row reads only the finished grid, so threads
/// cannot change a bit.
fn rows(g: &Globe, s: &WorldWeatherState, from: usize, to: usize, jobs: &Jobs) -> Rows {
    let w = g.strip();
    let mut cells = vec![[0; 6]; to.saturating_sub(from) * w];
    if from < to {
        let airs = g.airs(&s.centres);
        let day = f64::from(s.day_c) / 100.0;
        jobs.for_each_chunk_mut(&mut cells, w, |i, out| g.row(from + i, out, &airs, day));
    }
    Rows { from, cells }
}

fn units(world: &World) -> u64 {
    world
        .get_resource::<Globes>()
        .map_or(0, |g| g.list.values().map(|g| g.n as u64).sum())
}

/// The slow system's slice: units are the strip rows of every world in scene id order.
fn slice(world: &mut World, from: u64, to: u64) {
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    let Some(mut globes) = world.remove_resource::<Globes>() else {
        return;
    };
    let day_hours = world.get_resource::<TimeOfDay>().map(|t| f64::from(t.hours));
    let mut start = 0u64;
    let mut ended = false;
    for g in globes.list.values_mut() {
        let end = start + g.n as u64;
        let (a, b) = (from.max(start), to.min(end));
        // The grids are out of the world, so the state can be borrowed from it in place.
        if a < b
            && let Some(mut st) = world.get_mut::<WorldWeatherState>(g.entity)
        {
            let s: &mut WorldWeatherState = &mut st;
            let (ra, rb) = ((a - start) as usize, (b - start) as usize);
            rows(g, s, ra, rb, &jobs).apply(g);
            s.row = rb as u32;
            ended = rb == g.n;
            // Counted water's carry follows the rows (the pass's end runs the rest), and the
            // rows just worked out owe their evaporation now.
            if !ended && crate::water::carry_round_to(g, rb) {
                g.dirty = true;
            }
            if crate::water::owe_round(world, g, ra, rb) {
                g.dirty = true;
            }
        }
        if ended {
            // Counted water (WLD-23) on the new grid before it is swapped in: it trades with
            // the fluid field, so it needs the world, and the state only for the centres.
            if g.water.is_some() {
                let airs = world
                    .get::<WorldWeatherState>(g.entity)
                    .map(|s| g.airs(&s.centres))
                    .unwrap_or_default();
                // The scratch is lent out while the grid is borrowed mutably (no allocation).
                let mut press = std::mem::take(&mut g.press);
                g.pressures(&airs, &mut press);
                crate::water::finish_round(world, g, &press);
                g.press = press;
            }
            if let Some(mut st) = world.get_mut::<WorldWeatherState>(g.entity) {
                finish(g, &mut st, day_hours);
            }
            crate::water::plan_round(g);
        }
        // The changes to the held warmth that waited for this pass to end (WLD-22).
        if std::mem::take(&mut ended) {
            crate::warmth::finish_round(world, g);
        }
        start = end;
    }
    world.insert_resource(globes);
}

/// Ends a world's pass: swap, centres, day, queued paints.
fn finish(g: &mut Globe, s: &mut WorldWeatherState, day_hours: Option<f64>) {
    std::mem::swap(&mut g.cur, &mut g.next);
    s.pass += 1;
    s.row = 0;
    move_centres(g, s);
    s.day_c = day_hours.map_or(0, |h| {
        step::round(step::day_warmth(h, g.recipe.day_swing) * 100.0)
    });
    for p in std::mem::take(&mut s.pending) {
        paint_cells(g, &p);
    }
    g.dirty = true;
}

fn move_centres(g: &Globe, s: &mut WorldWeatherState) {
    let (axis, rate) = spin(&g.recipe, g.sphere.radius);
    let life_ms = g.recipe.centre_life_s * 1000.0;
    let dt_ms = step::round64(g.dt * 1000.0).max(0) as u64;
    for i in 0..s.centres.len() {
        let c = s.centres[i];
        let d = turn(
            g.dir_of(c.x_mm as f64 / 1000.0, c.z_mm as f64 / 1000.0),
            axis,
            rate * g.dt,
        );
        let (x, z) = g.strip_mm(d);
        let age = c.age_ms + dt_ms;
        s.centres[i] = if age as f64 >= life_ms {
            let n = new_centre(g, s.spawned, 0);
            s.spawned += 1;
            n
        } else {
            WeatherCentre {
                x_mm: x,
                z_mm: z,
                age_ms: age,
                ..c
            }
        };
    }
}

/// Writes a paint (a circle in strip metres) into the cells of its centre's face.
fn paint_cells(g: &mut Globe, p: &WeatherPending) -> u64 {
    if p.shape != 0 || p.area.len() != 3 {
        return 0;
    }
    let (x, z, r) = (p.area[0], p.area[1], p.area[2]);
    let c = g.cell_m();
    let n = g.n;
    let w = g.strip();
    let face = ((x / g.sphere.side).floor().max(0.0) as usize).min(FACES - 1);
    let mut count = 0;
    for j in 0..n {
        for i in 0..n {
            let (cx, cz) = ((face * n + i) as f64 * c + 0.5 * c, (j as f64 + 0.5) * c);
            if (cx - x) * (cx - x) + (cz - z) * (cz - z) > r * r {
                continue;
            }
            let cell = &mut g.cur[j * w + face * n + i];
            for (q, v) in p.values.iter().enumerate().take(6) {
                if p.mask & (1 << q) != 0 {
                    cell[q] = *v;
                }
            }
            count += 1;
        }
    }
    g.dirty = true;
    count
}

/// Writes every world's changed grid into its state (before the world is read as a scene).
pub(crate) fn flush(world: &mut World) {
    let Some(mut globes) = world.remove_resource::<Globes>() else {
        return;
    };
    for g in globes.list.values_mut() {
        if !g.dirty {
            continue;
        }
        let pass = world.get::<WorldWeatherState>(g.entity).map_or(0, |s| s.pass);
        if pass == 0 {
            continue;
        }
        g.dirty = false;
        let w = g.strip();
        let rows: Vec<String> = (0..codec::blocks(g.n))
            .map(|b| codec::encode(&g.cur, w, b))
            .collect();
        if let Some(mut s) = world.get_mut::<WorldWeatherState>(g.entity) {
            s.rows = rows;
        }
        if let Some(next) = crate::water::saved_round(g)
            && let Some(mut s) = world.get_mut::<crate::water::WorldWeatherWaterState>(g.entity)
            && *s != next
        {
            *s = next;
        }
    }
    world.insert_resource(globes);
}

/// The world weather to read: `world` by scene id, or the lowest.
fn pick(globes: &Globes, w: Option<u64>) -> Option<(u64, &Globe)> {
    match w {
        Some(id) => globes.list.get(&id).map(|g| (id, g)),
        None => globes.list.iter().next().map(|(i, g)| (*i, g)),
    }
}

/// The cell at `(s, t)` metres on face `face` of a world's weather (the lowest world
/// without `world`), from the last finished pass. Wind is along the face's own axes.
pub fn sample_face(world: &World, w: Option<u64>, face: usize, s: f64, t: f64) -> Option<WeatherSample> {
    let globes = world.get_resource::<Globes>()?;
    let (_, g) = pick(globes, w)?;
    if face >= FACES {
        return None;
    }
    let c = g.cell_m();
    let (i, j) = ((s / c).floor(), (t / c).floor());
    if !(i >= 0.0 && j >= 0.0 && (i as usize) < g.n && (j as usize) < g.n) {
        return None;
    }
    Some(cell_sample(
        g.cur[j as usize * g.strip() + face * g.n + i as usize],
    ))
}

/// The world weather of round world `e`, for [`engine_core::weather::WorldWeatherAccess`].
fn of_entity(world: &World, e: Entity) -> Option<&Globe> {
    world
        .get_resource::<Globes>()?
        .list
        .values()
        .find(|g| g.entity == e)
}

/// Cells along a face side of round world `e`'s weather (`WorldWeatherAccess::cells`).
pub(crate) fn access_cells(world: &World, e: Entity) -> Option<u32> {
    of_entity(world, e).map(|g| g.n as u32)
}

/// The cell at fractions `(u, v)` of face `face` of round world `e`'s weather
/// (`WorldWeatherAccess::sample`), from the last finished pass.
pub(crate) fn access_sample(world: &World, e: Entity, face: usize, u: f64, v: f64) -> Option<WeatherSample> {
    let g = of_entity(world, e)?;
    let n = g.n as f64;
    if face >= FACES || !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return None;
    }
    // A fraction of exactly 1 is the far edge's last cell.
    let (i, j) = ((u * n).min(n - 1.0) as usize, (v * n).min(n - 1.0) as usize);
    Some(cell_sample(g.cur[j * g.strip() + face * g.n + i]))
}

/// [`engine_core::weather::WorldWeatherAccess::paint`]: the same values and limits as the
/// flat grid's paint. Before the first pass ends the paint waits in the state, since the grid
/// is not saved until then.
pub(crate) fn access_paint(
    world: &mut World,
    e: Entity,
    face: usize,
    at: [f64; 2],
    radius: f64,
    values: &[Option<i32>; 6],
) -> std::result::Result<u64, String> {
    let inside = |v: f64| (0.0..=1.0).contains(&v);
    if face >= FACES || !inside(at[0]) || !inside(at[1]) || !radius.is_finite() {
        return Err("a face is 0 to 5, its fractions 0 to 1 and the radius finite".into());
    }
    let (id, n, side) = world
        .get_resource::<Globes>()
        .and_then(|g| g.list.iter().find(|(_, g)| g.entity == e))
        .map(|(id, g)| (*id, g.n, g.sphere.side))
        .ok_or("that world has no weather")?;
    let mut values = *values;
    for q in [CLOUD, HUMID] {
        values[q] = values[q].map(|v| v.clamp(0, 1000));
    }
    values[RAIN] = values[RAIN].map(|v| v.max(0));
    let c = side / n as f64;
    let (mut x, mut z) = (at[0] * side, at[1] * side);
    let mut radius = radius.max(0.0);
    if radius == 0.0 {
        // The one cell under the point: aim at its centre, and reach nothing else.
        let centre = |v: f64| ((v / c).floor().min(n as f64 - 1.0) + 0.5) * c;
        (x, z, radius) = (centre(x), centre(z), c * 1e-3);
    }
    let first = world.get::<WorldWeatherState>(e).is_some_and(|s| s.pass == 0);
    if !first {
        return paint_face(world, Some(id), face, [x, z], radius, values);
    }
    let mut mask = 0;
    let mut v = vec![0; 6];
    for (q, value) in values.iter().enumerate() {
        if let Some(value) = value {
            mask |= 1 << q;
            v[q] = *value;
        }
    }
    let mut s = world
        .get_mut::<WorldWeatherState>(e)
        .ok_or("the world has no weather state")?;
    if s.pending.len() >= crate::MAX_PENDING {
        return Err(format!(
            "{} paints already wait for the end of the pass",
            crate::MAX_PENDING
        ));
    }
    s.pending.push(WeatherPending {
        shape: 0,
        area: vec![face as f64 * side + x, z, radius],
        values: v,
        mask,
    });
    Ok(((std::f64::consts::PI * radius * radius) / (c * c)).ceil() as u64)
}

/// Round world `e`'s weather as a grid of `n` cells a face, each face with a ring of the cells
/// across its edges (`WorldWeatherAccess::grid`): rows of six faces of `n + 2` cells, `n + 2`
/// rows, into `out`. False when `e` has no weather.
pub(crate) fn access_grid(world: &World, e: Entity, n: usize, out: &mut Vec<WeatherSample>) -> bool {
    let Some(g) = of_entity(world, e) else {
        return false;
    };
    let n = n.max(1);
    // A poisoned lock only means a reader panicked mid-build: build the map again.
    let mut map = g.grid_map.lock().unwrap_or_else(|p| p.into_inner());
    if map.as_ref().is_none_or(|m| m.0 != n) {
        *map = Some((n, grid_map(g.n, n, g.strip())));
    }
    out.clear();
    if let Some((_, m)) = map.as_ref() {
        out.extend(m.iter().map(|k| cell_sample(g.cur[*k as usize])));
    }
    true
}

/// The weather cell each cell of a drawing grid of `n` cells a face reads (see
/// [`access_grid`]): a cell's centre in fractions of its face, the ring past 0 and 1 carried
/// onto the face it lies on.
fn grid_map(nw: usize, n: usize, strip: usize) -> Vec<u32> {
    let rows = n + 2;
    let unit = Sphere::new(1.0, 1.0);
    let mut m = Vec::with_capacity(FACES * rows * rows);
    for j in 0..rows {
        for i in 0..FACES * rows {
            let (f, a) = (i / rows, i % rows);
            let (u, v) = ((a as f64 - 0.5) / n as f64, (j as f64 - 0.5) / n as f64);
            let (f, u, v) = if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                (f, u, v)
            } else {
                unit.locate(unit.dir_at(f, u, v))
            };
            let w = nw as f64;
            let (ci, cj) = ((u * w).min(w - 1.0) as usize, (v * w).min(w - 1.0) as usize);
            m.push((cj * strip + f * nw + ci) as u32);
        }
    }
    m
}

fn cell_sample(cell: Cell) -> WeatherSample {
    WeatherSample {
        wind: [cell[WX], cell[WZ]],
        cloud: cell[CLOUD],
        rain: cell[RAIN],
        temperature: cell[TEMP],
        humidity: cell[HUMID],
        snow: cell[TEMP] <= 0 && cell[RAIN] > 0,
    }
}

/// The cell over a point in the world (metres; the world's centre is its entity's
/// translation at load), from the last finished pass of world `w` (the lowest without it).
pub fn sample_at(world: &World, w: Option<u64>, p: [f64; 3]) -> Option<WeatherSample> {
    let globes = world.get_resource::<Globes>()?;
    let (id, g) = pick(globes, w)?;
    let centre = world.get::<Transform>(g.entity).map_or([0.0; 3], |t| {
        [
            f64::from(t.translation.x),
            f64::from(t.translation.y),
            f64::from(t.translation.z),
        ]
    });
    let (f, s, t) = g.sphere.locate(sub(p, centre));
    sample_face(world, Some(id), f, s, t)
}

/// Queues a paint of a world's weather: a circle of `radius` metres round `(s, t)` on
/// `face`, values per quantity (wind X, wind Z, cloud, rain, warmth, humidity; `None` keeps
/// it), written at the end of the pass under way (or at once before the first row). Returns
/// the cells it covers.
pub fn paint_face(
    world: &mut World,
    w: Option<u64>,
    face: usize,
    at: [f64; 2],
    radius: f64,
    values: [Option<i32>; 6],
) -> std::result::Result<u64, String> {
    let mut globes = world
        .remove_resource::<Globes>()
        .ok_or_else(|| "the scene has no world weather".to_string())?;
    let out = (|| {
        let id = match w {
            Some(id) => id,
            None => *globes.list.keys().next().ok_or("no world weather")?,
        };
        let g = globes
            .list
            .get_mut(&id)
            .ok_or_else(|| format!("entity {id} has no world weather"))?;
        if face >= FACES {
            return Err(format!("face {face}: a round world has faces 0 to 5"));
        }
        let mut mask = 0;
        let mut v = vec![0; 6];
        for (q, x) in values.iter().enumerate() {
            if let Some(x) = x {
                mask |= 1 << q;
                v[q] = *x;
            }
        }
        let p = WeatherPending {
            shape: 0,
            area: vec![face as f64 * g.sphere.side + at[0], at[1], radius.max(0.0)],
            values: v,
            mask,
        };
        let mut s = world
            .get_mut::<WorldWeatherState>(g.entity)
            .ok_or("the world has no weather state")?;
        if s.row == 0 {
            Ok(paint_cells(g, &p))
        } else if s.pending.len() >= crate::MAX_PENDING {
            Err(format!(
                "{} paints already wait for the end of the pass",
                crate::MAX_PENDING
            ))
        } else {
            s.pending.push(p);
            let c = g.cell_m();
            Ok(((std::f64::consts::PI * radius * radius) / (c * c)).ceil() as u64)
        }
    })();
    world.insert_resource(globes);
    out
}

/// A short view of every world's weather: `(world id, cells a face, pass, centres)`.
pub fn worlds(world: &World) -> Vec<(u64, usize, u64, usize)> {
    let Some(globes) = world.get_resource::<Globes>() else {
        return Vec::new();
    };
    globes
        .list
        .iter()
        .map(|(id, g)| {
            let s = world.get::<WorldWeatherState>(g.entity);
            (
                *id,
                g.n,
                s.map_or(0, |s| s.pass),
                s.map_or(0, |s| s.centres.len()),
            )
        })
        .collect()
}

/// What a world's weather holds, as [`crate::totals`] for the flat field: `[cells, mean
/// cloud, rain mm3/s (nominal cell area), raining cells, mean warmth]`, with `[cells a face
/// side, cell metres, passes, rows of this pass, paints waiting]`.
pub fn totals(world: &World, w: Option<u64>) -> Option<(u64, [i64; 5], [u64; 5])> {
    let globes = world.get_resource::<Globes>()?;
    let (id, g) = pick(globes, w)?;
    let s = world.get::<WorldWeatherState>(g.entity)?;
    let n = g.cur.len().max(1) as i64;
    let c = g.cell_m();
    let area = (c * c) as i64;
    let mut t = [g.cur.len() as i64, 0, 0, 0, 0];
    for c in &g.cur {
        t[1] += i64::from(c[CLOUD]);
        t[2] = t[2].saturating_add(i64::from(c[RAIN]).saturating_mul(area));
        t[3] += i64::from(c[RAIN] > 0);
        t[4] += i64::from(c[TEMP]);
    }
    t[1] /= n;
    t[4] /= n;
    let size = [
        g.n as u64,
        c.round() as u64,
        s.pass,
        u64::from(s.row),
        s.pending.len() as u64,
    ];
    Some((id, t, size))
}

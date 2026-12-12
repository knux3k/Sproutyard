//! World recipes (package WLD-18, decision 0582): a whole world from one seed file.
//!
//! A `<name>.world.json` holds a seed and a few short stages: land and sea, relief, climate,
//! surface layers, starting amounts for ground stores and scatter rules. [`WorldRecipe`] on
//! the entity that has `TerrainTiles` names the file; tiles without a tile file are then made
//! from the recipe instead of the tiles' `noise`, heights and layer weights both.
//!
//! - Every stage is a pure function of the seed and a place (`+ - * /` and `libm` in `f64`),
//!   so any tile is made alone, in any order, on any thread, with the same bytes.
//! - What needs a wide view works on one coarse grid for the whole world, made once per
//!   recipe ([`Prepared`]) and kept in a bounded cache: the sea level's noise threshold (so
//!   the land's share is what the recipe asks), the shaping passes (slope erosion; a tile adds
//!   the change, read bilinearly) and the wet and dry sides (air from the usual wind loses
//!   water over land and on every climb).
//! - A place is `[x, 0, z]` metres from the ground's corner on flat ground, or the unit
//!   direction from the planet's centre on a round world (WLD-15).
//! - A tile made from a recipe is stored only once it is edited (decision 0376): edits are
//!   kept as differences from the recipe's bytes. The file's hash is written into
//!   [`WorldRecipe::hash`], so the scene and the save carry it; a load that finds a different
//!   file reports `world_recipe_changed`.
//!
//! Ownership in C terms: [`Recipe`] is the parsed file (owned strings and small vectors).
//! [`Prepared`] owns the recipe and the coarse arrays; it is shared read-only through an
//! `Arc` by the tile set, the ground stores and the climate seam, so tiles built on several
//! threads borrow the same arrays without copying them.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::noise::{Kind, fbm2, fbm3};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI};

/// The recipe format's version.
pub const VERSION: u32 = 1;
/// Coarse cells along the long side when the recipe names none.
pub const DEFAULT_COARSE: u32 = 256;
/// Most coarse cells along a side.
pub const MAX_COARSE: u32 = 1024;
/// Most climates, layer rules, store rules and scatter rules.
pub const MAX_CLIMATES: usize = 8;
pub const MAX_LAYER_RULES: usize = 16;
pub const MAX_STORE_RULES: usize = 8;
pub const MAX_SCATTER_RULES: usize = 16;
/// Most shaping passes.
pub const MAX_PASSES: u32 = 64;
/// Prepared recipes kept by the terrain module; the oldest goes first.
pub const CACHE: usize = 4;
/// The climate of a place no climate rule covers.
pub const NO_CLIMATE: u8 = u8::MAX;

/// Names a world recipe file for the `TerrainTiles` on the same entity.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct WorldRecipe {
    /// `<name>.world.json`, relative to the scene (or absolute).
    pub file: String,
    /// Written by the module: the hash of the file the world was made from (16 hex digits).
    /// Leave it empty.
    pub hash: String,
}

/// The parsed file. Every stage but `world` has defaults, so a short file is a whole world.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub version: u32,
    pub seed: u32,
    pub world: WorldSize,
    /// Coarse cells along the long side (16 to 1024).
    #[serde(default = "default_coarse")]
    pub coarse: u32,
    #[serde(default)]
    pub land: Land,
    #[serde(default)]
    pub relief: Relief,
    #[serde(default)]
    pub climate: Climate,
    /// Named climates, first match wins; a place no rule covers has none.
    #[serde(default)]
    pub climates: Vec<ClimateRule>,
    /// Surface layers, first match wins; a place no rule covers is layer 0.
    #[serde(default)]
    pub layers: Vec<LayerRule>,
    /// Starting amounts for ground stores of the same name (WLD-16).
    #[serde(default)]
    pub stores: Vec<StoreRule>,
    /// Where scatters that name a rule (`ScatterClimate`) may place copies.
    #[serde(default)]
    pub scatter: Vec<ScatterRule>,
    /// Ranges the preview numbers must stay inside; `world_recipe_check` names a stage that
    /// leaves them.
    #[serde(default)]
    pub expect: Expect,
}

fn default_coarse() -> u32 {
    DEFAULT_COARSE
}

/// One of the two: a flat world of `size_m`, or a round one of `radius_m`.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub struct WorldSize {
    pub size_m: Option<[f64; 2]>,
    pub radius_m: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Land {
    /// Share of the world above the sea, 0 to 1.
    pub share: f64,
    /// Size of the continents, metres.
    pub wavelength_m: f64,
    /// The sea's surface above the ground's zero, metres.
    pub sea_level_m: f64,
    /// Lowland above the sea far from the coast, metres.
    pub high_m: f64,
    /// Deepest sea far from the coast, metres.
    pub depth_m: f64,
}

impl Default for Land {
    fn default() -> Self {
        Land {
            share: 0.4,
            wavelength_m: 8000.0,
            sea_level_m: 100.0,
            high_m: 40.0,
            depth_m: 60.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Relief {
    /// Height of mountain ranges on land, metres (0: none).
    pub ranges_m: f64,
    pub range_wavelength_m: f64,
    /// Small hills everywhere, metres.
    pub detail_m: f64,
    pub detail_wavelength_m: f64,
    /// Shaping passes on the coarse grid: slopes steeper than `talus_deg` slide down.
    pub passes: u32,
    pub talus_deg: f64,
}

impl Default for Relief {
    fn default() -> Self {
        Relief {
            ranges_m: 0.0,
            range_wavelength_m: 3000.0,
            detail_m: 2.0,
            detail_wavelength_m: 150.0,
            passes: 0,
            talus_deg: 35.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Climate {
    /// Warmth runs along `x`, `z`, `latitude` (round worlds) or `none`.
    pub axis: String,
    /// Warmth at the start and at the end of the axis at sea level, degrees C (latitude:
    /// equator, then pole).
    pub warm_c: [f64; 2],
    /// Degrees C lost per km above the sea.
    pub lapse_c_per_km: f64,
    /// Where the usual wind comes from: `west` (-X), `east`, `south` (-Z), `north`; a round
    /// world takes `west` or `east`.
    pub wind_from: String,
    /// Humidity of air off the sea, thousandths.
    pub wet: f64,
    /// How fast air dries over land: 1 loses about two thirds of its water over 50 km of
    /// plain, or on a 400 m climb.
    pub rain_out: f64,
}

impl Default for Climate {
    fn default() -> Self {
        Climate {
            axis: "none".into(),
            warm_c: [15.0, 15.0],
            lapse_c_per_km: 6.5,
            wind_from: "west".into(),
            wet: 800.0,
            rain_out: 1.0,
        }
    }
}

/// A climate covers places whose warmth and wetness are in its ranges (both inclusive).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClimateRule {
    pub name: String,
    #[serde(default)]
    pub warm_c: Option<[f64; 2]>,
    #[serde(default)]
    pub wet: Option<[f64; 2]>,
}

/// Conditions shared by layer, store and scatter rules. A missing one passes.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Where {
    /// Height above the sea, metres (below 0 is under it).
    pub height_m: Option<[f64; 2]>,
    pub slope_deg: Option<[f64; 2]>,
    pub warm_c: Option<[f64; 2]>,
    pub wet: Option<[f64; 2]>,
    /// The place's climate is one of these.
    pub climates: Vec<String>,
    /// The place's layer is one of these (not for layer rules).
    pub layers: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerRule {
    /// 0 to 3: the `TerrainTiles` layer.
    pub layer: u32,
    #[serde(default, rename = "where")]
    pub at: Where,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreRule {
    /// The ground store this starts (by name).
    pub store: String,
    /// Units per store cell where the rule holds (times noise when `wavelength_m` > 0).
    pub amount: u32,
    #[serde(default)]
    pub wavelength_m: f64,
    #[serde(default, rename = "where")]
    pub at: Where,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScatterRule {
    /// The name a `ScatterClimate` gives.
    pub rule: String,
    #[serde(default, rename = "where")]
    pub at: Where,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Expect {
    /// Share of the world above the sea.
    pub land: Option<[f64; 2]>,
    /// Share of the land per climate (`other` for none).
    pub climates: BTreeMap<String, [f64; 2]>,
    /// Share of the world per layer (`"0"` to `"3"`).
    pub layers: BTreeMap<String, [f64; 2]>,
}

/// Which way warmth runs.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Axis {
    None,
    X,
    Z,
    Latitude,
}

/// Where the usual wind comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Wind {
    West,
    East,
    South,
    North,
}

/// A rule's conditions, checked once and with climate names turned into indices.
#[derive(Debug, Clone, PartialEq)]
struct Filter {
    height: Option<[f64; 2]>,
    slope: Option<[f64; 2]>,
    warm: Option<[f64; 2]>,
    wet: Option<[f64; 2]>,
    /// Bit per climate index; bit 8 is "none". 0: any.
    climates: u16,
    /// Bit per layer. 0: any.
    layers: u8,
}

impl Filter {
    fn holds(&self, s: &Sample) -> bool {
        let inside = |r: Option<[f64; 2]>, v: f64| r.is_none_or(|r| v >= r[0] && v <= r[1]);
        let climate_bit = if s.climate == NO_CLIMATE {
            1u16 << 8
        } else {
            1u16 << s.climate
        };
        inside(self.height, s.height_m)
            && inside(self.slope, s.slope_deg)
            && inside(self.warm, s.warm_c)
            && inside(self.wet, s.wet)
            && (self.climates == 0 || self.climates & climate_bit != 0)
            && (self.layers == 0 || self.layers & (1u8 << s.layer) != 0)
    }
}

/// What a place is: height above the sea, slope, warmth, wetness, climate and layer.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sample {
    pub height_m: f64,
    pub slope_deg: f64,
    pub warm_c: f64,
    /// Thousandths.
    pub wet: f64,
    /// Index into the recipe's climates, or [`NO_CLIMATE`].
    pub climate: u8,
    pub layer: u8,
}

/// A recipe made ready: the checked file, its hash and the coarse grid.
#[derive(Debug)]
pub struct Prepared {
    pub recipe: Recipe,
    /// FNV-1a of the file's bytes.
    pub hash: u64,
    axis: Axis,
    wind: Wind,
    climate_rules: Vec<([f64; 2], [f64; 2])>,
    layer_rules: Vec<(u8, Filter)>,
    store_rules: Vec<Filter>,
    scatter_rules: Vec<Filter>,
    /// The continents' noise value that is the coast.
    threshold: f64,
    /// Coarse cells along X (longitude) and Z (latitude).
    nx: usize,
    nz: usize,
    /// Per coarse cell: height above the sea after shaping (metres), what shaping changed,
    /// and the wetness the wind leaves (thousandths).
    height: Vec<f32>,
    delta: Vec<f32>,
    wet: Vec<f32>,
    /// What making the coarse grid cost.
    pub made_ms: f64,
}

/// FNV-1a 64 of bytes: the recipe hash kept in the scene.
pub fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The hash as the scene keeps it.
pub fn hash_text(h: u64) -> String {
    format!("{h:016x}")
}

fn finite_range(name: &str, r: Option<[f64; 2]>) -> Result<(), String> {
    match r {
        Some([a, b]) if !(a.is_finite() && b.is_finite() && a <= b) => Err(format!(
            "`{name}` [{a}, {b}] must be two finite numbers, low first"
        )),
        _ => Ok(()),
    }
}

impl Recipe {
    /// Reads and checks a recipe from JSON text.
    pub fn parse(text: &str) -> Result<Recipe, String> {
        let r: Recipe = serde_json::from_str(text).map_err(|e| e.to_string())?;
        r.check()?;
        Ok(r)
    }

    pub fn is_round(&self) -> bool {
        self.world.radius_m.is_some()
    }

    fn check(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!("version {}; this engine reads {VERSION}", self.version));
        }
        match (self.world.size_m, self.world.radius_m) {
            (Some(s), None) if s.iter().all(|v| v.is_finite() && *v >= 8.0 && *v <= 1.0e8) => {}
            (None, Some(r)) if r.is_finite() && (10.0..=1.0e8).contains(&r) => {}
            _ => {
                return Err(
                    "`world` needs one of `size_m` [x, z] (8 m to 100,000 km) or `radius_m` (10 m up)".into(),
                );
            }
        }
        if !(16..=MAX_COARSE).contains(&self.coarse) {
            return Err(format!(
                "`coarse` is {}; it must be 16 to {MAX_COARSE}",
                self.coarse
            ));
        }
        let l = &self.land;
        if !(0.0..=1.0).contains(&l.share) {
            return Err(format!("land `share` is {}; it must be 0 to 1", l.share));
        }
        let r = &self.relief;
        let c = &self.climate;
        let numbers = [
            ("land.wavelength_m", l.wavelength_m, true),
            ("land.sea_level_m", l.sea_level_m, false),
            ("land.high_m", l.high_m, false),
            ("land.depth_m", l.depth_m, false),
            ("relief.ranges_m", r.ranges_m, false),
            ("relief.range_wavelength_m", r.range_wavelength_m, true),
            ("relief.detail_m", r.detail_m, false),
            ("relief.detail_wavelength_m", r.detail_wavelength_m, true),
            ("climate.lapse_c_per_km", c.lapse_c_per_km, false),
            ("climate.wet", c.wet, false),
            ("climate.rain_out", c.rain_out, false),
        ];
        for (k, v, positive) in numbers {
            if !v.is_finite() || v < 0.0 || (positive && v == 0.0) {
                let what = if positive { "above 0" } else { "0 or more" };
                return Err(format!("`{k}` is {v}; it must be finite and {what}"));
            }
        }
        if c.wet > 1000.0 {
            return Err("`climate.wet` is thousandths: 0 to 1000".into());
        }
        if !c.warm_c.iter().all(|v| v.is_finite()) {
            return Err("`climate.warm_c` must be two finite numbers".into());
        }
        if r.passes > MAX_PASSES {
            return Err(format!("`relief.passes` is {}; at most {MAX_PASSES}", r.passes));
        }
        if !(1.0..=89.0).contains(&r.talus_deg) {
            return Err(format!(
                "`relief.talus_deg` is {}; it must be 1 to 89",
                r.talus_deg
            ));
        }
        self.axis()?;
        self.wind()?;
        if self.climates.len() > MAX_CLIMATES {
            return Err(format!(
                "{} climates; at most {MAX_CLIMATES}",
                self.climates.len()
            ));
        }
        for (i, cr) in self.climates.iter().enumerate() {
            if cr.name.is_empty()
                || cr.name == "other"
                || self.climates[..i].iter().any(|o| o.name == cr.name)
            {
                return Err(format!(
                    "climate name `{}` must be set, not `other`, and used once",
                    cr.name
                ));
            }
            finite_range("climates.warm_c", cr.warm_c)?;
            finite_range("climates.wet", cr.wet)?;
        }
        if self.layers.len() > MAX_LAYER_RULES {
            return Err(format!(
                "{} layer rules; at most {MAX_LAYER_RULES}",
                self.layers.len()
            ));
        }
        if let Some(lr) = self.layers.iter().find(|lr| lr.layer > 3) {
            return Err(format!("layer rule names layer {}; layers are 0 to 3", lr.layer));
        }
        if self.layers.iter().any(|lr| !lr.at.layers.is_empty()) {
            return Err("a layer rule cannot ask for `layers` in its `where`".into());
        }
        if self.stores.len() > MAX_STORE_RULES {
            return Err(format!(
                "{} store rules; at most {MAX_STORE_RULES}",
                self.stores.len()
            ));
        }
        for s in &self.stores {
            if s.store.is_empty() || !s.wavelength_m.is_finite() || s.wavelength_m < 0.0 {
                return Err(format!(
                    "store rule `{}`: name the store, and `wavelength_m` is 0 or more",
                    s.store
                ));
            }
        }
        if self.scatter.len() > MAX_SCATTER_RULES {
            return Err(format!(
                "{} scatter rules; at most {MAX_SCATTER_RULES}",
                self.scatter.len()
            ));
        }
        for (i, s) in self.scatter.iter().enumerate() {
            if s.rule.is_empty() || self.scatter[..i].iter().any(|o| o.rule == s.rule) {
                return Err(format!("scatter rule `{}` must be named, and once", s.rule));
            }
        }
        let wheres = self
            .layers
            .iter()
            .map(|l| &l.at)
            .chain(self.stores.iter().map(|s| &s.at))
            .chain(self.scatter.iter().map(|s| &s.at));
        for w in wheres {
            self.filter(w)?;
        }
        Ok(())
    }

    fn axis(&self) -> Result<Axis, String> {
        let round = self.is_round();
        match (self.climate.axis.as_str(), round) {
            ("none", _) => Ok(Axis::None),
            ("x", false) => Ok(Axis::X),
            ("z", false) => Ok(Axis::Z),
            ("latitude", true) => Ok(Axis::Latitude),
            (a, _) => Err(format!(
                "climate `axis` `{a}`: use none, x or z on flat ground, none or latitude on a round world"
            )),
        }
    }

    fn wind(&self) -> Result<Wind, String> {
        match (self.climate.wind_from.as_str(), self.is_round()) {
            ("west", _) => Ok(Wind::West),
            ("east", _) => Ok(Wind::East),
            ("south", false) => Ok(Wind::South),
            ("north", false) => Ok(Wind::North),
            (w, _) => Err(format!(
                "climate `wind_from` `{w}`: use west, east, south or north (west or east on a round world)"
            )),
        }
    }

    fn filter(&self, w: &Where) -> Result<Filter, String> {
        for (k, r) in [
            ("height_m", w.height_m),
            ("slope_deg", w.slope_deg),
            ("warm_c", w.warm_c),
            ("wet", w.wet),
        ] {
            finite_range(k, r)?;
        }
        let mut climates = 0u16;
        for name in &w.climates {
            let bit = if name == "other" {
                8
            } else {
                self.climates
                    .iter()
                    .position(|c| &c.name == name)
                    .ok_or_else(|| {
                        format!("a rule names climate `{name}`, which `climates` does not define")
                    })?
            };
            climates |= 1 << bit;
        }
        let mut layers = 0u8;
        for l in &w.layers {
            if *l > 3 {
                return Err(format!("a rule names layer {l}; layers are 0 to 3"));
            }
            layers |= 1 << l;
        }
        Ok(Filter {
            height: w.height_m,
            slope: w.slope_deg,
            warm: w.warm_c,
            wet: w.wet,
            climates,
            layers,
        })
    }
}

/// Sub-seeds, so the stages' noises differ.
const SEED_RANGES: u32 = 0x9E37_79B9;
const SEED_DETAIL: u32 = 0x85EB_CA6B;
const SEED_STORES: u32 = 0xC2B2_AE35;
/// Share of a height difference past the talus that moves per shaping pass, per neighbour.
const SLIDE: f64 = 0.1;

impl Prepared {
    /// Checks the recipe and makes its coarse grid on `jobs` (rows in parallel; every row is
    /// a pure function of the row before the pass, so the thread count never changes a bit).
    pub fn new(text: &str, jobs: &engine_jobs::Jobs) -> Result<Prepared, String> {
        let started = std::time::Instant::now();
        let recipe = Recipe::parse(text)?;
        let round = recipe.is_round();
        let (nx, nz) = if round {
            (recipe.coarse as usize, (recipe.coarse as usize / 2).max(8))
        } else {
            let s = recipe.world.size_m.unwrap_or([1.0, 1.0]);
            let long = recipe.coarse as f64;
            let (a, b) = if s[0] >= s[1] {
                (long, (long * s[1] / s[0]).round().max(8.0))
            } else {
                ((long * s[0] / s[1]).round().max(8.0), long)
            };
            (a as usize, b as usize)
        };
        let mut p = Prepared {
            axis: recipe.axis()?,
            wind: recipe.wind()?,
            climate_rules: recipe
                .climates
                .iter()
                .map(|c| {
                    (
                        c.warm_c.unwrap_or([f64::NEG_INFINITY, f64::INFINITY]),
                        c.wet.unwrap_or([f64::NEG_INFINITY, f64::INFINITY]),
                    )
                })
                .collect(),
            layer_rules: recipe
                .layers
                .iter()
                .map(|l| recipe.filter(&l.at).map(|f| (l.layer as u8, f)))
                .collect::<Result<_, _>>()?,
            store_rules: recipe
                .stores
                .iter()
                .map(|s| recipe.filter(&s.at))
                .collect::<Result<_, _>>()?,
            scatter_rules: recipe
                .scatter
                .iter()
                .map(|s| recipe.filter(&s.at))
                .collect::<Result<_, _>>()?,
            hash: hash_bytes(text.as_bytes()),
            recipe,
            threshold: 0.0,
            nx,
            nz,
            height: Vec::new(),
            delta: Vec::new(),
            wet: Vec::new(),
            made_ms: 0.0,
        };
        p.make_coarse(jobs);
        p.made_ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(p)
    }

    pub fn is_round(&self) -> bool {
        self.recipe.is_round()
    }

    /// Coarse cells along X and Z.
    pub fn coarse_size(&self) -> (usize, usize) {
        (self.nx, self.nz)
    }

    /// Bytes the coarse arrays hold.
    pub fn coarse_bytes(&self) -> usize {
        (self.height.len() + self.delta.len() + self.wet.len()) * std::mem::size_of::<f32>()
    }

    /// The place at the centre of coarse cell `(i, j)`.
    fn coarse_place(&self, i: usize, j: usize) -> [f64; 3] {
        let u = (i as f64 + 0.5) / self.nx as f64;
        let v = (j as f64 + 0.5) / self.nz as f64;
        match (self.recipe.world.size_m, self.recipe.world.radius_m) {
            (Some(s), _) => [u * s[0], 0.0, v * s[1]],
            _ => {
                let lon = u * 2.0 * PI - PI;
                let lat = v * PI - FRAC_PI_2;
                let cl = libm::cos(lat);
                [cl * libm::cos(lon), libm::sin(lat), cl * libm::sin(lon)]
            }
        }
    }

    /// Area weight of coarse row `j` (cells near a pole cover less of a sphere).
    fn row_weight(&self, j: usize) -> f64 {
        if self.is_round() {
            let lat = (j as f64 + 0.5) / self.nz as f64 * PI - FRAC_PI_2;
            libm::cos(lat)
        } else {
            1.0
        }
    }

    /// Layered noise at a place: two-dimensional on flat ground, on the sphere's surface on
    /// a round world.
    fn noise(&self, kind: Kind, seed: u32, p: [f64; 3], wave: f64, octaves: f64) -> f64 {
        match self.recipe.world.radius_m {
            None => fbm2(kind, seed, p[0] / wave, p[2] / wave, octaves, 2.0, 0.5),
            Some(r) => fbm3(kind, seed, p.map(|v| v * r / wave), octaves, 2.0, 0.5),
        }
    }

    fn continent(&self, p: [f64; 3]) -> f64 {
        self.noise(
            Kind::Gradient,
            self.recipe.seed,
            p,
            self.recipe.land.wavelength_m,
            5.0,
        )
    }

    /// Height above the sea before shaping and small hills: land or sea, then ranges.
    fn base(&self, p: [f64; 3]) -> f64 {
        let l = &self.recipe.land;
        let r = &self.recipe.relief;
        let e = self.continent(p) - self.threshold;
        let mut h = if e >= 0.0 {
            l.high_m * (e / (1.0 - self.threshold).max(1e-6)).min(1.0)
        } else {
            -l.depth_m * (-e / (1.0 + self.threshold).max(1e-6)).min(1.0)
        };
        if r.ranges_m > 0.0 && e > 0.0 {
            let n = self.noise(
                Kind::Gradient,
                self.recipe.seed ^ SEED_RANGES,
                p,
                r.range_wavelength_m,
                4.0,
            );
            let ridge = 1.0 - n.abs();
            h += r.ranges_m * ridge * ridge * (e / 0.15).min(1.0);
        }
        h
    }

    fn detail(&self, p: [f64; 3]) -> f64 {
        let r = &self.recipe.relief;
        if r.detail_m <= 0.0 {
            return 0.0;
        }
        r.detail_m
            * self.noise(
                Kind::Simplex,
                self.recipe.seed ^ SEED_DETAIL,
                p,
                r.detail_wavelength_m,
                4.0,
            )
    }

    /// Fractional coarse coordinates of a place.
    fn coarse_at(&self, p: [f64; 3]) -> (f64, f64) {
        match self.recipe.world.size_m {
            Some(s) => (
                p[0] / s[0] * self.nx as f64 - 0.5,
                p[2] / s[1] * self.nz as f64 - 0.5,
            ),
            None => {
                let lon = libm::atan2(p[2], p[0]);
                let lat = libm::asin(p[1].clamp(-1.0, 1.0));
                (
                    (lon + PI) / (2.0 * PI) * self.nx as f64 - 0.5,
                    (lat + FRAC_PI_2) / PI * self.nz as f64 - 0.5,
                )
            }
        }
    }

    /// Bilinear read of a coarse array (longitude wraps on a round world; edges hold).
    fn read(&self, a: &[f32], p: [f64; 3]) -> f64 {
        if a.is_empty() {
            return 0.0;
        }
        let (gx, gz) = self.coarse_at(p);
        let (nx, nz) = (self.nx as i64, self.nz as i64);
        let fx = libm::floor(gx);
        let fz = libm::floor(gz);
        let (tx, tz) = (gx - fx, gz - fz);
        let round = self.is_round();
        let col = |i: i64| if round { i.rem_euclid(nx) } else { i.clamp(0, nx - 1) } as usize;
        let row = |j: i64| j.clamp(0, nz - 1) as usize;
        let (x0, x1) = (col(fx as i64), col(fx as i64 + 1));
        let (z0, z1) = (row(fz as i64), row(fz as i64 + 1));
        let at = |x: usize, z: usize| f64::from(a[z * self.nx + x]);
        let top = at(x0, z0) + (at(x1, z0) - at(x0, z0)) * tx;
        let bottom = at(x0, z1) + (at(x1, z1) - at(x0, z1)) * tx;
        top + (bottom - top) * tz
    }

    /// Height above the sea at a place, metres: what a tile is made of.
    pub fn height(&self, p: [f64; 3]) -> f64 {
        self.base(p) + self.read(&self.delta, p) + self.detail(p)
    }

    /// Wetness the wind leaves at a place, thousandths.
    pub fn wet_at(&self, p: [f64; 3]) -> f64 {
        self.read(&self.wet, p)
    }

    /// Warmth at a place and height above the sea.
    pub fn warm_at(&self, p: [f64; 3], height_m: f64) -> f64 {
        let c = &self.recipe.climate;
        let a = match (self.axis, self.recipe.world.size_m) {
            (Axis::X, Some(s)) => (p[0] / s[0]).clamp(0.0, 1.0),
            (Axis::Z, Some(s)) => (p[2] / s[1]).clamp(0.0, 1.0),
            (Axis::Latitude, _) => libm::asin(p[1].clamp(-1.0, 1.0)).abs() / FRAC_PI_2,
            _ => 0.0,
        };
        c.warm_c[0] + (c.warm_c[1] - c.warm_c[0]) * a - c.lapse_c_per_km * height_m.max(0.0) / 1000.0
    }

    fn climate_of(&self, warm: f64, wet: f64) -> u8 {
        self.climate_rules
            .iter()
            .position(|(w, d)| warm >= w[0] && warm <= w[1] && wet >= d[0] && wet <= d[1])
            .map_or(NO_CLIMATE, |i| i as u8)
    }

    /// Everything about a place whose height and slope are known.
    pub fn sample_with(&self, p: [f64; 3], height_m: f64, slope_deg: f64) -> Sample {
        let warm_c = self.warm_at(p, height_m);
        let wet = self.wet_at(p);
        let mut s = Sample {
            height_m,
            slope_deg,
            warm_c,
            wet,
            climate: self.climate_of(warm_c, wet),
            layer: 0,
        };
        s.layer = self
            .layer_rules
            .iter()
            .find(|(_, f)| f.holds(&s))
            .map_or(0, |(l, _)| *l);
        s
    }

    /// Everything about a place, its slope from four more heights `cell_m` away.
    pub fn sample(&self, p: [f64; 3], cell_m: f64) -> Sample {
        let h = self.height(p);
        let (a, b) = self.neighbours(p, cell_m);
        let dx = (self.height(a[1]) - self.height(a[0])) / (2.0 * cell_m);
        let dz = (self.height(b[1]) - self.height(b[0])) / (2.0 * cell_m);
        self.sample_with(p, h, slope_deg(dx, dz))
    }

    /// Two pairs of places `d` metres either side of `p`: along X and Z on flat ground, along
    /// two tangents that depend only on `p` on a round world (so a vertex several faces share
    /// gets one answer).
    fn neighbours(&self, p: [f64; 3], d: f64) -> ([[f64; 3]; 2], [[f64; 3]; 2]) {
        match self.recipe.world.radius_m {
            None => (
                [[p[0] - d, 0.0, p[2]], [p[0] + d, 0.0, p[2]]],
                [[p[0], 0.0, p[2] - d], [p[0], 0.0, p[2] + d]],
            ),
            Some(r) => {
                let up = if p[1].abs() < 0.9 {
                    [0.0, 1.0, 0.0]
                } else {
                    [1.0, 0.0, 0.0]
                };
                let t1 = unit(cross(up, p));
                let t2 = cross(p, t1);
                let a = d / r;
                let at = |t: [f64; 3], s: f64| unit([p[0] + t[0] * s, p[1] + t[1] * s, p[2] + t[2] * s]);
                ([at(t1, -a), at(t1, a)], [at(t2, -a), at(t2, a)])
            }
        }
    }

    /// Whether scatter rule `rule` lets a copy stand at a place; `None` for no such rule.
    pub fn scatter_keeps(&self, rule: &str, p: [f64; 3], cell_m: f64) -> Option<bool> {
        let i = self.recipe.scatter.iter().position(|s| s.rule == rule)?;
        Some(self.scatter_rules[i].holds(&self.sample(p, cell_m)))
    }

    /// The store rule for a store name.
    pub fn store_rule(&self, store: &str) -> Option<usize> {
        self.recipe.stores.iter().position(|s| s.store == store)
    }

    /// Units store rule `i` starts a cell with at a place, at most `cap`.
    pub fn store_amount(&self, i: usize, s: &Sample, p: [f64; 3], cap: u32) -> u32 {
        let rule = &self.recipe.stores[i];
        if !self.store_rules[i].holds(s) {
            return 0;
        }
        let amount = rule.amount.min(cap);
        if rule.wavelength_m <= 0.0 {
            return amount;
        }
        let n = self.noise(
            Kind::Gradient,
            self.recipe.seed ^ SEED_STORES ^ (i as u32).wrapping_mul(0x2545_F491),
            p,
            rule.wavelength_m,
            3.0,
        );
        libm::round((n + 1.0) * 0.5 * f64::from(amount)).clamp(0.0, f64::from(amount)) as u32
    }

    /// The heights (whole steps of `step_mm` above the ground's zero) and layer weights of a
    /// tile `side` vertices square on flat ground, vertex `(i, j)` at place
    /// `(x0 + i * cell_m, z0 + j * cell_m)`. A ring of one more vertex gives the slopes, so a
    /// vertex two tiles share gets the same bytes in both.
    pub fn flat_tile(
        &self,
        x0: f64,
        z0: f64,
        cell_m: f64,
        side: usize,
        step_mm: i64,
    ) -> (Vec<u16>, Vec<[u8; 4]>) {
        let pad = side + 2;
        let mut h = Vec::with_capacity(pad * pad);
        // Vertex positions from whole indices times the cell, as a neighbour tile computes them.
        let (gx, gz) = (libm::round(x0 / cell_m) as i64, libm::round(z0 / cell_m) as i64);
        let place = |i: i64, j: i64| [(gx + i) as f64 * cell_m, 0.0, (gz + j) as f64 * cell_m];
        for j in 0..pad as i64 {
            for i in 0..pad as i64 {
                h.push(self.height(place(i - 1, j - 1)));
            }
        }
        let mut heights = Vec::with_capacity(side * side);
        let mut weights = Vec::with_capacity(side * side);
        for j in 0..side {
            for i in 0..side {
                let c = (j + 1) * pad + i + 1;
                let dx = (h[c + 1] - h[c - 1]) / (2.0 * cell_m);
                let dz = (h[c + pad] - h[c - pad]) / (2.0 * cell_m);
                let s = self.sample_with(place(i as i64, j as i64), h[c], slope_deg(dx, dz));
                heights.push(self.steps(h[c], step_mm));
                weights.push(layer_weights(s.layer));
            }
        }
        (heights, weights)
    }

    /// Heights and weights of vertices at given unit directions on a round world (slopes
    /// from [`Prepared::sample`]'s tangents, `cell_m` apart).
    pub fn round_vertices(&self, dirs: &[[f64; 3]], cell_m: f64, step_mm: i64) -> (Vec<u16>, Vec<[u8; 4]>) {
        let mut heights = Vec::with_capacity(dirs.len());
        let mut weights = Vec::with_capacity(dirs.len());
        for d in dirs {
            let s = self.sample(*d, cell_m);
            heights.push(self.steps(s.height_m, step_mm));
            weights.push(layer_weights(s.layer));
        }
        (heights, weights)
    }

    /// Whole steps above the ground's zero for a height above the sea.
    pub fn steps(&self, height_m: f64, step_mm: i64) -> u16 {
        let mm = (self.recipe.land.sea_level_m + height_m) * 1000.0;
        libm::round(mm / step_mm as f64).clamp(0.0, 65535.0) as u16
    }

    /// The coarse grid: the coast's threshold, base heights, shaping, then the wind's sweep.
    fn make_coarse(&mut self, jobs: &engine_jobs::Jobs) {
        let (nx, nz) = (self.nx, self.nz);
        let n = nx * nz;
        // 1. The continents' noise per cell; the threshold is the value with `share` of the
        // world's area above it.
        let mut cont = vec![0.0f64; n];
        jobs.for_each_chunk_mut(&mut cont, nx, |j, row| {
            for (i, v) in row.iter_mut().enumerate() {
                *v = self.continent(self.coarse_place(i, j));
            }
        });
        let mut order: Vec<(f64, f64)> = cont
            .iter()
            .enumerate()
            .map(|(k, v)| (*v, self.row_weight(k / nx)))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let total: f64 = order.iter().map(|o| o.1).sum();
        let share = self.recipe.land.share;
        self.threshold = if share <= 0.0 {
            order.last().map_or(1.0, |o| o.0) + 1e-9
        } else if share >= 1.0 {
            order.first().map_or(-1.0, |o| o.0) - 1e-9
        } else {
            // Walk up until the area left above is the share asked for.
            let mut below = 0.0;
            let mut t = order.first().map_or(0.0, |o| o.0);
            for o in &order {
                if below >= total * (1.0 - share) {
                    t = o.0;
                    break;
                }
                below += o.1;
                t = o.0 + 1e-12;
            }
            t
        };
        // 2. Base heights.
        let mut base = vec![0.0f64; n];
        jobs.for_each_chunk_mut(&mut base, nx, |j, row| {
            for (i, v) in row.iter_mut().enumerate() {
                *v = self.base(self.coarse_place(i, j));
            }
        });
        // 3. Shaping passes: each cell from the last pass's array only, so rows run in parallel.
        let mut h = base.clone(); // the shaped copy; `base` stays to take the difference
        let mut next = vec![0.0f64; n];
        let tan = libm::tan(self.recipe.relief.talus_deg.to_radians());
        let (cx, cz) = self.cell_sizes();
        let round = self.is_round();
        for _ in 0..self.recipe.relief.passes {
            let src = &h;
            jobs.for_each_chunk_mut(&mut next, nx, |j, row| {
                let tx = tan * cx[j];
                let tz = tan * cz;
                for (i, out) in row.iter_mut().enumerate() {
                    let me = src[j * nx + i];
                    let mut change = 0.0;
                    let mut flow = |other: f64, t: f64| {
                        let d = other - me;
                        if d > t {
                            change += SLIDE * (d - t);
                        } else if d < -t {
                            change -= SLIDE * (-d - t);
                        }
                    };
                    if i > 0 {
                        flow(src[j * nx + i - 1], tx);
                    } else if round {
                        flow(src[j * nx + nx - 1], tx);
                    }
                    if i + 1 < nx {
                        flow(src[j * nx + i + 1], tx);
                    } else if round {
                        flow(src[j * nx], tx);
                    }
                    if j > 0 {
                        flow(src[(j - 1) * nx + i], tz);
                    }
                    if j + 1 < nz {
                        flow(src[(j + 1) * nx + i], tz);
                    }
                    *out = me + change;
                }
            });
            std::mem::swap(&mut h, &mut next);
        }
        self.delta = h.iter().zip(&base).map(|(a, b)| (a - b) as f32).collect();
        self.height = h.iter().map(|v| *v as f32).collect();
        // 4. The wind's sweep, one line at a time from the upwind edge.
        self.wet = self.sweep(&h, &cx, cz);
    }

    /// Coarse cell sides in metres: along X per row (narrower toward a pole), along Z.
    fn cell_sizes(&self) -> (Vec<f64>, f64) {
        match (self.recipe.world.size_m, self.recipe.world.radius_m) {
            (Some(s), _) => (vec![s[0] / self.nx as f64; self.nz], s[1] / self.nz as f64),
            (_, r) => {
                let r = r.unwrap_or(1.0);
                let along: Vec<f64> = (0..self.nz)
                    .map(|j| (self.row_weight(j) * 2.0 * PI * r / self.nx as f64).max(1e-3))
                    .collect();
                (along, PI * r / self.nz as f64)
            }
        }
    }

    /// Wetness per coarse cell: air leaves the sea at `climate.wet` and loses a share over
    /// every cell of land and on every climb; over the sea it takes water up again. A round
    /// world's rows have no edge: the sweep goes round twice and keeps the second lap.
    fn sweep(&self, h: &[f64], cx: &[f64], cz: f64) -> Vec<f32> {
        let (nx, nz) = (self.nx, self.nz);
        let c = &self.recipe.climate;
        let mut wet = vec![0.0f32; nx * nz];
        let along_x = matches!(self.wind, Wind::West | Wind::East);
        let (lines, len) = if along_x { (nz, nx) } else { (nx, nz) };
        let laps = if self.is_round() { 2 } else { 1 };
        for line in 0..lines {
            let mut m = 1.0f64;
            let mut last = 0.0f64;
            for step in 0..len * laps {
                let k = step % len;
                let k = match self.wind {
                    Wind::West | Wind::South => k,
                    Wind::East | Wind::North => len - 1 - k,
                };
                let (i, j) = if along_x { (k, line) } else { (line, k) };
                let here = h[j * nx + i];
                let cell = if along_x { cx[j] } else { cz };
                if here < 0.0 {
                    m += (1.0 - m) * 0.25;
                } else {
                    let rise = (here - last.max(0.0)).max(0.0);
                    let loss = 1.0 - libm::exp(-c.rain_out * (cell / 50_000.0 + rise / 400.0));
                    m -= m * loss;
                }
                last = here;
                if step >= len * (laps - 1) {
                    wet[j * nx + i] = (c.wet * m) as f32;
                }
            }
        }
        wet
    }

    /// The preview numbers, from the coarse grid only (no tile is made).
    pub fn preview(&self) -> Preview {
        let (nx, nz) = (self.nx, self.nz);
        let (cx, cz) = self.cell_sizes();
        let mut total = 0.0;
        let mut land = 0.0;
        let mut climates = vec![0.0; self.climate_rules.len() + 1];
        let mut layers = [0.0; 4];
        let mut stores = vec![(0.0, 0.0); self.store_rules.len()];
        let mut scatter = vec![0.0; self.scatter_rules.len()];
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut warm_lo, mut warm_hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut wet_land = 0.0;
        for (j, cxj) in cx.iter().enumerate() {
            let w = self.row_weight(j);
            for i in 0..nx {
                let k = j * nx + i;
                let hgt = f64::from(self.height[k]);
                let get = |ii: i64, jj: i64| {
                    let ii = if self.is_round() {
                        ii.rem_euclid(nx as i64)
                    } else {
                        ii.clamp(0, nx as i64 - 1)
                    } as usize;
                    let jj = jj.clamp(0, nz as i64 - 1) as usize;
                    f64::from(self.height[jj * nx + ii])
                };
                let (ii, jj) = (i as i64, j as i64);
                let dx = (get(ii + 1, jj) - get(ii - 1, jj)) / (2.0 * cxj);
                let dz = (get(ii, jj + 1) - get(ii, jj - 1)) / (2.0 * cz);
                let p = self.coarse_place(i, j);
                let s = self.sample_with(p, hgt, slope_deg(dx, dz));
                total += w;
                low = low.min(hgt);
                high = high.max(hgt);
                layers[s.layer as usize] += w;
                if hgt >= 0.0 {
                    land += w;
                    let ci = if s.climate == NO_CLIMATE {
                        self.climate_rules.len()
                    } else {
                        s.climate as usize
                    };
                    climates[ci] += w;
                    warm_lo = warm_lo.min(s.warm_c);
                    warm_hi = warm_hi.max(s.warm_c);
                    wet_land += s.wet * w;
                }
                for (r, out) in stores.iter_mut().enumerate() {
                    let a = self.store_amount(r, &s, p, u32::MAX);
                    if a > 0 {
                        out.0 += w;
                        out.1 += f64::from(a) * w;
                    }
                }
                for (r, out) in scatter.iter_mut().enumerate() {
                    if self.scatter_rules[r].holds(&s) {
                        *out += w;
                    }
                }
            }
        }
        let share = |v: f64, of: f64| if of > 0.0 { round3(v / of) } else { 0.0 };
        let mut climate_shares = BTreeMap::new();
        for (i, c) in self.recipe.climates.iter().enumerate() {
            climate_shares.insert(c.name.clone(), share(climates[i], land)); // owned keys for the answer
        }
        climate_shares.insert("other".into(), share(climates[self.climate_rules.len()], land));
        Preview {
            land: share(land, total),
            sea_level_m: self.recipe.land.sea_level_m,
            low_m: round3(low),
            high_m: round3(high),
            warm_c: [round3(warm_lo.min(warm_hi)), round3(warm_hi.max(warm_lo))],
            wet_land: share(wet_land, land),
            climates: climate_shares,
            layers: layers.map(|v| share(v, total)),
            stores: self
                .recipe
                .stores
                .iter()
                .zip(&stores)
                .map(|(r, (c, sum))| StorePreview {
                    store: r.store.clone(), // owned for the answer
                    cover: share(*c, total),
                    mean: if *c > 0.0 { round3(sum / c) } else { 0.0 },
                })
                .collect(),
            scatter: self
                .recipe
                .scatter
                .iter()
                .zip(&scatter)
                .map(|(r, c)| (r.rule.clone(), share(*c, total))) // owned for the answer
                .collect(),
            coarse: [nx, nz],
            coarse_ms: round3(self.made_ms),
            coarse_bytes: self.coarse_bytes(),
        }
    }

    /// Problems with the recipe, by stage: what cannot be met, and every expected range the
    /// preview leaves.
    pub fn check(&self, pv: &Preview) -> Vec<Problem> {
        let mut out = Vec::new();
        let mut say = |stage: &str, message: String| {
            out.push(Problem {
                stage: stage.into(),
                message,
            })
        };
        if pv.land <= 0.0 {
            say("land", "no land above the sea: raise `land.share`".into());
        } else if pv.high_m <= 0.0 {
            say(
                "land",
                "the land never rises above the sea: raise `land.high_m`".into(),
            );
        }
        if pv.land >= 1.0 && self.recipe.land.share < 1.0 {
            say("land", "no sea: lower `land.share`".into());
        }
        let outside = |v: f64, r: [f64; 2]| v < r[0] || v > r[1];
        if let Some(r) = self.recipe.expect.land
            && outside(pv.land, r)
        {
            say("land", format!("land share {} is outside {:?}", pv.land, r));
        }
        for (name, r) in &self.recipe.expect.climates {
            match pv.climates.get(name) {
                None => say(
                    "climates",
                    format!("`expect.climates` names `{name}`, which is not a climate"),
                ),
                Some(v) if outside(*v, *r) => say(
                    "climates",
                    format!("climate `{name}` covers {v} of the land, outside {r:?}"),
                ),
                _ => {}
            }
        }
        for (name, r) in &self.recipe.expect.layers {
            match name.parse::<usize>().ok().and_then(|i| pv.layers.get(i)) {
                None => say("layers", format!("`expect.layers` key `{name}` is not 0 to 3")),
                Some(v) if outside(*v, *r) => say(
                    "layers",
                    format!("layer {name} covers {v} of the world, outside {r:?}"),
                ),
                _ => {}
            }
        }
        for (i, c) in self.recipe.climates.iter().enumerate() {
            let used = self
                .layer_rules
                .iter()
                .map(|l| &l.1)
                .chain(&self.store_rules)
                .chain(&self.scatter_rules)
                .any(|f| f.climates & (1 << i) != 0);
            if used && pv.climates.get(&c.name).is_some_and(|v| *v <= 0.0) {
                say(
                    "climates",
                    format!("climate `{}` is named by a rule but no land has it", c.name),
                );
            }
        }
        for (i, rule) in self.recipe.layers.iter().enumerate() {
            if pv.layers[rule.layer as usize] <= 0.0 {
                say(
                    "layers",
                    format!("layer rule {i} (layer {}) covers nothing", rule.layer),
                );
            }
        }
        for s in &pv.stores {
            if s.cover <= 0.0 {
                say(
                    "stores",
                    format!("store rule `{}` starts nothing anywhere", s.store),
                );
            }
        }
        for (rule, c) in &pv.scatter {
            if *c <= 0.0 {
                say(
                    "scatter",
                    format!("scatter rule `{rule}` lets nothing stand anywhere"),
                );
            }
        }
        out
    }

    /// A small picture of one stage (`land`, `relief`, `climate`, `layers`), RGB rows, at most
    /// `max` pixels along a side: the coarse grid read at the centre of each pixel.
    pub fn picture(&self, stage: &str, max: usize) -> Option<(usize, usize, Vec<u8>)> {
        let step = self.nx.max(self.nz).div_ceil(max.max(1)).max(1);
        let (w, h) = (self.nx.div_ceil(step), self.nz.div_ceil(step));
        let mut out = Vec::with_capacity(w * h * 3);
        let hi = self.height.iter().fold(1.0f32, |a, b| a.max(*b));
        let lo = self.height.iter().fold(-1.0f32, |a, b| a.min(*b));
        for y in 0..h {
            for x in 0..w {
                let (i, j) = ((x * step).min(self.nx - 1), (y * step).min(self.nz - 1));
                let k = j * self.nx + i;
                let hg = self.height[k];
                let rgb = match stage {
                    "land" => {
                        if hg >= 0.0 {
                            [90, 160, 80]
                        } else {
                            [40, 80, 160]
                        }
                    }
                    "relief" => {
                        if hg >= 0.0 {
                            let v = (60.0 + 195.0 * hg / hi) as u8;
                            [v, v, v]
                        } else {
                            [0, 0, (80.0 + 120.0 * (1.0 - hg / lo)) as u8]
                        }
                    }
                    "climate" => {
                        let p = self.coarse_place(i, j);
                        let s = self.sample_with(p, f64::from(hg), 0.0);
                        if hg < 0.0 {
                            [40, 80, 160]
                        } else {
                            CLIMATE_PALETTE[usize::from(s.climate).min(CLIMATE_PALETTE.len() - 1)]
                        }
                    }
                    "layers" => {
                        let p = self.coarse_place(i, j);
                        let s = self.sample_with(p, f64::from(hg), 0.0);
                        PALETTE[usize::from(s.layer)]
                    }
                    _ => return None,
                };
                out.extend_from_slice(&rgb);
            }
        }
        Some((w, h, out))
    }
}

/// Colours for pictures of layers 0 to 3.
const PALETTE: [[u8; 3]; 4] = [[90, 150, 70], [225, 205, 140], [190, 140, 70], [140, 140, 145]];
/// Colours for pictures of climates (the last, grey, is none).
const CLIMATE_PALETTE: [[u8; 3]; 9] = [
    [215, 130, 60],
    [70, 160, 80],
    [235, 235, 245],
    [120, 80, 170],
    [60, 170, 170],
    [200, 190, 60],
    [200, 90, 120],
    [110, 90, 60],
    [128, 128, 128],
];

/// What `world_recipe_preview` answers.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Preview {
    /// Share of the world above the sea.
    pub land: f64,
    pub sea_level_m: f64,
    /// Lowest and highest coarse ground above the sea, metres.
    pub low_m: f64,
    pub high_m: f64,
    /// Warmth range on land, degrees C.
    pub warm_c: [f64; 2],
    /// Mean wetness of the land, thousandths.
    pub wet_land: f64,
    /// Share of the land per climate.
    pub climates: BTreeMap<String, f64>,
    /// Share of the world per layer.
    pub layers: [f64; 4],
    pub stores: Vec<StorePreview>,
    /// Share of the world each scatter rule lets copies stand on.
    pub scatter: Vec<(String, f64)>,
    pub coarse: [usize; 2],
    pub coarse_ms: f64,
    pub coarse_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct StorePreview {
    pub store: String,
    /// Share of the world where it starts above 0.
    pub cover: f64,
    /// Mean units per store cell there.
    pub mean: f64,
}

/// One thing `world_recipe_check` found.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Problem {
    pub stage: String,
    pub message: String,
}

fn round3(v: f64) -> f64 {
    libm::round(v * 1000.0) / 1000.0
}

fn slope_deg(dx: f64, dz: f64) -> f64 {
    libm::atan(libm::sqrt(dx * dx + dz * dz)).to_degrees()
}

fn layer_weights(layer: u8) -> [u8; 4] {
    let mut w = [0u8; 4];
    w[usize::from(layer.min(3))] = 255;
    w
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = libm::sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
    if l > 0.0 {
        a.map(|v| v / l)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// Prepared recipes by file hash, at most [`CACHE`], so a scene reload or a second ground with
/// the same file does not make the coarse grid again.
#[derive(Default)]
pub struct RecipeCache {
    list: Vec<std::sync::Arc<Prepared>>,
}

impl RecipeCache {
    /// The prepared recipe for a file's text, made on `jobs` when it is not kept.
    pub fn get(&mut self, text: &str, jobs: &engine_jobs::Jobs) -> Result<std::sync::Arc<Prepared>, String> {
        let h = hash_bytes(text.as_bytes());
        if let Some(i) = self.list.iter().position(|p| p.hash == h) {
            let p = self.list.remove(i);
            self.list.push(std::sync::Arc::clone(&p));
            return Ok(p);
        }
        let p = std::sync::Arc::new(Prepared::new(text, jobs)?);
        if self.list.len() >= CACHE {
            self.list.remove(0);
        }
        self.list.push(std::sync::Arc::clone(&p));
        Ok(p)
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISLAND: &str = r#"{
        "version": 1, "seed": 7, "world": { "size_m": [4096, 4096] }, "coarse": 128,
        "land": { "share": 0.45, "wavelength_m": 2500, "sea_level_m": 60, "high_m": 25, "depth_m": 40 },
        "relief": { "ranges_m": 90, "range_wavelength_m": 900, "detail_m": 1.5, "detail_wavelength_m": 60, "passes": 6 },
        "climate": { "axis": "z", "warm_c": [24, 6], "wind_from": "west", "wet": 800, "rain_out": 3 },
        "climates": [ { "name": "dry", "wet": [0, 350] }, { "name": "cold", "warm_c": [-50, 10] }, { "name": "mild" } ],
        "layers": [ { "layer": 1, "where": { "height_m": [-1000, 1.5] } },
                    { "layer": 3, "where": { "slope_deg": [28, 90] } },
                    { "layer": 2, "where": { "climates": ["dry"] } } ],
        "stores": [ { "store": "ore", "amount": 400, "wavelength_m": 120, "where": { "layers": [3] } } ],
        "scatter": [ { "rule": "trees", "where": { "climates": ["mild"], "layers": [0], "slope_deg": [0, 20] } } ],
        "expect": { "land": [0.35, 0.55] }
    }"#;

    fn prepared(text: &str, threads: usize) -> Prepared {
        Prepared::new(text, &engine_jobs::Jobs::with_threads(threads)).unwrap()
    }

    #[test]
    fn a_tile_is_the_same_made_first_or_last_on_one_or_four_threads() {
        let one = prepared(ISLAND, 1);
        let four = prepared(ISLAND, 4);
        assert_eq!(one.height, four.height);
        assert_eq!(one.wet, four.wet);
        let tile =
            |p: &Prepared, x: u32, z: u32| p.flat_tile(f64::from(x) * 64.0, f64::from(z) * 64.0, 1.0, 65, 50);
        let first = tile(&one, 3, 2);
        for z in 0..4 {
            for x in 0..4 {
                let _ = tile(&four, x, z);
            }
        }
        assert_eq!(first, tile(&four, 3, 2));
        // Neighbours share their border vertices bit for bit.
        let (a, wa) = tile(&one, 0, 0);
        let (b, wb) = tile(&one, 1, 0);
        for j in 0..65 {
            assert_eq!(a[j * 65 + 64], b[j * 65], "row {j}");
            assert_eq!(wa[j * 65 + 64], wb[j * 65], "row {j}");
        }
    }

    #[test]
    fn two_seeds_differ_and_stay_in_the_stated_ranges() {
        let a = prepared(ISLAND, 2).preview();
        let b = prepared(&ISLAND.replace("\"seed\": 7", "\"seed\": 8"), 2).preview();
        assert_ne!(a, b);
        for p in [&a, &b] {
            assert!((0.35..=0.55).contains(&p.land), "{p:?}");
            assert!(p.layers.iter().sum::<f64>() > 0.99);
            assert!(p.climates["dry"] > 0.0 && p.climates["mild"] > 0.0, "{p:?}");
            assert!(p.stores[0].cover > 0.0 && p.scatter[0].1 > 0.0, "{p:?}");
        }
        assert!(
            prepared(ISLAND, 1).check(&a).is_empty(),
            "{:?}",
            prepared(ISLAND, 1).check(&a)
        );
    }

    #[test]
    fn the_downwind_side_is_drier() {
        let p = prepared(ISLAND, 2);
        // Mean wetness of land on the western and eastern halves.
        let (mut w, mut e) = ((0.0, 0.0), (0.0, 0.0));
        for j in 0..p.nz {
            for i in 0..p.nx {
                let k = j * p.nx + i;
                if p.height[k] >= 0.0 {
                    let side = if i < p.nx / 2 { &mut w } else { &mut e };
                    side.0 += f64::from(p.wet[k]);
                    side.1 += 1.0;
                }
            }
        }
        assert!(w.0 / w.1 > e.0 / e.1, "west {w:?} east {e:?}");
    }

    #[test]
    fn check_names_a_stage_that_cannot_be_met() {
        let p = prepared(&ISLAND.replace("\"share\": 0.45", "\"share\": 0"), 1);
        let problems = p.check(&p.preview());
        assert!(problems.iter().any(|x| x.stage == "land"), "{problems:?}");
        assert!(
            Recipe::parse(&ISLAND.replace("\"climates\": [\"mild\"]", "\"climates\": [\"wet\"]")).is_err()
        );
        assert!(Recipe::parse(&ISLAND.replace("\"version\": 1", "\"version\": 2")).is_err());
        assert!(Recipe::parse(&ISLAND.replace("\"coarse\": 128", "\"coarse\": 128, \"x\": 1")).is_err());
    }

    #[test]
    fn a_round_recipe_meets_itself_round_the_back() {
        let text = r#"{ "version": 1, "seed": 3, "world": { "radius_m": 2000 }, "coarse": 128,
            "land": { "share": 0.3, "wavelength_m": 1500 },
            "climate": { "axis": "latitude", "warm_c": [30, -20], "wind_from": "east" },
            "climates": [ { "name": "ice", "warm_c": [-100, 0] } ] }"#;
        let p = prepared(text, 3);
        let pv = p.preview();
        assert!((0.25..=0.35).contains(&pv.land), "{pv:?}");
        assert!(pv.climates["ice"] > 0.0);
        // The same direction always gives the same bytes.
        let d = unit([0.3, 0.5, -0.8]);
        assert_eq!(p.round_vertices(&[d], 4.0, 10), p.round_vertices(&[d], 4.0, 10));
        assert_eq!(prepared(text, 1).wet, p.wet);
    }

    #[test]
    fn the_cache_is_bounded() {
        let mut c = RecipeCache::default();
        let jobs = engine_jobs::Jobs::inline();
        for s in 0..6 {
            let t = ISLAND
                .replace("\"seed\": 7", &format!("\"seed\": {s}"))
                .replace("\"coarse\": 128", "\"coarse\": 16");
            c.get(&t, &jobs).unwrap();
        }
        assert_eq!(c.len(), CACHE);
    }
}

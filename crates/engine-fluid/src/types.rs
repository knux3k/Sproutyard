//! Fluid types as data (decision 0719): a small JSON file a `FluidField` names, so a game or
//! a mod adds water, lava, oil or anything else without engine changes.
//!
//! ```json
//! {"format": 1, "types": [
//!   {"name": "water", "density": 1000, "viscosity": 0.05, "rest_depth": 0.0005,
//!    "color": [0.15, 0.35, 0.6, 0.8]},
//!   {"name": "silt", "density": 1600, "dissolves_in": ["water"]},
//!   {"name": "lava", "density": 2600, "viscosity": 0.9, "glow": 3, "meet": {"water": "lava_cools"}}
//! ]}
//! ```
//!
//! Mixing (package PHY-8, decision 0480): a type that `dissolves_in` a carrier becomes a
//! dissolved amount of the carrier's layer when both are in one cell, and flows with it. A
//! carrier takes at most two such types (each has a fixed place in the layer), a type lists
//! at most four carriers, and a dissolving type carries nothing itself. `meet` names an
//! event reported where this type and another are in the same cell; the module does nothing
//! else with a meeting.
//!
//! Ownership: [`Types`] owns the parsed list; the step borrows the per-type integer
//! constants ([`Consts`]) it derives once per field.

use crate::grid::EMPTY;
use serde::Deserialize;
use std::collections::BTreeMap;

/// Most types one file may define (type ids are bytes, and a cell's refusal mask is a `u64`).
pub const MAX_TYPES: usize = 64;
/// Types that may dissolve in one carrier.
pub const MAX_SOLUTES: usize = 2;
/// Carriers one type may list.
pub const MAX_CARRIERS: usize = 4;
/// Strongest light a type gives off, as a multiple of its colour.
pub const MAX_GLOW: f32 = 16.0;
/// Longest meeting event name.
const MAX_EVENT: usize = 64;

/// One fluid type as the file gives it.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FluidType {
    /// Unique name; operations and scripts use it.
    pub name: String,
    /// kg per cubic metre. Denser types lie under lighter ones in a cell.
    pub density: f32,
    /// Fraction of its flow a type loses per second, 0 to 1 (water about 0.05, lava 0.9).
    #[serde(default)]
    pub viscosity: f32,
    /// Metres: a layer thinner than this does not flow (a wet film stops; lava stops in
    /// thick tongues).
    #[serde(default)]
    pub rest_depth: f32,
    /// Linear RGBA for drawing.
    #[serde(default = "default_color")]
    pub color: [f32; 4],
    /// Light it gives off when drawn, 0 (none) to 16, as a multiple of its colour: lava, 2
    /// to 4. A glowing type is drawn opaque, with a dark crust and bright cracks that move
    /// with its flow (decision 0985).
    #[serde(default)]
    pub glow: f32,
    /// Carrier types this type dissolves in, first choice first.
    #[serde(default)]
    pub dissolves_in: Vec<String>,
    /// Other type name to the event name reported where the two share a cell.
    #[serde(default)]
    pub meet: BTreeMap<String, String>,
    /// `"liquid"` (the default) or `"gas"`: an airborne quantity carried by the wind in the
    /// field's `FluidAir` (PHY-12, decision 0484), never in its liquid layers.
    #[serde(default)]
    pub phase: Phase,
    /// Gases: square metres a second it spreads by (0 to 100).
    #[serde(default)]
    pub diffusion: f32,
    /// Gases: metres a second it drifts down slopes toward low ground (a heavy gas; 0 to 10).
    #[serde(default)]
    pub settle: f32,
}

/// Whether a type is a liquid (in the field's layers) or a gas (in its `FluidAir`).
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Liquid,
    Gas,
}

/// Gases a field's air holds at most.
pub const MAX_GASES: usize = 4;

fn default_color() -> [f32; 4] {
    [0.15, 0.35, 0.6, 0.8]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    format: u32,
    types: Vec<FluidType>,
}

/// The types of one field, in file order (a type's id is its index).
#[derive(Debug, Clone, PartialEq)]
pub struct Types {
    pub list: Vec<FluidType>,
    /// The gases, in file order (a gas's id is its index here); never in `list`.
    pub gases: Vec<FluidType>,
}

impl Types {
    /// The built-in set used when a field names no file: one type, `water`.
    pub fn builtin() -> Self {
        Types {
            list: vec![FluidType {
                name: "water".into(),
                density: 1000.0,
                viscosity: 0.05,
                rest_depth: 0.0005,
                color: default_color(),
                glow: 0.0,
                dissolves_in: Vec::new(),
                meet: BTreeMap::new(),
                phase: Phase::Liquid,
                diffusion: 0.0,
                settle: 0.0,
            }],
            gases: Vec::new(),
        }
    }

    /// The strongest `glow` of the liquids, 0 when none glows.
    pub fn glow(&self) -> f32 {
        self.list.iter().fold(0.0, |m, t| m.max(t.glow))
    }

    /// Parses and checks a types file. The error names what is wrong, not the file (the
    /// caller adds that).
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: File = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if file.format != 1 {
            return Err(format!(
                "format {} is not known (this engine reads format 1)",
                file.format
            ));
        }
        if file.types.is_empty() || file.types.len() > MAX_TYPES {
            return Err(format!(
                "it defines {} types; 1 to {MAX_TYPES} are allowed",
                file.types.len()
            ));
        }
        for (i, t) in file.types.iter().enumerate() {
            if t.name.is_empty() || file.types[..i].iter().any(|o| o.name == t.name) {
                return Err(format!("type {i} has an empty or repeated name `{}`", t.name));
            }
            let finite = [t.density, t.viscosity, t.rest_depth]
                .iter()
                .all(|v| v.is_finite());
            if !finite || t.density <= 0.0 || t.density > 100_000.0 {
                return Err(format!(
                    "type `{}`: density must be above 0 and at most 100000 kg/m3",
                    t.name
                ));
            }
            if !(0.0..=1.0).contains(&t.viscosity) {
                return Err(format!("type `{}`: viscosity must be 0 to 1", t.name));
            }
            if !(0.0..=100.0).contains(&t.rest_depth) {
                return Err(format!("type `{}`: rest_depth must be 0 to 100 metres", t.name));
            }
            if !(0.0..=MAX_GLOW).contains(&t.glow) {
                return Err(format!("type `{}`: glow must be 0 to {MAX_GLOW}", t.name));
            }
        }
        for t in file.types.iter().filter(|t| t.phase == Phase::Gas) {
            if !t.dissolves_in.is_empty() || !t.meet.is_empty() {
                return Err(format!(
                    "gas `{}`: `dissolves_in` and `meet` are for liquids",
                    t.name
                ));
            }
            if !(t.diffusion.is_finite() && (0.0..=100.0).contains(&t.diffusion)) {
                return Err(format!("gas `{}`: diffusion must be 0 to 100 m2/s", t.name));
            }
            if !(t.settle.is_finite() && (0.0..=10.0).contains(&t.settle)) {
                return Err(format!("gas `{}`: settle must be 0 to 10 m/s", t.name));
            }
        }
        let (gases, list): (Vec<FluidType>, Vec<FluidType>) =
            file.types.into_iter().partition(|t| t.phase == Phase::Gas);
        if gases.len() > MAX_GASES {
            return Err(format!(
                "it defines {} gases; at most {MAX_GASES} are allowed",
                gases.len()
            ));
        }
        if list.is_empty() {
            return Err("it defines no liquid; a field needs at least one".into());
        }
        let t = Types { list, gases };
        t.check_mixing()?;
        Ok(t)
    }

    /// The `dissolves_in` and `meet` rules name known types and keep their limits.
    fn check_mixing(&self) -> Result<(), String> {
        let mut solutes = vec![0usize; self.list.len()];
        for t in &self.list {
            if t.dissolves_in.len() > MAX_CARRIERS {
                return Err(format!(
                    "type `{}` dissolves in {} types; at most {MAX_CARRIERS}",
                    t.name,
                    t.dissolves_in.len()
                ));
            }
            for (i, c) in t.dissolves_in.iter().enumerate() {
                let Some(ci) = self.id(c) else {
                    return Err(format!("type `{}` dissolves in unknown type `{c}`", t.name));
                };
                if *c == t.name || t.dissolves_in[..i].contains(c) {
                    return Err(format!("type `{}` lists `{c}` twice or itself", t.name));
                }
                if !self.list[ci as usize].dissolves_in.is_empty() {
                    return Err(format!(
                        "type `{}` dissolves in `{c}`, which dissolves itself: a carrier cannot dissolve",
                        t.name
                    ));
                }
                solutes[ci as usize] += 1;
            }
            for (other, event) in &t.meet {
                if self.id(other).is_none() || *other == t.name {
                    return Err(format!(
                        "type `{}` meets unknown type `{other}` or itself",
                        t.name
                    ));
                }
                if event.is_empty() || event.len() > MAX_EVENT {
                    return Err(format!(
                        "type `{}`: the event for meeting `{other}` must be 1 to {MAX_EVENT} bytes",
                        t.name
                    ));
                }
                if self
                    .list
                    .iter()
                    .any(|o| o.name == *other && o.meet.contains_key(&t.name))
                {
                    return Err(format!(
                        "`{}` and `{other}` both name their meeting; name it on one of them",
                        t.name
                    ));
                }
            }
        }
        if let Some(i) = solutes.iter().position(|n| *n > MAX_SOLUTES) {
            return Err(format!(
                "{} types dissolve in `{}`; a carrier takes at most {MAX_SOLUTES}",
                solutes[i], self.list[i].name
            ));
        }
        Ok(())
    }

    /// Meeting rules as `(a, b, event)` with `a < b`, by `a` then `b`.
    pub fn meets(&self) -> Vec<(u8, u8, String)> {
        let mut v: Vec<(u8, u8, String)> = Vec::new();
        for (i, t) in self.list.iter().enumerate() {
            for (other, event) in &t.meet {
                if let Some(o) = self.id(other) {
                    let (a, b) = if (i as u8) < o { (i as u8, o) } else { (o, i as u8) };
                    v.push((a, b, event.clone()));
                }
            }
        }
        v.sort();
        v
    }

    /// The id of the type called `name`.
    pub fn id(&self, name: &str) -> Option<u8> {
        self.list.iter().position(|t| t.name == name).map(|i| i as u8)
    }

    /// A gas's id (its index in `gases`).
    pub fn gas(&self, name: &str) -> Option<usize> {
        self.gases.iter().position(|t| t.name == name)
    }

    pub fn name(&self, id: u8) -> &str {
        self.list.get(id as usize).map_or("?", |t| t.name.as_str())
    }

    /// Integer constants for a step of `dt` seconds. Computed once per field from scene data
    /// with `libm`, so the same input gives the same integers on every machine.
    pub fn consts(&self, dt: f32) -> Vec<Consts> {
        let mut order: Vec<usize> = (0..self.list.len()).collect();
        // Densest first; equal densities keep file order.
        order.sort_by(|a, b| {
            let (da, db) = (self.list[*a].density, self.list[*b].density);
            db.total_cmp(&da).then(a.cmp(b))
        });
        let mut out = vec![Consts::default(); self.list.len()];
        for (rank, &i) in order.iter().enumerate() {
            let t = &self.list[i];
            // Flow kept per step: (1 - viscosity) per second, as a 16-bit fraction.
            let keep = libm::pow(f64::from(1.0 - t.viscosity), f64::from(dt));
            let keep_q16 = (libm::round(keep * 65536.0) as u64).min(65535);
            let mut carriers = [EMPTY; MAX_CARRIERS];
            for (slot, c) in carriers.iter_mut().zip(&t.dissolves_in) {
                *slot = self.id(c).unwrap_or(EMPTY);
            }
            out[i] = Consts {
                rho: (libm::round(f64::from(t.density)) as i64).max(1),
                rank: rank as u8,
                keep_q16,
                rest_um: libm::round(f64::from(t.rest_depth) * 1e6) as i64,
                solutes: [EMPTY; MAX_SOLUTES],
                carriers,
                wind_k: libm::round(
                    f64::from(1.0 - t.viscosity) * 65536.0 * 1000.0 / f64::from(t.density.max(1.0)),
                )
                .min(f64::from(1u32 << 26)) as i64,
            };
        }
        // Each carrier's dissolving types, in file order: their places in its layer.
        for (si, t) in self.list.iter().enumerate() {
            for c in &t.dissolves_in {
                let Some(ci) = self.id(c) else { continue };
                let places = &mut out[ci as usize].solutes;
                if let Some(p) = places.iter_mut().find(|p| **p == EMPTY) {
                    *p = si as u8;
                }
            }
        }
        out
    }
}

/// What the step needs of one type, all integers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Consts {
    /// Density in kg per cubic metre.
    pub rho: i64,
    /// Position in the densest-first order (0 lies lowest).
    pub rank: u8,
    /// Share of last step's flow kept, out of 65536.
    pub keep_q16: u64,
    /// Thinnest layer that flows, micrometres.
    pub rest_um: i64,
    /// Types dissolved in this one's layer, by place (`EMPTY`: none).
    pub solutes: [u8; MAX_SOLUTES],
    /// Carriers this type dissolves in, first choice first (`EMPTY`: none).
    pub carriers: [u8; MAX_CARRIERS],
    /// Share of the wind's push this type's surface takes, out of 65536: `1 - viscosity`,
    /// times water's density over its own (a light oil leans further), under 2^26.
    pub wind_k: i64,
}

impl Default for Consts {
    fn default() -> Self {
        Consts {
            rho: 0,
            rank: 0,
            keep_q16: 0,
            rest_um: 0,
            solutes: [EMPTY; MAX_SOLUTES],
            carriers: [EMPTY; MAX_CARRIERS],
            wind_k: 0,
        }
    }
}

impl Consts {
    /// The place of `solute` in this carrier's layer.
    pub fn place(&self, solute: u8) -> Option<usize> {
        self.solutes.iter().position(|s| *s == solute && solute != EMPTY)
    }

    pub fn dissolves(&self) -> bool {
        self.carriers[0] != EMPTY
    }

    pub fn carries(&self) -> bool {
        self.solutes[0] != EMPTY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_ranks_by_density() {
        let t = Types::parse(
            r#"{"format":1,"types":[{"name":"oil","density":850},{"name":"water","density":1000},
            {"name":"lava","density":2600,"viscosity":0.9,"rest_depth":0.2}]}"#,
        )
        .unwrap();
        let c = t.consts(1.0 / 60.0);
        assert_eq!([c[0].rank, c[1].rank, c[2].rank], [2, 1, 0]);
        assert_eq!(c[2].rest_um, 200_000);
        assert!(c[2].keep_q16 < c[1].keep_q16);
        assert_eq!(t.id("water"), Some(1));
    }

    #[test]
    fn gases_are_kept_apart_from_the_liquids() {
        let t = Types::parse(
            r#"{"format":1,"types":[{"name":"water","density":1000},
            {"name":"smoke","density":1.2,"phase":"gas","diffusion":0.1},
            {"name":"chlorine","density":3.2,"phase":"gas","settle":0.5}]}"#,
        )
        .unwrap();
        assert_eq!(t.list.len(), 1);
        assert_eq!(
            (t.gas("smoke"), t.gas("chlorine"), t.gas("water")),
            (Some(0), Some(1), None)
        );
        assert_eq!(t.id("smoke"), None);
        for bad in [
            r#"{"name":"g","density":1,"phase":"gas","settle":11}"#,
            r#"{"name":"g","density":1,"phase":"gas","diffusion":-1}"#,
            r#"{"name":"g","density":1,"phase":"gas","meet":{"water":"x"}}"#,
            r#"{"name":"g","density":1,"phase":"plasma"}"#,
        ] {
            let text = format!(r#"{{"format":1,"types":[{{"name":"water","density":1000}},{bad}]}}"#);
            assert!(Types::parse(&text).is_err(), "{bad}");
        }
        assert!(Types::parse(r#"{"format":1,"types":[{"name":"g","density":1,"phase":"gas"}]}"#).is_err());
    }

    #[test]
    fn refuses_unknown_keys_and_bad_values() {
        assert!(Types::parse(r#"{"format":1,"types":[{"name":"w","density":1,"shine":1}]}"#).is_err());
        assert!(Types::parse(r#"{"format":1,"types":[{"name":"w","density":1,"glow":17}]}"#).is_err());
        assert!(Types::parse(r#"{"format":2,"types":[{"name":"w","density":1}]}"#).is_err());
        assert!(Types::parse(r#"{"format":1,"types":[{"name":"w","density":0}]}"#).is_err());
        assert!(
            Types::parse(r#"{"format":1,"types":[{"name":"w","density":1},{"name":"w","density":2}]}"#)
                .is_err()
        );
    }

    #[test]
    fn mixing_rules_get_places_and_limits() {
        let t = Types::parse(
            r#"{"format":1,"types":[{"name":"water","density":1000},
            {"name":"silt","density":1600,"dissolves_in":["water"]},
            {"name":"salt","density":2100,"dissolves_in":["water"],"meet":{"lava":"hiss"}},
            {"name":"lava","density":2600,"meet":{"water":"steam"}}]}"#,
        )
        .unwrap();
        let c = t.consts(1.0 / 60.0);
        assert_eq!(c[0].solutes, [1, 2]);
        assert_eq!(c[1].carriers[0], 0);
        assert!(c[1].dissolves() && c[0].carries() && !c[3].carries());
        assert_eq!(c[0].place(2), Some(1));
        assert_eq!(
            t.meets(),
            vec![(0, 3, "steam".to_string()), (2, 3, "hiss".to_string())]
        );
        let bad = [
            r#"{"name":"a","density":1},{"name":"b","density":1,"dissolves_in":["c"]}"#,
            r#"{"name":"a","density":1},{"name":"b","density":1,"dissolves_in":["b"]}"#,
            r#"{"name":"a","density":1},{"name":"b","density":1,"dissolves_in":["a"]},
               {"name":"c","density":1,"dissolves_in":["a"]},{"name":"d","density":1,"dissolves_in":["a"]}"#,
            r#"{"name":"a","density":1,"dissolves_in":["b"]},{"name":"b","density":1,"dissolves_in":["c"]},
               {"name":"c","density":1}"#,
            r#"{"name":"a","density":1,"meet":{"b":"x"}},{"name":"b","density":1,"meet":{"a":"y"}}"#,
            r#"{"name":"a","density":1,"meet":{"b":""}},{"name":"b","density":1}"#,
        ];
        for b in bad {
            let text = format!(r#"{{"format":1,"types":[{b}]}}"#);
            assert!(Types::parse(&text).is_err(), "{b}");
        }
    }
}

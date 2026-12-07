//! Fluid types as data (decision 0719): a small JSON file a `FluidField` names, so a game or
//! a mod adds water, lava, oil or anything else without engine changes.
//!
//! ```json
//! {"format": 1, "types": [
//!   {"name": "water", "density": 1000, "viscosity": 0.05, "rest_depth": 0.0005,
//!    "color": [0.15, 0.35, 0.6, 0.8]}
//! ]}
//! ```
//!
//! Ownership: [`Types`] owns the parsed list; the step borrows the per-type integer
//! constants ([`Consts`]) it derives once per field.

use serde::Deserialize;

/// Most types one file may define (type ids are bytes, and a cell's refusal mask is a `u64`).
pub const MAX_TYPES: usize = 64;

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
}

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
            }],
        }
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
        }
        Ok(Types { list: file.types })
    }

    /// The id of the type called `name`.
    pub fn id(&self, name: &str) -> Option<u8> {
        self.list.iter().position(|t| t.name == name).map(|i| i as u8)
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
            out[i] = Consts {
                rho: (libm::round(f64::from(t.density)) as i64).max(1),
                rank: rank as u8,
                keep_q16,
                rest_um: libm::round(f64::from(t.rest_depth) * 1e6) as i64,
            };
        }
        out
    }
}

/// What the step needs of one type, all integers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Consts {
    /// Density in kg per cubic metre.
    pub rho: i64,
    /// Position in the densest-first order (0 lies lowest).
    pub rank: u8,
    /// Share of last step's flow kept, out of 65536.
    pub keep_q16: u64,
    /// Thinnest layer that flows, micrometres.
    pub rest_um: i64,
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
    fn refuses_unknown_keys_and_bad_values() {
        assert!(Types::parse(r#"{"format":1,"types":[{"name":"w","density":1,"glow":1}]}"#).is_err());
        assert!(Types::parse(r#"{"format":2,"types":[{"name":"w","density":1}]}"#).is_err());
        assert!(Types::parse(r#"{"format":1,"types":[{"name":"w","density":0}]}"#).is_err());
        assert!(
            Types::parse(r#"{"format":1,"types":[{"name":"w","density":1},{"name":"w","density":2}]}"#)
                .is_err()
        );
    }
}

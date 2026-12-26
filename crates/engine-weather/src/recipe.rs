//! The weather recipe (decision 0423): a small JSON file (`*.weather.json`) of numbers that
//! set how the field behaves. Every key has a default, so `{}` is the built-in temperate
//! recipe, the one a `Weather` with `recipe: ""` uses. Unknown keys are refused, so a typo is
//! seen at load.

use serde::Deserialize;

/// The recipe's numbers. Units are named in each key's comment.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Recipe {
    /// Weather seconds per game second (1 is real time; 600 shows a day in 144 s).
    pub time_scale: f64,
    /// Prevailing wind along X and Z, m/s. It also moves the pressure centres.
    pub wind: [f64; 2],
    /// Pressure centres alive at once (0 to 64).
    pub centres: u32,
    /// Strongest centre, hPa away from normal (lows and highs alternate by the seed).
    pub centre_hpa: f64,
    /// Radius of a centre, metres.
    pub centre_radius_m: f64,
    /// Weather seconds a centre lives before another replaces it.
    pub centre_life_s: f64,
    /// Wind turn around a centre: m/s per hPa at its radius.
    pub turn: f64,
    /// Base warmth, degrees C.
    pub temperature: f64,
    /// Warmest afternoon above the coldest night, degrees C (needs `TimeOfDay`).
    pub day_swing: f64,
    /// Degrees C full cloud takes off the day's warmth.
    pub cloud_shade: f64,
    /// Fraction of the way warmth moves toward its target per weather second.
    pub warm_rate: f64,
    /// Background humidity, thousandths.
    pub humidity: f64,
    /// How far seeded noise moves the background humidity up or down, thousandths.
    pub humidity_noise: f64,
    /// Size of the noise's features, metres.
    pub noise_m: f64,
    /// Fraction of the way humidity moves toward the background per weather second.
    pub wet_rate: f64,
    /// Humidity above which wet air becomes cloud, thousandths.
    pub condense: f64,
    /// Thousandths the threshold falls per hPa of low pressure (lows make cloud).
    pub lift: f64,
    /// Fraction of the excess that becomes cloud per weather second.
    pub condense_rate: f64,
    /// Cloud above which it rains, thousandths.
    pub rain_at: f64,
    /// Rain in nm/s per thousandth of cloud above `rain_at`.
    pub rain_rate: f64,
    /// Fraction of the cloud above `rain_at` that rains out per weather second.
    pub drain_rate: f64,
    /// Fraction of cloud that clears per weather second where it does not rain.
    pub clear_rate: f64,
    /// Counted water only (`WeatherWater`, WLD-23): height of the air column a cell's vapour
    /// fills, metres.
    pub air_depth_m: f64,
    /// Counted water only: evaporation from open water into dry air at 20 degrees C in calm,
    /// mm a day (less as the air fills, more with warmth and wind).
    pub evaporate_mm_day: f64,
    /// Counted water only: evaporation rises by this share per m/s of wind.
    pub evaporate_wind: f64,
    /// Counted water only: liquid water of a full cloud (cloud 1000), mm over the cell.
    pub cloud_full_mm: f64,
    /// True: start from the world recipe's climate where one covers a cell (WLD-18): its
    /// wetness is the background humidity and its warmth replaces `temperature` there.
    pub from_world: bool,
}

impl Default for Recipe {
    fn default() -> Self {
        Recipe {
            time_scale: 1.0,
            wind: [6.0, 1.0],
            centres: 6,
            centre_hpa: 15.0,
            centre_radius_m: 60_000.0,
            centre_life_s: 172_800.0,
            turn: 0.6,
            temperature: 12.0,
            day_swing: 8.0,
            cloud_shade: 4.0,
            warm_rate: 1.0 / 7200.0,
            humidity: 650.0,
            humidity_noise: 200.0,
            noise_m: 80_000.0,
            wet_rate: 1.0 / 3600.0,
            condense: 800.0,
            lift: 40.0,
            condense_rate: 1.0 / 1800.0,
            rain_at: 400.0,
            rain_rate: 4.0,
            drain_rate: 1.0 / 3600.0,
            clear_rate: 1.0 / 14_400.0,
            air_depth_m: 2000.0,
            evaporate_mm_day: 4.0,
            evaporate_wind: 0.1,
            cloud_full_mm: 2.0,
            from_world: false,
        }
    }
}

impl Recipe {
    /// Reads a recipe from JSON text.
    pub fn parse(text: &str) -> Result<Recipe, String> {
        let r: Recipe = serde_json::from_str(text).map_err(|e| e.to_string())?;
        r.check()?;
        Ok(r)
    }

    /// Refuses numbers the step cannot run with.
    pub fn check(&self) -> Result<(), String> {
        let all = [
            self.time_scale,
            self.wind[0],
            self.wind[1],
            self.centre_hpa,
            self.centre_radius_m,
            self.centre_life_s,
            self.turn,
            self.temperature,
            self.day_swing,
            self.cloud_shade,
            self.warm_rate,
            self.humidity,
            self.humidity_noise,
            self.noise_m,
            self.wet_rate,
            self.condense,
            self.lift,
            self.condense_rate,
            self.rain_at,
            self.rain_rate,
            self.drain_rate,
            self.clear_rate,
            self.air_depth_m,
            self.evaporate_mm_day,
            self.evaporate_wind,
            self.cloud_full_mm,
        ];
        if all.iter().any(|v| !v.is_finite()) {
            return Err("every number must be finite".into());
        }
        let positive = [
            ("time_scale", self.time_scale),
            ("centre_radius_m", self.centre_radius_m),
            ("centre_life_s", self.centre_life_s),
            ("noise_m", self.noise_m),
            ("air_depth_m", self.air_depth_m),
            ("cloud_full_mm", self.cloud_full_mm),
        ];
        if let Some((k, _)) = positive.iter().find(|(_, v)| *v <= 0.0) {
            return Err(format!("`{k}` must be above 0"));
        }
        let rates = [
            ("warm_rate", self.warm_rate),
            ("wet_rate", self.wet_rate),
            ("condense_rate", self.condense_rate),
            ("drain_rate", self.drain_rate),
            ("clear_rate", self.clear_rate),
            ("rain_rate", self.rain_rate),
            ("lift", self.lift),
            ("humidity_noise", self.humidity_noise),
            ("evaporate_mm_day", self.evaporate_mm_day),
            ("evaporate_wind", self.evaporate_wind),
        ];
        if let Some((k, _)) = rates.iter().find(|(_, v)| *v < 0.0) {
            return Err(format!("`{k}` must not be below 0"));
        }
        if self.air_depth_m > 20_000.0 || self.cloud_full_mm > 1000.0 {
            return Err("`air_depth_m` must be at most 20000 and `cloud_full_mm` at most 1000".into());
        }
        if self.centres > 64 {
            return Err("`centres` must be 0 to 64".into());
        }
        if self.time_scale > 100_000.0 {
            return Err("`time_scale` must be at most 100000".into());
        }
        if self.wind[0].abs() > 200.0 || self.wind[1].abs() > 200.0 {
            return Err("`wind` must be within 200 m/s".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_recipe_is_the_default_and_typos_are_refused() {
        assert_eq!(Recipe::parse("{}").unwrap(), Recipe::default());
        let r = Recipe::parse(r#"{"wind": [20, 0], "time_scale": 600}"#).unwrap();
        assert_eq!(r.wind, [20.0, 0.0]);
        assert!(Recipe::parse(r#"{"wnd": [1, 0]}"#).is_err());
        assert!(Recipe::parse(r#"{"time_scale": 0}"#).is_err());
        assert!(Recipe::parse(r#"{"centres": 65}"#).is_err());
    }
}

//! Weather operations (decisions 0423 and 0424, package WLD-14): `weather_read` (a summary,
//! samples at points, a rectangle at any cell size) and `weather_set` (paint values or a
//! front). Two operations, not three: a sample is a point of `weather_read`, which keeps the
//! tool listing small (decision 0424).
//!
//! A scene gets weather with `resource_set` (`Weather`). A live session is painted in place; a
//! scene file through a scratch simulation whose `WeatherState` is written back as one
//! validated edit, so a file and a session give the same bytes (the pattern of `fluid_edit`).
//!
//! Ownership: the scratch simulation is owned by this call and dropped at its end; what is
//! copied back is the `WeatherState` resource's JSON, an owned value.

use crate::edit::{EditTarget, apply, load_pending};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use engine_core::scene::Scene;
use engine_core::weather::{
    MAX_HELD_C, WarmthPlace, WeatherArea, WeatherQuantity, WeatherRect, in_units, values_from_units,
};
use engine_core::{Diagnostic, Errors, Sim};
use engine_weather::{Weather, WeatherState};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Most read cells one `weather_read` returns (about 8 KB of numbers).
const MAX_CELLS: u64 = 1024;
/// Most points one `weather_read` samples.
const MAX_POINTS: usize = 32;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "weather_read",
            "Weather after `ticks`: size, passes, totals; at `points` wind m/s, cloud, rain mm/h, \
             C, humidity, snow; `rect` cells of one `quantity` in grid units (rain mm3/s summed, \
             others means: mm/s, thousandths, C/100); `water` m3 when counted.",
            false,
            weather_read,
        ),
        op(
            "weather_set",
            "Paint weather into a circle (`at`, `radius`), a `rect`, a front (`line`, `width`) or \
             everywhere: `wind` [x, z] m/s, `cloud` 0-1, `rain` mm/h, `temperature` C, \
             `humidity` 0-1. Held warmth (kept, added each pass): `warmth_shift` C everywhere, \
             `warmth` C in the area; on a round world (`world`, `face`) a circle or everywhere.",
            true,
            weather_set,
        ),
    ]
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

fn no_weather(shown: &str) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, format!("{shown} has no working Weather"))
        .fix("add it with resource_set `Weather` {cell_m, size, origin, recipe, seed, period}; `observe_diagnostics` names a broken one (codes weather.*)")
        .into()
}

#[derive(Deserialize, JsonSchema)]
pub struct ReadInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// At most 32 [x, z].
    #[serde(default)]
    pub points: Vec<[f64; 2]>,
    /// [x, z, cell_m, nx, nz], whole metres; at most 1024 cells.
    pub rect: Option<[i64; 5]>,
    /// For `rect`; default rain.
    pub quantity: Option<String>,
    /// Round world's own weather (`WorldWeather`): its entity (default lowest).
    pub world: Option<u64>,
    /// With `world`: points are [s, t] metres on this face (0-5).
    pub face: Option<u32>,
}

#[derive(Serialize, JsonSchema)]
pub struct ReadOutput {
    pub tick: u64,
    /// Cells x, z; cell metres.
    pub size: [u32; 3],
    /// Passes done; rows of this pass; paints waiting.
    pub pass: [u64; 3],
    /// Mean cloud 0-1; rain m3/s; raining cells; mean C.
    pub totals: [f64; 4],
    /// Wind x, z m/s, cloud, rain mm/h, C, humidity, snow; null outside.
    pub points: Vec<Option<[f64; 7]>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<i64>,
    /// Held warmth shift, C (WLD-22); absent when none is held.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warmth_shift: Option<f64>,
    /// Counted water (WLD-23), m3: vapour, cloud, started, evaporated, rained, rained last
    /// pass, rain held for its trade; absent without `WeatherWater`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub water: Option<[f64; 7]>,
}

fn weather_read(agent: &mut Agent, input: ReadInput) -> Result<ReadOutput, Errors> {
    if input.points.len() > MAX_POINTS {
        return Err(bad(
            format!("more than {MAX_POINTS} points"),
            "split them into several calls",
        ));
    }
    let quantity = input.quantity.as_deref().unwrap_or("rain");
    let q = WeatherQuantity::parse(quantity).ok_or_else(|| {
        bad(
            format!("no weather quantity `{quantity}`"),
            "use wind_x, wind_z, cloud, rain, temperature or humidity",
        )
    })?;
    let rect = match input.rect {
        None => None,
        Some([x, z, cell, nx, nz]) => {
            let whole = |v: i64| u32::try_from(v).ok().filter(|v| *v >= 1);
            let (Some(cell_m), Some(nx), Some(nz)) = (whole(cell), whole(nx), whole(nz)) else {
                return Err(bad(
                    "`rect` cell_m, nx, nz must be 1 or more",
                    "[x, z, cell_m, nx, nz]",
                ));
            };
            if u64::from(nx) * u64::from(nz) > MAX_CELLS {
                return Err(bad(
                    format!("more than {MAX_CELLS} read cells"),
                    "use larger read cells or several calls",
                ));
            }
            Some(WeatherRect { x, z, cell_m, nx, nz })
        }
    };
    if input.world.is_some() || input.face.is_some() {
        return read_globe(agent, input);
    }
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &sim.world;
        let weather = world.get_resource::<Weather>().ok_or_else(|| no_weather(shown))?;
        let state = world
            .get_resource::<WeatherState>()
            .ok_or_else(|| no_weather(shown))?;
        let t = engine_weather::totals(world).ok_or_else(|| no_weather(shown))?;
        let mut values = Vec::new();
        if let Some(rect) = rect {
            engine_weather::read(world, rect, q, &mut values).map_err(|m| bad(m, "check `rect`"))?;
        }
        let points = input
            .points
            .iter()
            .map(|&[x, z]| engine_weather::sample(world, x, z).map(|s| in_units(&s)))
            .collect();
        Ok(ReadOutput {
            tick: world
                .get_resource::<engine_core::builtin::SimClock>()
                .map_or(0, |c| c.tick),
            size: [weather.size.x, weather.size.z, weather.cell_m],
            pass: [state.pass, u64::from(state.row), state.pending.len() as u64],
            // Cloud thousandths, rain mm3/s (to m3/s), warmth hundredths of a C.
            totals: [
                t[1] as f64 / 1000.0,
                t[2] as f64 / 1e9,
                t[3] as f64,
                t[4] as f64 / 100.0,
            ],
            points,
            values,
            warmth_shift: world
                .get_resource::<engine_weather::warmth::WeatherWarmth>()
                .map(|w| f64::from(w.shift_c) / 100.0),
            water: water_of(world),
        })
    })
}

/// The counted water of the flat weather in m3 (cm3 / 1e6), as `ReadOutput::water`.
fn water_of(world: &bevy_ecs::world::World) -> Option<[f64; 7]> {
    let t = engine_weather::water::totals(world)?;
    let last = world
        .get_resource::<engine_weather::WeatherGrid>()?
        .water
        .as_ref()?
        .books
        .last_rained;
    let m3 = |v: u64| v as f64 / 1e6;
    Some([
        m3(t[0]),
        m3(t[1]),
        m3(t[2]),
        m3(t[3]),
        m3(t[4]),
        m3(last),
        m3(t[5]),
    ])
}

/// `weather_read` of a round world's own weather (PHY-15, decision 0608): points per face.
fn read_globe(agent: &mut Agent, input: ReadInput) -> Result<ReadOutput, Errors> {
    if input.rect.is_some() {
        return Err(bad(
            "`rect` reads the flat weather only",
            "read a world's weather with `points` on a `face`",
        ));
    }
    let face = input.face.unwrap_or(0) as usize;
    with_world(agent, &input.target, |_, sim, _| {
        let world = &sim.world;
        let (_, t, size) = engine_weather::globe::totals(world, input.world).ok_or_else(|| {
            bad(
                "no world weather there",
                "put `WorldWeather` on the entity that has `RoundWorld`",
            )
        })?;
        let points = input
            .points
            .iter()
            .map(|&[x, z]| {
                engine_weather::globe::sample_face(world, input.world, face, x, z).map(|s| in_units(&s))
            })
            .collect();
        Ok(ReadOutput {
            tick: world
                .get_resource::<engine_core::builtin::SimClock>()
                .map_or(0, |c| c.tick),
            size: [6 * size[0] as u32, size[0] as u32, size[1] as u32],
            pass: [size[2], size[3], size[4]],
            totals: [
                t[1] as f64 / 1000.0,
                t[2] as f64 / 1e9,
                t[3] as f64,
                t[4] as f64 / 100.0,
            ],
            points,
            values: Vec::new(),
            warmth_shift: held_shift(world, input.world),
            water: globe_water(world, input.world),
        })
    })
}

/// The counted water of a round world (the lowest without `world`) in m3, as
/// `ReadOutput::water`.
fn globe_water(world: &bevy_ecs::world::World, on: Option<u64>) -> Option<[f64; 7]> {
    let globes = world.get_resource::<engine_weather::globe::Globes>()?;
    let id = on.or_else(|| globes.list.keys().next().copied())?;
    let (t, last) = engine_weather::water::totals_round(globes.list.get(&id)?)?;
    let m3 = |v: u64| v as f64 / 1e6;
    Some([
        m3(t[0]),
        m3(t[1]),
        m3(t[2]),
        m3(t[3]),
        m3(t[4]),
        m3(last),
        m3(t[5]),
    ])
}

/// The held warmth shift of a round world (the lowest without `world`), C.
fn held_shift(world: &bevy_ecs::world::World, on: Option<u64>) -> Option<f64> {
    let globes = world.get_resource::<engine_weather::globe::Globes>()?;
    let id = on.or_else(|| globes.list.keys().next().copied())?;
    let g = globes.list.get(&id)?;
    let w = world.get::<engine_weather::warmth::WorldWeatherWarmth>(g.entity)?;
    Some(f64::from(w.shift_c) / 100.0)
}

#[derive(Deserialize, JsonSchema)]
pub struct SetInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub at: Option<[f64; 2]>,
    #[serde(default)]
    pub radius: f64,
    pub rect: Option<[f64; 4]>,
    pub line: Option<[f64; 4]>,
    #[serde(default)]
    pub width: f64,
    pub wind: Option<[f64; 2]>,
    pub cloud: Option<f64>,
    pub rain: Option<f64>,
    pub temperature: Option<f64>,
    pub humidity: Option<f64>,
    /// Held warmth added to every cell, C (WLD-22).
    pub warmth_shift: Option<f64>,
    /// Held warmth of the cells in the area, C.
    pub warmth: Option<f64>,
    /// Round world (`WorldWeather`) for held warmth: its entity.
    pub world: Option<u64>,
    /// With `world`: the face (0-5) of `at`.
    pub face: Option<u32>,
}

#[derive(Serialize, JsonSchema)]
/// `queued`: a pass is under way and the paint applies at its end.
pub struct SetOutput {
    pub target: String,
    pub cells: u64,
    pub queued: bool,
}

fn area_of(input: &SetInput) -> Result<WeatherArea, Errors> {
    match (input.at, input.rect, input.line) {
        (Some([x, z]), None, None) => Ok(WeatherArea::Circle {
            x,
            z,
            radius: input.radius.max(0.0),
        }),
        (None, Some([x0, z0, x1, z1]), None) => Ok(WeatherArea::Rect { x0, z0, x1, z1 }),
        (None, None, Some([x0, z0, x1, z1])) => Ok(WeatherArea::Line {
            x0,
            z0,
            x1,
            z1,
            width: input.width.max(0.0),
        }),
        (None, None, None) => Ok(WeatherArea::All),
        _ => Err(bad(
            "give one of `at`, `rect` and `line`",
            "a circle, a rectangle, a front, or none for every cell",
        )),
    }
}

/// Paints in `sim`; returns the cells and whether the paint waits for the pass's end.
fn paint_in(
    sim: &mut Sim,
    area: WeatherArea,
    values: &engine_core::weather::WeatherValues,
) -> Result<(u64, bool), Errors> {
    let queued = sim
        .world
        .get_resource::<WeatherState>()
        .is_some_and(|s| s.row > 0);
    let cells = engine_weather::paint(&mut sim.world, area, values)
        .map_err(|m| bad(m, "`weather_read` shows the field"))?;
    Ok((cells, queued))
}

/// The held warmth changes a `weather_set` asks for (WLD-22): the shift, then the field.
fn warmth_of(input: &SetInput, area: WeatherArea) -> Result<Vec<(WarmthPlace, i32)>, Errors> {
    let face = input.face.unwrap_or(0) as usize;
    let mut out = Vec::new();
    for (value, place) in [
        (input.warmth_shift, WarmthPlace::Shift),
        (input.warmth, WarmthPlace::Field { area, face }),
    ] {
        if let Some(c) = value {
            if !(c.is_finite() && c.abs() <= f64::from(MAX_HELD_C) / 100.0) {
                return Err(bad(
                    format!("held warmth {c} C is out of range"),
                    "give -50 to 50 C",
                ));
            }
            out.push((place, (c * 100.0).round() as i32));
        }
    }
    if input.world.is_some() && out.is_empty() {
        return Err(bad(
            "a round world's weather takes held warmth only",
            "give `warmth_shift` or `warmth`; `weather_read` with `world` shows it",
        ));
    }
    Ok(out)
}

/// Paints and holds warmth in `sim`; returns the cells and whether a change waits for the
/// pass's end.
fn set_in(
    sim: &mut Sim,
    area: WeatherArea,
    values: &engine_core::weather::WeatherValues,
    held: &[(WarmthPlace, i32)],
    world: Option<u64>,
) -> Result<(u64, bool), Errors> {
    let mut cells = 0;
    let mut queued = false;
    if values.iter().any(Option::is_some) {
        (cells, queued) = paint_in(sim, area, values)?;
    }
    for (place, value) in held {
        queued |= match world {
            None => sim
                .world
                .get_resource::<WeatherState>()
                .is_some_and(|s| s.row > 0),
            Some(id) => sim
                .world
                .get_resource::<engine_weather::globe::Globes>()
                .and_then(|g| g.list.get(&id))
                .and_then(|g| {
                    sim.world
                        .get::<engine_weather::globe::WorldWeatherState>(g.entity)
                })
                .is_some_and(|s| s.row > 0),
        };
        let n = engine_weather::warmth::set(&mut sim.world, world, *place, *value)
            .map_err(|m| bad(m, "`weather_read` shows the field and the held shift"))?;
        cells = cells.max(n);
    }
    Ok((cells, queued))
}

/// Has the weather the call edits: the flat field, or with `world` a round world's own.
fn has_weather(sim: &Sim, world: Option<u64>) -> bool {
    match world {
        None => sim.world.get_resource::<Weather>().is_some(),
        Some(id) => engine_weather::globe::worlds(&sim.world)
            .iter()
            .any(|w| w.0 == id),
    }
}

fn weather_set(agent: &mut Agent, input: SetInput) -> Result<SetOutput, Errors> {
    let area = area_of(&input)?;
    let wind = input.wind.map_or([None, None], |[x, z]| [Some(x), Some(z)]);
    let values = values_from_units([
        wind[0],
        wind[1],
        input.cloud,
        input.rain,
        input.temperature,
        input.humidity,
    ])
    .map_err(|m| bad(m, "pass values in m/s, 0-1, mm/h and C"))?;
    let held = warmth_of(&input, area)?;
    if values.iter().all(Option::is_none) && held.is_empty() {
        return Err(bad(
            "no value to paint",
            "give `wind`, `cloud`, `rain`, `temperature`, `humidity`, `warmth_shift` or `warmth`",
        ));
    }
    if input.world.is_some() && values.iter().any(Option::is_some) {
        return Err(bad(
            "a round world's weather takes held warmth only",
            "paint a round world's weather from a script (`engine.weatherSet` on a world)",
        ));
    }
    let on = input.world;
    match (&input.target.scene, &input.target.session) {
        (None, Some(sid)) => {
            load_pending(agent, sid)?;
            let session = crate::session::get_mut(agent, sid)?;
            if !has_weather(&session.sim, on) {
                return Err(no_weather(&format!("session {sid}")));
            }
            let (cells, queued) = set_in(&mut session.sim, area, &values, &held, on)?;
            session.log("edit", format!("weather: {cells} cells"));
            Ok(SetOutput {
                target: format!("session {sid}"),
                cells,
                queued,
            })
        }
        (Some(file), None) => {
            let scratch = WorldTarget {
                session: None,
                scene: Some(file.clone()),
                seed: 0,
                ticks: 0,
                input: None,
            };
            let (cells, after) = with_world(agent, &scratch, |_, sim, shown| {
                if !has_weather(sim, on) {
                    return Err(no_weather(shown));
                }
                let (cells, _) = set_in(sim, area, &values, &held, on)?;
                Ok((cells, sim.snapshot()))
            })?;
            let (shown, _) = apply(agent, &input.target, |scene: &mut Scene, _| {
                // Owned copies: the scratch scene is dropped when the call ends.
                for name in ["WeatherState", "WeatherWarmth"] {
                    if let Some(v) = after.resources.get(name) {
                        scene.resources.insert(name.into(), v.clone());
                    }
                }
                if let Some(id) = on {
                    let held = after
                        .entities
                        .iter()
                        .find(|e| e.id == id)
                        .and_then(|e| e.components.get("WorldWeatherWarmth"));
                    if let (Some(v), Some(e)) = (held, scene.entities.iter_mut().find(|e| e.id == id)) {
                        e.components.insert("WorldWeatherWarmth".into(), v.clone());
                    }
                }
                Ok(())
            })?;
            Ok(SetOutput {
                target: shown,
                cells,
                queued: false,
            })
        }
        _ => Err(Diagnostic::error(
            codes::TARGET,
            "an edit needs exactly one of `scene` and `session`",
        )
        .fix("pass `scene` to edit a file, or `session` to edit a live world")
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(json: &str) -> SetInput {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn an_area_is_one_shape_or_everything() {
        assert_eq!(area_of(&input("{}")).unwrap(), WeatherArea::All);
        assert_eq!(
            area_of(&input(r#"{"at": [1, 2], "radius": 3}"#)).unwrap(),
            WeatherArea::Circle {
                x: 1.0,
                z: 2.0,
                radius: 3.0
            }
        );
        assert!(area_of(&input(r#"{"at": [1, 2], "rect": [0, 0, 1, 1]}"#)).is_err());
        assert!(matches!(
            area_of(&input(r#"{"line": [0, 0, 0, 9], "width": 4}"#)).unwrap(),
            WeatherArea::Line { width: 4.0, .. }
        ));
    }
}

//! Warmth a game holds (package WLD-22, decision 0801): a shift for the whole world and a field
//! of one value per weather cell, added to the warmth each cell relaxes toward, so a game warms
//! or cools a world without repainting the grid every pass.
//!
//! - Flat weather: the resource [`WeatherWarmth`] beside `Weather`. A round world's own
//!   weather: the component [`WorldWeatherWarmth`] beside `WorldWeather`.
//! - Both hold the shift, the field as text ([`codec::encode_one`], one string per 16 rows;
//!   none while no cell was set) and the changes that wait for the end of the pass under way.
//!   A change made before a pass's first row applies at once; any other waits, so the rows of a
//!   pass stay a function of the finished grid and of what held when the pass began.
//! - Set through [`WarmthAccess`](engine_core::weather::WarmthAccess) and the `weather_set`
//!   operation; read back with the same hook and `weather_read`.
//!
//! A scene without either keeps every bit it had: the step only sees a held value when one of
//! them is there.
//!
//! Ownership in C terms: the scene data (shift, text, waiting changes) is owned by the ECS
//! world; the decoded field is a flat `Vec<i32>` inside the runtime grid ([`Held`]), lent
//! read-only to the threads that do a pass's rows.

use crate::codec;
use crate::globe::{Globe, Globes, WorldWeatherState};
use crate::{MAX_PENDING, WeatherGrid, WeatherState, area_from, count_cells, in_area};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::weather::{MAX_HELD_C, WarmthPlace, WeatherArea};

/// Shape number of a change to the shift (0 to 3 are the areas of `WeatherPending`).
pub const SHIFT: u32 = 4;

/// Warmth the game holds over the flat weather (`Weather`). Scene data, saved and hashed.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct WeatherWarmth {
    /// Added to every cell, hundredths of a degree C (at most 5000 either way).
    pub shift_c: i32,
    /// The field, hundredths of a degree C per cell, one string per 16 rows; empty: none.
    pub rows: Vec<String>,
    /// Changes waiting for the end of the pass under way, in order.
    pub pending: Vec<WarmthChange>,
}

/// Warmth the game holds over a round world's own weather (`WorldWeather` on the same entity).
/// The field runs over the six faces side by side, as the world's grid does.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct WorldWeatherWarmth {
    pub shift_c: i32,
    pub rows: Vec<String>,
    pub pending: Vec<WarmthChange>,
}

/// One change: `shape` 4 sets the shift; 0 to 3 set the field in an area as a paint does
/// (circle `[x, z, radius]`, rectangle, line, every cell; on a round world a circle in strip
/// metres or every cell). `value` in hundredths of a degree C.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct WarmthChange {
    pub shape: u32,
    pub area: Vec<f64>,
    pub value: i32,
}

/// What a pass adds to a cell's warmth from the game. Runtime, built from the scene data.
#[derive(Debug, Clone, Default)]
pub struct Held {
    /// Either component is in the scene.
    pub on: bool,
    pub shift: i32,
    /// One value per cell, or empty while no cell was set.
    pub field: Vec<i32>,
}

impl Held {
    /// The warmth above the recipe's for cell `i`, hundredths of a degree C, from the world
    /// recipe's climate (`climate`, flat grids only) and what the game holds. `None` when
    /// neither is there, which keeps the step exactly as it was.
    pub fn lift(&self, climate: Option<i32>, i: usize) -> Option<f64> {
        if !self.on {
            return climate.map(f64::from);
        }
        let f = self.field.get(i).copied().unwrap_or(0);
        Some(f64::from(
            climate.unwrap_or(0).saturating_add(self.shift).saturating_add(f),
        ))
    }

    /// The shift and the field's value at cell `i`.
    pub fn at(&self, i: usize) -> [i32; 2] {
        [self.shift, self.field.get(i).copied().unwrap_or(0)]
    }
}

fn in_range(v: i32) -> bool {
    (-MAX_HELD_C..=MAX_HELD_C).contains(&v)
}

/// Reads the scene data into `held` for a grid `w` cells wide and `n` cells long.
fn load(
    held: &mut Held,
    (shift, rows, pending): (i32, &[String], &[WarmthChange]),
    w: usize,
    n: usize,
    round: bool,
) -> Result<(), String> {
    if !in_range(shift) {
        return Err(format!("`shift_c` {shift} is beyond {MAX_HELD_C} either way"));
    }
    if pending.len() > MAX_PENDING {
        return Err(format!("more than {MAX_PENDING} changes wait"));
    }
    for c in pending {
        check(c, round)?;
    }
    held.on = true;
    held.shift = shift;
    held.field.clear();
    if rows.is_empty() {
        return Ok(());
    }
    let want = codec::blocks(n);
    if rows.len() != want {
        return Err(format!("{} row blocks for a grid that has {want}", rows.len()));
    }
    let mut field = vec![0; w * n];
    let mut seen = vec![false; want];
    for text in rows {
        let b = codec::decode_one(&mut field, w, text)?;
        if std::mem::replace(&mut seen[b], true) {
            return Err(format!("block {b} is there twice"));
        }
    }
    if let Some(v) = field.iter().find(|v| !in_range(**v)) {
        return Err(format!("a field value {v} is beyond {MAX_HELD_C} either way"));
    }
    held.field = field;
    Ok(())
}

/// A change is one the step can apply.
fn check(c: &WarmthChange, round: bool) -> Result<(), String> {
    if !in_range(c.value) {
        return Err(format!(
            "a change of {} is beyond {MAX_HELD_C} either way",
            c.value
        ));
    }
    if !c.area.iter().all(|v| v.is_finite()) {
        return Err("a change's area numbers must be finite".into());
    }
    let ok = match c.shape {
        SHIFT | 3 => true,
        0 if round => c.area.len() == 3,
        _ if round => false,
        s => area_from(s, &c.area).is_some(),
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "shape {} with {} numbers is no change",
            c.shape,
            c.area.len()
        ))
    }
}

/// The text of the field (one string per block of rows).
fn encode(field: &[i32], w: usize, n: usize) -> Vec<String> {
    (0..codec::blocks(n))
        .map(|b| codec::encode_one(field, w, b))
        .collect()
}

/// Loads the flat weather's held warmth, if the scene has it.
pub(crate) fn load_flat(world: &World, grid: &mut WeatherGrid) -> Result<(), String> {
    let Some(w) = world.get_resource::<WeatherWarmth>() else {
        return Ok(());
    };
    load(
        &mut grid.held,
        (w.shift_c, &w.rows, &w.pending),
        grid.nx,
        grid.nz,
        false,
    )
}

/// Loads a round world's held warmth into its globe, if the entity has it.
pub(crate) fn load_round(w: Option<&WorldWeatherWarmth>, g: &mut Globe) -> Result<(), String> {
    let Some(w) = w else {
        return Ok(());
    };
    let (strip, n) = (g.strip(), g.n);
    load(&mut g.held, (w.shift_c, &w.rows, &w.pending), strip, n, true)
}

/// Applies one change to the flat weather. Returns the cells it covers.
fn apply_flat(grid: &mut WeatherGrid, w: &mut WeatherWarmth, c: &WarmthChange) -> u64 {
    let cells = (grid.nx * grid.nz) as u64;
    if c.shape == SHIFT {
        grid.held.shift = c.value;
        w.shift_c = c.value;
        return cells;
    }
    let Some(area) = area_from(c.shape, &c.area) else {
        return 0;
    };
    if grid.held.field.is_empty() {
        grid.held.field = vec![0; grid.nx * grid.nz];
    }
    let cell = f64::from(grid.cell_m);
    let mut count = 0;
    for z in 0..grid.nz {
        let cz = grid.origin[1] as f64 + (z as f64 + 0.5) * cell;
        for x in 0..grid.nx {
            let cx = grid.origin[0] as f64 + (x as f64 + 0.5) * cell;
            if in_area(area, cx, cz, cell / 2.0) {
                grid.held.field[z * grid.nx + x] = c.value;
                count += 1;
            }
        }
    }
    w.rows = encode(&grid.held.field, grid.nx, grid.nz);
    count
}

/// Applies one change to a round world. Returns the cells it covers.
fn apply_round(g: &mut Globe, w: &mut WorldWeatherWarmth, c: &WarmthChange) -> u64 {
    let (strip, n) = (g.strip(), g.n);
    if c.shape == SHIFT {
        g.held.shift = c.value;
        w.shift_c = c.value;
        return (strip * n) as u64;
    }
    if g.held.field.is_empty() {
        g.held.field = vec![0; strip * n];
    }
    let count = if c.shape == 3 {
        g.held.field.fill(c.value);
        (strip * n) as u64
    } else if let [x, z, r] = c.area[..] {
        // A circle in strip metres, on the face of its centre (as a paint of PHY-15).
        let cm = g.cell_m();
        let face = ((x / g.sphere.side).floor().max(0.0) as usize).min(crate::globe::FACES - 1);
        let mut count = 0;
        for j in 0..n {
            for i in 0..n {
                let (cx, cz) = ((face * n + i) as f64 * cm + 0.5 * cm, (j as f64 + 0.5) * cm);
                if (cx - x) * (cx - x) + (cz - z) * (cz - z) <= r * r {
                    g.held.field[j * strip + face * n + i] = c.value;
                    count += 1;
                }
            }
        }
        count
    } else {
        0
    };
    w.rows = encode(&g.held.field, strip, n);
    count
}

/// At the end of a flat pass: the changes that waited, in order.
pub(crate) fn finish_flat(world: &mut World, grid: &mut WeatherGrid) {
    let Some(mut w) = world.get_resource_mut::<WeatherWarmth>() else {
        return;
    };
    if w.pending.is_empty() {
        return;
    }
    let w = w.as_mut();
    for c in std::mem::take(&mut w.pending) {
        apply_flat(grid, w, &c);
    }
}

/// At the end of a round world's pass: the changes that waited, in order.
pub(crate) fn finish_round(world: &mut World, g: &mut Globe) {
    let Some(mut w) = world.get_mut::<WorldWeatherWarmth>(g.entity) else {
        return;
    };
    if w.pending.is_empty() {
        return;
    }
    let w = w.as_mut();
    for c in std::mem::take(&mut w.pending) {
        apply_round(g, w, &c);
    }
}

/// The numbers of a flat area, as a paint saves them.
fn numbers(area: WeatherArea) -> (u32, Vec<f64>) {
    match area {
        WeatherArea::Circle { x, z, radius } => (0, vec![x, z, radius.max(0.0)]),
        WeatherArea::Rect { x0, z0, x1, z1 } => (1, vec![x0, z0, x1, z1]),
        WeatherArea::Line {
            x0,
            z0,
            x1,
            z1,
            width,
        } => (2, vec![x0, z0, x1, z1, width.max(0.0)]),
        WeatherArea::All => (3, Vec::new()),
    }
}

/// Sets the held warmth (`WarmthAccess::set`): the flat weather when `world` is `None`, else
/// that round world's own. The component or resource is added when it is not there yet.
pub fn set(world: &mut World, on: Option<u64>, place: WarmthPlace, value: i32) -> Result<u64, String> {
    if !in_range(value) {
        return Err(format!(
            "warmth {:.2} C is beyond {} C either way",
            f64::from(value) / 100.0,
            MAX_HELD_C / 100
        ));
    }
    match on {
        None => set_flat(world, place, value),
        Some(id) => set_round(world, Some(id), place, value),
    }
}

fn set_flat(world: &mut World, place: WarmthPlace, value: i32) -> Result<u64, String> {
    let (shape, area) = match place {
        WarmthPlace::Shift => (SHIFT, Vec::new()),
        WarmthPlace::Field { area, .. } => numbers(area),
    };
    let change = WarmthChange { shape, area, value };
    check(&change, false)?;
    let row = world
        .get_resource::<WeatherState>()
        .ok_or("the scene has no Weather")?
        .row;
    let mut grid = world
        .remove_resource::<WeatherGrid>()
        .ok_or("the scene has no Weather")?;
    grid.held.on = true;
    let mut w = world.remove_resource::<WeatherWarmth>().unwrap_or_default();
    let out = if row == 0 {
        Ok(apply_flat(&mut grid, &mut w, &change))
    } else if w.pending.len() >= MAX_PENDING {
        Err(format!(
            "{MAX_PENDING} warmth changes already wait for the end of this pass"
        ))
    } else {
        let covers = match place {
            WarmthPlace::Shift => (grid.nx * grid.nz) as u64,
            WarmthPlace::Field { area, .. } => count_cells(&grid, area),
        };
        w.pending.push(change);
        Ok(covers)
    };
    world.insert_resource(w);
    world.insert_resource(grid);
    out
}

fn set_round(world: &mut World, on: Option<u64>, place: WarmthPlace, value: i32) -> Result<u64, String> {
    let mut globes = world
        .remove_resource::<Globes>()
        .ok_or_else(|| "the scene has no world weather".to_string())?;
    let out = (|| {
        let id = match on {
            Some(id) => id,
            None => *globes.list.keys().next().ok_or("no world weather")?,
        };
        let g = globes
            .list
            .get_mut(&id)
            .ok_or_else(|| format!("entity {id} has no world weather"))?;
        let (shape, area) = match place {
            WarmthPlace::Shift => (SHIFT, Vec::new()),
            WarmthPlace::Field {
                area: WeatherArea::All,
                ..
            } => (3, Vec::new()),
            WarmthPlace::Field {
                area: WeatherArea::Circle { x, z, radius },
                face,
            } => {
                if face >= crate::globe::FACES {
                    return Err(format!("face {face}: a round world has faces 0 to 5"));
                }
                (0, vec![face as f64 * g.sphere.side + x, z, radius.max(0.0)])
            }
            WarmthPlace::Field { .. } => {
                return Err("a round world's field is set in a circle on a face or everywhere".into());
            }
        };
        let change = WarmthChange { shape, area, value };
        check(&change, true)?;
        let row = world
            .get::<WorldWeatherState>(g.entity)
            .ok_or("the world has no weather state")?
            .row;
        g.held.on = true;
        let mut w = world
            .get::<WorldWeatherWarmth>(g.entity)
            .cloned()
            .unwrap_or_default();
        let covers = if row == 0 {
            apply_round(g, &mut w, &change)
        } else if w.pending.len() >= MAX_PENDING {
            return Err(format!(
                "{MAX_PENDING} warmth changes already wait for the end of this pass"
            ));
        } else {
            let c = g.cell_m();
            let all = (g.strip() * g.n) as u64;
            let covers = match change.area[..] {
                [_, _, r] => ((std::f64::consts::PI * r * r) / (c * c)).ceil() as u64,
                _ => all,
            };
            w.pending.push(change);
            covers.min(all)
        };
        // The component is small (a shift, the field's text and a few changes), and a world
        // holds one: written back whole rather than borrowed beside the grids.
        world.entity_mut(g.entity).insert(w);
        Ok(covers)
    })();
    world.insert_resource(globes);
    out
}

/// `WarmthAccess::get`: the shift and the field's value at a point, in use now.
pub fn get(world: &World, on: Option<u64>, face: usize, x: f64, z: f64) -> Option<[i32; 2]> {
    match on {
        None => {
            let grid = world.get_resource::<WeatherGrid>()?;
            if !grid.held.on {
                return None;
            }
            let i = grid.index(x, z)?;
            Some(grid.held.at(i))
        }
        Some(id) => {
            let globes = world.get_resource::<Globes>()?;
            let g = globes.list.get(&id)?;
            if !g.held.on || face >= crate::globe::FACES {
                return None;
            }
            let c = g.cell_m();
            let (fi, fj) = (x / c, z / c);
            if !(fi >= 0.0 && fj >= 0.0 && fi < g.n as f64 && fj < g.n as f64) {
                return None;
            }
            let i = (fj as usize) * g.strip() + face * g.n + fi as usize;
            Some(g.held.at(i))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_held_keeps_the_climate_alone() {
        let off = Held::default();
        assert_eq!(off.lift(None, 0), None);
        assert_eq!(off.lift(Some(150), 0), Some(150.0));
        let on = Held {
            on: true,
            shift: 300,
            field: vec![0, -50],
        };
        assert_eq!(on.lift(None, 0), Some(300.0));
        assert_eq!(on.lift(Some(100), 1), Some(350.0));
        assert_eq!(on.at(1), [300, -50]);
    }

    #[test]
    fn changes_out_of_range_or_shape_are_refused() {
        let c = |shape, area: Vec<f64>, value| WarmthChange { shape, area, value };
        assert!(check(&c(SHIFT, vec![], 300), false).is_ok());
        assert!(check(&c(SHIFT, vec![], 5001), false).is_err());
        assert!(check(&c(1, vec![0.0, 0.0, 1.0, 1.0], 5), false).is_ok());
        assert!(check(&c(1, vec![0.0, 0.0, 1.0, 1.0], 5), true).is_err());
        assert!(check(&c(0, vec![0.0, f64::NAN, 1.0], 5), true).is_err());
        assert!(check(&c(9, vec![], 5), false).is_err());
    }
}

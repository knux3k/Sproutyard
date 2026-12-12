//! Scatter (decisions 0431 and 0432, package WLD-4): many props, grass and stones from one
//! component, drawn in cells, swayed by the wind.
//!
//! - [`Scatter`] on an entity describes the whole cover: what to place, on which surface, how
//!   dense, the limits, a noise mask, random turn and scale, and a seed. Placement is computed
//!   ([`place`]), never stored per copy.
//! - Built copies live in the module's [`ScatterWorld`] resource, by cell, sorted by a random
//!   rank. They are a cache: rebuilt at load, after a restore, when the component changes and,
//!   per cell, when the ground seam reports an edit under it.
//! - Drawing: a bulk draw hook gives one bulk draw per cell and item, skips cells past
//!   `far_m` and thins cells past `thin_m`. Items with `sway` use the built-in sway shader
//!   while the scene has a `Wind` with some strength ([`grass`]); otherwise they are drawn as a
//!   still scatter, the same image.
//! - Optional colliders for large items (fixed cylinders, game bodies) up to
//!   [`MAX_COLLIDERS`] per scatter: the only part that is simulation state.
//!
//! Ownership: the component owns the description. [`ScatterWorld`] owns one [`State`] per
//! scatter, which owns its cells and their copy arrays; the draw hook borrows them and copies
//! the drawn slices into the frame's bulk draws, which the frame owns.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod grass;
pub mod place;

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::ground::{GroundAccess, GroundRect};
use engine_core::mesh::GameMeshes;
use engine_core::module::{EventLog, Stage};
use engine_core::scene::SceneId;
use engine_core::shader::{GameShaders, ShaderMaterial};
use engine_core::spatial::{
    BulkDraw, BulkDrawContext, BulkDrawHooks, Color, Hidden, Material, Transform, Vec3,
};
use engine_core::wind::Wind;
use engine_core::{Diagnostic, Errors, Module, Registry, Result};
use engine_physics::components::{BodyKind, ColliderShape};
use engine_physics::{GameBody, Physics};
use place::{Dropped, Layout, Placed};
use std::collections::BTreeMap;

/// Stable error codes.
pub mod codes {
    /// A scatter's fields are out of range.
    pub const SCATTER: &str = "scatter.scatter";
}

/// Most items in one scatter.
pub const MAX_ITEMS: usize = 16;
/// Most candidates (grid points) in one scatter: bounds the copies a scatter can hold.
pub const MAX_CANDIDATES: u64 = 1_000_000;
/// Most cells in one scatter (a cell index fits 16 bits of a body key).
pub const MAX_CELLS: u64 = 65_536;
/// Most colliders one scatter makes, counted in cell order.
pub const MAX_COLLIDERS: usize = 4096;
/// Game body keys with this bit set belong to scatters: bits 32..61 hold the scatter's scene
/// id, 16..32 the cell, 0..16 the collider's number in its cell.
pub const KEY_BIT: u64 = 1 << 61;

/// What the copies stand on.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScatterSurface {
    /// The ground seam (a terrain): copies follow sculpting.
    #[default]
    Ground,
    /// Scene colliders under the area, found by a ray cast down from `reach` metres above the
    /// entity (game bodies and sensors are skipped). Placed at load and when the scatter
    /// changes.
    Colliders,
}

/// One kind of thing to place.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct ScatterItem {
    /// Model asset (`primitive:...`, a glTF path relative to the scene, `mesh:<name>`), or
    /// `mesh:scatter/grass` for the built-in grass tuft (0.5 m tall).
    pub asset: String,
    /// Share of the copies, relative to the other items' weights (0 or more).
    pub weight: f32,
    /// Height of the model at scale 1 in metres: how tall a collider is and where sway is
    /// strongest.
    pub height_m: f32,
    /// 0: still. Above 0 (up to 1): the share of its height the tip bends in a 10 m/s wind.
    pub sway: f32,
    /// Above 0: each copy gets a fixed cylinder of this radius (times its scale).
    pub collider_radius: f32,
    /// Linear colour for every copy (roughness 0.85, not metallic), replacing the model's own
    /// material. White keeps the model's own look, textures included.
    pub color: Color,
}

/// Many copies on a surface, placed from a seed (decision 0431). The area is `size_x` by
/// `size_z` metres centred on the entity's position; only the position of the `Transform` is
/// used.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Scatter {
    /// Up to 16 items.
    pub items: Vec<ScatterItem>,
    pub surface: ScatterSurface,
    pub size_x: f32,
    pub size_z: f32,
    /// Copies per square metre before limits (capped at `1 / spacing^2`).
    pub density: f32,
    /// Least distance between two copies in metres.
    pub spacing: f32,
    /// World heights a copy may stand at, metres.
    pub min_height: f32,
    pub max_height: f32,
    /// Steepest ground a copy stands on, degrees (90: any).
    pub max_slope_degrees: f32,
    /// Size of the noise mask's patches in metres; 0 is no mask.
    pub mask_m: f32,
    /// Copies stand where the mask (-1 to 1) is above this; 0 covers about half the area.
    pub mask_cut: f32,
    /// Random turn about +Y, 0 to 360 degrees.
    pub turn_degrees: f32,
    /// Random size, uniform between these.
    pub scale_min: f32,
    pub scale_max: f32,
    pub seed: u32,
    /// For `Colliders`: how far above and below the entity the ray looks, metres.
    pub reach: f32,
    /// Side of a drawing cell in metres (rounded to whole grid steps), 1 to 256.
    pub cell_m: f32,
    /// Cells farther than this from the camera are not drawn; 0 draws all.
    pub far_m: f32,
    /// From this distance a cell draws a falling share of its copies, none at `far_m`; 0 never
    /// thins.
    pub thin_m: f32,
}

/// Places a [`Scatter`]'s copies only where the world recipe's scatter rule `rule` holds
/// (package WLD-18, decision 0582): by layer, climate, height and slope as the recipe made the
/// ground. Without a recipe that has the rule, no copy stands.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct ScatterClimate {
    pub rule: String,
}

impl Default for Scatter {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            surface: ScatterSurface::Ground,
            size_x: 32.0,
            size_z: 32.0,
            density: 1.0,
            spacing: 0.0,
            min_height: -10_000.0,
            max_height: 10_000.0,
            max_slope_degrees: 90.0,
            mask_m: 0.0,
            mask_cut: 0.0,
            turn_degrees: 360.0,
            scale_min: 1.0,
            scale_max: 1.0,
            seed: 0,
            reach: 50.0,
            cell_m: 16.0,
            far_m: 0.0,
            thin_m: 0.0,
        }
    }
}

/// The value rule for `Scatter`: finite numbers in range, 1 to 16 items with some weight,
/// and a grid within [`MAX_CANDIDATES`] and [`MAX_CELLS`].
pub fn check_scatter(value: &mut dyn Reflect) -> std::result::Result<(), String> {
    let Some(s) = value.downcast_mut::<Scatter>() else {
        return Err("a value of another type was given for `Scatter`".to_string());
    };
    check(s)
}

fn check(s: &Scatter) -> std::result::Result<(), String> {
    if s.items.is_empty() || s.items.len() > MAX_ITEMS {
        return Err(format!(
            "items has {} entries; give 1 to {MAX_ITEMS}",
            s.items.len()
        ));
    }
    for (i, it) in s.items.iter().enumerate() {
        let ok = it.weight.is_finite()
            && it.weight >= 0.0
            && it.height_m.is_finite()
            && it.height_m > 0.0
            && it.sway.is_finite()
            && (0.0..=1.0).contains(&it.sway)
            && it.collider_radius.is_finite()
            && it.collider_radius >= 0.0;
        let c = [it.color.r, it.color.g, it.color.b, it.color.a];
        let ok = ok && c.iter().all(|v| v.is_finite() && *v >= 0.0);
        if !ok || it.asset.is_empty() {
            return Err(format!(
                "item {i} needs an asset, a weight 0 or more, height_m above 0, sway 0 to 1 and collider_radius 0 or more"
            ));
        }
    }
    if s.items.iter().all(|i| i.weight <= 0.0) {
        return Err("every item has weight 0; give one a weight above 0".to_string());
    }
    let nums = [
        s.size_x,
        s.size_z,
        s.density,
        s.spacing,
        s.min_height,
        s.max_height,
        s.max_slope_degrees,
        s.mask_m,
        s.mask_cut,
        s.turn_degrees,
        s.scale_min,
        s.scale_max,
        s.reach,
        s.cell_m,
        s.far_m,
        s.thin_m,
    ];
    if !nums.iter().all(|v| v.is_finite()) {
        return Err("every number must be finite".to_string());
    }
    if s.size_x <= 0.0 || s.size_z <= 0.0 || s.density <= 0.0 || s.spacing < 0.0 {
        return Err("size_x, size_z and density must be above 0 and spacing 0 or more".to_string());
    }
    if s.min_height > s.max_height {
        return Err("min_height is above max_height".to_string());
    }
    if !(0.0..=90.0).contains(&s.max_slope_degrees) || !(0.0..=360.0).contains(&s.turn_degrees) {
        return Err("max_slope_degrees must be 0 to 90 and turn_degrees 0 to 360".to_string());
    }
    if s.mask_m < 0.0 || !(-1.0..=1.0).contains(&s.mask_cut) {
        return Err("mask_m must be 0 or more and mask_cut -1 to 1".to_string());
    }
    if s.scale_min <= 0.0 || s.scale_max < s.scale_min {
        return Err("scale_min must be above 0 and scale_max at least scale_min".to_string());
    }
    if s.reach <= 0.0 || !(1.0..=256.0).contains(&s.cell_m) || s.far_m < 0.0 || s.thin_m < 0.0 {
        return Err("reach must be above 0, cell_m 1 to 256, far_m and thin_m 0 or more".to_string());
    }
    let lay = Layout::of(s, [0.0, 0.0]);
    if lay.candidates() > MAX_CANDIDATES {
        return Err(format!(
            "the area holds {} grid points; at most {MAX_CANDIDATES}: lower density, raise spacing or split the area",
            lay.candidates()
        ));
    }
    if lay.cells() > MAX_CELLS {
        return Err(format!(
            "the area has {} cells; at most {MAX_CELLS}: raise cell_m",
            lay.cells()
        ));
    }
    Ok(())
}

pub struct ScatterModule;

/// What the module built from the scatters. Not simulation state: rebuilt from the
/// components at load and after a restore (bodies come back from the physics snapshot).
#[derive(Resource, Default)]
pub struct ScatterWorld {
    scatters: BTreeMap<u64, State>,
    /// Scratch list of placed copies, kept to reuse its memory between cells.
    scratch: Vec<Placed>,
    /// Half angle in radians of the cone round the camera's forward outside which whole cells
    /// are skipped (decision 0432), or `None` to draw every cell's copies for the renderer to
    /// cull (no camera, several cameras, or an orthographic one). Taken from the scene's one
    /// perspective camera at each refresh: presentation only.
    view_cone: Option<f32>,
}

/// One scatter's built copies.
pub struct State {
    entity: Entity,
    /// The component and position this was built from. A copy, compared each tick to find
    /// changes (cheaper and simpler than a hash of twenty numbers and a few strings).
    src: Scatter,
    at: [f32; 3],
    off: bool,
    /// Whether the world had a ground seam when this was built.
    had_ground: bool,
    /// The `ScatterClimate` rule it was built with.
    rule: Option<String>,
    layout: Layout,
    cells: Vec<Cell>,
    /// Colliders by key: base point, half height, radius.
    colliders: BTreeMap<u64, [f32; 5]>,
    capped: bool,
    failed: bool,
}

/// One cell's copies, by item.
#[derive(Default)]
struct Cell {
    /// Centre (x, z) and half diagonal, for the distance test; lowest and highest copy base,
    /// for the view cone.
    centre: [f32; 2],
    radius: f32,
    y_range: [f32; 2],
    runs: Vec<Run>,
    dropped: Dropped,
}

/// Copies of one item in a cell, in rank order.
struct Run {
    item: u16,
    transforms: Vec<[f32; 12]>,
    /// Base point and height per copy, for the sway shader.
    values: Vec<[f32; 4]>,
}

impl Module for ScatterModule {
    fn name(&self) -> &'static str {
        "scatter"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Scatter>();
        r.register_component::<ScatterClimate>();
        r.set_check("Scatter", check_scatter);
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // After physics: ground edits of this tick are known (the seam clears them at `End`),
        // and colliders made here take part from the next step on.
        schedule.add_systems(scatter_tick.in_set(Stage::Effects));
    }

    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["Scatter", "ScatterClimate"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<ScatterWorld>();
        if !any_scatter(world) {
            return Ok(());
        }
        let errors = refresh(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }
    // No `save` or `load`: on a restore `init` places the copies again from the component,
    // with the same body keys, and the physics snapshot puts the bodies back as they were.
}

fn install(world: &mut World) {
    BulkDrawHooks::add(world, draw);
    GameShaders::set_in(world, grass::SHADER, grass::SHADER_SOURCE);
    let has = world
        .get_resource::<GameMeshes>()
        .is_some_and(|m| m.get(grass::MESH).is_some());
    if !has {
        // The tuft is a fixed table of numbers: building it cannot fail validation.
        if let Err(e) = GameMeshes::set_in(world, grass::MESH, grass::tuft()) {
            log_error(world, None, &format!("grass mesh: {e}"));
        }
    }
    world.insert_resource(ScatterWorld::default());
}

fn any_scatter(world: &mut World) -> bool {
    world
        .try_query::<&Scatter>()
        .is_some_and(|mut q| q.iter(world).next().is_some())
}

/// `present` is kept between ticks so a scene without scatters builds no query each tick.
fn scatter_tick(world: &mut World, present: &mut QueryState<(), With<Scatter>>) {
    if !world.contains_resource::<ScatterWorld>() && present.iter(world).next().is_none() {
        return;
    }
    for d in refresh(world) {
        log_error(world, d.entity, &d.message);
    }
}

fn log_error(world: &mut World, entity: Option<u64>, message: &str) {
    let tick = world
        .get_resource::<engine_core::builtin::SimClock>()
        .map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        log.push(
            tick,
            "scatter_error",
            entity,
            None,
            serde_json::json!({ "message": message }),
        );
    }
}

/// Brings every scatter's copies and colliders up to date: a scatter whose component,
/// position or on/off state changed is placed again whole; cells under ground edited since the
/// last tick are placed again alone. Cheap when nothing changed. Returns a diagnostic per
/// scatter that cannot be placed (it then draws nothing and has no colliders).
pub fn refresh(world: &mut World) -> Vec<Diagnostic> {
    if !world.contains_resource::<ScatterWorld>() {
        install(world);
    }
    let Some(mut sw) = world.remove_resource::<ScatterWorld>() else {
        return Vec::new();
    };
    let mut errors = Vec::new();
    let mut q = world.query_filtered::<(Entity, &SceneId, Option<&Transform>, Has<Off>), With<Scatter>>();
    let mut list: Vec<(Entity, u64, [f32; 3], bool)> = q
        .iter(world)
        .map(|(e, id, t, off)| {
            let p = t.map_or(Vec3::default(), |t| t.translation);
            (e, id.0, [p.x, p.y, p.z], off)
        })
        .collect();
    list.sort_by_key(|t| t.1);
    let ground = world.get_resource::<GroundAccess>().copied();
    let mut rects: Vec<GroundRect> = Vec::new();
    if let Some(g) = ground {
        (g.changed)(world, &mut rects);
    }
    let physics = world.contains_resource::<Physics>();
    sw.view_cone = view_cone(world);
    let mut scratch = std::mem::take(&mut sw.scratch);
    for (e, id, at, off) in &list {
        let Some(scatter) = world.get::<Scatter>(*e) else {
            continue;
        };
        let rule = world.get::<ScatterClimate>(*e).map(|c| c.rule.as_str());
        let same = sw.scatters.get(id).is_some_and(|s| {
            s.src == *scatter
                && s.rule.as_deref() == rule
                && s.at == *at
                && s.off == *off
                && (s.had_ground || ground.is_none() || s.src.surface != ScatterSurface::Ground)
        });
        if !same {
            // The copy is the change-detection baseline (see `State::src`).
            let src = scatter.clone();
            let mut st = State {
                entity: *e,
                layout: Layout::of(&src, [f64::from(at[0]), f64::from(at[2])]),
                src,
                at: *at,
                off: *off,
                had_ground: ground.is_some(),
                rule: rule.map(str::to_owned), // the baseline, as `src`
                cells: Vec::new(),
                colliders: sw.scatters.remove(id).map(|s| s.colliders).unwrap_or_default(),
                capped: false,
                failed: false,
            };
            if let Err(msg) = check(&st.src) {
                st.failed = true;
                errors.push(
                    Diagnostic::error(codes::SCATTER, msg)
                        .entity(*id)
                        .component("Scatter")
                        .fix("`scatter_preview` shows the scatter; fix the field the message names"),
                );
            } else {
                let n = st.layout.cells() as usize;
                st.cells.reserve(n);
                for c in 0..n as u32 {
                    let (cx, cz) = (c % st.layout.cells_x, c / st.layout.cells_x);
                    st.cells.push(build_cell(
                        world,
                        &st.src,
                        st.rule.as_deref(),
                        &st.layout,
                        at[1],
                        cx,
                        cz,
                        &mut scratch,
                    ));
                }
            }
            sync_colliders(world, *id, &mut st, physics);
            sw.scatters.insert(*id, st);
            continue;
        }
        let Some(st) = sw.scatters.get_mut(id) else {
            continue;
        };
        st.entity = *e;
        if st.failed || rects.is_empty() || st.src.surface != ScatterSurface::Ground {
            continue;
        }
        let cells = cells_under(&st.layout, &rects);
        if cells.is_empty() {
            continue;
        }
        for c in cells {
            let (cx, cz) = (c % st.layout.cells_x, c / st.layout.cells_x);
            let cell = build_cell(
                world,
                &st.src,
                st.rule.as_deref(),
                &st.layout,
                at[1],
                cx,
                cz,
                &mut scratch,
            );
            if let Some(slot) = st.cells.get_mut(c as usize) {
                *slot = cell;
            }
        }
        sync_colliders(world, *id, st, physics);
    }
    sw.scratch = scratch;
    let gone: Vec<u64> = sw
        .scatters
        .keys()
        .filter(|id| !list.iter().any(|l| l.1 == **id))
        .copied()
        .collect();
    for id in gone {
        if let Some(mut st) = sw.scatters.remove(&id) {
            st.cells.clear();
            st.failed = true;
            sync_colliders(world, id, &mut st, physics);
        }
    }
    world.insert_resource(sw);
    errors
}

/// Cells whose square (grown by one grid step, for copies jittered over the edge) meets an
/// edited rectangle, in index order without repeats.
fn cells_under(lay: &Layout, rects: &[GroundRect]) -> Vec<u32> {
    let side = lay.cell_side();
    let mut out = Vec::new();
    for r in rects {
        let (x0, z0) = (r.x_mm as f64 / 1000.0, r.z_mm as f64 / 1000.0);
        let (x1, z1) = (x0 + r.width_mm as f64 / 1000.0, z0 + r.depth_mm as f64 / 1000.0);
        let range = |a: f64, b: f64, origin: f64, n: u32| -> Option<(u32, u32)> {
            let lo = libm::floor((a - lay.step - origin) / side);
            let hi = libm::floor((b + lay.step - origin) / side);
            if hi < 0.0 || lo >= f64::from(n) {
                return None;
            }
            Some((lo.max(0.0) as u32, (hi as u32).min(n - 1)))
        };
        let (Some((cx0, cx1)), Some((cz0, cz1))) = (
            range(x0, x1, lay.x0, lay.cells_x),
            range(z0, z1, lay.z0, lay.cells_z),
        ) else {
            continue;
        };
        for cz in cz0..=cz1 {
            for cx in cx0..=cx1 {
                out.push(lay.cell_index(cx, cz));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Places cell `(cx, cz)` on the scatter's surface. `y` is the entity's height (the top of
/// the ray for `Colliders`).
#[allow(clippy::too_many_arguments)]
fn build_cell(
    world: &World,
    s: &Scatter,
    rule: Option<&str>,
    lay: &Layout,
    y: f32,
    cx: u32,
    cz: u32,
    scratch: &mut Vec<Placed>,
) -> Cell {
    let side = lay.cell_side();
    let x0 = lay.x0 + f64::from(cx) * side;
    let z0 = lay.z0 + f64::from(cz) * side;
    let mut cell = Cell {
        centre: [(x0 + side * 0.5) as f32, (z0 + side * 0.5) as f32],
        radius: (side * std::f64::consts::FRAC_1_SQRT_2 + lay.step) as f32,
        ..Cell::default()
    };
    let ground = world.get_resource::<GroundAccess>().map(|g| g.height_at);
    let reach = s.reach;
    let mut on_ground = |x: f64, z: f64| ground.and_then(|f| f(world, x, z));
    let mut on_colliders = |x: f64, z: f64| {
        let opts = engine_physics::QueryOptions {
            exclude: None,
            skip_sensors: true,
            skip_bodies: true,
            tiles: false,
            layers: 0,
        };
        engine_physics::raycast_first(
            world,
            [x as f32, y + reach, z as f32],
            [0.0, -1.0, 0.0],
            2.0 * reach,
            opts,
        )
        .map(|h| {
            (
                f64::from(h.point[1]),
                [
                    f64::from(h.normal[0]),
                    f64::from(h.normal[1]),
                    f64::from(h.normal[2]),
                ],
            )
        })
    };
    let surface: place::Surface<'_> = match s.surface {
        ScatterSurface::Ground => &mut on_ground,
        ScatterSurface::Colliders => &mut on_colliders,
    };
    // A recipe's scatter rule (WLD-18): asked through the climate seam, so this crate does
    // not link the terrain module.
    let climate = world
        .get_resource::<engine_core::climate::ClimateAccess>()
        .map(|c| c.keep);
    let mut by_climate = |x: f64, y: f64, z: f64| {
        rule.is_some_and(|r| climate.and_then(|f| f(world, r, [x, y, z])).unwrap_or(false))
    };
    let keep: Option<place::Keep<'_>> = rule.map(|_| &mut by_climate as place::Keep<'_>);
    place::place_cell(s, lay, cx, cz, surface, keep, scratch, &mut cell.dropped);
    cell.y_range = scratch.iter().fold([f32::MAX, f32::MIN], |r, p| {
        let y = p.pos[1] as f32;
        [r[0].min(y), r[1].max(y)]
    });
    for (i, item) in s.items.iter().enumerate() {
        let n = scratch.iter().filter(|p| usize::from(p.item) == i).count();
        if n == 0 {
            continue;
        }
        let mut run = Run {
            item: i as u16,
            transforms: Vec::with_capacity(n),
            values: Vec::with_capacity(if item.sway > 0.0 { n } else { 0 }),
        };
        for p in scratch.iter().filter(|p| usize::from(p.item) == i) {
            run.transforms.push(place::transform(p));
            if item.sway > 0.0 {
                run.values.push([
                    p.pos[0] as f32,
                    p.pos[1] as f32,
                    p.pos[2] as f32,
                    (f64::from(item.height_m) * p.scale) as f32,
                ]);
            }
        }
        cell.runs.push(run);
    }
    cell
}

/// Makes the game bodies match the copies of items with a collider: removes those no longer
/// wanted or moved, adds the new ones, in key order. At most [`MAX_COLLIDERS`] per scatter,
/// counted in cell order.
fn sync_colliders(world: &mut World, id: u64, st: &mut State, physics: bool) {
    let mut want: BTreeMap<u64, [f32; 5]> = BTreeMap::new();
    st.capped = false;
    let usable = physics && !st.off && !st.failed && id < (1 << 29);
    if usable && st.src.items.iter().any(|i| i.collider_radius > 0.0) {
        'cells: for (c, cell) in st.cells.iter().enumerate() {
            let mut k = 0u64;
            for run in &cell.runs {
                let Some(item) = st.src.items.get(usize::from(run.item)) else {
                    continue;
                };
                if item.collider_radius <= 0.0 {
                    continue;
                }
                for t in &run.transforms {
                    if want.len() >= MAX_COLLIDERS {
                        st.capped = true;
                        break 'cells;
                    }
                    let scale = t[4];
                    let key = KEY_BIT | (id << 32) | ((c as u64) << 16) | k;
                    k += 1;
                    want.insert(
                        key,
                        [
                            t[9],
                            t[10],
                            t[11],
                            item.height_m * scale * 0.5,
                            item.collider_radius * scale,
                        ],
                    );
                }
            }
        }
    }
    if !physics {
        st.colliders = want;
        return;
    }
    let stale: Vec<u64> = st
        .colliders
        .iter()
        .filter(|(k, v)| want.get(k) != Some(v))
        .map(|(k, _)| *k)
        .collect();
    for k in stale {
        engine_physics::remove_body(world, k);
        st.colliders.remove(&k);
    }
    for (k, v) in &want {
        if st.colliders.get(k) == Some(v) {
            continue;
        }
        let body = GameBody {
            kind: BodyKind::Fixed,
            shape: ColliderShape::Cylinder {
                half_height: v[3],
                radius: v[4],
            },
            position: [v[0], v[1] + v[3], v[2]],
            ..GameBody::default()
        };
        match engine_physics::add_body(world, *k, &body) {
            Ok(()) => {
                st.colliders.insert(*k, *v);
            }
            Err(e) => {
                log_error(world, Some(id), &format!("collider: {e}"));
                break;
            }
        }
    }
}

/// The bulk draw hook: per cell and item, the copies the distance to the eye allows.
fn draw(world: &World, ctx: &BulkDrawContext, out: &mut Vec<BulkDraw>) {
    let Some(sw) = world.get_resource::<ScatterWorld>() else {
        return;
    };
    let wind = world.get_resource::<Wind>().filter(|w| w.strength > 0.0);
    for st in sw.scatters.values() {
        if st.off || st.failed || world.get::<Hidden>(st.entity).is_some() {
            continue;
        }
        let s = &st.src;
        // One material per swaying item, made once per frame (the frame owns its draws).
        let shaders: Vec<Option<ShaderMaterial>> = s
            .items
            .iter()
            .map(|it| {
                let w = wind?;
                (it.sway > 0.0).then(|| ShaderMaterial {
                    shader: grass::SHADER.to_string(),
                    params: vec![
                        w.direction.x,
                        w.direction.y,
                        w.direction.z,
                        w.strength,
                        w.gustiness,
                        it.sway,
                    ],
                    textures: Vec::new(),
                })
            })
            .collect();
        // The tallest copy decides how far above its base a cell reaches.
        let tallest = s
            .items
            .iter()
            .map(|i| i.height_m * s.scale_max)
            .fold(0.0f32, f32::max);
        for cell in &st.cells {
            if let (Some(half), Some(eye), Some(fwd)) = (sw.view_cone, ctx.eye, ctx.forward)
                && !in_cone(cell, tallest, eye, fwd, half)
            {
                continue;
            }
            let share = match ctx.eye {
                Some(eye) => {
                    let (dx, dz) = (eye[0] - cell.centre[0], eye[2] - cell.centre[1]);
                    let d = ((dx * dx + dz * dz).sqrt() - cell.radius).max(0.0);
                    keep_share(d, s.thin_m, s.far_m)
                }
                None => 1.0,
            };
            if share <= 0.0 {
                continue;
            }
            for run in &cell.runs {
                let n = ((run.transforms.len() as f32 * share).ceil() as usize).min(run.transforms.len());
                if n == 0 {
                    continue;
                }
                let i = usize::from(run.item);
                let (Some(item), Some(shader)) = (s.items.get(i), shaders.get(i)) else {
                    continue;
                };
                out.push(BulkDraw {
                    asset: item.asset.clone(), // the frame owns its draws
                    material: material_of(item),
                    transforms: run.transforms[..n].to_vec(),
                    shader: shader.clone(),
                    palettes: Vec::new(),
                    values: if shader.is_some() {
                        run.values[..n.min(run.values.len())].to_vec()
                    } else {
                        Vec::new()
                    },
                });
            }
        }
    }
}

/// Least half angle of the view cone, 70 degrees: a headset draws each eye with its own, wider
/// field of view than the scene camera says, and the head may turn between the tick and the
/// frame.
const MIN_CONE: f32 = 70.0 * std::f32::consts::PI / 180.0;
/// Widest image the cone allows for (21:9), and a margin for shadows cast into view.
const MAX_ASPECT: f32 = 2.4;
const CONE_MARGIN: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// The view cone of the scene's only camera when it is a perspective one: half its diagonal
/// field of view at the widest image, plus a margin, and never under [`MIN_CONE`].
fn view_cone(world: &mut World) -> Option<f32> {
    let mut q = world.query::<&engine_core::spatial::Camera>();
    let mut it = q.iter(world);
    let first = it.next()?;
    if it.next().is_some() {
        return None;
    }
    match first.projection {
        engine_core::spatial::Projection::Perspective { fov_y_degrees, .. } => {
            let t = (fov_y_degrees.to_radians() * 0.5).tan();
            let diag = (t * (1.0 + MAX_ASPECT * MAX_ASPECT).sqrt()).atan();
            let half = (diag + CONE_MARGIN).max(MIN_CONE);
            (half < std::f32::consts::FRAC_PI_2).then_some(half)
        }
        engine_core::spatial::Projection::Orthographic { .. } => None,
    }
}

/// Whether any part of a cell (its square, from its lowest base to its tallest copy, with a
/// few metres for shadows) is inside the cone of half angle `half` round `fwd` from `eye`.
fn in_cone(cell: &Cell, tallest: f32, eye: [f32; 3], fwd: [f32; 3], half: f32) -> bool {
    let mid_y = (cell.y_range[0] + cell.y_range[1] + tallest) * 0.5;
    let half_y = (cell.y_range[1] + tallest - cell.y_range[0]) * 0.5;
    let r = (cell.radius * cell.radius + half_y * half_y).sqrt() + 4.0;
    let v = [cell.centre[0] - eye[0], mid_y - eye[1], cell.centre[1] - eye[2]];
    let d = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if d <= r {
        return true;
    }
    let cos = ((v[0] * fwd[0] + v[1] * fwd[1] + v[2] * fwd[2]) / d).clamp(-1.0, 1.0);
    cos.acos() - (r / d).asin() <= half
}

/// The item's colour as a material, or `None` for white (the model's own look).
fn material_of(item: &ScatterItem) -> Option<Material> {
    let c = item.color;
    let white = c.r == 1.0 && c.g == 1.0 && c.b == 1.0 && c.a == 1.0;
    (!white).then_some(Material {
        base_color: c,
        metallic: 0.0,
        roughness: 0.85,
    })
}

/// The share of a cell's copies drawn at distance `d`: 1 up to `thin`, falling in a straight
/// line to 0 at `far` (0 for either turns that part off).
pub fn keep_share(d: f32, thin: f32, far: f32) -> f32 {
    if far > 0.0 && d > far {
        return 0.0;
    }
    if thin <= 0.0 || d <= thin {
        return 1.0;
    }
    if far <= thin {
        return if far > 0.0 { 0.0 } else { 1.0 };
    }
    1.0 - (d - thin) / (far - thin)
}

/// Counts for `scatter_preview` and tests.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct ScatterInfo {
    /// Grid points, copies placed, copies per item.
    pub candidates: u64,
    pub copies: u64,
    pub per_item: Vec<u64>,
    pub dropped: Dropped,
    /// Cells along x and z, and the cell side in metres.
    pub cells: [u32; 2],
    pub cell_m: f64,
    pub colliders: usize,
    pub colliders_capped: bool,
    /// Cells per block side, blocks along x and z, then copies per block, row after row
    /// along +Z (at most 64 blocks).
    pub blocks: [u32; 3],
    pub counts: Vec<u64>,
    /// FNV-1a of every copy's transform bytes in cell and rank order: equal placement, equal
    /// hash (16 hex digits).
    pub hash: String,
}

/// Counts of the scatter with scene id `id`, or `None` when it has not been built.
pub fn info(world: &World, id: u64) -> Option<ScatterInfo> {
    let st = world.get_resource::<ScatterWorld>()?.scatters.get(&id)?;
    let lay = &st.layout;
    let mut out = ScatterInfo {
        candidates: lay.candidates(),
        per_item: vec![0; st.src.items.len()],
        cells: [lay.cells_x, lay.cells_z],
        cell_m: lay.cell_side(),
        colliders: st.colliders.len(),
        colliders_capped: st.capped,
        ..ScatterInfo::default()
    };
    // Blocks of b x b cells, b the least that keeps the blocks at 64 or fewer (a short answer).
    let mut b = 1u32;
    while lay.cells_x.div_ceil(b) * lay.cells_z.div_ceil(b) > 64 {
        b += 1;
    }
    let (bx, bz) = (lay.cells_x.div_ceil(b), lay.cells_z.div_ceil(b));
    out.blocks = [b, bx, bz];
    out.counts = vec![0; (bx * bz) as usize];
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (c, cell) in st.cells.iter().enumerate() {
        let c = c as u32;
        let (cx, cz) = (c % lay.cells_x, c / lay.cells_x);
        out.dropped.add(&cell.dropped);
        let mut n = 0u64;
        for run in &cell.runs {
            n += run.transforms.len() as u64;
            if let Some(v) = out.per_item.get_mut(usize::from(run.item)) {
                *v += run.transforms.len() as u64;
            }
            for t in &run.transforms {
                for f in t {
                    for byte in f.to_bits().to_le_bytes() {
                        h ^= u64::from(byte);
                        h = h.wrapping_mul(0x0000_0100_0000_01b3);
                    }
                }
            }
        }
        out.copies += n;
        if let Some(v) = out.counts.get_mut(((cz / b) * bx + cx / b) as usize) {
            *v += n;
        }
    }
    out.hash = format!("{h:016x}");
    Some(out)
}

#[cfg(test)]
mod tests;

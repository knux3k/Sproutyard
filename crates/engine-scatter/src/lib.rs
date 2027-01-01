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
//! - Scatter as state (package WLD-17, decision 0581, [`state`] and [`copies`]): with a
//!   [`ScatterState`] beside it, copies are rows with ids that last. They can be taken out as
//!   entities, put back, planted, moved between stages (each with its own model) by rules in
//!   slices, and found near a point or along a ray. A scatter without it is built as before.
//!
//! Ownership: the component owns the description. [`ScatterWorld`] owns one [`State`] per
//! scatter, which owns its cells and their copy arrays; the draw hook borrows them and copies
//! the drawn slices into the frame's bulk draws, which the frame owns.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod copies;
pub mod grass;
pub mod place;
pub mod state;

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::ground::{GroundAccess, GroundRect};
use engine_core::mesh::GameMeshes;
use engine_core::module::EventLog;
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
pub use state::{ScatterPiece, ScatterStage, ScatterState, StageRule};
use std::collections::BTreeMap;

/// Stable error codes.
pub mod codes {
    /// A scatter's fields are out of range.
    pub const SCATTER: &str = "scatter.scatter";
    /// A scatter's `ScatterState` names an item it does not have, or its rows cannot be read.
    pub const STATE: &str = "scatter.state";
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
pub(crate) struct State {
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
    /// What draws each copy: one entry per item at stage 0, then one per other (item, stage)
    /// of the stage table. Runs name an entry.
    models: Vec<ModelSpec>,
    /// The stage table, rules and period this was built from (change detection, like `src`),
    /// and the differences, when the entity has a [`ScatterState`].
    cfg: Option<(Vec<ScatterStage>, Vec<StageRule>, u32)>,
    rows: Option<state::Rows>,
}

/// How copies of one item at one stage are drawn and collide.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelSpec {
    item: u16,
    stage: u16,
    asset: String,
    /// Multiplies each copy's own size.
    scale: f64,
    /// Height in metres at size 1.
    height_m: f32,
    collider: bool,
    prefab: String,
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
    /// The computed placement before the state is applied, kept only for a scatter with a
    /// `ScatterState`, so a take or a stage change regroups the cell without placing it again.
    base: Vec<Placed>,
    /// Indices into `base` in row id order (`base` is in rank order), so a stage pass walks
    /// the rows by id without sorting the cell again on every pass.
    by_id: Vec<u32>,
}

/// Copies of one model in a cell: computed ones in rank order, then added ones by id.
struct Run {
    /// Index into `State::models` (the item's own index for stage 0).
    model: u16,
    transforms: Vec<[f32; 12]>,
    /// Base point and height per copy, for the sway shader.
    values: Vec<[f32; 4]>,
    /// Row id per copy, kept only for a scatter with a `ScatterState`.
    ids: Vec<u64>,
    /// Per copy, for a scatter with a `ScatterState`: its place in the cell that does not move
    /// when another copy is taken or changes stage (its index in the kept placement; added
    /// copies after those). Collider keys use it, so a take touches one body, not the cell's.
    slots: Vec<u32>,
}

impl Run {
    fn empty(model: u16) -> Run {
        Run {
            model,
            transforms: Vec::new(),
            values: Vec::new(),
            ids: Vec::new(),
            slots: Vec::new(),
        }
    }
}

impl Module for ScatterModule {
    fn name(&self) -> &'static str {
        "scatter"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Scatter>();
        r.register_component::<ScatterClimate>();
        r.set_check("Scatter", check_scatter);
        r.register_component::<ScatterState>();
        r.set_check("ScatterState", state::check_state);
        r.register_component::<ScatterPiece>();
        r.add_parts(state::PARTS);
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // After physics: ground edits of this tick are known (the seam clears them at `End`),
        // and colliders made here take part from the next step on.
        schedule.add_systems(scatter_tick.in_set(engine_core::sets::EffectsSet::Scatter));
    }

    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["Scatter", "ScatterState", "ScatterClimate"]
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
    engine_core::module::BeforeExtract::add(world, "scatter_state", flush_all);
    world.insert_resource(copies::ACCESS);
    world.insert_resource(ScatterWorld::default());
}

fn any_scatter(world: &mut World) -> bool {
    world
        .try_query::<&Scatter>()
        .is_some_and(|mut q| q.iter(world).next().is_some())
}

/// What a refresh reads of each scatter's entity.
type ScatterQuery =
    QueryState<(Entity, &'static SceneId, Option<&'static Transform>, Has<Off>), With<Scatter>>;

/// The queries a refresh reads, kept between ticks in `scatter_tick`'s `Local`: building a
/// query walks every archetype, which cost a large share of an idle tick. The schedule is
/// rebuilt whenever the sim swaps its world, so these belong to the world they read.
struct RefreshQueries {
    scatters: ScatterQuery,
    cameras: QueryState<&'static engine_core::spatial::Camera>,
}

impl FromWorld for RefreshQueries {
    fn from_world(world: &mut World) -> Self {
        Self {
            scatters: world.query_filtered(),
            cameras: world.query(),
        }
    }
}

/// `present` is kept between ticks so a scene without scatters builds no query each tick.
fn scatter_tick(
    world: &mut World,
    present: &mut QueryState<(), With<Scatter>>,
    mut q: Local<RefreshQueries>,
) {
    if !world.contains_resource::<ScatterWorld>() && present.iter(world).next().is_none() {
        return;
    }
    for d in refresh_with(world, &mut q) {
        log_error(world, d.entity, &d.message);
    }
    copies::stage_tick(world);
}

pub(crate) fn log_error(world: &mut World, entity: Option<u64>, message: &str) {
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

/// Writes every scatter's changed cells into its `ScatterState` (run before the world is read
/// as a scene: hashes, snapshots, saves).
fn flush_all(world: &mut World) {
    let Some(mut sw) = world.remove_resource::<ScatterWorld>() else {
        return;
    };
    for st in sw.scatters.values_mut() {
        let Some(rows) = st.rows.as_mut() else {
            continue;
        };
        if rows.dirty.is_empty() && rows.next_id <= state::ADDED_BASE {
            continue;
        }
        if let Some(mut s) = world.get_mut::<ScatterState>(st.entity) {
            state::flush(rows, &mut s);
        }
    }
    world.insert_resource(sw);
}

/// The models of a scatter: each item at stage 0 first (index = item), then every other
/// (item, stage) of the stage table in table order.
fn models_of(s: &Scatter, stages: Option<&[ScatterStage]>) -> Vec<ModelSpec> {
    let entry = |i: usize, stage: u32| {
        stages.and_then(|t| t.iter().find(|e| e.item as usize == i && e.stage == stage))
    };
    let spec = |i: usize, item: &ScatterItem, e: Option<&ScatterStage>| ModelSpec {
        item: i as u16,
        stage: e.map_or(0, |e| e.stage as u16),
        asset: match e {
            Some(e) if !e.asset.is_empty() => e.asset.clone(),
            _ => item.asset.clone(),
        },
        scale: e.map_or(1.0, |e| f64::from(e.scale)),
        height_m: match e {
            Some(e) if e.height_m > 0.0 => e.height_m,
            _ => item.height_m,
        },
        collider: e.is_none_or(|e| e.collider),
        prefab: e.map_or(String::new(), |e| e.prefab.clone()),
    };
    let mut out: Vec<ModelSpec> = s
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| spec(i, item, entry(i, 0)))
        .collect();
    for e in stages.into_iter().flatten().filter(|e| e.stage != 0) {
        if let Some(item) = s.items.get(e.item as usize) {
            out.push(spec(e.item as usize, item, Some(e)));
        }
    }
    out
}

/// The model index for a copy of `item` at `stage`: the stage's entry, else the item's own.
pub(crate) fn model_index(models: &[ModelSpec], item: u16, stage: u16) -> usize {
    if stage != 0
        && let Some(i) = models.iter().position(|m| m.item == item && m.stage == stage)
    {
        return i;
    }
    usize::from(item)
}

/// Problems of a stage table against its scatter's items.
fn check_against(s: &Scatter, st: &ScatterState) -> std::result::Result<(), String> {
    state::check(st)?;
    let n = s.items.len();
    if let Some(e) = st.stages.iter().find(|e| e.item as usize >= n) {
        return Err(format!("a stage entry names item {} of {n}", e.item));
    }
    if let Some(r) = st.rules.iter().find(|r| r.item >= n as i32) {
        return Err(format!("a rule names item {} of {n}", r.item));
    }
    Ok(())
}

/// Brings every scatter's copies and colliders up to date: a scatter whose component,
/// position, on/off state or stage table changed is placed again whole; cells under ground
/// edited since the last tick are placed again alone. Cheap when nothing changed. Returns a
/// diagnostic per scatter that cannot be placed (it then draws nothing and has no colliders).
pub fn refresh(world: &mut World) -> Vec<Diagnostic> {
    let mut q = RefreshQueries::from_world(world);
    refresh_with(world, &mut q)
}

fn refresh_with(world: &mut World, q: &mut RefreshQueries) -> Vec<Diagnostic> {
    if !world.contains_resource::<ScatterWorld>() {
        install(world);
    }
    let Some(mut sw) = world.remove_resource::<ScatterWorld>() else {
        return Vec::new();
    };
    let mut errors = Vec::new();
    let mut list: Vec<(Entity, u64, [f32; 3], bool)> = q
        .scatters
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
    sw.view_cone = view_cone(world, &mut q.cameras);
    let mut scratch = std::mem::take(&mut sw.scratch);
    for (e, id, at, off) in &list {
        let Some(scatter) = world.get::<Scatter>(*e) else {
            continue;
        };
        let sstate = world.get::<ScatterState>(*e);
        let rule = world.get::<ScatterClimate>(*e).map(|c| c.rule.as_str());
        let same = sw.scatters.get(id).is_some_and(|s| {
            s.src == *scatter
                && s.rule.as_deref() == rule
                && s.at == *at
                && s.off == *off
                && (s.had_ground || ground.is_none() || s.src.surface != ScatterSurface::Ground)
                && match (&s.cfg, sstate) {
                    (None, None) => true,
                    (Some((stages, rules, period)), Some(x)) => {
                        *stages == x.stages && *rules == x.rules && *period == x.period
                    }
                    _ => false,
                }
        });
        if !same {
            // The copies are the change-detection baseline (see `State::src`).
            let src = scatter.clone();
            let cfg = sstate.map(|x| (x.stages.clone(), x.rules.clone(), x.period));
            let old = sw.scatters.remove(id);
            let mut problem = check(&src).err().map(|m| (codes::SCATTER, m));
            // The differences live on: the module's copy when there is one (newer than the
            // component's text), else the text.
            let rows = match (sstate, old.as_ref().and_then(|o| o.rows.as_ref())) {
                (None, _) => None,
                (Some(_), Some(r)) => Some(r.clone()),
                (Some(x), None) => match state::Rows::parse(x) {
                    Ok(r) => Some(r),
                    Err(m) => {
                        problem.get_or_insert((codes::STATE, m));
                        None
                    }
                },
            };
            if problem.is_none()
                && let Some(x) = sstate
                && let Err(m) = check_against(&src, x)
            {
                problem = Some((codes::STATE, m));
            }
            let models = models_of(&src, cfg.as_ref().map(|c| c.0.as_slice()));
            let mut st = State {
                entity: *e,
                layout: Layout::of(&src, [f64::from(at[0]), f64::from(at[2])]),
                src,
                at: *at,
                off: *off,
                had_ground: ground.is_some(),
                rule: rule.map(str::to_owned), // the baseline, as `src`
                cells: Vec::new(),
                colliders: old.map(|s| s.colliders).unwrap_or_default(),
                capped: false,
                failed: false,
                models,
                cfg,
                rows,
            };
            if let Some((code, msg)) = problem {
                st.failed = true;
                errors.push(
                    Diagnostic::error(code, msg)
                        .entity(*id)
                        .component(if code == codes::STATE {
                            "ScatterState"
                        } else {
                            "Scatter"
                        })
                        .fix("`scatter_preview` shows the scatter; fix the field the message names"),
                );
            } else {
                let n = st.layout.cells() as usize;
                st.cells.reserve(n);
                for c in 0..n as u32 {
                    let cell = build_cell(world, &st, c, &mut scratch);
                    st.cells.push(cell);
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
            let cell = build_cell(world, st, c, &mut scratch);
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
            // A scatter smaller than one grid step has no cells (`n` is 0).
            if n == 0 || hi < 0.0 || lo >= f64::from(n) {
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

/// The height and normal of the scatter's surface at a point, or `None` where it has none.
pub(crate) fn surface_at(world: &World, s: &Scatter, y: f32, x: f64, z: f64) -> Option<(f64, [f64; 3])> {
    match s.surface {
        ScatterSurface::Ground => world
            .get_resource::<GroundAccess>()
            .and_then(|g| (g.height_at)(world, x, z)),
        ScatterSurface::Colliders => {
            let opts = engine_physics::QueryOptions {
                exclude: None,
                skip_sensors: true,
                skip_bodies: true,
                tiles: false,
                layers: 0,
            };
            engine_physics::raycast_first(
                world,
                [x as f32, y + s.reach, z as f32],
                [0.0, -1.0, 0.0],
                2.0 * s.reach,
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
        }
    }
}

/// Places cell `c` on the scatter's surface and applies the scatter's state to it.
fn build_cell(world: &World, st: &State, c: u32, scratch: &mut Vec<Placed>) -> Cell {
    let (s, lay) = (&st.src, &st.layout);
    let (cx, cz) = (c % lay.cells_x, c / lay.cells_x);
    let side = lay.cell_side();
    let x0 = lay.x0 + f64::from(cx) * side;
    let z0 = lay.z0 + f64::from(cz) * side;
    let mut cell = Cell {
        centre: [(x0 + side * 0.5) as f32, (z0 + side * 0.5) as f32],
        radius: (side * std::f64::consts::FRAC_1_SQRT_2 + lay.step) as f32,
        ..Cell::default()
    };
    let y = st.at[1];
    let mut on_surface = |x: f64, z: f64| surface_at(world, s, y, x, z);
    // A recipe's scatter rule (WLD-18): asked through the climate seam, so this crate does
    // not link the terrain module.
    let rule = st.rule.as_deref();
    let climate = world
        .get_resource::<engine_core::climate::ClimateAccess>()
        .map(|c| c.keep);
    let mut by_climate = |x: f64, y: f64, z: f64| {
        rule.is_some_and(|r| climate.and_then(|f| f(world, r, [x, y, z])).unwrap_or(false))
    };
    let keep: Option<place::Keep<'_>> = rule.map(|_| &mut by_climate as place::Keep<'_>);
    place::place_cell(s, lay, cx, cz, &mut on_surface, keep, scratch, &mut cell.dropped);
    if st.rows.is_some() {
        // Kept so later state changes regroup without placing (see `Cell::base`).
        cell.base = scratch.clone();
        cell.by_id = (0..cell.base.len() as u32).collect();
        // Row ids are grid indices, unique in a cell: the order is total.
        cell.by_id
            .sort_unstable_by_key(|&i| cell.base.get(i as usize).map_or(0, |p| p.id));
    }
    regroup(world, st, c, &mut cell, scratch);
    cell
}

/// Builds a cell's runs from its placement (`placed`, or the kept `base` when `placed` is
/// `None`) and the scatter's state: removed copies dropped, changed ones drawn with their
/// stage's model, added ones appended. A pure function of the placement, the state and the
/// surface, so a cell rebuilt after a load equals the one before the save.
pub(crate) fn regroup(world: &World, st: &State, c: u32, cell: &mut Cell, placed: &[Placed]) {
    let s = &st.src;
    let rows = st.rows.as_ref().and_then(|r| r.cells.get(&c));
    let keep_ids = st.rows.is_some();
    let mut runs: Vec<Option<Run>> = (0..st.models.len()).map(|_| None).collect();
    let mut y_range = [f32::MAX, f32::MIN];
    let mut push = |p: &Placed, stage: u16, id: u64, place: u32, runs: &mut Vec<Option<Run>>| {
        let m = model_index(&st.models, p.item, stage);
        let (Some(spec), Some(slot)) = (st.models.get(m), runs.get_mut(m)) else {
            return;
        };
        let Some(item) = s.items.get(usize::from(spec.item)) else {
            return;
        };
        let run = slot.get_or_insert_with(|| Run::empty(m as u16));
        let y = push_copy(run, spec, item, p, keep_ids.then_some((id, place)));
        y_range = [y_range[0].min(y), y_range[1].max(y)];
    };
    for (i, p) in placed.iter().enumerate() {
        let stage = match rows {
            Some(r) if r.is_removed(p.id) => continue,
            Some(r) => r.changed(p.id).map_or(0, |ch| ch.stage),
            None => 0,
        };
        push(p, stage, u64::from(p.id), i as u32, &mut runs);
    }
    if let Some(r) = rows {
        for (j, a) in r.added.iter().enumerate() {
            let slot = (placed.len() + j) as u32;
            push(&added_placed(world, st, a), a.stage, a.id, slot, &mut runs);
        }
    }
    cell.y_range = y_range;
    cell.runs = runs.into_iter().flatten().collect();
}

/// Puts one copy, at the size of its model entry, into that entry's run; `row` is its id and
/// slot, for a scatter with a state. Returns its height above 0.
fn push_copy(
    run: &mut Run,
    spec: &ModelSpec,
    item: &ScatterItem,
    p: &Placed,
    row: Option<(u64, u32)>,
) -> f32 {
    let q = Placed {
        scale: p.scale * spec.scale,
        ..*p
    };
    run.transforms.push(place::transform(&q));
    if item.sway > 0.0 {
        run.values.push([
            q.pos[0] as f32,
            q.pos[1] as f32,
            q.pos[2] as f32,
            (f64::from(spec.height_m) * q.scale) as f32,
        ]);
    }
    if let Some((id, slot)) = row {
        run.ids.push(id);
        run.slots.push(slot);
    }
    q.pos[1] as f32
}

/// Appends the added copies of cell `c` from index `from` of its list to its runs, leaving it
/// as [`regroup`] would while the surface under the other copies is unchanged.
pub(crate) fn append_added(world: &World, st: &State, c: u32, cell: &mut Cell, from: usize) {
    let Some(rows) = st.rows.as_ref().and_then(|r| r.cells.get(&c)) else {
        return;
    };
    for (j, a) in rows.added.iter().enumerate().skip(from) {
        let m = model_index(&st.models, a.item, a.stage);
        let Some(spec) = st.models.get(m) else {
            continue;
        };
        let Some(item) = st.src.items.get(usize::from(spec.item)) else {
            continue;
        };
        let at = match cell.runs.binary_search_by_key(&(m as u16), |r| r.model) {
            Ok(i) => i,
            Err(i) => {
                cell.runs.insert(i, Run::empty(m as u16));
                i
            }
        };
        let Some(run) = cell.runs.get_mut(at) else {
            continue;
        };
        let slot = (cell.base.len() + j) as u32;
        let p = added_placed(world, st, a);
        let y = push_copy(run, spec, item, &p, Some((a.id, slot)));
        cell.y_range = [cell.y_range[0].min(y), cell.y_range[1].max(y)];
    }
}

/// Where an added copy stands: its place relative to the entity, on the surface when the
/// surface answers there.
pub(crate) fn added_placed(world: &World, st: &State, a: &state::Added) -> Placed {
    let x = f64::from(st.at[0]) + a.pos_mm[0] as f64 / 1000.0;
    let z = f64::from(st.at[2]) + a.pos_mm[2] as f64 / 1000.0;
    let y = surface_at(world, &st.src, st.at[1], x, z)
        .map_or(f64::from(st.at[1]) + a.pos_mm[1] as f64 / 1000.0, |h| h.0);
    let yaw = a.yaw_rad();
    Placed {
        pos: [x, y, z],
        yaw,
        turn: place::turn_of(yaw),
        scale: a.scale(),
        item: a.item,
        rank: 0,
        id: 0,
    }
}

/// The colliders cell `c` wants, in key order, appended to `out`; stops at `cap` entries.
/// Returns false when it stopped early.
fn cell_colliders(id: u64, st: &State, c: usize, out: &mut Vec<(u64, [f32; 5])>, cap: usize) -> bool {
    let Some(cell) = st.cells.get(c) else {
        return true;
    };
    let mut k = 0u64;
    for run in &cell.runs {
        let Some(spec) = st.models.get(usize::from(run.model)) else {
            continue;
        };
        let Some(item) = st.src.items.get(usize::from(spec.item)) else {
            continue;
        };
        if item.collider_radius <= 0.0 || !spec.collider {
            continue;
        }
        for (n, t) in run.transforms.iter().enumerate() {
            if out.len() >= cap {
                return false;
            }
            // A stable slot when the scatter has a state; else the copy's place in the
            // cell's runs, as before the state existed (same keys, same bodies).
            let slot = run.slots.get(n).map_or(k, |s| u64::from(*s));
            k += 1;
            if slot > 0xFFFF {
                return false;
            }
            let scale = t[4];
            let key = KEY_BIT | (id << 32) | ((c as u64) << 16) | slot;
            out.push((
                key,
                [
                    t[9],
                    t[10],
                    t[11],
                    spec.height_m * scale * 0.5,
                    item.collider_radius * scale,
                ],
            ));
        }
    }
    true
}

/// [`sync_colliders`] for a change inside cell `c` alone: only that cell's keys are compared,
/// so a take or a stage change touches its own bodies. Falls back to the whole scatter when
/// the cap is, or would be, reached (the cap counts in cell order).
pub(crate) fn sync_cell_colliders(world: &mut World, id: u64, st: &mut State, physics: bool, c: u32) {
    // With the cap reached, a cell after the last one holding a collider gets none whatever
    // changed in it: the cap is counted in cell order.
    if st.capped
        && let Some(last) = st.colliders.keys().next_back()
        && u64::from(c) > (last >> 16) & 0xFFFF
    {
        return;
    }
    let usable = physics && !st.off && !st.failed && id < (1 << 29) && !st.capped;
    if !usable || !st.src.items.iter().any(|i| i.collider_radius > 0.0) {
        sync_colliders(world, id, st, physics);
        return;
    }
    let lo = KEY_BIT | (id << 32) | (u64::from(c) << 16);
    let hi = lo | 0xFFFF;
    let others = st.colliders.len() - st.colliders.range(lo..=hi).count();
    let mut want = Vec::new();
    if !cell_colliders(id, st, c as usize, &mut want, MAX_COLLIDERS - others) {
        sync_colliders(world, id, st, physics);
        return;
    }
    let want: BTreeMap<u64, [f32; 5]> = want.into_iter().collect();
    let stale: Vec<u64> = st
        .colliders
        .range(lo..=hi)
        .filter(|(k, v)| want.get(k) != Some(v))
        .map(|(k, _)| *k)
        .collect();
    apply_colliders(world, id, st, stale, &want);
}

/// Makes the game bodies match the copies of items with a collider: removes those no longer
/// wanted or moved, adds the new ones, in key order. At most [`MAX_COLLIDERS`] per scatter,
/// counted in cell order.
pub(crate) fn sync_colliders(world: &mut World, id: u64, st: &mut State, physics: bool) {
    let mut list: Vec<(u64, [f32; 5])> = Vec::new();
    st.capped = false;
    let usable = physics && !st.off && !st.failed && id < (1 << 29);
    if usable && st.src.items.iter().any(|i| i.collider_radius > 0.0) {
        for c in 0..st.cells.len() {
            if !cell_colliders(id, st, c, &mut list, MAX_COLLIDERS) {
                st.capped = true;
                break;
            }
        }
    }
    let want: BTreeMap<u64, [f32; 5]> = list.into_iter().collect();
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
    apply_colliders(world, id, st, stale, &want);
}

/// Removes the `stale` bodies, then adds those of `want` not already there, in key order.
fn apply_colliders(
    world: &mut World,
    id: u64,
    st: &mut State,
    stale: Vec<u64>,
    want: &BTreeMap<u64, [f32; 5]>,
) {
    for k in stale {
        engine_physics::remove_body(world, k);
        st.colliders.remove(&k);
    }
    for (k, v) in want {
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

/// Copies after which a model's bulk draw is closed and another begun. One draw per model
/// rather than per cell saves the allocations and, for a swaying item, a GPU draw call per
/// cell; the limit leaves the renderer several lists to measure on as many threads.
const DRAW_COPIES: usize = 2048;

/// The bulk draw hook: per model, the copies of each cell that the distance to the eye allows,
/// in cell order.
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
        // Each model's draw that still has room, as an index into `out`.
        let mut open: Vec<Option<usize>> = vec![None; st.models.len()];
        // The tallest copy decides how far above its base a cell reaches.
        let tallest = st
            .models
            .iter()
            .map(|m| m.height_m * s.scale_max * m.scale as f32)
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
                let Some(spec) = st.models.get(usize::from(run.model)) else {
                    continue;
                };
                let i = usize::from(spec.item);
                let (Some(item), Some(shader)) = (s.items.get(i), shaders.get(i)) else {
                    continue;
                };
                let Some(slot) = open.get_mut(usize::from(run.model)) else {
                    continue;
                };
                let at = match *slot {
                    Some(k) if out.get(k).is_some_and(|d| d.transforms.len() + n <= DRAW_COPIES) => k,
                    _ => {
                        out.push(BulkDraw {
                            asset: spec.asset.clone(), // the frame owns its draws
                            material: material_of(item),
                            transforms: Vec::new(),
                            shader: shader.clone(),
                            palettes: Vec::new(),
                            values: Vec::new(),
                            no_shadows: false,
                        });
                        *slot = Some(out.len() - 1);
                        out.len() - 1
                    }
                };
                let Some(d) = out.get_mut(at) else {
                    continue;
                };
                d.transforms.extend_from_slice(&run.transforms[..n]);
                if shader.is_some() {
                    d.values.extend_from_slice(&run.values[..n.min(run.values.len())]);
                    // Copy i reads value i: a short run must not shift the next one's.
                    d.values.resize(d.transforms.len(), [0.0; 4]);
                }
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
fn view_cone(world: &World, q: &mut QueryState<&engine_core::spatial::Camera>) -> Option<f32> {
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
            let item = st.models.get(usize::from(run.model)).map_or(0, |m| m.item);
            if let Some(v) = out.per_item.get_mut(usize::from(item)) {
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

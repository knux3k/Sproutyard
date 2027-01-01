//! Drawing far stand-ins (package WLD-13, decision 0448): which stand-in each part of the world
//! outside the loaded cells gets, the fade to a real cell, and rebuilding a cell's stand-in after
//! the game changed it.
//!
//! A scene opts in with the resource [`FarViews`] beside [`crate::WorldCells`]. Every frame the
//! bulk draw hook walks the 16 by 16 groups within `range_m` of the eye and draws a group whole
//! when it is far enough (`detail` times its side) and holds no loaded, arriving, fading or
//! rebuilt cell; otherwise it splits into its 4 by 4 groups and they into cells. A cell that is
//! live draws nothing (the real cell draws); for `fade_ticks` after it went live its stand-in
//! is drawn see-through, fading out. So a frame of a view inside the loaded cells draws exactly
//! what it drew without the feature.
//!
//! Nothing here is simulation state: the stand-ins are not in the scene, the save or the state
//! hash, and the simulation reads none of it. A cell the game changed (kept in
//! `WorldCellState`, or whose ground was edited while it was loaded) is marked stale between
//! ticks and rebuilt from its kept entities, its cell file and its ground. In a windowed run
//! (as saves are written, decision 0708) files are read and stale stand-ins rebuilt on a worker
//! thread, at most `loads_per_frame` and `rebuilds_per_frame` handed out a frame; headless runs
//! and tests do them inline and all at once, so a screenshot draws what it needs in its frame.
//!
//! On a round world (decision 0756) the same walk starts from the largest groups that fit a
//! face, measures straight-line distance from the eye to a sphere round each group, and skips
//! groups behind the planet's horizon. Ground edited on a round world is not read back when
//! its cell leaves (the ground seam reads one face at a time); kept entities are.
//!
//! Ownership in C terms: [`FarRuntime`] is one heap struct owned by the ECS world. The draw
//! hook only borrows the world immutably, so what it learns (stand-ins it wanted but had not,
//! names it drew, when cells went live) goes through a mutex inside that struct; the step the
//! stream hook runs between ticks, which has the world mutably, takes it out once per tick. Meshes live
//! in `GameMeshes` under `far/...` names, at most [`MAX_RESIDENT`] loaded ones and
//! [`MAX_REBUILT`] rebuilt ones.

use crate::far::{self, LEVELS, Parts, Place, SPAN, Shapes};
use crate::round::Faces;
use crate::{CellView, WorldCellState, WorldCells};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::builtin::SimClock;
use engine_core::ground::{GroundAccess, GroundRead, NO_GROUND};
use engine_core::mesh::{GameMesh, GameMeshes};
use engine_core::scene::SceneEntity;
use engine_core::spatial::{BulkDraw, BulkDrawContext, Color, Material};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Most stand-ins read from files that stay loaded; the least recently drawn go first.
pub const MAX_RESIDENT: usize = 1024;
/// Most cells with a rebuilt stand-in; past it, further changes keep the baked one.
pub const MAX_REBUILT: usize = 4096;
/// The walk between ticks reads ahead for eyes this fraction of a cell round the camera, so it
/// runs again only once the camera has gone that far.
const WALK_SLACK: f32 = 0.125;
/// Prefix of the name of a rebuilt cell's stand-in.
const REBUILT: &str = "far/r/";

/// Draw stand-ins for the parts of a world outside its loaded cells. Needs `WorldCells` and the
/// stand-ins `world_cells_far` (or `world_cells_bake` with `far`) wrote into
/// `<WorldCells.folder>/far`. Presentation only: nothing in the simulation reads it.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct FarViews {
    /// Farthest a stand-in is drawn, metres from the eye on the ground plane.
    pub range_m: f32,
    /// A group of 4 by 4 or 16 by 16 cells is drawn whole beyond this many times its side from
    /// the eye; nearer it splits into its parts. Larger: more detail, more draws.
    pub detail: f32,
    /// Ticks over which a cell's stand-in fades out after the cell went live (0: at once).
    pub fade_ticks: u32,
    /// Most stand-in files handed to the reading thread in one frame of a windowed run.
    pub loads_per_frame: u32,
    /// Most stand-ins handed out for rebuilding after a change in one frame of a windowed run.
    pub rebuilds_per_frame: u32,
}

impl Default for FarViews {
    fn default() -> Self {
        Self {
            range_m: 100_000.0,
            detail: 1.0,
            fade_ticks: 30,
            loads_per_frame: 8,
            rebuilds_per_frame: 2,
        }
    }
}

/// Counters for `world_cells_info` and tests. Not simulation state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct FarStats {
    /// Stand-ins drawn in the last frame, and per level (cells, 4 by 4, 16 by 16).
    pub drawn: usize,
    pub drawn_per_level: [usize; LEVELS],
    /// Stand-ins drawn see-through in the last frame (fading out).
    pub fading: usize,
    /// Stand-in files read, and stand-ins rebuilt after a change, since the world was built.
    pub loaded: u64,
    pub rebuilt: u64,
    /// Files that could not be read, and rebuilds that failed.
    pub failed: u64,
    /// Stand-ins in memory now (read and rebuilt), and stale cells waiting.
    pub resident: usize,
    pub stale: usize,
    /// Reads and rebuilds handed to the worker and not back yet.
    pub waiting: usize,
}

/// Ground heights read at a stand-in's ground points; `None` off the ground.
type Heights = Vec<Option<f32>>;

/// What one rebuild needs, owned, so it can run on the worker.
struct Rebuild {
    cell: (i32, i32),
    cell_m: f32,
    place: Place,
    scene_dir: PathBuf,
    /// The cell file, when the kept entities come on top of it.
    cell_file: Option<PathBuf>,
    /// Kept entities (compact JSON array), if the cell is kept.
    kept: Option<String>,
    far_file: PathBuf,
    /// Heights read from the loaded ground when the cell left, per ground point.
    heights: Option<Vec<Option<f32>>>,
    /// Only the ground may have changed: nothing to do when it matches the baked ground.
    only_ground: bool,
}

/// What a rebuild made.
enum Built {
    Mesh(GameMesh),
    /// The cell has nothing left to draw.
    Empty,
    /// Its ground is the baked one and nothing else changed: keep the baked stand-in.
    Same,
}

enum Job {
    Load { name: String, path: PathBuf },
    Rebuild { name: String, input: Box<Rebuild> },
}

struct Done {
    name: String,
    rebuild: Option<(i32, i32)>,
    mesh: Result<Built, String>,
}

/// The worker thread's ends. It ends when the sender is dropped with the runtime.
struct Worker {
    tx: Sender<Job>,
    // A receiver is not shareable between threads; the lock makes the runtime a resource.
    rx: Mutex<Receiver<Done>>,
}

/// What the draw hook tells the next step between ticks.
#[derive(Default)]
struct Shared {
    wants: BTreeSet<(usize, i32, i32)>,
    used: Vec<String>,
    /// When each live cell's fade started (tick; before the first tick for a cell with nothing
    /// to fade), for the fade.
    live_since: BTreeMap<(i32, i32), i64>,
    /// Cells whose own stand-in the last pick drew: only those fade when they go live.
    drawn_cells: BTreeSet<(i32, i32)>,
    stats: FarStats,
}

/// What the last walk between ticks chose from. It read what any eye within [`WALK_SLACK`] of
/// this one draws, so while the eye stays that near and nothing else here changes (a change in
/// the runtime drops this), another walk would find nothing new and is skipped.
struct Walked {
    eye: Option<[f32; 3]>,
    views: FarViews,
    // Copies: the view is replaced every tick, so there is nothing older to borrow.
    live: BTreeSet<(i32, i32)>,
    arriving: BTreeSet<(i32, i32)>,
}

impl Walked {
    fn still_holds(
        &self,
        eye: Option<[f32; 3]>,
        slack: f32,
        views: &FarViews,
        view: Option<&CellView>,
    ) -> bool {
        let near = match (self.eye, eye) {
            (Some(a), Some(b)) => glam::Vec3::from(a).distance(glam::Vec3::from(b)) <= slack,
            (a, b) => a == b,
        };
        near && self.views == *views
            && view.is_some_and(|v| v.live == self.live && v.arriving == self.arriving)
    }
}

/// The drawing side's state. Not simulation state: rebuilt by the module's `init`.
#[derive(Resource)]
pub struct FarRuntime {
    cells_dir: PathBuf,
    scene_dir: PathBuf,
    cell_m: f32,
    /// Stand-ins that exist, per level (from `index.json`).
    sets: [BTreeSet<(i32, i32)>; LEVELS],
    /// Loaded stand-ins by name, with the frame each was last drawn.
    resident: BTreeMap<String, u64>,
    /// Names that failed to load, not asked again.
    failed: BTreeSet<String>,
    /// Names handed to the worker.
    pending: BTreeSet<String>,
    /// Cells drawn from a rebuilt stand-in, and those whose rebuild has nothing to draw.
    rebuilt: BTreeSet<(i32, i32)>,
    empty: BTreeSet<(i32, i32)>,
    /// Cells waiting for a rebuild.
    stale: BTreeSet<(i32, i32)>,
    /// Cells that left with their ground read: rebuilt only if it differs from the bake.
    check: BTreeSet<(i32, i32)>,
    /// The round world's face grids, when the world is round and the bake was made for it.
    faces: Option<Faces>,
    /// Round world: the largest level that fits a face, and its stand-ins with the point on
    /// the sphere under each one's middle (computed once: the walk starts from all of them).
    top: usize,
    tops: Vec<((i32, i32), [f64; 3])>,
    /// The index was baked for another shape of world (flat for round, other sizes): draws
    /// nothing.
    mismatch: bool,
    /// Ground read after an edit, per cell.
    ground: BTreeMap<(i32, i32), Vec<Option<f32>>>,
    /// Kept cells as last seen (length of their entities), to notice a restore.
    kept_seen: BTreeMap<(i32, i32), usize>,
    frame: u64,
    walked: Option<Walked>,
    walks: u64,
    shared: Mutex<Shared>,
    worker: Option<Worker>,
    shapes: Shapes,
    counts: FarStats,
}

impl FarRuntime {
    fn new(cells_dir: PathBuf, scene_dir: PathBuf, cell_m: f32, faces: Option<Faces>) -> Self {
        let mut sets: [BTreeSet<(i32, i32)>; LEVELS] = Default::default();
        let index_path = far::folder(&cells_dir).join("index.json");
        let index: Option<far::Index> = engine_host::files::read_to_string(&index_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let mut mismatch = false;
        if let Some(index) = index
            && index.format == far::FORMAT
        {
            mismatch = index.round != faces.as_ref().map(far::RoundOf::of);
            for (l, keys) in index.levels.into_iter().take(LEVELS).enumerate() {
                sets[l] = keys.into_iter().collect();
            }
        }
        let mut top = LEVELS - 1;
        let mut tops = Vec::new();
        if let Some(f) = &faces {
            top = (0..LEVELS).rev().find(|l| far::level_fits(*l, f)).unwrap_or(0);
            let side = f64::from(cell_m) * f64::from(SPAN[top]);
            for k in &sets[top] {
                if let Some(Place::Round { face, s, t, .. }) = Place::of(top, *k, cell_m, Some(f)) {
                    tops.push((*k, f.sphere.point_at(face, s + side / 2.0, t + side / 2.0, 0.0)));
                }
            }
        }
        Self {
            cells_dir,
            scene_dir,
            cell_m,
            sets,
            resident: BTreeMap::new(),
            failed: BTreeSet::new(),
            pending: BTreeSet::new(),
            rebuilt: BTreeSet::new(),
            empty: BTreeSet::new(),
            stale: BTreeSet::new(),
            check: BTreeSet::new(),
            faces,
            top,
            tops,
            mismatch,
            ground: BTreeMap::new(),
            kept_seen: BTreeMap::new(),
            frame: 0,
            walked: None,
            walks: 0,
            shared: Mutex::new(Shared::default()),
            worker: None,
            shapes: Shapes::default(),
            counts: FarStats::default(),
        }
    }

    /// Counters as of the last frame.
    pub fn stats(&self) -> FarStats {
        let mut s = self.counts;
        if let Ok(sh) = self.shared.lock() {
            s.drawn = sh.stats.drawn;
            s.drawn_per_level = sh.stats.drawn_per_level;
            s.fading = sh.stats.fading;
        }
        s.resident = self.resident.len() + self.rebuilt.len() - self.empty.len();
        s.stale = self.stale.len() + self.check.len();
        s.waiting = self.pending.len();
        s
    }

    /// How often the step between ticks has walked the stand-ins to choose what to read, since
    /// the world was built.
    pub fn walks(&self) -> u64 {
        self.walks
    }

    /// Stand-ins that exist at `level`.
    pub fn count(&self, level: usize) -> usize {
        self.sets.get(level).map_or(0, BTreeSet::len)
    }

    /// Whether cell `c` is drawn from a rebuilt stand-in.
    pub fn is_rebuilt(&self, c: (i32, i32)) -> bool {
        self.rebuilt.contains(&c)
    }
}

/// Sets the drawing side up for a world with `FarViews` (called by the module's `init`): the
/// stand-in index, the hooks, and every kept cell marked stale.
pub(crate) fn init(world: &mut World, cells: Option<&WorldCells>) {
    if let Some(mut meshes) = world.get_resource_mut::<GameMeshes>() {
        let old: Vec<String> = meshes
            .names()
            .filter(|n| n.starts_with("far/"))
            .map(str::to_owned)
            .collect();
        for n in old {
            meshes.remove(&n);
        }
    }
    world.remove_resource::<FarRuntime>();
    let Some(cells) = cells.filter(|_| world.contains_resource::<FarViews>()) else {
        return;
    };
    let scene_dir = world
        .get_resource::<engine_core::module::SceneDir>()
        .map(|d| d.0.clone())
        .unwrap_or_default();
    let cells_dir = {
        let p = Path::new(&cells.folder);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            scene_dir.join(p)
        }
    };
    let faces = crate::round::faces(world, cells);
    world.insert_resource(FarRuntime::new(cells_dir, scene_dir, cells.cell_m, faces));
    engine_core::spatial::BulkDrawHooks::add(world, draw);
}

/// Marks cells stale between ticks: those the stream hook kept or added entities to now, and
/// those that left now, whose ground is read while it is still loaded (a ground module lets go
/// of a cell's ground in the tick after it left). A cell that left with ground the same as its
/// baked stand-in's is dropped again by the rebuild, so unchanged cells cost only the reads.
/// Called by the stream hook.
pub(crate) fn note(world: &mut World, touched: &[(i32, i32)], left: &[(i32, i32)]) {
    if !world.contains_resource::<FarRuntime>() {
        return;
    }
    let mut ground: Vec<((i32, i32), Heights)> = Vec::new();
    if !left.is_empty()
        && let Some(view) = world.get_resource::<CellView>()
        && view.faces.is_none()
        && let Some(access) = world.get_resource::<GroundAccess>().copied()
    {
        let cm = (f64::from(view.cell_m) * 1000.0).round() as i64;
        for c in left {
            let low = [i64::from(c.0) * cm, i64::from(c.1) * cm];
            if let Some(h) = leaving_ground(world, &access, low, cm) {
                ground.push((*c, h));
            }
        }
    }
    let Some(mut rt) = world.get_resource_mut::<FarRuntime>() else {
        return;
    };
    for c in touched {
        rt.stale.insert(*c);
    }
    for (c, h) in ground {
        rt.ground.insert(c, h);
        if !rt.stale.contains(&c) {
            rt.check.insert(c);
        }
    }
}

/// The heights of a leaving cell at its stand-in's ground points, as the loaded ground holds
/// them now; `None` when the cell has no ground. `low` is the cell's low corner and `side` its
/// side, in mm.
///
/// One read per point, each 1 mm wide. The ground seam answers reads as coarse as a tile's
/// coarse step from coarse heights, which differ from the vertices the bake read, so a read at
/// the points' spacing would make every cell look changed. The far edges are read 1 mm inside
/// the cell, because the tile past them may be gone already.
fn leaving_ground(world: &World, access: &GroundAccess, low: [i64; 2], side: i64) -> Option<Heights> {
    let step = side / far::GROUND as i64;
    let at = |low: i64, k: usize| low + (k as i64 * step).min(side - 1);
    let n = far::GROUND + 1;
    let mut out = [0i64; 1];
    let mut on = 0;
    let mut heights = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            // A 1 mm cell is sampled at its corner (half of it rounds to 0).
            let read = GroundRead {
                x_mm: at(low[0], i),
                z_mm: at(low[1], j),
                cell_mm: 1,
                columns: 1,
                rows: 1,
            };
            on += (access.heights)(world, &read, &mut out);
            heights.push((out[0] != NO_GROUND).then(|| (out[0] as f64 / 1000.0) as f32));
        }
    }
    (on > 0).then_some(heights)
}

/// Distance on the ground plane from (x, z) to a square, and the eye's height, combined.
fn distance(eye: [f32; 3], x0: f32, z0: f32, side: f32) -> (f32, f32) {
    let dx = (x0 - eye[0]).max(eye[0] - (x0 + side)).max(0.0);
    let dz = (z0 - eye[2]).max(eye[2] - (z0 + side)).max(0.0);
    let flat = (dx * dx + dz * dz).sqrt();
    (flat, (flat * flat + eye[1] * eye[1]).sqrt())
}

/// How much a round world's ground and models may stand above the sphere, and its valleys
/// below it, as fractions of the radius, for the horizon test: a stand-in is skipped only
/// when even such a peak on it is behind even such a sunken planet.
const ROUND_PEAK: f64 = 0.1;
const ROUND_DIP: f64 = 0.02;

/// A round world's group as the walk sees it: straight-line distance from the eye to a sphere
/// round it (0 inside), and whether it is behind the horizon. The sphere's radius is 0.8 of
/// the group's side: half its diagonal (0.71) times the most the equal-angle map stretches a
/// length near a corner, about 1.1 for groups of 16 cells or fewer on a face of 16 or more.
/// Hidden means hidden from every eye within `slack` metres of this one.
fn round_distance(f: &Faces, eye: [f64; 3], mid: [f64; 3], side: f64, slack: f64) -> (f64, bool) {
    let e = glam::DVec3::from(eye);
    let c = glam::DVec3::from(mid);
    let d = (e.distance(c) - 0.8 * side).max(0.0);
    let r = f.sphere.radius;
    let low = r * (1.0 - ROUND_DIP);
    let el = e.length();
    if el - slack <= low || c.length_squared() == 0.0 {
        return (d, false);
    }
    // The eye sees past the low sphere up to `acos(low / el)` round the centre, and a peak of
    // height `ROUND_PEAK` shows from `acos(low / peak)` further; the group covers its side
    // over the radius round its middle.
    // An eye within `slack` may be that much higher, and see the group at an angle up to
    // `asin(slack / el)` (at most the fraction used here) nearer.
    let reach = (low / (el + slack)).acos() + (low / (r * (1.0 + ROUND_PEAK))).acos() + side / r;
    let angle = e.angle_between(c) - slack / (el - slack);
    (d, angle > reach)
}

/// One stand-in picked for a frame: its level, key, name and how opaque it is.
struct Pick {
    level: usize,
    key: (i32, i32),
    /// Drawn over its live cell while that fades in.
    fades: bool,
    origin: [f32; 3],
    name: String,
    alpha: f32,
}

/// Picks the stand-ins a view from `eye` draws, and the ones it would draw but has not
/// loaded (`wants`). Updates when cells went live, for the fade.
/// `drawn` says the picks are drawn in a frame: only then do they count for the fade. Without
/// it, this is the walk between ticks, and `wants` covers every eye within [`WALK_SLACK`].
fn select(
    world: &World,
    rt: &FarRuntime,
    sh: &mut Shared,
    eye: [f32; 3],
    wants: &mut Vec<(usize, i32, i32)>,
    drawn: bool,
) -> Vec<Pick> {
    let mut picks = Vec::new();
    let (Some(view), Some(fv)) = (world.get_resource::<CellView>(), world.get_resource::<FarViews>()) else {
        return picks;
    };
    if rt.mismatch || view.faces.is_some() != rt.faces.is_some() || rt.sets.iter().all(BTreeSet::is_empty) {
        return picks;
    }
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    // A cell fades from the tick it is first seen live, if its own stand-in was drawn just
    // before; one that was never drawn as a stand-in (live from the start) has nothing to fade.
    let fade = i64::from(fv.fade_ticks);
    let now = i64::try_from(tick).unwrap_or(i64::MAX);
    sh.live_since.retain(|c, _| view.live.contains(c));
    for c in &view.live {
        if !sh.live_since.contains_key(c) {
            let since = if sh.drawn_cells.contains(c) {
                now
            } else {
                now - fade
            };
            sh.live_since.insert(*c, since);
        }
    }
    let fading: BTreeMap<(i32, i32), f32> = sh
        .live_since
        .iter()
        .filter(|(_, t)| now < **t + fade)
        .map(|(c, t)| (*c, 1.0 - (now - *t) as f32 / fade as f32))
        .collect();
    // Groups that must split: they hold a cell that is loaded, arriving or rebuilt.
    let mut busy: [BTreeSet<(i32, i32)>; LEVELS] = Default::default();
    for c in view.live.iter().chain(&view.arriving).chain(&rt.rebuilt) {
        for (l, set) in busy.iter_mut().enumerate().skip(1) {
            set.insert(far::key_of(*c, l));
        }
    }
    let meshes = world.get_resource::<GameMeshes>();
    let has = |name: &str| meshes.is_some_and(|m| m.get(name).is_some());
    let cell_m = rt.cell_m;
    let range = fv.range_m.max(0.0);
    let slack = if drawn { 0.0 } else { cell_m * WALK_SLACK };
    let top = rt.top;
    let side_top = cell_m * SPAN[top] as f32;
    let eye64 = eye.map(f64::from);
    let mut stack: Vec<(usize, (i32, i32))> = match &rt.faces {
        // Round: every largest group in range and in front of the horizon.
        Some(f) => rt
            .tops
            .iter()
            .filter(|(_, mid)| {
                let (d, hidden) = round_distance(f, eye64, *mid, f64::from(side_top), f64::from(slack));
                !hidden && d <= f64::from(range + slack)
            })
            .rev()
            .map(|(k, _)| (top, *k))
            .collect(),
        None => {
            let span_keys = |v: f32| {
                (
                    ((v - range - slack) / side_top).floor() as i32,
                    ((v + range + slack) / side_top).floor() as i32,
                )
            };
            let (kx0, kx1) = span_keys(eye[0]);
            let (kz0, kz1) = span_keys(eye[2]);
            rt.sets[top]
                .range((kx0, i32::MIN)..=(kx1, i32::MAX))
                .filter(|k| k.1 >= kz0 && k.1 <= kz1)
                .rev()
                .map(|k| (top, *k))
                .collect()
        }
    };
    // Depth first in key order, so the list is the same every frame for the same view.
    while let Some((level, key)) = stack.pop() {
        let side = cell_m * SPAN[level] as f32;
        let Some(place) = Place::of(level, key, cell_m, rt.faces.as_ref()) else {
            continue;
        };
        let d = match (&rt.faces, place) {
            (Some(f), Place::Round { face, s, t, .. }) => {
                let half = f64::from(side) / 2.0;
                let mid = f.sphere.point_at(face, s + half, t + half, 0.0);
                let (d, hidden) = round_distance(f, eye64, mid, f64::from(side), f64::from(slack));
                if hidden || d > f64::from(range + slack) {
                    continue;
                }
                d as f32
            }
            _ => {
                let (x0, z0) = (key.0 as f32 * side, key.1 as f32 * side);
                let (flat, d) = distance(eye, x0, z0, side);
                if flat > range + slack {
                    continue;
                }
                d
            }
        };
        if level > 0 {
            let split = busy[level].contains(&key);
            let whole_from = fv.detail * side;
            if split || d - slack < whole_from {
                let sub = SPAN[level] / SPAN[level - 1];
                for dz in (0..sub).rev() {
                    for dx in (0..sub).rev() {
                        let k = (key.0 * sub + dx, key.1 * sub + dz);
                        if rt.sets[level - 1].contains(&k) || (level == 1 && rt.rebuilt.contains(&k)) {
                            stack.push((level - 1, k));
                        }
                    }
                }
            }
            // With slack, a group near its split distance is wanted whole as well as split.
            if split || d + slack < whole_from {
                continue;
            }
        }
        let mut alpha = 1.0;
        let mut fades = false;
        if level == 0 && view.live.contains(&key) {
            match fading.get(&key) {
                Some(a) => {
                    alpha = *a;
                    fades = true;
                }
                None => continue,
            }
        }
        let name = if level == 0 && rt.rebuilt.contains(&key) {
            if rt.empty.contains(&key) {
                continue;
            }
            format!("{REBUILT}{}_{}", key.0, key.1)
        } else {
            far::mesh_name(level, key)
        };
        if !has(&name) {
            if !name.starts_with(REBUILT) {
                wants.push((level, key.0, key.1));
            }
            continue;
        }
        picks.push(Pick {
            level,
            key,
            origin: place.origin(),
            name,
            alpha,
            fades,
        });
    }
    if drawn {
        sh.drawn_cells = picks.iter().filter(|p| p.level == 0).map(|p| p.key).collect();
    }
    picks
}

/// The bulk draw hook: draws the stand-ins picked for this frame.
fn draw(world: &World, ctx: &BulkDrawContext, out: &mut Vec<BulkDraw>) {
    let (Some(rt), Some(eye)) = (world.get_resource::<FarRuntime>(), ctx.eye) else {
        return;
    };
    let Ok(mut sh) = rt.shared.lock() else {
        return;
    };
    let mut wants = Vec::new();
    let picks = select(world, rt, &mut sh, eye, &mut wants, true);
    let mut stats = FarStats::default();
    for p in picks {
        out.push(BulkDraw {
            asset: format!("{}{}", engine_core::mesh::MESH_PREFIX, p.name),
            material: Some(Material {
                base_color: Color {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: p.alpha,
                },
                metallic: 0.0,
                roughness: 0.9,
            }),
            transforms: vec![[
                1.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
                0.0,
                0.0,
                1.0,
                p.origin[0],
                p.origin[1],
                p.origin[2],
            ]],
            // Far out a shadow is a few pixels at most, and near the camera it would shade
            // what the loaded cells already shade.
            no_shadows: true,
            ..Default::default()
        });
        stats.drawn += 1;
        stats.drawn_per_level[p.level] += 1;
        if p.fades {
            stats.fading += 1;
        }
        sh.used.push(p.name);
    }
    sh.wants.extend(wants);
    sh.stats = stats;
}

/// Where the scene's first camera (by id) is, in metres from the origin, so the stand-ins near
/// it are read before the draw hook asks. A tick does not know which camera a frame is drawn
/// from: for another one the hook's own requests are read at the next tick.
fn camera_eye(world: &mut World, cell_m: f32) -> Option<[f32; 3]> {
    let mut q = world.query::<(
        &engine_core::scene::SceneId,
        &engine_core::spatial::Camera,
        &engine_core::spatial::Transform,
        Option<&engine_core::frame::CellPosition>,
    )>();
    let (_, _, t, c) = q.iter(world).min_by_key(|(id, ..)| id.0)?;
    let at = crate::place(None, Some(t), c, cell_m)?;
    Some(at.map(|v| v as f32))
}

/// The step between ticks (run by the stream hook after `note`): hands out reads and rebuilds
/// under the caps, takes back what is done, and lets go of stand-ins not drawn for a while.
/// It changes only render data (`GameMeshes`), which no state hash or save holds.
pub(crate) fn frame(world: &mut World) {
    let Some(fv) = world.get_resource::<FarViews>().cloned() else {
        return;
    };
    let kept: Vec<(i32, i32, usize)> = world
        .get_resource::<WorldCellState>()
        .map(|s| s.stored.iter().map(|k| (k.x, k.z, k.entities.len())).collect())
        .unwrap_or_default();
    let Some(mut rt) = world.remove_resource::<FarRuntime>() else {
        return;
    };
    rt.frame += 1;
    // A kept cell that appeared or changed size without a mark (a restore, a live edit).
    let mut seen = BTreeMap::new();
    for (x, z, len) in kept {
        if rt.kept_seen.get(&(x, z)) != Some(&len) {
            rt.stale.insert((x, z));
        }
        seen.insert((x, z), len);
    }
    rt.kept_seen = seen;
    // The camera's view is picked here too, so what the next frame draws is read before it.
    let eye = camera_eye(world, rt.cell_m);
    let view = world.get_resource::<CellView>();
    let slack = rt.cell_m * WALK_SLACK;
    let walk = !rt
        .walked
        .as_ref()
        .is_some_and(|w| w.still_holds(eye, slack, &fv, view));
    if walk {
        rt.walks += 1;
        rt.walked = view.map(|v| Walked {
            eye,
            views: fv.clone(),    // plain numbers
            live: v.live.clone(), // kept past this tick, see `Walked`
            arriving: v.arriving.clone(),
        });
    }
    let (wants, used) = match rt.shared.lock() {
        Ok(mut sh) => {
            let mut now_wanted = Vec::new();
            if let Some(eye) = eye.filter(|_| walk) {
                let _ = select(world, &rt, &mut sh, eye, &mut now_wanted, false);
            }
            sh.wants.extend(now_wanted);
            (std::mem::take(&mut sh.wants), std::mem::take(&mut sh.used))
        }
        Err(_) => (BTreeSet::new(), Vec::new()),
    };
    // Headless runs and tests read and rebuild inline and take all they need at once; a
    // windowed run hands at most the caps a frame to the worker.
    let background = engine_host::background_writes();
    let (load_cap, rebuild_cap) = if background {
        (fv.loads_per_frame as usize, fv.rebuilds_per_frame as usize)
    } else {
        (usize::MAX, usize::MAX)
    };
    let now = rt.frame;
    for n in used {
        if let Some(f) = rt.resident.get_mut(&n) {
            *f = now;
        }
    }
    let mut jobs: Vec<Job> = Vec::new();
    for (level, x, z) in wants {
        if jobs.len() >= load_cap {
            // What is left over is only known to the next walk.
            rt.walked = None;
            break;
        }
        let name = far::mesh_name(level, (x, z));
        if rt.pending.contains(&name) || rt.failed.contains(&name) || rt.resident.contains_key(&name) {
            continue;
        }
        let path = far::folder(&rt.cells_dir).join(far::file_name(level, (x, z)));
        rt.pending.insert(name.clone());
        jobs.push(Job::Load { name, path });
    }
    let stored = world.get_resource::<WorldCellState>();
    let mut rebuilds = 0;
    let stale: Vec<((i32, i32), bool)> = rt
        .stale
        .iter()
        .map(|c| (*c, false))
        .chain(
            rt.check
                .iter()
                .filter(|c| !rt.stale.contains(c))
                .map(|c| (*c, true)),
        )
        .collect();
    for (c, only_ground) in stale {
        if rebuilds >= rebuild_cap {
            break;
        }
        let name = format!("{REBUILT}{}_{}", c.0, c.1);
        if rt.pending.contains(&name) {
            continue;
        }
        if !rt.rebuilt.contains(&c) && rt.rebuilt.len() >= MAX_REBUILT {
            rt.stale.remove(&c);
            rt.check.remove(&c);
            continue;
        }
        let kept = stored.and_then(|s| {
            s.stored
                .binary_search_by(|k| (k.x, k.z).cmp(&c))
                .ok()
                .map(|i| &s.stored[i])
        });
        let Some(place) = Place::of(0, c, rt.cell_m, rt.faces.as_ref()) else {
            rt.stale.remove(&c);
            rt.check.remove(&c);
            continue;
        };
        let input = Rebuild {
            cell: c,
            cell_m: rt.cell_m,
            place,
            scene_dir: rt.scene_dir.clone(),
            cell_file: kept
                .is_none_or(|k| k.with_file)
                .then(|| rt.cells_dir.join(crate::bake::file_name(c))),
            // Copied: the worker runs while the simulation may replace the kept text.
            kept: kept.map(|k| k.entities.clone()),
            far_file: far::folder(&rt.cells_dir).join(far::file_name(0, c)),
            heights: rt.ground.get(&c).cloned(), // likewise, the next visit may replace it
            // A cell rebuilt before must be rebuilt again even if only its ground was read.
            only_ground: only_ground && !rt.rebuilt.contains(&c),
        };
        rt.stale.remove(&c);
        rt.check.remove(&c);
        rt.pending.insert(name.clone());
        jobs.push(Job::Rebuild {
            name,
            input: Box::new(input),
        });
        rebuilds += 1;
    }
    let mut done: Vec<Done> = Vec::new();
    if background {
        if rt.worker.is_none() {
            rt.worker = start_worker();
        }
        match &rt.worker {
            Some(w) => {
                for j in jobs {
                    let _ = w.tx.send(j);
                }
                if let Ok(rx) = w.rx.lock() {
                    done.extend(rx.try_iter());
                }
            }
            None => done.extend(jobs.into_iter().map(|j| run(j, &mut rt.shapes))),
        }
    } else {
        done.extend(jobs.into_iter().map(|j| run(j, &mut rt.shapes)));
    }
    if done.is_empty() && rt.resident.len() <= MAX_RESIDENT {
        world.insert_resource(rt);
        return;
    }
    // Borrowed only when something changes: a write marks the meshes changed for the renderer.
    let mut meshes = world.get_resource_or_insert_with(GameMeshes::default);
    for d in done {
        rt.pending.remove(&d.name);
        match (d.mesh, d.rebuild) {
            (Ok(Built::Mesh(mesh)), rebuild) => match meshes.set(&d.name, mesh) {
                Ok(()) => match rebuild {
                    Some(c) => {
                        // A newly rebuilt cell splits its groups: the choice differs now.
                        if rt.rebuilt.insert(c) {
                            rt.walked = None;
                        }
                        rt.empty.remove(&c);
                        rt.counts.rebuilt += 1;
                    }
                    None => {
                        rt.resident.insert(d.name, now);
                        rt.counts.loaded += 1;
                    }
                },
                Err(_) => {
                    rt.counts.failed += 1;
                    rt.failed.insert(d.name);
                }
            },
            (Ok(Built::Empty), Some(c)) => {
                meshes.remove(&d.name);
                if rt.rebuilt.insert(c) {
                    rt.walked = None;
                }
                rt.empty.insert(c);
                rt.counts.rebuilt += 1;
            }
            (Ok(Built::Same), Some(c)) => {
                // Its ground is as baked: nothing of it needs keeping.
                rt.ground.remove(&c);
            }
            (Ok(_) | Err(_), None) => {
                rt.counts.failed += 1;
                rt.failed.insert(d.name);
            }
            (Err(_), Some(_)) => rt.counts.failed += 1,
        }
    }
    // Over the cap: the stand-ins drawn longest ago go (never ones drawn this frame).
    if rt.resident.len() > MAX_RESIDENT {
        let mut by_age: Vec<(u64, String)> = rt.resident.iter().map(|(n, f)| (*f, n.clone())).collect();
        by_age.sort();
        let extra = rt.resident.len() - MAX_RESIDENT;
        for (f, n) in by_age.into_iter().take(extra) {
            if f == now {
                break;
            }
            meshes.remove(&n);
            rt.resident.remove(&n);
            rt.walked = None;
        }
    }
    world.insert_resource(rt);
}

fn start_worker() -> Option<Worker> {
    let (tx, jobs) = channel::<Job>();
    let (done, rx) = channel::<Done>();
    std::thread::Builder::new()
        .name("far-views".into())
        .spawn(move || {
            let mut shapes = Shapes::default();
            // Ends when the runtime (and with it the sender) is dropped.
            for j in jobs {
                if done.send(run(j, &mut shapes)).is_err() {
                    break;
                }
            }
        })
        .ok()?;
    Some(Worker {
        tx,
        rx: Mutex::new(rx),
    })
}

fn run(job: Job, shapes: &mut Shapes) -> Done {
    match job {
        Job::Load { name, path } => {
            let mesh = engine_host::files::read(&path)
                .map_err(|e| format!("{}: {e}", path.display()))
                .and_then(|b| far::decode(&b))
                .map(|(_, m)| Built::Mesh(m));
            Done {
                name,
                rebuild: None,
                mesh,
            }
        }
        Job::Rebuild { name, input } => {
            let cell = input.cell;
            Done {
                name,
                rebuild: Some(cell),
                mesh: rebuild(&input, shapes),
            }
        }
    }
}

/// A kept cell's entities from their compact JSON (`{"id", "name", "components"}` each).
fn kept_entities(text: &str) -> Result<Vec<SceneEntity>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let list = v.as_array().ok_or("kept entities are not a list")?;
    Ok(list
        .iter()
        .filter_map(|e| {
            let id = e.get("id")?.as_u64()?;
            let components = e
                .get("components")?
                .as_object()?
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())) // owned: the scene entity outlives the parse
                .collect();
            Some(SceneEntity {
                id,
                name: e.get("name").and_then(Value::as_str).map(str::to_owned),
                components,
            })
        })
        .collect())
}

/// A cell's stand-in made again from what the cell holds now.
fn rebuild(r: &Rebuild, shapes: &mut Shapes) -> Result<Built, String> {
    let mut ground = engine_host::files::read(&r.far_file)
        .ok()
        .and_then(|b| far::decode(&b).ok())
        .and_then(|(g, _)| g);
    if r.only_ground {
        // Within a centimetre of the bake on every point read: the ground was not changed.
        let same = match (&ground, &r.heights) {
            (Some(g), Some(h)) => g.iter().zip(h).all(|(g, h)| match (g, h) {
                (Some((a, _)), Some(b)) => (a - b).abs() <= 0.01,
                _ => true,
            }),
            (None, None) => true,
            _ => false,
        };
        if same {
            return Ok(Built::Same);
        }
    }
    let mut entities: Vec<SceneEntity> = Vec::new();
    if let Some(f) = &r.cell_file
        && let Ok(text) = engine_host::files::read_to_string(f)
    {
        let scene = engine_core::scene::parse(&text).map_err(|e| {
            format!(
                "{}: {}",
                f.display(),
                e.0.first().map_or(String::new(), |d| d.message.clone())
            )
        })?;
        entities = scene.entities;
    }
    if let Some(k) = &r.kept {
        entities.extend(kept_entities(k)?);
    }
    let mut pieces = Vec::new();
    far::pieces_of(&entities, r.cell_m, &r.scene_dir, shapes, &mut pieces);
    if let Some(h) = &r.heights {
        let n = far::GROUND + 1;
        let g = ground.get_or_insert_with(|| vec![None; n * n]);
        for (p, h) in g.iter_mut().zip(h) {
            *p = match (*p, h) {
                (Some((_, c)), Some(h)) => Some((*h, c)),
                // Ground the bake had no colour for: a plain grey.
                (None, Some(h)) => Some((*h, [0.5, 0.5, 0.5, 1.0])),
                // A point under a tile that is not loaded keeps its baked height.
                (baked, None) => baked,
            };
        }
    }
    let side = r.cell_m;
    let parts = Parts {
        pieces: far::keep_for(&pieces, 0, side),
        ground,
    };
    Ok(far::build_mesh(&parts, &r.place, side).map_or(Built::Empty, Built::Mesh))
}

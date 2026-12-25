//! The between-tick hook: border crossings, unloads, cancels, asks, arrivals, go-lives, in
//! that order, each in (x, z) or id order (decision 0377).
//!
//! Ownership: [`run`] takes [`WorldCellState`] out of the world for the length of the call (a
//! move, not a copy) and puts it back at the end, so the state and the world can be borrowed
//! mutably side by side. Parsed entities waiting to arrive live in [`CellCache`] as boxed
//! reflected values (heap), moved into the world when they spawn.

use crate::ahead::Taken;
use crate::{
    ArrivingCell, CellArriving, CellCache, CellReader, CellView, InCell, LiveCell, StoredCell,
    WorldCellState, WorldCells, anchors, cell_dist2, cell_of_f64,
};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Inactive;
use engine_core::builtin::{Position, SimClock};
use engine_core::frame::CellPosition;
use engine_core::hierarchy::ChildOf;
use engine_core::module::{EventLog, Modules};
use engine_core::registry::{Kind, Registry};
use engine_core::scene::{SceneId, SceneName};
use engine_core::spatial::Transform;
use engine_core::{cells::settle, copy, scene};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

/// What a [`CellReader`] gives for a cell file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadResult {
    Ready(String),
    /// No such file: an empty cell.
    Missing,
    /// Not read yet (a background loader); the tick waits and asks again.
    NotYet,
    Failed(String),
}

/// The default [`CellReader`]: the file through the engine's file layer, so a packed game's
/// cells and a mod's are found (decision 0776).
pub fn read_file(path: &Path) -> ReadResult {
    match engine_host::files::read_to_string(path) {
        Ok(text) => ReadResult::Ready(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ReadResult::Missing,
        Err(e) => ReadResult::Failed(e.to_string()),
    }
}

/// Times a tick asks a reader that says [`ReadResult::NotYet`] before giving up, one
/// millisecond apart (about a minute). Giving up depends on the disk, so it is an error the
/// game sees (`cell_load_failed`), never a quiet difference.
const MAX_WAIT_POLLS: u32 = 60_000;

/// One entity ready to spawn: its final id, name and typed components.
pub(crate) struct ReadyEntity {
    id: u64,
    name: Option<String>,
    comps: Vec<(String, Box<dyn Reflect>)>,
    inactive: bool,
}

/// The entities of an arriving cell that have not spawned yet, in spawn order.
pub(crate) struct Pending {
    entities: VecDeque<ReadyEntity>,
}

/// The file of cell `c`.
pub fn cell_path(dir: &Path, cells: &WorldCells, c: (i32, i32)) -> PathBuf {
    let folder = Path::new(&cells.folder);
    let base = if folder.is_absolute() {
        folder.to_path_buf()
    } else {
        dir.join(folder)
    };
    base.join(crate::bake::file_name(c))
}

fn log(world: &mut World, kind: &str, detail: Value) {
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if let Some(mut events) = world.get_resource_mut::<EventLog>() {
        events.push(tick, kind, None, None, detail);
    }
}

/// A set of cells, ordered by (x, z).
type CellSet = BTreeSet<(i32, i32)>;

/// Cells within `radius` of some anchor (wanted) and within `radius + keep` (kept).
fn reach(
    anchors: &[(u64, [f64; 3], crate::StreamAnchor)],
    cell_m: f32,
    faces: Option<crate::round::Faces>,
) -> (CellSet, CellSet) {
    let cm = f64::from(cell_m);
    let mut want = BTreeSet::new();
    let mut keep = BTreeSet::new();
    if let Some(f) = faces {
        // A round world (decision 0605): over the surface, in the face grids.
        for (_, p, a) in anchors {
            let r = f64::from(a.radius);
            f.reach(*p, r, r + f64::from(a.keep), &mut want, &mut keep);
        }
        return (want, keep);
    }
    for (_, p, a) in anchors {
        let (x, z) = (p[0], p[2]);
        let r = f64::from(a.radius);
        let k = r + f64::from(a.keep);
        let lo = cell_of_f64(x - k, z - k, cell_m);
        let hi = cell_of_f64(x + k, z + k, cell_m);
        for cx in lo.0..=hi.0 {
            for cz in lo.1..=hi.1 {
                let d2 = cell_dist2(x, z, (cx, cz), cm);
                if d2 <= k * k {
                    keep.insert((cx, cz));
                    if d2 <= r * r {
                        want.insert((cx, cz));
                    }
                }
            }
        }
    }
    (want, keep)
}

/// An anchor as [`Near`] compares it: id, place and reach as bits, so "the same" means the
/// same numbers [`reach`] would read.
type AnchorBits = (u64, [u64; 3], [u32; 2]);

fn anchor_bits(anchors: &[(u64, [f64; 3], crate::StreamAnchor)]) -> impl Iterator<Item = AnchorBits> + '_ {
    anchors.iter().map(|(id, p, a)| {
        (
            *id,
            [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()],
            [a.radius.to_bits(), a.keep.to_bits()],
        )
    })
}

/// The cells near the anchors, kept between runs of the hook while what decides them stays
/// the same: the anchors (ids, places, radius, keep), the cell side and the face grids
/// (decision 0907). Everything here is a function of those inputs alone, so a run that reuses
/// it does what a run that rebuilds it would; nothing depends on time or on what was loaded.
/// Not simulation state: lives in [`CellCache`] and a restored world starts without it.
pub(crate) struct Near {
    anchors: Vec<AnchorBits>,
    cell_m: u32,
    faces: Option<crate::round::Faces>,
    want: CellSet,
    keep: CellSet,
    /// The read-ahead ring one cell side wider, and its cells nearest an anchor first; made
    /// by the first run that reads ahead.
    ahead: Option<(CellSet, Vec<(i32, i32)>)>,
}

impl Near {
    fn new(
        anchors: &[(u64, [f64; 3], crate::StreamAnchor)],
        cell_m: f32,
        faces: Option<crate::round::Faces>,
    ) -> Near {
        let (want, keep) = reach(anchors, cell_m, faces);
        Near {
            anchors: anchor_bits(anchors).collect(),
            cell_m: cell_m.to_bits(),
            faces,
            want,
            keep,
            ahead: None,
        }
    }

    /// Whether this was made from these inputs.
    fn holds(
        &self,
        anchors: &[(u64, [f64; 3], crate::StreamAnchor)],
        cell_m: f32,
        faces: Option<crate::round::Faces>,
    ) -> bool {
        self.cell_m == cell_m.to_bits()
            && self.faces == faces
            && self.anchors.len() == anchors.len()
            && self.anchors.iter().copied().eq(anchor_bits(anchors))
    }

    /// The near cells of these inputs: `kept` when it was made from them, otherwise new.
    fn of(
        kept: Option<Near>,
        anchors: &[(u64, [f64; 3], crate::StreamAnchor)],
        cell_m: f32,
        faces: Option<crate::round::Faces>,
    ) -> Near {
        match kept {
            Some(n) if n.holds(anchors, cell_m, faces) => n,
            _ => Near::new(anchors, cell_m, faces),
        }
    }

    /// The cells one cell side beyond each anchor's `radius`, and the same cells nearest an
    /// anchor first (on the plane; a round world keeps (x, z) order).
    fn ahead(
        &mut self,
        anchors: &[(u64, [f64; 3], crate::StreamAnchor)],
        cell_m: f32,
    ) -> &(CellSet, Vec<(i32, i32)>) {
        let faces = self.faces;
        self.ahead.get_or_insert_with(|| {
            let wider: Vec<(u64, [f64; 3], crate::StreamAnchor)> = anchors
                .iter()
                .map(|(id, p, a)| {
                    let anchor = crate::StreamAnchor {
                        radius: a.radius + cell_m,
                        keep: 0.0,
                    };
                    (*id, *p, anchor)
                })
                .collect();
            let (ring, _) = reach(&wider, cell_m, faces);
            let cm = f64::from(cell_m);
            let near = |c: (i32, i32)| {
                anchors
                    .iter()
                    .map(|(_, p, _)| cell_dist2(p[0], p[2], c, cm))
                    .fold(f64::INFINITY, f64::min)
            };
            let mut order: Vec<(i32, i32)> = ring.iter().copied().collect();
            if faces.is_none() {
                order.sort_by(|a, b| near(*a).total_cmp(&near(*b)).then(a.cmp(b)));
            }
            (ring, order)
        })
    }
}

/// Whether `view` is what [`refresh_view`] would build from these inputs.
fn view_holds(
    view: &CellView,
    cells: &WorldCells,
    all: &[(u64, [f64; 3], crate::StreamAnchor)],
    faces: Option<crate::round::Faces>,
    state: Option<&WorldCellState>,
) -> bool {
    let same_bands = view.bands.len() == cells.bands.len()
        && view
            .bands
            .iter()
            .zip(&cells.bands)
            .all(|(a, b)| a.to_bits() == b.to_bits());
    let same_anchors = view.anchors.len() == all.len()
        && view
            .anchors
            .iter()
            .zip(all)
            .all(|(v, a)| v[0].to_bits() == a.1[0].to_bits() && v[1].to_bits() == a.1[2].to_bits());
    let same_points = if faces.is_some() {
        view.points.len() == all.len()
            && view
                .points
                .iter()
                .zip(all)
                .all(|(v, a)| (0..3).all(|i| v[i].to_bits() == a.1[i].to_bits()))
    } else {
        view.points.is_empty()
    };
    let live = state.into_iter().flat_map(|s| s.live.iter().map(|c| (c.x, c.z)));
    let arriving = state
        .into_iter()
        .flat_map(|s| s.arriving.iter().map(|c| (c.x, c.z)));
    view.cell_m.to_bits() == cells.cell_m.to_bits()
        && same_bands
        && same_anchors
        && view.faces == faces
        && same_points
        && view.live.len() == state.map_or(0, |s| s.live.len())
        && view.live.iter().copied().eq(live)
        && view.arriving.len() == state.map_or(0, |s| s.arriving.len())
        && view.arriving.iter().copied().eq(arriving)
}

/// Rebuilds [`CellView`] from the state and the anchors.
pub(crate) fn refresh_view(world: &mut World, cells: &WorldCells) {
    let all = anchors(world, cells.cell_m);
    // Cell positions are on once an entity has one (decision 0379): a world of cells whose
    // entities are all in cell zero keeps one physics world and draws as before.
    // Both are put in again only when they would change (decision 0907).
    let mut q = world.query_filtered::<(), With<CellPosition>>();
    if q.iter(world).next().is_some() {
        let frame = engine_core::frame::CellFrame {
            cell_m: cells.cell_m,
            anchors: crate::frame_anchors(&all, cells.cell_m),
        };
        let same = world
            .get_resource::<engine_core::frame::CellFrame>()
            .is_some_and(|f| f.cell_m.to_bits() == frame.cell_m.to_bits() && f.anchors == frame.anchors);
        if !same {
            world.insert_resource(frame);
        }
    } else if world.contains_resource::<engine_core::frame::CellFrame>() {
        world.remove_resource::<engine_core::frame::CellFrame>();
    }
    let faces = crate::round::faces(world, cells);
    let same = world
        .get_resource::<CellView>()
        .is_some_and(|v| view_holds(v, cells, &all, faces, world.get_resource::<WorldCellState>()));
    if !same {
        build_view(world, cells, &all, faces);
    }
}

/// Puts a [`CellView`] built from these inputs and the state in the world.
fn build_view(
    world: &mut World,
    cells: &WorldCells,
    all: &[(u64, [f64; 3], crate::StreamAnchor)],
    faces: Option<crate::round::Faces>,
) {
    let anchors: Vec<[f64; 2]> = all.iter().map(|a| [a.1[0], a.1[2]]).collect();
    let points = if faces.is_some() {
        all.iter().map(|a| a.1).collect()
    } else {
        Vec::new()
    };
    let (live, arriving) = world
        .get_resource::<WorldCellState>()
        .map(|s| {
            (
                s.live.iter().map(|c| (c.x, c.z)).collect(),
                s.arriving.iter().map(|c| (c.x, c.z)).collect(),
            )
        })
        .unwrap_or_default();
    world.insert_resource(CellView {
        cell_m: cells.cell_m,
        bands: cells.bands.clone(),
        anchors,
        live,
        arriving,
        faces,
        points,
    });
}

/// The hook ([`engine_core::cells::CellStreamer`]).
pub(crate) fn run(world: &mut World, registry: &Registry, modules: &Modules, dir: &Path) {
    let Some(cells) = world.get_resource::<WorldCells>().cloned() else {
        return;
    };
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    // The first run of a world asks for the cells it starts in without a lead, so a game
    // starts with its ground under it one tick in.
    let first_run = !world.contains_resource::<WorldCellState>();
    let mut state = world.remove_resource::<WorldCellState>().unwrap_or_default();
    let mut cache = world.remove_resource::<CellCache>().unwrap_or_default();
    let reader = world.get_resource::<CellReader>().copied().unwrap_or_default();
    let anchors = anchors(world, cells.cell_m);
    let faces = crate::round::faces(world, &cells);
    // The near cells of the last run when its anchors and settings were these (decision 0907).
    let mut near = Near::of(cache.near.take(), &anchors, cells.cell_m, faces);
    let (want, keep) = (&near.want, &near.keep);

    let mut s = Step {
        world,
        registry,
        modules,
        dir,
        cells: &cells,
        tick,
        state: &mut state,
        cache: &mut cache,
        reader,
        spawned_now: 0,
        faces,
        touched: Vec::new(),
    };
    s.crossings();
    let leaving: Vec<(i32, i32)> = s
        .state
        .live
        .iter()
        .map(|c| (c.x, c.z))
        .filter(|c| !keep.contains(c))
        .collect();
    if !leaving.is_empty() {
        for c in &leaving {
            s.unload(*c);
        }
        let _ = settle(s.world, s.modules, &[], false);
    }
    let cancelled: Vec<(i32, i32)> = s
        .state
        .arriving
        .iter()
        .map(|c| (c.x, c.z))
        .filter(|c| !keep.contains(c))
        .collect();
    if !cancelled.is_empty() {
        for c in &cancelled {
            s.cancel(*c);
        }
        let _ = settle(s.world, s.modules, &[], false);
    }
    // Wanted cells neither live nor arriving, in (x, z) order; asking for one changes no other.
    let missing: Vec<(i32, i32)> = want.iter().copied().filter(|c| !s.is_loaded(*c)).collect();
    let lead = if first_run { 0 } else { u64::from(cells.lead) };
    for c in missing {
        s.ask(c, tick + lead);
    }
    s.arrive();
    s.go_live();
    if engine_jobs::background_work() {
        s.read_ahead(&anchors, &mut near);
    }
    let spawned_now = s.spawned_now;
    let touched = std::mem::take(&mut s.touched);
    cache.stats.most_in_a_tick = cache.stats.most_in_a_tick.max(spawned_now);
    cache.near = Some(near);
    world.insert_resource(state);
    world.insert_resource(cache);
    refresh_view(world, &cells);
    crate::far_draw::note(world, &touched, &leaving);
    crate::far_draw::frame(world);
}

/// One run of the hook: what every step borrows.
struct Step<'a> {
    world: &'a mut World,
    registry: &'a Registry,
    modules: &'a Modules,
    dir: &'a Path,
    cells: &'a WorldCells,
    tick: u64,
    state: &'a mut WorldCellState,
    cache: &'a mut CellCache,
    reader: CellReader,
    spawned_now: u32,
    /// The face grids on a round world (decision 0605).
    faces: Option<crate::round::Faces>,
    /// Cells whose kept entities changed in this run: their far stand-ins are stale.
    touched: Vec<(i32, i32)>,
}

impl Step<'_> {
    fn is_loaded(&self, c: (i32, i32)) -> bool {
        self.live_index(c).is_ok() || self.arriving_index(c).is_ok()
    }

    fn live_index(&self, c: (i32, i32)) -> std::result::Result<usize, usize> {
        self.state.live.binary_search_by(|l| (l.x, l.z).cmp(&c))
    }

    fn arriving_index(&self, c: (i32, i32)) -> std::result::Result<usize, usize> {
        self.state.arriving.binary_search_by(|l| (l.x, l.z).cmp(&c))
    }

    fn stored_index(&self, c: (i32, i32)) -> std::result::Result<usize, usize> {
        self.state.stored.binary_search_by(|l| (l.x, l.z).cmp(&c))
    }

    /// Member roots whose position is in another cell change cell, in id order; into a cell
    /// that is not loaded they go to its store, with everything under them.
    fn crossings(&mut self) {
        let cell_m = self.cells.cell_m;
        let faces = self.faces;
        let mut q = self.world.query_filtered::<(
            &SceneId,
            &InCell,
            Option<&Position>,
            Option<&Transform>,
            Option<&CellPosition>,
        ), (Without<ChildOf>, Without<CellArriving>)>();
        let mut moving: Vec<(u64, (i32, i32))> = q
            .iter(self.world)
            .filter_map(|(id, ic, p, t, c)| {
                let at = crate::place(p, t, c, cell_m)?;
                let target = match faces {
                    Some(f) => f.cell_of(at),
                    None => cell_of_f64(at[0], at[2], cell_m),
                };
                let here = (ic.x, ic.z);
                (target != here || !self.is_loaded(here)).then_some((id.0, target))
            })
            .collect();
        if moving.is_empty() {
            return;
        }
        moving.sort_unstable();
        let ids = entity_map(self.world);
        let mut gone = false;
        for (id, target) in moving {
            let mut family = vec![id];
            family.extend(engine_core::hierarchy::descendants(self.world, &[id]));
            if self.is_loaded(target) {
                for m in &family {
                    if let Some(e) = ids.get(m) {
                        self.world.entity_mut(*e).insert(InCell {
                            x: target.0,
                            z: target.1,
                        });
                    }
                }
                continue;
            }
            // Into an unloaded cell: kept in its store, and gone from the world.
            for m in &family {
                if let Some(e) = ids.get(m) {
                    self.world.entity_mut(*e).insert(InCell {
                        x: target.0,
                        z: target.1,
                    });
                }
            }
            let entities = extract(self.world, self.registry, &ids, &family);
            let at = match self.stored_index(target) {
                Ok(i) => i,
                Err(i) => {
                    self.state.stored.insert(
                        i,
                        StoredCell {
                            x: target.0,
                            z: target.1,
                            with_file: true,
                            entities: "[]".into(),
                        },
                    );
                    i
                }
            };
            let stored = &mut self.state.stored[at];
            stored.entities = append(&stored.entities, entities);
            for m in &family {
                if let Some(e) = ids.get(m) {
                    self.world.despawn(*e);
                }
            }
            self.cache.stats.moved_to_store += 1;
            self.touched.push(target);
            gone = true;
        }
        if gone {
            let _ = settle(self.world, self.modules, &[], false);
        }
    }

    /// Takes a live cell's members out; keeps them in the store when the cell changed since
    /// it went live.
    fn unload(&mut self, c: (i32, i32)) {
        let Ok(at) = self.live_index(c) else {
            return;
        };
        let live = self.state.live.remove(at);
        let ids = entity_map(self.world);
        let members = members(self.world, c);
        let entities = extract(self.world, self.registry, &ids, &members);
        let text = Value::Array(entities).to_string();
        let changed = signature(&text) != live.sig;
        if changed {
            let cell = StoredCell {
                x: c.0,
                z: c.1,
                with_file: false,
                entities: text,
            };
            match self.stored_index(c) {
                Ok(i) => self.state.stored[i] = cell,
                Err(i) => self.state.stored.insert(i, cell),
            }
            self.touched.push(c);
        }
        for m in &members {
            if let Some(e) = ids.get(m) {
                self.world.despawn(*e);
            }
        }
        self.cache.stats.left += 1;
        log(
            self.world,
            "cell_left",
            json!({ "x": c.0, "z": c.1, "count": members.len(), "stored": changed }),
        );
    }

    /// An arriving cell no longer wanted: what arrived goes (it never ran, so nothing to keep).
    fn cancel(&mut self, c: (i32, i32)) {
        let Ok(at) = self.arriving_index(c) else {
            return;
        };
        self.state.arriving.remove(at);
        self.cache.pending.remove(&c);
        let mut q = self.world.query::<(Entity, &InCell, &CellArriving)>();
        let doomed: Vec<Entity> = q
            .iter(self.world)
            .filter(|(_, ic, _)| (ic.x, ic.z) == c)
            .map(|(e, _, _)| e)
            .collect();
        for e in doomed {
            self.world.despawn(e);
        }
    }

    /// Asks for cell `c`: reads its file (waiting if the reader is not ready), sets ids aside
    /// for the file's entities, and queues them with the stored ones.
    fn ask(&mut self, c: (i32, i32), due: u64) {
        let stored = self.stored_index(c).ok().map(|i| self.state.stored[i].clone());
        let with_file = stored.as_ref().is_none_or(|s| s.with_file);
        let mut list: VecDeque<ReadyEntity> = VecDeque::new();
        let mut first = 0;
        if with_file {
            match self.file_entities(c, None) {
                Ok((f, entities)) => {
                    first = f;
                    list.extend(entities);
                }
                Err(error) => log(
                    self.world,
                    "cell_load_failed",
                    json!({ "x": c.0, "z": c.1, "error": error }),
                ),
            }
        }
        let from_file = list.len() as u32;
        if let Some(s) = &stored {
            match stored_entities(self.registry, &s.entities) {
                Ok(entities) => list.extend(entities),
                Err(error) => log(
                    self.world,
                    "cell_load_failed",
                    json!({ "x": c.0, "z": c.1, "error": error }),
                ),
            }
        }
        let arrival = ArrivingCell {
            x: c.0,
            z: c.1,
            due,
            next: 0,
            total: list.len() as u32,
            first,
            from_file,
        };
        if let Err(i) = self.arriving_index(c) {
            self.state.arriving.insert(i, arrival);
        }
        self.cache.pending.insert(c, Pending { entities: list });
    }

    /// The cell file's entities, typed, with ids from `first` on in id order. `again` is
    /// `(first, count)` for an arrival that already set its ids aside (after a restore);
    /// otherwise ids are taken now. A missing file is an empty cell.
    fn file_entities(
        &mut self,
        c: (i32, i32),
        again: Option<(u64, u32)>,
    ) -> std::result::Result<(u64, Vec<ReadyEntity>), String> {
        let path = cell_path(self.dir, self.cells, c);
        let parsed = match self.cache.ahead.take(c, &path) {
            Taken::Read { read, waited } => {
                self.cache.stats.read_ahead += 1;
                if waited {
                    self.cache.stats.ahead_waits += 1;
                }
                match (read.parsed, read.result) {
                    (Some(parsed), _) => Some(parsed?),
                    (None, ReadResult::Missing) => None,
                    (None, ReadResult::Failed(e)) => {
                        return Err(format!("cannot read {}: {e}", path.display()));
                    }
                    // The reader was not ready in the background either: wait for it here.
                    (None, _) => self.read_now(&path)?,
                }
            }
            Taken::Stale => {
                self.cache.stats.ahead_stale += 1;
                self.read_now(&path)?
            }
            Taken::None => self.read_now(&path)?,
        };
        let Some(parsed) = parsed else {
            return Ok((0, Vec::new()));
        };
        if !parsed.resources.is_empty() {
            let names: Vec<&String> = parsed.resources.keys().collect();
            log(
                self.world,
                "cell_resources_ignored",
                json!({ "x": c.0, "z": c.1, "resources": names }),
            );
        }
        let mut entities = parsed.entities;
        entities.sort_by_key(|e| e.id);
        let first = match again {
            Some((f, n)) if n as usize == entities.len() => f,
            Some((_, n)) => {
                return Err(format!(
                    "the cell file now has {} entities, not the {n} it had when it was asked for",
                    entities.len()
                ));
            }
            None if entities.is_empty() => 0,
            None => {
                let next = self.world.get_resource::<copy::SpawnIds>().map_or(0, |s| s.next);
                next.max(copy::max_scene_id(self.world) + 1)
            }
        };
        let map = copy::id_map(&entities, first);
        let mut out = Vec::with_capacity(entities.len());
        for (e, id) in entities.iter().zip(first..) {
            let comps: Vec<(String, Box<dyn Reflect>)> =
                copy::typed_components(self.registry, self.registry.game(), e, &map)
                    .map_err(|e| first_problem(&e))?
                    .into_iter()
                    .map(|(entry, v)| (entry.name.to_string(), v))
                    .collect();
            let inactive = e.components.contains_key("Inactive");
            out.push(ReadyEntity {
                id,
                name: e.name.clone(),
                comps,
                inactive,
            });
        }
        if again.is_none() && !entities.is_empty() {
            // Taken only once every value is known to be good.
            let max_live = copy::max_scene_id(self.world);
            copy::take_ids(self.world, entities.len() as u64, max_live);
        }
        Ok((first, out))
    }

    /// Cell file `path` read and parsed in this tick; `None` when there is no file.
    fn read_now(&mut self, path: &Path) -> std::result::Result<Option<scene::Scene>, String> {
        self.cache.stats.read_in_tick += 1;
        let text = match self.read_waiting(path) {
            ReadResult::Ready(t) => t,
            ReadResult::Missing => return Ok(None),
            ReadResult::NotYet => return Err("the cell file was never ready".into()),
            ReadResult::Failed(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        scene::parse(&text).map(Some).map_err(|e| first_problem(&e))
    }

    /// Starts background reads of the cells one cell side beyond each anchor's `radius` that
    /// are not loaded and have a file to read (decision 0373).
    fn read_ahead(&mut self, anchors: &[(u64, [f64; 3], crate::StreamAnchor)], near: &mut Near) {
        let (ring, order) = near.ahead(anchors, self.cells.cell_m);
        let state = &*self.state;
        let skip = |c: (i32, i32)| {
            state.live.binary_search_by(|l| (l.x, l.z).cmp(&c)).is_ok()
                || state.arriving.binary_search_by(|l| (l.x, l.z).cmp(&c)).is_ok()
                || state
                    .stored
                    .binary_search_by(|l| (l.x, l.z).cmp(&c))
                    .is_ok_and(|i| !state.stored[i].with_file)
        };
        let (dir, cells) = (self.dir, self.cells);
        let started = self
            .cache
            .ahead
            .follow(ring, order, skip, |c| cell_path(dir, cells, c), self.reader);
        self.cache.stats.ahead_started += started;
        self.cache.stats.ahead_held = self.cache.ahead.held() as u32;
    }

    fn read_waiting(&mut self, path: &Path) -> ReadResult {
        let mut waited = false;
        for _ in 0..MAX_WAIT_POLLS {
            match (self.reader.0)(path) {
                ReadResult::NotYet => {
                    if !waited {
                        self.cache.stats.waits += 1;
                        waited = true;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                other => return other,
            }
        }
        ReadResult::NotYet
    }

    /// The not yet spawned entities of an arrival, read again when the cache lost them (a
    /// restored world).
    fn pending(&mut self, a: &ArrivingCell) -> &mut Pending {
        let c = (a.x, a.z);
        if !self.cache.pending.contains_key(&c) {
            let mut list: VecDeque<ReadyEntity> = VecDeque::new();
            if a.from_file > 0 {
                match self.file_entities(c, Some((a.first, a.from_file))) {
                    Ok((_, e)) => list.extend(e),
                    Err(error) => log(
                        self.world,
                        "cell_load_failed",
                        json!({ "x": c.0, "z": c.1, "error": error }),
                    ),
                }
            }
            if let Ok(i) = self.stored_index(c) {
                let text = self.state.stored[i].entities.clone();
                if let Ok(e) = stored_entities(self.registry, &text) {
                    list.extend(e);
                }
            }
            for _ in 0..a.next {
                list.pop_front();
            }
            self.cache.pending.insert(c, Pending { entities: list });
        }
        // Present: inserted just above when missing.
        self.cache.pending.entry(c).or_insert_with(|| Pending {
            entities: VecDeque::new(),
        })
    }

    /// Spawns up to `n` entities of arrival `i`, switched off.
    fn spawn(&mut self, i: usize, n: u32) {
        let a = self.state.arriving[i].clone();
        let c = (a.x, a.z);
        let mut batch: Vec<ReadyEntity> = Vec::with_capacity(n as usize);
        {
            let p = self.pending(&a);
            for _ in 0..n {
                match p.entities.pop_front() {
                    Some(e) => batch.push(e),
                    None => break,
                }
            }
        }
        let mut ids = Vec::with_capacity(batch.len());
        for e in batch {
            let mut ent = self.world.spawn(SceneId(e.id));
            if let Some(name) = e.name {
                ent.insert(SceneName(name));
            }
            let entity = ent.id();
            for (name, value) in e.comps {
                let inserted = self
                    .registry
                    .get(&name)
                    .filter(|entry| entry.kind == Kind::Component)
                    .map(|entry| entry.insert(self.world, Some(entity), value));
                if !matches!(inserted, Some(Ok(()))) {
                    log(
                        self.world,
                        "cell_load_failed",
                        json!({ "x": c.0, "z": c.1, "error": format!("cannot insert `{name}` on {}", e.id) }),
                    );
                }
            }
            let mut ent = self.world.entity_mut(entity);
            ent.insert((
                InCell { x: c.0, z: c.1 },
                CellArriving {
                    switched_off: !e.inactive,
                },
            ));
            if !e.inactive {
                ent.insert(Inactive);
            }
            ids.push(e.id);
        }
        let count = ids.len() as u32;
        self.state.arriving[i].next += count;
        self.spawned_now += count;
        self.cache.stats.spawned += u64::from(count);
        if count > 0
            && let Err(e) = settle(self.world, self.modules, &ids, true)
        {
            log(
                self.world,
                "cell_load_failed",
                json!({ "x": c.0, "z": c.1, "error": first_problem(&e) }),
            );
        }
    }

    /// Arrivals not yet due take turns at the tick's budget, in (x, z) order.
    fn arrive(&mut self) {
        let mut budget = self.cells.per_tick.saturating_sub(self.spawned_now);
        for i in 0..self.state.arriving.len() {
            if budget == 0 {
                break;
            }
            let a = &self.state.arriving[i];
            if a.due <= self.tick || a.next >= a.total {
                continue;
            }
            let n = (a.total - a.next).min(budget);
            self.spawn(i, n);
            budget -= n;
        }
    }

    /// Arrivals that are due: the rest of their entities, then all of them switched on.
    fn go_live(&mut self) {
        let due: Vec<(i32, i32)> = self
            .state
            .arriving
            .iter()
            .filter(|a| a.due <= self.tick)
            .map(|a| (a.x, a.z))
            .collect();
        for c in due {
            let Ok(i) = self.arriving_index(c) else {
                continue;
            };
            let a = &self.state.arriving[i];
            let rest = a.total - a.next.min(a.total);
            if rest > 0 {
                let before = self.spawned_now;
                self.spawn(i, rest);
                if self.spawned_now > self.cells.per_tick && before <= self.cells.per_tick {
                    self.cache.stats.over_budget_ticks += 1;
                }
            }
            self.state.arriving.remove(i);
            self.cache.pending.remove(&c);
            // Switch on what the cell switched off.
            let mut q = self.world.query::<(Entity, &SceneId, &InCell, &CellArriving)>();
            let mut on: Vec<(u64, Entity, bool)> = q
                .iter(self.world)
                .filter(|(_, _, ic, _)| (ic.x, ic.z) == c)
                .map(|(e, id, _, a)| (id.0, e, a.switched_off))
                .collect();
            on.sort_unstable_by_key(|x| x.0);
            for (_, e, off) in &on {
                let mut ent = self.world.entity_mut(*e);
                ent.remove::<CellArriving>();
                if *off {
                    ent.remove::<Inactive>();
                }
            }
            let ids: Vec<u64> = on.iter().map(|x| x.0).collect();
            if let Err(e) = settle(self.world, self.modules, &ids, false) {
                log(
                    self.world,
                    "cell_load_failed",
                    json!({ "x": c.0, "z": c.1, "error": first_problem(&e) }),
                );
            }
            let emap = entity_map(self.world);
            let members = members(self.world, c);
            let text = Value::Array(extract(self.world, self.registry, &emap, &members)).to_string();
            let live = LiveCell {
                x: c.0,
                z: c.1,
                sig: signature(&text),
            };
            if let Err(at) = self.live_index(c) {
                self.state.live.insert(at, live);
            }
            self.cache.stats.went_live += 1;
            log(
                self.world,
                "cell_live",
                json!({ "x": c.0, "z": c.1, "count": members.len() }),
            );
        }
    }
}

pub(crate) fn first_problem(e: &engine_core::Errors) -> String {
    e.0.first()
        .map_or_else(String::new, |d| format!("{}: {}", d.code, d.message))
}

/// Scene id to ECS entity, for every scene entity.
fn entity_map(world: &mut World) -> BTreeMap<u64, Entity> {
    let mut q = world.query::<(Entity, &SceneId)>();
    q.iter(world).map(|(e, id)| (id.0, e)).collect()
}

/// The members of cell `c` and everything under them, ascending. What hangs on something that
/// is no member of `c` (a crate in the player's hands) is not among them: it goes where that
/// goes (decision 0777). Its `InCell` stays, so once let go it joins the cell it lies in.
pub(crate) fn members(world: &mut World, c: (i32, i32)) -> Vec<u64> {
    let mut q = world.query::<(&SceneId, &InCell, Option<&ChildOf>)>();
    let mut hangs = false;
    let mut ids: Vec<u64> = q
        .iter(world)
        .filter(|(_, ic, _)| (ic.x, ic.z) == c)
        .map(|(id, _, parent)| {
            hangs |= parent.is_some();
            id.0
        })
        .collect();
    if hangs {
        let carried = carried_out_of(world, c);
        ids.retain(|id| !carried.contains(id));
    }
    let under = engine_core::hierarchy::descendants(world, &ids);
    ids.extend(under);
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Entities marked as in cell `c` that hang, at the top, on something that is not.
fn carried_out_of(world: &mut World, c: (i32, i32)) -> BTreeSet<u64> {
    let mut q = world.query::<(&SceneId, Option<&ChildOf>, Option<&InCell>)>();
    let up: BTreeMap<u64, (Option<u64>, bool)> = q
        .iter(world)
        .map(|(id, p, ic)| {
            let here = ic.is_some_and(|ic| (ic.x, ic.z) == c);
            (id.0, (p.map(|p| p.parent.0), here))
        })
        .collect();
    up.iter()
        .filter(|(_, (parent, here))| *here && parent.is_some())
        .filter(|(id, _)| {
            let mut top = **id;
            // A parent that is gone ends the walk, and so does a ring of parents.
            for _ in 0..up.len() {
                match up.get(&top).and_then(|(p, _)| *p).filter(|p| up.contains_key(p)) {
                    Some(p) => top = p,
                    None => break,
                }
            }
            !up.get(&top).is_some_and(|(_, here)| *here)
        })
        .map(|(id, _)| *id)
        .collect()
}

/// The entities `ids` as compact JSON objects `{"components", "id", "name"}`, in the order
/// given, every registered component included.
fn extract(world: &World, registry: &Registry, map: &BTreeMap<u64, Entity>, ids: &[u64]) -> Vec<Value> {
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(&e) = map.get(id) else {
            continue;
        };
        let mut comps = Map::new();
        for entry in registry.of_kind(Kind::Component) {
            if entry.name == "CellArriving" {
                continue;
            }
            if let Some(v) = entry.get(world, Some(e)) {
                comps.insert(entry.name.to_string(), registry.to_json(v.as_partial_reflect()));
            }
        }
        let mut obj = Map::new();
        obj.insert("components".into(), Value::Object(comps));
        obj.insert("id".into(), json!(id));
        if let Some(n) = world.get::<SceneName>(e) {
            obj.insert("name".into(), json!(n.0));
        }
        out.push(Value::Object(obj));
    }
    out
}

/// Adds `more` to the compact JSON array `text`, kept in id order.
fn append(text: &str, more: Vec<Value>) -> String {
    let mut list: Vec<Value> = match serde_json::from_str(text) {
        Ok(Value::Array(a)) => a,
        _ => Vec::new(),
    };
    list.extend(more);
    list.sort_by_key(|v| v.get("id").and_then(Value::as_u64).unwrap_or(0));
    Value::Array(list).to_string()
}

/// 16 hex characters of the SHA-256 of `text`.
pub(crate) fn signature(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// A store's entities, typed, keeping their own ids (ids are never reused, so references
/// to and from them still hold).
fn stored_entities(registry: &Registry, text: &str) -> std::result::Result<Vec<ReadyEntity>, String> {
    let list: Vec<Value> = serde_json::from_str(text).map_err(|e| format!("stored cell: {e}"))?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let id = item
            .get("id")
            .and_then(Value::as_u64)
            .ok_or("stored cell: an entity without an id")?;
        let name = item.get("name").and_then(Value::as_str).map(str::to_owned);
        let mut comps = Vec::new();
        let mut inactive = false;
        if let Some(Value::Object(map)) = item.get("components") {
            for (n, v) in map {
                let entry = registry
                    .get(n)
                    .filter(|e| e.kind == Kind::Component)
                    .ok_or_else(|| format!("stored cell: unknown component `{n}`"))?;
                let boxed = registry
                    .from_json(entry, v)
                    .map_err(|e| format!("stored cell: `{n}` of {id}: {e}"))?;
                inactive |= n == "Inactive";
                comps.push((n.clone(), boxed));
            }
        }
        out.push(ReadyEntity {
            id,
            name,
            comps,
            inactive,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellsModule, StreamAnchor};
    use engine_core::Sim;
    use engine_core::module::Modules;
    use std::sync::Arc;

    const CELL: f32 = 100.0;

    fn write_cells(dir: &Path) {
        let folder = dir.join("cells");
        std::fs::create_dir_all(&folder).unwrap();
        for x in 0..6 {
            for z in 0..6 {
                let (px, pz) = ((x as f32 + 0.5) * CELL, (z as f32 + 0.5) * CELL);
                let text = format!(
                    r#"{{"format":"marionette.scene","version":1,"entities":[
                    {{"id":1,"name":"rock","components":{{"Position":{{"x":{px},"y":0.0,"z":{pz}}}}}}},
                    {{"id":2,"name":"tree","components":{{"Position":{{"x":{px},"y":1.0,"z":{pz}}}}}}}
                    ]}}"#
                );
                std::fs::write(folder.join(format!("{x}_{z}.cell.json")), text).unwrap();
            }
        }
    }

    fn sim(dir: &Path) -> Sim {
        let text = format!(
            r#"{{"format":"marionette.scene","version":1,
            "resources":{{"WorldCells":{{"folder":"cells","cell_m":{CELL},"bands":[100.0,300.0],"lead":3,"per_tick":1}}}},
            "entities":[{{"id":1,"name":"walker","components":{{
                "Position":{{"x":250.0,"y":0.0,"z":250.0}},
                "StreamAnchor":{{"radius":120.0,"keep":40.0}}}}}}]}}"#
        );
        let modules: Modules = Arc::new(vec![Box::new(CellsModule)]);
        Sim::with_modules(&text, None, 1, modules, dir.to_path_buf()).unwrap()
    }

    fn edit_anchor(s: &mut Sim, f: impl Fn(&mut Position, &mut StreamAnchor)) {
        let mut q = s.world.query::<(&mut Position, &mut StreamAnchor)>();
        for (mut p, mut a) in q.iter_mut(&mut s.world) {
            f(&mut p, &mut a);
        }
    }

    /// Everything the hook leaves for the next tick, as text.
    fn seen(s: &mut Sim) -> String {
        let state = format!("{:?}", s.world.get_resource::<WorldCellState>());
        let view = format!("{:?}", s.world.get_resource::<CellView>());
        let frame = format!("{:?}", s.world.get_resource::<engine_core::frame::CellFrame>());
        format!("{}\n{state}\n{view}\n{frame}", s.state_hash())
    }

    /// Makes the next hook run of `s` rebuild everything: no kept near cells, and a view
    /// built afresh from the state.
    fn forget(s: &mut Sim) {
        if let Some(mut c) = s.world.get_resource_mut::<CellCache>() {
            c.near = None;
        }
        let cells = s.world.resource::<WorldCells>().clone();
        let all = anchors(&mut s.world, cells.cell_m);
        let faces = crate::round::faces(&s.world, &cells);
        build_view(&mut s.world, &cells, &all, faces);
    }

    /// Marks the kept near cells of `s`; true when the last run kept the marked ones.
    fn mark(s: &mut Sim) -> bool {
        let mut c = s.world.resource_mut::<CellCache>();
        let Some(near) = c.near.as_mut() else {
            return false;
        };
        let kept = near.ahead.as_ref().is_some_and(|a| a.1 == [(i32::MIN, 0)]);
        near.ahead = Some((CellSet::new(), vec![(i32::MIN, 0)]));
        kept
    }

    #[test]
    fn skipping_unchanged_near_cells_gives_the_same_ticks() {
        let dir = engine_host::temp_dir("cells-near").unwrap();
        write_cells(dir.path());
        let (mut a, mut b) = (sim(dir.path()), sim(dir.path()));
        let mut kept = 0;
        let step = |a: &mut Sim, b: &mut Sim, at: &str| {
            a.step();
            b.step();
            forget(b);
            assert_eq!(
                seen(a),
                seen(b),
                "{at}, tick {}",
                a.world.resource::<SimClock>().tick
            );
            mark(a)
        };
        // Standing still while cells arrive and go live one entity a tick.
        for _ in 0..40 {
            kept += usize::from(step(&mut a, &mut b, "still"));
        }
        assert!(kept > 30, "the still ticks kept the near cells ({kept})");
        // Walking over a cell edge (x = 300) and on.
        for _ in 0..30 {
            edit_anchor(&mut a, |p, _| p.x += 4.0);
            edit_anchor(&mut b, |p, _| p.x += 4.0);
            step(&mut a, &mut b, "walking");
        }
        for _ in 0..10 {
            step(&mut a, &mut b, "still again");
        }
        // A wider reach: more cells arrive while the anchor stands.
        for s in [&mut a, &mut b] {
            edit_anchor(s, |_, r| r.radius = 220.0);
        }
        assert!(!step(&mut a, &mut b, "reach"), "a settings change rebuilds");
        for _ in 0..10 {
            step(&mut a, &mut b, "after reach");
        }
        // Other bands.
        for s in [&mut a, &mut b] {
            s.world.resource_mut::<WorldCells>().bands = vec![50.0];
        }
        for _ in 0..10 {
            step(&mut a, &mut b, "after bands");
        }
        // A load: both go back to a save taken while still, then stand and walk again.
        let snap = a.save_state();
        for _ in 0..15 {
            edit_anchor(&mut a, |p, _| p.z -= 9.0);
            edit_anchor(&mut b, |p, _| p.z -= 9.0);
            step(&mut a, &mut b, "before the load");
        }
        a.restore(&snap).unwrap();
        b.restore(&snap).unwrap();
        forget(&mut b);
        for _ in 0..20 {
            step(&mut a, &mut b, "after the load");
        }
        for _ in 0..20 {
            edit_anchor(&mut a, |p, _| p.x -= 6.0);
            edit_anchor(&mut b, |p, _| p.x -= 6.0);
            step(&mut a, &mut b, "walking after the load");
        }
    }
}

//! Scatter as state (package WLD-17, decision 0581): what differs from a scatter's computed
//! placement, so copies can be taken out, put back, planted and grown.
//!
//! - [`ScatterState`] beside a [`crate::Scatter`] holds the stage table (a model, size,
//!   collider and prefab per item and stage), the stage rules a pass applies, and, written by
//!   the module, one text row per changed scatter cell. A cell nobody touched stores nothing.
//! - A row is a copy. A computed copy's id is its grid index (below [`ADDED_BASE`]); a planted
//!   copy gets the next id from [`ADDED_BASE`] up. A copy taken out and put back elsewhere
//!   keeps its id: its grid place is listed as removed and the copy as added.
//! - Per cell the module keeps [`CellRows`]: ids removed (4 bytes each), changed computed
//!   copies (16 bytes each: id, stage, age, two numbers the game owns) and added copies (whole
//!   numbers: millimetres from the scatter's entity, a turn in 65,536ths, a size in
//!   thousandths), every list sorted by id, so one state has one text.
//! - The text is written into the component only for cells that changed, when the world is read
//!   as a scene (state hash, snapshot, save), and save parts `scatter_state` hold
//!   the changed cells in groups (decision 1003).
//!
//! Ownership: the component owns the saved text; the module's `ScatterWorld` owns one
//! [`Rows`] per scatter, parsed from that text when the scatter is first built and written
//! back by [`flush`]. Every function here borrows; nothing is shared between threads.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::Diagnostic;
use engine_core::builtin::SceneRef;
use engine_core::parts::{Part, PartFns, PartMigrate};
use engine_core::scene::Scene;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// First id of a planted copy. Ids below it are grid indexes of computed copies.
pub const ADDED_BASE: u64 = 1 << 32;
/// Most entries in [`ScatterState::stages`].
pub const MAX_STAGES: usize = 64;
/// Most entries in [`ScatterState::rules`].
pub const MAX_RULES: usize = 16;
/// Highest stage number.
pub const MAX_STAGE: u32 = 255;
/// Most rows one scatter cell may add (planted or put back), a bound on its text.
pub const MAX_ADDED_PER_CELL: usize = 65_536;

/// What a scatter's copies are at one stage, for one item. A stage without an entry draws the
/// item's own model at size 1 (stage 0 is the computed copies' stage).
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct ScatterStage {
    /// Index into `Scatter.items`.
    pub item: u32,
    /// 0 to 255.
    pub stage: u32,
    /// Model drawn at this stage; "" keeps the item's.
    pub asset: String,
    /// Size relative to the copy's own (0.3 for a seedling), above 0.
    pub scale: f32,
    /// Height of the model at size 1 in metres; 0 keeps the item's. Sizes the collider and the
    /// shape `scatter_find` tests along a ray.
    pub height_m: f32,
    /// Whether a copy at this stage keeps the item's collider (an item with
    /// `collider_radius` 0 has none at any stage).
    pub collider: bool,
    /// Prefab (named in `PrefabSet`) a copy becomes when it is taken out at this stage; "" makes
    /// a plain entity with the model.
    pub prefab: String,
}

/// A rule a stage pass applies to every row it visits: a row of `item` (-1: any) at stage
/// `from` ages by one each pass and moves to stage `to` once it has aged `after` passes.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct StageRule {
    pub item: i32,
    pub from: u32,
    pub to: u32,
    /// 1 to 65,535 passes.
    pub after: u32,
}

/// One changed scatter cell, as text. Written by the module.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct ScatterCellRows {
    pub cell: u32,
    /// Base64 of the cell's rows (see the module text); "" inside a save whose rows are in a
    /// part.
    pub rows: String,
}

/// What differs from a `Scatter`'s computed placement (package WLD-17, decision 0581). Write
/// it with empty `cells` and `next_id` 0; the module fills both.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct ScatterState {
    /// Model, size, collider and prefab per item and stage (at most 64).
    pub stages: Vec<ScatterStage>,
    /// Rules of the stage pass (at most 16), tried in order; the first that matches a row
    /// applies.
    pub rules: Vec<StageRule>,
    /// Ticks of game time one stage pass over every cell takes; 0: no pass.
    pub period: u32,
    /// Written by the module: every changed cell, by cell index.
    pub cells: Vec<ScatterCellRows>,
    /// Written by the module: the id the next planted copy gets (0 reads as [`ADDED_BASE`]).
    pub next_id: u64,
}

/// On an entity that stands for a copy taken out of a scatter (`scatter_take`): the copy is
/// not drawn while the entity exists; `scatter_put` makes it a row again where the entity
/// is. Destroying the entity removes the copy for good (a felled tree carried off).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct ScatterPiece {
    pub scatter: SceneRef,
    pub row: u64,
    pub item: u32,
    pub stage: u32,
    pub age: u32,
    pub a: i32,
    pub b: i32,
}

/// The value rule for `ScatterState`: limits of the tables (the item numbers are checked
/// against the `Scatter` when it is built).
pub fn check_state(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(s) = value.downcast_mut::<ScatterState>() else {
        return Err("a value of another type was given for `ScatterState`".to_string());
    };
    check(s)
}

pub(crate) fn check(s: &ScatterState) -> Result<(), String> {
    if s.stages.len() > MAX_STAGES || s.rules.len() > MAX_RULES {
        return Err(format!(
            "stages has {} and rules {} entries; at most {MAX_STAGES} and {MAX_RULES}",
            s.stages.len(),
            s.rules.len()
        ));
    }
    let mut seen = BTreeSet::new();
    for (i, st) in s.stages.iter().enumerate() {
        let ok = st.stage <= MAX_STAGE
            && st.scale.is_finite()
            && st.scale > 0.0
            && st.height_m.is_finite()
            && st.height_m >= 0.0;
        if !ok {
            return Err(format!(
                "stage entry {i} needs stage 0 to {MAX_STAGE}, scale above 0 and height_m 0 or more"
            ));
        }
        if !seen.insert((st.item, st.stage)) {
            return Err(format!(
                "stage entry {i} repeats item {} stage {}",
                st.item, st.stage
            ));
        }
    }
    for (i, r) in s.rules.iter().enumerate() {
        if r.item < -1 || r.from > MAX_STAGE || r.to > MAX_STAGE || r.after == 0 || r.after > 65_535 {
            return Err(format!(
                "rule {i} needs item -1 or more, from and to 0 to {MAX_STAGE}, after 1 to 65535"
            ));
        }
    }
    if s.next_id != 0 && s.next_id < ADDED_BASE {
        return Err(format!("next_id must be 0 or at least {ADDED_BASE}"));
    }
    Ok(())
}

/// A computed copy that differs from stage 0, age 0 and numbers 0. 16 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Changed {
    pub id: u32,
    pub stage: u16,
    pub age: u16,
    pub data: [i32; 2],
}

/// A planted copy, or one put back elsewhere. Whole numbers only, so a cell built after a load
/// is the same as before the save, bit for bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Added {
    pub id: u64,
    pub item: u16,
    pub stage: u16,
    pub age: u16,
    /// Millimetres from the scatter entity's position (y: the base, used where the surface
    /// answers nothing).
    pub pos_mm: [i64; 3],
    /// Turn about +Y in 65,536ths of a full turn.
    pub yaw: u16,
    /// Size in thousandths.
    pub scale_milli: u32,
    pub data: [i32; 2],
}

impl Added {
    pub fn yaw_rad(&self) -> f64 {
        f64::from(self.yaw) / 65_536.0 * std::f64::consts::TAU
    }

    pub fn scale(&self) -> f64 {
        f64::from(self.scale_milli) / 1000.0
    }
}

/// One cell's differences, every list sorted by id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CellRows {
    pub removed: Vec<u32>,
    pub changed: Vec<Changed>,
    pub added: Vec<Added>,
}

impl CellRows {
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.changed.is_empty() && self.added.is_empty()
    }

    pub fn is_removed(&self, id: u32) -> bool {
        self.removed.binary_search(&id).is_ok()
    }

    pub fn changed(&self, id: u32) -> Option<&Changed> {
        self.changed
            .binary_search_by_key(&id, |c| c.id)
            .ok()
            .and_then(|i| self.changed.get(i))
    }

    pub fn remove(&mut self, id: u32) {
        if let Err(i) = self.removed.binary_search(&id) {
            self.removed.insert(i, id);
        }
        if let Ok(i) = self.changed.binary_search_by_key(&id, |c| c.id) {
            self.changed.remove(i);
        }
    }

    /// Sets a computed copy's stage, age and numbers; a copy back at all zeros is dropped
    /// from the list (it is the computed copy again).
    pub fn set_changed(&mut self, c: Changed) {
        let zero = c.stage == 0 && c.age == 0 && c.data == [0, 0];
        match self.changed.binary_search_by_key(&c.id, |x| x.id) {
            Ok(i) if zero => {
                self.changed.remove(i);
            }
            Ok(i) => {
                if let Some(slot) = self.changed.get_mut(i) {
                    *slot = c;
                }
            }
            Err(_) if zero => {}
            Err(i) => self.changed.insert(i, c),
        }
    }

    pub fn add(&mut self, a: Added) -> Result<(), String> {
        match self.added.binary_search_by_key(&a.id, |x| x.id) {
            Ok(_) => Err(format!("row {} is already in the scatter", a.id)),
            Err(_) if self.added.len() >= MAX_ADDED_PER_CELL => Err(format!(
                "a scatter cell holds at most {MAX_ADDED_PER_CELL} planted copies"
            )),
            Err(i) => {
                self.added.insert(i, a);
                Ok(())
            }
        }
    }
}

/// One scatter's differences, by cell, and the cells changed since the last [`flush`].
#[derive(Debug, Clone, Default)]
pub(crate) struct Rows {
    pub cells: BTreeMap<u32, CellRows>,
    pub dirty: BTreeSet<u32>,
    pub next_id: u64,
    /// Ticks the stage pass ran with something to do (for tests and budgets; not state).
    pub passes: u64,
}

impl Rows {
    /// Parses the component's text. A cell whose text cannot be read is an error naming it.
    pub fn parse(s: &ScatterState) -> Result<Rows, String> {
        let mut out = Rows {
            next_id: s.next_id.max(ADDED_BASE),
            ..Rows::default()
        };
        for c in &s.cells {
            if c.rows.is_empty() {
                continue;
            }
            let rows = decode(&c.rows).ok_or(format!("cell {}: its rows cannot be read", c.cell))?;
            out.cells.insert(c.cell, rows);
        }
        Ok(out)
    }

    pub fn cell_mut(&mut self, cell: u32) -> &mut CellRows {
        self.dirty.insert(cell);
        self.cells.entry(cell).or_default()
    }

    pub fn take_id(&mut self) -> u64 {
        let id = self.next_id.max(ADDED_BASE);
        self.next_id = id + 1;
        id
    }
}

/// Writes the dirty cells' text into the component (dropping cells back to no difference) and
/// the next id. Cheap when nothing changed.
pub(crate) fn flush(rows: &mut Rows, s: &mut ScatterState) {
    // Written only once a planted copy took an id, so an untouched component keeps its 0.
    if rows.next_id > ADDED_BASE && s.next_id != rows.next_id {
        s.next_id = rows.next_id;
    }
    if rows.dirty.is_empty() {
        return;
    }
    for cell in std::mem::take(&mut rows.dirty) {
        let text = match rows.cells.get(&cell) {
            Some(r) if !r.is_empty() => encode(r),
            _ => {
                rows.cells.remove(&cell);
                String::new()
            }
        };
        match s.cells.binary_search_by_key(&cell, |c| c.cell) {
            Ok(i) if text.is_empty() => {
                s.cells.remove(i);
            }
            Ok(i) => {
                if let Some(c) = s.cells.get_mut(i) {
                    c.rows = text;
                }
            }
            Err(_) if text.is_empty() => {}
            Err(i) => s.cells.insert(i, ScatterCellRows { cell, rows: text }),
        }
    }
}

// --- Text: base64 of LEB128 numbers (zigzag for signed ones), lists delta-coded by id. ---

fn put(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzigzag(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn get(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *self.bytes.get(self.at)?;
            self.at += 1;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }

    fn small<T: TryFrom<u64>>(&mut self) -> Option<T> {
        T::try_from(self.get()?).ok()
    }

    fn signed32(&mut self) -> Option<i32> {
        i32::try_from(unzigzag(self.get()?)).ok()
    }
}

/// Format number at the start of a cell's text, so a later layout can be told apart.
const TEXT_VERSION: u64 = 1;

pub(crate) fn encode(r: &CellRows) -> String {
    let mut b = Vec::with_capacity(8 + r.removed.len() * 2 + r.changed.len() * 6 + r.added.len() * 20);
    put(&mut b, TEXT_VERSION);
    put(&mut b, r.removed.len() as u64);
    let mut last = 0u64;
    for id in &r.removed {
        put(&mut b, u64::from(*id) - last);
        last = u64::from(*id);
    }
    put(&mut b, r.changed.len() as u64);
    let mut last = 0u64;
    for c in &r.changed {
        put(&mut b, u64::from(c.id) - last);
        last = u64::from(c.id);
        put(&mut b, u64::from(c.stage));
        put(&mut b, u64::from(c.age));
        put(&mut b, zigzag(i64::from(c.data[0])));
        put(&mut b, zigzag(i64::from(c.data[1])));
    }
    put(&mut b, r.added.len() as u64);
    let mut last = 0u64;
    for a in &r.added {
        put(&mut b, a.id - last);
        last = a.id;
        put(&mut b, u64::from(a.item));
        put(&mut b, u64::from(a.stage));
        put(&mut b, u64::from(a.age));
        for p in a.pos_mm {
            put(&mut b, zigzag(p));
        }
        put(&mut b, u64::from(a.yaw));
        put(&mut b, u64::from(a.scale_milli));
        put(&mut b, zigzag(i64::from(a.data[0])));
        put(&mut b, zigzag(i64::from(a.data[1])));
    }
    base64(&b)
}

pub(crate) fn decode(text: &str) -> Option<CellRows> {
    let bytes = unbase64(text)?;
    let mut r = Reader { bytes: &bytes, at: 0 };
    if r.get()? != TEXT_VERSION {
        return None;
    }
    let mut out = CellRows::default();
    let n: usize = r.small()?;
    let mut last = 0u64;
    for _ in 0..n.min(bytes.len()) {
        last = last.checked_add(r.get()?)?;
        out.removed.push(u32::try_from(last).ok()?);
    }
    let n: usize = r.small()?;
    let mut last = 0u64;
    for _ in 0..n.min(bytes.len()) {
        last = last.checked_add(r.get()?)?;
        out.changed.push(Changed {
            id: u32::try_from(last).ok()?,
            stage: r.small()?,
            age: r.small()?,
            data: [r.signed32()?, r.signed32()?],
        });
    }
    let n: usize = r.small()?;
    let mut last = 0u64;
    for _ in 0..n.min(bytes.len()) {
        last = last.checked_add(r.get()?)?;
        out.added.push(Added {
            id: last,
            item: r.small()?,
            stage: r.small()?,
            age: r.small()?,
            pos_mm: [unzigzag(r.get()?), unzigzag(r.get()?), unzigzag(r.get()?)],
            yaw: r.small()?,
            scale_milli: r.small()?,
            data: [r.signed32()?, r.signed32()?],
        });
    }
    // Every list strictly rising, and nothing left over: one state, one text.
    let rising = out.removed.windows(2).all(|w| w[0] < w[1])
        && out.changed.windows(2).all(|w| w[0].id < w[1].id)
        && out.added.windows(2).all(|w| w[0].id < w[1].id);
    (rising && r.at == bytes.len()).then_some(out)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            let six = ((n >> (18 - 6 * i)) & 63) as usize;
            out.push(char::from(B64[six]));
        }
    }
    out
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = B64.iter().position(|x| *x == c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// --- Save parts (SHP-10): changed cells in groups, key `<entity>_g<group>` (decision 1003). ---

/// Neighbouring cell indexes that share a group, and the most groups one scatter writes. A
/// part is a file flushed by itself, so a part per cell made a save of a few thousand cells
/// take seconds. Fixed numbers, so a cell stays in its group and unchanged groups are not
/// written again.
const GROUP_CELLS: u64 = 32;
const GROUPS: u64 = 64;

/// The scatter state's part functions (decision 0581): a save after a change writes only
/// the groups that hold a changed cell.
pub const PARTS: PartFns = PartFns {
    name: "scatter_state",
    split,
    join,
};

fn cell_lists(scene: &mut Scene) -> impl Iterator<Item = (u64, &mut Vec<Value>)> {
    scene.entities.iter_mut().filter_map(|e| {
        let list = e
            .components
            .get_mut("ScatterState")?
            .get_mut("cells")?
            .as_array_mut()?;
        Some((e.id, list))
    })
}

fn cell_index(cell: &Value) -> Option<u64> {
    cell.get("cell")?.as_u64()
}

/// Moves each cell's text into its group's part, one line `<cell> <rows>` per cell, leaving
/// the cell with empty rows. A cell whose rows are already empty is skipped.
fn split(scene: &mut Scene, out: &mut Vec<Part>) {
    for (id, list) in cell_lists(scene) {
        // Owns each group's text until it moves into its part.
        let mut groups: BTreeMap<u64, String> = BTreeMap::new();
        for cell in list.iter_mut() {
            let Some(index) = cell_index(cell) else {
                continue;
            };
            let Some(Value::String(text)) = cell.get_mut("rows") else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            let group = groups.entry(index / GROUP_CELLS % GROUPS).or_default();
            group.push_str(&index.to_string());
            group.push(' ');
            group.push_str(text);
            group.push('\n');
            text.clear();
        }
        out.extend(groups.into_iter().map(|(g, text)| Part {
            key: format!("{id}_g{g}"),
            version: 0,
            bytes: text.into_bytes(),
        }));
    }
}

fn part_error(key: &str, why: &str) -> engine_core::Errors {
    Diagnostic::error(crate::codes::STATE, format!("scatter state part `{key}` {why}")).into()
}

/// Puts each part's text back into its cells; the text is the same at every save version.
/// Reads both a group's part and the one-cell part `<entity>_<cell>` of older saves.
fn join(scene: &mut Scene, parts: Vec<Part>, _migrate: &PartMigrate) -> engine_core::Result<()> {
    // (entity, cell) to its rows and the key of the part that held them (for errors).
    let mut rows: BTreeMap<(u64, u64), (String, String)> = BTreeMap::new();
    for part in parts {
        let text = String::from_utf8(part.bytes).map_err(|_| part_error(&part.key, "is not UTF-8"))?;
        let Some((id, rest)) = part.key.split_once('_') else {
            return Err(part_error(&part.key, "has no entity in its key"));
        };
        let id: u64 = id
            .parse()
            .map_err(|_| part_error(&part.key, "has no entity in its key"))?;
        if rest.starts_with('g') {
            for line in text.lines() {
                let entry = line
                    .split_once(' ')
                    .and_then(|(cell, rows)| Some((cell.parse().ok()?, rows)));
                let Some((cell, cell_rows)) = entry else {
                    return Err(part_error(&part.key, "has a line that is not a cell's rows"));
                };
                // Both strings are owned by the map until they move into the scene.
                rows.insert((id, cell), (cell_rows.to_string(), part.key.clone()));
            }
        } else {
            let cell = rest
                .parse()
                .map_err(|_| part_error(&part.key, "has no cell in its key"))?;
            rows.insert((id, cell), (text, part.key));
        }
    }
    for (id, list) in cell_lists(scene) {
        for cell in list.iter_mut() {
            let Some(index) = cell_index(cell) else {
                continue;
            };
            let Some((text, _)) = rows.remove(&(id, index)) else {
                continue;
            };
            if let Some(obj) = cell.as_object_mut() {
                obj.insert("rows".into(), Value::String(text));
            }
        }
    }
    if let Some((_, key)) = rows.values().next() {
        return Err(part_error(key, "names no cell of a ScatterState in the save"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_reads_back_as_written_and_one_state_has_one_text() {
        let mut r = CellRows::default();
        r.remove(40);
        r.remove(7);
        r.set_changed(Changed {
            id: 9,
            stage: 2,
            age: 3,
            data: [-5, 70_000],
        });
        r.set_changed(Changed {
            id: 12,
            stage: 0,
            age: 0,
            data: [0, 0],
        });
        r.add(Added {
            id: ADDED_BASE + 3,
            item: 1,
            stage: 1,
            age: 0,
            pos_mm: [-12_345, 600, 88_000],
            yaw: 40_000,
            scale_milli: 1250,
            data: [1, -1],
        })
        .unwrap();
        r.add(Added {
            id: 41,
            ..Added::default()
        })
        .unwrap();
        assert_eq!(r.removed, vec![7, 40]);
        assert_eq!(r.changed.len(), 1, "an all-zero change is the computed copy");
        assert_eq!(r.added[0].id, 41, "sorted by id");
        let text = encode(&r);
        let back = decode(&text).unwrap();
        assert_eq!(back, r);
        assert_eq!(encode(&back), text);
        assert!(decode("").is_none());
        assert!(decode(&format!("{text}A")).is_none(), "bytes left over");
        assert!(
            r.add(Added {
                id: 41,
                ..Added::default()
            })
            .is_err()
        );
    }

    #[test]
    fn a_changed_copy_takes_16_bytes() {
        assert_eq!(std::mem::size_of::<Changed>(), 16);
    }
}

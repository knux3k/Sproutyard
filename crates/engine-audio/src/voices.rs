//! Many sources (decisions 0506 and 0507, roadmap AUD-8): only what is heard is played.
//!
//! The player ranks its voices every frame by how loud they are at the listener; the loudest
//! up to the voice limit are real kira voices and the rest keep time silently (see
//! `player.rs`). This file holds the pieces that do not need kira: the ranking, the silent
//! clock, and [`SoundField`], one emitter that stands for many sources from counts per cell.
//!
//! Ownership: [`Ranker`] owns two scratch buffers the player keeps between frames, so ranking
//! thousands of voices allocates nothing once they have grown. Everything else is plain values
//! passed by reference.

use crate::{Ear, Heard, SoundSpatial, hear};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// A real voice counts this much louder in the ranking, so two sounds at about the same level
/// do not trade places every frame.
pub(crate) const STAY_REAL: f32 = 1.1;
/// A silent voice heard below this share of the quietest real voice is far: it is heard again
/// only every [`FAR_EVERY`] frames.
pub(crate) const FAR_SHARE: f32 = 0.25;
/// Frames between hearing a far silent voice again.
pub(crate) const FAR_EVERY: u64 = 4;

/// One voice as the ranking sees it.
#[derive(Clone, Copy)]
pub(crate) struct Candidate {
    /// Gain at the listener times its bus gain.
    pub loudness: f32,
    /// Start order: on a tie the newer voice wins, as the old steal order did.
    pub born: u64,
    pub real: bool,
}

/// Picks the voices that are real this frame.
#[derive(Default)]
pub(crate) struct Ranker {
    order: Vec<(f32, u64, usize)>,
    /// One entry per candidate: ranked in.
    pub ranked_in: Vec<bool>,
    /// Loudness of the quietest voice ranked in (0 while every voice fits).
    pub threshold: f32,
}

impl Ranker {
    /// Ranks `candidates` (in voice order) and keeps the loudest `total`. A partial sort: the
    /// cost grows with the number of voices, not with its logarithm.
    pub(crate) fn rank(&mut self, candidates: impl ExactSizeIterator<Item = Candidate>, total: usize) {
        let n = candidates.len();
        let total = total.max(1);
        self.ranked_in.clear();
        self.threshold = 0.0;
        if n <= total {
            self.ranked_in.resize(n, true);
            return;
        }
        self.order.clear();
        self.order.extend(candidates.enumerate().map(|(i, c)| {
            let stay = if c.real { STAY_REAL } else { 1.0 };
            (c.loudness * stay, c.born, i)
        }));
        // Loudest first; on equal loudness the newest first. Start orders are unique, so the
        // order is total and the result does not depend on the sort's own choices.
        self.order
            .select_nth_unstable_by(total - 1, |a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
        self.ranked_in.resize(n, false);
        let mut quietest = f32::INFINITY;
        for &(loudness, _, i) in &self.order[..total] {
            self.ranked_in[i] = true;
            quietest = quietest.min(loudness);
        }
        self.threshold = quietest;
    }
}

/// Moves a silent voice's clock on by `dt` seconds at playback `rate`. Returns the new
/// position, or `None` when a one-shot has ended. A loop wraps at its `length`.
pub(crate) fn advance(at: f64, rate: f32, dt: f32, length: f64, looping: bool) -> Option<f64> {
    let next = at + f64::from(rate) * f64::from(dt.max(0.0));
    if next < length {
        return Some(next);
    }
    if looping && length > 0.0 {
        return Some(next % length);
    }
    None
}

/// Counts per cell that `SoundField`s read (decision 0507). A crowd module, a weather field
/// or the game writes them; they are scene data like any other (hashed, saved). Absent, every
/// field counts zero and is silent.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SoundCounts {
    pub layers: Vec<CountLayer>,
}

/// One named grid of counts on the ground plane (X and Z).
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct CountLayer {
    pub name: String,
    /// Side of a square cell in metres. Cell (x, z) covers `x * cell .. (x + 1) * cell`.
    pub cell: f32,
    /// Cells with a count; cells not listed count zero.
    pub cells: Vec<CountCell>,
}

/// A count in one cell.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CountCell {
    pub x: i32,
    pub z: i32,
    pub count: u32,
}

impl SoundCounts {
    /// The layer called `name`.
    pub fn layer(&self, name: &str) -> Option<&CountLayer> {
        self.layers.iter().find(|l| l.name == name)
    }

    /// Sets the count of cell (x, z) in layer `name`, adding the layer (with cells of `cell`
    /// metres) or the cell when missing. A count of zero removes the cell.
    pub fn set(&mut self, name: &str, cell: f32, x: i32, z: i32, count: u32) {
        let i = match self.layers.iter().position(|l| l.name == name) {
            Some(i) => i,
            None => {
                self.layers.push(CountLayer {
                    name: name.to_string(),
                    cell,
                    cells: Vec::new(),
                });
                self.layers.len() - 1
            }
        };
        let layer = &mut self.layers[i];
        match layer.cells.iter().position(|c| c.x == x && c.z == z) {
            Some(j) if count == 0 => {
                layer.cells.remove(j);
            }
            Some(j) => layer.cells[j].count = count,
            None if count == 0 => {}
            None => layer.cells.push(CountCell { x, z, count }),
        }
    }
}

/// One emitter that stands for many sources (decision 0507): a crowd, rain on a roof, a
/// forest. It loops `sound`; its level follows the sum of the counts of layer `count_from`
/// in the cells whose centre lies within `radius` of the entity (X and Z). Inside the radius
/// the sound is all round the listener; outside, it comes from the nearest edge. Add
/// `SoundSpatial` for its distance curve and `SoundBus` for its bus.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct SoundField {
    /// A file, `builtin:` or `bank:` sound, played as a loop.
    pub sound: String,
    /// The `SoundCounts` layer it sums.
    pub count_from: String,
    /// Metres round the entity.
    pub radius: f32,
    /// Gain at `full` and above.
    pub volume: f32,
    /// The count that plays at `volume`. Fewer play quieter by the square root of the share,
    /// as many unrelated sources add up in power, not in amplitude.
    pub full: u32,
}

/// The count a field at `position` stands for now.
pub fn field_count(counts: Option<&SoundCounts>, field: &SoundField, position: [f32; 3]) -> u32 {
    let Some(layer) = counts.and_then(|c| c.layer(&field.count_from)) else {
        return 0;
    };
    let cell = layer.cell.max(1e-3);
    let r2 = field.radius.max(0.0) * field.radius.max(0.0);
    layer
        .cells
        .iter()
        .filter(|c| {
            let dx = (c.x as f32 + 0.5) * cell - position[0];
            let dz = (c.z as f32 + 0.5) * cell - position[2];
            dx * dx + dz * dz <= r2
        })
        .fold(0u32, |sum, c| sum.saturating_add(c.count))
}

/// How a field at `position` standing for `count` sources sounds to `ear`.
pub fn field_heard(
    ear: Option<&Ear>,
    field: &SoundField,
    count: u32,
    position: [f32; 3],
    spatial: Option<&SoundSpatial>,
) -> Heard {
    let full = field.full.max(1);
    let share = count.min(full) as f32 / full as f32;
    let level = field.volume.max(0.0) * share.sqrt();
    // Heard from the nearest point of its round area: at the ear while inside.
    let from = match ear {
        Some(e) => {
            let d = [
                position[0] - e.position[0],
                position[1] - e.position[1],
                position[2] - e.position[2],
            ];
            let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let edge = (dist - field.radius.max(0.0)).max(0.0);
            if dist > 1e-6 {
                let k = edge / dist;
                [
                    e.position[0] + d[0] * k,
                    e.position[1] + d[1] * k,
                    e.position[2] + d[2] * k,
                ]
            } else {
                e.position
            }
        }
        None => position,
    };
    hear(ear, from, [0.0; 3], level, spatial)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(loudness: f32, born: u64, real: bool) -> Candidate {
        Candidate { loudness, born, real }
    }

    #[test]
    fn the_loudest_are_ranked_in_and_ties_go_to_the_newest() {
        let mut r = Ranker::default();
        let all = [
            c(0.1, 1, false),
            c(0.5, 2, false),
            c(0.5, 3, false),
            c(0.9, 4, false),
        ];
        r.rank(all.iter().copied(), 2);
        assert_eq!(r.ranked_in, [false, false, true, true]);
        assert_eq!(r.threshold, 0.5);
        r.rank(all.iter().copied(), 8);
        assert_eq!(r.ranked_in, [true; 4]);
        assert_eq!(r.threshold, 0.0);
    }

    #[test]
    fn a_real_voice_keeps_its_place_against_a_slightly_louder_one() {
        let mut r = Ranker::default();
        r.rank([c(0.50, 1, true), c(0.52, 2, false)].into_iter(), 1);
        assert_eq!(r.ranked_in, [true, false]);
        r.rank([c(0.50, 1, true), c(0.60, 2, false)].into_iter(), 1);
        assert_eq!(r.ranked_in, [false, true]);
    }

    #[test]
    fn the_silent_clock_wraps_loops_and_ends_one_shots() {
        assert_eq!(advance(0.25, 1.0, 0.5, 1.0, false), Some(0.75));
        assert_eq!(advance(0.75, 1.0, 0.5, 1.0, true), Some(0.25));
        assert_eq!(advance(0.75, 1.0, 0.5, 1.0, false), None);
        assert_eq!(advance(0.0, 2.0, 0.25, 1.0, false), Some(0.5));
    }

    #[test]
    fn a_field_sums_the_cells_in_its_radius_and_sounds_from_its_edge() {
        let mut counts = SoundCounts::default();
        for x in -10..10 {
            counts.set("people", 2.0, x, 0, 10);
        }
        counts.set("people", 2.0, 1, 0, 0);
        assert_eq!(counts.layer("people").map(|l| l.cells.len()), Some(19));
        let field = SoundField {
            sound: "builtin:music_pad".into(),
            count_from: "people".into(),
            radius: 5.0,
            volume: 1.0,
            full: 100,
        };
        // Centres at x = -5, -3, -1, 1, 3, 5 (z = 1) are within 5 m of (0, 0, 1): 6 cells,
        // one of them emptied.
        let n = field_count(Some(&counts), &field, [0.0, 0.0, 1.0]);
        assert_eq!(n, 50);
        assert_eq!(field_count(None, &field, [0.0; 3]), 0);
        let ear = Ear {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            volume: 1.0,
            scale: 1.0,
        };
        // Inside: all round (no pan), level by the square root of the share.
        let inside = field_heard(Some(&ear), &field, 25, [3.0, 0.0, 0.0], None);
        assert_eq!((inside.gain, inside.pan), (0.5, 0.0));
        // Outside, 10 m to the right with a 5 m radius: heard from 5 m away, on the right.
        let outside = field_heard(Some(&ear), &field, 100, [10.0, 0.0, 0.0], None);
        assert!((outside.gain - 1.0 / 6.0).abs() < 1e-6, "{outside:?}");
        assert_eq!(outside.pan, 1.0);
        // More than `full` is no louder.
        assert_eq!(field_heard(None, &field, 1_000, [0.0; 3], None).gain, 1.0);
    }
}

//! Profiles as data (TLS-3, decisions 0633 and 0634): wall time per system, per stage and per
//! tick in a bounded ring, slow ticks kept as hitches, and a trace file for people.
//!
//! Off unless asked for ([`crate::Sim::profile_start`]). Every system of a [`crate::Sim`]'s
//! schedule carries one extra run condition that always answers `true`; while profiling is off
//! it reads one atomic flag and returns. While it is on, the condition stamps the time: the gap
//! between two stamps in run order is the system that ran between them, because a single-threaded
//! schedule evaluates a system's conditions right before running it. Nothing here is read by
//! the simulation, written to the world or hashed.
//!
//! Ownership: the [`Profiler`] (ring, names, hitches) is owned by the `Sim` as
//! `Option<Box<Profiler>>`; the conditions share a [`ProfileMarks`] (one time stamp per
//! system) through an `Arc` because bevy keeps each condition as its own boxed system. A new
//! schedule gets new marks.

use engine_host::time::Instant;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Stage index of work done by the `Sim` itself after the schedule (scene change, compose,
/// world cells, tracker clean-up).
pub const STAGE_AFTER: u8 = 6;
/// Stage index of a system in none of the six stages.
pub const STAGE_NONE: u8 = 7;
/// Names of the stage indexes, in tick order.
pub const STAGE_NAMES: [&str; 8] = [
    "input", "script", "logic", "physics", "effects", "end", "after", "other",
];
/// Name of the pseudo-system that holds the `Sim`'s own work after the schedule.
pub const AFTER_NAME: &str = "sim::after_schedule";

/// Ticks a ring holds unless the session asks for another size.
pub const RING_DEFAULT: u32 = 600;
/// Most ticks a ring may hold: 3,600 ticks of 200 systems is under 3 MB.
pub const RING_MAX: u32 = 3_600;
/// Hitches kept, newest last.
pub const HITCH_KEEP: usize = 32;
/// Frame times kept for the overlay graph and the trace.
pub const FRAME_KEEP: usize = 240;
/// Largest trace file, in bytes: the newest ticks that fit are written.
pub const TRACE_MAX_BYTES: usize = 8 << 20;

/// What a session asks for when it turns profiling on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfileSettings {
    /// Ticks kept (1 to [`RING_MAX`]).
    pub ring: u32,
    /// A tick or frame longer than `hitch_multiple` times its budget is kept as a hitch.
    pub hitch_multiple: f64,
    /// Tick budget in milliseconds; `None` takes the tick length (`FixedStep`).
    pub tick_budget_ms: Option<f64>,
    /// Frame budget in milliseconds (windows only).
    pub frame_budget_ms: f64,
}

impl Default for ProfileSettings {
    fn default() -> Self {
        Self {
            ring: RING_DEFAULT,
            hitch_multiple: 2.0,
            tick_budget_ms: None,
            frame_budget_ms: 1000.0 / 60.0,
        }
    }
}

/// Time stamps shared by the run conditions of one schedule: one per system, written by its
/// condition right before it runs. Atomics, because conditions must be read-only systems
/// (they cannot hold `ResMut`); they are written and read on the one thread that runs the
/// schedule, so `Relaxed` is enough. A tick's system times are the differences between
/// stamps in run order, worked out once per tick by [`Profiler`].
pub struct ProfileMarks {
    on: AtomicBool,
    base: Instant,
    /// Nanoseconds since `base`, by system index.
    stamps: Box<[AtomicU64]>,
}

impl ProfileMarks {
    /// Marks for `systems` systems (the last is the `Sim`'s own work after the schedule).
    pub fn new(systems: usize) -> Self {
        Self {
            on: AtomicBool::new(false),
            base: Instant::now(),
            stamps: (0..systems).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    /// The run condition for system `index`: always `true`, one atomic load while off.
    pub fn condition(marks: &Arc<Self>, index: u32) -> impl FnMut() -> bool + Send + Sync + 'static {
        // Each condition is its own boxed system, so each holds a reference count.
        let marks = Arc::clone(marks);
        move || {
            if marks.on.load(Ordering::Relaxed) {
                marks.mark(index);
            }
            true
        }
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    fn set_on(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
    }

    fn now_ns(&self) -> u64 {
        self.base.elapsed().as_nanos() as u64
    }

    /// System `index` is about to run.
    pub fn mark(&self, index: u32) {
        if let Some(s) = self.stamps.get(index as usize) {
            s.store(self.now_ns(), Ordering::Relaxed);
        }
    }

    fn stamp(&self, index: u32) -> u64 {
        self.stamps
            .get(index as usize)
            .map_or(0, |s| s.load(Ordering::Relaxed))
    }
}

/// What the profiler needs to know about a built schedule's systems, by condition number.
pub struct SystemTable {
    pub names: Vec<String>,
    pub stages: Vec<u8>,
    /// Condition numbers in run order.
    pub order: Vec<u32>,
}

/// One tick in the ring.
#[derive(Debug, Clone, Default)]
pub struct TickRow {
    pub tick: u64,
    /// Start, in microseconds since profiling started.
    pub start_us: u64,
    pub total_ns: u64,
    /// Heap allocations made during the tick (0 when the binary does not count them).
    pub allocs: u64,
    /// Nanoseconds per system, by system index.
    pub ns: Vec<u32>,
}

/// Was a tick or a frame slow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitchKind {
    Tick,
    Frame,
}

/// A tick or frame past `hitch_multiple` times its budget, with what was slow in it.
#[derive(Debug, Clone)]
pub struct Hitch {
    pub kind: HitchKind,
    /// The tick (for a frame: the last tick it ran).
    pub tick: u64,
    pub ms: f64,
    pub budget_ms: f64,
    /// Milliseconds per stage (index as [`STAGE_NAMES`]); zero for frames.
    pub stages_ms: [f64; 8],
    /// The slowest systems, at most three: (name index, ms). Empty for frames.
    pub top: Vec<(u32, f64)>,
}

/// One frame of a window.
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameRow {
    pub start_us: u64,
    pub ms: f64,
    pub draw_calls: u32,
    pub ticks: u32,
}

/// The recorded profile of a `Sim`. See the module docs.
pub struct Profiler {
    settings: ProfileSettings,
    started: Instant,
    /// System names by index; the last one is [`AFTER_NAME`]. Empty until the first tick
    /// after a schedule was built (names come from the built schedule).
    names: Vec<String>,
    stages: Vec<u8>,
    /// Run order of the systems by index.
    order: Vec<u32>,
    /// The schedule was built again since the names were read.
    want_names: bool,
    /// Every row is made when the names are read, so recording allocates nothing per tick.
    ring: Vec<TickRow>,
    /// Rows written so far (at most the ring's length), and the next slot to write.
    filled: usize,
    next: usize,
    hitches: VecDeque<Hitch>,
    frames: VecDeque<FrameRow>,
    tick_budget_ms: f64,
    /// Start of the tick being recorded, on the marks' clock.
    tick_start_ns: u64,
    allocs_start: u64,
    on: bool,
}

impl Profiler {
    pub(crate) fn new(settings: ProfileSettings, dt_ms: f64) -> Self {
        let ring = settings.ring.clamp(1, RING_MAX);
        let now = Instant::now();
        Self {
            settings: ProfileSettings { ring, ..settings },
            started: now,
            names: Vec::new(),
            stages: Vec::new(),
            order: Vec::new(),
            want_names: true,
            ring: Vec::new(),
            filled: 0,
            next: 0,
            hitches: VecDeque::with_capacity(HITCH_KEEP),
            frames: VecDeque::with_capacity(FRAME_KEEP),
            tick_budget_ms: settings.tick_budget_ms.unwrap_or(dt_ms),
            tick_start_ns: 0,
            allocs_start: 0,
            on: true,
        }
    }

    pub fn settings(&self) -> ProfileSettings {
        self.settings
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn tick_budget_ms(&self) -> f64 {
        self.tick_budget_ms
    }

    /// System names by index (the last is [`AFTER_NAME`]).
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Stage index per system (see [`STAGE_NAMES`]).
    pub fn stages(&self) -> &[u8] {
        &self.stages
    }

    /// Ticks held, oldest first.
    pub fn rows(&self) -> impl Iterator<Item = &TickRow> {
        let (new, old) = self.ring.split_at(self.next.min(self.ring.len()));
        // Before the ring is full the rows after `next` are unwritten.
        let old = if self.filled < self.ring.len() {
            &old[..0]
        } else {
            old
        };
        old.iter().chain(new)
    }

    pub fn hitches(&self) -> impl Iterator<Item = &Hitch> {
        self.hitches.iter()
    }

    /// Frames held, oldest first.
    pub fn frames(&self) -> impl Iterator<Item = &FrameRow> {
        self.frames.iter()
    }

    /// The newest tick held.
    pub fn last(&self) -> Option<&TickRow> {
        if self.filled == 0 {
            return None;
        }
        let i = if self.next == 0 {
            self.ring.len() - 1
        } else {
            self.next - 1
        };
        self.ring.get(i)
    }

    /// The schedule was built again: names are read again after the next tick, and the ring
    /// starts over when they differ.
    pub(crate) fn schedule_rebuilt(&mut self) {
        self.want_names = true;
    }

    pub(crate) fn set_on(&mut self, on: bool) {
        self.on = on;
    }

    pub(crate) fn begin(&mut self, marks: &ProfileMarks) {
        self.allocs_start = engine_host::alloc::stats().total_allocs;
        self.tick_start_ns = marks.now_ns();
    }

    /// Ends a tick: `names` gives the schedule's system names and stages when they are not
    /// read yet (they need a built schedule, so only after a tick).
    pub(crate) fn end(&mut self, marks: &ProfileMarks, tick: u64, names: impl FnOnce() -> SystemTable) {
        let allocs = engine_host::alloc::stats()
            .total_allocs
            .saturating_sub(self.allocs_start);
        // Read the clock first: building the name table and the ring on the first recorded
        // tick is the profiler's own cost, not the Sim's work after the schedule.
        let end_ns = marks.now_ns();
        if self.want_names {
            self.want_names = false;
            let mut table = names();
            let after = table.names.len() as u32;
            table.names.push(AFTER_NAME.to_string());
            table.stages.push(STAGE_AFTER);
            table.order.push(after);
            if table.names != self.names {
                let row = TickRow {
                    ns: vec![0; table.names.len()],
                    ..TickRow::default()
                };
                self.ring = vec![row; self.settings.ring as usize];
                self.filled = 0;
                self.next = 0;
                self.hitches.clear();
                self.names = table.names;
                self.stages = table.stages;
            }
            self.order = table.order;
        }
        // The marks' clock started with the schedule; the trace counts from `started`.
        let marks_from = marks.base.saturating_duration_since(self.started).as_nanos() as u64;
        let start_us = (marks_from + self.tick_start_ns) / 1000;
        let (slot, len) = (self.next, self.ring.len());
        self.next = (slot + 1) % len.max(1);
        self.filled = (self.filled + 1).min(len);
        let Some(row) = self.ring.get_mut(slot) else {
            return;
        };
        // Each system ran from its stamp to the next system's stamp in run order.
        row.ns.fill(0);
        for (k, i) in self.order.iter().enumerate() {
            let start = marks.stamp(*i);
            let next = self.order.get(k + 1).map_or(end_ns, |n| marks.stamp(*n));
            if start >= self.tick_start_ns
                && let Some(slot) = row.ns.get_mut(*i as usize)
            {
                *slot = u32::try_from(next.saturating_sub(start)).unwrap_or(u32::MAX);
            }
        }
        row.tick = tick;
        row.start_us = start_us;
        row.total_ns = end_ns.saturating_sub(self.tick_start_ns);
        row.allocs = allocs;
        let ms = row.total_ns as f64 / 1e6;
        let budget = self.tick_budget_ms;
        if budget > 0.0 && ms > budget * self.settings.hitch_multiple {
            let hitch = Hitch {
                kind: HitchKind::Tick,
                tick,
                ms,
                budget_ms: budget,
                stages_ms: stage_ms(&row.ns, &self.stages),
                top: top_of(&row.ns, 3),
            };
            self.push_hitch(hitch);
        }
    }

    /// A window drew a frame of `ms` milliseconds that ran `ticks` ticks.
    pub fn frame(&mut self, ms: f64, draw_calls: u32, ticks: u32, last_tick: u64) {
        let start_us = self.started.elapsed().as_micros() as u64;
        if self.frames.len() == FRAME_KEEP {
            self.frames.pop_front();
        }
        self.frames.push_back(FrameRow {
            start_us: start_us.saturating_sub((ms * 1000.0) as u64),
            ms,
            draw_calls,
            ticks,
        });
        let budget = self.settings.frame_budget_ms;
        if budget > 0.0 && ms > budget * self.settings.hitch_multiple {
            self.push_hitch(Hitch {
                kind: HitchKind::Frame,
                tick: last_tick,
                ms,
                budget_ms: budget,
                stages_ms: [0.0; 8],
                top: Vec::new(),
            });
        }
    }

    fn push_hitch(&mut self, hitch: Hitch) {
        if self.hitches.len() == HITCH_KEEP {
            self.hitches.pop_front();
        }
        self.hitches.push_back(hitch);
    }

    /// What the ticks `from..=to` (all held ticks when `None`) cost: see [`ProfileReport`].
    pub fn report(&self, from: Option<u64>, to: Option<u64>, top: usize, worst: usize) -> ProfileReport {
        let lo = from.unwrap_or(0);
        let hi = to.unwrap_or(u64::MAX);
        let width = self.names.len();
        let mut sums = vec![0u64; width];
        let mut maxes = vec![0u32; width];
        let mut report = ProfileReport {
            tick_budget_ms: self.tick_budget_ms,
            ..ProfileReport::default()
        };
        let mut total_ns = 0u64;
        let mut allocs = 0u64;
        // (total ns, tick, ring index) of the slowest ticks.
        let mut slowest: Vec<(u64, u64, usize)> = Vec::new();
        for (i, row) in self.rows().enumerate() {
            if row.tick < lo || row.tick > hi {
                continue;
            }
            if report.ticks == 0 {
                report.from_tick = row.tick;
            }
            report.to_tick = row.tick;
            report.ticks += 1;
            total_ns += row.total_ns;
            report.tick_ms_max = report.tick_ms_max.max(row.total_ns as f64 / 1e6);
            allocs += row.allocs;
            report.allocs_max = report.allocs_max.max(row.allocs);
            for ((s, m), n) in sums.iter_mut().zip(maxes.iter_mut()).zip(&row.ns) {
                *s += u64::from(*n);
                *m = (*m).max(*n);
            }
            slowest.push((row.total_ns, row.tick, i));
        }
        if report.ticks == 0 {
            return report;
        }
        let n = report.ticks as f64;
        report.tick_ms_avg = total_ns as f64 / 1e6 / n;
        report.allocs_avg = allocs as f64 / n;
        let measured: u64 = sums.iter().sum::<u64>().max(1);
        for (stage, slot) in report.stages_ms.iter_mut().enumerate() {
            let ns: u64 = sums
                .iter()
                .zip(&self.stages)
                .filter(|(_, s)| usize::from(**s) == stage)
                .map(|(n, _)| *n)
                .sum();
            *slot = ns as f64 / 1e6 / n;
            report.stage_share[stage] = ns as f64 / measured as f64;
        }
        let mut by_cost: Vec<usize> = (0..width).filter(|i| sums[*i] > 0).collect();
        // Costliest first; the index keeps equal costs in a fixed order.
        by_cost.sort_by(|a, b| sums[*b].cmp(&sums[*a]).then(a.cmp(b)));
        report.top_systems = by_cost
            .into_iter()
            .take(top)
            .map(|i| SystemCost {
                index: i as u32,
                stage: self.stages.get(i).copied().unwrap_or(STAGE_NONE),
                ms_avg: sums[i] as f64 / 1e6 / n,
                ms_max: f64::from(maxes[i]) / 1e6,
                share: sums[i] as f64 / measured as f64,
            })
            .collect();
        slowest.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let rows: Vec<&TickRow> = self.rows().collect();
        report.worst_ticks = slowest
            .into_iter()
            .take(worst)
            .filter_map(|(ns, tick, i)| {
                let row = rows.get(i)?;
                Some(WorstTick {
                    tick,
                    ms: ns as f64 / 1e6,
                    allocs: row.allocs,
                    top: top_of(&row.ns, 3),
                })
            })
            .collect();
        report
    }

    /// The held ticks (and frames) as a trace-event JSON file (`chrome://tracing`, Perfetto):
    /// one complete event per tick and per system that took at least a microsecond, in run
    /// order. The newest ticks that fit in [`TRACE_MAX_BYTES`] are written.
    pub fn trace_json(&self) -> String {
        let order = &self.order;
        let names: Vec<String> = self.names.iter().map(|n| json_string(n)).collect();
        let rows: Vec<&TickRow> = self.rows().collect();
        let mut chunks: Vec<String> = Vec::new();
        let mut bytes = 0usize;
        for row in rows.iter().rev() {
            let mut s = format!(
                r#"{{"name":"tick {}","cat":"tick","ph":"X","pid":1,"tid":1,"ts":{},"dur":{:.3}}}"#,
                row.tick,
                row.start_us,
                row.total_ns as f64 / 1e3
            );
            let mut at_ns = row.start_us * 1000;
            for i in order {
                let ns = u64::from(row.ns.get(*i as usize).copied().unwrap_or(0));
                if ns >= 1000 {
                    let stage = self.stages.get(*i as usize).copied().unwrap_or(STAGE_NONE);
                    s.push_str(&format!(
                        r#",{{"name":{},"cat":"{}","ph":"X","pid":1,"tid":1,"ts":{:.3},"dur":{:.3},"args":{{"tick":{}}}}}"#,
                        names.get(*i as usize).map_or("\"?\"", String::as_str),
                        STAGE_NAMES[usize::from(stage.min(STAGE_NONE))],
                        at_ns as f64 / 1e3,
                        ns as f64 / 1e3,
                        row.tick
                    ));
                }
                at_ns += ns;
            }
            if bytes + s.len() + 1 > TRACE_MAX_BYTES {
                break;
            }
            bytes += s.len() + 1;
            chunks.push(s);
        }
        for f in &self.frames {
            let s = format!(
                r#"{{"name":"frame","cat":"frame","ph":"X","pid":1,"tid":2,"ts":{},"dur":{:.3},"args":{{"draw_calls":{},"ticks":{}}}}}"#,
                f.start_us,
                f.ms * 1000.0,
                f.draw_calls,
                f.ticks
            );
            if bytes + s.len() + 1 > TRACE_MAX_BYTES {
                break;
            }
            bytes += s.len() + 1;
            chunks.push(s);
        }
        let mut out = String::with_capacity(bytes + 128);
        out.push_str(r#"{"displayTimeUnit":"ms","traceEvents":["#);
        out.push_str(
            r#"{"name":"thread_name","ph":"M","pid":1,"tid":1,"args":{"name":"simulation"}},{"name":"thread_name","ph":"M","pid":1,"tid":2,"args":{"name":"frames"}}"#,
        );
        // Ticks were gathered newest first; the file lists them oldest first.
        let ticks = chunks.len() - chunks.len().min(self.frames.len());
        for c in chunks[..ticks].iter().rev().chain(&chunks[ticks..]) {
            out.push(',');
            out.push_str(c);
        }
        out.push_str("]}\n");
        out
    }
}

fn json_string(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}

fn stage_ms(ns: &[u32], stages: &[u8]) -> [f64; 8] {
    let mut out = [0.0; 8];
    for (n, s) in ns.iter().zip(stages) {
        out[usize::from((*s).min(STAGE_NONE))] += f64::from(*n) / 1e6;
    }
    out
}

/// The `k` costliest systems of one tick: (index, ms), costliest first.
fn top_of(ns: &[u32], k: usize) -> Vec<(u32, f64)> {
    let mut best: Vec<(u32, u32)> = Vec::with_capacity(k + 1);
    for (i, n) in ns.iter().enumerate() {
        if *n == 0 {
            continue;
        }
        let pos = best.partition_point(|(_, b)| *b >= *n);
        if pos < k {
            best.insert(pos, (i as u32, *n));
            best.truncate(k);
        }
    }
    best.into_iter().map(|(i, n)| (i, f64::from(n) / 1e6)).collect()
}

/// What a range of ticks cost (see [`Profiler::report`]). System indexes name entries of
/// [`Profiler::names`].
#[derive(Debug, Clone, Default)]
pub struct ProfileReport {
    pub from_tick: u64,
    pub to_tick: u64,
    pub ticks: u32,
    pub tick_ms_avg: f64,
    pub tick_ms_max: f64,
    pub tick_budget_ms: f64,
    /// Average milliseconds per tick of each stage (index as [`STAGE_NAMES`]).
    pub stages_ms: [f64; 8],
    /// Share of the measured time of each stage.
    pub stage_share: [f64; 8],
    pub top_systems: Vec<SystemCost>,
    pub worst_ticks: Vec<WorstTick>,
    pub allocs_avg: f64,
    pub allocs_max: u64,
}

#[derive(Debug, Clone)]
pub struct SystemCost {
    pub index: u32,
    pub stage: u8,
    pub ms_avg: f64,
    pub ms_max: f64,
    pub share: f64,
}

#[derive(Debug, Clone)]
pub struct WorstTick {
    pub tick: u64,
    pub ms: f64,
    pub allocs: u64,
    /// The slowest systems of that tick: (index, ms), at most three.
    pub top: Vec<(u32, f64)>,
}

/// Sets the shared flag; used by the `Sim`.
pub(crate) fn switch(marks: &ProfileMarks, on: bool) {
    marks.set_on(on);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Sim;
    use crate::module::{Module, Stage};
    use bevy_ecs::prelude::*;

    const SCENE: &str = r#"{"format":"marionette.scene","version":1,"entities":[{"id":1,"name":"rock","components":{"Position":{"x":1.0,"y":2.0,"z":3.0},"Velocity":{"x":0.5,"y":0.0,"z":0.0}}}]}"#;

    /// A module with one quick system and one planted slow one (spins about 5 ms, so that it
    /// still outweighs the rest of a tick under valgrind, which slows only the other work).
    struct Planted;

    fn quick_system(mut q: Query<&mut crate::builtin::Position>) {
        for mut p in &mut q {
            p.y += 0.0;
        }
    }

    fn planted_slow_system() {
        let start = Instant::now();
        while start.elapsed().as_micros() < 5_000 {
            std::hint::spin_loop();
        }
    }

    impl Module for Planted {
        fn name(&self) -> &'static str {
            "planted"
        }
        fn add_systems(&self, schedule: &mut Schedule) {
            schedule.add_systems((
                quick_system.in_set(Stage::Logic),
                planted_slow_system.in_set(Stage::Effects),
            ));
        }
    }

    fn sim() -> Sim {
        let modules: crate::Modules = std::sync::Arc::new(vec![Box::new(Planted)]);
        Sim::with_modules(SCENE, None, 1, modules, std::path::PathBuf::new()).unwrap()
    }

    #[test]
    fn planted_slow_system_is_named_first() {
        let mut s = sim();
        s.run(2);
        // A budget of one second: a slow checker (valgrind) stretches a tick past the default
        // 16.7 ms, and this test is about ranking, not hitches.
        s.profile_start(ProfileSettings {
            tick_budget_ms: Some(1000.0),
            ..ProfileSettings::default()
        });
        s.run(10);
        let p = s.profile().unwrap();
        let r = p.report(None, None, 5, 3);
        assert_eq!(r.ticks, 10);
        let first = &p.names()[r.top_systems[0].index as usize];
        assert!(first.starts_with("planted:effects#1"), "{first}");
        assert_eq!(r.top_systems[0].stage, 4, "effects stage");
        // The effects stage costs the most; a share threshold would depend on how much a
        // checker slows the other stages.
        let most = r.stage_share.iter().copied().fold(0.0, f64::max);
        assert_eq!(r.stage_share[4], most, "{:?}", r.stage_share);
        assert!(r.top_systems[0].ms_avg >= 4.9, "{}", r.top_systems[0].ms_avg);
        // Every worst tick names the planted system first too.
        let w = &r.worst_ticks[0];
        assert_eq!(p.names()[w.top[0].0 as usize], *first);
        // Every system has a name and a stage; the Sim's own work is the last entry.
        assert_eq!(p.names().last().map(String::as_str), Some(AFTER_NAME));
        assert!(p.names().iter().any(|n| n.starts_with("planted:logic#1")));
        assert!(p.stages().iter().all(|s| *s <= STAGE_NONE));
        // No tick passes twice that budget; `ring_and_hitches_stay_bounded` asks for a small one.
        assert_eq!(p.hitches().count(), 0);
    }

    #[test]
    fn profiling_changes_no_state() {
        let (mut a, mut b) = (sim(), sim());
        a.profile_start(ProfileSettings::default());
        a.run(30);
        b.run(30);
        assert_eq!(a.state_hash(), b.state_hash());
        a.profile_stop();
        a.run(3);
        b.run(3);
        assert_eq!(a.state_hash(), b.state_hash());
        // Stopped: nothing more is recorded.
        assert_eq!(a.profile().unwrap().rows().count(), 30);
    }

    #[test]
    fn ring_and_hitches_stay_bounded() {
        let mut s = sim();
        s.profile_start(ProfileSettings {
            ring: 8,
            tick_budget_ms: Some(0.5),
            ..ProfileSettings::default()
        });
        s.run(50);
        let p = s.profile().unwrap();
        let ticks: Vec<u64> = p.rows().map(|r| r.tick).collect();
        assert_eq!(ticks, (43..=50).collect::<Vec<_>>(), "oldest first, newest kept");
        assert_eq!(p.last().map(|r| r.tick), Some(50));
        assert_eq!(p.hitches().count(), HITCH_KEEP);
        let h = p.hitches().last().unwrap();
        assert_eq!(h.kind, HitchKind::Tick);
        assert_eq!(h.tick, 50);
        assert!(p.names()[h.top[0].0 as usize].starts_with("planted:effects#1"));
        // A range report sees only its ticks.
        let r = p.report(Some(45), Some(46), 3, 3);
        assert_eq!((r.ticks, r.from_tick, r.to_tick), (2, 45, 46));
    }

    #[test]
    fn trace_file_is_trace_event_json() {
        let mut s = sim();
        s.profile_start(ProfileSettings::default());
        s.run(5);
        if let Some(p) = s.profile_mut() {
            p.frame(16.0, 12, 1, 5);
        }
        let text = s.profile().unwrap().trace_json();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let events = v["traceEvents"].as_array().unwrap();
        let ticks: Vec<_> = events.iter().filter(|e| e["cat"] == "tick").collect();
        assert_eq!(ticks.len(), 5);
        assert_eq!(ticks[0]["name"], "tick 1");
        for e in events {
            assert!(e["name"].is_string() && e["ph"].is_string(), "{e}");
            if e["ph"] == "X" {
                assert!(
                    e["ts"].as_f64().unwrap() >= 0.0 && e["dur"].as_f64().unwrap() >= 0.0,
                    "{e}"
                );
                assert!(e["pid"].is_u64() && e["tid"].is_u64(), "{e}");
            }
        }
        let slow: Vec<_> = events
            .iter()
            .filter(|e| {
                e["name"]
                    .as_str()
                    .is_some_and(|n| n.starts_with("planted:effects#1"))
            })
            .collect();
        assert_eq!(slow.len(), 5);
        assert_eq!(slow[0]["cat"], "effects");
        // A system's event lies inside its tick's event.
        let (t0, s0) = (&ticks[0], slow[0]);
        let end = |e: &serde_json::Value| e["ts"].as_f64().unwrap() + e["dur"].as_f64().unwrap();
        assert!(s0["ts"].as_f64().unwrap() >= t0["ts"].as_f64().unwrap());
        assert!(end(s0) <= end(t0) + 1.0);
        assert_eq!(events.iter().filter(|e| e["cat"] == "frame").count(), 1);
    }
}

/// What a mark costs per system, off and on, against a schedule of empty systems
/// (`cargo test --release -p engine-core --lib profile::cost -- --ignored --nocapture`).
#[cfg(test)]
mod cost {
    use super::*;
    use bevy_ecs::prelude::*;
    use bevy_ecs::schedule::{ConditionWithAccess, SingleThreadedExecutor};

    fn empty() {}

    fn schedule(marks: Option<&Arc<ProfileMarks>>) -> Schedule {
        let mut s = Schedule::default();
        s.set_executor(SingleThreadedExecutor::new());
        for _ in 0..200 {
            s.add_systems(empty);
        }
        if let Some(marks) = marks {
            let keys: Vec<_> = s.graph().systems.iter().map(|(k, _, _)| k).collect();
            for (i, k) in keys.iter().enumerate() {
                if let Some(c) = s.graph_mut().systems.get_conditions_mut(*k) {
                    let mark = ProfileMarks::condition(marks, i as u32);
                    c.push(ConditionWithAccess::new(Box::new(IntoSystem::into_system(mark))));
                }
            }
        }
        s
    }

    fn ns_per_run(s: &mut Schedule, world: &mut World, marks: Option<&ProfileMarks>) -> f64 {
        for _ in 0..200 {
            s.run(world);
        }
        let runs = 20_000;
        let t = Instant::now();
        for _ in 0..runs {
            if let Some(m) = marks.filter(|m| m.is_on()) {
                m.mark(200);
            }
            s.run(world);
        }
        t.elapsed().as_nanos() as f64 / f64::from(runs)
    }

    #[test]
    #[ignore = "a measurement: run in release"]
    fn per_system() {
        let mut world = World::new();
        let marks = Arc::new(ProfileMarks::new(201));
        let (mut plain, mut marked) = (schedule(None), schedule(Some(&marks)));
        let mut best = [f64::MAX; 3];
        for _ in 0..5 {
            best[0] = best[0].min(ns_per_run(&mut plain, &mut world, None));
            switch(&marks, false);
            best[1] = best[1].min(ns_per_run(&mut marked, &mut world, Some(&marks)));
            switch(&marks, true);
            best[2] = best[2].min(ns_per_run(&mut marked, &mut world, Some(&marks)));
        }
        let per = |x: f64| (x - best[0]) / 200.0;
        eprintln!(
            "200 empty systems: plain {:.0} ns/run; mark off +{:.1} ns/system; mark on +{:.1} ns/system",
            best[0],
            per(best[1]),
            per(best[2])
        );
    }
}

//! Performance history (TLS-11, decision 0645): a bounded list of `perf_suite` results, one
//! point per run on main, and the question "did a case move, and between which commits".
//!
//! Memory and ownership: `History` owns every point (a flat `Vec`, like a C array of structs
//! with a `BTreeMap` for the numbers). Analysis borrows slices of it; nothing is cloned
//! except the short strings that go into the answer.
//!
//! Two kinds of number are kept. Counts (allocations per tick, draw calls, instances,
//! triangles, heap after load) do not depend on the machine, so a small change is a real one.
//! Times do, so a change counts only beyond the noise measured in the history itself.

use crate::perf_suite::{CaseResult, Report};
use crate::{Agent, Op, op, read_text, write_atomic};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "perf_history",
        "Performance history (decision 0645): add a `perf_suite` report to a bounded history \
         file (last 200 points per kind of machine) and say which cases moved, by how much, \
         and between which commits. Counts (allocations, draw calls, triangles) are judged \
         tightly, times beyond their measured noise. Without `report` it only reads.",
        true,
        history_op,
    )]
}

pub const FORMAT: &str = "sproutyard-perf-history/1";
/// Points kept per machine class. 50 cases x 9 numbers x 200 points stays under 2 MB.
pub const KEEP: usize = 200;
/// Longest list in an answer (the default output limit is 2 KB).
const MAX_LISTED: usize = 8;

#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub struct History {
    #[serde(default)]
    pub format: String,
    pub points: Vec<Point>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Point {
    pub commit: String,
    pub unix_s: u64,
    /// Kind of machine and build; points of different classes are never compared.
    pub class: String,
    /// `case metric` -> value.
    pub values: BTreeMap<String, f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryInput {
    /// The history file (relative to the project root). Created when missing.
    pub history: String,
    /// A `perf_suite` report to add as the newest point.
    pub report: Option<String>,
    /// Commit the report belongs to. Default: the commit in the report.
    pub commit: Option<String>,
    /// Which class to read. Default: the newest point's.
    pub class: Option<String>,
    /// Smallest change of a time that counts, percent (default 10). A time also has to move
    /// by three times its own noise.
    pub time_pct: Option<f64>,
    /// Smallest change of a count that counts, percent (default 1).
    pub count_pct: Option<f64>,
    /// How many of the newest points to look at (default 40, at most 200).
    pub window: Option<usize>,
}

#[derive(Serialize, JsonSchema, Debug, PartialEq)]
pub struct Moved {
    pub case: String,
    pub metric: String,
    pub before: f64,
    pub after: f64,
    pub change_pct: f64,
    /// Spread of the points before the move (3 sigma, percent); a time must move beyond it.
    pub noise_pct: f64,
    /// Git range that holds the change: after the last good commit, up to the first bad one.
    pub commits: String,
    /// Points since the move; one point alone may still be noise.
    pub points_after: usize,
}

#[derive(Serialize, JsonSchema, Debug, Default)]
pub struct HistoryOutput {
    pub class: String,
    /// Points of this class in the file, and in all classes.
    pub points: (usize, usize),
    /// Steps found in the window, largest first.
    pub moved: Vec<Moved>,
    /// Slow drift over the whole stored span with no single step, largest first.
    pub drift: Vec<Moved>,
    /// Further entries left out of `moved` and `drift` to stay short.
    pub more: usize,
    /// Median, 90th percentile and largest noise of the time series (percent): the floor.
    pub noise_pct: Vec<f64>,
    pub note: String,
}

pub fn class_of(r: &Report) -> String {
    format!(
        "{}-{}-{}-{}c-{}-{}",
        r.build.os,
        r.build.arch,
        r.build.profile,
        r.machine.logical_cores,
        r.machine.gpu_kind.as_deref().unwrap_or("nogpu"),
        r.machine.cpu.replace(' ', "_")
    )
}

fn is_time(metric: &str) -> bool {
    metric.ends_with("_ms")
}

/// The numbers kept per case; the rest of the report stays in the report.
fn values_of(c: &CaseResult, out: &mut BTreeMap<String, f64>) {
    if c.error.is_some() || c.skipped.is_some() {
        return;
    }
    let mut put = |m: &str, v: f64| {
        out.insert(format!("{} {m}", c.name), v);
    };
    if let Some(v) = c.load_ms {
        put("load_ms", v);
    }
    if let Some(t) = &c.tick {
        put("tick_p50_ms", t.p50_ms);
        put("tick_avg_ms", t.avg_ms);
    }
    if let Some(f) = &c.frame {
        put("frame_p50_ms", f.total.p50_ms);
    }
    if let Some(a) = c.allocs_per_tick {
        put("allocs_per_tick", a);
    }
    if let Some(d) = &c.draws {
        put("draw_calls", f64::from(d.draw_calls));
        put("instances", f64::from(d.instances));
        put("triangles", d.triangles as f64);
    }
    if let Some(h) = c.heap_after_load_mib {
        put("heap_after_load_mib", h);
    }
}

pub fn point_of(r: &Report, commit: Option<&str>) -> Point {
    let mut values = BTreeMap::new();
    for c in &r.cases {
        values_of(c, &mut values);
    }
    Point {
        commit: commit.unwrap_or(&r.build.commit).to_string(),
        unix_s: r.started_unix_s,
        class: class_of(r),
        values,
    }
}

/// Appends a point and drops the oldest of its class beyond `KEEP`.
pub fn add(h: &mut History, p: Point) {
    let class = p.class.clone();
    h.points.push(p);
    let n = h.points.iter().filter(|q| q.class == class).count();
    let mut drop = n.saturating_sub(KEEP);
    h.points.retain(|q| {
        if drop > 0 && q.class == class {
            drop -= 1;
            false
        } else {
            true
        }
    });
}

fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    if s.is_empty() {
        0.0
    } else {
        s[s.len() / 2]
    }
}

/// Three sigma of the series, as a percent of its median, from the median absolute
/// deviation (one outlier does not widen it).
fn noise_pct(v: &[f64]) -> f64 {
    let m = median(v);
    if m == 0.0 {
        return 0.0;
    }
    let dev: Vec<f64> = v.iter().map(|x| (x - m).abs()).collect();
    3.0 * 1.4826 * median(&dev) / m.abs() * 100.0
}

struct Limits {
    time_pct: f64,
    count_pct: f64,
}

struct Series<'a> {
    key: &'a str,
    /// (commit, value), oldest first.
    pts: Vec<(&'a str, f64)>,
}

/// Best single step in a series: the split whose medians differ most. Needs three points
/// before it and one after.
fn step(s: &Series, lim: &Limits) -> Option<Moved> {
    let vals: Vec<f64> = s.pts.iter().map(|p| p.1).collect();
    let (case, metric) = s.key.rsplit_once(' ')?;
    // The split that fits best as two flat pieces: least total distance to each piece's
    // median (a step in the middle of the window beats a split that only shifts a median).
    let cost = |part: &[f64]| {
        let m = median(part);
        part.iter().map(|x| (x - m).abs()).sum::<f64>()
    };
    let mut best: Option<(usize, f64)> = None;
    for at in 3..vals.len() {
        if median(&vals[..at]) <= 0.0 {
            continue;
        }
        let c = cost(&vals[..at]) + cost(&vals[at..]);
        if best.is_none_or(|(_, bc)| c < bc) {
            best = Some((at, c));
        }
    }
    let (at, _) = best?;
    let (b, a) = (median(&vals[..at]), median(&vals[at..]));
    let pct = (a - b) / b * 100.0;
    let noise = if is_time(metric) { noise_pct(&vals[..at]) } else { 0.0 };
    let need = if is_time(metric) {
        lim.time_pct.max(noise)
    } else {
        lim.count_pct
    };
    if pct.abs() < need {
        return None;
    }
    Some(Moved {
        case: case.to_string(),
        metric: metric.to_string(),
        before: round(b),
        after: round(a),
        change_pct: round(pct),
        noise_pct: round(noise),
        commits: format!("{}..{}", short(s.pts[at - 1].0), short(s.pts[at].0)),
        points_after: vals.len() - at,
    })
}

/// A slow change over the whole span: the newest ten against the oldest ten.
fn drift(s: &Series, lim: &Limits) -> Option<Moved> {
    let vals: Vec<f64> = s.pts.iter().map(|p| p.1).collect();
    if vals.len() < 30 {
        return None;
    }
    let (case, metric) = s.key.rsplit_once(' ')?;
    let (b, a) = (median(&vals[..10]), median(&vals[vals.len() - 10..]));
    if b <= 0.0 {
        return None;
    }
    let pct = (a - b) / b * 100.0;
    let noise = if is_time(metric) { noise_pct(&vals[..10]) } else { 0.0 };
    let need = if is_time(metric) {
        lim.time_pct.max(noise)
    } else {
        lim.count_pct
    };
    if pct.abs() < need {
        return None;
    }
    Some(Moved {
        case: case.to_string(),
        metric: metric.to_string(),
        before: round(b),
        after: round(a),
        change_pct: round(pct),
        noise_pct: round(noise),
        commits: format!("{}..{}", short(s.pts[9].0), short(s.pts[vals.len() - 10].0)),
        points_after: 10,
    })
}

fn short(c: &str) -> &str {
    &c[..c.len().min(9)]
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Reads one class of a history. `window` newest points are searched for steps; the whole
/// stored span for drift.
pub fn analyse(h: &History, class: Option<&str>, window: usize, lim: (f64, f64)) -> HistoryOutput {
    let lim = Limits {
        time_pct: lim.0,
        count_pct: lim.1,
    };
    let Some(class) = class.or_else(|| h.points.last().map(|p| p.class.as_str())) else {
        return HistoryOutput {
            note: "the history is empty".into(),
            ..Default::default()
        };
    };
    let all: Vec<&Point> = h.points.iter().filter(|p| p.class == class).collect();
    let mut out = HistoryOutput {
        class: class.to_string(),
        points: (all.len(), h.points.len()),
        ..Default::default()
    };
    if all.len() < 4 {
        out.note = "fewer than 4 points of this class: nothing to compare yet".into();
        return out;
    }
    let recent = &all[all.len().saturating_sub(window.clamp(4, KEEP))..];
    let mut keys: Vec<&str> = recent
        .last()
        .map(|p| p.values.keys().map(String::as_str).collect())
        .unwrap_or_default();
    keys.sort_unstable();
    let series = |from: &[&'_ Point], key: &str| -> Vec<(String, f64)> {
        from.iter()
            .filter_map(|p| p.values.get(key).map(|v| (p.commit.clone(), *v)))
            .collect()
    };
    let (mut moved, mut slow, mut noises) = (Vec::new(), Vec::new(), Vec::new());
    for key in keys {
        let r = series(recent, key);
        let rs = Series {
            key,
            pts: r.iter().map(|(c, v)| (c.as_str(), *v)).collect(),
        };
        if is_time(key.rsplit(' ').next().unwrap_or("")) && rs.pts.len() >= 4 {
            let v: Vec<f64> = rs.pts.iter().map(|p| p.1).collect();
            noises.push(noise_pct(&v));
        }
        if let Some(m) = step(&rs, &lim) {
            moved.push(m);
            continue;
        }
        let f = series(&all, key);
        let fs = Series {
            key,
            pts: f.iter().map(|(c, v)| (c.as_str(), *v)).collect(),
        };
        if let Some(m) = drift(&fs, &lim) {
            slow.push(m);
        }
    }
    let by_size = |a: &Moved, b: &Moved| b.change_pct.abs().total_cmp(&a.change_pct.abs());
    moved.sort_by(by_size);
    slow.sort_by(by_size);
    out.more = moved.len().saturating_sub(MAX_LISTED) + slow.len().saturating_sub(MAX_LISTED);
    moved.truncate(MAX_LISTED);
    slow.truncate(MAX_LISTED);
    out.moved = moved;
    out.drift = slow;
    noises.sort_by(f64::total_cmp);
    if !noises.is_empty() {
        let at = |p: f64| round(noises[((noises.len() - 1) as f64 * p).round() as usize]);
        out.noise_pct = vec![at(0.5), at(0.9), at(1.0)];
    }
    out.note = "commits is a git range: the last good point, then the first bad one".into();
    out
}

fn history_op(agent: &mut Agent, input: HistoryInput) -> Result<HistoryOutput, Errors> {
    let path = agent.resolve(&input.history)?;
    let mut h = if path.exists() {
        let text = read_text(&path, &input.history)?;
        serde_json::from_str::<History>(&text).map_err(|e| {
            Errors::from(
                Diagnostic::error(
                    crate::codes::BAD_INPUT,
                    format!("{} is not a perf history: {e}", input.history),
                )
                .file(&input.history),
            )
        })?
    } else {
        History::default()
    };
    if let Some(report) = &input.report {
        let text = read_text(&agent.resolve(report)?, report)?;
        let r: Report = serde_json::from_str(&text).map_err(|e| {
            Errors::from(
                Diagnostic::error(
                    crate::codes::BAD_INPUT,
                    format!("{report} is not a perf_suite report: {e}"),
                )
                .file(report),
            )
        })?;
        add(&mut h, point_of(&r, input.commit.as_deref()));
        h.format = FORMAT.into();
        let bytes = serde_json::to_vec(&h).map_err(|e| {
            Errors::from(Diagnostic::error(crate::codes::BAD_INPUT, e.to_string()))
        })?;
        write_atomic(&path, &input.history, &bytes)?;
    }
    Ok(analyse(
        &h,
        input.class.as_deref(),
        input.window.unwrap_or(40),
        (input.time_pct.unwrap_or(10.0), input.count_pct.unwrap_or(1.0)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(i: usize, class: &str, f: impl Fn(usize) -> (f64, f64)) -> Point {
        let (t, n) = f(i);
        let mut values = BTreeMap::new();
        values.insert("sim/a tick_p50_ms".into(), t);
        values.insert("sim/b tick_p50_ms".into(), 1.0 + 0.01 * (i % 3) as f64);
        values.insert("sim/a allocs_per_tick".into(), n);
        Point {
            commit: format!("c{i:08}"),
            unix_s: i as u64,
            class: class.into(),
            values,
        }
    }

    fn lim() -> (f64, f64) {
        (10.0, 1.0)
    }

    #[test]
    fn planted_slowdown_is_named_with_its_commit_range() {
        let mut h = History::default();
        // Noise of +-2 percent, then a 20 percent step at point 30.
        for i in 0..40 {
            let base = if i >= 30 { 1.2 } else { 1.0 };
            add(&mut h, pt(i, "x", |i| (base * (1.0 + 0.02 * ((i % 3) as f64 - 1.0)), 100.0)));
        }
        let out = analyse(&h, None, 40, lim());
        assert_eq!(out.moved.len(), 1, "{out:?}");
        let m = &out.moved[0];
        assert_eq!((m.case.as_str(), m.metric.as_str()), ("sim/a", "tick_p50_ms"));
        assert!((m.change_pct - 20.0).abs() < 3.0, "{m:?}");
        assert_eq!(m.commits, "c00000029..c00000030");
        assert_eq!(m.points_after, 10);
    }

    #[test]
    fn noise_alone_flags_nothing() {
        let mut h = History::default();
        for i in 0..40 {
            add(&mut h, pt(i, "x", |i| (1.0 + 0.03 * ((i % 5) as f64 - 2.0), 100.0)));
        }
        let out = analyse(&h, None, 40, lim());
        assert!(out.moved.is_empty() && out.drift.is_empty(), "{out:?}");
        assert_eq!(out.noise_pct.len(), 3);
    }

    #[test]
    fn a_count_that_moves_two_percent_is_flagged_because_counts_are_exact() {
        let mut h = History::default();
        for i in 0..20 {
            add(&mut h, pt(i, "x", |i| (1.0, if i >= 15 { 102.0 } else { 100.0 })));
        }
        let out = analyse(&h, None, 40, lim());
        assert_eq!(out.moved.len(), 1, "{out:?}");
        assert_eq!(out.moved[0].metric, "allocs_per_tick");
        assert_eq!(out.moved[0].points_after, 5);
    }

    #[test]
    fn slow_drift_with_no_step_is_named() {
        let mut h = History::default();
        // 0.3 percent per point over 60 points: 18 percent, no single step above the limit.
        for i in 0..60 {
            add(&mut h, pt(i, "x", |i| (1.0 + 0.003 * i as f64, 100.0)));
        }
        let out = analyse(&h, Some("x"), 12, lim());
        assert!(out.moved.is_empty(), "{out:?}");
        assert_eq!(out.drift.len(), 1, "{out:?}");
        assert!(out.drift[0].change_pct > 10.0);
    }

    #[test]
    fn other_machine_classes_are_not_mixed() {
        let mut h = History::default();
        for i in 0..20 {
            add(&mut h, pt(i, "slow", |_| (5.0, 100.0)));
            add(&mut h, pt(i, "fast", |_| (1.0, 100.0)));
        }
        let out = analyse(&h, Some("fast"), 40, lim());
        assert!(out.moved.is_empty(), "{out:?}");
        assert_eq!(out.points, (20, 40));
    }

    #[test]
    fn history_stays_inside_its_bound() {
        let mut h = History::default();
        for i in 0..(KEEP + 50) {
            add(&mut h, pt(i, "x", |_| (1.0, 100.0)));
        }
        add(&mut h, pt(0, "y", |_| (1.0, 100.0)));
        assert_eq!(h.points.iter().filter(|p| p.class == "x").count(), KEEP);
        assert_eq!(h.points.len(), KEEP + 1);
        // The oldest were dropped.
        assert_eq!(h.points[0].commit, "c00000050");
    }
}

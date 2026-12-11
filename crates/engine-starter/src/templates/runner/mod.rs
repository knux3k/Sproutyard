//! Template `runner` (decision 0690): an endless runner in 2D side view. The player runs by
//! itself, faster the further it gets; the one control is the jump. Gaps and spikes have to
//! be jumped, fliers have to be run under. The proof is a stated distance: the autopilot
//! reaches the finish banner, and the run goes on after it until the lives are gone.

use crate::level::Rng;
use crate::template::{Guess, SIDE, Slot, SlotKind, colors, entity, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};

pub static DEF: TemplateDef = TemplateDef {
    name: "runner",
    describe: "Endless runner, 2D side view: the hero runs by itself, ever faster; jump gaps and\nspikes, stay under fliers.",
    means: "2D side view: the hero runs by itself, ever faster; jump gaps and spikes, stay under fliers",
    verb: "run, jump and grab the",
    keywords: &[
        "endless",
        "runner",
        "infinite",
        "auto-run",
        "autorun",
        "auto-runner",
    ],
    views: &[View::TwoD],
    kits: &["menus", "platformer"],
    goal: "the autopilot runs the stated distance (200, 300 or 450 m by size) to the finish banner without losing every life",
    deaths: &["hurt"],
    controls: "Space/W/Up jump (hold for a long jump, tap for a hop); the hero runs by itself. R restarts when the run is over. F1 toggles the autopilot.",
    readme: "\n## The run\n\nThe speed rises with the distance (`speedStart` to `speedTop` over the first `ramp` metres in `game.ts`'s CONFIG). The finish banner stands at `distance` metres: passing it wins, and the run goes on (the stretch from `loopStart` to the banner repeats at top speed) until the lives are gone. Gaps and spikes are sized and spaced for the speed where they stand, so each one can be jumped; a flier hangs where only a needless jump reaches it. The jump (coyote time, jump buffer, lower jumps when let go early) is the `platformer` kit's (`scenes/kits/platformer/move.ts`); `MOVE` in `game.ts` holds this game's numbers.\n",
    enemy_mark: 'e',
    sfx: &[
        ("jump", "jump"),
        ("pickup", "coin"),
        ("hurt", "hurt"),
        ("won", "win"),
        ("lost", "lose"),
        ("over", "lose"),
    ],
    counts: None,
    script: include_str!("game.ts"),
    slots,
    actions: &[(
        "jump",
        &[
            ("key:Space", 1.0),
            ("key:KeyW", 1.0),
            ("key:ArrowUp", 1.0),
            ("pad:South", 1.0),
        ],
    )],
    level,
    config,
    scene,
    proof_ticks,
};

static SLOTS: [Slot; 7] = [
    Slot::new("player", SIDE, "a small quick fox", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("enemy", SIDE, "a flapping bat", [1.0, 0.3, 0.35], Guess::Reader),
    Slot::new("pickup", SIDE, "a shiny coin", [1.0, 0.8, 0.3], Guess::Reader),
    Slot::new("goal", SIDE, "a tall checkered finish banner", [0.9, 0.75, 0.3], Guess::Reader),
    Slot::new(
        "spikes",
        SIDE,
        "a row of sharp metal spikes",
        [0.85, 0.85, 0.9],
        Guess::Text("a row of sharp spikes"),
    ),
    Slot::new(
        "ground",
        SlotKind::Tile {
            seen: "from the front",
        },
        "grassy earth",
        [0.45, 0.33, 0.22],
        Guess::Theme(6),
    ),
    Slot::new(
        "background",
        SlotKind::Backdrop,
        "rolling hills under a bright sky",
        [0.0, 0.0, 0.0],
        Guess::Theme(7),
    ),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

/// Rows of the map, the row of the ground's top tiles and the column of the start.
const ROWS: usize = 12;
const TOP: usize = 9;
const START: usize = 2;
/// The widest obstacle, in tiles.
const WIDEST: usize = 4;

/// The stated distance from the start to the finish banner, in metres (one tile each).
fn distance(size: Size) -> usize {
    match size {
        Size::Small => 200,
        Size::Medium => 300,
        Size::Large => 450,
    }
}

/// Running speed at the start and at the top, in tenths of a metre per second.
fn pace(difficulty: Difficulty) -> (i64, i64) {
    match difficulty {
        Difficulty::Easy => (50, 90),
        Difficulty::Normal => (60, 110),
        Difficulty::Hard => (70, 130),
    }
}

/// Metres over which the speed rises; past them it stays at the top.
fn ramp(distance: usize) -> usize {
    distance * 6 / 10
}

/// Speed at a column, in tenths of a metre per second (the script's `speedAt`).
fn speed10(col: usize, distance: usize, pace: (i64, i64)) -> i64 {
    let ramp = ramp(distance).max(1) as i64;
    let d = (col.saturating_sub(START) as i64).min(ramp);
    pace.0 + (pace.1 - pace.0) * d / ramp
}

// What a jump covers. The kit's jump (13 m/s up, gravity 32) is in the air for 0.81 s and
// higher than spikes for 0.71 s of it. A gap may be 0.81 v wide less 1.5 m of slack for the
// take-off; spikes 0.71 v less 1.5 m. Between two obstacles lie the landing of a late jump
// (0.81 v), a third of a second to see the next one, and 2 m.

/// Widest gap at a speed, in tiles.
fn gap_max(v10: i64) -> i64 {
    ((81 * v10 - 1500) / 1000).clamp(2, WIDEST as i64)
}

/// Widest row of spikes at a speed, in tiles.
fn spike_max(v10: i64) -> i64 {
    ((71 * v10 - 1480) / 1000).clamp(1, 3)
}

/// Fewest tiles from the start of one obstacle to the start of the next at a speed.
fn spacing(v10: i64) -> usize {
    ((116 * v10 + 999) / 1000) as usize + 2
}

/// Tiles a jumper stays high enough to meet a flier (0.71 v, rounded up).
fn high(v10: i64) -> usize {
    ((705 * v10 + 9999) / 10000) as usize
}

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    runner(seed, brief.size, brief.difficulty)
}

/// Runner rows from top to bottom. Legend: `#` ground, `^` spikes, `e` flier, `*` pickup,
/// `P` start, `G` finish banner, `.` air. The ground is flat: what changes is the speed.
fn runner(seed: u64, size: Size, difficulty: Difficulty) -> Vec<String> {
    let dist = distance(size);
    let goal = START + dist;
    let width = goal + 1;
    let seam = START + ramp(dist);
    let pace = pace(difficulty);
    let (spike_chance, flier_chance) = match difficulty {
        Difficulty::Easy => (55, 30),
        Difficulty::Normal => (50, 45),
        Difficulty::Hard => (45, 60),
    };
    let mut rng = Rng::new(seed);
    let mut g = vec![vec![b'.'; width]; ROWS];
    for row in g.iter_mut().skip(TOP) {
        row.fill(b'#');
    }
    g[TOP - 1][START] = b'P';
    g[TOP - 1][goal] = b'G';

    // Obstacles from left to right. `prev` is the start of the one before; `free` is the
    // first column the ground pickups may use again.
    let mut prev: Option<usize> = None;
    let mut free = START + 3;
    let mut x = START + 12 + rng.range(0, 3) as usize;
    loop {
        // No obstacle lies across the seam: the stretch from the seam to the banner repeats
        // after the banner, and has to begin on plain ground.
        if x < seam && x + WIDEST > seam {
            x = seam;
        }
        let v = speed10(x, dist, pace);
        // The run-out before the banner is one full spacing, so the first obstacle of the
        // next lap has its room.
        if x + WIDEST + spacing(pace.1) > goal {
            break;
        }
        let spikes = rng.chance(spike_chance);
        let w = if spikes {
            rng.range(1, spike_max(v)) as usize
        } else {
            rng.range(2, gap_max(v)) as usize
        };
        for c in x..x + w {
            if spikes {
                g[TOP - 1][c] = b'^';
            } else {
                for row in g.iter_mut().skip(TOP) {
                    row[c] = b'.';
                }
            }
        }
        // A pickup at the top of the jump.
        g[TOP - 3][x + w / 2] = b'*';

        // Between the obstacle before and this one: a flier where no needed jump passes
        // (never across the seam, where the obstacle before differs from lap to lap), with
        // a pickup under it, and pickups along the ground.
        let mut flier = None;
        if let Some(a) = prev {
            let lo = a + high(v) + 1;
            let hi = x.saturating_sub(high(v) + 2);
            let across = a < seam && x >= seam;
            if lo <= hi && !across && rng.chance(flier_chance) {
                let f = rng.range(lo as i64, hi as i64) as usize;
                g[TOP - 3][f] = b'e';
                g[TOP - 1][f] = b'*';
                flier = Some(f);
            }
        }
        for c in (free..x.saturating_sub(2)).step_by(3) {
            if flier.is_none_or(|f| c.abs_diff(f) > 1) {
                g[TOP - 1][c] = b'*';
            }
        }
        prev = Some(x);
        free = x + w + 2;
        // The next start: the spacing at the speed a little further on, and some more.
        let ahead = speed10(x + 32, dist, pace);
        x += spacing(ahead) + rng.range(0, 3 + ahead / 25) as usize;
    }
    for c in (free..goal.saturating_sub(2)).step_by(3) {
        g[TOP - 1][c] = b'*';
    }
    g.into_iter()
        .map(|r| String::from_utf8_lossy(&r).into_owned())
        .collect()
}

/// The stated distance of a map: from the start to the banner in its last column.
fn map_distance(map: &[String]) -> usize {
    map.first().map_or(0, |r| r.len()).saturating_sub(START + 1)
}

fn lives(difficulty: Difficulty) -> u32 {
    match difficulty {
        Difficulty::Easy => 5,
        Difficulty::Normal | Difficulty::Hard => 3,
    }
}

fn config(brief: &Brief, map: &[String]) -> Value {
    let lives = lives(brief.difficulty);
    let dist = map_distance(map);
    let (v0, v1) = pace(brief.difficulty);
    json!({
        "lives": lives, "distance": dist, "ramp": ramp(dist), "loopStart": START + ramp(dist),
        "speedStart": v0 as f64 / 10.0, "speedTop": v1 as f64 / 10.0,
        "jumpSpeed": 13.0, "gravity": 32.0,
    })
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, _) = colors(brief);
    let h = map.len() as f64;
    ops.push(entity(
        1,
        "camera",
        json!({"Camera": {"clear_color": rgba(bg), "projection": {"Orthographic": {"far": 100.0, "height": 12.5, "near": 0.1}}}, "Transform": transform(START as f64 + 7.0, h / 2.0, 10.0)}),
    ));
}

/// The distance at the starting speed all the way, and five seconds: a run that slow has
/// lost its lives long before.
fn proof_ticks(brief: &Brief, map: &[String]) -> u64 {
    let (v0, _) = pace(brief.difficulty);
    (map_distance(map) as u64 * 10 / v0.max(1) as u64 + 5) * 60
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [Size; 3] = [Size::Small, Size::Medium, Size::Large];
    const LEVELS: [Difficulty; 3] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard];

    /// What has to be jumped in a column: 1 a gap, 2 spikes, 0 nothing.
    fn hazard(g: &[&[u8]], c: usize) -> u8 {
        if g[TOP][c] != b'#' {
            1
        } else if g[TOP - 1][c] == b'^' {
            2
        } else {
            0
        }
    }

    /// (start, width, kind) of every obstacle, left to right.
    fn obstacles(g: &[&[u8]]) -> Vec<(usize, usize, u8)> {
        let mut out = Vec::new();
        let mut c = 0;
        while c < g[0].len() {
            let k = hazard(g, c);
            if k == 0 {
                c += 1;
                continue;
            }
            let a = c;
            while c < g[0].len() && hazard(g, c) == k {
                c += 1;
            }
            out.push((a, c - a, k));
        }
        out
    }

    #[test]
    fn same_seed_same_level() {
        let p = |seed| runner(seed, Size::Medium, Difficulty::Hard);
        assert_eq!(p(7), p(7));
        assert_ne!(p(7), p(8));
    }

    #[test]
    fn start_and_banner_stand_the_stated_distance_apart() {
        for size in SIZES {
            let m = runner(3, size, Difficulty::Normal);
            assert_eq!(m.len(), ROWS);
            let row = m[TOP - 1].as_bytes();
            assert_eq!(row[START], b'P');
            assert_eq!(row[START + distance(size)], b'G');
            assert_eq!(map_distance(&m), distance(size));
            let all = m.iter().flat_map(|r| r.bytes());
            assert_eq!(all.clone().filter(|&b| b == b'P').count(), 1);
            assert_eq!(all.filter(|&b| b == b'G').count(), 1);
        }
    }

    /// Every obstacle is narrow enough for the speed where it stands, has its run-up, and
    /// leaves the seam and the run-out before the banner clear.
    #[test]
    fn every_obstacle_can_be_jumped_at_its_speed() {
        for seed in 1..40 {
            for size in SIZES {
                for level in LEVELS {
                    let m = runner(seed, size, level);
                    let g: Vec<&[u8]> = m.iter().map(|r| r.as_bytes()).collect();
                    let dist = distance(size);
                    let pace = pace(level);
                    let seam = START + ramp(dist);
                    let goal = START + dist;
                    let obs = obstacles(&g);
                    let what = format!("seed {seed} {size:?} {level:?}");
                    assert!(obs.len() > 5, "{what}: only {} obstacles", obs.len());
                    let mut before: Option<usize> = None;
                    for &(a, w, kind) in &obs {
                        let v = speed10(a, dist, pace);
                        let most = if kind == 1 { gap_max(v) } else { spike_max(v) };
                        assert!(w as i64 <= most, "{what}: obstacle at {a} is {w} wide at speed {v}");
                        assert!(!(a < seam && a + w > seam), "{what}: obstacle at {a} lies across the seam");
                        if let Some(b) = before {
                            assert!(a - b >= spacing(v), "{what}: {b} and {a} are too close at speed {v}");
                        }
                        before = Some(a);
                    }
                    let last = obs.last().map_or(0, |o| o.0);
                    assert!(goal - last >= spacing(pace.1), "{what}: no run-out before the banner");
                    let lap = obs.iter().filter(|o| o.0 >= seam).count();
                    assert!(lap >= 2, "{what}: the repeating stretch has {lap} obstacles");
                }
            }
        }
    }

    /// A flier hangs only where neither the landing of the jump before nor the take-off of
    /// the jump after is high enough to meet it.
    #[test]
    fn fliers_hang_clear_of_every_needed_jump() {
        let mut fliers = 0;
        for seed in 1..40 {
            for level in LEVELS {
                let m = runner(seed, Size::Large, level);
                let g: Vec<&[u8]> = m.iter().map(|r| r.as_bytes()).collect();
                let dist = distance(Size::Large);
                let pace = pace(level);
                let obs = obstacles(&g);
                for (f, _) in g[TOP - 3].iter().enumerate().filter(|&(_, &b)| b == b'e') {
                    fliers += 1;
                    let v = speed10(f, dist, pace);
                    let before = obs.iter().rev().find(|o| o.0 < f).map(|o| o.0);
                    let after = obs.iter().find(|o| o.0 > f).map(|o| o.0);
                    let (Some(a), Some(b)) = (before, after) else {
                        panic!("seed {seed} {level:?}: flier at {f} without an obstacle on both sides");
                    };
                    assert!(f > a + high(v), "seed {seed} {level:?}: flier at {f} in the landing of {a}");
                    assert!(f + high(v) < b, "seed {seed} {level:?}: flier at {f} in the take-off of {b}");
                }
            }
        }
        assert!(fliers > 40, "only {fliers} fliers in 117 levels");
    }

    /// Doing nothing loses: every obstacle costs an idle run a life (the moment of safety
    /// after a hit is shorter than the way to the next one), and there are more than lives.
    #[test]
    fn more_obstacles_than_lives() {
        for seed in 1..40 {
            for level in LEVELS {
                let m = runner(seed, Size::Small, level);
                let g: Vec<&[u8]> = m.iter().map(|r| r.as_bytes()).collect();
                let n = obstacles(&g).len();
                assert!(n > lives(level) as usize, "seed {seed} {level:?}: {n} obstacles");
            }
        }
    }
}

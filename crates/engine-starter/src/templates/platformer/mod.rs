//! Template `platformer` (decision 0150): side-scrolling 2D, run and jump over gaps, spikes
//! and walking enemies, collect pickups and reach the goal before time runs out.

use crate::level::Rng;
use crate::template::{Guess, SIDE, Slot, SlotKind, colors, entity, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};

pub static DEF: TemplateDef = TemplateDef {
    name: "platformer",
    describe: "Side-scrolling 2D: run and jump over gaps, spikes and walking enemies (stomp them),\ncollect pickups, reach the goal before time runs out.",
    means: "2D side view: run (A/D, arrows, stick) and jump (Space, W, Up, pad South) over gaps and spikes, stomp enemies, collect pickups and reach the goal before time runs out",
    verb: "run, jump and grab the",
    keywords: &[
        "platform",
        "platformer",
        "jump",
        "side-scroller",
        "sidescroller",
        "scroller",
        "runner",
        "side",
    ],
    views: &[View::TwoD],
    kits: &["menus", "platformer"],
    goal: "the autopilot runs to the goal flag before the time limit without losing every life",
    deaths: &["hurt"],
    controls: "Arrows or A/D run, Space/W/Up jump. R restarts after a win or loss. F1 toggles the autopilot.",
    readme: "\n## Movement\n\nRunning and jumping (acceleration, coyote time, jump buffer, lower jumps when let go early) are the `platformer` kit's rules (`scenes/kits/platformer/move.ts`); `MOVE` in `game.ts` holds this game's numbers. Wall slide, wall jump and dash are off until `MOVE` gives them speeds.\n",
    enemy_mark: 'e',
    sfx: &[("jump", "jump"), ("pickup", "coin"), ("stomp", "hit"), ("hurt", "hurt"), ("won", "win"), ("lost", "lose")],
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
    Slot::new("player", SIDE, "a small brave explorer", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("enemy", SIDE, "a grumpy walking beetle", [1.0, 0.3, 0.35], Guess::Reader),
    Slot::new("pickup", SIDE, "a shiny coin", [1.0, 0.8, 0.3], Guess::Reader),
    Slot::new("goal", SIDE, "a tall checkered goal flag", [0.9, 0.75, 0.3], Guess::Reader),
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

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    platformer(seed, brief.size, brief.difficulty)
}

/// Seconds on the clock: enough to run the level at a walk, plus a margin.
fn time_limit(map: &[String]) -> f64 {
    let cols = map.first().map_or(0, |r| r.len());
    (cols as f64 * 0.6 + 20.0).round()
}

fn config(brief: &Brief, map: &[String]) -> Value {
    let (lives, enemy_speed) = match brief.difficulty {
        Difficulty::Easy => (5, 1.5),
        Difficulty::Normal => (3, 2.0),
        Difficulty::Hard => (3, 2.5),
    };
    json!({
        "lives": lives, "timeLimit": time_limit(map),
        "runSpeed": 6.5, "jumpSpeed": 13.0, "gravity": 32.0, "enemySpeed": enemy_speed,
    })
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, _) = colors(brief);
    let h = map.len() as f64;
    ops.push(entity(
        1,
        "camera",
        json!({"Camera": {"clear_color": rgba(bg), "projection": {"Orthographic": {"far": 100.0, "height": 12.5, "near": 0.1}}}, "Transform": transform(11.2, h / 2.0, 10.0)}),
    ));
}

/// The time limit and two seconds: past it the game is lost anyway.
fn proof_ticks(_brief: &Brief, map: &[String]) -> u64 {
    (time_limit(map) as u64 + 2) * 60
}

/// Platformer rows from top to bottom. Legend: `#` ground, `=` one-way platform, `^` spikes,
/// `e` walking enemy, `*` pickup, `P` player start, `G` goal, `.` air.
const PLATFORMER_ROWS: usize = 12;

#[allow(clippy::needless_range_loop)] // two rows change per column
fn platformer(seed: u64, size: Size, difficulty: Difficulty) -> Vec<String> {
    let h = PLATFORMER_ROWS;
    let length = match size {
        Size::Small => 64,
        Size::Medium => 96,
        Size::Large => 136,
    };
    let (gap_chance, max_gap, hazard_chance) = match difficulty {
        Difficulty::Easy => (20, 2, 25),
        Difficulty::Normal => (30, 3, 40),
        Difficulty::Hard => (40, 3, 55),
    };
    let mut rng = Rng::new(seed);
    let mut g = vec![vec![b'.'; length + 32]; h];
    let fill = |g: &mut Vec<Vec<u8>>, x: usize, top: usize| {
        for row in g.iter_mut().take(h).skip(top) {
            row[x] = b'#';
        }
    };

    // Surface row of each segment: 5 (high) to 10 (low).
    let mut top = 9usize;
    let mut x = 0usize;
    for c in 0..7 {
        fill(&mut g, c, top);
    }
    g[top - 1][2] = b'P';
    x += 7;
    let mut after_gap;
    while x < length {
        // A gap, sometimes.
        after_gap = false;
        if rng.chance(gap_chance) {
            let w = rng.range(2, max_gap) as usize;
            // Pickups arc over the gap.
            let mid = x + w / 2;
            g[top - 3][mid] = b'*';
            x += w;
            after_gap = true;
        }
        let len = rng.range(4, 9) as usize;
        let up_limit = if after_gap { 1 } else { 2 };
        let dh = rng.range(-2, up_limit);
        top = (top as i64 - dh).clamp(5, 10) as usize;
        let end = x + len;
        for c in x..end {
            fill(&mut g, c, top);
        }
        let seg = end - x;
        if seg >= 7 && rng.chance(hazard_chance) {
            // One hazard just before the middle (at least three tiles of ground after it):
            // spikes or an enemy.
            let c = x + (seg - 1) / 2;
            g[top - 1][c] = if rng.chance(50) { b'^' } else { b'e' };
        }
        if seg >= 7 && rng.chance(35) {
            // A floating platform with pickups on it.
            let p = x + 1 + rng.range(0, (seg - 5) as i64) as usize;
            for c in p..p + 3 {
                if g[top - 4][c] == b'.' {
                    g[top - 4][c] = b'=';
                }
                g[top - 5][c] = b'*';
            }
        } else {
            // Pickups along the ground.
            for c in (x + 1..end.saturating_sub(1)).step_by(3) {
                if g[top - 1][c] == b'.' && g[top - 2][c] == b'.' {
                    g[top - 2][c] = b'*';
                }
            }
        }
        x = end;
    }
    // A flat run-out with the goal.
    for c in x..x + 8 {
        fill(&mut g, c, top);
    }
    g[top - 1][x + 5] = b'G';
    let width = x + 8;
    g.into_iter()
        .map(|mut r| {
            r.truncate(width);
            String::from_utf8_lossy(&r).into_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_level() {
        let p = |seed| platformer(seed, Size::Medium, Difficulty::Hard);
        assert_eq!(p(7), p(7));
        assert_ne!(p(7), p(8));
    }

    #[test]
    fn platformer_has_start_and_goal_and_no_long_gaps() {
        for seed in 1..40 {
            let m = platformer(seed, Size::Medium, Difficulty::Hard);
            let g: Vec<&[u8]> = m.iter().map(|r| r.as_bytes()).collect();
            assert_eq!(g.iter().flat_map(|r| r.iter()).filter(|&&b| b == b'P').count(), 1);
            assert_eq!(g.iter().flat_map(|r| r.iter()).filter(|&&b| b == b'G').count(), 1);
            let mut gap = 0;
            for (x, &c) in g[PLATFORMER_ROWS - 1].iter().enumerate() {
                if c == b'#' {
                    gap = 0;
                } else {
                    gap += 1;
                    assert!(gap <= 3, "seed {seed}: gap wider than 3 at {x}");
                }
            }
        }
    }
}

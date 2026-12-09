//! Template `physics` (decision 0672): a physics toy. Roll a ball through a generated course
//! of ramps, hinged seesaws and flaps, and spring pads to the goal. 2D side view on the
//! engine's own rigid bodies and joints (Rapier in `Dim2`), so the course moves for real.

use crate::level::Rng;
use crate::template::{Guess, SIDE, Slot, SlotKind, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};

pub static DEF: TemplateDef = TemplateDef {
    name: "physics",
    describe: "Physics toy, 2D side view: roll a ball through a course of ramps, hinged seesaws and\nflaps and spring pads to the goal before time runs out.",
    means: "2D side view on real physics: push a rolling ball (A/D, arrows, stick) over ramps, seesaws, flaps and spring pads to the goal",
    verb: "roll down the course and grab the",
    keywords: &[
        "physics",
        "marble",
        "ball",
        "roll",
        "rolling",
        "ramp",
        "ramps",
        "seesaw",
        "springs",
        "contraption",
    ],
    views: &[View::TwoD],
    kits: &["menus"],
    goal: "the autopilot rolls the ball to the goal before the time limit without losing every life",
    deaths: &["fall"],
    controls: "Arrows or A/D push the ball, in the air too. R restarts after a win or loss. F1 toggles the autopilot.",
    // No enemies: a mark the course never holds.
    readme: "",
    enemy_mark: 'e',
    sfx: &[("pickup", "coin"), ("bounce", "jump"), ("fall", "hurt"), ("won", "win"), ("lost", "lose")],
    counts: None,
    script: include_str!("game.ts"),
    slots,
    actions: &[],
    level,
    config,
    scene,
    proof_ticks,
};

static SLOTS: [Slot; 6] = [
    Slot::new("player", SIDE, "a shiny glass marble", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("pickup", SIDE, "a glowing star", [1.0, 0.8, 0.3], Guess::Reader),
    Slot::new("goal", SIDE, "a tall checkered goal flag", [0.9, 0.75, 0.3], Guess::Reader),
    Slot::new(
        "plank",
        SlotKind::Tile {
            seen: "from the front",
        },
        "polished wooden planks",
        [0.62, 0.45, 0.3],
        Guess::Theme(6),
    ),
    Slot::new(
        "spring",
        SIDE,
        "a springy bounce pad",
        [0.45, 0.95, 0.5],
        Guess::Text("a springy bounce pad"),
    ),
    Slot::new(
        "background",
        SlotKind::Backdrop,
        "a cosy workshop wall with pegboards",
        [0.0, 0.0, 0.0],
        Guess::Theme(7),
    ),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    course(seed, brief.size, brief.difficulty)
}

/// Pieces between the start and the goal.
fn pieces(map: &[String]) -> usize {
    map.iter()
        .flat_map(|r| r.bytes())
        .filter(|&b| b == b'\\' || b == b'h' || b == b's' || b == b'|')
        .count()
}

/// Seconds on the clock: half a second per column at a slow roll, a little per piece, and a
/// margin.
fn time_limit(map: &[String]) -> f64 {
    let cols = map.first().map_or(0, |r| r.len());
    (cols as f64 * 0.5 + pieces(map) as f64 * 0.2 + 20.0).round()
}

fn config(brief: &Brief, map: &[String]) -> Value {
    let lives = match brief.difficulty {
        Difficulty::Easy => 5,
        Difficulty::Normal | Difficulty::Hard => 3,
    };
    // Tuned 2026-12-06 (decision 0672): a 0.35 m ball of density 1 under 12 m/s² reaches
    // 3 m/s on a flat in about a second with 1.6 N, and still steers in the air.
    json!({
        "lives": lives, "timeLimit": time_limit(map),
        "gravity": 12.0, "ballRadius": 0.35, "push": 1.6, "maxSpeed": 6.0,
        "springStiffness": 220.0, "springDamping": 0.0, "bounce": 0.2,
    })
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, _) = colors(brief);
    let h = map.len() as f64;
    ops.push(resource(
        "PhysicsSettings",
        json!({"gravity": {"x": 0.0, "y": -12.0, "z": 0.0}, "mode": "Dim2"}),
    ));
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

/// The kinds of piece between the flats.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Piece {
    Ramp,
    Seesaw,
    Flap,
    Spring,
}

/// Course rows from top to bottom; one tile is one meter. Legend:
/// `_` plank (its top is the top of the cell), `\` ramp (a run of them, stepping down one row
/// every few cells, is one sloped plank from the top-left of its first cell to the
/// bottom-right of its last), `h` seesaw (a run is one plank on a hinge), `|` flap (a column
/// is one plank hanging on a hinge from its top), `s` spring pad (a run is one pad), `#` solid
/// block, `*` pickup, `P` ball start, `G` goal, `.` air. The ball rolls in the row above a
/// plank.
fn course(seed: u64, size: Size, difficulty: Difficulty) -> Vec<String> {
    let count = match size {
        Size::Small => 6,
        Size::Medium => 9,
        Size::Large => 12,
    };
    // Cells per row of a ramp: 3 is about 18 degrees, 2 about 27.
    let (steep, springs) = match difficulty {
        Difficulty::Easy => (3, 1),
        Difficulty::Normal => (3, 2),
        Difficulty::Hard => (2, 2),
    };
    let mut rng = Rng::new(seed);
    // Every course has each kind; the rest are drawn, and a ramp always comes first so the
    // ball is rolling before the first moving piece.
    let mut list = vec![Piece::Seesaw, Piece::Flap];
    list.extend(std::iter::repeat_n(Piece::Spring, springs));
    while list.len() + 1 < count {
        list.push(match rng.range(0, 9) {
            0..=3 => Piece::Ramp,
            4..=5 => Piece::Seesaw,
            6..=8 => Piece::Flap,
            _ => Piece::Spring,
        });
    }
    // Fisher-Yates with the seeded generator.
    for i in (1..list.len()).rev() {
        let j = rng.range(0, i as i64) as usize;
        list.swap(i, j);
    }
    list.insert(0, Piece::Ramp);

    // Rows needed: a ramp drops at most 2, a seesaw 1, a spring 2 (its pit 3 below).
    let rows = 3 + list.len() * 2 + 4;
    let cols = 6 + list.len() * 10 + 10;
    let mut g = vec![vec![b'.'; cols]; rows];
    let mut r = 3usize;
    let mut c = 0usize;
    let flat = |g: &mut Vec<Vec<u8>>, r: usize, c: &mut usize, n: usize| {
        for _ in 0..n {
            g[r][*c] = b'_';
            *c += 1;
        }
    };
    // Start: a back wall, the ball and a short flat.
    g[r - 1][0] = b'#';
    g[r - 2][0] = b'#';
    g[r - 1][2] = b'P';
    flat(&mut g, r, &mut c, 5);
    for piece in list {
        match piece {
            Piece::Ramp => {
                let drop = rng.range(1, 2) as usize;
                for i in 0..drop {
                    for k in 0..steep {
                        g[r + i][c] = b'\\';
                        if k == steep / 2 {
                            g[r + i - 1][c] = b'*';
                        }
                        c += 1;
                    }
                }
                r += drop;
                flat(&mut g, r, &mut c, 2);
            }
            Piece::Seesaw => {
                // Hinged right of its middle, so it rests level and tips once the ball is
                // past the hinge, then drops it one row onto the next flat.
                for _ in 0..4 {
                    g[r][c] = b'h';
                    c += 1;
                }
                g[r - 1][c - 3] = b'*';
                r += 1;
                flat(&mut g, r, &mut c, 3);
            }
            Piece::Flap => {
                g[r][c] = b'_';
                g[r][c + 1] = b'_';
                g[r - 1][c + 1] = b'|';
                g[r - 2][c + 1] = b'|';
                g[r - 1][c + 3] = b'*';
                c += 2;
                flat(&mut g, r, &mut c, 3);
            }
            Piece::Spring => {
                // A walled pit three rows deep with the pad at its floor; the next flat is
                // two rows below this one, past the pit.
                for d in 0..=3 {
                    g[r + d][c - 1] = b'#';
                }
                for k in 0..3 {
                    g[r + 3][c + k] = b's';
                }
                // The far wall reaches up to the next flat, so a low throw cannot slip
                // under it.
                g[r + 3][c + 3] = b'#';
                g[r + 2][c + 3] = b'#';
                g[r][c + 1] = b'*';
                c += 4;
                r += 2;
                flat(&mut g, r, &mut c, 3);
            }
        }
    }
    // The goal on a flat run-out with an end wall.
    flat(&mut g, r, &mut c, 7);
    g[r - 1][c - 3] = b'G';
    g[r - 1][c - 1] = b'#';
    g[r - 2][c - 1] = b'#';
    // Trim to the course plus two empty rows below its lowest cell.
    let last = g.iter().rposition(|row| row.iter().any(|&b| b != b'.')).unwrap_or(0);
    g.truncate((last + 3).min(rows));
    g.into_iter()
        .map(|mut row| {
            row.truncate(c);
            String::from_utf8_lossy(&row).into_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(m: &[String], b: u8) -> usize {
        m.iter().flat_map(|r| r.bytes()).filter(|&x| x == b).count()
    }

    #[test]
    fn same_seed_same_course() {
        let p = |seed| course(seed, Size::Medium, Difficulty::Hard);
        assert_eq!(p(7), p(7));
        assert_ne!(p(7), p(8));
    }

    #[test]
    fn every_course_has_each_piece_a_start_and_a_goal() {
        for seed in 1..60 {
            for size in [Size::Small, Size::Medium, Size::Large] {
                for d in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
                    let m = course(seed, size, d);
                    assert_eq!(all(&m, b'P'), 1, "seed {seed}");
                    assert_eq!(all(&m, b'G'), 1, "seed {seed}");
                    for b in *b"\\h|s*" {
                        assert!(all(&m, b) > 0, "seed {seed}: no {}", b as char);
                    }
                    let w = m[0].len();
                    assert!(m.iter().all(|r| r.len() == w), "seed {seed}: ragged");
                    // Two empty rows under the lowest piece: falling is noticed below them.
                    assert!(m[m.len() - 1].bytes().all(|b| b == b'.'));
                }
            }
        }
    }
}

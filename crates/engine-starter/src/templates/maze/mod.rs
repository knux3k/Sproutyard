//! Template `maze` (decision 0150): walk a maze, collect every pickup while enemies wander,
//! then reach the goal. 2D (top-down sprites) or 3D (models, shadows, glow).

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, TOP, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub static DEF: TemplateDef = TemplateDef {
    name: "maze",
    describe: "Walk a maze, collect every pickup while enemies wander, then reach the goal.\n2D (top-down sprites) or 3D (models, shadows, glow).",
    means: "move in four directions (WASD, arrows or left stick), collect every pickup while enemies wander, then reach the goal; 2D top-down or 3D",
    verb: "collect all the",
    keywords: &[],
    views: &[View::TwoD, View::ThreeD],
    kits: &["menus"],
    goal: "the autopilot collects every pickup and reaches the goal without losing every life",
    deaths: &["caught"],
    controls: "Arrows or WASD move. R restarts after a win or loss. F1 toggles the autopilot.",
    readme: "",
    enemy_mark: 'G',
    sfx: &[("pickup", "coin"), ("goal_open", "power-up"), ("caught", "hurt"), ("won", "win"), ("lost", "lose")],
    counts: Some(counts),
    script: include_str!("game.ts"),
    slots,
    actions: &[(
        "move_y",
        &[
            ("key:KeyW", 1.0),
            ("key:KeyS", -1.0),
            ("key:ArrowUp", 1.0),
            ("key:ArrowDown", -1.0),
            ("axis:LeftStickY", 1.0),
        ],
    )],
    level,
    config,
    scene,
    proof_ticks,
};

const WALL_TILE: SlotKind = SlotKind::Tile {
    seen: "from directly above",
};

static SLOTS_2D: [Slot; 6] = [
    Slot::new("player", TOP, "a small brave explorer", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("enemy", TOP, "a grumpy wandering ghost", [1.0, 0.3, 0.35], Guess::Reader),
    Slot::new("pickup", TOP, "a shiny gem", [1.0, 0.8, 0.3], Guess::Reader),
    Slot::new("goal", TOP, "a glowing exit door", [0.9, 0.75, 0.3], Guess::Reader),
    Slot::new("wall", WALL_TILE, "a mossy stone wall", [0.35, 0.4, 0.45], Guess::Theme(5)),
    Slot::new("floor", WALL_TILE, "a dusty stone floor", [0.12, 0.13, 0.16], Guess::Theme(6)),
];

const fn model(height_m: f64, max_triangles: u64) -> SlotKind {
    SlotKind::Model {
        height_m,
        max_triangles,
    }
}

static SLOTS_3D: [Slot; 5] = [
    Slot::new("player", model(0.9, 8000), "a small brave explorer", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("enemy", model(0.9, 8000), "a grumpy wandering ghost", [1.0, 0.3, 0.35], Guess::Reader),
    Slot::new("pickup", model(0.55, 4000), "a shiny gem", [1.0, 0.8, 0.3], Guess::Reader),
    Slot::new("goal", model(1.4, 8000), "a glowing exit door", [0.9, 0.75, 0.3], Guess::Reader),
    Slot::new("wall", model(1.0, 2000), "a square mossy stone wall block", [0.35, 0.4, 0.45], Guess::BlockOf(5)),
];

fn slots(view: View) -> &'static [Slot] {
    match view {
        View::TwoD => &SLOTS_2D,
        View::ThreeD => &SLOTS_3D,
    }
}

/// Pickups and enemies a maze has unless the brief sets `pickup_count` and `enemy_count`.
fn counts(size: Size, difficulty: Difficulty) -> (usize, usize) {
    let pickups = match size {
        Size::Small => 5,
        Size::Medium => 7,
        Size::Large => 9,
    };
    let base = match difficulty {
        Difficulty::Easy => 1,
        Difficulty::Normal => 2,
        Difficulty::Hard => 3,
    };
    (pickups, base + usize::from(size == Size::Large))
}

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    maze(
        seed,
        brief.size,
        brief.difficulty,
        brief.pickup_count.map(|n| n as usize),
        brief.enemy_count.map(|n| n as usize),
    )
}

fn config(brief: &Brief, _map: &[String]) -> Value {
    let (lives, enemy_step) = match brief.difficulty {
        Difficulty::Easy => (5, 14),
        Difficulty::Normal => (3, 12),
        Difficulty::Hard => (3, 10),
    };
    json!({
        "view": if brief.view == View::ThreeD { "3d" } else { "2d" },
        "lives": lives, "playerStep": 8, "enemyStep": enemy_step, "enemyDelay": 1.5,
    })
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, accent) = colors(brief);
    let (w, h) = (map[0].len() as f64, map.len() as f64);
    if brief.view == View::TwoD {
        let height = (h + 1.5).max((w + 1.0) * 9.0 / 16.0);
        ops.push(entity(
            1,
            "camera",
            json!({"Camera": {"clear_color": rgba(bg), "projection": {"Orthographic": {"far": 100.0, "height": height, "near": 0.1}}}, "Transform": transform(0.0, 0.0, 10.0)}),
        ));
        return;
    }
    // Frame the whole maze from above and to the south at 16:9.
    let tan_half_v = (22.5f64).to_radians().tan();
    let tan_half_h = tan_half_v * 16.0 / 9.0;
    let d = ((w / 2.0 + 1.0) / tan_half_h).max((h / 2.0 + 1.5) / tan_half_v) * 1.08;
    let pitch = 66f64.to_radians();
    let (cy, cz) = (
        (d * pitch.sin() * 100.0).round() / 100.0,
        (d * pitch.cos() * 100.0).round() / 100.0,
    );
    let sky = [bg[0] * 0.5 + 0.35, bg[1] * 0.5 + 0.38, bg[2] * 0.5 + 0.45];
    ops.push(resource(
        "AmbientLight",
        json!({"color": rgba(sky), "intensity": 0.2}),
    ));
    ops.push(resource("SkyLight", json!({"sky": rgba(sky), "ground": rgba([bg[0] + 0.05, bg[1] + 0.04, bg[2] + 0.03]), "intensity": 0.6})));
    ops.push(resource(
        "Shadows",
        json!({"distance": (w.max(h) * 0.75).ceil(), "resolution": 2048, "softness": 1.5}),
    ));
    ops.push(resource("ToneMapping", json!({"exposure": 1.0})));
    ops.push(resource("Bloom", json!({"intensity": 0.15, "threshold": 1.0})));
    let mut cam = json!({
        "Camera": {"clear_color": rgba(bg), "projection": {"Perspective": {"far": 200.0, "fov_y_degrees": 45.0, "near": 0.1}}},
        "LookAt": {"target": {"x": 0.0, "y": 0.0, "z": 0.3}, "up": {"x": 0.0, "y": 1.0, "z": 0.0}},
        "Transform": transform(0.0, cy, cz),
    });
    cam["Transform"]["translation"]["z"] = json!(cz);
    ops.push(entity(1, "camera", cam));
    ops.push(entity(
        2,
        "sun",
        json!({"DirectionalLight": {"color": rgba([1.0, 0.95, 0.85]), "direction": {"x": 0.35, "y": -1.0, "z": -0.45}, "illuminance": 1.6}}),
    ));
    let floor = [0, 1, 2].map(|i| bg[i] * 0.5 + accent[i] * 0.12 + 0.07);
    let mut plane = transform(0.0, 0.0, 0.0);
    plane["scale"] = json!({"x": w + 2.0, "y": 1.0, "z": h + 2.0});
    ops.push(entity(
        6,
        "floor",
        json!({"Transform": plane, "Model": {"asset": "primitive:plane"}, "Material": {"base_color": rgba(floor), "metallic": 0.0, "roughness": 0.9}}),
    ));
}

/// Three minutes is far more than any maze needs.
fn proof_ticks(_brief: &Brief, _map: &[String]) -> u64 {
    60 * 180
}

/// Maze legend: `#` wall, `.` floor, `P` player start, `G` enemy start, `*` pickup, `E` goal.
/// Exactly `pickups` and `enemies` when given (the brief's counts).
pub(crate) fn maze(
    seed: u64,
    size: Size,
    difficulty: Difficulty,
    pickups: Option<usize>,
    enemies: Option<usize>,
) -> Vec<String> {
    let (cw, ch) = match size {
        Size::Small => (7, 5),
        Size::Medium => (9, 6),
        Size::Large => (12, 7),
    };
    let (w, h) = (cw * 2 + 1, ch * 2 + 1);
    let mut g = vec![vec![b'#'; w]; h];
    let mut rng = Rng::new(seed);

    // Perfect maze: depth-first carving from the top-left cell.
    let mut seen = vec![vec![false; cw]; ch];
    let mut stack = vec![(0usize, 0usize)];
    seen[0][0] = true;
    g[1][1] = b'.';
    while let Some(&(cx, cy)) = stack.last() {
        let mut next = Vec::new();
        for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (cx as i64 + dx, cy as i64 + dy);
            if nx >= 0
                && ny >= 0
                && (nx as usize) < cw
                && (ny as usize) < ch
                && !seen[ny as usize][nx as usize]
            {
                next.push((nx as usize, ny as usize));
            }
        }
        if next.is_empty() {
            stack.pop();
            continue;
        }
        let (nx, ny) = next[rng.range(0, next.len() as i64 - 1) as usize];
        seen[ny][nx] = true;
        g[ny * 2 + 1][nx * 2 + 1] = b'.';
        g[cy + ny + 1][cx + nx + 1] = b'.';
        stack.push((nx, ny));
    }

    // Loops, so enemies can be walked around.
    let loops = match difficulty {
        Difficulty::Easy => 30,
        Difficulty::Normal => 20,
        Difficulty::Hard => 12,
    };
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            if g[y][x] != b'#' {
                continue;
            }
            let horizontal =
                g[y][x - 1] == b'.' && g[y][x + 1] == b'.' && g[y - 1][x] == b'#' && g[y + 1][x] == b'#';
            let vertical =
                g[y - 1][x] == b'.' && g[y + 1][x] == b'.' && g[y][x - 1] == b'#' && g[y][x + 1] == b'#';
            if (horizontal || vertical) && rng.chance(loops) {
                g[y][x] = b'.';
            }
        }
    }

    let start = (1usize, 1usize);
    g[start.1][start.0] = b'P';
    let dist = bfs(&g, start);
    let open: Vec<(usize, usize)> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| g[y][x] == b'.' && dist[y][x] != usize::MAX)
        .collect();
    // Goal: the farthest cell from the start.
    // A maze always has floor: the start cell at least.
    let goal = open
        .iter()
        .copied()
        .max_by_key(|&(x, y)| (dist[y][x], x, y))
        .unwrap_or(start);
    g[goal.1][goal.0] = b'E';

    let pickups = pickups.unwrap_or_else(|| counts(size, difficulty).0);
    let enemies = enemies.unwrap_or_else(|| counts(size, difficulty).1);

    // Spread pickups and enemies: each new one is the cell farthest (in a straight line)
    // from everything placed so far; enemies also keep their distance from the start.
    let mut placed = vec![start, goal];
    let mut pick = |g: &mut Vec<Vec<u8>>, mark: u8, min_start: usize, rng: &mut Rng| {
        let candidates: Vec<(usize, usize)> = open
            .iter()
            .copied()
            .filter(|&(x, y)| g[y][x] == b'.' && dist[y][x] >= min_start)
            .collect();
        let best = candidates
            .iter()
            .map(|&(x, y)| {
                let d = placed
                    .iter()
                    .map(|&(px, py)| x.abs_diff(px).pow(2) + y.abs_diff(py).pow(2))
                    .min()
                    .unwrap_or(0);
                // A little noise breaks ties differently per seed.
                (d * 8 + (rng.next_u64() % 5) as usize, (x, y))
            })
            .max();
        if let Some((_, (x, y))) = best {
            g[y][x] = mark;
            placed.push((x, y));
        }
    };
    for _ in 0..pickups {
        pick(&mut g, b'*', 2, &mut rng);
    }
    for _ in 0..enemies {
        pick(&mut g, b'G', 8, &mut rng);
    }
    g.into_iter()
        .map(|r| String::from_utf8_lossy(&r).into_owned())
        .collect()
}

fn bfs(g: &[Vec<u8>], from: (usize, usize)) -> Vec<Vec<usize>> {
    let (w, h) = (g[0].len(), g.len());
    let mut d = vec![vec![usize::MAX; w]; h];
    let mut q = VecDeque::from([from]);
    d[from.1][from.0] = 0;
    while let Some((x, y)) = q.pop_front() {
        for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
            if nx < w && ny < h && g[ny][nx] != b'#' && d[ny][nx] == usize::MAX {
                d[ny][nx] = d[y][x] + 1;
                q.push_back((nx, ny));
            }
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mazes_are_connected_and_have_every_piece() {
        for seed in 1..40 {
            for size in [Size::Small, Size::Medium, Size::Large] {
                let m = maze(seed, size, Difficulty::Normal, None, None);
                let g: Vec<Vec<u8>> = m.iter().map(|r| r.as_bytes().to_vec()).collect();
                let count = |c: u8| g.iter().flatten().filter(|&&b| b == c).count();
                assert_eq!(count(b'P'), 1);
                assert_eq!(count(b'E'), 1);
                assert!(count(b'*') >= 5);
                assert!(count(b'G') >= 2);
                let d = bfs(&g, (1, 1));
                for (y, row) in g.iter().enumerate() {
                    for (x, &c) in row.iter().enumerate() {
                        if c != b'#' {
                            assert_ne!(d[y][x], usize::MAX, "seed {seed}: ({x},{y}) unreachable");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn same_seed_same_maze() {
        let m = |seed| maze(seed, Size::Medium, Difficulty::Hard, None, None);
        assert_eq!(m(7), m(7));
        assert_ne!(m(7), m(8));
    }
}

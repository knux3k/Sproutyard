//! Template `puzzle` (decision 0738): a grid puzzle. Push every crate onto a target mark on a
//! walled board, one tile a move, nothing but a push (no pulling), with undo. 3D, seen from
//! above. The level is made backwards from the solved board by random pulls and then solved
//! by a search, so every level is proven winnable and its move count (`par`) is known.
//!
//! C view: the board is a `u8` array indexed `z * w + x`, a state is the crate cells packed
//! one byte each into a `u64` plus the player's cell, and the search keeps its visited states
//! in one map and a queue of keys, like a hand-written BFS over a hash table of structs.

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};

/// A multiply-and-fold hasher for the search's `u64` keys (the default one is built to resist
/// attackers; these keys are our own). Lookup only: the search never iterates the map.
#[derive(Default)]
struct KeyHash(u64);

impl Hasher for KeyHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (v ^ (v >> 29)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

pub static DEF: TemplateDef = TemplateDef {
    name: "puzzle",
    describe: "Grid puzzle, 3D from above: push every crate onto a target; a solver proves each level.",
    means: "3D from above: push crates onto targets",
    verb: "push all the",
    keywords: &["puzzle", "sokoban", "crates", "crate", "boxes", "warehouse"],
    views: &[View::ThreeD],
    kits: &["menus"],
    goal: "the autopilot plays the solver's move list and every crate ends on a target",
    deaths: &[],
    controls: "WASD, arrows or the left stick move one tile and push the crate in front; Z or pad West undoes the last move. R restarts. F1 toggles the autopilot.",
    readme: "\n## Board\n\nThe map legend: `#` wall, `.` floor, `t` target, `*` crate, `@` where you start (`+` when that tile is a target). You push one crate at a time and cannot pull; a crate stuck in a corner can only be fixed by undo (`Z`) or restart (`R`). `solution` in CONFIG is the solver's move list (`u` north, `d` south, `l` west, `r` east) and `par` its length: the autopilot plays it, so every level is proven winnable. The solver is push-optimal, not move-optimal, so a person may beat `par`.\n",
    // The crates are on the map as `*`, but they are the puzzle, not enemies.
    enemy_mark: '\0',
    sfx: &[("placed", "coin"), ("push", "jump"), ("won", "win")],
    counts: None,
    script: include_str!("game.ts"),
    slots,
    actions: &[
        (
            "move_y",
            &[
                ("key:KeyW", 1.0),
                ("key:KeyS", -1.0),
                ("key:ArrowUp", 1.0),
                ("key:ArrowDown", -1.0),
                ("axis:LeftStickY", 1.0),
            ],
        ),
        ("undo", &[("key:KeyZ", 1.0), ("pad:West", 1.0)]),
    ],
    level,
    config,
    scene,
    proof_ticks,
};

const fn model(height_m: f64, max_triangles: u64) -> SlotKind {
    SlotKind::Model {
        height_m,
        max_triangles,
    }
}

static SLOTS: [Slot; 2] = [
    Slot::new("player", model(0.9, 6000), "a little round warehouse robot", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("pickup", model(0.85, 3000), "a sturdy wooden crate", [0.75, 0.5, 0.25], Guess::Reader),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

/// Ticks between two moves of the autopilot (and the repeat of a held key).
const MOVE_TICKS: u64 = 6;

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    board(seed, brief.size, brief.difficulty).map
}

fn config(brief: &Brief, map: &[String]) -> Value {
    let solution = solve_map(map).map(|s| s.moves).unwrap_or_default();
    json!({
        "solution": solution, "par": solution.len(), "moveTicks": MOVE_TICKS,
        "targets": map.iter().flat_map(|r| r.bytes()).filter(|&b| b == b'*').count(),
        "difficulty": format!("{:?}", brief.difficulty).to_lowercase(),
    })
}

/// The autopilot plays one move every `MOVE_TICKS`; room for the title banner and slack.
fn proof_ticks(_brief: &Brief, map: &[String]) -> u64 {
    let moves = solve_map(map).map_or(0, |s| s.moves.len() as u64);
    moves * MOVE_TICKS + 120
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, accent) = colors(brief);
    let (w, h) = (map[0].len() as f64, map.len() as f64);
    // The whole board in view from the south, 62 degrees down.
    let tan_half_v = (22.5f64).to_radians().tan();
    let tan_half_h = tan_half_v * 16.0 / 9.0;
    let d = ((w / 2.0 + 0.5) / tan_half_h).max((h / 2.0 + 1.5) / tan_half_v) * 1.05;
    let pitch = 62f64.to_radians();
    let (cy, cz) = (
        (d * pitch.sin() * 100.0).round() / 100.0,
        (d * pitch.cos() * 100.0).round() / 100.0,
    );
    let sky = [bg[0] * 0.5 + 0.35, bg[1] * 0.5 + 0.38, bg[2] * 0.5 + 0.45];
    ops.push(resource("AmbientLight", json!({"color": rgba(sky), "intensity": 0.25})));
    ops.push(resource("SkyLight", json!({"sky": rgba(sky), "ground": rgba([bg[0] + 0.05, bg[1] + 0.04, bg[2] + 0.03]), "intensity": 0.6})));
    ops.push(resource(
        "Shadows",
        json!({"distance": (w.max(h) * 0.8).ceil(), "resolution": 2048, "softness": 1.5}),
    ));
    ops.push(resource("ToneMapping", json!({"exposure": 1.0})));
    ops.push(resource("Bloom", json!({"intensity": 0.15, "threshold": 1.0})));
    ops.push(entity(
        1,
        "camera",
        json!({
            "Camera": {"clear_color": rgba(bg), "projection": {"Perspective": {"far": 200.0, "fov_y_degrees": 45.0, "near": 0.1}}},
            "LookAt": {"target": {"x": 0.0, "y": 0.0, "z": 0.3}, "up": {"x": 0.0, "y": 1.0, "z": 0.0}},
            "Transform": transform(0.0, cy, cz),
        }),
    ));
    ops.push(entity(
        2,
        "sun",
        json!({"DirectionalLight": {"color": rgba([1.0, 0.95, 0.85]), "direction": {"x": 0.35, "y": -1.0, "z": -0.45}, "illuminance": 1.6}}),
    ));
    let floor = [0, 1, 2].map(|i| bg[i] * 0.8 + accent[i] * 0.04 + 0.05);
    let mut slab = transform(0.0, -0.1, 0.0);
    slab["scale"] = json!({"x": w, "y": 0.2, "z": h});
    ops.push(entity(
        6,
        "floor",
        json!({"Transform": slab, "Model": {"asset": "primitive:cube"},
               "Material": {"base_color": rgba(floor), "metallic": 0.0, "roughness": 0.9}}),
    ));
}

// ---------------------------------------------------------------------------------------
// The board and its solver

/// Moves as (dx, dz, letter): north is -z, like the map rows.
const DIRS: [(i32, i32, char); 4] = [(0, -1, 'u'), (0, 1, 'd'), (-1, 0, 'l'), (1, 0, 'r')];

/// A generated level: the map rows, and how many pushes its solution has.
pub(crate) struct Board {
    pub map: Vec<String>,
    pub pushes: usize,
}

/// The solver's answer: the move letters and how many of them push.
pub(crate) struct Solution {
    pub moves: String,
    pub pushes: usize,
}

/// Floor plan, crates and player read from a map (`#` wall, `.` floor, `t` target, `*` crate,
/// `@` player, `+` player standing on a target).
struct Grid {
    w: usize,
    h: usize,
    wall: Vec<bool>,
    targets: Vec<u8>,
    crates: Vec<u8>,
    player: u8,
    /// The cell next to each cell in the four `DIRS`, or `NONE` off the board: a table, so the
    /// search does no division.
    near: Vec<[u8; 4]>,
}

const NONE: u8 = u8::MAX;

fn parse(map: &[String]) -> Option<Grid> {
    let h = map.len();
    let w = map.first()?.len();
    if w * h > 255 || map.iter().any(|r| r.len() != w) {
        return None;
    }
    let mut g = Grid { w, h, wall: vec![false; w * h], targets: Vec::new(), crates: Vec::new(), player: 0, near: Vec::new() };
    let mut seen_player = false;
    for (z, row) in map.iter().enumerate() {
        for (x, b) in row.bytes().enumerate() {
            let i = (z * w + x) as u8;
            match b {
                b'#' => g.wall[z * w + x] = true,
                b't' => g.targets.push(i),
                b'*' => g.crates.push(i),
                b'@' | b'+' => {
                    g.player = i;
                    seen_player = true;
                    if b == b'+' {
                        g.targets.push(i);
                    }
                }
                _ => {}
            }
        }
    }
    for i in 0..w * h {
        let mut row = [NONE; 4];
        for (k, d) in DIRS.iter().enumerate() {
            let x = (i % w).checked_add_signed(d.0 as isize);
            let z = (i / w).checked_add_signed(d.1 as isize);
            if let (Some(x), Some(z)) = (x, z)
                && x < w
                && z < h
            {
                row[k] = (z * w + x) as u8;
            }
        }
        g.near.push(row);
    }
    (seen_player && g.crates.len() == g.targets.len() && g.crates.len() <= 6).then_some(g)
}

impl Grid {
    /// The cell one step from `i` in `dir`, or `None` outside the board.
    fn step(&self, i: u8, (dx, dz, _): (i32, i32, char)) -> Option<u8> {
        let k = DIRS.iter().position(|d| (d.0, d.1) == (dx, dz))?;
        Some(self.near[i as usize][k]).filter(|&n| n != NONE)
    }

    /// A cell no crate can leave (walls on two sides at a right angle) that is not a target:
    /// a crate pushed there can never reach a target, so the search drops that push.
    fn dead_corner(&self, i: u8) -> bool {
        if self.targets.contains(&i) {
            return false;
        }
        let wall = |d| self.step(i, d).is_none_or(|n| self.wall[n as usize]);
        let (u, d, l, r) = (wall(DIRS[0]), wall(DIRS[1]), wall(DIRS[2]), wall(DIRS[3]));
        (u || d) && (l || r)
    }

    /// Cells the player can walk to from `from` without crossing a wall or a crate (a
    /// 256-entry array on the stack: no allocation in the search's inner loop).
    fn reach(&self, from: u8, crates: &[u8]) -> [bool; 256] {
        let mut seen = [false; 256];
        let mut stack = [0u8; 256];
        let mut top = 1;
        stack[0] = from;
        seen[from as usize] = true;
        while top > 0 {
            top -= 1;
            let c = stack[top];
            for n in self.near[c as usize] {
                if n != NONE && !seen[n as usize] && !self.wall[n as usize] && !crates.contains(&n) {
                    seen[n as usize] = true;
                    stack[top] = n;
                    top += 1;
                }
            }
        }
        seen
    }

    /// The shortest walk from `from` to `to` over free cells, as move letters.
    fn walk(&self, from: u8, to: u8, crates: &[u8]) -> Option<String> {
        let mut prev: Vec<Option<(u8, char)>> = vec![None; self.w * self.h];
        let mut queue = VecDeque::from([from]);
        let mut seen = vec![false; self.w * self.h];
        seen[from as usize] = true;
        while let Some(c) = queue.pop_front() {
            if c == to {
                let mut out = Vec::new();
                let mut at = c;
                while let Some((p, l)) = prev[at as usize] {
                    out.push(l);
                    at = p;
                }
                return Some(out.into_iter().rev().collect());
            }
            for d in DIRS {
                if let Some(n) = self.step(c, d)
                    && !seen[n as usize]
                    && !self.wall[n as usize]
                    && !crates.contains(&n)
                {
                    seen[n as usize] = true;
                    prev[n as usize] = Some((c, d.2));
                    queue.push_back(n);
                }
            }
        }
        None
    }
}

/// Packs sorted crate cells, one byte each, with the player's (normalised) cell on top.
fn pack(player: u8, crates: &[u8]) -> u64 {
    crates
        .iter()
        .enumerate()
        .fold(u64::from(player) << 56, |k, (i, &c)| k | (u64::from(c) << (8 * i)))
}

/// Largest state count the search visits before it gives up on a level.
const STATE_CAP: usize = 15_000;

/// Breadth-first search over pushes. A state is the crates and the lowest cell the player can
/// reach, so walking around costs nothing in the search; the walks are filled in afterwards.
fn solve(g: &Grid) -> Option<Solution> {
    let mut start = g.crates.clone();
    start.sort_unstable();
    let mut goal = g.targets.clone();
    goal.sort_unstable();
    let low = |crates: &[u8], at: u8| g.reach(at, crates).iter().position(|&r| r).map_or(at, |i| i as u8);
    let first = pack(low(&start, g.player), &start);
    // key -> (parent key, the crate's cell before the push, direction index)
    let mut seen: HashMap<u64, (u64, u8, u8), BuildHasherDefault<KeyHash>> = HashMap::default();
    seen.insert(first, (first, 0, 0));
    let mut queue = VecDeque::from([(first, start.clone(), g.player)]);
    let mut end: Option<u64> = None;
    if start == goal {
        end = Some(first);
    }
    while end.is_none() {
        let Some((key, crates, at)) = queue.pop_front() else { break };
        let reach = g.reach(at, &crates);
        for (ci, &c) in crates.iter().enumerate() {
            for (di, d) in DIRS.iter().enumerate() {
                // The player stands opposite the push direction and the cell beyond is free.
                let back = (-d.0, -d.1, ' ');
                let (Some(stand), Some(to)) = (g.step(c, back), g.step(c, *d)) else { continue };
                if !reach[stand as usize] || g.wall[to as usize] || crates.contains(&to) || g.dead_corner(to) {
                    continue;
                }
                let mut next = crates.clone();
                next[ci] = to;
                next.sort_unstable();
                let nk = pack(low(&next, c), &next);
                if seen.contains_key(&nk) {
                    continue;
                }
                seen.insert(nk, (key, c, di as u8));
                if next == goal {
                    end = Some(nk);
                    break;
                }
                if seen.len() > STATE_CAP {
                    return None;
                }
                queue.push_back((nk, next, c));
            }
            if end.is_some() {
                break;
            }
        }
    }
    // The pushes, last to first, then the walk to each one from the previous.
    let mut pushes: Vec<(u8, u8)> = Vec::new();
    let mut k = end?;
    while k != first {
        let &(parent, from, di) = seen.get(&k)?;
        pushes.push((from, di));
        k = parent;
    }
    pushes.reverse();
    let mut crates = start;
    let mut at = g.player;
    let mut moves = String::new();
    for &(from, di) in &pushes {
        let d = DIRS[di as usize];
        let stand = g.step(from, (-d.0, -d.1, ' '))?;
        moves.push_str(&g.walk(at, stand, &crates)?);
        moves.push(d.2);
        let to = g.step(from, d)?;
        if let Some(slot) = crates.iter_mut().find(|c| **c == from) {
            *slot = to;
        }
        at = from;
    }
    Some(Solution { moves, pushes: pushes.len() })
}

/// The solver's answer for a map.
pub(crate) fn solve_map(map: &[String]) -> Option<Solution> {
    solve(&parse(map)?)
}

/// Plays `moves` on the map the way the script does and says whether every crate ends on a
/// target (the check the tests make on the solver's answer).
#[cfg(test)]
pub(crate) fn replay(map: &[String], moves: &str) -> bool {
    let Some(g) = parse(map) else { return false };
    let mut crates = g.crates.clone();
    let mut at = g.player;
    for m in moves.chars() {
        let Some(d) = DIRS.iter().find(|d| d.2 == m) else { return false };
        let Some(n) = g.step(at, *d) else { return false };
        if g.wall[n as usize] {
            return false;
        }
        if let Some(ci) = crates.iter().position(|&c| c == n) {
            let Some(b) = g.step(n, *d) else { return false };
            if g.wall[b as usize] || crates.contains(&b) {
                return false;
            }
            crates[ci] = b;
        }
        at = n;
    }
    crates.sort_unstable();
    let mut goal = g.targets.clone();
    goal.sort_unstable();
    crates == goal
}

/// A level for a seed. Board sizes and crate counts by size; the difficulty sets how many
/// pushes the solution must take. Made backwards: crates start on the targets and the player
/// pulls them about at random, so a way back always exists; the search then checks it and
/// counts the pushes. The best of up to 24 tries is kept (the first to reach the minimum).
pub(crate) fn board(seed: u64, size: Size, difficulty: Difficulty) -> Board {
    let (w, h, n) = match size {
        Size::Small => (8usize, 8usize, 2usize),
        Size::Medium => (10, 9, 3),
        Size::Large => (10, 9, 4),
    };
    let want = match difficulty {
        Difficulty::Easy => 6,
        Difficulty::Normal => 11,
        // Hard keeps the hardest of all its tries.
        Difficulty::Hard => usize::MAX / 2,
    } + 3 * (n - 2);
    let mut best: Option<Board> = None;
    for attempt in 0..24u64 {
        let mut rng = Rng::new(seed.wrapping_mul(7919).wrapping_add(attempt));
        let Some(map) = backwards(&mut rng, w, h, n) else { continue };
        let Some(sol) = solve_map(&map) else { continue };
        let better = best.as_ref().is_none_or(|b| sol.pushes > b.pushes);
        if better {
            best = Some(Board { map, pushes: sol.pushes });
        }
        if sol.pushes >= want {
            break;
        }
    }
    best.unwrap_or_else(|| Board { map: fallback(), pushes: 3 })
}

/// A tiny level that is always solvable, for the case that no try worked (never seen).
fn fallback() -> Vec<String> {
    ["#####", "#@*t#", "#####"].iter().map(|s| (*s).to_string()).collect()
}

/// One try: a walled board with a few pillars, `n` targets and the pulls that scatter the crates.
fn backwards(rng: &mut Rng, w: usize, h: usize, n: usize) -> Option<Vec<String>> {
    let mut wall = vec![false; w * h];
    for x in 0..w {
        wall[x] = true;
        wall[(h - 1) * w + x] = true;
    }
    for z in 0..h {
        wall[z * w] = true;
        wall[z * w + w - 1] = true;
    }
    for _ in 0..(w * h / 14) {
        let x = rng.range(2, w as i64 - 3) as usize;
        let z = rng.range(2, h as i64 - 3) as usize;
        wall[z * w + x] = true;
    }
    let free: Vec<usize> = (0..w * h).filter(|&i| !wall[i]).collect();
    let pick = |rng: &mut Rng, taken: &[usize]| -> Option<usize> {
        for _ in 0..50 {
            let c = free[rng.range(0, free.len() as i64 - 1) as usize];
            if !taken.contains(&c) {
                return Some(c);
            }
        }
        None
    };
    let mut targets: Vec<usize> = Vec::new();
    for _ in 0..n {
        let c = pick(rng, &targets)?;
        targets.push(c);
    }
    let mut crates = targets.clone();
    let mut player = pick(rng, &crates)?;
    let at = |c: usize, (dx, dz, _): (i32, i32, char)| -> Option<usize> {
        let x = (c % w).checked_add_signed(dx as isize)?;
        let z = (c / w).checked_add_signed(dz as isize)?;
        (x < w && z < h).then_some(z * w + x)
    };
    let mut last = 0usize;
    for _ in 0..150 * n {
        // Keep going the same way most of the time: long pulls make crates travel.
        if !rng.chance(65) {
            last = rng.range(0, 3) as usize;
        }
        let d = DIRS[last];
        let Some(next) = at(player, d) else { continue };
        if wall[next] || crates.contains(&next) {
            continue;
        }
        // A pull: the crate behind the player follows into the cell the player leaves.
        let behind = at(player, (-d.0, -d.1, ' '));
        if let Some(ci) = behind.and_then(|b| crates.iter().position(|&c| c == b))
            && rng.chance(90)
        {
            crates[ci] = player;
        }
        player = next;
    }
    if crates.iter().any(|c| targets.contains(c)) {
        return None;
    }
    let mut rows = Vec::new();
    for z in 0..h {
        let mut row = String::new();
        for x in 0..w {
            let i = z * w + x;
            row.push(if wall[i] {
                '#'
            } else if crates.contains(&i) {
                '*'
            } else if i == player {
                if targets.contains(&i) { '+' } else { '@' }
            } else if targets.contains(&i) {
                't'
            } else {
                '.'
            });
        }
        rows.push(row);
    }
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(m: &[String], b: u8) -> usize {
        m.iter().flat_map(|r| r.bytes()).filter(|&x| x == b).count()
    }

    #[test]
    fn same_seed_same_level() {
        let a = board(7, Size::Medium, Difficulty::Normal).map;
        assert_eq!(a, board(7, Size::Medium, Difficulty::Normal).map);
        assert_ne!(a, board(8, Size::Medium, Difficulty::Normal).map);
    }

    /// Every level has its parts, a wall all round, and a solution that really wins.
    #[test]
    fn every_level_is_solved_by_its_own_move_list() {
        for seed in 1..4 {
            for size in [Size::Small, Size::Medium, Size::Large] {
                for diff in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
                    let b = board(seed, size, diff);
                    let m = &b.map;
                    let n = match size {
                        Size::Small => 2,
                        Size::Medium => 3,
                        Size::Large => 4,
                    };
                    assert_eq!(count(m, b'@') + count(m, b'+'), 1, "seed {seed}");
                    assert_eq!(count(m, b'*'), n, "seed {seed}");
                    assert_eq!(count(m, b't') + count(m, b'+'), n, "seed {seed}");
                    assert!(m[0].bytes().all(|c| c == b'#') && m[m.len() - 1].bytes().all(|c| c == b'#'));
                    let sol = solve_map(m).expect("a level the search cannot solve");
                    assert!(replay(m, &sol.moves), "seed {seed}: the moves do not win");
                    assert_eq!(sol.pushes, b.pushes);
                    assert!(sol.pushes >= 3, "seed {seed}: too easy ({} pushes)", sol.pushes);
                }
            }
        }
    }

    #[test]
    fn harder_levels_take_more_pushes() {
        let total = |d| (1..4).map(|s| board(s, Size::Medium, d).pushes).sum::<usize>();
        assert!(total(Difficulty::Hard) > total(Difficulty::Easy));
    }

    #[test]
    fn the_solver_refuses_a_stuck_board_and_replay_refuses_a_bad_walk() {
        // The crate sits in a corner: no push can reach the target.
        let stuck: Vec<String> = ["#####", "#*@t#", "#####"].iter().map(|s| (*s).to_string()).collect();
        assert!(solve_map(&stuck).is_none());
        let easy: Vec<String> = ["#####", "#@*t#", "#####"].iter().map(|s| (*s).to_string()).collect();
        assert_eq!(solve_map(&easy).map(|s| s.moves), Some("r".to_string()));
        assert!(!replay(&easy, "l"));
        assert!(!replay(&easy, "rr"));
    }
}

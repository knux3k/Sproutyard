//! Template `tower` (decision 0691): tower defence. Enemies walk a path from a gate to the
//! base; the player spends gold on towers beside the path (a cursor moved by stick or keys),
//! earns gold for every kill and holds out through every wave. 3D, seen from above, one tile a
//! metre. The enemies follow the path by distance travelled and the towers hit what is in
//! range: all in the script's state, no physics.

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};

pub static DEF: TemplateDef = TemplateDef {
    name: "tower",
    describe: "Tower defence, 3D from above: buy towers, stop every wave.",
    means: "3D from above: move a cursor, buy towers, stop waves walking a path",
    verb: "hold off every wave and earn the",
    keywords: &["tower", "towers", "defence", "defense", "creeps"],
    views: &[View::ThreeD],
    kits: &["menus"],
    goal: "the autopilot builds the stated placement and every wave is stopped before the base falls",
    deaths: &["leak"],
    controls: "WASD, arrows or the left stick move the cursor; Space or pad South buys the chosen tower there; Tab or the left trigger switches tower; X or pad West sells the one under the cursor; N or the right trigger calls the next wave early. R restarts after a win or loss. F1 toggles the autopilot.",
    readme: "\n## Waves and towers\n\nEnemies leave the gate (`S`) and walk the path (`=`) to the base (`B`); every one that arrives costs lives (`leak` in CONFIG). Towers go on open ground (`.`; `o` is rock): a `dart` tower is cheap and quick, a `cannon` is dear, slow and hurts everything near its target (`splash`). Every kill pays gold; every wave started pays `waveBonus`. The game is won when the last wave is dead and lost when the lives run out. `waves` lists grunts, runners and brutes per wave; `TOWERS` and `ENEMIES` hold the tuned numbers. `plan` is the autopilot's stated placement: the towers it buys, in order (`c` column, `r` row of the map). Selling gives back `sellBack` of the price.\n",
    // Enemies are not on the map: they come in waves (the README says how many).
    enemy_mark: '\0',
    sfx: &[("kill", "coin"), ("place", "power-up"), ("leak", "hurt"), ("won", "win"), ("lost", "lose")],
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
        ("place", &[("key:Space", 1.0), ("pad:South", 1.0)]),
        ("sell", &[("key:KeyX", 1.0), ("pad:West", 1.0)]),
        ("switch", &[("key:Tab", 1.0), ("pad:LeftTrigger2", 1.0)]),
        ("call", &[("key:KeyN", 1.0), ("pad:RightTrigger2", 1.0)]),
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

static SLOTS: [Slot; 3] = [
    Slot::new("player", model(1.2, 6000), "a stone watchtower with a glowing orb", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("enemy", model(0.8, 6000), "a creeping green slime", [0.45, 0.9, 0.3], Guess::Reader),
    Slot::new("pickup", model(0.4, 3000), "a shiny gold coin", [1.0, 0.8, 0.2], Guess::Reader),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    track(seed, brief.size)
}

/// Grunts, runners and brutes per wave.
fn waves(size: Size, difficulty: Difficulty) -> Vec<[u32; 3]> {
    let n = match size {
        Size::Small => 4,
        Size::Medium => 5,
        Size::Large => 6,
    };
    let (grunts, runners_from, brutes_from) = match difficulty {
        Difficulty::Easy => (4, 2, 3),
        Difficulty::Normal => (5, 1, 2),
        Difficulty::Hard => (6, 1, 2),
    };
    (0..n)
        .map(|i: u32| {
            let runners = if i >= runners_from { 2 * (i - runners_from + 1) } else { 0 };
            let brutes = if i >= brutes_from { i - brutes_from + 1 } else { 0 };
            [grunts + 2 * i, runners, brutes]
        })
        .collect()
}

fn config(brief: &Brief, map: &[String]) -> Value {
    let (lives, gold, hp_scale) = match brief.difficulty {
        Difficulty::Easy => (15, 220, 0.9),
        Difficulty::Normal => (10, 180, 1.0),
        Difficulty::Hard => (8, 160, 1.15),
    };
    let waves = waves(brief.size, brief.difficulty);
    let plan: Vec<Value> = placement(map, plan_length(brief.size))
        .into_iter()
        .map(|(c, r, kind)| json!({"c": c, "r": r, "kind": kind}))
        .collect();
    // Tuned 2026-12-11 (decision 0691): damage per second, range in tiles, price.
    json!({
        "waves": waves, "waveDelay": 6.0, "spawnEvery": 0.9, "waveBonus": 30, "sellBack": 0.7,
        "gold": gold, "lives": lives, "hpScale": hp_scale, "plan": plan,
        "TOWERS": {
            "dart": {"cost": 50, "range": DART_RANGE, "damage": 1.0, "every": 0.35},
            "cannon": {"cost": 110, "range": CANNON_RANGE, "damage": 4.0, "every": 1.2, "splash": 1.1},
        },
        "ENEMIES": {
            "grunt": {"hp": 5.0, "speed": 1.5, "reward": 9, "leak": 1, "size": 0.55},
            "runner": {"hp": 3.0, "speed": 2.8, "reward": 7, "leak": 1, "size": 0.4},
            "brute": {"hp": 24.0, "speed": 0.95, "reward": 30, "leak": 3, "size": 0.85},
        },
    })
}

const DART_RANGE: f64 = 3.0;
const CANNON_RANGE: f64 = 3.4;

/// How many towers the autopilot buys.
fn plan_length(size: Size) -> usize {
    match size {
        Size::Small => 9,
        Size::Medium => 12,
        Size::Large => 15,
    }
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, accent) = colors(brief);
    let (w, h) = (map[0].len() as f64, map.len() as f64);
    // The whole map in view from the south, 62 degrees down, like the 3D maze.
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

/// Time to walk the path at the slowest pace, every wave leaving and cleared, with slack.
fn proof_ticks(brief: &Brief, map: &[String]) -> u64 {
    let n = waves(brief.size, brief.difficulty).len() as u64;
    let cells = map.iter().flat_map(|r| r.bytes()).filter(|&b| matches!(b, b'=' | b'S' | b'B')).count() as u64;
    // Brutes walk 0.95 tiles a second; each wave takes its delay and its spawning.
    60 * (cells * 11 / 10 + n * 20 + 40)
}

/// The map, rows from north (-z) to south (+z), one tile a metre. Legend: `S` the gate where
/// enemies enter, `=` path, `B` the base, `o` rock (nothing can be built there), `.` open
/// ground. The path snakes east and west in lanes four rows apart; the turns fall a column or
/// two either side of the edge, and a few rocks sit on open ground.
pub(crate) fn track(seed: u64, size: Size) -> Vec<String> {
    let (w, lanes, rocks) = match size {
        Size::Small => (14usize, 2usize, 3usize),
        Size::Medium => (18, 3, 4),
        Size::Large => (22, 4, 6),
    };
    let h = 4 * lanes + 1;
    let mut g = vec![vec![b'.'; w]; h];
    let mut rng = Rng::new(seed);
    let mut cells: Vec<(usize, usize)> = Vec::new();
    let mut x = 0usize;
    let mut east = true;
    for k in 0..lanes {
        let row = 2 + 4 * k;
        let end = if east {
            w - 2 - rng.range(0, 2) as usize
        } else {
            1 + rng.range(0, 2) as usize
        };
        // Along the lane to its end, then (but not after the last lane) down to the next.
        while x != end {
            cells.push((x, row));
            x = if east { x + 1 } else { x - 1 };
        }
        if k + 1 < lanes {
            for r in row..row + 4 {
                cells.push((x, r));
            }
        } else {
            cells.push((x, row));
        }
        east = !east;
    }
    for &(x, z) in &cells {
        g[z][x] = b'=';
    }
    let (sx, sz) = cells[0];
    g[sz][sx] = b'S';
    let (bx, bz) = cells[cells.len() - 1];
    g[bz][bx] = b'B';
    // Rocks on open ground, not next to the path's first or last tile.
    let mut left = rocks;
    let mut tries = 0;
    while left > 0 && tries < 200 {
        tries += 1;
        let x = rng.range(1, w as i64 - 2) as usize;
        let z = rng.range(0, h as i64 - 1) as usize;
        let near_end = [(sx, sz), (bx, bz)].iter().any(|&(ex, ez)| ex.abs_diff(x) < 3 && ez.abs_diff(z) < 3);
        if g[z][x] == b'.' && !near_end {
            g[z][x] = b'o';
            left -= 1;
        }
    }
    g.into_iter().map(|r| String::from_utf8_lossy(&r).into_owned()).collect()
}

/// The path from the gate to the base, tile by tile (the same walk the script makes).
pub(crate) fn path(map: &[String]) -> Vec<(usize, usize)> {
    let at = |x: usize, z: usize| map.get(z).and_then(|r| r.as_bytes().get(x)).copied().unwrap_or(b'#');
    let on = |b: u8| matches!(b, b'=' | b'S' | b'B');
    let mut start = (0, 0);
    for (z, row) in map.iter().enumerate() {
        if let Some(x) = row.bytes().position(|b| b == b'S') {
            start = (x, z);
        }
    }
    let mut out = vec![start];
    let mut seen = vec![vec![false; map[0].len()]; map.len()];
    seen[start.1][start.0] = true;
    loop {
        let (x, z) = out[out.len() - 1];
        let next = [(x + 1, z), (x.wrapping_sub(1), z), (x, z + 1), (x, z.wrapping_sub(1))]
            .into_iter()
            .find(|&(nx, nz)| nz < map.len() && nx < map[0].len() && !seen[nz][nx] && on(at(nx, nz)));
        match next {
            Some((nx, nz)) => {
                seen[nz][nx] = true;
                out.push((nx, nz));
            }
            None => return out,
        }
    }
}

/// The autopilot's stated placement: `count` towers, darts first and a cannon every third,
/// each on the open tile that covers the most path not yet covered by an earlier tower (a path
/// tile counts 1 / (1 + towers already reaching it), tiles nearer the base count a little more),
/// ties to the first tile in reading order.
pub(crate) fn placement(map: &[String], count: usize) -> Vec<(usize, usize, &'static str)> {
    let walk = path(map);
    let mut reach = vec![0u32; walk.len()];
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut out = Vec::new();
    for k in 0..count {
        let (kind, range) = if k % 3 == 2 { ("cannon", CANNON_RANGE) } else { ("dart", DART_RANGE) };
        let mut best: Option<(f64, usize, usize)> = None;
        for (z, row) in map.iter().enumerate() {
            for (x, b) in row.bytes().enumerate() {
                if b != b'.' || taken.contains(&(x, z)) {
                    continue;
                }
                let mut score = 0.0;
                for (i, &(px, pz)) in walk.iter().enumerate() {
                    let d = ((px as f64 - x as f64).powi(2) + (pz as f64 - z as f64).powi(2)).sqrt();
                    if d <= range {
                        score += (1.0 + 0.5 * i as f64 / walk.len() as f64) / (1.0 + f64::from(reach[i]));
                    }
                }
                if best.is_none_or(|(s, _, _)| score > s + 1e-9) {
                    best = Some((score, x, z));
                }
            }
        }
        let Some((_, x, z)) = best else { break };
        for (i, &(px, pz)) in walk.iter().enumerate() {
            let d = ((px as f64 - x as f64).powi(2) + (pz as f64 - z as f64).powi(2)).sqrt();
            if d <= range {
                reach[i] += 1;
            }
        }
        taken.push((x, z));
        out.push((x, z, kind));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(m: &[String], b: u8) -> usize {
        m.iter().flat_map(|r| r.bytes()).filter(|&x| x == b).count()
    }

    #[test]
    fn same_seed_same_track() {
        assert_eq!(track(7, Size::Medium), track(7, Size::Medium));
        assert_ne!(track(7, Size::Medium), track(8, Size::Medium));
    }

    #[test]
    fn every_track_is_one_path_from_gate_to_base() {
        for seed in 1..80 {
            for size in [Size::Small, Size::Medium, Size::Large] {
                let m = track(seed, size);
                assert_eq!(all(&m, b'S'), 1, "seed {seed}");
                assert_eq!(all(&m, b'B'), 1, "seed {seed}");
                let walk = path(&m);
                // The walk covers every path tile and ends on the base.
                assert_eq!(walk.len(), all(&m, b'=') + 2, "seed {seed}: path is broken");
                let (bx, bz) = walk[walk.len() - 1];
                assert_eq!(m[bz].as_bytes()[bx], b'B', "seed {seed}");
                assert!(walk.len() > 20, "seed {seed}: path too short");
                assert!(all(&m, b'.') > 60, "seed {seed}: no room to build");
            }
        }
    }

    #[test]
    fn the_placement_is_on_open_ground_beside_the_path() {
        for seed in 1..30 {
            for size in [Size::Small, Size::Medium, Size::Large] {
                let m = track(seed, size);
                let p = placement(&m, plan_length(size));
                assert_eq!(p.len(), plan_length(size));
                let mut seen = std::collections::HashSet::new();
                for &(x, z, _) in &p {
                    assert_eq!(m[z].as_bytes()[x], b'.', "seed {seed}");
                    assert!(seen.insert((x, z)), "seed {seed}: a tile twice");
                }
                assert_eq!(p, placement(&m, plan_length(size)), "same map, same placement");
            }
        }
    }

    #[test]
    fn waves_grow_and_bring_runners_and_brutes() {
        for d in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
            let w = waves(Size::Medium, d);
            assert_eq!(w.len(), 5);
            assert!(w.windows(2).all(|p| p[1][0] > p[0][0]));
            assert!(w.last().is_some_and(|l| l[1] > 0 && l[2] > 0));
        }
    }
}

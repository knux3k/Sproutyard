//! Template `arena` (decision 0679): a twin-stick arena shooter. Move with one stick, aim and
//! fire with the other (or the mouse), dodge, and survive waves of enemies that come out of
//! gates in the walls. 3D, seen from above, built on the kits `topdown` (movement and aim),
//! `weapons` (the gun), `enemies` (chase and shoot on a navigation area) and `health`.

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub static DEF: TemplateDef = TemplateDef {
    name: "arena",
    describe: "Twin-stick arena shooter, 3D seen from above: move with one stick, aim and fire with\nthe other or the mouse, dodge, and survive every wave of enemies.",
    means: "3D seen from above: move (WASD, left stick), aim and fire (mouse, right stick), dodge (Space), survive waves of enemies",
    verb: "survive the waves and grab the",
    keywords: &[
        "arena",
        "shooter",
        "twin-stick",
        "twinstick",
        "waves",
        "wave",
        "horde",
        "survive",
        "survival",
        "blaster",
        "shoot",
        "bullet",
        "bullets",
    ],
    views: &[View::ThreeD],
    kits: &["menus", "topdown", "weapons", "enemies", "health"],
    goal: "the autopilot clears the last wave without losing all its health",
    deaths: &["hurt"],
    controls: "WASD, arrows or the left stick move; the mouse or the right stick aims; the left mouse button, the right trigger or the right stick fires; Space, Shift or pad South dodges. R restarts after a win or loss. F1 toggles the autopilot.",
    readme: "\n## Waves\n\nEnemies come out of the gates (`S` on the map) in waves; `waves` in CONFIG lists how many chase and how many shoot in each. The game is won when the last wave is cleared and lost when the player's health runs out. The pickups (`*`, health packs) heal one point each, and so does every cleared wave (`waveHeal`). Movement, aim and dodge are the `topdown` kit's (`scenes/kits/topdown/`), the gun the `weapons` kit's, the enemies the `enemies` kit's: their numbers are in `PLAYER`, `GUN` and `ENEMY` in CONFIG.\n",
    // Enemies are not on the map: they come in waves (the README says how many).
    enemy_mark: '\0',
    sfx: &[("pickup", "coin"), ("wave", "power-up"), ("kill", "hit"), ("hurt", "hurt"), ("won", "win"), ("lost", "lose")],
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
        ("aim_x", &[("axis:RightStickX", 1.0)]),
        ("aim_y", &[("axis:RightStickY", 1.0)]),
        (
            "fire",
            &[("mouse:Left", 1.0), ("pad:RightTrigger2", 1.0), ("key:KeyJ", 1.0)],
        ),
        (
            "dodge",
            &[("key:Space", 1.0), ("key:ShiftLeft", 1.0), ("pad:South", 1.0)],
        ),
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

static SLOTS: [Slot; 4] = [
    Slot::new("player", model(1.4, 8000), "a small armoured space ranger", [0.3, 0.8, 1.0], Guess::Reader),
    Slot::new("enemy", model(1.2, 8000), "a snarling alien bug", [1.0, 0.3, 0.35], Guess::Reader),
    Slot::new("pickup", model(0.5, 4000), "a glowing health capsule", [0.4, 1.0, 0.5], Guess::Reader),
    Slot::new("wall", model(1.0, 2000), "a square metal crate", [0.4, 0.42, 0.48], Guess::BlockOf(5)),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    arena(seed, brief.size)
}

/// Chasers and shooters per wave.
fn waves(size: Size, difficulty: Difficulty) -> Vec<[u32; 2]> {
    let n = match size {
        Size::Small => 3,
        Size::Medium => 4,
        Size::Large => 5,
    };
    let (chase, shoot_from) = match difficulty {
        Difficulty::Easy => (2, 2),
        Difficulty::Normal => (3, 1),
        Difficulty::Hard => (4, 1),
    };
    (0..n)
        .map(|i| {
            let shooters = if i >= shoot_from { i - shoot_from + 1 } else { 0 };
            [chase + i, shooters]
        })
        .collect()
}

fn config(brief: &Brief, _map: &[String]) -> Value {
    let (hp, speed, shoot_every) = match brief.difficulty {
        Difficulty::Easy => (10, 2.2, 3.0),
        Difficulty::Normal => (8, 2.6, 2.2),
        Difficulty::Hard => (6, 3.0, 1.7),
    };
    let waves = waves(brief.size, brief.difficulty);
    // Tuned 2026-12-09 (decision 0679); every number is the kits' own parameter.
    json!({
        "waves": waves, "waveDelay": 2.0, "waveHeal": 1, "spawnEvery": 0.5,
        "PLAYER": {"hp": hp, "speed": 6.0, "dodge_speed": 16.0, "dodge_seconds": 0.18, "dodge_cooldown": 0.6},
        "GUN": {"kind": "projectile", "damage": 1, "every": 0.16, "speed": 28.0, "radius": 0.12, "range": 30.0, "pool": 16, "mag": 0},
        "ENEMY": {"speed": speed, "chaseHp": 2, "shootHp": 3, "touchEvery": 1.0, "shootEvery": shoot_every, "shootRange": 9.0},
    })
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, accent) = colors(brief);
    let (w, h) = (map[0].len() as f64, map.len() as f64);
    // The whole arena in view from the south, 62° down, like the 3D maze.
    let tan_half_v = (22.5f64).to_radians().tan();
    let tan_half_h = tan_half_v * 16.0 / 9.0;
    let d = ((w / 2.0 + 0.5) / tan_half_h).max((h / 2.0 + 1.0) / tan_half_v) * 1.05;
    let pitch = 62f64.to_radians();
    let (cy, cz) = (
        (d * pitch.sin() * 100.0).round() / 100.0,
        (d * pitch.cos() * 100.0).round() / 100.0,
    );
    let sky = [bg[0] * 0.5 + 0.35, bg[1] * 0.5 + 0.38, bg[2] * 0.5 + 0.45];
    ops.push(resource(
        "PhysicsSettings",
        json!({"gravity": {"x": 0.0, "y": -9.81, "z": 0.0}, "mode": "Dim3"}),
    ));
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
            "LookAt": {"target": {"x": 0.0, "y": 0.0, "z": 0.4}, "up": {"x": 0.0, "y": 1.0, "z": 0.0}},
            "Transform": transform(0.0, cy, cz),
        }),
    ));
    ops.push(entity(
        2,
        "sun",
        json!({"DirectionalLight": {"color": rgba([1.0, 0.95, 0.85]), "direction": {"x": 0.35, "y": -1.0, "z": -0.45}, "illuminance": 1.6}}),
    ));
    // The floor is solid: the player's controller stands on it and the enemies' navigation
    // finds its ground by casting down onto it.
    let floor = [0, 1, 2].map(|i| bg[i] * 0.5 + accent[i] * 0.12 + 0.07);
    let mut slab = transform(0.0, -0.1, 0.0);
    slab["scale"] = json!({"x": w, "y": 0.2, "z": h});
    ops.push(entity(
        6,
        "floor",
        json!({"Transform": slab, "Model": {"asset": "primitive:cube"},
               "Material": {"base_color": rgba(floor), "metallic": 0.0, "roughness": 0.9},
               "Collider": {"density": 1.0, "friction": 0.7, "restitution": 0.0, "sensor": false,
                            "shape": {"Cuboid": {"half_extents": {"x": 0.5, "y": 0.5, "z": 0.5}}}}}),
    ));
    // The enemies' navigation area is in the scene file: navigation starts only for a world
    // that is built with one (decision 0351). Its cells find their ground after the first
    // physics step, when the walls the script spawns on its first turn are there.
    ops.push(entity(
        7,
        "nav-area",
        json!({"Transform": transform(0.0, 0.0, 0.0),
               "NavArea": {"size": {"x": w, "y": 4.0, "z": h}, "cell": 0.25, "clearance": 0.35, "max_grade": 1.0, "step_height": 0.3}}),
    ));
}

/// Every wave, with time to clear it: past this the autopilot has not won.
fn proof_ticks(brief: &Brief, _map: &[String]) -> u64 {
    let n = waves(brief.size, brief.difficulty).len() as u64;
    60 * (20 + n * 35)
}

/// The arena, rows from north (-z) to south (+z); one tile is one metre. Legend: `#` wall,
/// `o` cover block, `S` enemy gate, `*` health pack, `P` player start, `.` floor. Cover is
/// mirrored left to right and top to bottom, keeps a ring inside the walls and the middle
/// free, and never cuts the floor in two.
pub(crate) fn arena(seed: u64, size: Size) -> Vec<String> {
    let (w, h, blocks, packs) = match size {
        Size::Small => (20usize, 14usize, 2usize, 2usize),
        Size::Medium => (24, 16, 3, 2),
        Size::Large => (28, 18, 4, 4),
    };
    let mut g = vec![vec![b'.'; w]; h];
    g[0].fill(b'#');
    g[h - 1].fill(b'#');
    for row in g.iter_mut() {
        row[0] = b'#';
        row[w - 1] = b'#';
    }
    let (cx, cz) = (w / 2, h / 2);
    g[cz][cx] = b'P';
    // Gates two tiles in from the middle of each wall (the long walls get two each when
    // large): navigation keeps a clearance from walls, and a gate must be on open cells.
    let mut gates = vec![(2, cz), (w - 3, cz), (cx, 2), (cx, h - 3)];
    if size == Size::Large {
        gates.push((w / 4, 2));
        gates.push((w - 1 - w / 4, h - 3));
    }
    for &(x, z) in &gates {
        g[z][x] = b'S';
    }
    let mut rng = Rng::new(seed);
    // A quadrant cell is free for cover when it is off the ring next to the walls, off the
    // middle 5 x 5 and 3 tiles from every gate (its mirror images are checked the same way).
    let near_gate = |x: usize, z: usize| gates.iter().any(|&(gx, gz)| gx.abs_diff(x) < 3 && gz.abs_diff(z) < 3);
    let mirrors = |x: usize, z: usize| [(x, z), (w - 1 - x, z), (x, h - 1 - z), (w - 1 - x, h - 1 - z)];
    let mut placed = 0;
    let mut tries = 0;
    while placed < blocks && tries < 200 {
        tries += 1;
        let x = rng.range(2, (w / 2 - 1) as i64) as usize;
        let z = rng.range(2, (h / 2 - 1) as i64) as usize;
        let long = rng.range(0, 2);
        let cells: Vec<(usize, usize)> = match long {
            0 => vec![(x, z)],
            1 => vec![(x, z), (x + 1, z)],
            _ => vec![(x, z), (x, z + 1)],
        };
        let ok = cells.iter().all(|&(x, z)| {
            mirrors(x, z).iter().all(|&(mx, mz)| {
                mx >= 2
                    && mz >= 2
                    && mx <= w - 3
                    && mz <= h - 3
                    && !(mx.abs_diff(cx) <= 2 && mz.abs_diff(cz) <= 2)
                    && !near_gate(mx, mz)
                    && g[mz][mx] == b'.'
            })
        });
        if !ok {
            continue;
        }
        let before = g.clone();
        for &(x, z) in &cells {
            for (mx, mz) in mirrors(x, z) {
                g[mz][mx] = b'o';
            }
        }
        if reaches_all(&g, (cx, cz)) {
            placed += 1;
        } else {
            g = before;
        }
    }
    // Health packs on free floor half way out from the middle, mirrored through it.
    let mut left = packs;
    let mut tries = 0;
    while left > 0 && tries < 200 {
        tries += 1;
        let x = rng.range(3, (w / 2 - 2) as i64) as usize;
        let z = rng.range(3, (h / 2 - 2) as i64) as usize;
        let pair = [(x, z), (w - 1 - x, h - 1 - z)];
        let pair2 = [(w - 1 - x, z), (x, h - 1 - z)];
        let use_pair = if left % 4 == 0 && left >= 4 { [pair, pair2].concat() } else { pair.to_vec() };
        if use_pair.iter().all(|&(x, z)| g[z][x] == b'.' && !near_gate(x, z)) {
            for (x, z) in use_pair.iter().copied() {
                g[z][x] = b'*';
            }
            left -= use_pair.len();
        }
    }
    g.into_iter().map(|r| String::from_utf8_lossy(&r).into_owned()).collect()
}

/// Every floor tile (not `#` or `o`) can be walked to from `start` in four directions.
fn reaches_all(g: &[Vec<u8>], start: (usize, usize)) -> bool {
    let (w, h) = (g[0].len(), g.len());
    let open = |x: usize, z: usize| g[z][x] != b'#' && g[z][x] != b'o';
    let mut seen = vec![vec![false; w]; h];
    let mut queue = VecDeque::from([start]);
    seen[start.1][start.0] = true;
    while let Some((x, z)) = queue.pop_front() {
        for (nx, nz) in [(x + 1, z), (x.wrapping_sub(1), z), (x, z + 1), (x, z.wrapping_sub(1))] {
            if nx < w && nz < h && !seen[nz][nx] && open(nx, nz) {
                seen[nz][nx] = true;
                queue.push_back((nx, nz));
            }
        }
    }
    (0..h).all(|z| (0..w).all(|x| !open(x, z) || seen[z][x]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(m: &[String], b: u8) -> usize {
        m.iter().flat_map(|r| r.bytes()).filter(|&x| x == b).count()
    }

    #[test]
    fn same_seed_same_arena() {
        assert_eq!(arena(7, Size::Medium), arena(7, Size::Medium));
        assert_ne!(arena(7, Size::Medium), arena(8, Size::Medium));
    }

    #[test]
    fn every_arena_is_walled_mirrored_and_open() {
        for seed in 1..80 {
            for size in [Size::Small, Size::Medium, Size::Large] {
                let m = arena(seed, size);
                let g: Vec<Vec<u8>> = m.iter().map(|r| r.as_bytes().to_vec()).collect();
                assert_eq!(all(&m, b'P'), 1, "seed {seed}");
                assert!(all(&m, b'S') >= 4, "seed {seed}");
                assert!(all(&m, b'*') >= 2, "seed {seed}");
                assert!(all(&m, b'o') >= 4, "seed {seed}: no cover");
                assert!(reaches_all(&g, (g[0].len() / 2, g.len() / 2)), "seed {seed}");
                let (w, h) = (g[0].len(), g.len());
                for z in 0..h {
                    for x in 0..w {
                        // Cover mirrors both ways; the walls close the arena.
                        if g[z][x] == b'o' {
                            assert_eq!(g[h - 1 - z][w - 1 - x], b'o', "seed {seed}");
                            assert_eq!(g[z][w - 1 - x], b'o', "seed {seed}");
                        }
                        if x == 0 || z == 0 || x == w - 1 || z == h - 1 {
                            assert_eq!(g[z][x], b'#');
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn waves_grow_and_bring_shooters() {
        for d in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
            let w = waves(Size::Medium, d);
            assert_eq!(w.len(), 4);
            assert!(w.windows(2).all(|p| p[1][0] > p[0][0]));
            assert!(w.last().is_some_and(|l| l[1] > 0));
        }
    }
}

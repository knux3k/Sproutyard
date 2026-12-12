//! Template `rooms` (decision 0742): a first-person explorer. A row of rooms joined by locked
//! doors; read the notes, find or earn each key, open each door in turn and leave through the
//! exit in the last room. 3D, seen through the player's eyes, built on the kits `characters`
//! (walk, look, step, interact ray) and `interact` (the prompt and the highlight).
//!
//! C view: the level is a `Vec<String>` of text rows, one byte a tile, indexed `[z][x]`; the
//! generator owns it and the shared code only borrows it as `&[String]`. Room `r` is the
//! `RW` by `RD` block of floor whose west edge is at `1 + r * (RW + 1)`; the wall column
//! after it holds the door to the next room.

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};

pub static DEF: TemplateDef = TemplateDef {
    name: "rooms",
    describe: "First-person explorer, 3D: walk through locked rooms, read notes, find keys and\nopen the way to the exit.",
    means: "3D first person: read notes, find keys, open doors, reach the exit",
    verb: "explore the rooms and find the",
    keywords: &[
        "explore",
        "explorer",
        "exploration",
        "first-person",
        "rooms",
        "mansion",
        "dungeon",
        "locked",
        "mystery",
        "temple",
        "ruins",
    ],
    views: &[View::ThreeD],
    kits: &["menus", "characters", "interact"],
    goal: "the autopilot reads the notes, takes or earns every key, opens every door and uses the exit",
    deaths: &[],
    controls: "WASD or the left stick walk; the mouse, the right stick or the arrow keys look; Shift or the left stick button runs; Space or pad South jumps; Ctrl, C or pad East crouches; E or pad West uses what the prompt names. R restarts after a win. F1 toggles the autopilot.",
    readme: "\n## Rooms\n\nThe map legend: `#` wall, `o` pillar, `.` floor, `P` where you start, `n` a note, `k` a key, `c` a chest that holds a key, `l` a lever, `D` a locked door, `G` the exit. Rooms are joined in a row: the door after a room opens when its key is used (or its lever pulled), and the exit is in the last room. The note in each room says how to open that room's door. Walking, looking, crouching and the interact ray are the `characters` kit's (`scenes/kits/characters/`), the prompt and highlight the `interact` kit's: their numbers are in `PLAYER` and `INTERACT` in CONFIG.\n",
    // Nothing on the map chases or hurts the player.
    enemy_mark: '\0',
    sfx: &[("take", "coin"), ("read", "jump"), ("unlock", "power-up"), ("won", "win")],
    counts: None,
    script: include_str!("game.ts"),
    slots,
    actions: &[
        (
            "move_x",
            &[
                ("key:KeyD", 1.0),
                ("key:KeyA", -1.0),
                ("axis:LeftStickX", 1.0),
            ],
        ),
        (
            "move_y",
            &[
                ("key:KeyW", 1.0),
                ("key:KeyS", -1.0),
                ("axis:LeftStickY", 1.0),
            ],
        ),
        (
            "look_x",
            &[
                ("key:ArrowRight", 1.0),
                ("key:ArrowLeft", -1.0),
                ("axis:RightStickX", 1.0),
            ],
        ),
        (
            "look_y",
            &[
                ("key:ArrowUp", 1.0),
                ("key:ArrowDown", -1.0),
                ("axis:RightStickY", 1.0),
            ],
        ),
        ("mouse_x", &[("axis:MouseX", 1.0)]),
        ("mouse_y", &[("axis:MouseY", 1.0)]),
        ("jump", &[("key:Space", 1.0), ("pad:South", 1.0)]),
        ("run", &[("key:ShiftLeft", 1.0), ("pad:LeftThumb", 1.0)]),
        (
            "crouch",
            &[("key:ControlLeft", 1.0), ("key:KeyC", 1.0), ("pad:East", 1.0)],
        ),
        ("interact", &[("key:KeyE", 1.0), ("pad:West", 1.0)]),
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
    Slot::new("pickup", model(0.3, 3000), "a small brass key with a round head", [0.95, 0.75, 0.25], Guess::Reader),
    Slot::new("goal", model(2.4, 8000), "an arched stone doorway with daylight behind it", [0.4, 1.0, 0.55], Guess::Reader),
    Slot::new("wall", model(1.0, 2000), "a square block of old stone wall", [0.36, 0.34, 0.32], Guess::BlockOf(5)),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

/// Floor tiles across and along one room.
const RW: usize = 7;
const RD: usize = 7;

fn room_count(size: Size) -> usize {
    match size {
        Size::Small => 3,
        Size::Medium => 4,
        Size::Large => 5,
    }
}

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    halls(seed, brief.size, brief.difficulty)
}

/// What opens a room's door: the key on a pedestal (`k`), the key in a chest (`c`), or a lever
/// (`l`) with no key at all.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    Key,
    Chest,
    Lever,
}

impl Way {
    fn mark(self) -> u8 {
        match self {
            Way::Key => b'k',
            Way::Chest => b'c',
            Way::Lever => b'l',
        }
    }
}

/// How each of a level's doors is opened: easy has only keys in the open, normal puts some
/// keys in chests, hard adds levers. The first room is always a plain key.
fn ways(rng: &mut Rng, doors: usize, difficulty: Difficulty) -> Vec<Way> {
    (0..doors)
        .map(|i| match difficulty {
            _ if i == 0 => Way::Key,
            Difficulty::Easy => Way::Key,
            Difficulty::Normal => {
                if rng.chance(50) {
                    Way::Chest
                } else {
                    Way::Key
                }
            }
            Difficulty::Hard => match rng.range(0, 2) {
                0 => Way::Key,
                1 => Way::Chest,
                _ => Way::Lever,
            },
        })
        .collect()
}

/// A free tile in `xs..=xe` by `zs..=ze` that is two tiles or more from every one in `taken`.
fn spot(rng: &mut Rng, xs: usize, xe: usize, zs: usize, ze: usize, taken: &[(usize, usize)]) -> Option<(usize, usize)> {
    for _ in 0..200 {
        let x = rng.range(xs as i64, xe as i64) as usize;
        let z = rng.range(zs as i64, ze as i64) as usize;
        if taken.iter().all(|&(tx, tz)| tx.abs_diff(x) >= 2 || tz.abs_diff(z) >= 2) {
            return Some((x, z));
        }
    }
    None
}

/// The rooms in a row, rows from north (-z) to south (+z), one tile a metre. Legend: `#` wall,
/// `o` pillar, `.` floor, `P` start, `n` note, `k` key, `c` chest, `l` lever, `D` locked door,
/// `G` exit. Every room has one note and, but the last, one way to its door; things are two
/// tiles or more apart, pillars keep off the line between a room's two doors and off the walls,
/// so every floor tile can be walked to once the doors are open.
pub(crate) fn halls(seed: u64, size: Size, difficulty: Difficulty) -> Vec<String> {
    let n = room_count(size);
    let (w, h) = (n * (RW + 1) + 1, RD + 2);
    let mut g = vec![vec![b'#'; w]; h];
    let west = |r: usize| 1 + r * (RW + 1);
    for r in 0..n {
        for row in g.iter_mut().take(RD + 1).skip(1) {
            for tile in row.iter_mut().skip(west(r)).take(RW) {
                *tile = b'.';
            }
        }
    }
    let mut rng = Rng::new(seed);
    // Each door sits in the wall after its room, on a row away from the corners.
    let rows: Vec<usize> = (0..n - 1).map(|_| rng.range(2, (RD - 1) as i64) as usize).collect();
    for (r, &z) in rows.iter().enumerate() {
        g[z][west(r + 1) - 1] = b'D';
    }
    let ways = ways(&mut rng, n - 1, difficulty);
    for r in 0..n {
        let (xs, xe) = (west(r), west(r) + RW - 1);
        let mut taken: Vec<(usize, usize)> = Vec::new();
        // The tiles in front of this room's doors stay free, and so does the start.
        if r > 0 {
            taken.push((xs, rows[r - 1]));
        }
        if r + 1 < n {
            taken.push((xe, rows[r]));
        }
        if r == 0 {
            g[RD / 2 + 1][xs + 1] = b'P';
            taken.push((xs + 1, RD / 2 + 1));
        }
        if r + 1 == n {
            // The exit stands against the far wall.
            let z = rng.range(2, (RD - 1) as i64) as usize;
            g[z][xe] = b'G';
            taken.push((xe, z));
        }
        let mut things = vec![b'n'];
        if r + 1 < n {
            things.push(ways[r].mark());
        }
        for mark in things {
            // A tile with room all round it, inside the ring next to the walls.
            if let Some((x, z)) = spot(&mut rng, xs + 1, xe - 1, 2, RD - 1, &taken) {
                g[z][x] = mark;
                taken.push((x, z));
            }
        }
        let pillars = rng.range(1, 2);
        let line = |z: usize| (r > 0 && rows[r - 1] == z) || (r + 1 < n && rows[r] == z);
        for _ in 0..pillars {
            if let Some((x, z)) = spot(&mut rng, xs + 1, xe - 1, 2, RD - 1, &taken)
                && !line(z)
            {
                g[z][x] = b'o';
                taken.push((x, z));
            }
        }
    }
    g.into_iter().map(|r| String::from_utf8_lossy(&r).into_owned()).collect()
}

/// The room a column belongs to, and its way to open its door (None in the last room).
fn way_of(map: &[String], room: usize) -> Option<Way> {
    let xs = 1 + room * (RW + 1);
    for row in map {
        for b in row.bytes().skip(xs).take(RW) {
            match b {
                b'k' => return Some(Way::Key),
                b'c' => return Some(Way::Chest),
                b'l' => return Some(Way::Lever),
                _ => {}
            }
        }
    }
    None
}

/// The text of each room's note: how to open its door.
fn notes(map: &[String]) -> Vec<String> {
    let n = (map[0].len() - 1) / (RW + 1);
    (0..n)
        .map(|r| {
            let hint = match way_of(map, r) {
                Some(Way::Key) => "This room holds the key to the next door.",
                Some(Way::Chest) => "The key to the next door is in the chest.",
                Some(Way::Lever) => "No key fits here. Pull the lever.",
                None => "The way out is the arch at the far end.",
            };
            if r == 0 {
                format!("One door at a time. {hint}")
            } else {
                hint.to_string()
            }
        })
        .collect()
}

fn config(_brief: &Brief, map: &[String]) -> Value {
    // Tuned 2026-12-12 (decision 0742); every number is the kit's own parameter.
    json!({
        "rooms": notes(map).len(), "noteSeconds": 4.0, "wallHeight": 3.0,
        "notes": notes(map),
        "PLAYER": {"view": "first", "walk_speed": 3.5, "run_speed": 6.0, "eye": 1.65},
        "INTERACT": {"reach": 2.0},
    })
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, accent) = colors(brief);
    let (w, h) = (map[0].len() as f64, map.len() as f64);
    let sky = [bg[0] * 0.5 + 0.3, bg[1] * 0.5 + 0.3, bg[2] * 0.5 + 0.35];
    ops.push(resource(
        "PhysicsSettings",
        json!({"gravity": {"x": 0.0, "y": -9.81, "z": 0.0}, "mode": "Dim3"}),
    ));
    ops.push(resource("AmbientLight", json!({"color": rgba(sky), "intensity": 0.2})));
    ops.push(resource(
        "SkyLight",
        json!({"sky": rgba(sky), "ground": rgba([bg[0] + 0.05, bg[1] + 0.04, bg[2] + 0.03]), "intensity": 0.5}),
    ));
    ops.push(resource(
        "Shadows",
        json!({"distance": 30.0, "resolution": 2048, "softness": 1.5}),
    ));
    ops.push(resource("ToneMapping", json!({"exposure": 1.0})));
    ops.push(resource("Bloom", json!({"intensity": 0.12, "threshold": 1.0})));
    ops.push(resource("FrameInterpolation", json!({"on": true, "snap_distance": 5.0})));
    // The player's eyes are the camera (the first camera is the one drawn): a child of the
    // body, which the kit lowers for a crouch and pitches with the look.
    let start = start_of(map);
    let yaw_east = (-45.0f64).to_radians();
    ops.push(entity(
        7,
        "player",
        json!({
            "Transform": {
                "translation": {"x": start.0, "y": 0.92, "z": start.1},
                "rotation": {"x": 0.0, "y": round5(yaw_east.sin()), "z": 0.0, "w": round5(yaw_east.cos())},
                "scale": {"x": 1.0, "y": 1.0, "z": 1.0},
            },
            "CharacterController": {"speed": 6.0, "jump_speed": 5.26, "gravity": 13.85, "mass": 70.0, "move_x": "", "move_forward": "", "jump": ""},
            "CharacterInput": {"move_x": 0.0, "move_forward": 0.0, "jump": false},
            "Collider": {"density": 1.0, "friction": 0.0, "restitution": 0.0, "sensor": false,
                         "shape": {"Capsule": {"half_height": 0.6, "radius": 0.3}}},
            "RigidBody": {"kind": "Kinematic", "gravity_scale": 1.0, "linear_damping": 0.0, "angular_damping": 0.0, "lock_rotations": true},
            "Script": {"path": "scripts/game.ts"},
            "ScriptInit": {"data": "{\"role\":\"player\"}"},
            "Tags": {"tags": ["player"]},
        }),
    ));
    ops.push(entity(
        1,
        "eye",
        json!({
            "Camera": {"clear_color": rgba(bg), "projection": {"Perspective": {"far": 120.0, "fov_y_degrees": 72.0, "near": 0.05}}},
            "ChildOf": {"parent": 7, "translation": {"x": 0.0, "y": 0.75, "z": 0.0},
                        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0}},
            "Transform": transform(start.0, 1.67, start.1),
        }),
    ));
    ops.push(entity(
        2,
        "sun",
        json!({"DirectionalLight": {"color": rgba([1.0, 0.95, 0.85]), "direction": {"x": 0.3, "y": -1.0, "z": -0.4}, "illuminance": 1.2}}),
    ));
    // The floor is solid: the character stands on it.
    let floor = [0, 1, 2].map(|i| bg[i] * 0.5 + accent[i] * 0.1 + 0.08);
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
    // One warm lamp over the middle of each room (no ceiling: the sky shows).
    let rooms = (map[0].len() - 1) / (RW + 1);
    for r in 0..rooms {
        let cx = (1 + r * (RW + 1)) as f64 + (RW as f64 - 1.0) / 2.0 - (w - 1.0) / 2.0;
        ops.push(entity(
            10 + r as u64,
            "lamp",
            json!({"Transform": transform(cx, 2.6, 0.0),
                   "PointLight": {"color": rgba([1.0, 0.85, 0.6]), "intensity": 6.0, "range": 9.0}}),
        ));
    }
    // The prompt follows the thing in reach; the highlight sits under it (interact kit parts).
    ops.push(entity(
        8,
        "interact_prompt",
        json!({
            "UiFollow": {"offset": {"x": 0.0, "y": 0.0}, "target": 1, "world_offset": {"x": 0.0, "y": 1.0, "z": 0.0}},
            "UiNode": {"anchor": "TopLeft", "layer": 2, "offset": {"x": 0.0, "y": 0.0}, "size": {"x": 320.0, "y": 24.0}},
            "UiText": {"color": rgba([1.0, 1.0, 1.0]), "size": 20.0, "text": ""},
            "UiTextStyle": {"align": "Center", "font": "builtin:sans", "line_height": 0.0,
                            "outline": {"color": {"a": 1.0, "b": 0.0, "g": 0.0, "r": 0.0}, "width": 2.0},
                            "shadow": {"color": {"a": 0.0, "b": 0.0, "g": 0.0, "r": 0.0}, "offset": {"x": 0.0, "y": 0.0}}, "wrap": false}
        }),
    ));
    ops.push(entity(
        9,
        "interact_highlight",
        json!({
            "Emissive": {"color": rgba([1.0, 0.85, 0.2]), "intensity": 1.5},
            "Inactive": {},
            "Material": {"base_color": rgba([1.0, 0.85, 0.2]), "metallic": 0.0, "roughness": 0.6},
            "Model": {"asset": "primitive:cylinder"},
            "Transform": {"translation": {"x": 0.0, "y": 0.0, "z": 0.0}, "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
                          "scale": {"x": 1.4, "y": 0.04, "z": 1.4}},
        }),
    ));
}

fn round5(v: f64) -> f64 {
    (v * 100_000.0).round() / 100_000.0
}

/// Where the player starts, in world metres (the middle of the map is the origin).
fn start_of(map: &[String]) -> (f64, f64) {
    let (w, h) = (map[0].len() as f64, map.len() as f64);
    for (z, row) in map.iter().enumerate() {
        if let Some(x) = row.bytes().position(|b| b == b'P') {
            return (x as f64 - (w - 1.0) / 2.0, z as f64 - (h - 1.0) / 2.0);
        }
    }
    (0.0, 0.0)
}

/// Time for the autopilot to cross every room, do what each asks and leave.
fn proof_ticks(_brief: &Brief, map: &[String]) -> u64 {
    let rooms = ((map[0].len() - 1) / (RW + 1)) as u64;
    60 * (20 + rooms * 30)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn count(m: &[String], b: u8) -> usize {
        m.iter().flat_map(|r| r.bytes()).filter(|&x| x == b).count()
    }

    /// Every tile that is not solid, from the start, with every door open.
    fn reach(m: &[String]) -> (usize, usize) {
        let g: Vec<&[u8]> = m.iter().map(|r| r.as_bytes()).collect();
        let (w, h) = (g[0].len(), g.len());
        let solid = |c: u8| matches!(c, b'#' | b'o' | b'n' | b'k' | b'c' | b'l' | b'G');
        let mut start = (0, 0);
        for (z, row) in g.iter().enumerate() {
            if let Some(x) = row.iter().position(|&b| b == b'P') {
                start = (x, z);
            }
        }
        let mut seen = vec![vec![false; w]; h];
        let mut queue = VecDeque::from([start]);
        seen[start.1][start.0] = true;
        let (mut open, mut reached) = (0, 0);
        for row in &g {
            open += row.iter().filter(|&&c| !solid(c)).count();
        }
        while let Some((x, z)) = queue.pop_front() {
            reached += 1;
            for (nx, nz) in [(x + 1, z), (x.wrapping_sub(1), z), (x, z + 1), (x, z.wrapping_sub(1))] {
                if nx < w && nz < h && !seen[nz][nx] && !solid(g[nz][nx]) {
                    seen[nz][nx] = true;
                    queue.push_back((nx, nz));
                }
            }
        }
        (open, reached)
    }

    #[test]
    fn same_seed_same_halls() {
        let a = halls(7, Size::Medium, Difficulty::Normal);
        assert_eq!(a, halls(7, Size::Medium, Difficulty::Normal));
        assert_ne!(a, halls(8, Size::Medium, Difficulty::Normal));
    }

    #[test]
    fn every_level_has_what_the_chain_needs_and_can_be_walked() {
        for seed in 1..60 {
            for size in [Size::Small, Size::Medium, Size::Large] {
                for d in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
                    let m = halls(seed, size, d);
                    let n = room_count(size);
                    let tag = format!("seed {seed} {size:?} {d:?}");
                    assert_eq!(m.len(), RD + 2, "{tag}");
                    assert!(m.iter().all(|r| r.len() == n * (RW + 1) + 1), "{tag}");
                    assert_eq!(count(&m, b'P'), 1, "{tag}");
                    assert_eq!(count(&m, b'G'), 1, "{tag}");
                    assert_eq!(count(&m, b'D'), n - 1, "{tag}");
                    assert_eq!(count(&m, b'n'), n, "{tag}: a note a room");
                    // One way to each door: a key, a chest or a lever.
                    assert_eq!(count(&m, b'k') + count(&m, b'c') + count(&m, b'l'), n - 1, "{tag}");
                    for r in 0..n - 1 {
                        assert!(way_of(&m, r).is_some(), "{tag}: room {r}");
                    }
                    let (open, reached) = reach(&m);
                    assert_eq!(open, reached, "{tag}: floor cut off");
                }
            }
        }
    }

    #[test]
    fn harder_levels_use_chests_and_levers() {
        let mut chests = 0;
        let mut levers = 0;
        for seed in 1..40 {
            let easy = halls(seed, Size::Large, Difficulty::Easy);
            assert_eq!(count(&easy, b'c') + count(&easy, b'l'), 0, "easy has only keys");
            let hard = halls(seed, Size::Large, Difficulty::Hard);
            chests += count(&hard, b'c');
            levers += count(&hard, b'l');
        }
        assert!(chests > 0 && levers > 0, "hard: {chests} chests, {levers} levers");
    }

    #[test]
    fn notes_say_how_each_door_opens() {
        let m = halls(3, Size::Medium, Difficulty::Hard);
        let t = notes(&m);
        assert_eq!(t.len(), 4);
        assert!(t.iter().all(|s| !s.is_empty() && s.len() < 90), "{t:?}");
    }
}

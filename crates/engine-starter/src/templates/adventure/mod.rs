//! Template `adventure` (decision 0744): a third-person adventure. A knight walks a small 3D
//! level of rooms, finds keys that open locked doors, presses plates that lower a gate,
//! jumps a low wall in a doorway and reaches the goal. Built on the kits `characters` (the
//! third-person body), `locomotion` (the knight's animation graph), `cameras` (the orbit
//! camera), `pickups` (keys, locks, coins) and `mechanisms` (plates, the gate).
//!
//! C view: the level is a grid of rooms; the rooms and the doors between them are a tree kept
//! as a parent array (`Vec<usize>`, one slot per room, like `int parent[ROOMS]`), and every
//! search is a breadth-first walk with a queue and a `seen` array. The text map and the
//! autopilot's route are the only outputs; nothing allocates per tick.

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub static DEF: TemplateDef = TemplateDef {
    name: "adventure",
    describe: "Third-person 3D adventure: keys open locked doors, plates open a gate; reach the goal.",
    means: "3D third person: keys, doors, goal",
    verb: "find the keys, open the doors and collect the",
    keywords: &[
        "adventure",
        "third-person",
        "thirdperson",
        "quest",
        "knight",
        "keys",
        "locked",
        "doors",
        "castle",
    ],
    views: &[View::ThreeD],
    kits: &["menus", "characters", "locomotion", "cameras", "pickups", "mechanisms"],
    goal: "the autopilot fetches every key and presses every plate on the route and reaches the goal",
    deaths: &[],
    controls: "WASD, arrows or the left stick walk (relative to the camera); Shift or the left stick's click runs; Space or pad South jumps; the mouse or the right stick turns the camera. R restarts after a win. F1 toggles the autopilot.",
    readme: "\n## Level\n\nThe map legend: `#` wall, `.` floor, `@` where you start, `G` the goal, `*` a coin, `a` `b` `c` keys and `A` `B` `C` the doors they open, `o` a plate and `D` the gate the plates open (all of them), `^` a low wall in a doorway to jump. One tile is two metres. The rooms and their doorways form a tree, so there is one way to the goal; the doors on it are locked or gated and each key or plate lies in a room you can reach before its door. `route` in CONFIG is the order the autopilot visits them in (keys, plates, then the goal): it walks there by the map, so every level is proven winnable. Walking, jumping and the camera are the `characters` and `cameras` kits' (`PLAYER` and `CAMERA` in CONFIG); the knight's clips play through the `locomotion` kit's graph; keys and doors are the `pickups` kit's, plates and the gate the `mechanisms` kit's.\n",
    // No enemies: the doors are the obstacles.
    enemy_mark: '\0',
    sfx: &[("pickup", "coin"), ("key", "power-up"), ("open", "door"), ("jump", "jump"), ("won", "win")],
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
        ("look_x", &[("axis:RightStickX", 1.0)]),
        ("look_y", &[("axis:RightStickY", 1.0)]),
        ("mouse_x", &[("axis:MouseX", 1.0)]),
        ("mouse_y", &[("axis:MouseY", 1.0)]),
        ("jump", &[("key:Space", 1.0), ("pad:South", 1.0)]),
        ("run", &[("key:ShiftLeft", 1.0), ("pad:LeftThumb", 1.0)]),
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
    Slot::new("player", model(1.7, 10000), "a brave little knight", [0.3, 0.55, 0.9], Guess::Reader),
    Slot::new("pickup", model(0.5, 3000), "a shiny gold coin", [1.0, 0.8, 0.25], Guess::Reader),
    Slot::new("goal", model(1.6, 6000), "a glowing stone shrine", [0.4, 1.0, 0.7], Guess::Reader),
    Slot::new("wall", model(2.0, 2000), "a square block of", [0.45, 0.42, 0.4], Guess::BlockOf(5)),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

/// Metres a map tile spans; the script reads it as `tile` in CONFIG.
const TILE_M: f64 = 2.0;
/// Interior tiles of a room on a side; a wall row or column sits between rooms.
const ROOM: usize = 3;
/// The tuned walk speed (m/s), the `characters` kit's default.
const WALK: f64 = 4.0;
/// The player's standing height (m): the `locomotion` kit's capsule, the knight's size.
const HEIGHT: f64 = 1.6;
/// The `cameras` kit's orbit camera, as its `ScriptInit` (tuned 2026-12-12, decision 0744):
/// high enough to see over the room walls, close enough to see the knight.
const CAMERA: &str = r#"{"camera":{"mode":"orbit","target":"player","distance":9,"pitch":52,"aim_height":0.9,"min_distance":3}}"#;

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    layout(seed, brief.size, brief.difficulty).map
}

fn config(_brief: &Brief, map: &[String]) -> Value {
    let route: Vec<[usize; 2]> = route_of(map).into_iter().map(|(c, r)| [c, r]).collect();
    // Tuned 2026-12-12 (decision 0744). PLAYER is the `characters` kit's parameters (third
    // person, the look taken from the camera; the camera's own are in the scene, `CAMERA`).
    json!({
        "tile": TILE_M, "wallHeight": 2.2, "route": route,
        "PLAYER": {"view": "third", "walk_speed": WALK, "run_speed": 6.5, "jump_height": 1.0,
                   "jump_apex_seconds": 0.38, "height": HEIGHT, "crouch_height": 1.0, "eye": 1.45,
                   "crouch_eye": 0.85, "look_from": "camera"},
        "gateSeconds": 1.2,
        "keyColors": {"a": [1.0, 0.8, 0.2], "b": [0.3, 0.6, 1.0], "c": [1.0, 0.35, 0.3]},
    })
}

/// Walking time of the route at the walk speed, half again for corners and doors, and room
/// for the title banner.
fn proof_ticks(_brief: &Brief, map: &[String]) -> u64 {
    let tiles = route_length(map).unwrap_or(0) as f64;
    let seconds = tiles * TILE_M / WALK * 1.5 + 6.0;
    (seconds * 60.0).ceil() as u64
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, accent) = colors(brief);
    let (w, h) = (map[0].len() as f64 * TILE_M, map.len() as f64 * TILE_M);
    let sky = [bg[0] * 0.5 + 0.35, bg[1] * 0.5 + 0.38, bg[2] * 0.5 + 0.45];
    ops.push(resource(
        "PhysicsSettings",
        json!({"gravity": {"x": 0.0, "y": -9.81, "z": 0.0}, "mode": "Dim3"}),
    ));
    // The orbit camera moves once a tick; the window draws it between ticks.
    ops.push(resource("FrameInterpolation", json!({"on": true, "snap_distance": 5.0})));
    ops.push(resource("AmbientLight", json!({"color": rgba(sky), "intensity": 0.3})));
    ops.push(resource("SkyLight", json!({"sky": rgba(sky), "ground": rgba([bg[0] + 0.05, bg[1] + 0.04, bg[2] + 0.03]), "intensity": 0.6})));
    ops.push(resource(
        "Shadows",
        json!({"distance": 30.0, "resolution": 2048, "softness": 1.5}),
    ));
    ops.push(resource("ToneMapping", json!({"exposure": 1.0})));
    ops.push(resource("Bloom", json!({"intensity": 0.15, "threshold": 1.0})));
    // The orbit camera of the `cameras` kit. Its id is lower than the player's (spawned by the
    // game), so it turns first and the character walks relative to this tick's view.
    let (sx, sz) = start_world(map);
    ops.push(entity(
        1,
        "camera",
        json!({
            "Camera": {"clear_color": rgba(bg), "projection": {"Perspective": {"far": 200.0, "fov_y_degrees": 50.0, "near": 0.1}}},
            "LookAt": {"target": {"x": sx, "y": 0.9, "z": sz}, "up": {"x": 0.0, "y": 1.0, "z": 0.0}},
            "Transform": transform(sx, 8.0, sz + 5.5),
            "Script": {"path": "kits/cameras/camera.ts"},
            "ScriptInit": {"data": CAMERA},
        }),
    ));
    ops.push(entity(
        2,
        "sun",
        json!({"DirectionalLight": {"color": rgba([1.0, 0.95, 0.85]), "direction": {"x": 0.35, "y": -1.0, "z": -0.45}, "illuminance": 1.6}}),
    ));
    // The floor is solid: the character stands on it.
    let floor = [0, 1, 2].map(|i| bg[i] * 0.5 + accent[i] * 0.1 + 0.12);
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
    // The player is in the scene, not spawned by the script: the knight's rig and animation
    // graph are read when a scene loads, never during a tick. Its numbers are set by the
    // `characters` kit from `PLAYER` in CONFIG at its first tick.
    let y = HEIGHT / 2.0 + 0.02;
    ops.push(entity(
        8,
        "player",
        json!({
            "Transform": transform(sx, y, sz),
            "CharacterController": {"speed": 6.5, "jump_speed": 5.26, "gravity": 13.85, "mass": 70.0,
                                    "move_x": "", "move_forward": "", "jump": ""},
            "CharacterInput": {"move_x": 0.0, "move_forward": 0.0, "jump": false},
            "Collider": {"density": 1.0, "friction": 0.0, "restitution": 0.0, "sensor": false,
                         "shape": {"Capsule": {"half_height": HEIGHT / 2.0 - 0.3, "radius": 0.3}}},
            "RigidBody": {"kind": "Kinematic", "gravity_scale": 1.0, "linear_damping": 0.0,
                          "angular_damping": 0.0, "lock_rotations": true},
            "Script": {"path": "scripts/game.ts"},
            "ScriptInit": {"data": r#"{"role":"player"}"#},
            "Tags": {"tags": ["player"]},
        }),
    ));
    // The `locomotion` kit's knight, feet on the ground, turned to face -Z like the body.
    let mut look = transform(sx, 0.0, sz);
    look["rotation"] = json!({"x": 0.0, "y": 1.0, "z": 0.0, "w": 0.0});
    ops.push(entity(
        9,
        "player-look",
        json!({
            "Transform": look,
            "ChildOf": {"parent": 8, "translation": {"x": 0.0, "y": -HEIGHT / 2.0, "z": 0.0},
                        "rotation": {"x": 0.0, "y": 1.0, "z": 0.0, "w": 0.0},
                        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}},
            "Model": {"asset": "kits/locomotion/knight.glb"},
            "AnimGraph": {"file": "kits/locomotion/locomotion.animgraph.json"},
        }),
    ));
}

/// The start tile's centre in metres (the camera starts behind it).
fn start_world(map: &[String]) -> (f64, f64) {
    let (w, h) = (map[0].len() as f64, map.len() as f64);
    for (r, row) in map.iter().enumerate() {
        if let Some(c) = row.find('@') {
            return (
                (c as f64 - (w - 1.0) / 2.0) * TILE_M,
                (r as f64 - (h - 1.0) / 2.0) * TILE_M,
            );
        }
    }
    (0.0, 0.0)
}

// ---------------------------------------------------------------------------------------
// The level

/// What blocks a doorway on the way to the goal.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Block {
    /// A locked door; its key has the same letter in lower case.
    Lock(u8),
    /// The gate the plates open.
    Gate,
}

/// A generated level: the map rows (the autopilot's route is read back from them).
pub(crate) struct Layout {
    pub map: Vec<String>,
}

/// Rooms across and down, locked doors, plates, and whether a doorway gets a low wall.
fn plan(size: Size, difficulty: Difficulty) -> (usize, usize, usize, usize, bool) {
    let (rc, rr, plates, hurdle) = match size {
        Size::Small => (3, 2, 1, false),
        Size::Medium => (3, 3, 1, true),
        Size::Large => (4, 3, 2, true),
    };
    let locks = match difficulty {
        Difficulty::Easy => 1,
        Difficulty::Normal => 2,
        Difficulty::Hard => 3,
    };
    (rc, rr, locks, plates, hurdle)
}

/// The doorway tile between two neighbouring rooms (room index `y * rc + x`).
fn doorway(rc: usize, a: usize, b: usize) -> (usize, usize) {
    let (ax, ay, bx, by) = (a % rc, a / rc, b % rc, b / rc);
    let step = ROOM + 1;
    if ay == by {
        (ax.max(bx) * step, ay * step + 1 + ROOM / 2)
    } else {
        (ax * step + 1 + ROOM / 2, ay.max(by) * step)
    }
}

/// A seeded level (see the README section in `DEF`). Tries seeds from `seed` on until the
/// main path has room for a gate and at least one lock; the first try nearly always does.
pub(crate) fn layout(seed: u64, size: Size, difficulty: Difficulty) -> Layout {
    let mut s = seed;
    loop {
        if let Some(l) = try_layout(s, size, difficulty) {
            return l;
        }
        s = s.wrapping_add(0x9E37);
    }
}

fn try_layout(seed: u64, size: Size, difficulty: Difficulty) -> Option<Layout> {
    let (rc, rr, locks, plates, hurdle) = plan(size, difficulty);
    let rooms = rc * rr;
    let (w, h) = (rc * (ROOM + 1) + 1, rr * (ROOM + 1) + 1);
    let mut rng = Rng::new(seed);
    let mut g = vec![vec![b'#'; w]; h];
    for y in 0..rr {
        for x in 0..rc {
            for dz in 0..ROOM {
                for dx in 0..ROOM {
                    g[y * (ROOM + 1) + 1 + dz][x * (ROOM + 1) + 1 + dx] = b'.';
                }
            }
        }
    }
    // A random spanning tree of the rooms (depth-first, a shuffled neighbour order), from the
    // start room in the south-west corner.
    let start = (rr - 1) * rc;
    let mut parent = vec![usize::MAX; rooms];
    let mut seen = vec![false; rooms];
    let mut stack = vec![start];
    seen[start] = true;
    while let Some(&a) = stack.last() {
        let (x, y) = (a % rc, a / rc);
        let mut near: Vec<usize> = Vec::with_capacity(4);
        if x > 0 {
            near.push(a - 1);
        }
        if x + 1 < rc {
            near.push(a + 1);
        }
        if y > 0 {
            near.push(a - rc);
        }
        if y + 1 < rr {
            near.push(a + rc);
        }
        near.retain(|&b| !seen[b]);
        if near.is_empty() {
            stack.pop();
            continue;
        }
        let b = near[rng.range(0, near.len() as i64 - 1) as usize];
        seen[b] = true;
        parent[b] = a;
        stack.push(b);
    }
    // Depth of every room; the deepest is the goal (lowest index on a tie).
    let mut depth = vec![0usize; rooms];
    let mut order = vec![start];
    let mut i = 0;
    while i < order.len() {
        let a = order[i];
        for b in 0..rooms {
            if parent[b] == a {
                depth[b] = depth[a] + 1;
                order.push(b);
            }
        }
        i += 1;
    }
    let goal = (0..rooms).max_by_key(|&b| (depth[b], usize::MAX - b))?;
    // The main path, start first.
    let mut path = vec![goal];
    while let Some(&a) = path.last() {
        if a == start {
            break;
        }
        path.push(parent[a]);
    }
    path.reverse();
    let edges = path.len() - 1;
    let blocks = (locks + 1).min(edges);
    if blocks < 2 {
        return None;
    }
    let locks = blocks - 1;
    // Where each room's branch joins the main path (its index there).
    let mut attach = vec![0usize; rooms];
    for &a in &order {
        attach[a] = match path.iter().position(|&p| p == a) {
            Some(k) => k,
            None => attach[parent[a]],
        };
    }
    // Every tree edge is an open doorway first.
    for (b, &up) in parent.iter().enumerate() {
        if up != usize::MAX {
            let (c, r) = doorway(rc, up, b);
            g[r][c] = b'.';
        }
    }
    // Pick `blocks` distinct main-path edges (1-based: edge k leads into path[k]); the gate is
    // one of them at random, the locks take letters in path order.
    let mut chosen: Vec<usize> = Vec::new();
    while chosen.len() < blocks {
        let k = rng.range(1, edges as i64) as usize;
        if !chosen.contains(&k) {
            chosen.push(k);
        }
    }
    chosen.sort_unstable();
    let gate_at = rng.range(0, blocks as i64 - 1) as usize;
    let mut letter = 0u8;
    let mut kinds = Vec::with_capacity(blocks);
    for (n, &k) in chosen.iter().enumerate() {
        let kind = if n == gate_at {
            Block::Gate
        } else {
            letter += 1;
            Block::Lock(b'A' + letter - 1)
        };
        let (c, r) = doorway(rc, path[k - 1], path[k]);
        g[r][c] = match kind {
            Block::Lock(l) => l,
            Block::Gate => b'D',
        };
        kinds.push((k, kind));
    }
    debug_assert_eq!(letter as usize, locks);
    // A low wall in one open doorway of the main path, when the size has one.
    if hurdle {
        let open: Vec<usize> = (1..=edges).filter(|k| !chosen.contains(k)).collect();
        if !open.is_empty() {
            let k = open[rng.range(0, open.len() as i64 - 1) as usize];
            let (c, r) = doorway(rc, path[k - 1], path[k]);
            g[r][c] = b'^';
        }
    }
    // Start and goal in the middle of their rooms.
    let centre = |a: usize| ((a % rc) * (ROOM + 1) + 1 + ROOM / 2, (a / rc) * (ROOM + 1) + 1 + ROOM / 2);
    let (sc, sr) = centre(start);
    g[sr][sc] = b'@';
    let (gc, gr) = centre(goal);
    g[gr][gc] = b'G';
    // Each key or plate goes in a room reachable before its doorway: a side room when there is
    // one (hard picks the deepest of them, the others at random), else a room of the path.
    let free_tile = |g: &mut Vec<Vec<u8>>, rng: &mut Rng, a: usize, mark: u8| -> Option<(usize, usize)> {
        let (x0, y0) = ((a % rc) * (ROOM + 1) + 1, (a / rc) * (ROOM + 1) + 1);
        for _ in 0..40 {
            let c = x0 + rng.range(0, ROOM as i64 - 1) as usize;
            let r = y0 + rng.range(0, ROOM as i64 - 1) as usize;
            if g[r][c] == b'.' {
                g[r][c] = mark;
                return Some((c, r));
            }
        }
        None
    };
    for &(k, kind) in &kinds {
        let side: Vec<usize> = (0..rooms)
            .filter(|&a| attach[a] < k && !path.contains(&a))
            .collect();
        let count = match kind {
            Block::Lock(_) => 1,
            Block::Gate => plates,
        };
        for _ in 0..count {
            let room = if side.is_empty() {
                path[rng.range(0, k as i64 - 1) as usize]
            } else if difficulty == Difficulty::Hard {
                *side.iter().max_by_key(|&&a| (depth[a], usize::MAX - a))?
            } else {
                side[rng.range(0, side.len() as i64 - 1) as usize]
            };
            let mark = match kind {
                Block::Lock(l) => l.to_ascii_lowercase(),
                Block::Gate => b'o',
            };
            free_tile(&mut g, &mut rng, room, mark)?;
        }
    }
    // A coin in every room but the start's, two in the goal's.
    for a in 0..rooms {
        let n = if a == start { 0 } else if a == goal { 2 } else { 1 };
        for _ in 0..n {
            free_tile(&mut g, &mut rng, a, b'*')?;
        }
    }
    let map: Vec<String> = g.into_iter().map(|r| String::from_utf8_lossy(&r).into_owned()).collect();
    // The route must reach the goal (it does by construction; a level that did not is dropped).
    route_length(&map)?;
    Some(Layout { map })
}

/// The autopilot's waypoints: for each blocked doorway along the way, in the order the route
/// meets them, its key or plates; then the goal. Read back from the map, so a map edited by
/// hand gets a route too (and `route_length` says whether it works).
pub(crate) fn route_of(map: &[String]) -> Vec<(usize, usize)> {
    let tiles: Vec<(usize, usize, u8)> = map
        .iter()
        .enumerate()
        .flat_map(|(r, row)| row.bytes().enumerate().map(move |(c, b)| (c, r, b)))
        .collect();
    let find = |m: u8| tiles.iter().filter(move |t| t.2 == m).map(|t| (t.0, t.1));
    let Some(start) = find(b'@').next() else {
        return Vec::new();
    };
    let Some(goal) = find(b'G').next() else {
        return Vec::new();
    };
    // Doorways in the order the walk from the start meets them: by their distance over the
    // map with every door open.
    let dist = distances(map, start, &|_| true);
    let mut doors: Vec<(usize, u8)> = tiles
        .iter()
        .filter(|t| t.2.is_ascii_uppercase() && t.2 != b'G')
        .map(|t| (dist[t.1 * map[0].len() + t.0], t.2))
        .collect();
    doors.sort_unstable();
    let mut route = Vec::new();
    for (_, d) in doors {
        if d == b'D' {
            route.extend(find(b'o'));
        } else {
            route.extend(find(d.to_ascii_lowercase()));
        }
    }
    route.push(goal);
    route
}

/// Tiles walked along the route, opening each door as its key or plates are reached, or
/// `None` when a waypoint cannot be reached.
pub(crate) fn route_length(map: &[String]) -> Option<usize> {
    let w = map.first()?.len();
    let mut at = map
        .iter()
        .enumerate()
        .find_map(|(r, row)| row.find('@').map(|c| (c, r)))?;
    let mut open: Vec<u8> = Vec::new();
    let plates = map.iter().flat_map(|r| r.bytes()).filter(|&b| b == b'o').count();
    let mut pressed = 0;
    let mut total = 0;
    for (c, r) in route_of(map) {
        let ok = |b: u8| !(b.is_ascii_uppercase() && b != b'G') || open.contains(&b);
        let d = distances(map, at, &ok)[r * w + c];
        if d == usize::MAX {
            return None;
        }
        total += d;
        at = (c, r);
        let b = map[r].as_bytes()[c];
        if b.is_ascii_lowercase() && b != b'o' {
            open.push(b.to_ascii_uppercase());
        }
        if b == b'o' {
            pressed += 1;
            if pressed == plates {
                open.push(b'D');
            }
        }
    }
    Some(total)
}

/// Steps from `from` to every tile over floor (anything but `#`), through the doorways `ok`
/// lets pass; `usize::MAX` where it cannot go.
fn distances(map: &[String], from: (usize, usize), ok: &dyn Fn(u8) -> bool) -> Vec<usize> {
    let (w, h) = (map[0].len(), map.len());
    let tile = |c: usize, r: usize| map[r].as_bytes()[c];
    let mut d = vec![usize::MAX; w * h];
    let mut q = VecDeque::from([from]);
    d[from.1 * w + from.0] = 0;
    while let Some((c, r)) = q.pop_front() {
        let here = d[r * w + c];
        for (nc, nr) in [(c + 1, r), (c.wrapping_sub(1), r), (c, r + 1), (c, r.wrapping_sub(1))] {
            if nc >= w || nr >= h || d[nr * w + nc] != usize::MAX {
                continue;
            }
            let b = tile(nc, nr);
            if b == b'#' || !ok(b) {
                continue;
            }
            d[nr * w + nc] = here + 1;
            q.push_back((nc, nr));
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(m: &[String], b: u8) -> usize {
        m.iter().flat_map(|r| r.bytes()).filter(|&x| x == b).count()
    }

    #[test]
    fn same_seed_same_level() {
        let a = layout(7, Size::Medium, Difficulty::Normal);
        let b = layout(7, Size::Medium, Difficulty::Normal);
        assert_eq!(a.map, b.map);
        assert_eq!(route_of(&a.map), route_of(&b.map));
        assert_ne!(a.map, layout(8, Size::Medium, Difficulty::Normal).map);
    }

    /// Every size and difficulty on many seeds: walled, one start and goal, a key for every
    /// door and plates for the gate, the route walks to the goal, and the goal cannot be
    /// reached with the blocked doorways shut.
    #[test]
    fn every_level_is_walled_and_its_route_wins() {
        for seed in 1..60 {
            for size in [Size::Small, Size::Medium, Size::Large] {
                for d in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
                    let l = layout(seed, size, d);
                    let m = &l.map;
                    let route = route_of(m);
                    let (w, h) = (m[0].len(), m.len());
                    assert_eq!(count(m, b'@'), 1);
                    assert_eq!(count(m, b'G'), 1);
                    assert_eq!(count(m, b'D'), 1, "{seed} {size:?} {d:?}: a gate");
                    assert!(count(m, b'o') >= 1);
                    let locks = (b'A'..=b'C').filter(|&l| count(m, l) == 1).count();
                    assert!(locks >= 1, "{seed} {size:?} {d:?}: {m:?}");
                    for l in b'A'..b'A' + locks as u8 {
                        assert_eq!(count(m, l.to_ascii_lowercase()), 1, "key for {}", l as char);
                    }
                    for (r, row) in m.iter().enumerate() {
                        for (c, b) in row.bytes().enumerate() {
                            if c == 0 || r == 0 || c == w - 1 || r == h - 1 {
                                assert_eq!(b, b'#');
                            }
                        }
                    }
                    assert!(route_length(m).is_some(), "{seed} {size:?} {d:?}: {m:?}");
                    assert_eq!(route.last(), m.iter().enumerate().find_map(|(r, row)| row.find('G').map(|c| (c, r))).as_ref());
                    // Shut doorways keep the goal out of reach.
                    let start = m.iter().enumerate().find_map(|(r, row)| row.find('@').map(|c| (c, r))).unwrap();
                    let goal = route.last().copied().unwrap();
                    let shut = distances(m, start, &|b: u8| !(b.is_ascii_uppercase() && b != b'G'));
                    assert_eq!(shut[goal.1 * w + goal.0], usize::MAX, "{seed}: goal open");
                }
            }
        }
    }

    #[test]
    fn harder_levels_have_more_locks() {
        let locks = |d| {
            (1..30)
                .map(|s| {
                    let m = layout(s, Size::Large, d).map;
                    (b'A'..=b'C').filter(|&l| count(&m, l) == 1).count()
                })
                .sum::<usize>()
        };
        assert!(locks(Difficulty::Easy) < locks(Difficulty::Normal));
        assert!(locks(Difficulty::Normal) < locks(Difficulty::Hard));
    }
}

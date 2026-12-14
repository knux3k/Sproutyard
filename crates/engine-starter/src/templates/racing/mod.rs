//! Template `racing` (TPL-6, decision 0753): a car race, 3D. A track is generated from the
//! seed as a closed loop through a ring of control points, drawn as a swept road (`Path` and
//! `PathSweep`, WLD-2) with a ring of numbered gates across it; your car and the rivals' are the
//! `car` kit's (`Vehicle` on ray-cast wheels, gates, laps, a pure-pursuit driver). The rivals are
//! that driver at a lower top speed. The proof is the autopilot (the same driver, faster than
//! any rival) crossing the line first.
//!
//! C view: the level is a `Vec<String>` of text rows, one row a control point in driving
//! order, holding its distance from the middle of the field in metres; the points lie at the
//! equal angles of a ring. The generator owns the rows and the shared code only borrows them
//! as `&[String]`; the polyline of the road is derived from them on demand ([`Track`]) and
//! owns its own `Vec`s.

use crate::level::Rng;
use crate::template::{Guess, Slot, SlotKind, colors, entity, resource, rgba, transform};
use crate::templates::TemplateDef;
use crate::{Brief, Difficulty, Size, View};
use serde_json::{Value, json};

pub static DEF: TemplateDef = TemplateDef {
    name: "racing",
    describe: "Car race, 3D: a generated track, laps and rivals that follow the racing line;\ncross the line first.",
    means: "3D racing: laps and rivals",
    verb: "race round the track and win",
    keywords: &[
        "race", "racing", "racer", "car", "cars", "drive", "driving", "lap", "laps", "track",
        "circuit", "kart", "rally", "drift",
    ],
    views: &[View::ThreeD],
    kits: &["menus", "car"],
    goal: "the autopilot drives every lap and crosses the line before every rival",
    deaths: &[],
    controls: "W/S or the triggers throttle and brake, A/D or the left stick steer, Space or pad South the handbrake (drift). R restarts after the race. F1 toggles the autopilot.",
    readme: "\n## The track\n\nThe map has a row for each control point of the track, in driving order: its distance from the middle in metres (the points stand at equal angles round it). A closed curve through them is the road (`Path` with a swept `PathSweep`, 12 m wide), and numbered gates (`gate0` is the line) stand across it about every 22 m: a gate counts only when it is the next one, so cutting across the infield counts nothing. You start at the front of the grid, the rivals behind you. The cars, the drift and the lap clock are the `car` kit's (`scenes/kits/car/`); a rival is the kit's driver (`bot`) with its own top speed (`cars` in CONFIG: slower than the autopilot, and the nearer to it the harder the game). Cars pass through one another (they are on a layer that touches only the ground and the gates). The race is over when the first car has finished all laps: it is won if that car is yours.\n",
    enemy_mark: '\0',
    sfx: &[("lap", "coin"), ("won", "win"), ("lost", "lose")],
    counts: None,
    script: include_str!("game.ts"),
    slots,
    actions: &[
        (
            "throttle",
            &[
                ("key:KeyW", 1.0),
                ("key:ArrowUp", 1.0),
                ("key:KeyS", -1.0),
                ("key:ArrowDown", -1.0),
                ("pad:RightTrigger", 1.0),
                ("pad:LeftTrigger", -1.0),
            ],
        ),
        (
            "steer",
            &[
                ("key:KeyD", 1.0),
                ("key:ArrowRight", 1.0),
                ("key:KeyA", -1.0),
                ("key:ArrowLeft", -1.0),
                ("axis:LeftStickX", 1.0),
            ],
        ),
        ("handbrake", &[("key:Space", 1.0), ("pad:South", 1.0)]),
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
    Slot::new("player", model(1.2, 6000), "a small red racing car seen from behind, nose pointing away", [0.9, 0.25, 0.15], Guess::Reader),
    Slot::new("enemy", model(1.2, 6000), "a small blue racing car seen from behind, nose pointing away", [0.2, 0.5, 0.9], Guess::Reader),
];

fn slots(_view: View) -> &'static [Slot] {
    &SLOTS
}

/// Road width and the distance between gates, in metres.
const ROAD: f64 = 12.0;
const GATE_GAP: f64 = 22.0;
/// Metres between two points of the road's polyline (about).
const STEP: f64 = 3.0;
/// The nearest and the farthest a control point lies from the middle, in metres.
const NEAR: i64 = 52;
const FAR: i64 = 76;

/// Control points of the ring by size, and laps.
fn points_of(size: Size) -> usize {
    match size {
        Size::Small => 8,
        Size::Medium => 10,
        Size::Large => 12,
    }
}

fn laps_of(size: Size) -> u32 {
    match size {
        Size::Small => 2,
        _ => 3,
    }
}

/// Rivals by size.
fn rivals_of(size: Size) -> usize {
    match size {
        Size::Small => 2,
        Size::Medium => 3,
        Size::Large => 4,
    }
}

/// The autopilot's top speed in m/s (the kit's `bot_speed` default), and each rival's: the
/// rivals are the same driver, slower, and the harder the level the nearer to the autopilot.
const AUTOPILOT: f64 = 22.0;

fn rival_speed(difficulty: Difficulty, i: usize) -> f64 {
    let base = match difficulty {
        Difficulty::Easy => 14.0,
        Difficulty::Normal => 17.0,
        Difficulty::Hard => 19.0,
    };
    base + 0.5 * i as f64
}

/// cos and sin of the ring's angles in thousandths, for 8, 10 and 12 points (a table, so the
/// level is the same on every platform).
fn ring(n: usize) -> (&'static [i64], &'static [i64]) {
    match n {
        8 => (
            &[1000, 707, 0, -707, -1000, -707, 0, 707],
            &[0, 707, 1000, 707, 0, -707, -1000, -707],
        ),
        10 => (
            &[1000, 809, 309, -309, -809, -1000, -809, -309, 309, 809],
            &[0, 588, 951, 951, 588, 0, -588, -951, -951, -588],
        ),
        _ => (
            &[1000, 866, 500, 0, -500, -866, -1000, -866, -500, 0, 500, 866],
            &[0, 500, 866, 1000, 866, 500, 0, -500, -866, -1000, -866, -500],
        ),
    }
}

fn level(brief: &Brief, seed: u64) -> Vec<String> {
    circuit(seed, brief.size, brief.difficulty)
}

/// The track as text rows, one control point a row (its distance from the middle in metres).
/// Each point lies within `step` metres of the one before it (and of the first, round the
/// loop), and they stand on a ring at equal angles, so the loop is star-shaped round the
/// middle: it cannot cross itself, and its bends are as sharp as `step` allows.
fn circuit(seed: u64, size: Size, difficulty: Difficulty) -> Vec<String> {
    let n = points_of(size);
    let step = match difficulty {
        Difficulty::Easy => 4,
        _ => 6,
    };
    let mut rng = Rng::new(seed);
    let mut r = vec![rng.range(NEAR + 6, FAR - 6)];
    for i in 1..n {
        let prev = r[i - 1];
        let mut next = (prev + rng.range(-step, step)).clamp(NEAR, FAR);
        if i == n - 1 {
            // Closing the loop: within `step` of the first radius too.
            next = next.clamp(r[0] - step, r[0] + step).clamp(NEAR, FAR);
            next = next.clamp(prev - step, prev + step);
        }
        r.push(next);
    }
    r.into_iter().map(|m| m.to_string()).collect()
}

/// The control points of a map, in driving order, in metres (x, z) from the middle.
fn control(map: &[String]) -> Vec<[f64; 2]> {
    let (cos, sin) = ring(map.len());
    map.iter()
        .enumerate()
        .map(|(i, row)| {
            let m = row.trim().parse::<i64>().unwrap_or(NEAR);
            let (c, s) = (cos.get(i).copied().unwrap_or(0), sin.get(i).copied().unwrap_or(0));
            [(m * c) as f64 / 1000.0, (m * s) as f64 / 1000.0]
        })
        .collect()
}

/// The road: a closed polyline in metres (the field's middle is the origin) and the distance
/// along it at each point. Owns both vectors.
struct Track {
    pts: Vec<[f64; 2]>,
    /// `cum[i]` is the length from point 0 to point i; `cum[len]` is the whole loop.
    cum: Vec<f64>,
}

impl Track {
    /// A Catmull-Rom curve through the control points, a point about every `STEP` metres.
    fn new(map: &[String]) -> Track {
        let c = control(map);
        let n = c.len();
        let mut pts: Vec<[f64; 2]> = Vec::new();
        for i in 0..n {
            let p0 = c[(i + n - 1) % n];
            let p1 = c[i];
            let p2 = c[(i + 1) % n];
            let p3 = c[(i + 2) % n];
            let len = ((p2[0] - p1[0]).powi(2) + (p2[1] - p1[1]).powi(2)).sqrt();
            let k = (len / STEP).ceil().max(1.0) as usize;
            for j in 0..k {
                let t = j as f64 / k as f64;
                let (t2, t3) = (t * t, t * t * t);
                let at = |a: usize| {
                    0.5 * (2.0 * p1[a]
                        + (-p0[a] + p2[a]) * t
                        + (2.0 * p0[a] - 5.0 * p1[a] + 4.0 * p2[a] - p3[a]) * t2
                        + (-p0[a] + 3.0 * p1[a] - 3.0 * p2[a] + p3[a]) * t3)
                };
                pts.push([at(0), at(1)]);
            }
        }
        let mut cum = vec![0.0];
        for i in 0..pts.len() {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            let d = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
            cum.push(cum[i] + d);
        }
        Track { pts, cum }
    }

    fn length(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    /// Position and unit direction of travel `d` metres from the line (wraps round the loop).
    fn at(&self, d: f64) -> ([f64; 2], [f64; 2]) {
        let n = self.pts.len();
        let len = self.length();
        if n < 2 || len <= 0.0 {
            return ([0.0, 0.0], [0.0, -1.0]);
        }
        let d = d.rem_euclid(len);
        // First point whose distance is past `d`: the segment is the one before it.
        let i = self.cum.partition_point(|&c| c <= d).clamp(1, n) - 1;
        let (a, b) = (self.pts[i], self.pts[(i + 1) % n]);
        let seg = (self.cum[i + 1] - self.cum[i]).max(1e-9);
        let t = (d - self.cum[i]) / seg;
        let dir = [(b[0] - a[0]) / seg, (b[1] - a[1]) / seg];
        ([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], dir)
    }

    /// Gates round the loop: gate `i` at `i / count` of the length.
    fn gate_count(&self) -> usize {
        ((self.length() / GATE_GAP).round() as usize).max(8)
    }
}

/// The turn of a yaw about +Y that points a body's forward (-Z) along `dir` (x, z): the
/// quaternion's y and w, without a trigonometric call.
fn car_yaw(dir: [f64; 2]) -> (f64, f64) {
    // forward = (-sin t, -cos t); half-angle formulas, sin(t/2) taking the sign of sin t.
    let cos_t = -dir[1];
    let w = ((1.0 + cos_t) / 2.0).max(0.0).sqrt();
    let y = ((1.0 - cos_t) / 2.0).max(0.0).sqrt();
    (if dir[0] > 0.0 { -y } else { y }, w)
}

/// The turn that points a body's local +Z along `dir`: a gate's thickness runs along the road.
fn gate_yaw(dir: [f64; 2]) -> (f64, f64) {
    // +Z goes to (sin p, cos p).
    let cos_p = dir[1];
    let w = ((1.0 + cos_p) / 2.0).max(0.0).sqrt();
    let y = ((1.0 - cos_p) / 2.0).max(0.0).sqrt();
    (if dir[0] < 0.0 { -y } else { y }, w)
}

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn r5(v: f64) -> f64 {
    (v * 100_000.0).round() / 100_000.0
}

/// The car colours of the rivals, in grid order.
const PAINT: [[f32; 3]; 4] = [
    [0.2, 0.5, 0.9],
    [0.95, 0.8, 0.2],
    [0.3, 0.8, 0.4],
    [0.7, 0.35, 0.85],
];

/// Metres from the line to the car at the front of the grid, and between rows.
const GRID_BACK: f64 = 6.0;
const GRID_ROW: f64 = 7.0;
const GRID_SIDE: f64 = 2.2;

/// Where car `i` starts: behind the line along the road, two to a row, the autopilot's car
/// (0) at the front. Returns x, z and the quaternion's y and w.
fn slot(t: &Track, i: usize) -> [f64; 4] {
    let back = GRID_BACK + GRID_ROW * (i / 2) as f64;
    let (p, dir) = t.at(-back);
    let side = if i.is_multiple_of(2) { -GRID_SIDE } else { GRID_SIDE };
    // The right of the direction of travel, seen from above with +Y up.
    let right = [-dir[1], dir[0]];
    let (qy, qw) = car_yaw(dir);
    [
        r3(p[0] + right[0] * side),
        r3(p[1] + right[1] * side),
        r5(qy),
        r5(qw),
    ]
}

fn config(brief: &Brief, map: &[String]) -> Value {
    let t = Track::new(map);
    let rivals = rivals_of(brief.size);
    let gates = t.gate_count();
    let gate_at: Vec<Value> = (0..gates)
        .map(|g| {
            let (p, _) = t.at(t.length() * g as f64 / gates as f64);
            json!([r3(p[0]), r3(p[1])])
        })
        .collect();
    let cars: Vec<Value> = (0..=rivals)
        .map(|i| {
            let [x, z, qy, qw] = slot(&t, i);
            let speed = if i == 0 { AUTOPILOT } else { rival_speed(brief.difficulty, i - 1) };
            json!({"x": x, "z": z, "qy": qy, "qw": qw, "speed": speed,
                   "paint": if i == 0 { Value::Null } else { json!(PAINT[(i - 1) % PAINT.len()].map(|c| r3(f64::from(c)))) }})
        })
        .collect();
    // Tuned 2026-12-14 (decision 0753); the car's own numbers are the kit's parameters.
    json!({
        "laps": laps_of(brief.size), "length": r3(t.length()), "countdown": 3,
        "gates": gate_at, "cars": cars,
    })
}

fn scene(brief: &Brief, map: &[String], ops: &mut Vec<Value>) {
    let (bg, accent) = colors(brief);
    let t = Track::new(map);
    let sky = [bg[0] * 0.5 + 0.35, bg[1] * 0.5 + 0.4, bg[2] * 0.5 + 0.5];
    ops.push(resource(
        "PhysicsSettings",
        json!({"gravity": {"x": 0.0, "y": -9.81, "z": 0.0}, "mode": "Dim3"}),
    ));
    ops.push(resource("AmbientLight", json!({"color": rgba(sky), "intensity": 0.25})));
    ops.push(resource(
        "SkyLight",
        json!({"sky": rgba(sky), "ground": rgba([0.2, 0.28, 0.16]), "intensity": 0.6}),
    ));
    ops.push(resource("Shadows", json!({"distance": 60.0, "resolution": 2048, "softness": 1.5})));
    ops.push(resource("ToneMapping", json!({"exposure": 1.0})));
    ops.push(resource("Bloom", json!({"intensity": 0.1, "threshold": 1.0})));
    ops.push(resource("FrameInterpolation", json!({"on": true, "snap_distance": 5.0})));
    // The script spawns the cars from the kit's prefab (the scene's own ids are few and fixed).
    ops.push(resource("PrefabSet", json!({"files": ["kits/car/car.prefab.json"]})));
    // The chase camera is flown by the player's car script; it starts behind the grid.
    let [sx, sz, _, _] = slot(&t, 0);
    let (_, dir) = t.at(-GRID_BACK);
    ops.push(entity(
        1,
        "camera",
        json!({
            "Camera": {"clear_color": rgba(sky), "projection": {"Perspective": {"far": 400.0, "fov_y_degrees": 65.0, "near": 0.1}}},
            "LookAt": {"target": {"x": sx + dir[0] * 5.0, "y": 0.5, "z": sz + dir[1] * 5.0}, "up": {"x": 0.0, "y": 1.0, "z": 0.0}},
            "Transform": transform(sx - dir[0] * 8.0, 3.5, sz - dir[1] * 8.0),
        }),
    ));
    ops.push(entity(
        2,
        "sun",
        json!({"DirectionalLight": {"color": rgba([1.0, 0.95, 0.85]), "direction": {"x": -0.4, "y": -1.0, "z": -0.3}, "illuminance": 1.3}}),
    ));
    // Ground: a wide slab the wheels run on, grass-coloured; the road is a decal above it.
    let mut slab = transform(0.0, -0.5, 0.0);
    slab["scale"] = json!({"x": 260.0, "y": 1.0, "z": 260.0});
    ops.push(entity(
        6,
        "ground",
        json!({"Transform": slab, "Model": {"asset": "primitive:cube"},
               "Material": {"base_color": rgba([0.2, 0.34, 0.16]), "metallic": 0.0, "roughness": 0.95},
               "Collider": {"density": 1.0, "friction": 0.9, "restitution": 0.0, "sensor": false,
                            "shape": {"Cuboid": {"half_extents": {"x": 0.5, "y": 0.5, "z": 0.5}}}}}),
    ));
    // The road and its two kerbs: the same closed path, three outlines swept along it.
    let points: Vec<Value> = t
        .pts
        .iter()
        .map(|p| json!({"x": r3(p[0]), "y": 0.05, "z": r3(p[1])}))
        .collect();
    let half = ROAD / 2.0;
    let sweeps: [(u64, &str, Value, [f32; 3], f64); 3] = [
        (7, "road", json!([[-half, 0.0], [half, 0.0]]), [0.14, 0.14, 0.16], 0.9),
        (
            8,
            "kerb-left",
            json!([[-half - 0.7, 0.0], [-half - 0.7, 0.06], [-half, 0.06], [-half, 0.0]]),
            [0.9, 0.9, 0.9],
            0.7,
        ),
        (
            9,
            "kerb-right",
            json!([[half, 0.0], [half, 0.06], [half + 0.7, 0.06], [half + 0.7, 0.0]]),
            [accent[0], accent[1], accent[2]],
            0.7,
        ),
    ];
    for (id, name, outline, color, rough) in sweeps {
        let outline: Vec<Value> = outline
            .as_array()
            .map(|a| a.iter().map(|p| json!({"x": p[0], "y": p[1]})).collect())
            .unwrap_or_default();
        ops.push(entity(
            id,
            name,
            json!({
                "Transform": transform(0.0, 0.0, 0.0),
                "Path": {"points": points, "closed": true, "kind": "Straight"},
                "PathSweep": {"mesh": format!("track-{name}"), "outline": outline, "u": [], "closed": false,
                              "smooth": false, "caps": false, "banks": [], "step": 1.0, "uv_length": 4.0},
                "Model": {"asset": format!("mesh:track-{name}")},
                "Material": {"base_color": rgba(color), "metallic": 0.0, "roughness": rough},
            }),
        ));
    }
    // The gates, from `gate0` (the line) round the loop: sensor strips across the road, long
    // across, thin along it (the kit's gate prefab, set into the scene at its place).
    let gates = t.gate_count();
    for g in 0..gates {
        let (p, dir) = t.at(t.length() * g as f64 / gates as f64);
        let (qy, qw) = gate_yaw(dir);
        let white = [0.95, 0.95, 0.85];
        ops.push(entity(
            100 + g as u64,
            &format!("gate{g}"),
            json!({
                "Transform": {"translation": {"x": r3(p[0]), "y": 0.08, "z": r3(p[1])},
                              "rotation": {"x": 0.0, "y": r5(qy), "z": 0.0, "w": r5(qw)},
                              "scale": {"x": ROAD + 2.0, "y": 0.02, "z": if g == 0 { 1.6 } else { 0.4 }}},
                "Model": {"asset": "primitive:cube"},
                "Material": {"base_color": rgba(white), "metallic": 0.0, "roughness": 0.6},
                "Collider": {"density": 1.0, "friction": 0.0, "restitution": 0.0, "sensor": true,
                             "shape": {"Cuboid": {"half_extents": {"x": 0.5, "y": 40.0, "z": 0.5}}}},
            }),
        ));
    }
}

/// Time for the autopilot to drive every lap at a quarter of its top speed (a car held back by
/// a bad corner takes longer than the pace), after the countdown and a few seconds to start.
fn proof_ticks(brief: &Brief, map: &[String]) -> u64 {
    let t = Track::new(map);
    let metres = t.length() * f64::from(laps_of(brief.size));
    ((metres / (AUTOPILOT / 4.0)) as u64 + 3 + 10) * 60
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [Size; 3] = [Size::Small, Size::Medium, Size::Large];
    const LEVELS: [Difficulty; 3] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard];

    #[test]
    fn same_seed_same_circuit() {
        let a = circuit(7, Size::Medium, Difficulty::Normal);
        assert_eq!(a, circuit(7, Size::Medium, Difficulty::Normal));
        assert_ne!(a, circuit(8, Size::Medium, Difficulty::Normal));
    }

    /// The radius of the circle through three points, in metres.
    fn radius(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
        let (ab, bc, ca) = (dist(a, b), dist(b, c), dist(c, a));
        let cross = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs();
        if cross < 1e-9 { f64::MAX } else { ab * bc * ca / (2.0 * cross) }
    }

    fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
    }

    /// Every size, difficulty and seed: the loop has every letter once, no bend is tighter
    /// than a road and a margin, and no two parts of the road that are far apart along it come
    /// near each other (a car can not cut across, and the sweep can not fold).
    #[test]
    fn every_circuit_is_a_road_that_can_be_driven() {
        for seed in 1..80 {
            for size in SIZES {
                for diff in LEVELS {
                    let m = circuit(seed, size, diff);
                    let tag = format!("seed {seed} {size:?} {diff:?}");
                    assert_eq!(m.len(), points_of(size), "{tag}: a row a point");
                    assert!(m.iter().all(|r| r.parse::<i64>().is_ok_and(|v| (NEAR..=FAR).contains(&v))), "{tag}");
                    let t = Track::new(&m);
                    let n = t.pts.len();
                    let mut tight = f64::MAX;
                    for i in 0..n {
                        tight = tight.min(radius(t.pts[(i + n - 1) % n], t.pts[i], t.pts[(i + 1) % n]));
                    }
                    assert!(tight >= 14.0, "{tag}: tightest bend {tight:.1} m");
                    for i in 0..n {
                        for j in i + 1..n {
                            let along = (t.cum[j] - t.cum[i]).min(t.length() - (t.cum[j] - t.cum[i]));
                            if along > 45.0 {
                                let d = dist(t.pts[i], t.pts[j]);
                                assert!(d >= 20.0, "{tag}: {d:.1} m between parts {along:.0} m apart");
                            }
                        }
                    }
                    assert!(t.length() > 220.0 && t.length() < 520.0, "{tag}: {} m", t.length());
                    assert!(t.gate_count() >= 8, "{tag}");
                }
            }
        }
    }

    /// The grid is behind the line along the road and on it, the front car first.
    #[test]
    fn the_grid_stands_on_the_road_behind_the_line() {
        for seed in 1..20 {
            let m = circuit(seed, Size::Large, Difficulty::Normal);
            let t = Track::new(&m);
            for i in 0..=rivals_of(Size::Large) {
                let s = slot(&t, i);
                let nearest = t
                    .pts
                    .iter()
                    .map(|p| dist(*p, [s[0], s[1]]))
                    .fold(f64::MAX, f64::min);
                assert!(nearest < ROAD / 2.0, "seed {seed} car {i}: {nearest:.1} m from the road");
            }
        }
    }

    #[test]
    fn rivals_are_slower_than_the_autopilot() {
        for d in LEVELS {
            for i in 0..4 {
                assert!(rival_speed(d, i) <= AUTOPILOT - 1.0, "{d:?} {i}");
            }
        }
    }

    #[test]
    fn yaws_point_where_they_should() {
        // Travelling to -Z needs no turn; to +X a quarter turn to the right (negative y).
        assert_eq!(car_yaw([0.0, -1.0]), (0.0, 1.0));
        let (y, w) = car_yaw([1.0, 0.0]);
        assert!(y < 0.0 && (y * y + w * w - 1.0).abs() < 1e-9);
        // A gate's thickness along +Z: no turn when the road runs to +Z.
        assert_eq!(gate_yaw([0.0, 1.0]), (0.0, 1.0));
    }
}

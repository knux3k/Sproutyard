//! Full characters of a crowd drawn with their crowd's parts (package ANI-17, decisions 0839,
//! 0840, 0846): the picture of a walking copy and the picture of the character that took over
//! from it are compared pixel by pixel, and parts are held off the body.

#![cfg(all(feature = "anim", feature = "script"))]

use bevy_ecs::entity::Entity;
use engine_agent::Agent;
use engine_anim::body::character_of;
use engine_anim::crowd::swap_layers;
use engine_anim::{AnimGait, Animator, GaitLeg};
use engine_assets::crowd::{CrowdBake, load_crowd_bake};
use engine_assets::parts::{PartLibrary, PartVariant, Place};
use engine_core::Sim;
use engine_core::builtin::SceneRef;
use engine_core::gait::{CrowdGaits, GaitClock};
use engine_core::scene::SceneId;
use engine_core::spatial::{
    Body, BodyTable, CrowdCopy, CrowdDraw, EasedPart, EasedParts, Model, Quat, Transform, Vec3,
};
use engine_render::{Gpu, Offscreen};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const DT: f32 = 1.0 / 60.0;
const CROWD: u64 = 3;
const SIZE: u32 = 384;
const SCRIPT: &str = r#"export function update(self: Entity): void {
  const knight = engine.entity(50)!;
  const head = engine.bodyPick(knight, { x: 0, y: 1.6, z: 5 }, { x: 0, y: 0, z: -1 });
  const near = engine.bodyPick(50, { x: 0, y: 1.6, z: 0.9 }, null, 0.5);
  const none = engine.bodyPick(50, { x: 9, y: 1.6, z: 5 }, { x: 0, y: 0, z: -1 });
  if (!head || !near || none || near.place !== head.place) throw new Error(`picked ${JSON.stringify([head, near, none])}`);
  engine.bodyEase(knight, [{ place: head.place, layer: head.layer, lift: 0.25, shift: { x: 0.5, y: 0, z: 0 }, mark: 1 }]);
  engine.log(`held ${head.place} ${head.layer} ${head.variant}`);
}
"#;

fn examples() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples")).to_path_buf()
}

/// The knight's skinned pieces as a library: each place its own piece, the helmet over the
/// head, and a sleeve over the left arm (the arm's piece, a little thicker).
fn library(bake: &CrowdBake) -> PartLibrary {
    let model = engine_assets::load_model("assets/knight.glb", &examples()).unwrap();
    let piece = |node: &str| {
        let n = model.rig.node(node);
        let p = model.parts.iter().find(|p| p.node == n).unwrap();
        let mut m = p.mesh.clone();
        match p.skin {
            Some(s) => {
                let first = bake.skin_first[s] as u16;
                m.joints.iter_mut().flatten().for_each(|j| *j += first);
            }
            None => {
                let slot = bake.node_slot(n.unwrap()).unwrap() as u16;
                m.joints = vec![[slot; 4]; m.positions.len()];
                m.weights = vec![[1.0, 0.0, 0.0, 0.0]; m.positions.len()];
            }
        }
        m
    };
    let place = |name: &str| Place {
        name: name.into(),
        surface: piece(&format!("Knight_{name}")),
        variants: Vec::new(),
        children: Vec::new(),
        past: Vec::new(),
        worn: [Vec::new(), Vec::new()],
        covers: Vec::new(),
    };
    let worn = |name: &str, mesh| PartVariant {
        name: name.into(),
        mesh,
        gap: 0.0,
        large: true,
    };
    let mut sleeve = piece("Knight_ArmLeft");
    for (p, n) in sleeve.positions.iter_mut().zip(&sleeve.normals) {
        *p = std::array::from_fn(|k| p[k] + 0.02 * n[k]);
    }
    let mut lib = PartLibrary {
        bake: "knight-walk.crowd".into(),
        places: ["ArmLeft", "ArmRight", "Body", "Head", "LegLeft", "LegRight"]
            .map(place)
            .to_vec(),
        look: None,
    };
    lib.places[0].worn[1].push(worn("sleeve", sleeve));
    lib.places[3].worn[1].push(worn("helmet", piece("Knight_Helmet")));
    lib.places[3].covers.push("over/helmet".into());
    lib
}

struct Stage {
    dir: engine_host::TempDir,
    scene: PathBuf,
    bake: CrowdBake,
}

fn stage() -> Stage {
    let dir = engine_host::temp_dir("body-picture").unwrap();
    let at = dir.path().join("assets");
    std::fs::create_dir_all(&at).unwrap();
    for f in ["knight.glb", "knight-walk.crowd"] {
        std::fs::copy(examples().join("assets").join(f), at.join(f)).unwrap();
    }
    let bake = load_crowd_bake("assets/knight-walk.crowd", dir.path()).unwrap();
    std::fs::write(at.join("knight.parts"), library(&bake).to_bytes()).unwrap();
    let v = |x: f64, y: f64, z: f64| json!({ "x": x, "y": y, "z": z });
    let scene: Value = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "AmbientLight": { "color": { "r": 0.6, "g": 0.7, "b": 1.0, "a": 1.0 }, "intensity": 0.4 },
            "FixedStep": { "dt": DT } },
        "entities": [
            { "id": 1, "name": "camera", "components": {
                "Camera": { "clear_color": { "r": 0.55, "g": 0.68, "b": 0.85, "a": 1.0 },
                    "projection": { "Perspective": { "far": 100.0, "fov_y_degrees": 40.0, "near": 0.1 } } },
                "LookAt": { "target": v(0.0, 1.0, 0.0), "up": v(0.0, 1.0, 0.0) },
                "Transform": { "translation": v(3.0, 1.6, 3.4), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) } } },
            { "id": 2, "name": "sun", "components": { "DirectionalLight": {
                "color": { "r": 1.0, "g": 0.96, "b": 0.9, "a": 1.0 }, "direction": v(-0.9, -1.0, -0.5), "illuminance": 1.1 } } },
            { "id": CROWD, "name": "crowd", "components": {
                "CrowdDraw": { "bake": "assets/knight-walk.crowd", "near": 30.0, "mid": 60.0, "far": 0.0,
                    "shadows": true, "copies": [] },
                "CrowdGait": { "arms": 0.0 }, "CrowdParts": { "library": "assets/knight.parts" } } }
        ] });
    let scene_file = dir.path().join("close-up.scene.json");
    std::fs::write(&scene_file, scene.to_string()).unwrap();
    Stage {
        scene: scene_file,
        dir,
        bake,
    }
}

/// A copy walking a circle for `ticks`, as the crowd draws it; the last tick not yet stepped.
struct Walked {
    sim: Sim,
    clock: GaitClock,
    copy: CrowdCopy,
}

impl Walked {
    fn start(s: &Stage, body: Body, parts: &[u8]) -> Self {
        let mut sim = engine_agent::engine::load_file(&s.scene, "close-up", 1).unwrap();
        let mut table = BodyTable::default();
        table.set(1, body).unwrap();
        table.set_parts(1, parts).unwrap();
        sim.world.insert_resource(table);
        Self {
            sim,
            clock: GaitClock::default(),
            copy: CrowdCopy {
                body: 1,
                ..CrowdCopy::default()
            },
        }
    }

    fn step(&mut self, speed: f32, turn: f32, shown: bool) {
        let legs = self.sim.world.get_resource::<CrowdGaits>();
        if let Some(legs) = legs.and_then(|g| g.0.get(&CROWD)).cloned() {
            let yaw = self.clock.yaw + turn * DT;
            let own = legs.of(1);
            self.clock
                .advance(own, legs.weight, 1.0, speed * DT, Some(yaw), DT);
            self.copy.position.x += yaw.sin() * speed * DT;
            self.copy.position.z += yaw.cos() * speed * DT;
            self.copy.yaw_degrees = self.clock.yaw.to_degrees();
            self.copy.walk = Some(self.clock.walk(own, legs.weight, 1.0, 0.0));
        }
        let crowd = find(&mut self.sim, CROWD);
        let copies = if shown { vec![self.copy] } else { Vec::new() };
        self.sim.world.get_mut::<CrowdDraw>(crowd).unwrap().copies = copies;
    }

    fn place(&self) -> Transform {
        let half = self.clock.yaw / 2.0;
        Transform {
            translation: self.copy.position,
            rotation: Quat {
                x: 0.0,
                y: half.sin(),
                z: 0.0,
                w: half.cos(),
            },
            ..Transform::default()
        }
    }

    /// Puts the full character in the copy's place, as it is at the end of the tick just done.
    fn swap(&mut self, s: &Stage, body: &Body) -> Entity {
        let seconds = self.sim.tick() as f64 * f64::from(DT);
        let c = character_of(&s.bake, &self.copy, SceneRef(CROWD), Some(body), seconds);
        let mut e = self.sim.world.spawn((
            SceneId(50),
            Model {
                asset: "assets/knight.glb".into(),
            },
            self.place(),
            Animator {
                layers: swap_layers(&s.bake, &self.copy, seconds),
            },
            c.body,
            gait(),
        ));
        if let Some(g) = c.gait {
            e.insert(g);
        }
        if let Some(l) = c.legs {
            e.insert(l);
        }
        e.id()
    }

    fn picture(&self, gpu: &Gpu, s: &Stage) -> (Vec<u8>, engine_render::RenderStats) {
        let mut off = Offscreen::new(gpu, SIZE, SIZE, 4, s.dir.path().to_path_buf());
        let frame = engine_render::extract(&self.sim.world);
        let stats = off.render(gpu, &frame, None).unwrap();
        (off.read_pixels(gpu).unwrap(), stats)
    }
}

fn find(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|e| e.1.0 == id).unwrap().0
}

fn gait() -> AnimGait {
    let leg = |up: &str, low: &str, end: &str, pair, side: f32| {
        let s = if side < 0.0 { "l" } else { "r" };
        GaitLeg {
            bones: [up, low, end].map(|b| format!("{b}.{s}")).to_vec(),
            pair,
            side,
        }
    };
    AnimGait {
        legs: vec![
            leg("upperarm", "lowerarm", "hand", 0, -1.0),
            leg("upperarm", "lowerarm", "hand", 0, 1.0),
            leg("upperleg", "lowerleg", "foot", 1, -1.0),
            leg("upperleg", "lowerleg", "foot", 1, 1.0),
        ],
        hips: "hips".into(),
        spine: "spine".into(),
        stance: 1.0,
        weight: 0.4,
        ..AnimGait::default()
    }
}

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

/// Keeps a picture to look at when `SPROUTYARD_KEEP_PICTURES` names a folder.
fn keep(name: &str, pixels: &[u8]) {
    if let Ok(dir) = std::env::var("SPROUTYARD_KEEP_PICTURES") {
        let png = engine_assets::encode_png(SIZE, SIZE, pixels);
        std::fs::write(Path::new(&dir).join(format!("{name}.png")), png).unwrap();
    }
}

/// Pixels that differ by more than `by` in a channel, and the most any does.
fn apart(a: &[u8], b: &[u8], by: u8) -> (usize, u8) {
    let d = a.chunks(4).zip(b.chunks(4)).map(|(a, b)| {
        let of = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
        of.max().unwrap_or(0)
    });
    d.fold((0, 0), |(n, most), d| (n + usize::from(d > by), most.max(d)))
}

#[test]
fn a_character_looks_as_the_copy_it_took_over_from() {
    let Some(gpu) = gpu() else { return };
    let s = stage();
    let channel = &s.bake.body.as_ref().unwrap().channels[0];
    for (name, legs, stance, states) in [
        ("long", 2.0f32, 1.0f32, [0u8, 0, 0, 0]),
        ("short", 0.5, 1.0, [0; 4]),
        ("all-fours", 0.7, 0.0, [0; 4]),
        ("peg", 1.2, 1.0, [0, 0, 70, 0]),
        ("hop", 1.0, 1.0, [0, 0, 0, 255]),
    ] {
        let mut body = Body {
            set: 1,
            stance: (stance * 65535.0) as u16,
            ..Body::default()
        };
        body.channels[0] = channel.byte(legs);
        body.legs[..4].copy_from_slice(&states);
        // The helmet on, and no leg drawn where there is none.
        let mut parts = [0u8; 18];
        parts[12 + 3] = 1;
        parts[5] = if states[3] == 255 { 255 } else { 0 };
        let mut w = Walked::start(&s, body, &parts);
        for _ in 0..97 {
            w.step(1.0, 0.9, true);
            w.sim.step();
        }
        w.copy.position = Vec3::default();
        let crowd = find(&mut w.sim, CROWD);
        w.sim.world.get_mut::<CrowdDraw>(crowd).unwrap().copies = vec![w.copy];
        let (copy, drawn) = w.picture(&gpu, &s);
        let e = w.swap(&s, &body);
        w.sim.world.get_mut::<CrowdDraw>(crowd).unwrap().copies.clear();
        // One tick later both have gone on by one.
        w.step(1.0, 0.9, false);
        let place = w.place();
        w.sim.world.entity_mut(e).insert(place);
        w.sim.step();
        let (character, stats) = w.picture(&gpu, &s);
        w.sim.world.despawn(e);
        w.sim.world.get_mut::<CrowdDraw>(crowd).unwrap().copies = vec![w.copy];
        let (after, _) = w.picture(&gpu, &s);
        let (n, most) = apart(&after, &character, 24);
        let (moved, _) = apart(&copy, &after, 24);
        println!(
            "{name}: {n} of {} pixels differ (most {most}); a tick of walking moves {moved}",
            SIZE * SIZE
        );
        keep(&format!("{name}-copy"), &after);
        keep(&format!("{name}-character"), &character);
        assert_eq!(stats.triangles, drawn.triangles, "{name}: the same parts");
        assert!(n < 60, "{name}: {n} pixels differ");
        assert!(moved > 200, "{name}: nothing was drawn");
    }
}

#[test]
fn a_held_part_comes_off_and_shows_what_is_under_it() {
    let Some(gpu) = gpu() else { return };
    let s = stage();
    let channel = &s.bake.body.as_ref().unwrap().channels[0];
    let mut body = Body {
        set: 1,
        stance: u16::MAX,
        ..Body::default()
    };
    body.channels[0] = channel.byte(1.0);
    let mut parts = [0u8; 18];
    parts[12 + 3] = 1;
    let mut w = Walked::start(&s, body, &parts);
    for _ in 0..3 {
        w.step(0.0, 0.0, true);
        w.sim.step();
    }
    let e = w.swap(&s, &body);
    let crowd = find(&mut w.sim, CROWD);
    w.sim.world.get_mut::<CrowdDraw>(crowd).unwrap().copies.clear();
    w.sim.step();
    let (on, _) = w.picture(&gpu, &s);
    let hash = w.sim.state_hash();
    let held = |lift: f32, mark: f32| {
        vec![EasedPart {
            place: "Head".into(),
            layer: 2,
            lift,
            shift: Vec3::default(),
            mark,
        }]
    };
    let mut show = |name: &str, held: Vec<EasedPart>, parts: &[u8]| {
        let mut eased = EasedParts::default();
        eased.set(50, held).unwrap();
        w.sim.world.insert_resource(eased);
        let mut table = w.sim.world.resource_mut::<BodyTable>();
        table.set_parts(1, parts).unwrap();
        let (pixels, stats) = w.picture(&gpu, &s);
        keep(name, &pixels);
        (pixels, stats.triangles)
    };
    let (marked, _) = show("held-marked", held(0.0, 1.0), &parts);
    let (off, held_triangles) = show("held-off", held(0.5, 0.0), &parts);
    let (bare, bare_triangles) = show("bare", Vec::new(), &[0; 18]);
    let (back, _) = show("held-back", Vec::new(), &parts);
    assert!(back == on, "putting it back leaves nothing behind");
    let (rim, _) = apart(&on, &marked, 24);
    let (moved, _) = apart(&on, &off, 24);
    let (helmet, _) = apart(&bare, &off, 24);
    println!(
        "rim {rim}, moved {moved}, helmet beside the bare head {helmet}; triangles {held_triangles}, bare {bare_triangles}"
    );
    assert!(rim > 20 && moved > 200 && helmet > 100);
    // The head that the helmet covers is drawn again, beside the helmet.
    assert!(held_triangles > bare_triangles);
    assert_eq!(w.sim.state_hash(), hash, "looks stay out of the state hash");
    let _ = e;
}

/// The scene with a knight of its own (entity 50), its helmet on.
fn with_knight(s: &Stage, script: bool) -> PathBuf {
    let mut scene: Value = serde_json::from_slice(&std::fs::read(&s.scene).unwrap()).unwrap();
    let list = scene["entities"].as_array_mut().unwrap();
    list.push(json!({ "id": 50, "name": "knight", "components": {
        "Model": { "asset": "assets/knight.glb" },
        "Transform": serde_json::to_value(json!({ "translation": { "x": 0, "y": 0, "z": 0 },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } })).unwrap(),
        "Animator": { "layers": [{ "clip": "Idle", "time": 0.0, "speed": 1.0, "looping": true,
            "weight": 1.0, "target_weight": 1.0, "fade": 0.0 }] },
        "BodyCharacter": { "crowd": CROWD, "shape": [{ "channel": "legs", "value": 1.0 }], "stance": 1.0, "body": 1,
            "tint": { "r": 1, "g": 1, "b": 1, "a": 1 }, "second": { "r": 1, "g": 1, "b": 1, "a": 1 },
            "patch": 0, "patch_place": 0, "hide": 0 } } }));
    if script {
        std::fs::write(s.dir.path().join("hold.ts"), SCRIPT).unwrap();
        list.push(json!({ "id": 60, "name": "hand", "components": { "Script": { "path": "hold.ts" } } }));
    }
    let file = s.dir.path().join(format!("knight-{script}.scene.json"));
    std::fs::write(&file, scene.to_string()).unwrap();
    file
}

const HELMET_ON: [u8; 18] = {
    let mut p = [0; 18];
    p[12 + 3] = 1;
    p
};

#[test]
fn agents_pick_a_part_and_hold_it() {
    let s = stage();
    with_knight(&s, false);
    let mut agent = Agent::new(s.dir.path(), false);
    let call = |agent: &mut Agent, op: &str, input: Value| agent.call(op, input);
    let ok = |r: Result<Value, _>| -> Value { r.map_err(|e: engine_core::Errors| e.to_string()).unwrap() };
    let id = ok(call(
        &mut agent,
        "session_start",
        json!({ "scene": "knight-false.scene.json" }),
    ))["session"]
        .clone();
    ok(call(
        &mut agent,
        "body_set",
        json!({ "session": id, "index": 1, "parts": HELMET_ON }),
    ));
    ok(call(
        &mut agent,
        "session_step",
        json!({ "session": id, "ticks": 2 }),
    ));
    let ray = json!({ "session": id, "id": 50, "from": [0, 1.6, 5], "way": [0, 0, -1] });
    let on = ok(call(&mut agent, "body_pick", ray.clone()));
    assert_eq!(
        (&on["part"]["place"], &on["part"]["layer"], &on["part"]["variant"]),
        (&json!("Head"), &json!(2), &json!("helmet")),
        "{on}"
    );
    let held = json!([{ "place": "Head", "layer": 2, "shift": [2, 0, 0], "mark": 1 }]);
    ok(call(
        &mut agent,
        "body_ease",
        json!({ "session": id, "id": 50, "parts": held }),
    ));
    let under = ok(call(&mut agent, "body_pick", ray.clone()));
    assert_eq!(under["part"]["layer"], 0, "the head under it: {under}");
    ok(call(&mut agent, "body_ease", json!({ "session": id, "id": 50 })));
    assert_eq!(ok(call(&mut agent, "body_pick", ray)), on);
    // What is wrong is said.
    for (op, input) in [
        ("body_pick", json!({ "session": id, "id": 99, "from": [0, 0, 0] })),
        ("body_pick", json!({ "session": id, "id": 1, "from": [0, 0, 0] })),
        ("body_ease", json!({ "session": id, "id": 1 })),
    ] {
        assert!(call(&mut agent, op, input.clone()).is_err(), "{op} {input}");
    }
}

#[test]
fn a_script_picks_a_part_and_holds_it() {
    let s = stage();
    let mut sim = engine_agent::engine::load_file(&with_knight(&s, true), "hold", 1).unwrap();
    let mut table = BodyTable::default();
    table.set(1, Body::default()).unwrap();
    table.set_parts(1, &HELMET_ON).unwrap();
    sim.world.insert_resource(table);
    // The knight has a pose after its first tick.
    sim.step();
    let before = sim.world.resource::<EasedParts>().of(50).is_empty();
    sim.step();
    let parts = sim.world.resource::<EasedParts>();
    let held = parts.of(50);
    println!("{before} {held:?}");
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].place.as_str(), held[0].mark), ("Head", 1.0));
}

//! A body of a crowd up close (package ANI-17, decision 0839): a walking copy and the full
//! character that takes over from it are posed side by side, tick by tick, and every vertex of
//! the two compared. The copy's vertices come from the palette the renderer's shaping pass is
//! tested against, the character's from its `Pose` as the renderer puts it into the same palette.

use bevy_ecs::entity::Entity;
use engine_anim::body::character_of;
use engine_anim::body_pick::{BodyPart, body_part_at, body_part_near};
use engine_anim::crowd::{BakeSettings, ChannelSpec, GaitSpec, bake_body, swap_layers};
use engine_anim::{
    AnimGait, AnimGaitRelease, AnimIk, AnimModule, Animator, GaitLeg, GaitPairRelease, IkChain, IkKind,
    body_legs,
};
use engine_assets::ModelData;
use engine_assets::body::{BodyRecord, own_scale};
use engine_assets::body_walk::{WalkStep, plan_of, walk_pose};
use engine_assets::crowd::CrowdBake;
use engine_assets::parts::{PartLibrary, PartVariant, Place};
use engine_assets::rig::mul;
use engine_core::builtin::SceneRef;
use engine_core::gait::{BodyLegs, GaitClock, cycle_at};
use engine_core::scene::SceneId;
use engine_core::spatial::{
    Body, BodyCharacter, BodyShape, BodyTable, CrowdCopy, CrowdParts, EasedPart, EasedParts, Model, Pose,
    Quat, Transform, Vec3,
};
use engine_core::{Module, Sim};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DT: f32 = 1.0 / 60.0;
const DRAW: u64 = 10;
const WEIGHT: f32 = 0.4;

fn examples() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples")).to_path_buf()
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
        weight: WEIGHT,
        ..AnimGait::default()
    }
}

/// The knight baked with a channel of every kind, in a folder of its own with the model.
struct Knight {
    model: ModelData,
    bake: CrowdBake,
    dir: engine_host::TempDir,
}

fn knight() -> Knight {
    knight_with(&[])
}

/// [`knight`] with clips of its file under other names of the same length.
fn knight_with(names: &[(&str, &str)]) -> Knight {
    let mut file = std::fs::read(examples().join("assets/knight.glb")).unwrap();
    for (old, new) in names {
        let (old, new) = (format!("\"{old}\""), format!("\"{new}\""));
        let at = file.windows(old.len()).position(|w| w == old.as_bytes()).unwrap();
        file[at..at + new.len()].copy_from_slice(new.as_bytes());
    }
    let dir = engine_host::temp_dir("body-character").unwrap();
    std::fs::create_dir_all(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/knight.glb"), file).unwrap();
    let model = engine_assets::load_model("assets/knight.glb", dir.path()).unwrap();
    let mut clips = vec!["Idle".to_string()];
    clips.extend(names.iter().map(|(_, n)| n.to_string()));
    if names.is_empty() {
        clips.push("Walking_A".into());
    }
    let mut rigid: Vec<u32> = model
        .parts
        .iter()
        .filter(|p| p.skin.is_none())
        .filter_map(|p| p.node.map(|n| n as u32))
        .collect();
    rigid.sort_unstable();
    rigid.dedup();
    let channel = |name: &str, kind: &str, bones: &[&str], min, max, axis| ChannelSpec {
        name: name.into(),
        kind: kind.into(),
        bones: bones.iter().map(|b| b.to_string()).collect(),
        min,
        max,
        axis,
        depth: None,
    };
    let bake = bake_body(
        &model.rig,
        "knight.glb",
        &BakeSettings {
            clips,
            rigid_nodes: rigid,
            ..BakeSettings::default()
        },
        &[
            channel(
                "legs",
                "length",
                &["upperleg.l", "lowerleg.l", "upperleg.r", "lowerleg.r"],
                0.5,
                2.0,
                None,
            ),
            channel(
                "arms",
                "length",
                &["upperarm.l", "lowerarm.l", "upperarm.r", "lowerarm.r"],
                0.5,
                2.0,
                None,
            ),
            channel("belly", "girth", &["spine"], 0.5, 2.0, None),
            channel("head", "size", &["head"], 0.5, 2.0, None),
            channel("puff", "swell", &["chest"], 0.0, 5.0, None),
            channel("lean", "turn", &["chest"], -30.0, 30.0, Some([1.0, 0.0, 0.0])),
        ],
        Some(&GaitSpec {
            gait: gait(),
            ..GaitSpec::default()
        }),
    )
    .unwrap();
    std::fs::write(dir.path().join("assets/knight.crowd"), bake.to_bytes()).unwrap();
    Knight { model, bake, dir }
}

fn body(k: &Knight, values: &[(&str, f32)], stance: f32) -> Body {
    let r = k
        .bake
        .body
        .as_ref()
        .unwrap()
        .record(values.iter().copied(), stance);
    Body {
        set: r.set,
        channels: r.channels,
        stance: r.stance,
        legs: [0; 8],
    }
}

fn record(b: &Body) -> BodyRecord {
    BodyRecord {
        set: b.set,
        channels: b.channels,
        stance: b.stance,
        legs: b.legs,
    }
}

fn sim(k: &Knight) -> Sim {
    let scene = serde_json::json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": DT } },
        "entities": [ { "id": DRAW, "name": "crowd", "components": { "CrowdDraw": {
            "bake": "assets/knight.crowd", "near": 8.0, "mid": 25.0, "far": 0.0, "shadows": false, "copies": [] } } } ]
    });
    let modules = Arc::new(vec![Box::new(AnimModule) as Box<dyn Module>]);
    Sim::with_modules(&scene.to_string(), None, 1, modules, k.dir.path().to_path_buf()).unwrap()
}

/// Every vertex under a palette of skin matrices and swells, as the vertex stage skins it.
fn vertices(k: &Knight, palette: &[([f32; 16], f32)]) -> Vec<[f32; 3]> {
    let mut out = Vec::new();
    for p in &k.model.parts {
        let (first, rigid) = match (p.skin, p.node.and_then(|n| k.bake.node_slot(n))) {
            (Some(s), _) => (k.bake.skin_first[s], false),
            (None, Some(s)) => (s, true),
            (None, None) => continue,
        };
        for (v, pos) in p.mesh.positions.iter().enumerate() {
            let (joints, weights) = if rigid {
                ([0; 4], [1.0, 0.0, 0.0, 0.0])
            } else {
                (p.mesh.joints[v], p.mesh.weights[v])
            };
            let mut at = [0.0f32; 3];
            for (j, w) in joints.iter().zip(weights) {
                let m = &palette[first as usize + *j as usize].0;
                for (r, a) in at.iter_mut().enumerate() {
                    *a += w * (m[r] * pos[0] + m[4 + r] * pos[1] + m[8 + r] * pos[2] + m[12 + r]);
                }
            }
            out.push(at);
        }
    }
    out
}

fn farthest(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt())
        .fold(0.0, f32::max)
}

/// A copy that walks, and what moves it.
struct Walker {
    legs: BodyLegs,
    body: Body,
    clock: GaitClock,
    copy: CrowdCopy,
    arms: f32,
    seconds: f64,
}

impl Walker {
    fn new(k: &Knight, body: Body, scale: f32, arms: f32) -> Self {
        let b = k.bake.body.as_ref().unwrap();
        Self {
            legs: body_legs(b, &record(&body), f32::from(body.stance) / 65535.0),
            body,
            clock: GaitClock::default(),
            copy: CrowdCopy {
                position: Vec3::new(1.0, 0.0, 2.0),
                scale,
                phase: 0.3,
                body: 1,
                ..CrowdCopy::default()
            },
            arms,
            seconds: 0.0,
        }
    }

    /// One tick at `speed`, turning `turn` radians a second.
    fn step(&mut self, speed: f32, turn: f32) {
        let yaw = self.clock.yaw + turn * DT;
        let p = &mut self.copy.position;
        p.x += yaw.sin() * speed * DT;
        p.z += yaw.cos() * speed * DT;
        let scale = self.copy.scale;
        self.clock
            .advance(&self.legs, WEIGHT, scale, speed * DT, Some(yaw), DT);
        self.copy.yaw_degrees = self.clock.yaw.to_degrees();
        self.copy.walk = Some(self.clock.walk(&self.legs, WEIGHT, scale, self.arms));
        self.seconds += f64::from(DT);
    }

    /// The copy's vertices in the world.
    fn vertices(&self, k: &Knight) -> Vec<[f32; 3]> {
        let b = k.bake.body.as_ref().unwrap();
        let w = self.copy.walk.unwrap();
        let c = cycle_at(w.froude, WEIGHT);
        let t = k
            .bake
            .clip_time(0, self.seconds, self.copy.phase, self.copy.speed);
        let (f0, f1, ka) = k.bake.frames_at(0, t);
        let m = self.copy.transform();
        let palette: Vec<_> = walk_pose(
            b,
            b.gait.as_ref().unwrap(),
            [f0, f1, f0, f1],
            [ka, 0.0, 0.0],
            &record(&self.body),
            &WalkStep {
                cycle: w.cycle,
                stride: w.stride,
                spin: w.spin,
                froude: w.froude,
                duty: c.duty,
                shift: c.shift,
                lift: c.lift,
                crouch: c.crouch,
                bob: c.bob,
                arms: w.arms,
                stance: self.legs.stance,
                slope: [0.0; 2],
                plan: plan_of(b.gait.as_ref().unwrap(), &record(&self.body), self.legs.stance),
            },
        )
        .into_iter()
        .map(|(p, s)| (mul(&m, &p), s))
        .collect();
        vertices(k, &palette)
    }

    fn transform(&self) -> Transform {
        let yaw = self.clock.yaw;
        Transform {
            translation: self.copy.position,
            rotation: Quat {
                x: 0.0,
                y: (yaw / 2.0).sin(),
                z: 0.0,
                w: (yaw / 2.0).cos(),
            },
            scale: Vec3::new(self.copy.scale, self.copy.scale, self.copy.scale),
        }
    }

    /// Puts the full character in the copy's place.
    fn swap(&self, k: &Knight, sim: &mut Sim) -> Entity {
        let c = character_of(
            &k.bake,
            &self.copy,
            SceneRef(DRAW),
            Some(&self.body),
            self.seconds,
        );
        let mut e = sim.world.spawn((
            SceneId(50),
            Model {
                asset: "assets/knight.glb".into(),
            },
            self.transform(),
            Animator {
                layers: swap_layers(&k.bake, &self.copy, self.seconds),
            },
            c.body,
            gait(),
        ));
        if let Some(s) = c.gait {
            e.insert(s);
        }
        if let Some(r) = c.release {
            e.insert(r);
        }
        if let Some(l) = c.legs {
            e.insert(l);
        }
        e.id()
    }
}

/// The character's vertices in the world, by its `Pose`.
fn character_vertices(k: &Knight, sim: &Sim, e: Entity, at: &Transform) -> Vec<[f32; 3]> {
    let b = k.bake.body.as_ref().unwrap();
    let c = sim.world.get::<BodyCharacter>(e).unwrap();
    let shapes = b.node_shapes(&engine_anim::body::record(b, c));
    let pose = sim.world.get::<Pose>(e).unwrap();
    let joints = k.model.rig.skins.iter().flat_map(|s| s.joints.iter().copied());
    let slots = joints.chain(k.bake.nodes.iter().map(|&n| n as usize));
    let (t, r, s) = (at.translation, at.rotation, at.scale);
    let m = engine_assets::rig::trs([t.x, t.y, t.z], [r.x, r.y, r.z, r.w], [s.x, s.y, s.z]);
    let palette: Vec<_> = slots
        .zip(b.slot_node.iter().zip(&b.slot_bind))
        .map(|(n, (&i, bind))| {
            let own = own_scale(&b.nodes[i as usize], &shapes[i as usize]);
            (
                mul(&m, &mul(&mul(&pose.nodes[n], &own), bind)),
                shapes[i as usize].swell,
            )
        })
        .collect();
    vertices(k, &palette)
}

/// How far a character's vertices are from its copy's at the swap and in the time after.
fn swapped(k: &Knight, body: Body, scale: f32, speed: f32, turn: f32, arms: f32) -> (f32, f32) {
    let mut w = Walker::new(k, body, scale, arms);
    for _ in 0..240 {
        w.step(speed, turn);
    }
    let (mut at_swap, mut after) = (0.0f32, 0.0f32);
    // Several moments of the stride.
    for _ in 0..3 {
        for _ in 0..11 {
            w.step(speed, turn);
        }
        let mut sim = sim(k);
        let e = w.swap(k, &mut sim);
        let (clock, copy, seconds) = (w.clock, w.copy, w.seconds);
        for tick in 0..46 {
            w.step(speed, turn);
            let at = w.transform();
            sim.world.entity_mut(e).insert(at);
            sim.step();
            // Lifts and landings fall on any tick, the feet that follow are wrong till the next.
            if tick % 5 != 0 {
                continue;
            }
            let d = farthest(&w.vertices(k), &character_vertices(k, &sim, e, &at));
            if tick == 0 {
                at_swap = at_swap.max(d);
            }
            after = after.max(d);
        }
        (w.clock, w.copy, w.seconds) = (clock, copy, seconds);
    }
    (at_swap, after)
}

#[test]
fn a_character_takes_over_from_a_copy_with_a_peg_or_a_leg_gone() {
    let k = knight();
    let four = [("legs", 1.4), ("arms", 1.9)];
    // Arms first, as `gait` lists them.
    for (name, values, stance, legs, speed) in [
        ("peg", &[("legs", 1.3)][..], 1.0, [0, 0, 70, 0], 1.0),
        ("hop", &[("legs", 0.8)], 1.0, [0, 0, 0, 255], 1.0),
        ("one arm gone", &[("legs", 1.1)], 1.0, [255, 0, 0, 0], 1.0),
        ("three of four", &four, 0.0, [0, 0, 255, 0], 1.0),
        ("three, a front one gone", &four, 0.0, [0, 255, 0, 0], 1.2),
        ("two across", &four, 0.0, [255, 0, 0, 255], 1.0),
    ] {
        let mut b = body(&k, values, stance);
        b.legs[..4].copy_from_slice(&legs);
        let (at_swap, after) = swapped(&k, b, 1.0, speed, 0.3, 0.0);
        println!(
            "{name}: {:.2} mm at the swap, {:.2} mm in the time after",
            at_swap * 1e3,
            after * 1e3
        );
        assert!(at_swap < 1e-3, "{name}: a vertex jumps {at_swap} m at the swap");
        assert!(after < 3e-3, "{name}: a vertex parts by {after} m after the swap");
    }
}

#[test]
fn a_character_takes_over_from_a_walking_copy_without_a_jump() {
    let k = knight();
    let long = [
        ("legs", 2.0),
        ("arms", 0.6),
        ("belly", 1.8),
        ("head", 0.6),
        ("puff", 4.0),
        ("lean", 12.0),
    ];
    let short = [
        ("legs", 0.5),
        ("arms", 1.6),
        ("belly", 0.6),
        ("head", 1.9),
        ("lean", -15.0),
    ];
    let plain: [(&str, f32); 0] = [];
    for (name, values, stance, scale, speed, turn, arms) in [
        ("plain", &plain[..], 1.0, 1.0, 1.0, 0.0, 0.0),
        ("plain standing", &plain, 1.0, 1.0, 0.0, 0.0, 0.0),
        ("long", &long, 1.0, 1.0, 2.0, 0.0, 0.0),
        ("long, arms from the clip", &long, 1.0, 1.0, 1.5, 0.0, 1.0),
        ("short, turning, large", &short, 1.0, 1.4, 1.0, 0.6, 0.0),
        ("short, running", &short, 1.0, 1.0, 2.5, 0.0, 0.0),
        (
            "long on all fours",
            &[("legs", 1.4), ("arms", 1.9)],
            0.0,
            1.0,
            1.0,
            0.0,
            0.0,
        ),
        ("short on all fours", &[("legs", 0.7)], 0.0, 1.0, 1.0, 0.9, 0.0),
        (
            "half up",
            &[("legs", 1.1), ("arms", 1.9)],
            0.4,
            1.0,
            1.0,
            0.0,
            0.0,
        ),
    ] {
        let (at_swap, after) = swapped(&k, body(&k, values, stance), scale, speed, turn, arms);
        println!(
            "{name}: {:.2} mm at the swap, {:.2} mm in the time after",
            at_swap * 1e3,
            after * 1e3
        );
        assert!(at_swap < 1e-3, "{name}: a vertex jumps {at_swap} m at the swap");
        assert!(after < 3e-3, "{name}: a vertex parts by {after} m after the swap");
    }
}

fn node(k: &Knight, name: &str) -> usize {
    k.model.rig.node(name).unwrap()
}

/// Where bone `name` of the character is, in the model's axes (it stands at the origin).
fn at(k: &Knight, sim: &Sim, e: Entity, name: &str) -> [f32; 3] {
    let m = sim.world.get::<Pose>(e).unwrap().nodes[node(k, name)];
    [m[12], m[13], m[14]]
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    farthest(&[a], &[b])
}

/// A character of its own at the origin, with no copy before it.
fn stand(sim: &mut Sim, values: &[(&str, f32)], clip: &str) -> Entity {
    let mut animator = Animator::default();
    animator.play(clip, 0.0, 1.0, true);
    let shape = values.iter().map(|(c, v)| BodyShape {
        channel: c.to_string(),
        value: *v,
    });
    sim.world
        .spawn((
            SceneId(51),
            Model {
                asset: "assets/knight.glb".into(),
            },
            Transform::default(),
            animator,
            BodyCharacter {
                crowd: SceneRef(DRAW),
                shape: shape.collect(),
                stance: 1.0,
                ..BodyCharacter::default()
            },
        ))
        .id()
}

/// Reaches, looks and feet land on a body at the ends of its channels.
#[test]
fn hands_eyes_and_feet_land_on_a_stretched_body() {
    let k = knight();
    for values in [
        [("arms", 2.0), ("legs", 2.0), ("head", 0.5)],
        [("arms", 0.5), ("legs", 0.5), ("head", 2.0)],
    ] {
        let mut sim = sim(&k);
        let e = stand(&mut sim, &values, "Idle");
        sim.step();
        let (shoulder, hand) = (at(&k, &sim, e, "upperarm.l"), at(&k, &sim, e, "hand.l"));
        let foot = at(&k, &sim, e, "foot.r");
        // A point half an arm in front of the shoulder, and one a little above the foot.
        let arm = apart(shoulder, hand);
        let reach = [shoulder[0], shoulder[1], shoulder[2] + 0.6 * arm];
        let step = [foot[0], foot[1] + 0.15, foot[2] + 0.05];
        let eye = [1.5f32, 1.0, 3.0];
        let chain = |name: &str, kind, bones: &[&str], p: [f32; 3]| IkChain {
            name: name.into(),
            kind,
            bones: bones.iter().map(|b| b.to_string()).collect(),
            point: Vec3::new(p[0], p[1], p[2]),
            axis: Vec3::new(0.0, 0.0, 1.0),
            max_angle: 180.0,
            weight: 1.0,
            target: None,
            pole: None,
            iterations: 8,
            probe: 0.5,
        };
        sim.world.entity_mut(e).insert(AnimIk {
            chains: vec![
                chain(
                    "hand",
                    IkKind::Reach,
                    &["upperarm.l", "lowerarm.l", "hand.l"],
                    reach,
                ),
                chain(
                    "foot",
                    IkKind::Reach,
                    &["upperleg.r", "lowerleg.r", "foot.r"],
                    step,
                ),
                chain("look", IkKind::Look, &["head"], eye),
            ],
            hips: String::new(),
        });
        sim.step();
        let miss = apart(at(&k, &sim, e, "hand.l"), reach).max(apart(at(&k, &sim, e, "foot.r"), step));
        let m = sim.world.get::<Pose>(e).unwrap().nodes[node(&k, "head")];
        let (head, z) = (at(&k, &sim, e, "head"), [m[8], m[9], m[10]]);
        let to: [f32; 3] = std::array::from_fn(|i| eye[i] - head[i]);
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let off = (dot(z, to) / (dot(z, z) * dot(to, to)).sqrt())
            .min(1.0)
            .acos()
            .to_degrees();
        println!(
            "arm {arm:.2} m: hand and foot miss by {:.2} mm, the look by {off:.3} degrees",
            miss * 1e3
        );
        assert!(miss < 1e-3, "a hand or foot misses by {miss} m");
        assert!(off < 0.5, "the face looks {off} degrees past its mark");
    }
}

/// A released pair plays the clip while the legs step; a released body lies in the clip's own
/// pose, and easing either way moves nothing far in a tick.
#[test]
fn a_clip_takes_arms_or_the_whole_body_and_gives_them_back() {
    let k = knight();
    let mut sim = sim(&k);
    let values = [("legs", 1.3), ("arms", 1.2)];
    let clip = stand(&mut sim, &values, "Walking_A");
    let e = stand(&mut sim, &values, "Walking_A");
    sim.world.entity_mut(clip).insert(SceneId(52));
    sim.world.entity_mut(e).insert(gait());
    let turn = |sim: &Sim, e: Entity, bone: &str, parent: &str| -> [f32; 3] {
        // The bone's far end seen from its parent's start: the same for the same turn.
        let (a, b) = (at(&k, sim, e, bone), at(&k, sim, e, parent));
        std::array::from_fn(|i| a[i] - b[i])
    };
    let mut before: Option<Vec<[f32; 3]>> = None;
    let bones = ["hips", "head", "hand.l", "hand.r", "foot.l", "foot.r"];
    let mut farthest_step = 0.0f32;
    for tick in 0..480u32 {
        // Half a second each: in, hold, out.
        let ease = |from: u32| {
            let t = (tick as f32 - from as f32) / 30.0;
            t.clamp(0.0, 1.0) - (t - 3.0).clamp(0.0, 1.0)
        };
        let (arms, body) = (ease(60), ease(240));
        sim.world.entity_mut(e).insert(AnimGaitRelease {
            body,
            pairs: vec![GaitPairRelease { pair: 0, clip: arms }],
        });
        for e in [e, clip] {
            sim.world.get_mut::<Transform>(e).unwrap().translation.z += 1.2 * DT;
        }
        sim.step();
        let now: Vec<_> = bones.iter().map(|b| at(&k, &sim, e, b)).collect();
        if let Some(before) = before.filter(|_| tick > 30) {
            farthest_step = farthest_step.max(farthest(&now, &before));
        }
        before = Some(now);
        if arms >= 1.0 {
            let d = apart(
                turn(&sim, e, "hand.l", "lowerarm.l"),
                turn(&sim, clip, "hand.l", "lowerarm.l"),
            );
            // The gait's upright back differs a little from the clip's.
            assert!(d < 0.08, "tick {tick}: the arm is {d} m off the clip's");
            assert!(apart(at(&k, &sim, e, "foot.l"), at(&k, &sim, clip, "foot.l")) > 1e-3);
        }
        if body >= 1.0 {
            for b in bones {
                let d = apart(at(&k, &sim, e, b), at(&k, &sim, clip, b));
                assert!(d < 1e-4, "tick {tick}: {b} is {d} m off the clip");
            }
        }
    }
    println!("farthest a bone went in a tick: {:.1} cm", farthest_step * 100.0);
    assert!(farthest_step < 0.1, "a bone jumped {farthest_step} m");
}

/// The knight's own pieces as a part library, its helmet worn over the head.
fn library(k: &Knight) -> PartLibrary {
    let piece = |node: &str| {
        let n = k.model.rig.node(node);
        let p = k.model.parts.iter().find(|p| p.node == n).unwrap();
        let mut m = p.mesh.clone();
        match p.skin {
            Some(s) => {
                let first = k.bake.skin_first[s] as u16;
                m.joints.iter_mut().flatten().for_each(|j| *j += first);
            }
            None => {
                let slot = k.bake.node_slot(n.unwrap()).unwrap() as u16;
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
    let mut lib = PartLibrary {
        bake: "knight.crowd".into(),
        places: ["ArmLeft", "ArmRight", "Body", "Head", "LegLeft", "LegRight"]
            .map(place)
            .to_vec(),
        look: None,
    };
    lib.places[3].worn[1].push(PartVariant {
        name: "helmet".into(),
        mesh: piece("Knight_Helmet"),
        gap: 0.0,
        large: true,
    });
    lib.places[3].covers.push("over/helmet".into());
    lib
}

#[test]
fn a_ray_and_a_point_find_the_part_that_is_drawn_there() {
    let k = knight();
    let lib = library(&k);
    std::fs::write(k.dir.path().join("assets/knight.parts"), lib.to_bytes()).unwrap();
    let mut sim = sim(&k);
    let crowd = sim
        .world
        .query::<(Entity, &SceneId)>()
        .iter(&sim.world)
        .find(|e| e.1.0 == DRAW);
    let crowd = crowd.unwrap().0;
    sim.world.entity_mut(crowd).insert(CrowdParts {
        library: "assets/knight.parts".into(),
    });
    let mut table = BodyTable::default();
    table.set(1, Body::default()).unwrap();
    table.set_parts(1, &[0; 18]).unwrap();
    table.set(2, Body::default()).unwrap();
    let mut row = [0u8; 18];
    row[12 + 3] = 1;
    table.set_parts(2, &row).unwrap();
    sim.world.insert_resource(table);
    let values = [("arms", 1.7), ("legs", 0.7), ("belly", 1.6)];
    let e = stand(&mut sim, &values, "Walking_A");
    sim.world.get_mut::<BodyCharacter>(e).unwrap().body = 1;
    let place = Transform {
        translation: Vec3::new(2.0, 0.5, -1.0),
        scale: Vec3::new(1.3, 1.3, 1.3),
        ..Transform::default()
    };
    sim.world.entity_mut(e).insert(place);
    (0..20).for_each(|_| sim.step());

    // Every triangle the body draws, in the world, from the renderer's side of the math.
    let all = character_vertices(&k, &sim, e, &place);
    let (mut at, mut triangles) = (0, Vec::new());
    for p in &k.model.parts {
        let points = &all[at..at + p.mesh.positions.len()];
        at += points.len();
        let name = &k.model.rig.nodes[p.node.unwrap()].name;
        let Some(name) = name.strip_prefix("Knight_").filter(|_| p.skin.is_some()) else {
            continue;
        };
        for t in p.mesh.indices.as_chunks::<3>().0 {
            triangles.push((name.to_string(), [0, 1, 2].map(|i| points[t[i] as usize])));
        }
    }
    let first = |from: [f32; 3], way: [f32; 3]| {
        let mut best: Option<(f32, &str)> = None;
        for (name, [a, b, c]) in &triangles {
            let (a, b, c) = (glam::Vec3::from(*a), glam::Vec3::from(*b), glam::Vec3::from(*c));
            let (o, d) = (glam::Vec3::from(from), glam::Vec3::from(way));
            // Solved as three planes, not as the engine does it.
            let n = (b - a).cross(c - a);
            let t = (a - o).dot(n) / d.dot(n);
            let p = o + d * t;
            let side = |a: glam::Vec3, b: glam::Vec3| (b - a).cross(p - a).dot(n) >= 0.0;
            if t > 0.0 && side(a, b) && side(b, c) && side(c, a) && best.is_none_or(|b| t < b.0) {
                best = Some((t, name));
            }
        }
        best
    };
    let v = |p: [f32; 3]| Vec3::new(p[0], p[1], p[2]);
    let mut seen = std::collections::BTreeMap::new();
    for i in 0..400u32 {
        let (_, t) = &triangles[i as usize * 7919 % triangles.len()];
        let to: [f32; 3] = std::array::from_fn(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
        let turn = i as f32 * 2.4;
        let from = [to[0] + 3.0 * turn.cos(), to[1] + 0.4, to[2] + 3.0 * turn.sin()];
        let way = glam::Vec3::from(std::array::from_fn(|k| to[k] - from[k])).normalize();
        let want = first(from, way.to_array());
        let got = body_part_at(&mut sim.world, e, v(from), v(way.to_array()), 10.0).unwrap();
        let (Some((d, name)), Some(got)) = (want, got) else {
            continue; // a ray along an edge
        };
        assert!(
            (got.distance - d).abs() < 1e-4,
            "ray {i}: {} or {d}",
            got.distance
        );
        assert_eq!(got.place, name, "ray {i}");
        *seen.entry(got.place).or_insert(0) += 1;
    }
    println!("{seen:?}");
    assert!(seen.len() == 6 && seen.values().sum::<i32>() > 390);

    let pick = |sim: &mut Sim, from: [f32; 3], way: [f32; 3]| {
        body_part_at(&mut sim.world, e, v(from), v(way), 10.0).unwrap()
    };
    let hand = {
        let m = sim.world.get::<Pose>(e).unwrap().nodes[node(&k, "hand.l")];
        [0, 1, 2].map(|i| [2.0, 0.5, -1.0][i] + 1.3 * m[12 + i])
    };
    let near = body_part_near(&mut sim.world, e, v(hand), 0.3).unwrap().unwrap();
    assert_eq!((near.place.as_str(), near.byte), ("ArmLeft", 0));
    assert_eq!(body_part_near(&mut sim.world, e, v([9.0; 3]), 0.3), Ok(None));

    // The helmet is over the head, comes off in the hand, and shows the head under it.
    sim.world.get_mut::<BodyCharacter>(e).unwrap().body = 2;
    let head = {
        let m = sim.world.get::<Pose>(e).unwrap().nodes[node(&k, "head")];
        [0, 1, 2].map(|i| [2.0, 0.5, -1.0][i] + 1.3 * (m[12 + i] + 0.25 * m[4 + i]))
    };
    let above = [head[0], head[1] + 3.0, head[2]];
    let down = [0.0, -1.0, 0.0];
    let worn: BodyPart = pick(&mut sim, above, down).unwrap();
    assert_eq!(
        (worn.place.as_str(), worn.layer, worn.variant.as_str()),
        ("Head", 2, "helmet")
    );
    let mut held = EasedParts::default();
    let off = EasedPart {
        place: "Head".into(),
        layer: 2,
        lift: 0.0,
        shift: Vec3::new(2.0, 0.25, 0.0),
        mark: 1.0,
    };
    held.set(51, vec![off.clone()]).unwrap();
    assert!(held.set(51, vec![off; 17]).is_err());
    sim.world.insert_resource(held);
    let bare = pick(&mut sim, above, down).unwrap();
    assert_eq!((bare.place.as_str(), bare.layer, bare.byte), ("Head", 0, 0));
    assert!(bare.distance > worn.distance);
    let moved = pick(&mut sim, [above[0] + 2.0, above[1] + 0.25, above[2]], down).unwrap();
    assert_eq!((moved.layer, moved.variant.as_str()), (2, "helmet"));
    assert!((moved.distance - worn.distance).abs() < 1e-4);

    // A swollen chest is there at once (the pose is the same: only the swell moved it).
    let chest = {
        let m = sim.world.get::<Pose>(e).unwrap().nodes[node(&k, "chest")];
        // Beside the middle, where the mesh has a hard edge that a swell opens.
        [2.1 + 1.3 * m[12], 0.5 + 1.3 * m[13], 3.0]
    };
    let before = pick(&mut sim, chest, [0.0, 0.0, -1.0]).unwrap();
    sim.world
        .get_mut::<BodyCharacter>(e)
        .unwrap()
        .shape
        .push(BodyShape {
            channel: "puff".into(),
            value: 3.0,
        });
    let after = pick(&mut sim, chest, [0.0, 0.0, -1.0]).unwrap();
    println!(
        "swollen chest {:.1} cm nearer",
        (before.distance - after.distance) * 100.0
    );
    assert!(before.distance - after.distance > 0.005);
}

/// A clip made at several stances (`name@0`, `name@1`) plays at the body's own stance, as a
/// copy plays it. The clips of one name are of one length.
#[test]
fn a_clip_made_at_two_stances_plays_at_the_bodys_own() {
    let k = knight_with(&[("Walking_A", "Stand__@0"), ("Jump_Idle", "Stand__@1")]);
    let clip = |n: &str| k.bake.clips.iter().position(|c| c.name == n).unwrap() as u32;
    let bones = ["hips", "head", "hand.l", "hand.r", "foot.l", "foot.r"];
    let mut shown = Vec::new();
    for stance in [0.0, 0.4, 1.0] {
        let body = body(&k, &[("legs", 1.3)], stance);
        let copy = CrowdCopy {
            clip: clip("Stand__@0"),
            phase: 0.3,
            body: 1,
            ..CrowdCopy::default()
        };
        let mut sim = sim(&k);
        let c = character_of(&k.bake, &copy, SceneRef(DRAW), Some(&body), 0.0);
        let layers = swap_layers(&k.bake, &copy, 0.0);
        let model = Model {
            asset: "assets/knight.glb".into(),
        };
        let e = sim
            .world
            .spawn((
                SceneId(50),
                model,
                Transform::default(),
                Animator { layers },
                c.body,
            ))
            .id();
        sim.step();
        for b in bones {
            let node = engine_anim::crowd::bone(&k.model.rig, &k.bake, b).unwrap();
            let m = engine_anim::crowd::copy_bone(&k.bake, &copy, Some(&body), f64::from(DT), node).unwrap();
            let p = at(&k, &sim, e, b);
            let d = apart(p, [m[12], m[13], m[14]]);
            assert!(d < 5e-3, "stance {stance}: {b} is {d} m off the copy's");
            shown.push(p);
        }
    }
    let (low, high) = (&shown[..bones.len()], &shown[2 * bones.len()..]);
    assert!(farthest(low, high) > 0.02, "the two stances look alike");
}

//! Decision 0465: the knight's crowd bake, and the hand-over from a drawn copy to a full
//! character. A copy's vertices are computed here the way `crowd.wgsl` computes them (pose
//! image rows blended between frames, then between clips); the full character's come from
//! the animation module's own pose after `swap_layers`. The largest distance between the two
//! over every vertex is the jump a player could see at the swap.

use engine_anim::crowd::{BakeSettings, bake, swap_layers};
use engine_anim::{AnimLayer, AnimModule, Animator};
use engine_assets::ModelData;
use engine_assets::crowd::CrowdBake;
use engine_core::scene::SceneId;
use engine_core::spatial::{CrowdCopy, Pose};
use engine_core::{Module, Sim};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Largest vertex distance at a swap for a copy playing one clip: the chord of the bake's
/// 30 frames per second on the fastest point (the sword tip in a run). Measured 1.8 cm.
const SWAP_ONE_CLIP_M: f32 = 0.02;
/// The same for a near copy blending two clips (40 % walk into run). The vertex stage blends
/// joint matrices in the model's space and the animation module blends each joint's own
/// rotation, so they part along the arm: measured 17 cm at the sword tip. Decision 0466 says
/// to settle a copy's blend to one clip before handing it over.
const SWAP_TWO_CLIPS_M: f32 = 0.2;

fn examples() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples")).to_path_buf()
}

fn knight() -> (ModelData, CrowdBake) {
    let model = engine_assets::load_model("assets/knight.glb", &examples()).unwrap();
    let mut rigid: Vec<u32> = model
        .parts
        .iter()
        .filter(|p| p.skin.is_none())
        .filter_map(|p| p.node.map(|n| n as u32))
        .collect();
    rigid.sort_unstable();
    rigid.dedup();
    let settings = BakeSettings {
        rigid_nodes: rigid,
        ..BakeSettings::default()
    };
    let b = bake(&model.rig, "knight.glb", &settings).unwrap();
    (model, b)
}

#[test]
fn the_knight_bake_is_the_committed_file_and_reads_back() {
    let (_, b) = knight();
    let committed = std::fs::read(examples().join("assets/knight.crowd")).unwrap();
    assert!(
        b.to_bytes() == committed,
        "examples/assets/knight.crowd is stale: run `sproutyard op anim_bake_crowd \
         '{{\"asset\":\"examples/assets/knight.glb\"}}'`"
    );
    let read = CrowdBake::from_bytes(&committed).unwrap();
    assert_eq!(read, b);
    assert_eq!(b.joints, 41);
    assert_eq!(
        b.nodes.len(),
        9,
        "the helmet, cape, swords and shields follow their bones"
    );
    assert_eq!(b.clip("Walking_A"), Some(7));
}

/// 3x4 rows applied to a point.
fn apply(r: &[f32; 12], p: [f32; 3]) -> [f32; 3] {
    let row = |k: usize| r[k * 4] * p[0] + r[k * 4 + 1] * p[1] + r[k * 4 + 2] * p[2] + r[k * 4 + 3];
    [row(0), row(1), row(2)]
}

fn rows_of(m: &[f32; 16]) -> [f32; 12] {
    engine_anim::crowd::rows_of(m)
}

/// Every vertex of the knight posed by `slot(s)`, the matrix rows of pose image slot `s`
/// (skinned parts by their joints, rigid parts by their node's slot).
fn vertices(model: &ModelData, b: &CrowdBake, slot: impl Fn(u32) -> [f32; 12]) -> Vec<[f32; 3]> {
    let mut out = Vec::new();
    for p in &model.parts {
        match (p.skin, p.node.and_then(|n| b.node_slot(n))) {
            (Some(s), _) => {
                let first = b.skin_first[s];
                for (v, pos) in p.mesh.positions.iter().enumerate() {
                    let (j, w) = (p.mesh.joints[v], p.mesh.weights[v]);
                    let mut m = [0.0f32; 12];
                    for k in 0..4 {
                        let r = slot(first + u32::from(j[k]));
                        for (a, b) in m.iter_mut().zip(r) {
                            *a += b * w[k];
                        }
                    }
                    out.push(apply(&m, *pos));
                }
            }
            (None, Some(s)) => {
                let r = slot(s);
                out.extend(p.mesh.positions.iter().map(|pos| apply(&r, *pos)));
            }
            (None, None) => {}
        }
    }
    out
}

/// The copy's vertices at presentation time `seconds`, as the vertex stage blends them.
fn copy_vertices(model: &ModelData, b: &CrowdBake, copy: &CrowdCopy, seconds: f64) -> Vec<[f32; 3]> {
    let ta = b.clip_time(copy.clip as usize, seconds, copy.phase, copy.speed);
    let tb = b.clip_time(copy.blend_clip as usize, seconds, copy.phase, copy.speed);
    vertices(model, b, |s| {
        let a = b.slot_at(copy.clip as usize, ta, s);
        if copy.blend <= 0.0 {
            return a;
        }
        let c = b.slot_at(copy.blend_clip as usize, tb, s);
        std::array::from_fn(|i| a[i] + (c[i] - a[i]) * copy.blend)
    })
}

/// The full character's vertices: the animation module's pose for `layers`, at tick 0.
fn full_vertices(model: &ModelData, b: &CrowdBake, layers: Vec<AnimLayer>) -> Vec<[f32; 3]> {
    let text = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
      {"id":1,"name":"knight","components":{"Model":{"asset":"assets/knight.glb"},
        "Transform":{"translation":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}},
        "Animator":{"layers":[]}}}]}"#;
    let modules = Arc::new(vec![Box::new(AnimModule) as Box<dyn Module>]);
    let mut sim = Sim::with_modules(text, None, 1, modules, examples()).unwrap();
    let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
    let e = q.iter(&sim.world).next().unwrap().0;
    sim.world.get_mut::<Animator>(e).unwrap().layers = layers;
    // Poses are written in the effects stage; a zero-speed copy of the layers keeps the
    // time where the swap put it while one tick runs.
    let speeds: Vec<f32> = sim
        .world
        .get::<Animator>(e)
        .unwrap()
        .layers
        .iter()
        .map(|l| l.speed)
        .collect();
    for l in &mut sim.world.get_mut::<Animator>(e).unwrap().layers {
        l.speed = 0.0;
    }
    sim.step();
    assert_eq!(speeds.len(), sim.world.get::<Animator>(e).unwrap().layers.len());
    let pose = sim.world.get::<Pose>(e).unwrap().clone();
    let skin_first = &b.skin_first;
    let rig = &model.rig;
    vertices(model, b, |s| {
        // Slot s: a joint of some skin (pose times inverse bind), or a rigid node.
        if s < b.joints {
            let k = skin_first.iter().rposition(|&f| f <= s).unwrap();
            let j = (s - skin_first[k]) as usize;
            let node = rig.skins[k].joints[j];
            rows_of(&engine_assets::rig::mul(
                &pose.nodes[node],
                &rig.skins[k].inverse_bind[j],
            ))
        } else {
            rows_of(&pose.nodes[b.nodes[(s - b.joints) as usize] as usize])
        }
    })
}

fn worst(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(p, q)| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt())
        .fold(0.0, f32::max)
}

#[test]
fn a_copy_hands_over_to_a_full_character_without_a_jump() {
    let (model, b) = knight();
    let walk = b.clip("Walking_A").unwrap() as u32;
    let run = b.clip("Running_A").unwrap() as u32;
    let cheer = b.clip("Cheer").unwrap() as u32;
    let mut one = 0.0f32;
    let mut two = 0.0f32;
    for (k, seconds) in [0.0, 0.37, 1.234, 7.9, 3600.05].into_iter().enumerate() {
        for clip in [walk, run, cheer] {
            let copy = CrowdCopy {
                clip,
                phase: 0.13 * k as f32,
                speed: 1.0 + 0.1 * k as f32,
                ..CrowdCopy::default()
            };
            let d = worst(
                &copy_vertices(&model, &b, &copy, seconds),
                &full_vertices(&model, &b, swap_layers(&b, &copy, seconds)),
            );
            one = one.max(d);
        }
        let blended = CrowdCopy {
            clip: walk,
            blend_clip: run,
            blend: 0.4,
            phase: 0.2,
            ..CrowdCopy::default()
        };
        let layers = swap_layers(&b, &blended, seconds);
        assert_eq!(layers.len(), 2);
        let d = worst(
            &copy_vertices(&model, &b, &blended, seconds),
            &full_vertices(&model, &b, layers),
        );
        two = two.max(d);
    }
    println!("largest jump at a swap: one clip {one:.4} m, two clips {two:.4} m");
    assert!(one < SWAP_ONE_CLIP_M, "one clip: {one} m");
    assert!(two < SWAP_TWO_CLIPS_M, "two clips: {two} m");
}

//! Bodies of a crowd up close (package ANI-17, decision 0839): the shape of a
//! [`BodyCharacter`] put into the bones of its own pose, so stepping, reaching and looking work
//! on the stretched body, and the hand-over from a drawn copy to such a character.
//!
//! Order within a tick: clips and overlays are blended on the model's own bones, the shape goes
//! into the local pose, then reactions, [`crate::AnimGait`], [`crate::AnimIk`] and the rest. The
//! renderer adds what bones do not pass on (a bone's own length, girth and swell) when it draws.
//!
//! Determinism: the shape is the component's own, and the math is `engine_assets::body`'s
//! (`+ - * /`, `sqrt`, `libm`). Bake files are read at load and reload only.
//!
//! Ownership: [`Bodies`] owns one [`Skeleton`] per bake file behind an `Arc` (a counted pointer),
//! which a tick borrows; [`Shaped`] is one character's shape for one tick, freed after it.

use crate::body_pick::PartMeshes;
use crate::gait::{
    self, AnimGaitLegs, AnimGaitRelease, AnimGaitState, GaitFoot, GaitLegLength, GaitPairRelease,
};
use crate::sample::LocalPose;
use bevy_ecs::prelude::*;
use engine_assets::body::{BodyBake, BodyRecord, NodeShape, qmul, shaped_offset};
use engine_assets::crowd::{CrowdBake, load_crowd_bake, stances_around};
use engine_assets::rig::{Clip, Rig, load_rig};
use engine_core::builtin::SceneRef;
use engine_core::reload::AssetChanges;
use engine_core::scene::SceneId;
use engine_core::spatial::{Body, BodyCharacter, BodyShape, CrowdCopy, CrowdDraw};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A body bake's shape tables against the rig of its model.
pub(crate) struct Skeleton {
    /// The bake's model, as the scene names it.
    model: String,
    /// Without its pose images but for the first frame.
    pub(crate) body: BodyBake,
    /// Per body node, its rig node.
    pub(crate) rig_node: Vec<Option<usize>>,
    /// Clips baked at several stances: by name, the rig clip at each stance in rising order.
    bands: BTreeMap<String, Vec<(f32, u32)>>,
}

/// Every crowd bake with a body section that the scene draws, by file.
#[derive(Resource, Default)]
pub(crate) struct Bodies {
    pub(crate) files: BTreeMap<String, Result<Arc<Skeleton>, String>>,
    /// Part libraries bodies were picked from, by file.
    pub(crate) parts: BTreeMap<String, Result<Arc<PartMeshes>, String>>,
    /// The folder scenes name files from.
    pub(crate) dir: PathBuf,
}

/// The model of bake `file` as the scene names it: seen from the bake's own folder.
pub fn model_of(file: &str, bake: &CrowdBake) -> String {
    match file.rsplit_once('/') {
        Some((dir, _)) if !dir.is_empty() => format!("{dir}/{}", bake.model),
        _ => bake.model.clone(),
    }
}

/// Reads the bakes crowds draw: new ones, and those among `changed` (or whose model is).
/// The rig of each body bake's model goes into `rigs`, so a character may be spawned later.
pub(crate) fn load(
    world: &mut World,
    dir: &Path,
    changed: Option<&AssetChanges>,
    rigs: &mut BTreeMap<String, Arc<Rig>>,
) {
    let files: Vec<String> = world
        .query::<&CrowdDraw>()
        .iter(world)
        .map(|d| d.bake.clone())
        .collect();
    let mut bodies = world.remove_resource::<Bodies>().unwrap_or_default();
    if let Some(changed) = changed {
        bodies.parts.retain(|f, _| !changed.touches(f));
        bodies
            .files
            .retain(|f, s| !changed.touches(f) && !matches!(s, Ok(s) if changed.reloads_model(&s.model)));
    }
    if bodies.dir != dir {
        bodies.parts.clear();
        bodies.dir = dir.to_path_buf();
    }
    for file in files {
        bodies
            .files
            .entry(file)
            .or_insert_with_key(|file| skeleton(file, dir, rigs).map(Arc::new));
    }
    world.insert_resource(bodies);
}

fn skeleton(file: &str, dir: &Path, rigs: &mut BTreeMap<String, Arc<Rig>>) -> Result<Skeleton, String> {
    let mut bake = load_crowd_bake(file, dir)?;
    if bake.body.is_none() {
        return Err(format!("`{file}` has no body section: bake it with `channels`"));
    }
    let model = model_of(file, &bake);
    if !rigs.contains_key(&model) {
        rigs.insert(model.clone(), Arc::new(load_rig(&model, dir)?)); // the key is kept beside the skeleton too
    }
    let rig = &rigs[&model];
    let all = bake.stance_bands();
    let bands = bake
        .clips
        .iter()
        .zip(&all)
        .filter(|(_, b)| b.len() > 1)
        .filter_map(|(c, b)| {
            let list: Option<Vec<(f32, u32)>> = b
                .iter()
                .map(|&(s, i)| {
                    let name = &bake.clips[i as usize].name;
                    let at = rig.clips.iter().position(|c| c.name == *name)?;
                    Some((s, at as u32))
                })
                .collect();
            Some((c.name.clone(), list?))
        })
        .collect();
    let rig_node = nodes(rig, &bake)?;
    let Some(mut body) = bake.body.take() else {
        return Err(format!("`{file}` has no body section"));
    };
    body.local.truncate(body.nodes.len());
    body.local.shrink_to_fit();
    Ok(Skeleton {
        model,
        body,
        rig_node,
        bands,
    })
}

/// The rig node each body node is. A bake names the nodes its slots follow; their ancestors go up
/// both trees together, and a listed bone without a mesh is its parent's child with its axis.
fn nodes(rig: &Rig, bake: &CrowdBake) -> Result<Vec<Option<usize>>, String> {
    let Some(body) = bake.body.as_ref() else {
        return Ok(Vec::new());
    };
    let wrong = || format!("the bake does not fit `{}` any more: bake it again", bake.model);
    let mut out: Vec<Option<usize>> = vec![None; body.nodes.len()];
    let joints = rig.skins.iter().flat_map(|s| s.joints.iter().copied());
    let slots = joints.chain(bake.nodes.iter().map(|&n| n as usize));
    for (&b, r) in body.slot_node.iter().zip(slots) {
        let (mut b, mut r) = (Some(b as usize), Some(r));
        // Body parents come first, so this ends at the root.
        while let (Some(i), Some(n)) = (b, r) {
            if n >= rig.nodes.len() || out[i].is_some_and(|o| o != n) {
                return Err(wrong());
            }
            out[i] = Some(n);
            b = body.nodes[i].parent.map(|p| p as usize);
            r = rig.nodes[n].parent;
        }
        if b.is_some() != r.is_some() {
            return Err(wrong());
        }
    }
    for i in 0..body.nodes.len() {
        if out[i].is_some() {
            continue;
        }
        let parent = body.nodes[i].parent.and_then(|p| out[p as usize]);
        let axis = body.nodes[i].axis;
        let off = |n: usize| {
            let t = rig.nodes[n].translation;
            let l = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt().max(1e-9);
            (0..3).map(|k| (t[k] / l - axis[k]).abs()).sum::<f32>()
        };
        out[i] = (0..rig.nodes.len())
            .filter(|&n| rig.nodes[n].parent == parent && !out.contains(&Some(n)))
            .min_by(|&a, &b| off(a).total_cmp(&off(b)));
    }
    Ok(out)
}

/// The bodies of this tick's characters, by the scene id of their crowd.
#[derive(Default)]
pub(crate) struct Crowds(Vec<(u64, Arc<Skeleton>)>);

impl Crowds {
    /// Empty (and free) in a world without characters.
    pub(crate) fn of(world: &mut World) -> Self {
        if !engine_core::present::any::<BodyCharacter>(world) {
            return Self::default();
        }
        let draws: Vec<(u64, String)> = world
            .query::<(&SceneId, &CrowdDraw)>()
            .iter(world)
            .map(|(id, d)| (id.0, d.bake.clone()))
            .collect();
        let Some(bodies) = world.get_resource::<Bodies>() else {
            return Self::default();
        };
        Self(
            draws
                .iter()
                .filter_map(|(id, file)| match bodies.files.get(file) {
                    Some(Ok(s)) => Some((*id, Arc::clone(s))),
                    _ => None,
                })
                .collect(),
        )
    }

    /// The shape of `character`, whose model is `asset`.
    pub(crate) fn shape(&self, character: &BodyCharacter, asset: &str) -> Option<Shaped> {
        let (_, skeleton) = self.0.iter().find(|(id, _)| *id == character.crowd.0)?;
        if skeleton.model != asset {
            return None;
        }
        let record = record(&skeleton.body, character);
        Some(Shaped {
            shapes: skeleton.body.node_shapes(&record),
            stance: f32::from(record.stance) / 65535.0,
            skeleton: Arc::clone(skeleton),
        })
    }
}

/// `character`'s shape as the bytes a copy holds.
pub fn record(body: &BodyBake, character: &BodyCharacter) -> BodyRecord {
    let values = character.shape.iter().map(|s| (s.channel.as_str(), s.value));
    body.record(values, character.stance)
}

/// One character's shape in one tick.
pub(crate) struct Shaped {
    skeleton: Arc<Skeleton>,
    shapes: Vec<NodeShape>,
    pub(crate) stance: f32,
}

impl Shaped {
    /// Puts a clip baked at several stances at this body's own: the two around it by weight.
    pub(crate) fn by_stance<'a>(&self, rig: &'a Rig, clips: &mut Vec<(&'a Clip, f32, f32)>) {
        if self.skeleton.bands.is_empty() {
            return;
        }
        for i in 0..clips.len() {
            let (clip, time, weight) = clips[i];
            let Some((a, b, k)) = self
                .skeleton
                .bands
                .get(&clip.name)
                .and_then(|bands| stances_around(bands, self.stance))
            else {
                continue;
            };
            let (Some(a), Some(b)) = (rig.clips.get(a as usize), rig.clips.get(b as usize)) else {
                continue;
            };
            let share = if clip.duration > 0.0 {
                time / clip.duration
            } else {
                0.0
            };
            clips[i] = (a, share * a.duration, weight * (1.0 - k));
            clips.push((b, share * b.duration, weight * k));
        }
    }

    /// Puts the shape into `local`: turns and sizes of the bones, and where their children (a
    /// prop held in a hand among them) sit on them.
    pub(crate) fn apply(&self, rig: &Rig, local: &mut LocalPose) {
        let body = &self.skeleton.body;
        for (i, &n) in self.skeleton.rig_node.iter().enumerate() {
            let Some(n) = n.filter(|&n| n < local.rotation.len()) else {
                continue;
            };
            let s = &self.shapes[i];
            if *s == NodeShape::default() {
                continue; // a plain bone keeps its bits, and a plain body moves as without this
            }
            local.rotation[n] = qmul(local.rotation[n], s.turn);
            local.scale[n] = local.scale[n].map(|v| v * s.size);
            if s.length == 1.0 && s.girth == 1.0 {
                continue;
            }
            for (c, node) in rig.nodes.iter().enumerate() {
                if node.parent == Some(n)
                    && let Some(t) = local.translation.get_mut(c)
                {
                    *t = shaped_offset(*t, &body.nodes[i], s);
                }
            }
        }
    }
}

/// Why `character` cannot be drawn and shaped as it says, with the field it is about.
pub(crate) fn problem(world: &World, character: &BodyCharacter, asset: &str) -> Option<(String, String)> {
    let file = world.try_query::<(&SceneId, &CrowdDraw)>().and_then(|mut q| {
        q.iter(world)
            .find(|(id, _)| id.0 == character.crowd.0)
            .map(|(_, d)| d.bake.clone())
    });
    let Some(file) = file else {
        let m = format!("entity {} has no CrowdDraw", character.crowd.0);
        return Some((m, "crowd".into()));
    };
    let skeleton = match world.get_resource::<Bodies>().and_then(|b| b.files.get(&file)) {
        Some(Ok(s)) => s,
        Some(Err(m)) => return Some((m.clone(), "crowd".into())),
        None => return Some((format!("`{file}` was not read"), "crowd".into())),
    };
    if skeleton.model != asset {
        let m = format!(
            "its Model is `{asset}`, its crowd's bake is of `{}`",
            skeleton.model
        );
        return Some((m, "crowd".into()));
    }
    if !(0.0..=1.0).contains(&character.stance) {
        return Some(("stance is 0 to 1".into(), "stance".into()));
    }
    let channels = &skeleton.body.channels;
    let unknown = character
        .shape
        .iter()
        .position(|s| !channels.iter().any(|c| c.name == s.channel) || !s.value.is_finite())?;
    let names: Vec<&str> = channels.iter().map(|c| c.name.as_str()).collect();
    Some((
        format!(
            "`{}` is no channel of `{file}` with a number ({})",
            character.shape[unknown].channel,
            names.join(", ")
        ),
        format!("shape/{unknown}"),
    ))
}

/// What a full character of a drawn copy starts with (decision 0839), beside
/// [`crate::crowd::swap_layers`] for its `Animator` and [`copy_transform`] for its place.
#[derive(Debug, Clone, PartialEq)]
pub struct Character {
    pub body: BodyCharacter,
    /// For a copy whose legs step: the same stride, feet where they are. Needs an `AnimGait` with
    /// the legs the bake was made with, in that order.
    pub gait: Option<AnimGaitState>,
    /// Arms that follow the clip, as the copy's do.
    pub release: Option<AnimGaitRelease>,
    /// Pegs and missing legs, when it has any.
    pub legs: Option<AnimGaitLegs>,
}

/// The character that carries on `copy` of the crowd drawn by entity `crowd`, at presentation
/// time `seconds`. `body` is the copy's entry of the body table (`None` for body 0).
pub fn character_of(
    bake: &CrowdBake,
    copy: &CrowdCopy,
    crowd: SceneRef,
    body: Option<&Body>,
    seconds: f64,
) -> Character {
    let channels = bake.body.as_ref().map_or(&[][..], |b| &b.channels);
    let legs = bake.body.as_ref().and_then(|b| b.gait.as_ref());
    let shape = body.map_or_else(Vec::new, |b| {
        channels
            .iter()
            .enumerate()
            .filter(|(i, _)| b.set & (1 << i) != 0)
            .map(|(i, c)| BodyShape {
                channel: c.name.clone(),
                value: c.value(b.channels[i]),
            })
            .collect()
    });
    let stance = crate::crowd::stance_of(bake, body);
    let front = legs.map_or(0, |g| g.front());
    Character {
        body: BodyCharacter {
            crowd,
            shape,
            stance,
            body: copy.body,
            tint: copy.tint,
            second: copy.second,
            patch: copy.patch,
            patch_place: copy.patch_place,
            hide: copy.hide,
        },
        gait: gait_state(bake, copy, body, stance, seconds),
        legs: body.filter(|b| b.legs != [0; 8]).map(|b| AnimGaitLegs {
            legs: (0..)
                .zip(b.legs)
                .filter(|(_, b)| *b != 0)
                .map(|(leg, b)| GaitLegLength {
                    leg,
                    length: if b == Body::GONE {
                        0.0
                    } else {
                        f32::from(b) / 100.0
                    },
                })
                .collect(),
        }),
        release: copy
            .walk
            .filter(|w| w.arms > 0.0 && front > 0)
            .map(|w| AnimGaitRelease {
                body: 0.0,
                // The front pair is pair 0 of an `AnimGait`.
                pairs: vec![GaitPairRelease {
                    pair: 0,
                    clip: w.arms,
                }],
            }),
    }
}

/// The stride of a walking copy as a full character keeps it.
fn gait_state(
    bake: &CrowdBake,
    copy: &CrowdCopy,
    body: Option<&Body>,
    stance: f32,
    seconds: f64,
) -> Option<AnimGaitState> {
    let b = bake.body.as_ref()?;
    let legs = b.gait.as_ref()?;
    let walk = copy.walk.as_ref()?;
    let (frames, k, record, step) = crate::crowd::posed(bake, copy, body, stance, seconds);
    let step = step?;
    let feet = engine_assets::body_walk::feet_now(b, frames, k, &record, &step);
    let m = copy.transform();
    let world = |p: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
    };
    let [back, _, far] = engine_assets::body_walk::leg_measures(b, legs, &record, step.plan.as_ref());
    // Model units a second, from the Froude number (`GaitClock::walk` the other way round).
    let pace = (walk.froude * engine_core::gait::GRAVITY / copy.scale.max(1e-6) * back).sqrt();
    let turned = walk.spin * far;
    let stride = (walk.stride * walk.stride + turned * turned).sqrt();
    let per = if stride > 1e-6 { pace / stride } else { 0.0 };
    let speed = walk.stride * per * copy.scale;
    let f = legs.forward;
    let heading: [f32; 3] = {
        let (o, a) = (world([0.0; 3]), world(f));
        let d: [f32; 3] = std::array::from_fn(|i| a[i] - o[i]);
        engine_core::vmath::norm(d).unwrap_or(f)
    };
    let p = copy.position;
    Some(AnimGaitState {
        gait: gait::kind_at(speed * speed / (engine_core::gait::GRAVITY * back * copy.scale)),
        phase: walk.cycle,
        speed,
        turn: walk.spin * per,
        accel: 0.0,
        last: p,
        heading: gait::vec3(heading),
        feet: feet
            .iter()
            .map(|n| GaitFoot {
                planted: n.planted,
                at: gait::vec3(world(n.at)),
                swing: n.swing,
                down: if per > 0.0 { n.down / per } else { 0.0 },
            })
            .collect(),
    })
}

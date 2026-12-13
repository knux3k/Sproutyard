//! `ragdoll_build` (decision 0461, package ANI-6): gives a humanoid character one physics
//! body per main bone, joined by limited joints, and a `Ragdoll` naming them, through the
//! same validated edit path as every other edit (scene file or live session).
//!
//! Ownership, for a C reader: the plan rows are owned by this call (one `Vec` from
//! `engine_anim::ragdoll_plan::plan`); the new scene entities are built as JSON values and
//! moved into the scene; nothing outlives the call.

use crate::anim::{entity_mut, model_of, read_component, rig_error, target_dir};
use crate::edit::{EditTarget, apply};
use crate::{Agent, Op, codes, op};
use engine_anim::ragdoll_plan::{PartPlan, PlanJoint, plan};
use engine_anim::{Ragdoll, RagdollPart};
use engine_assets::rig::{Rig, load_rig};
use engine_core::scene::SceneEntity;
use engine_core::spatial::Transform;
use engine_core::vmath::{add, arc, qconj, qmul, qnorm, qrot, scale, sub};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "ragdoll_build",
        "Give humanoid entity `id` a ragdoll: a body per main bone (hips, spine, chest, head, \
         arms, legs; found by name or given in `bones` by role) with limited joints, and a \
         Ragdoll. Set `Ragdoll.physics` true to fall, false to blend back over `blend_time`.",
        true,
        build,
    )]
}

#[derive(Deserialize, JsonSchema)]
pub struct BuildInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    /// Bones by role (`hips`, `spine`, `chest`, `head`, `upperarm_l`, `lowerarm_r`,
    /// `upperleg_l`, `lowerleg_r`, ...) where names do not say it.
    #[serde(default)]
    pub bones: BTreeMap<String, String>,
    /// The way the model faces in its own axes. Default +z (glTF).
    pub forward: Option<[f32; 3]>,
    /// Total mass in kg. Default 70.
    pub mass: Option<f32>,
    /// Seconds back from physics to animation. Default 0.5.
    pub blend_time: Option<f32>,
    /// Start in physics (falls at once). Default false: the animation moves the bodies.
    #[serde(default)]
    pub physics: bool,
    /// `CollisionLayers` for the bodies (`member`, `collides_with`), for example to keep them
    /// off the character's own controller. Default: none (they touch everything).
    pub layers: Option<[u32; 2]>,
}

#[derive(Serialize, JsonSchema)]
pub struct PartRow {
    pub role: String,
    pub bone: String,
    /// Scene id of the body's entity.
    pub body: u64,
    /// `capsule` or `ball`.
    pub shape: &'static str,
    /// Metres.
    pub radius: f32,
    pub length: f32,
    /// `root`, `cone` or `hinge`, with the joined body's role.
    pub joint: String,
}

#[derive(Serialize, JsonSchema)]
pub struct BuildOutput {
    pub target: String,
    pub id: u64,
    pub parts: Vec<PartRow>,
    /// Bodies of an earlier ragdoll of this entity that were replaced.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replaced: Vec<u64>,
    pub mass: f32,
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

/// Volume of a capsule (`half` is the straight part's half length) or ball (`half` 0).
fn volume(radius: f32, half: f32) -> f32 {
    let pi = std::f32::consts::PI;
    pi * radius * radius * 2.0 * half + 4.0 / 3.0 * pi * radius * radius * radius
}

/// The shape of row `r` at scale `s`: (Collider shape JSON, offset translation, offset
/// rotation, volume).
fn shape(r: &PartPlan, s: f32) -> (Value, [f32; 3], [f32; 4], f32) {
    let radius = r.radius * s;
    if r.ball {
        let at = scale(r.dir, radius);
        return (
            json!({ "Ball": { "radius": radius } }),
            at,
            [0.0, 0.0, 0.0, 1.0],
            volume(radius, 0.0),
        );
    }
    let half = (r.length * s * 0.5 - radius).max(0.0);
    (
        json!({ "Capsule": { "half_height": half, "radius": radius } }),
        scale(r.dir, r.length * s * 0.5),
        arc([0.0, 1.0, 0.0], r.dir),
        volume(radius, half),
    )
}

fn vj(a: [f32; 3]) -> Value {
    json!({ "x": a[0], "y": a[1], "z": a[2] })
}

fn qj(q: [f32; 4]) -> Value {
    json!({ "x": q[0], "y": q[1], "z": q[2], "w": q[3] })
}

fn build(agent: &mut Agent, input: BuildInput) -> Result<BuildOutput, Errors> {
    let mass = input.mass.unwrap_or(70.0);
    let blend_time = input.blend_time.unwrap_or(0.5);
    if !(mass.is_finite() && mass > 0.0) || !(blend_time.is_finite() && blend_time >= 0.0) {
        return Err(bad(
            "`mass` or `blend_time` is out of range",
            "give a mass above 0 and a blend_time of 0 or more",
        ));
    }
    let forward = input.forward.unwrap_or([0.0, 0.0, 1.0]);
    let named: Vec<(String, String)> = input.bones.into_iter().collect();
    let dir = target_dir(agent, &input.target)?;
    let engine = agent.engine().clone();
    let registry = engine.registry();
    let id = input.id;
    let mut rows_out: Vec<PartRow> = Vec::new();
    let mut replaced: Vec<u64> = Vec::new();
    let (target, _) = apply(agent, &input.target, |scene, shown| {
        let asset = model_of(scene, id, shown)?;
        let rig: Rig = load_rig(&asset, &dir).map_err(|m| rig_error(&asset, m))?;
        let rows = plan(&rig, &named, forward).map_err(|m| {
            Errors::from(
                Diagnostic::error(engine_anim::codes::RAGDOLL, format!("`{asset}`: {m}"))
                    .entity(id)
                    .fix("anim_clips lists the bones; name them by role in `bones`"),
            )
        })?;
        let owner = entity_mut(scene, id, shown)?;
        let t: Transform = read_component(registry, owner, "Transform")?;
        let old: Ragdoll = read_component(registry, owner, "Ragdoll")?;
        let name = owner.name.clone().unwrap_or_else(|| format!("entity {id}"));
        // An earlier ragdoll's bodies go; its new bodies take ids after the scene's last.
        replaced = old.parts.iter().map(|p| p.body).collect();
        scene.entities.retain(|e| !replaced.contains(&e.id));
        let first = scene.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        let rq = qnorm([t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w]);
        let rt = [t.translation.x, t.translation.y, t.translation.z];
        // Uniform scale assumed (the mean of the three).
        let s = (t.scale.x.abs() + t.scale.y.abs() + t.scale.z.abs()) / 3.0;
        let shapes: Vec<(Value, [f32; 3], [f32; 4], f32)> = rows.iter().map(|r| shape(r, s)).collect();
        let total: f32 = shapes.iter().map(|x| x.3).sum();
        let density = if total > 0.0 { mass / total } else { 1000.0 };
        let mut parts = Vec::with_capacity(rows.len());
        for (k, r) in rows.iter().enumerate() {
            let body = first + k as u64;
            let p = add(rt, qrot(rq, scale(r.position, s)));
            let q = qnorm(qmul(rq, r.rotation));
            let (shape_json, at, turn, _) = &shapes[k];
            let mut c = serde_json::Map::new();
            c.insert(
                "Transform".into(),
                json!({ "translation": vj(p), "rotation": qj(q), "scale": vj([1.0, 1.0, 1.0]) }),
            );
            c.insert(
                "RigidBody".into(),
                json!({ "kind": "Dynamic", "linear_damping": 0.1, "angular_damping": 2.0,
                        "gravity_scale": 1.0, "lock_rotations": false }),
            );
            c.insert(
                "Collider".into(),
                json!({ "shape": shape_json, "friction": 0.8, "restitution": 0.0,
                        "density": density, "sensor": false }),
            );
            c.insert(
                "ColliderOffset".into(),
                json!({ "translation": vj(*at), "rotation": qj(*turn) }),
            );
            c.insert("KinematicHold".into(), json!({}));
            if let Some([member, with]) = input.layers {
                c.insert(
                    "CollisionLayers".into(),
                    json!({ "member": member, "collides_with": with }),
                );
            }
            let mut joint = "root".to_string();
            if let Some(pk) = r.parent {
                let parent = &rows[pk];
                // Where this bone's origin sits in the parent body's axes.
                let other_anchor = scale(qrot(qconj(parent.rotation), sub(r.position, parent.position)), s);
                let kind = match r.joint {
                    PlanJoint::Cone { swing, twist } => {
                        joint = format!("cone to {}", parent.role);
                        json!({ "Cone": { "axis": vj(r.dir), "swing": swing,
                                          "twist_min": -twist, "twist_max": twist } })
                    }
                    PlanJoint::Hinge { axis, min, max } => {
                        joint = format!("hinge to {}", parent.role);
                        json!({ "Hinge": { "axis": vj(axis), "min": min, "max": max,
                                           "motor_speed": 0.0, "motor_force": 0.0 } })
                    }
                    PlanJoint::Root => json!("Ball"),
                };
                c.insert(
                    "Joint".into(),
                    json!({ "other": first + pk as u64, "kind": kind, "anchor": vj([0.0; 3]),
                            "other_anchor": vj(other_anchor), "collide_connected": false }),
                );
            }
            scene.entities.push(SceneEntity {
                id: body,
                name: Some(format!("{name} {}", r.bone)),
                components: c.into_iter().collect(),
            });
            parts.push(RagdollPart {
                bone: r.bone.clone(),
                body,
            });
            rows_out.push(PartRow {
                role: r.role.to_string(),
                bone: r.bone.clone(),
                body,
                shape: if r.ball { "ball" } else { "capsule" },
                radius: r.radius * s,
                length: r.length * s,
                joint,
            });
        }
        let owner = entity_mut(scene, id, shown)?;
        let ragdoll = Ragdoll {
            physics: input.physics,
            blend: 0.0,
            blend_time,
            parts,
        };
        owner
            .components
            .insert("Ragdoll".into(), registry.to_json(&ragdoll));
        owner.components.remove("RagdollState");
        if !owner.components.contains_key("Animator") {
            owner.components.insert(
                "Animator".into(),
                registry.to_json(&engine_anim::Animator::default()),
            );
        }
        Ok(())
    })?;
    Ok(BuildOutput {
        target,
        id,
        parts: rows_out,
        replaced,
        mass,
    })
}

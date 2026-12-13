//! The bodies, shapes and joints of a humanoid ragdoll, worked out from a rig (decision
//! 0461). Pure: reads the rig's rest pose, returns plain rows. The `ragdoll_build` operation
//! turns the rows into entities with physics components (this crate does not depend on
//! physics).
//!
//! Bones are found by name (`hips`, `spine`, `chest`, `head`, upper and lower arms and legs,
//! with a side mark such as `.L`, `_r`, `Left`), or named by the caller per role. Every body
//! joins the nearest body above it in the skeleton. Sizes are shares of the hips-to-head
//! distance; two bodies that are not joined but touch in the rest pose are made thinner
//! until they no longer do, so a ragdoll never starts inside itself.
//!
//! Ownership, for a C reader: [`plan`] borrows the rig and returns an owned `Vec` of rows
//! (one heap block); nothing is kept.

use crate::ik::Globals;
use crate::sample::LocalPose;
use engine_assets::rig::Rig;
use engine_core::vmath::{add, cross, dot, len, norm, qconj, qrot, scale, sub};

/// The joint a planned body makes with its parent body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanJoint {
    /// The first body: no joint.
    Root,
    /// A ball joint whose limb may lean `swing` radians and turn `twist` either way.
    Cone { swing: f32, twist: f32 },
    /// A hinge about `axis` (in the body's own axes) from `min` to `max` radians, positive
    /// bending the limb the way a knee or elbow bends.
    Hinge { axis: [f32; 3], min: f32, max: f32 },
}

/// One planned body.
#[derive(Debug, Clone, PartialEq)]
pub struct PartPlan {
    /// The role it plays (`hips`, `upperarm_l`, ...).
    pub role: &'static str,
    pub bone: String,
    pub node: usize,
    /// Index of the parent body in the plan (none for the first).
    pub parent: Option<usize>,
    /// Model-space place and rotation of the bone in the rest pose.
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    /// Unit direction of the limb in the bone's own axes.
    pub dir: [f32; 3],
    /// Limb length in model units.
    pub length: f32,
    pub radius: f32,
    /// A ball (the head) rather than a capsule along `dir`.
    pub ball: bool,
    pub joint: PlanJoint,
}

/// Roles in the order bodies are listed (parents first), with the bone names that fill them
/// (side marks removed, lower case, no separators) and whether the role has a side.
const ROLES: [(&str, &[&str], bool); 8] = [
    ("hips", &["hips", "pelvis", "hip"], false),
    ("spine", &["spine", "spine01", "spine1", "abdomen"], false),
    ("chest", &["chest", "upperchest", "spine2", "spine02"], false),
    ("head", &["head"], false),
    ("upperarm", &["upperarm", "arm"], true),
    ("lowerarm", &["lowerarm", "forearm", "elbow"], true),
    ("upperleg", &["upperleg", "thigh", "upleg"], true),
    ("lowerleg", &["lowerleg", "calf", "shin", "leg", "knee"], true),
];

/// All role names a caller may set (`hips`, ..., `upperarm_l`, `upperarm_r`, ...).
pub const ROLE_NAMES: [&str; 12] = [
    "hips",
    "spine",
    "chest",
    "head",
    "upperarm_l",
    "upperarm_r",
    "lowerarm_l",
    "lowerarm_r",
    "upperleg_l",
    "upperleg_r",
    "lowerleg_l",
    "lowerleg_r",
];

/// Radius of each role as a share of the hips-to-head distance.
fn radius_share(role: &str) -> f32 {
    match role.trim_end_matches("_l").trim_end_matches("_r") {
        "hips" => 0.17,
        "spine" => 0.16,
        "chest" => 0.2,
        "head" => 0.3,
        "upperarm" => 0.08,
        "lowerarm" => 0.07,
        "upperleg" => 0.1,
        _ => 0.09,
    }
}

/// Joint limits of each role.
fn limits(role: &str) -> (f32, f32) {
    match role.trim_end_matches("_l").trim_end_matches("_r") {
        "spine" | "chest" => (0.5, 0.35),
        "head" => (0.7, 0.7),
        "upperarm" => (1.6, 0.8),
        "upperleg" => (1.2, 0.4),
        "lowerarm" => (0.0, 2.4),
        _ => (0.0, 2.3),
    }
}

/// A bone name without its side mark: (side, base), side 'l', 'r' or ' '.
fn split_side(name: &str) -> (char, String) {
    let lower = name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase();
    let mut side = ' ';
    let mut base = lower.as_str();
    for (mark, s) in [("left", 'l'), ("right", 'r')] {
        if let Some(rest) = base.strip_prefix(mark) {
            side = s;
            base = rest;
        } else if let Some(rest) = base.strip_suffix(mark) {
            side = s;
            base = rest;
        }
    }
    if side == ' ' {
        for (s, c) in [("l", 'l'), ("r", 'r')] {
            for sep in [".", "_", "-", " "] {
                if let Some(rest) = base.strip_suffix(&format!("{sep}{s}")) {
                    side = c;
                    base = rest;
                } else if let Some(rest) = base.strip_prefix(&format!("{s}{sep}")) {
                    side = c;
                    base = rest;
                }
            }
        }
    }
    let base: String = base.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    (side, base)
}

/// The bone filling `role` (`upperarm_l` and so on): `named` when given, else found by name.
fn find(rig: &Rig, role: &str, named: &[(String, String)]) -> Result<Option<usize>, String> {
    if let Some((_, bone)) = named.iter().find(|(r, _)| r == role) {
        return rig
            .node(bone)
            .map(Some)
            .ok_or_else(|| format!("the model has no bone `{bone}` (named for `{role}`)"));
    }
    let (base_role, want_side) = match role.rsplit_once('_') {
        Some((b, "l")) => (b, 'l'),
        Some((b, "r")) => (b, 'r'),
        _ => (role, ' '),
    };
    let Some((_, names, sided)) = ROLES.iter().find(|(r, _, _)| *r == base_role) else {
        return Err(format!("`{role}` is not a role"));
    };
    let split: Vec<(char, String)> = rig.nodes.iter().map(|n| split_side(&n.name)).collect();
    for want in names.iter() {
        let hit = split
            .iter()
            .position(|(side, base)| base == want && if *sided { *side == want_side } else { *side == ' ' });
        if hit.is_some() {
            return Ok(hit);
        }
    }
    Ok(None)
}

/// Shortest distance between segments `a0..a1` and `b0..b1` (`+ - * /` and `sqrt`).
pub fn segment_distance(a0: [f32; 3], a1: [f32; 3], b0: [f32; 3], b1: [f32; 3]) -> f32 {
    let d1 = sub(a1, a0);
    let d2 = sub(b1, b0);
    let r = sub(a0, b0);
    let (aa, ee, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let (s, t) = if aa <= 1e-12 && ee <= 1e-12 {
        (0.0, 0.0)
    } else if aa <= 1e-12 {
        (0.0, (f / ee).clamp(0.0, 1.0))
    } else {
        let c = dot(d1, r);
        if ee <= 1e-12 {
            ((-c / aa).clamp(0.0, 1.0), 0.0)
        } else {
            let b = dot(d1, d2);
            let denom = aa * ee - b * b;
            let mut s = if denom > 1e-12 {
                ((b * f - c * ee) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / ee;
            if t < 0.0 {
                t = 0.0;
                s = (-c / aa).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / aa).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    len(sub(add(a0, scale(d1, s)), add(b0, scale(d2, t))))
}

impl PartPlan {
    /// The model-space axis segment of the body's shape (a point for a ball).
    pub fn segment(&self) -> ([f32; 3], [f32; 3]) {
        let d = qrot(self.rotation, self.dir);
        if self.ball {
            let c = add(self.position, scale(d, self.radius));
            return (c, c);
        }
        let half = (self.length * 0.5 - self.radius).max(0.0);
        let c = add(self.position, scale(d, self.length * 0.5));
        (sub(c, scale(d, half)), add(c, scale(d, half)))
    }
}

/// Plans a humanoid ragdoll for `rig`: `named` gives bones by role, the rest are found by
/// name; `forward` is the way the character faces in model space (knees bend away from it,
/// elbows toward it).
pub fn plan(rig: &Rig, named: &[(String, String)], forward: [f32; 3]) -> Result<Vec<PartPlan>, String> {
    if let Some((role, _)) = named.iter().find(|(r, _)| !ROLE_NAMES.contains(&r.as_str())) {
        return Err(format!(
            "`{role}` is not a role; roles are {}",
            ROLE_NAMES.join(", ")
        ));
    }
    let forward = norm(forward).ok_or("`forward` needs a length")?;
    let rest = LocalPose::rest(rig);
    let g = Globals::new(rig, &rest);
    let mut rows: Vec<PartPlan> = Vec::new();
    let mut nodes: Vec<usize> = Vec::new();
    for role in ROLE_NAMES {
        let Some(node) = find(rig, role, named)? else {
            continue;
        };
        if nodes.contains(&node) {
            continue;
        }
        let parent = crate::ragdoll::part_parent(rig, node, &nodes);
        if !rows.is_empty() && parent.is_none() {
            // Not below the hips (an unrelated node with a matching name): leave it out.
            continue;
        }
        nodes.push(node);
        rows.push(PartPlan {
            role,
            bone: rig.nodes[node].name.clone(),
            node,
            parent,
            position: g.pos(node),
            rotation: g.rot(node),
            dir: [0.0, 1.0, 0.0],
            length: 0.0,
            radius: 0.0,
            ball: role == "head",
            joint: PlanJoint::Root,
        });
    }
    if rows.len() < 2 || rows[0].role != "hips" {
        return Err("no hips and limbs found by name; name the bones by role with `bones`".into());
    }
    // Lengths and directions: toward the body below in the plan, else the bone's first child
    // that is away from it, else along the bone's own y.
    for k in 0..rows.len() {
        let me = rows[k].position;
        let child = rows
            .iter()
            .find(|r| r.parent == Some(k))
            .map(|r| r.position)
            .or_else(|| {
                rig.nodes
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.parent == Some(rows[k].node))
                    .map(|(i, _)| g.pos(i))
                    .find(|p| len(sub(*p, me)) > 1e-3)
            });
        if let Some(c) = child
            && let Some(d) = norm(sub(c, me))
        {
            rows[k].length = len(sub(c, me));
            rows[k].dir = norm(qrot(qconj(rows[k].rotation), d)).unwrap_or([0.0, 1.0, 0.0]);
        }
    }
    let head = rows.iter().find(|r| r.role == "head").map(|r| r.position);
    let size = match head {
        Some(h) => len(sub(h, rows[0].position)),
        None => rows
            .iter()
            .map(|r| len(sub(r.position, rows[0].position)))
            .fold(0.0, f32::max),
    };
    if size <= 1e-4 {
        return Err("the bones found all sit in one place".into());
    }
    for k in 0..rows.len() {
        rows[k].radius = radius_share(rows[k].role) * size;
        // A limb without a child (a head, a hand-less arm) is as long as it is wide.
        if rows[k].length <= 1e-4 {
            rows[k].length = rows[k].radius * 2.0;
        }
        rows[k].joint = joint(&rows, k, forward);
    }
    // Bodies that are not joined but touch at rest get thinner, a few passes.
    let margin = 0.01 * size;
    for _ in 0..4 {
        let mut changed = false;
        for a in 0..rows.len() {
            for b in a + 1..rows.len() {
                if rows[a].parent == Some(b) || rows[b].parent == Some(a) {
                    continue;
                }
                let (a0, a1) = rows[a].segment();
                let (b0, b1) = rows[b].segment();
                let gap = segment_distance(a0, a1, b0, b1);
                let sum = rows[a].radius + rows[b].radius;
                if gap < sum + margin {
                    let k = ((gap - margin) / sum).clamp(0.2, 1.0) * 0.98;
                    rows[a].radius *= k;
                    rows[b].radius *= k;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    Ok(rows)
}

/// The joint of row `k` with its parent.
fn joint(rows: &[PartPlan], k: usize, forward: [f32; 3]) -> PlanJoint {
    if rows[k].parent.is_none() {
        return PlanJoint::Root;
    }
    let (a, b) = limits(rows[k].role);
    let base = rows[k].role.trim_end_matches("_l").trim_end_matches("_r");
    if base != "lowerarm" && base != "lowerleg" {
        return PlanJoint::Cone { swing: a, twist: b };
    }
    // The limb's tip moves toward `bend` as the joint closes.
    let bend = if base == "lowerarm" {
        forward
    } else {
        scale(forward, -1.0)
    };
    let d = qrot(rows[k].rotation, rows[k].dir);
    let axis = norm(cross(d, bend)).unwrap_or_else(|| {
        // The limb points along the bend direction: any perpendicular will do.
        norm(cross(d, [0.0, 1.0, 0.0])).unwrap_or([1.0, 0.0, 0.0])
    });
    PlanJoint::Hinge {
        axis: qrot(qconj(rows[k].rotation), axis),
        // A little past straight, so a limb straight at rest is not held at its limit.
        min: -0.1,
        max: b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_assets::rig::load_rig;

    fn rig(file: &str) -> Rig {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        load_rig(file, &dir).unwrap()
    }

    fn roles(rows: &[PartPlan]) -> Vec<&'static str> {
        rows.iter().map(|r| r.role).collect()
    }

    #[test]
    fn side_marks_come_off_bone_names() {
        assert_eq!(split_side("upperarm.l"), ('l', "upperarm".into()));
        assert_eq!(split_side("upper_arm.R"), ('r', "upperarm".into()));
        assert_eq!(split_side("mixamorig:LeftUpLeg"), ('l', "upleg".into()));
        assert_eq!(split_side("RightForeArm"), ('r', "forearm".into()));
        assert_eq!(split_side("Spine2"), (' ', "spine2".into()));
    }

    #[test]
    fn the_knight_gets_twelve_bodies_that_do_not_start_inside_each_other() {
        let r = rig("assets/knight.glb");
        let rows = plan(&r, &[], [0.0, 0.0, 1.0]).unwrap();
        assert_eq!(roles(&rows), ROLE_NAMES.to_vec());
        for (k, a) in rows.iter().enumerate() {
            assert!(
                a.radius > 0.01 && a.length > 0.01,
                "{} {} {}",
                a.role,
                a.radius,
                a.length
            );
            for b in &rows[k + 1..] {
                let ia = rows.iter().position(|x| x.role == a.role);
                let ib = rows.iter().position(|x| x.role == b.role);
                if a.parent == ib || b.parent == ia {
                    continue;
                }
                let (a0, a1) = a.segment();
                let (b0, b1) = b.segment();
                let gap = segment_distance(a0, a1, b0, b1);
                assert!(
                    gap >= a.radius + b.radius,
                    "{} and {} overlap at rest",
                    a.role,
                    b.role
                );
            }
        }
        // Knees bend backward, elbows forward: a positive turn about the hinge axis moves the
        // limb's tip that way.
        for (role, way) in [("lowerleg_l", -1.0), ("lowerarm_r", 1.0)] {
            let row = rows.iter().find(|r| r.role == role).unwrap();
            let PlanJoint::Hinge { axis, .. } = row.joint else {
                panic!("{role} is a hinge")
            };
            let d = qrot(row.rotation, row.dir);
            let n = qrot(row.rotation, axis);
            assert!(cross(n, d)[2] * way > 0.5, "{role} bends {:?}", cross(n, d));
        }
    }

    #[test]
    fn the_puppet_is_found_by_name_and_bones_can_be_named() {
        let r = rig("assets/puppet.glb");
        let rows = plan(&r, &[], [0.0, 0.0, 1.0]).unwrap();
        assert_eq!(rows.len(), 12);
        assert_eq!(rows[4].bone, "upper_arm.L");
        let named = [("head".to_string(), "neck".to_string())];
        let rows = plan(&r, &named, [0.0, 0.0, 1.0]).unwrap();
        assert_eq!(rows.iter().find(|r| r.role == "head").unwrap().bone, "neck");
        let wrong = [("tail".to_string(), "hat".to_string())];
        assert!(
            plan(&r, &wrong, [0.0, 0.0, 1.0])
                .unwrap_err()
                .contains("not a role")
        );
    }

    #[test]
    fn segments_measure_their_closest_points() {
        let d = segment_distance([0.0; 3], [1.0, 0.0, 0.0], [0.5, 1.0, -1.0], [0.5, 1.0, 1.0]);
        assert!((d - 1.0).abs() < 1e-6);
        let d = segment_distance([0.0; 3], [0.0; 3], [2.0, 0.0, 0.0], [3.0, 0.0, 0.0]);
        assert!((d - 2.0).abs() < 1e-6);
    }
}

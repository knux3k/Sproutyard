//! A humanoid description of a rig (decision 0458): which node plays each body role (hips,
//! spine, chest, neck, head, shoulders, arms, hands, legs, feet, toes), where the body's up,
//! forward and left point, and how long its legs and arms are. Retargeting (decision 0459)
//! maps clips role to role through two descriptions.
//!
//! Bones are found by name (`hips`, `pelvis`, `UpperArm.L`, `mixamorig:LeftForeArm`,
//! `thigh_r`, ...) among the skin's joints, then checked by shape: every role sits below the
//! role above it, feet below the hips, the head above, left and right on opposite sides and
//! the same way round for arms and legs. A sidecar file beside the model,
//! `<model>.humanoid.json`, names bones by role where names do not say it (an empty name
//! takes a role away).
//!
//! Ownership, for a C reader: [`describe`] borrows the rig and returns a small owned value
//! (fixed arrays, no heap) plus a `Vec` of problems; nothing is kept.

use crate::ik::Globals;
use crate::sample::LocalPose;
use engine_assets::rig::Rig;
use engine_core::Diagnostic;
use engine_core::vmath::{add, cross, dot, len, norm, scale, sub};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

pub const FORMAT: &str = "sproutyard.humanoid";
/// The description file of a model: the model's path with this in place of its extension.
pub const EXT: &str = ".humanoid.json";
const MAX_BYTES: u64 = 64 * 1024;

pub mod codes {
    /// The humanoid file cannot be read, is not JSON of the right format, names an unknown
    /// role or a bone the model lacks.
    pub const FILE: &str = "anim.humanoid_file";
    /// The rig is not a usable humanoid: a needed role has no bone, a bone is not below the
    /// role above it, or the shape is wrong (feet above the hips, sides swapped).
    pub const SHAPE: &str = "anim.humanoid";
}

/// Body roles, parents before children. Index with the `HIPS`.. constants.
pub const ROLES: [&str; ROLE_COUNT] = [
    "hips",
    "spine",
    "chest",
    "neck",
    "head",
    "shoulder_l",
    "upperarm_l",
    "lowerarm_l",
    "hand_l",
    "shoulder_r",
    "upperarm_r",
    "lowerarm_r",
    "hand_r",
    "upperleg_l",
    "lowerleg_l",
    "foot_l",
    "toes_l",
    "upperleg_r",
    "lowerleg_r",
    "foot_r",
    "toes_r",
];
pub const ROLE_COUNT: usize = 21;
pub const HIPS: usize = 0;
pub const HEAD: usize = 4;
pub const UPPERARM_L: usize = 6;
pub const HAND_L: usize = 8;
pub const UPPERARM_R: usize = 10;
pub const HAND_R: usize = 12;
pub const UPPERLEG_L: usize = 13;
pub const LOWERLEG_L: usize = 14;
pub const FOOT_L: usize = 15;
pub const UPPERLEG_R: usize = 17;
pub const LOWERLEG_R: usize = 18;
pub const FOOT_R: usize = 19;

/// The role each role hangs from (`None` for the hips).
pub const PARENT: [Option<usize>; ROLE_COUNT] = [
    None,
    Some(0),
    Some(1),
    Some(2),
    Some(3),
    Some(2),
    Some(5),
    Some(6),
    Some(7),
    Some(2),
    Some(9),
    Some(10),
    Some(11),
    Some(0),
    Some(13),
    Some(14),
    Some(15),
    Some(0),
    Some(17),
    Some(18),
    Some(19),
];

/// The role a bone points at (its limb's next joint), `None` at the end of a chain.
pub const NEXT: [Option<usize>; ROLE_COUNT] = [
    Some(1),
    Some(2),
    Some(3),
    Some(4),
    None,
    Some(6),
    Some(7),
    Some(8),
    None,
    Some(10),
    Some(11),
    Some(12),
    None,
    Some(14),
    Some(15),
    Some(16),
    None,
    Some(18),
    Some(19),
    Some(20),
    None,
];

/// Roles a rig must fill to be retargeted.
const NEEDED: [usize; 11] = [0, 4, 6, 7, 10, 11, 13, 14, 15, 17, 18];

/// Bone base names (lower case, side mark and separators removed) that fill each role
/// without its side, most specific first.
fn names(role: usize) -> &'static [&'static str] {
    match ROLES[role].trim_end_matches("_l").trim_end_matches("_r") {
        "hips" => &["hips", "pelvis", "hip"],
        "spine" => &["spine", "spine01", "spine1", "spine001", "abdomen"],
        "chest" => &["chest", "upperchest", "spine2", "spine02", "spine002", "thorax"],
        "neck" => &["neck", "neck01", "neck1"],
        "head" => &["head"],
        "shoulder" => &["shoulder", "clavicle", "collar", "collarbone"],
        "upperarm" => &["upperarm", "arm", "uparm"],
        "lowerarm" => &["lowerarm", "forearm", "elbow"],
        // A wrist bone at the end of the forearm is the hand's joint; a `hand` below it is
        // the palm.
        "hand" => &["wrist", "hand"],
        "upperleg" => &["upperleg", "thigh", "upleg"],
        "lowerleg" => &["lowerleg", "calf", "shin", "leg", "knee"],
        "foot" => &["foot", "ankle"],
        _ => &["toes", "toe", "toebase", "ball"],
    }
}

/// Side of a role: 'l', 'r' or ' '.
fn role_side(role: usize) -> char {
    if ROLES[role].ends_with("_l") {
        'l'
    } else if ROLES[role].ends_with("_r") {
        'r'
    } else {
        ' '
    }
}

/// Words some tools put in front of every bone name.
const PREFIXES: [&str; 5] = ["mixamorig", "bip01", "bip001", "def", "armature"];

/// A bone name without namespace, tool prefix and side mark: (side, base), side 'l', 'r'
/// or ' ', base lower case letters and digits only. `UpperArm.L`, `mixamorig:LeftArm`,
/// `thigh_r` and `Bip01 R Thigh` all work.
pub fn split_side(name: &str) -> (char, String) {
    let lower = name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase();
    let mut side = ' ';
    let mut base = String::new();
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if token.is_empty() || (base.is_empty() && PREFIXES.contains(&token)) {
            continue;
        }
        let mut t = token;
        if side == ' ' {
            if t == "l" || t == "left" {
                side = 'l';
                continue;
            }
            if t == "r" || t == "right" {
                side = 'r';
                continue;
            }
            for (mark, s) in [("left", 'l'), ("right", 'r')] {
                if let Some(rest) = t.strip_prefix(mark).or_else(|| t.strip_suffix(mark)) {
                    side = s;
                    t = rest;
                    break;
                }
            }
        }
        base.push_str(t);
    }
    (side, base)
}

/// Where a humanoid's body roles are and how it stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Humanoid {
    /// Node of each role (index with the role constants), `None` where the rig has none.
    pub bones: [Option<usize>; ROLE_COUNT],
    /// Unit vectors in model space at rest: hips toward head, the way it faces, its left.
    pub up: [f32; 3],
    pub forward: [f32; 3],
    pub left: [f32; 3],
    /// Height of the hips above the ankles at rest (scales root motion between rigs).
    pub leg: f32,
    /// Shoulder to wrist (or elbow end) at rest.
    pub arm: f32,
}

impl Humanoid {
    pub fn bone(&self, role: usize) -> Option<usize> {
        self.bones.get(role).copied().flatten()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    format: String,
    version: u32,
    bones: BTreeMap<String, String>,
}

/// The description file of a model asset (`assets/hero.glb` -> `assets/hero.humanoid.json`).
pub fn sidecar(asset: &str) -> String {
    beside(asset, EXT)
}

/// `asset` with its extension replaced by `ext` (a model's side files: its humanoid
/// description, its clip events).
pub(crate) fn beside(asset: &str, ext: &str) -> String {
    let name_at = asset.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let stem = match asset[name_at..].rfind('.') {
        Some(dot) if dot > 0 => &asset[..name_at + dot],
        _ => asset,
    };
    format!("{stem}{ext}")
}

/// Parses a description file: bone names by role (an empty name: the role has no bone).
pub fn parse(text: &str) -> Result<BTreeMap<String, String>, Vec<Diagnostic>> {
    let fix = "a humanoid file is JSON: {\"format\": \"sproutyard.humanoid\", \"version\": 1, \"bones\": {\"hips\": \"pelvis\", ...}}";
    let raw: File = serde_json::from_str(text).map_err(|e| {
        vec![
            Diagnostic::error(codes::FILE, format!("not a valid humanoid file: {e}"))
                .at(Some(e.line()), Some(e.column()))
                .fix(fix),
        ]
    })?;
    if raw.format != FORMAT || raw.version != 1 {
        return Err(vec![
            Diagnostic::error(
                codes::FILE,
                format!(
                    "format `{}` version {} is not `{FORMAT}` version 1",
                    raw.format, raw.version
                ),
            )
            .pointer("/format"),
        ]);
    }
    let bad: Vec<Diagnostic> = raw
        .bones
        .keys()
        .filter(|r| !ROLES.contains(&r.as_str()))
        .map(|r| {
            Diagnostic::error(codes::FILE, format!("`{r}` is not a role"))
                .pointer(format!("/bones/{r}"))
                .fix(format!("roles are {}", ROLES.join(", ")))
        })
        .collect();
    if bad.is_empty() { Ok(raw.bones) } else { Err(bad) }
}

/// Reads the description file of `asset` (relative to `dir`) if there is one; an empty map
/// when there is none.
pub fn load_fixes(asset: &str, dir: &Path) -> Result<BTreeMap<String, String>, Vec<Diagnostic>> {
    let file = sidecar(asset);
    let path = dir.join(&file);
    if !engine_host::files::exists(&path) {
        return Ok(BTreeMap::new());
    }
    let err = |msg: String| vec![Diagnostic::error(codes::FILE, msg).file(file.as_str())];
    let size = engine_host::files::size(&path).map_err(|e| err(format!("cannot read `{file}`: {e}")))?;
    if size > MAX_BYTES {
        return Err(err(format!(
            "`{file}` is {size} bytes, over the {MAX_BYTES} byte limit"
        )));
    }
    let text =
        engine_host::files::read_to_string(&path).map_err(|e| err(format!("cannot read `{file}`: {e}")))?;
    parse(&text).map_err(|errs| errs.into_iter().map(|d| d.file(file.as_str())).collect())
}

/// Checks humanoid file `name` (in `dir`) against the model beside it (same stem, `.glb` or
/// `.gltf`): its format and roles, and every bone it names.
pub fn check_file(name: &str, dir: &Path) -> Vec<Diagnostic> {
    let stem = name.strip_suffix(EXT).unwrap_or(name);
    let model = [".glb", ".gltf"]
        .iter()
        .map(|ext| format!("{stem}{ext}"))
        .find(|m| engine_host::files::exists(&dir.join(m)));
    let Some(model) = model else {
        let parsed = engine_host::files::read_to_string(&dir.join(name))
            .map_err(|e| {
                vec![Diagnostic::error(
                    codes::FILE,
                    format!("cannot read `{name}`: {e}"),
                )]
            })
            .and_then(|t| parse(&t));
        return match parsed {
            Err(e) => e.into_iter().map(|d| d.file(name)).collect(),
            Ok(_) => vec![
                Diagnostic::warning(
                    codes::FILE,
                    format!("no model `{stem}.glb` or `{stem}.gltf` beside `{name}`: nothing reads it"),
                )
                .file(name)
                .fix("a humanoid file sits beside its model and shares its name"),
            ],
        };
    };
    let fixes = match load_fixes(&model, dir) {
        Ok(f) => f,
        Err(e) => return e,
    };
    match engine_assets::rig::load_rig(&model, dir) {
        Ok(rig) => describe(&rig, &fixes)
            .1
            .into_iter()
            .filter(|d| d.code == codes::FILE)
            .map(|d| d.file(name))
            .collect(),
        // The model's own problems are reported where the model is used.
        Err(_) => Vec::new(),
    }
}

/// Is `node` below `above` (or `above` itself)?
fn under(rig: &Rig, node: usize, above: usize) -> bool {
    let mut at = Some(node);
    let mut guard = 0;
    while let Some(n) = at {
        if n == above {
            return true;
        }
        at = rig.nodes.get(n).and_then(|x| x.parent);
        guard += 1;
        if guard > rig.nodes.len() {
            return false;
        }
    }
    false
}

/// The nearest filled role above `role`.
fn filled_parent(bones: &[Option<usize>; ROLE_COUNT], role: usize) -> Option<usize> {
    let mut p = PARENT[role];
    while let Some(r) = p {
        if bones[r].is_some() {
            return Some(r);
        }
        p = PARENT[r];
    }
    None
}

/// Describes `rig` as a humanoid: `fixes` names bones by role (from the description file),
/// the rest are found by name. Problems are errors when the rig cannot be retargeted, else
/// warnings.
pub fn describe(rig: &Rig, fixes: &BTreeMap<String, String>) -> (Humanoid, Vec<Diagnostic>) {
    let mut problems = Vec::new();
    let mut bones = [None; ROLE_COUNT];
    // Candidates: the skins' joints when there are skins (a rig's helper nodes such as IK
    // targets are not joints), else every node.
    let mut candidates: Vec<usize> = rig.skins.iter().flat_map(|s| s.joints.iter().copied()).collect();
    candidates.sort_unstable();
    candidates.dedup();
    if candidates.is_empty() {
        candidates = (0..rig.nodes.len()).collect();
    }
    let split: Vec<(usize, char, String)> = candidates
        .iter()
        .filter_map(|&i| rig.nodes.get(i).map(|n| (i, split_side(&n.name))))
        .map(|(i, (s, b))| (i, s, b))
        .collect();
    for role in 0..ROLE_COUNT {
        if let Some(bone) = fixes.get(ROLES[role]) {
            if bone.is_empty() {
                continue;
            }
            match rig.node(bone) {
                Some(n) => bones[role] = Some(n),
                None => problems.push(
                    Diagnostic::error(
                        codes::FILE,
                        format!("the model has no bone `{bone}` (named for `{}`)", ROLES[role]),
                    )
                    .pointer(format!("/bones/{}", ROLES[role]))
                    .fix("anim_clips lists the model's nodes"),
                ),
            }
            continue;
        }
        let want = role_side(role);
        let above = filled_parent(&bones, role).and_then(|r| bones[r]);
        for name in names(role) {
            let hit = split.iter().find(|(i, side, base)| {
                base == name
                    && *side == want
                    && !bones.contains(&Some(*i))
                    && above.is_none_or(|a| under(rig, *i, a) && *i != a)
            });
            if let Some((i, _, _)) = hit {
                bones[role] = Some(*i);
                break;
            }
        }
    }
    let rest = LocalPose::rest(rig);
    let g = Globals::new(rig, &rest);
    let at = |role: usize| bones[role].filter(|&n| n < rig.nodes.len()).map(|n| g.pos(n));
    for role in NEEDED {
        if bones[role].is_none() {
            problems.push(
                Diagnostic::error(codes::SHAPE, format!("no bone found for `{}`", ROLES[role])).fix(format!(
                    "name it in `{}` beside the model: \"bones\": {{\"{}\": \"<bone>\"}}",
                    sidecar("<model>"),
                    ROLES[role]
                )),
            );
        }
    }
    for role in 1..ROLE_COUNT {
        if let (Some(n), Some(p)) = (bones[role], filled_parent(&bones, role).and_then(|r| bones[r]))
            && (!under(rig, n, p) || n == p)
        {
            problems.push(Diagnostic::error(
                codes::SHAPE,
                format!(
                    "`{}` ({}) is not below `{}` ({})",
                    ROLES[role],
                    rig.nodes[n].name,
                    ROLES[filled_parent(&bones, role).unwrap_or(0)],
                    rig.nodes[p].name
                ),
            ));
        }
    }
    let mut h = Humanoid {
        bones,
        up: [0.0, 1.0, 0.0],
        forward: [0.0, 0.0, 1.0],
        left: [1.0, 0.0, 0.0],
        leg: 0.0,
        arm: 0.0,
    };
    let (Some(hips), Some(head)) = (at(HIPS), at(HEAD)) else {
        return (h, problems);
    };
    let Some(up) = norm(sub(head, hips)) else {
        problems.push(Diagnostic::error(
            codes::SHAPE,
            "the head and hips sit in one place",
        ));
        return (h, problems);
    };
    let side = |l: usize, r: usize| match (at(l), at(r)) {
        (Some(a), Some(b)) => {
            let d = sub(a, b);
            sub(d, scale(up, dot(d, up)))
        }
        _ => [0.0; 3],
    };
    let arms = side(UPPERARM_L, UPPERARM_R);
    let legs = side(UPPERLEG_L, UPPERLEG_R);
    if dot(arms, legs) < 0.0 {
        problems.push(
            Diagnostic::error(
                codes::SHAPE,
                "left and right are the other way round for the arms than for the legs",
            )
            .fix("name the bones by role in the humanoid file"),
        );
    }
    let Some(left) = norm(add(arms, legs)) else {
        problems.push(Diagnostic::error(
            codes::SHAPE,
            "left and right limbs sit in one place",
        ));
        return (h, problems);
    };
    h.up = up;
    h.left = left;
    // glTF characters face +Z with their left on +X and up +Y: forward = left x up.
    h.forward = norm(cross(left, up)).unwrap_or([0.0, 0.0, 1.0]);
    let feet: Vec<[f32; 3]> = [FOOT_L, FOOT_R].iter().filter_map(|&r| at(r)).collect();
    if !feet.is_empty() {
        let ankles = feet.iter().map(|f| dot(sub(hips, *f), up)).fold(0.0, f32::max);
        h.leg = ankles;
        if ankles <= 1e-4 {
            problems.push(Diagnostic::error(codes::SHAPE, "the feet are not below the hips"));
        }
    }
    if let (Some(a), Some(b)) = (at(UPPERARM_L), at(HAND_L).or_else(|| at(UPPERARM_L + 1))) {
        h.arm = len(sub(b, a));
    }
    (h, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_marks_and_prefixes() {
        assert_eq!(split_side("UpperArm.L"), ('l', "upperarm".into()));
        assert_eq!(split_side("upper_arm.R"), ('r', "upperarm".into()));
        assert_eq!(split_side("mixamorig:LeftForeArm"), ('l', "forearm".into()));
        assert_eq!(split_side("mixamorig:Hips"), (' ', "hips".into()));
        assert_eq!(split_side("thigh_r"), ('r', "thigh".into()));
        assert_eq!(split_side("Bip01 R Thigh"), ('r', "thigh".into()));
        assert_eq!(split_side("kneeIK.l"), ('l', "kneeik".into()));
        assert_eq!(split_side("spine_02"), (' ', "spine02".into()));
    }

    #[test]
    fn sidecar_paths_and_file() {
        assert_eq!(sidecar("assets/hero.glb"), "assets/hero.humanoid.json");
        let ok =
            parse(r#"{"format":"sproutyard.humanoid","version":1,"bones":{"hand_l":"wrist.l","toes_r":""}}"#);
        assert_eq!(ok.map(|m| m.len()).ok(), Some(2));
        let bad = parse(r#"{"format":"sproutyard.humanoid","version":1,"bones":{"tail":"t"}}"#);
        assert!(bad.is_err_and(|e| e[0].code == codes::FILE));
    }
}

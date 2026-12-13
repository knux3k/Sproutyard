//! `anim_humanoid` and `anim_retarget` (decisions 0458, 0459, package ANI-5): see which bone
//! of a model plays each body role, and copy clips from one humanoid model into another,
//! offline, into the target's own file.
//!
//! Ownership, for a C reader: both rigs and the written file's bytes are owned by the call
//! (loaded, used, dropped); the clips made are moved into the file writer; nothing is kept.

use crate::anim::rig_error;
use crate::{Agent, Op, op, sha256_hex};
use engine_anim::humanoid::{self, Humanoid, ROLES};
use engine_anim::retarget::{DEFAULT_FPS, Settings, codes, into_glb};
use engine_assets::rig::{Clip, Rig, load_rig};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Clips listed in the output at most (the rest are counted).
const MAX_LISTED: usize = 24;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "anim_humanoid",
            "Which bone of model `asset` plays each humanoid role (hips, spine, chest, neck, head, \
             shoulders, arms, hands, legs, feet, toes), found by name and checked by shape, with \
             its up, forward and leg length. `write: true` saves the found names to \
             `<model>.humanoid.json` to correct by hand.",
            false,
            humanoid_op,
        ),
        op(
            "anim_retarget",
            "Copy clips from humanoid model `source` (e.g. the clip library) into humanoid model \
             `target`, fitted to its skeleton (rest pose, limb lengths, root motion scale, feet \
             kept planted), written into `out` (default: the target, a .glb). `clips` picks \
             (default all), `rename` maps names (walk -> Walking_A). Same input, same bytes.",
            true,
            retarget_op,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
pub struct HumanoidInput {
    /// glTF file relative to the project root.
    pub asset: String,
    /// Write `<model>.humanoid.json` with the bones found (refused when one exists).
    #[serde(default)]
    pub write: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct HumanoidOutput {
    pub asset: String,
    /// Role -> bone name, for the roles filled.
    pub bones: BTreeMap<String, String>,
    /// Roles with no bone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// Model-space unit vectors at rest.
    pub up: [f64; 3],
    pub forward: [f64; 3],
    /// Hips above the ankles, and shoulder to wrist, in model units.
    pub leg: f64,
    pub arm: f64,
    /// The description file read (or written).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Errors stop retargeting; warnings do not.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<serde_json::Value>")]
    pub problems: Vec<Diagnostic>,
}

/// Three decimals, as an `f64` so the JSON shows them plainly.
fn round(v: f32) -> f64 {
    (f64::from(v) * 1000.0).round() / 1000.0 + 0.0
}

/// The rig of `asset` and its humanoid description (with its file's corrections).
fn described(agent: &mut Agent, asset: &str) -> Result<(Rig, Humanoid, Vec<Diagnostic>, bool), Errors> {
    agent.resolve(asset)?;
    let root = agent.resolve(".")?;
    let rig = load_rig(asset, &root).map_err(|m| rig_error(asset, m))?;
    let fixes = humanoid::load_fixes(asset, &root).map_err(Errors)?;
    let (h, problems) = humanoid::describe(&rig, &fixes);
    let file = humanoid::sidecar(asset);
    let problems = problems
        .into_iter()
        .map(|d| {
            if fixes.is_empty() {
                d
            } else {
                d.file(file.as_str())
            }
        })
        .collect();
    Ok((rig, h, problems, !fixes.is_empty()))
}

fn humanoid_op(agent: &mut Agent, input: HumanoidInput) -> Result<HumanoidOutput, Errors> {
    let (rig, h, problems, has_file) = described(agent, &input.asset)?;
    let mut bones = BTreeMap::new();
    let mut missing = Vec::new();
    for (r, role) in ROLES.iter().enumerate() {
        match h.bone(r).and_then(|n| rig.nodes.get(n)) {
            Some(node) => {
                bones.insert((*role).to_string(), node.name.clone());
            }
            None => missing.push((*role).to_string()),
        }
    }
    let sidecar = humanoid::sidecar(&input.asset);
    let mut file = has_file.then(|| sidecar.clone());
    if input.write {
        if has_file {
            return Err(Diagnostic::error(
                humanoid::codes::FILE,
                format!("`{sidecar}` exists; edit it instead"),
            )
            .file(sidecar.as_str())
            .into());
        }
        let mut named: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
        for role in ROLES {
            named.insert(
                role.to_string(),
                bones.get(role).cloned().unwrap_or_default().into(),
            );
        }
        let text = serde_json::to_string_pretty(&serde_json::json!({
            "format": humanoid::FORMAT,
            "version": 1,
            "bones": named,
        }))
        .unwrap_or_default();
        let path = agent.resolve(&sidecar)?;
        crate::write_atomic(&path, &sidecar, format!("{text}\n").as_bytes())?;
        file = Some(sidecar);
    }
    Ok(HumanoidOutput {
        asset: input.asset,
        bones,
        missing,
        up: h.up.map(round),
        forward: h.forward.map(round),
        leg: round(h.leg),
        arm: round(h.arm),
        file,
        problems,
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct RetargetInput {
    /// Humanoid model whose clips are copied (glTF, from the project root).
    pub source: String,
    /// Humanoid model that receives them (a .glb).
    pub target: String,
    /// File written: the target with the clips. Default: the target itself.
    pub out: Option<String>,
    /// Source clips to copy, by name. Default: all.
    #[serde(default)]
    pub clips: Vec<String>,
    /// New names in the target, source name -> target name.
    #[serde(default)]
    pub rename: BTreeMap<String, String>,
    /// Keys per second. Default 30.
    pub fps: Option<f32>,
    /// Keep the target's other clips. Default true (same-named ones are replaced).
    pub keep: Option<bool>,
    /// Reach each leg so the feet land where the source's land, scaled. Default true.
    pub plant_feet: Option<bool>,
}

#[derive(Serialize, JsonSchema)]
pub struct RetargetedClip {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub seconds: f64,
    pub keys: usize,
    /// Most a planted foot slides beyond the scaled source, in centimetres.
    pub slide_cm: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct RetargetOutput {
    pub out: String,
    pub bytes: usize,
    pub sha256: String,
    /// Target size over source size (leg lengths): root motion and travel speed scale by it.
    pub scale: f64,
    pub clips: Vec<RetargetedClip>,
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
    /// Roles only one of the two models fills (they keep the target's rest pose).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unmatched: Vec<String>,
    /// Warnings from either description.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<serde_json::Value>")]
    pub problems: Vec<Diagnostic>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn refuse(msg: String, fix: &str) -> Errors {
    Diagnostic::error(codes::RETARGET, msg).fix(fix).into()
}

fn blocking(asset: &str, problems: &[Diagnostic]) -> Result<(), Errors> {
    let errs: Vec<Diagnostic> = problems
        .iter()
        .filter(|d| d.severity == engine_core::Severity::Error)
        .cloned()
        .map(|d| if d.file.is_none() { d.file(asset) } else { d })
        .collect();
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Errors(errs))
    }
}

fn retarget_op(agent: &mut Agent, input: RetargetInput) -> Result<RetargetOutput, Errors> {
    let fps = input.fps.unwrap_or(DEFAULT_FPS);
    if !(1.0..=240.0).contains(&fps) {
        return Err(refuse(
            format!("`fps` {fps} is outside 1 to 240"),
            "30 suits most clips",
        ));
    }
    let out = input.out.clone().unwrap_or_else(|| input.target.clone());
    if !Path::new(&out)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("glb"))
    {
        return Err(refuse(
            format!("`{out}` is not a .glb"),
            "write into a binary glTF (.glb); give `out` a .glb path",
        ));
    }
    let (src, sh, sp, _) = described(agent, &input.source)?;
    blocking(&input.source, &sp)?;
    let picked: Vec<&Clip> = if input.clips.is_empty() {
        src.clips.iter().collect()
    } else {
        let mut v = Vec::with_capacity(input.clips.len());
        for name in &input.clips {
            v.push(src.clip(name).ok_or_else(|| {
                refuse(
                    format!("`{}` has no clip `{name}`", input.source),
                    "anim_clips lists the source's clips",
                )
            })?);
        }
        v
    };
    if picked.is_empty() {
        return Err(refuse(
            format!("`{}` has no clips", input.source),
            "pick a model with clips",
        ));
    }
    if let Some(name) = input
        .rename
        .keys()
        .find(|k| !picked.iter().any(|c| &c.name == *k))
    {
        return Err(refuse(
            format!("`rename` names `{name}`, which is not among the clips copied"),
            "rename keys are source clip names",
        ));
    }
    let picked: Vec<(&Clip, String)> = picked
        .into_iter()
        .map(|c| (c, input.rename.get(&c.name).unwrap_or(&c.name).clone()))
        .collect();
    let names: BTreeSet<&str> = picked.iter().map(|(_, n)| n.as_str()).collect();
    if names.len() != picked.len() {
        return Err(refuse("two clips would get the same name".into(), "fix `rename`"));
    }
    let root = agent.resolve(".")?;
    let target_path = agent.resolve(&input.target)?;
    let fixes = humanoid::load_fixes(&input.target, &root).map_err(Errors)?;
    let bytes = engine_host::files::read(&target_path)
        .map_err(|e| refuse(format!("cannot read `{}`: {e}", input.target), "check the path"))?;
    let settings = Settings {
        fps,
        plant_feet: input.plant_feet.unwrap_or(true),
        keep: input.keep.unwrap_or(true),
    };
    let shown = input.target.as_str();
    let w = into_glb(&src, &sh, &bytes, &fixes, &picked, settings).map_err(|errs| {
        Errors(
            errs.into_iter()
                .map(|d| if d.file.is_none() { d.file(shown) } else { d })
                .collect(),
        )
    })?;
    let out_path = agent.resolve(&out)?;
    crate::write_atomic(&out_path, &out, &w.glb)?;
    let more = w.clips.len().saturating_sub(MAX_LISTED);
    let clips = w
        .clips
        .iter()
        .take(MAX_LISTED)
        .map(|(name, from, seconds, stats)| RetargetedClip {
            name: name.clone(),
            from: (name != from).then(|| from.clone()),
            seconds: round(*seconds),
            keys: stats.keys,
            slide_cm: round(stats.slide * 100.0),
        })
        .collect();
    Ok(RetargetOutput {
        bytes: w.glb.len(),
        sha256: sha256_hex(&w.glb),
        out,
        scale: round(w.scale),
        clips,
        more,
        unmatched: w.unmatched.iter().map(|r| (*r).to_string()).collect(),
        problems: sp.into_iter().chain(w.problems).collect(),
    })
}

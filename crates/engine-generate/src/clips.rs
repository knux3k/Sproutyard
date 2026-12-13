//! The clips step of a rigged model (decision 0459): the model a provider rigged receives a
//! humanoid clip library's clips, retargeted to its skeleton, before it is written. Runs
//! after normalization, on the bytes, so the cache keeps the provider's raw file and the
//! step reruns the same way from it.
//!
//! Ownership, for a C reader: the library's rig is loaded, used and dropped inside
//! [`apply`]; the returned model bytes are a new owned vector.

use crate::codes;
use crate::recipe::ClipsStep;
use engine_anim::humanoid;
use engine_anim::retarget::{Settings, into_glb};
use engine_assets::rig::{Clip, load_rig};
use engine_core::{Diagnostic, Errors, Severity};
use std::path::Path;

fn refuse(name: &str, msg: String, fix: &str) -> Errors {
    Diagnostic::error(codes::CLIPS, format!("`{name}`: {msg}"))
        .fix(fix)
        .into()
}

/// How the provenance note names the library's content: `sha256 <first 12 hex digits>`
/// (`sha256 none` when it cannot be read), so a changed library makes the model stale.
pub fn library_mark(dir: &Path, step: &ClipsStep) -> String {
    match std::fs::read(dir.join(&step.library)) {
        Ok(b) => format!("sha256 {}", &crate::sha256_hex(&b)[..12]),
        Err(_) => "sha256 none".into(),
    }
}

/// Retargets `step`'s library (relative to the recipe folder `dir`) into model `glb`.
/// Returns the new model and notes for the provenance record.
pub fn apply(glb: &[u8], step: &ClipsStep, dir: &Path, name: &str) -> Result<(Vec<u8>, Vec<String>), Errors> {
    let lib = load_rig(&step.library, dir).map_err(|m| {
        refuse(
            name,
            format!("cannot read clip library `{}`: {m}", step.library),
            "name a humanoid .glb relative to the recipe folder",
        )
    })?;
    let fixes = humanoid::load_fixes(&step.library, dir).map_err(Errors)?;
    let (lh, problems) = humanoid::describe(&lib, &fixes);
    if let Some(d) = problems.iter().find(|d| d.severity == Severity::Error) {
        return Err(refuse(
            name,
            format!("library `{}`: {}", step.library, d.message),
            "anim_humanoid shows what was found",
        ));
    }
    let mut picks: Vec<(&Clip, String)> = Vec::new();
    if step.only.is_empty() {
        picks.extend(lib.clips.iter().map(|c| (c, c.name.clone())));
    } else {
        for n in &step.only {
            let c = lib.clip(n).ok_or_else(|| {
                refuse(
                    name,
                    format!("library `{}` has no clip `{n}`", step.library),
                    "anim_clips lists its clips",
                )
            })?;
            picks.push((c, c.name.clone()));
        }
    }
    if let Some(k) = step
        .rename
        .keys()
        .find(|k| !picks.iter().any(|(c, _)| &c.name == *k))
    {
        return Err(refuse(
            name,
            format!("`rename` names `{k}`, which is not copied"),
            "rename keys are library clip names",
        ));
    }
    for (c, n) in &mut picks {
        if let Some(to) = step.rename.get(&c.name) {
            n.clone_from(to);
        }
    }
    let w = into_glb(&lib, &lh, glb, &Default::default(), &picks, Settings::default()).map_err(|errs| {
        let msg = errs.first().map_or_else(String::new, |d| d.message.clone());
        refuse(
            name,
            format!("the generated model is not a humanoid the library fits: {msg}"),
            "ask the provider for a biped rig, or drop `model.clips`",
        )
    })?;
    let slide = w.clips.iter().map(|c| c.3.slide).fold(0.0, f32::max);
    let note = format!(
        "clips: {} from `{}` ({}), size {:.3} of the library's, feet slide at most {:.1} cm",
        w.clips.len(),
        step.library,
        library_mark(dir, step),
        w.scale,
        slide * 100.0
    );
    Ok((w.glb, vec![note]))
}

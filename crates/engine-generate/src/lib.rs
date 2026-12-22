//! Asset generation, the last step of the asset lookup order (project files, owned library,
//! CC0 pool, online CC0 libraries, then generation; ASSETS-AND-LICENSES.md). Design: decision
//! 0045. Guide: `docs/ai/GENERATION.md`.
//!
//! - A generated asset is a [`recipe`] (`<name>.recipe.json`) plus a cached provider output
//!   ([`cache`]) keyed by the request, so the same request is never paid for twice and every
//!   asset can be rebuilt from its recipe offline.
//! - Images and textures come from the project's image provider (Qwen in production), models
//!   from its 3D provider (Tripo), both through `engine-providers` with its spend cap and
//!   ledger. The mock provider is the default and is free.
//! - A model made from an image needs a person's [`approval`] of that exact image when the 3D
//!   provider is paid.
//! - Outputs are post-processed into engine formats ([`texture`], [`model`]) and get a
//!   [`provenance`] record. Generated assets are blocked from the CC0 pool.
//!
//! Nothing here runs during a simulation tick.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod approval;
pub mod cache;
pub mod clips;
pub mod model;
pub mod place;
pub mod provenance;
pub mod recipe;
pub mod slim;
pub mod texture;

use engine_core::{Diagnostic, Errors};
use engine_providers::{
    self as providers, ImageRequest, Kind, ModelRequest, Output, Provider, ProviderCaps, ProvidersConfig,
    Readiness, Request, SpendCap, Transport, spend,
};
use recipe::{Loaded, OutputKind, Recipe};
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A generated file the engine could not finish (convert, crop, check): regenerating is the fix.
pub(crate) fn post_err(msg: impl Into<String>) -> Errors {
    Diagnostic::error(codes::POSTPROCESS, msg)
        .fix("regenerate the asset; if it keeps failing, report the provider's output format")
        .into()
}

/// Stable error codes added by this crate.
pub mod codes {
    /// A recipe file is malformed or inconsistent.
    pub const BAD_RECIPE: &str = "generate.bad_recipe";
    /// No recipe with that name in the folder.
    pub const NOT_FOUND: &str = "generate.not_found";
    /// A paid model would be made from an image no person has approved.
    pub const NOT_APPROVED: &str = "generate.not_approved";
    /// Only a person at an interactive terminal may approve an image.
    pub const APPROVAL_NEEDS_PERSON: &str = "generate.approval_needs_person";
    /// A tool tried to write an approval file.
    pub const APPROVAL_WRITE_REFUSED: &str = engine_core::person_only::APPROVAL_WRITE_REFUSED;
    /// An offline run needs a provider call that is not in the cache.
    pub const NOT_CACHED: &str = "generate.not_cached";
    /// A cache entry is damaged.
    pub const CACHE: &str = "generate.cache";
    /// Another run is making the same asset right now (decision 0771).
    pub const BUSY: &str = "generate.busy";
    /// Post-processing failed (the provider's output is not a usable PNG or GLB).
    pub const POSTPROCESS: &str = "generate.postprocess";
    /// The model step waits for its reference image, which this run did not produce.
    pub const WAITS_FOR_IMAGE: &str = "generate.waits_for_image";
    /// A recipe asks for a rigged model and its 3D provider cannot rig.
    pub const RIG_UNSUPPORTED: &str = "generate.rig_unsupported";
    /// The clips step of a rigged model failed: the library cannot be read or is not a
    /// humanoid, a named clip is missing, or the model is not a humanoid it fits.
    pub const CLIPS: &str = "generate.clips";
    /// A built asset cannot be placed as asked (`generate_run`'s `place`).
    pub const PLACE: &str = "generate.place";
}

/// The project's style line (`style.txt` in the recipe folder), if there is one: its first
/// non-empty line, trimmed. Longer than [`recipe::MAX_STYLE_BYTES`] is refused.
pub fn style_line(dir: &Path, shown_dir: &str) -> Result<Option<String>, Errors> {
    let shown = format!("{shown_dir}/{}", recipe::STYLE_FILE);
    let text = match std::fs::read_to_string(dir.join(recipe::STYLE_FILE)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(Diagnostic::error(
                engine_core::error::codes::IO_READ,
                format!("cannot read {shown}: {e}"),
            )
            .into());
        }
    };
    let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return Ok(None);
    };
    if line.len() > recipe::MAX_STYLE_BYTES {
        return Err(Diagnostic::error(
            codes::BAD_RECIPE,
            format!(
                "the style line in {shown} is {} bytes; the most is {}",
                line.len(),
                recipe::MAX_STYLE_BYTES
            ),
        )
        .file(shown)
        .fix("keep the style to one short line: medium, palette, lighting")
        .into());
    }
    Ok(Some(line.to_string()))
}

/// The prompt sent for a recipe: its own, then the style line unless it opts out.
pub fn effective_prompt(r: &Recipe, style: Option<&str>) -> Option<String> {
    let prompt = r.prompt.as_deref().map(str::trim).filter(|p| !p.is_empty())?;
    Some(match style {
        Some(s) if r.style => format!("{prompt}. {s}"),
        _ => prompt.to_string(),
    })
}

/// Lowercase hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Writes a file atomically. Refuses license declarations (`*.license.json`) and image
/// approvals (`*.approval.json`): only a person writes those.
pub fn write_file(path: &Path, shown: &str, bytes: &[u8]) -> Result<(), Errors> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if approval::is_approval_file_name(&name) {
        return Err(approval::write_refused(shown).into());
    }
    if name.ends_with(".license.json") {
        return Err(Diagnostic::error(
            "import.declaration_write_refused",
            format!("`{shown}` is a license declaration; only a person may write one"),
        )
        .file(shown)
        .into());
    }
    let err = |e: std::io::Error| {
        Errors::from(
            Diagnostic::error(
                engine_core::error::codes::IO_WRITE,
                format!("cannot write {shown}: {e}"),
            )
            .file(shown),
        )
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    // The whole name stays in it, so `a.png` and `a.glb` never share one.
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(".{}.tmp-write", std::process::id()));
    let mut file = std::fs::File::create(&tmp).map_err(err)?;
    std::io::Write::write_all(&mut file, bytes).map_err(err)?;
    // Paid for: on the disk before the old name points at it.
    file.sync_all().map_err(err)?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(err)
}

/// Outside-world access, injected so tests never touch the real environment or network.
pub struct Env<'a> {
    pub var: &'a dyn Fn(&str) -> Option<String>,
    pub transport: &'a dyn Transport,
    /// The total cap (for providers without their own).
    pub cap: SpendCap,
    /// Caps a person set for single providers.
    pub provider_caps: &'a ProviderCaps,
    pub max_polls: u32,
    pub wait: &'a dyn Fn(u32),
}

/// What to work on.
pub struct Target<'a> {
    /// Project root.
    pub root: &'a Path,
    /// Recipe folder, relative to the root (shown in messages).
    pub dir: &'a str,
    /// Recipe names; empty means all. A model's `from` image is included automatically.
    pub names: &'a [String],
}

impl Target<'_> {
    fn dir_path(&self) -> PathBuf {
        self.root.join(self.dir)
    }
    fn ledger(&self) -> PathBuf {
        spend::ledger_file(self.root)
    }
}

/// A problem as data (code, message, fix).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Problem {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

impl From<&Errors> for Problem {
    fn from(e: &Errors) -> Self {
        let d = &e.0[0];
        Problem {
            code: d.code.to_string(),
            message: d.message.clone(),
            fix: d.fix.clone(),
        }
    }
}

fn problem(code: &str, message: String, fix: &str) -> Problem {
    Problem {
        code: code.into(),
        message,
        fix: Some(fix.into()),
    }
}

/// What will happen to one recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    /// The output, its record and the recipe match: nothing to do.
    UpToDate,
    /// The provider's output is cached: rebuilt for free.
    Cached,
    /// Needs a provider call (free for mock, paid otherwise).
    Call,
    /// A model whose reference image is not built yet; it runs after the image.
    WaitsForImage,
    /// Cannot run now; see `blocked`.
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StepPlan {
    pub name: String,
    pub output: OutputKind,
    /// Output file, relative to the recipe folder.
    pub file: String,
    pub provider: String,
    pub model: String,
    pub provider_verified: bool,
    /// Known once the request is known (for a model from an image: once the image exists).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_key: Option<String>,
    pub status: StepStatus,
    /// Upper estimate of what this step's call costs (zero when cached or free).
    pub estimate_usd: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// A person must approve the `from` image first (paid 3D provider).
    pub needs_approval: bool,
    pub approved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<Problem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Plan {
    pub dir: String,
    pub steps: Vec<StepPlan>,
    /// Sum of the estimates of every step that needs a provider call now (blocked or not).
    pub total_estimate_usd: f64,
    /// Ledger total so far.
    pub spent_usd: f64,
    pub cap: SpendCap,
    /// Every step that needs a paid call fits under the cap that applies to its provider,
    /// counting the run's earlier steps.
    pub within_cap: bool,
    /// Caps set for single providers (they replace the total cap for that provider).
    pub provider_caps: ProviderCaps,
    /// Generation is the last step of the lookup order; these come first.
    pub before_generating: Vec<String>,
}

/// The lookup steps an agent must try before generating (ASSETS-AND-LICENSES.md rule 1).
pub fn lookup_order() -> Vec<String> {
    [
        "1. the project's own files",
        "2. the owned library (`library_list`, `library_get`)",
        "3. the CC0 pool (not built yet)",
        "4. free CC0 libraries online: Poly Haven, ambientCG, Kenney, Quaternius (not built yet)",
        "5. generation (this step)",
    ]
    .map(String::from)
    .to_vec()
}

/// A resolved step: provider, model, request.
struct Prepared {
    provider: Box<dyn Provider>,
    model: String,
    config: ProvidersConfig,
    request: Request,
    key: String,
    image: Option<(String, String)>, // (file name, sha256) of the reference image
}

/// Provider choice for a recipe: its pin; else, while the recipe is unchanged since its
/// output was built, the provider and model recorded in its provenance (so switching
/// `providers.json` never invalidates assets already made); else `providers.json`.
fn config_for(base: &ProvidersConfig, dir: &Path, l: &Loaded) -> ProvidersConfig {
    let r = &l.recipe;
    let mut c = base.clone();
    if let Some(pin) = &r.provider {
        c.set(r.output.provider_kind(), pin.clone());
    } else if let Some(p) = provenance::read(dir, &r.name)
        && p.recipe_sha256 == l.sha256
    {
        c.set(
            r.output.provider_kind(),
            engine_providers::Choice {
                provider: p.source.provider,
                model: Some(p.source.model),
            },
        );
    }
    c
}

fn prepare(
    base: &ProvidersConfig,
    dir: &Path,
    l: &Loaded,
    image: Option<(&str, &[u8])>,
    style: Option<&str>,
) -> Result<Prepared, Errors> {
    let r = &l.recipe;
    let config = config_for(base, dir, l);
    let kind = r.output.provider_kind();
    let (provider, model) = providers::resolve(&config, kind)?;
    if r.model.as_ref().is_some_and(|m| m.rig) && !provider.info().rigging {
        return Err(Diagnostic::error(
            codes::RIG_UNSUPPORTED,
            format!(
                "`{}` asks for a rigged model, and provider `{}` cannot rig",
                r.name,
                provider.info().name
            ),
        )
        .fix("remove `model.rig`, or pin a 3D provider whose `rigging` is true in `provider_list`")
        .into());
    }
    let full_prompt = effective_prompt(r, style);
    let prompt = full_prompt.as_deref();
    let image_sha = image.map(|(_, b)| sha256_hex(b));
    let (request, size) = match r.output {
        OutputKind::Image | OutputKind::Texture | OutputKind::Environment | OutputKind::TextureSet => {
            let [width, height] = r.size();
            (
                Request::Image(ImageRequest {
                    prompt: prompt.unwrap_or_default().to_string(),
                    width,
                    height,
                }),
                Some([width, height]),
            )
        }
        OutputKind::Model => (
            Request::Model(ModelRequest {
                prompt: prompt.map(String::from),
                image_url: None,
                image_png: image.map(|(_, b)| b.to_vec()),
                rig: r.model.as_ref().is_some_and(|m| m.rig),
            }),
            None,
        ),
    };
    let key = cache::key(&cache::KeyInput {
        provider: provider.info().name,
        model: &model,
        kind,
        prompt,
        size,
        image_sha256: image_sha.as_deref(),
        rig: r.model.as_ref().is_some_and(|m| m.rig),
    });
    Ok(Prepared {
        provider,
        model,
        config,
        request,
        key,
        image: image.map(|(f, _)| f.to_string()).zip(image_sha),
    })
}

/// Selected recipes in run order (images and textures first, then models), each with its
/// dependencies.
fn select(all: Vec<Loaded>, names: &[String], dir: &str) -> Result<Vec<Loaded>, Errors> {
    let mut wanted: Vec<String> = Vec::new();
    for n in names {
        let Some(l) = all.iter().find(|l| &l.recipe.name == n) else {
            let have: Vec<&str> = all.iter().map(|l| l.recipe.name.as_str()).collect();
            return Err(
                Diagnostic::error(codes::NOT_FOUND, format!("no recipe `{n}` in {dir}"))
                    .fix(if have.is_empty() {
                        "write one with `generate_recipe`".to_string()
                    } else {
                        format!("recipes: {}", have.join(", "))
                    })
                    .into(),
            );
        };
        wanted.push(n.clone());
        if let Some(f) = &l.recipe.from {
            wanted.push(f.clone());
        }
    }
    let mut out: Vec<Loaded> = all
        .into_iter()
        .filter(|l| names.is_empty() || wanted.contains(&l.recipe.name))
        .collect();
    out.sort_by_key(|l| (l.recipe.output == OutputKind::Model, l.recipe.name.clone()));
    Ok(out)
}

fn info_step(r: &Recipe, p: &Prepared) -> StepPlan {
    StepPlan {
        name: r.name.clone(),
        output: r.output,
        file: r.output_file_name(),
        provider: p.provider.info().name.into(),
        model: p.model.clone(),
        provider_verified: p.provider.info().verified,
        cache_key: Some(p.key.clone()),
        status: StepStatus::Call,
        estimate_usd: 0.0,
        from: r.from.clone(),
        needs_approval: false,
        approved: false,
        blocked: None,
    }
}

fn up_to_date(dir: &Path, l: &Loaded, key: &str) -> bool {
    let r = &l.recipe;
    let Some(p) = provenance::read(dir, &r.name) else {
        return false;
    };
    let Ok(bytes) = std::fs::read(dir.join(r.output_file_name())) else {
        return false;
    };
    let extras_match = p
        .extra_files
        .iter()
        .all(|x| std::fs::read(dir.join(&x.file)).is_ok_and(|b| sha256_hex(&b) == x.sha256));
    // A model given clips is stale when its library changed (the note names its hash).
    let library_match = r.model.as_ref().and_then(|m| m.clips.as_ref()).is_none_or(|c| {
        let mark = clips::library_mark(dir, c);
        p.postprocess
            .get("notes")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|n| n.iter().any(|x| x.as_str().is_some_and(|x| x.contains(&mark))))
    });
    p.sha256 == sha256_hex(&bytes)
        && p.recipe_sha256 == l.sha256
        && p.source.cache_key == key
        && extras_match
        && library_match
}

/// A post-processed asset: its bytes, the report, and extra files (name, bytes) written
/// beside it (a texture set's maps, a model's reduced collider copy).
struct Post {
    asset: Vec<u8>,
    report: serde_json::Value,
    extras: Vec<(String, Vec<u8>)>,
}

/// Post-processes provider bytes for a recipe.
fn postprocess(r: &Recipe, raw: &[u8], dir: &Path) -> Result<Post, Errors> {
    Ok(match r.output {
        OutputKind::Model => {
            let mut p = model::process(raw, r.model.as_ref(), &r.name)?;
            if let Some(step) = r.model.as_ref().and_then(|m| m.clips.as_ref()) {
                let (glb, notes) = clips::apply(&p.glb, step, dir, &r.name)?;
                p.glb = glb;
                p.report.notes.extend(notes);
            }
            Post {
                asset: p.glb,
                report: serde_json::to_value(p.report).unwrap_or_default(),
                extras: p
                    .collider_glb
                    .map(|g| (model::collider_file_name(&r.name), g))
                    .into_iter()
                    .collect(),
            }
        }
        _ => {
            let p = texture::process(raw, r.output, r.texture.as_ref())?;
            Post {
                asset: p.png,
                report: serde_json::to_value(p.report).unwrap_or_default(),
                extras: r.extra_file_names().into_iter().zip(p.extras).collect(),
            }
        }
    })
}

/// What a scene needs from a built asset to use it without hand-measured numbers (decision
/// 0554), taken from its post-processing report.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct Measured {
    /// Image size in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_size: Option<[u32; 2]>,
    /// The visible box `[x, y, width, height]` of an image with see-through pixels: its
    /// `SpriteRegion`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opaque_bounds: Option<[u32; 4]>,
    /// Model size after normalization, meters (its origin is the middle of its footprint).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<[f64; 3]>,
    /// Model: the box `[[min_x, min_z], [max_x, max_z]]` where it touches the ground.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ground_contact: Option<[[f64; 2]; 2]>,
    /// Model: `-z` when its front was turned to the engine's forward.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facing: Option<recipe::Facing>,
    /// Model: the collider the recipe asked for, as component values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collider: Option<serde_json::Value>,
}

impl Measured {
    pub fn from_report(output: OutputKind, report: &serde_json::Value) -> Measured {
        fn get<T: serde::de::DeserializeOwned>(report: &serde_json::Value, k: &str) -> Option<T> {
            report.get(k).and_then(|v| T::deserialize(v).ok())
        }
        if output == OutputKind::Model {
            Measured {
                size: get(report, "size"),
                ground_contact: get(report, "ground_contact"),
                facing: get(report, "facing"),
                collider: report.get("collider").cloned(),
                ..Measured::default()
            }
        } else {
            Measured {
                image_size: get(report, "size"),
                opaque_bounds: get(report, "opaque_bounds"),
                ..Measured::default()
            }
        }
    }
}

enum Found {
    Cached(Vec<u8>, cache::Meta),
    /// Not there; the claim on it, unless the run is offline.
    Missing(Option<std::fs::File>),
}

/// The cache entry of `key`, or the claim to make it. Looked for again after claiming: another
/// run may have finished it in between.
fn cached(root: &Path, key: &str, kind: Kind, offline: bool) -> Result<Found, Errors> {
    if let Some((raw, meta)) = cache::get(root, key, kind)? {
        return Ok(Found::Cached(raw, meta));
    }
    if offline {
        return Ok(Found::Missing(None));
    }
    let claim = cache::claim(root, key)?;
    Ok(match cache::get(root, key, kind)? {
        Some((raw, meta)) => Found::Cached(raw, meta),
        None => Found::Missing(Some(claim)),
    })
}

/// What making `p` can still cost: nothing when an earlier try left its paid job unfinished
/// (decision 0771).
fn left_to_pay(p: &Prepared, entries: &[spend::Entry]) -> f64 {
    if providers::call::is_unfinished(entries, p.provider.info().name, &p.model, &p.request) {
        return 0.0;
    }
    p.provider.estimate_usd(&p.model, &p.request)
}

/// Checks that would refuse a paid call, in the order the run applies them: approval of the
/// reference image, the spend cap (counting `pending` earlier estimates), the key, the network.
fn paid_checks(
    env: &Env,
    dir: &Path,
    r: &Recipe,
    p: &Prepared,
    estimate: f64,
    entries: &[spend::Entry],
    pending: f64,
) -> Result<(bool, bool), Problem> {
    let waived = approval::waived_providers(env.var)
        .iter()
        .any(|n| n == &p.provider.info().name.to_ascii_lowercase());
    let needs_approval = estimate > 0.0 && r.from.is_some() && !waived;
    let approved = match (&r.from, &p.image) {
        (Some(from), Some((_, sha))) => approval::is_approved(dir, from, sha),
        _ => false,
    };
    if needs_approval && !approved {
        let from = r.from.as_deref().unwrap_or_default();
        return Err(problem(
            codes::NOT_APPROVED,
            format!(
                "`{}` would spend credit on a 3D model made from `{from}`, and no person has approved that image",
                r.name
            ),
            &format!(
                "ask the project owner to look at {from}.png and run `sproutyard generate approve {from}`"
            ),
        ));
    }
    if estimate > 0.0 {
        if let Err(e) = spend::check_for(
            &env.cap,
            env.provider_caps,
            p.provider.info().name,
            entries,
            pending,
            estimate,
        ) {
            return Err(Problem::from(&e));
        }
        match providers::readiness(p.provider.info(), env.var, env.transport) {
            Readiness::Ready => {}
            Readiness::KeyMissing => {
                let var = p.provider.info().key_env.unwrap_or_default();
                return Err(problem(
                    providers::codes::KEY_MISSING,
                    format!("provider `{}` needs its key in {var}", p.provider.info().name),
                    &format!("set {var} in the environment, or use `mock`"),
                ));
            }
            Readiness::NetworkDisabled => {
                return Err(problem(
                    providers::codes::NETWORK_DISABLED,
                    format!(
                        "provider `{}` needs the network and this build has none",
                        p.provider.info().name
                    ),
                    "build with `--features net` after the project owner approves live calls (decision 0045)",
                ));
            }
        }
    }
    Ok((needs_approval, approved))
}

/// Plans a run without calling any provider or writing anything.
pub fn plan(target: &Target, env: &Env) -> Result<Plan, Errors> {
    let dir = target.dir_path();
    let all = recipe::load_dir(&dir, target.dir)?;
    let selected = select(all, target.names, target.dir)?;
    let style = style_line(&dir, target.dir)?;
    let (base, _) = ProvidersConfig::load(target.root)?;
    let base = providers::endpoints::apply_models(base, env.var);
    let entries = spend::entries(&target.ledger()).unwrap_or_default();
    let spent = entries.iter().fold(0.0, |acc, e| acc + e.cost_usd);
    // Planned estimates per cap scope: a provider with its own cap, or the shared total ("").
    let mut scoped: BTreeMap<String, f64> = BTreeMap::new();
    let scope_of = |name: &str| -> String {
        if env.provider_caps.0.contains_key(name) {
            name.to_string()
        } else {
            String::new()
        }
    };
    let mut within_cap = true;
    let waived_list = approval::waived_providers(env.var);
    // Processed bytes of images that will exist (on disk, from cache) for model steps.
    let mut images: BTreeMap<String, Option<Vec<u8>>> = BTreeMap::new();
    let mut steps = Vec::new();
    let mut pending = 0.0;
    for l in &selected {
        let r = &l.recipe;
        let image = match &r.from {
            Some(f) => match images.get(f).cloned().flatten() {
                Some(b) => Some((format!("{f}.png"), b)),
                None => {
                    let config = config_for(&base, &dir, l);
                    let (provider, model) = providers::resolve(&config, Kind::Model3d)?;
                    let estimate = provider.estimate_usd(&model, &Request::Model(ModelRequest::default()));
                    let waived = waived_list.contains(&provider.info().name.to_ascii_lowercase());
                    steps.push(StepPlan {
                        name: r.name.clone(),
                        output: r.output,
                        file: r.output_file_name(),
                        provider: provider.info().name.into(),
                        model,
                        provider_verified: provider.info().verified,
                        cache_key: None,
                        status: StepStatus::WaitsForImage,
                        estimate_usd: estimate,
                        from: r.from.clone(),
                        needs_approval: estimate > 0.0 && !waived,
                        approved: false,
                        blocked: (estimate > 0.0 && !waived).then(|| {
                            problem(
                                codes::NOT_APPROVED,
                                format!("`{f}` must be generated and approved by a person before `{}` can spend credit", r.name),
                                &format!("run `{f}` first, then ask the project owner to run `sproutyard generate approve {f}`"),
                            )
                        }),
                    });
                    continue;
                }
            },
            None => None,
        };
        let p = prepare(
            &base,
            &dir,
            l,
            image.as_ref().map(|(f, b)| (f.as_str(), b.as_slice())),
            style.as_deref(),
        )?;
        let mut step = info_step(r, &p);
        let cached = cache::get(target.root, &p.key, r.output.provider_kind())?;
        if up_to_date(&dir, l, &p.key) {
            step.status = StepStatus::UpToDate;
        } else if cached.is_some() {
            step.status = StepStatus::Cached;
        } else {
            let estimate = left_to_pay(&p, &entries);
            step.estimate_usd = estimate;
            let scope = scope_of(p.provider.info().name);
            let in_scope = scoped.get(&scope).copied().unwrap_or(0.0);
            match paid_checks(env, &dir, r, &p, estimate, &entries, in_scope) {
                Ok((needs, approved)) => {
                    step.needs_approval = needs;
                    step.approved = approved;
                    pending += estimate;
                    *scoped.entry(scope).or_default() += estimate;
                }
                Err(prob) => {
                    // Counted too, so the whole run's estimate is what the cap is checked
                    // against before anything is sent.
                    pending += estimate;
                    *scoped.entry(scope).or_default() += estimate;
                    if prob.code == providers::codes::SPEND_CAP {
                        within_cap = false;
                    }
                    step.needs_approval = estimate > 0.0
                        && r.from.is_some()
                        && !waived_list.contains(&p.provider.info().name.to_ascii_lowercase());
                    step.status = StepStatus::Blocked;
                    step.blocked = Some(prob);
                }
            }
        }
        if r.output != OutputKind::Model {
            let processed = match (&cached, step.status) {
                (_, StepStatus::UpToDate) => std::fs::read(dir.join(r.output_file_name())).ok(),
                (Some((raw, _)), _) => postprocess(r, raw, &dir).ok().map(|p| p.asset),
                _ => None,
            };
            images.insert(r.name.clone(), processed);
        }
        steps.push(step);
    }
    Ok(Plan {
        dir: target.dir.into(),
        total_estimate_usd: pending,
        within_cap,
        spent_usd: spent,
        cap: env.cap,
        provider_caps: env.provider_caps.clone(),
        steps,
        before_generating: lookup_order(),
    })
}

/// One asset written (or found up to date) by a run.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Built {
    pub name: String,
    pub output: OutputKind,
    /// Asset file, relative to the recipe folder.
    pub file: String,
    pub provenance: String,
    pub sha256: String,
    pub provider: String,
    pub model: String,
    /// `up_to_date` (nothing written), `cached` (rebuilt from the cache) or `called`.
    pub how: String,
    /// Spent by this step now (zero unless `called` a paid provider).
    pub cost_usd: f64,
    /// Post-processing notes worth a person's attention.
    pub notes: Vec<String>,
    /// Other files written beside the asset, relative to the recipe folder (a texture set's
    /// maps, a model's reduced collider copy).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extra_files: Vec<String>,
    /// What a scene needs to use the asset without hand-measured numbers.
    pub measured: Measured,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Blocked {
    pub name: String,
    pub problem: Problem,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RunReport {
    pub dir: String,
    pub built: Vec<Built>,
    pub blocked: Vec<Blocked>,
    /// Provider calls made (free or paid).
    pub calls: u32,
    /// Spent by this run.
    pub cost_usd: f64,
    /// Ledger total after the run.
    pub spent_usd: f64,
    /// Entities and resources `generate_run`'s `place` wrote, one entry per request.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub placed: Vec<Placed>,
}

/// What one `place` request wrote.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Placed {
    pub recipe: String,
    pub scene: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<u64>,
    /// Components set on the entity (or the resource set on the scene).
    pub set: Vec<String>,
}

/// Builds the selected recipes. Images first, then models. Cached calls are reused; with
/// `offline`, a call that is not cached refuses the step instead. Paid steps are refused
/// before anything is sent when the whole run's estimate would pass the cap, when an image is
/// not approved, or when the key or network is missing. Returns an error only when nothing was
/// built and something was refused (or a recipe is invalid).
pub fn run(target: &Target, env: &Env, offline: bool) -> Result<RunReport, Errors> {
    let dir = target.dir_path();
    let all = recipe::load_dir(&dir, target.dir)?;
    let selected = select(all, target.names, target.dir)?;
    let style = style_line(&dir, target.dir)?;
    let (base, _) = ProvidersConfig::load(target.root)?;
    let base = providers::endpoints::apply_models(base, env.var);
    let ledger = target.ledger();

    // Whole-run budget first, so a run never spends half and then stops at the cap.
    if !offline {
        let p = plan(target, env)?;
        if !p.within_cap {
            let over: Vec<_> = p
                .steps
                .iter()
                .filter_map(|s| {
                    s.blocked
                        .as_ref()
                        .filter(|b| b.code == providers::codes::SPEND_CAP)
                        .map(|b| (s, b))
                })
                .map(|(s, b)| {
                    let mut d = Diagnostic::error(
                        providers::codes::SPEND_CAP,
                        format!(
                            "{}: {} (the run's paid steps together would pass the cap, so nothing was sent)",
                            s.name, b.message
                        ),
                    );
                    if let Some(f) = &b.fix {
                        d = d.fix(f.clone());
                    }
                    d
                })
                .collect();
            return Err(Errors(over));
        }
    }

    let mut report = RunReport {
        dir: target.dir.into(),
        built: Vec::new(),
        blocked: Vec::new(),
        calls: 0,
        cost_usd: 0.0,
        spent_usd: 0.0,
        placed: Vec::new(),
    };
    let mut images: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for l in &selected {
        match build_one(
            target,
            env,
            &base,
            &ledger,
            &dir,
            l,
            &images,
            offline,
            style.as_deref(),
            &mut report,
        ) {
            Ok(Some(bytes)) => {
                images.insert(l.recipe.name.clone(), bytes);
            }
            Ok(None) => {}
            Err(prob) => report.blocked.push(Blocked {
                name: l.recipe.name.clone(),
                problem: prob,
            }),
        }
    }
    report.spent_usd = spend::total(&ledger).unwrap_or(0.0);
    if report.built.is_empty() && !report.blocked.is_empty() {
        return Err(Errors(
            report
                .blocked
                .iter()
                .map(|b| {
                    let code = leak(&b.problem.code);
                    let mut d = Diagnostic::error(code, format!("{}: {}", b.name, b.problem.message));
                    if let Some(f) = &b.problem.fix {
                        d = d.fix(f.clone());
                    }
                    d
                })
                .collect(),
        ));
    }
    Ok(report)
}

/// Maps a problem code back to its `&'static str` (every code comes from a known table).
fn leak(code: &str) -> &'static str {
    const KNOWN: &[&str] = &[
        codes::BAD_RECIPE,
        codes::NOT_FOUND,
        codes::NOT_APPROVED,
        codes::NOT_CACHED,
        codes::CACHE,
        codes::BUSY,
        codes::POSTPROCESS,
        codes::WAITS_FOR_IMAGE,
        codes::RIG_UNSUPPORTED,
        codes::CLIPS,
        providers::codes::UNKNOWN_PROVIDER,
        providers::codes::KIND_UNSUPPORTED,
        providers::codes::KEY_MISSING,
        providers::codes::NETWORK_DISABLED,
        providers::codes::SPEND_CAP,
        providers::codes::BAD_CONFIG,
        providers::codes::BAD_REQUEST,
        providers::codes::HTTP,
        providers::codes::BAD_RESPONSE,
        providers::codes::JOB_FAILED,
        providers::codes::JOB_TIMEOUT,
        providers::codes::REFUSED,
        providers::codes::LEDGER,
        providers::codes::BUSY,
        engine_core::error::codes::IO_WRITE,
        engine_core::error::codes::IO_READ,
    ];
    KNOWN
        .iter()
        .find(|k| **k == code)
        .copied()
        .unwrap_or("generate.failed")
}

#[allow(clippy::too_many_arguments)]
fn build_one(
    target: &Target,
    env: &Env,
    base: &ProvidersConfig,
    ledger: &Path,
    dir: &Path,
    l: &Loaded,
    images: &BTreeMap<String, Vec<u8>>,
    offline: bool,
    style: Option<&str>,
    report: &mut RunReport,
) -> Result<Option<Vec<u8>>, Problem> {
    let r = &l.recipe;
    let image = match &r.from {
        Some(f) => match images.get(f) {
            Some(b) => Some((format!("{f}.png"), b.as_slice())),
            None => {
                return Err(problem(
                    codes::WAITS_FOR_IMAGE,
                    format!("the reference image `{f}` was not built in this run"),
                    &format!("fix `{f}` first (see its entry in `blocked`)"),
                ));
            }
        },
        None => None,
    };
    let p = prepare(base, dir, l, image.as_ref().map(|(f, b)| (f.as_str(), *b)), style)
        .map_err(|e| Problem::from(&e))?;
    let kind = r.output.provider_kind();
    let file = r.output_file_name();
    let provenance_file = format!("{}{}", r.name, provenance::SUFFIX);

    if up_to_date(dir, l, &p.key) {
        let bytes = std::fs::read(dir.join(&file))
            .map_err(|e| problem("io.read", e.to_string(), "check the file"))?;
        let rec = provenance::read(dir, &r.name);
        let measured = rec
            .as_ref()
            .map(|p| Measured::from_report(r.output, &p.postprocess))
            .unwrap_or_default();
        let extra_files = rec
            .map(|p| p.extra_files.into_iter().map(|x| x.file).collect())
            .unwrap_or_default();
        report.built.push(Built {
            name: r.name.clone(),
            output: r.output,
            file,
            provenance: provenance_file,
            sha256: sha256_hex(&bytes),
            provider: p.provider.info().name.into(),
            model: p.model.clone(),
            how: "up_to_date".into(),
            cost_usd: 0.0,
            notes: Vec::new(),
            extra_files,
            measured,
        });
        return Ok((r.output != OutputKind::Model).then_some(bytes));
    }

    let (raw, meta, how, cost_now) =
        match cached(target.root, &p.key, kind, offline).map_err(|e| Problem::from(&e))? {
            Found::Cached(raw, meta) => (raw, meta, "cached", 0.0),
            // `_claim` is held to the end of this arm, past `cache::put`.
            Found::Missing(_claim) => {
                if offline {
                    return Err(problem(
                        codes::NOT_CACHED,
                        format!("`{}` needs a provider call and the run is offline", r.name),
                        "run without `offline` (free with `mock`; paid providers need the owner's cap)",
                    ));
                }
                let entries = spend::entries(ledger).map_err(|e| Problem::from(&e))?;
                let estimate = left_to_pay(&p, &entries);
                paid_checks(env, dir, r, &p, estimate, &entries, 0.0)?;
                let penv = providers::Env {
                    var: env.var,
                    transport: env.transport,
                    ledger,
                    cap: env.cap,
                    provider_caps: env.provider_caps,
                    max_polls: env.max_polls,
                    wait: env.wait,
                };
                let g = providers::generate(&p.config, &penv, &p.request).map_err(|e| Problem::from(&e))?;
                report.calls += 1;
                let bytes = match g.generated.output {
                    Output::Image(b) | Output::Model(b) => b,
                    Output::Text(_) => unreachable!("image and model requests return files"),
                };
                let meta = cache::Meta {
                    key: p.key.clone(),
                    provider: g.provider.into(),
                    model: g.model.clone(),
                    kind,
                    cost_usd: g.generated.cost_usd,
                    provider_verified: p.provider.info().verified,
                    sha256: sha256_hex(&bytes),
                };
                cache::put(target.root, &meta, &bytes).map_err(|e| Problem::from(&e))?;
                report.cost_usd += g.generated.cost_usd;
                let cost = g.generated.cost_usd;
                (bytes, meta, "called", cost)
            }
        };

    let Post {
        asset,
        report: post,
        extras,
    } = postprocess(r, &raw, dir).map_err(|e| Problem::from(&e))?;
    let measured = Measured::from_report(r.output, &post);
    let notes: Vec<String> = post
        .get("notes")
        .and_then(|n| serde_json::from_value(n.clone()).ok())
        .unwrap_or_default();
    let from = match (&r.from, &p.image) {
        (Some(name), Some((f, sha))) => Some(provenance::FromImage {
            name: name.clone(),
            file: f.clone(),
            sha256: sha.clone(),
            approved: approval::is_approved(dir, name, sha),
            approval_waived: !approval::is_approved(dir, name, sha)
                && approval::waived_providers(env.var).contains(&p.provider.info().name.to_ascii_lowercase()),
        }),
        _ => None,
    };
    let rec = provenance::Provenance {
        format: provenance::FORMAT.into(),
        name: r.name.clone(),
        output: r.output,
        file: file.clone(),
        sha256: sha256_hex(&asset),
        recipe: r.file_name(),
        recipe_sha256: l.sha256.clone(),
        source: provenance::Source {
            provider: meta.provider.clone(),
            model: meta.model.clone(),
            provider_verified: meta.provider_verified,
            kind,
            prompt: effective_prompt(r, style),
            size: r.output.is_image().then(|| r.size()),
            from,
            cache_key: p.key,
            raw_sha256: meta.sha256.clone(),
            cost_usd: meta.cost_usd,
        },
        postprocess: post,
        license: provenance::License {
            status: "generated".into(),
            terms: provenance::terms(&meta.provider),
        },
        pool: provenance::POOL_BLOCKED.into(),
        pool_reason: provenance::POOL_REASON.into(),
        extra_files: extras
            .iter()
            .map(|(f, b)| provenance::ExtraFile {
                file: f.clone(),
                sha256: sha256_hex(b),
            })
            .collect(),
    };
    let shown = |f: &str| format!("{}/{f}", target.dir);
    for (f, b) in &extras {
        write_file(&dir.join(f), &shown(f), b).map_err(|e| Problem::from(&e))?;
    }
    write_file(&dir.join(&file), &shown(&file), &asset).map_err(|e| Problem::from(&e))?;
    if r.output == OutputKind::Model {
        // The engine's own loader must accept the result.
        engine_assets::load_gltf(&dir.join(&file)).map_err(|e| {
            problem(
                codes::POSTPROCESS,
                format!("the engine cannot load {file}: {e}"),
                "regenerate the model or report the provider's output",
            )
        })?;
    }
    // Last: with this record the next run takes the asset as up to date.
    write_file(
        &dir.join(&provenance_file),
        &shown(&provenance_file),
        rec.to_text().as_bytes(),
    )
    .map_err(|e| Problem::from(&e))?;
    report.built.push(Built {
        name: r.name.clone(),
        output: r.output,
        file,
        provenance: provenance_file,
        sha256: rec.sha256,
        provider: meta.provider,
        model: meta.model,
        how: how.into(),
        cost_usd: cost_now,
        notes,
        extra_files: extras.into_iter().map(|(f, _)| f).collect(),
        measured,
    });
    Ok((r.output != OutputKind::Model).then_some(asset))
}

/// One recipe and the state of its output.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Listed {
    pub name: String,
    pub output: OutputKind,
    pub recipe: String,
    pub file: String,
    /// `built` (output and record match the recipe), `stale` (recipe or output changed since),
    /// or `missing`.
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// For image and texture recipes: a person approved the current image.
    pub approved: bool,
    pub pool: String,
}

/// Lists recipes with the state of their outputs. Reads files only.
pub fn list(target: &Target) -> Result<Vec<Listed>, Errors> {
    let dir = target.dir_path();
    let all = recipe::load_dir(&dir, target.dir)?;
    Ok(all
        .iter()
        .map(|l| {
            let r = &l.recipe;
            let p = provenance::read(&dir, &r.name);
            let bytes = std::fs::read(dir.join(r.output_file_name())).ok();
            let sha = bytes.as_deref().map(sha256_hex);
            let state = match (&p, &sha) {
                (Some(p), Some(s)) if &p.sha256 == s && p.recipe_sha256 == l.sha256 => "built",
                (_, Some(_)) => "stale",
                _ => "missing",
            };
            Listed {
                name: r.name.clone(),
                output: r.output,
                recipe: r.file_name(),
                file: r.output_file_name(),
                state: state.into(),
                provider: p.as_ref().map(|p| p.source.provider.clone()),
                model: p.as_ref().map(|p| p.source.model.clone()),
                approved: r.output != OutputKind::Model
                    && sha
                        .as_deref()
                        .is_some_and(|s| approval::is_approved(&dir, &r.name, s)),
                sha256: sha,
                from: r.from.clone(),
                pool: provenance::POOL_BLOCKED.into(),
            }
        })
        .collect())
}

/// Writes a recipe file (validated, canonical). Refuses to replace an existing recipe unless
/// `replace` is set.
pub fn write_recipe(target: &Target, recipe: &Recipe, replace: bool) -> Result<String, Errors> {
    let shown = format!("{}/{}", target.dir, recipe.file_name());
    recipe.validate(&shown)?;
    let path = target.dir_path().join(recipe.file_name());
    if path.exists() && !replace {
        return Err(
            Diagnostic::error(codes::BAD_RECIPE, format!("{shown} already exists"))
                .file(&shown)
                .fix("pass `replace: true` to overwrite it (the old output then shows as stale)")
                .into(),
        );
    }
    if let Some(from) = &recipe.from {
        let others = recipe::load_dir(&target.dir_path(), target.dir)?;
        match others.iter().find(|l| &l.recipe.name == from) {
            Some(l) if l.recipe.output != OutputKind::Model => {}
            found => {
                let why = if found.is_some() {
                    "is a model recipe"
                } else {
                    "does not exist"
                };
                return Err(Diagnostic::error(
                    codes::BAD_RECIPE,
                    format!("`from` names `{from}`, which {why} in {}", target.dir),
                )
                .file(&shown)
                .fix("write the image or texture recipe first, then the model")
                .into());
            }
        }
    }
    write_file(&path, &shown, recipe.to_text().as_bytes())?;
    Ok(shown)
}

/// For `sproutyard generate approve`: the image file and its SHA-256, when the recipe is an
/// image or texture recipe whose output exists.
pub fn approvable(target: &Target, name: &str) -> Result<(PathBuf, String, String), Errors> {
    let dir = target.dir_path();
    let all = recipe::load_dir(&dir, target.dir)?;
    let l = all.iter().find(|l| l.recipe.name == name).ok_or_else(|| {
        Errors::from(Diagnostic::error(
            codes::NOT_FOUND,
            format!("no recipe `{name}` in {}", target.dir),
        ))
    })?;
    if l.recipe.output == OutputKind::Model {
        return Err(Diagnostic::error(
            codes::BAD_RECIPE,
            format!("`{name}` is a model; only images are approved"),
        )
        .fix("approve the image recipe the model names in `from`")
        .into());
    }
    let file = l.recipe.output_file_name();
    let path = dir.join(&file);
    let bytes = std::fs::read(&path).map_err(|_| {
        Errors::from(
            Diagnostic::error(
                codes::NOT_FOUND,
                format!("{}/{file} does not exist yet", target.dir),
            )
            .fix("generate it first (`sproutyard generate run <name>`)"),
        )
    })?;
    Ok((path, file, sha256_hex(&bytes)))
}

/// One image waiting for a person's approval (see [`pending_approvals`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingApproval {
    /// Recipe folder, relative to the project root, with `/` separators.
    pub dir: String,
    pub name: String,
    pub file: String,
    pub sha256: String,
}

/// Every reference image under `root` that a model recipe names in `from`, that exists, and
/// that no approval covers yet: what `sproutyard generate approve --all` shows a person.
/// Walks at most six folders deep and skips `target`, `.git`, `.sproutyard` and
/// `node_modules`. Sorted by folder, then name.
pub fn pending_approvals(root: &Path) -> Result<Vec<PendingApproval>, Errors> {
    fn walk(base: &Path, rel: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(base.join(rel)) else {
            return;
        };
        let mut has_recipe = false;
        let mut subdirs = Vec::new();
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    if !matches!(name.as_str(), "target" | ".git" | ".sproutyard" | "node_modules") {
                        subdirs.push(rel.join(&name));
                    }
                }
                Ok(t) if t.is_file() && name.ends_with(".recipe.json") => has_recipe = true,
                _ => {}
            }
        }
        if has_recipe {
            out.push(rel.to_path_buf());
        }
        if depth < 6 {
            subdirs.sort();
            for d in subdirs {
                walk(base, &d, depth + 1, out);
            }
        }
    }
    let mut dirs = Vec::new();
    walk(root, Path::new(""), 0, &mut dirs);
    let mut out = Vec::new();
    for rel in dirs {
        let shown = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let all = recipe::load_dir(&root.join(&rel), &shown)?;
        let mut refs: Vec<&str> = all
            .iter()
            .filter(|l| l.recipe.output == OutputKind::Model)
            .filter_map(|l| l.recipe.from.as_deref())
            .collect();
        refs.sort();
        refs.dedup();
        let target = Target {
            root,
            dir: &shown,
            names: &[],
        };
        for name in refs {
            let Ok((_, file, sha)) = approvable(&target, name) else {
                continue;
            };
            if !approval::is_approved(&root.join(&rel), name, &sha) {
                out.push(PendingApproval {
                    dir: shown.clone(),
                    name: name.to_string(),
                    file,
                    sha256: sha,
                });
            }
        }
    }
    Ok(out)
}

//! Generation tests with no network and no real keys. Paid providers are driven through a
//! scripted transport answering with the sample answers in `tests/recorded/`; the PNG and GLB
//! bodies come from the mock provider. Proves: recipes rebuild byte-identically from the cache
//! and from scratch; the same request is never paid twice; a zero cap, a missing approval or
//! a run over budget refuses before anything is sent; post-processing gives engine-ready files.

use engine_core::Errors;
use engine_generate::recipe::{ModelOptions, OutputKind, Recipe, TextureOptions};
use engine_generate::{self as generate, Env, StepStatus, Target, approval, codes, provenance};
use engine_providers::ProviderCaps;
use engine_providers::http::{HttpRequest, HttpResponse, SendError, Transport};
use engine_providers::{
    self as providers, CapSource, Choice, ImageRequest, ModelRequest, NoNetwork, Output, ProvidersConfig,
    Request, SpendCap, spend,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FAKE_KEY: &str = "test-key-not-real-0123456789";
const DIR: &str = "assets/generated";
static PCAPS: std::sync::LazyLock<ProviderCaps> = std::sync::LazyLock::new(ProviderCaps::default);

fn temp_project(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-gen-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Answers requests from a script, in order, and records what was sent.
struct Scripted {
    answers: RefCell<Vec<HttpResponse>>,
    sent: RefCell<Vec<HttpRequest>>,
}

impl Scripted {
    fn new(answers: Vec<HttpResponse>) -> Self {
        Self {
            answers: RefCell::new(answers.into_iter().rev().collect()),
            sent: RefCell::new(Vec::new()),
        }
    }
    fn sent(&self) -> Vec<HttpRequest> {
        self.sent.borrow().clone()
    }
    fn left(&self) -> usize {
        self.answers.borrow().len()
    }
}

impl Transport for Scripted {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, SendError> {
        self.sent.borrow_mut().push(request.clone());
        self.answers
            .borrow_mut()
            .pop()
            .ok_or_else(|| SendError::from("script exhausted".to_string()))
    }
}

fn recorded(name: &str) -> HttpResponse {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/recorded")
        .join(name);
    HttpResponse {
        status: 200,
        body: std::fs::read(path).unwrap(),
    }
}

fn bytes(body: Vec<u8>) -> HttpResponse {
    HttpResponse { status: 200, body }
}

fn mock_bytes(request: Request) -> Vec<u8> {
    let cfg = ProvidersConfig::new();
    let dir = temp_project("mockbytes");
    let env = providers::Env {
        var: &|_| None,
        transport: &NoNetwork,
        ledger: &dir.join("l.jsonl"),
        cap: SpendCap::ZERO,
        provider_caps: &PCAPS,
        max_polls: 1,
        wait: &|_| {},
    };
    match providers::generate(&cfg, &env, &request)
        .unwrap()
        .generated
        .output
    {
        Output::Image(b) | Output::Model(b) => b,
        Output::Text(_) => unreachable!(),
    }
}

fn mock_png(w: u32, h: u32) -> Vec<u8> {
    mock_bytes(Request::Image(ImageRequest {
        prompt: "sample download".into(),
        width: w,
        height: h,
    }))
}

fn mock_glb() -> Vec<u8> {
    mock_bytes(Request::Model(ModelRequest {
        prompt: Some("sample download".into()),
        ..Default::default()
    }))
}

fn cap(usd: f64) -> SpendCap {
    SpendCap {
        usd,
        source: CapSource::Environment,
    }
}

fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |k| map.get(k).cloned()
}

fn keys() -> impl Fn(&str) -> Option<String> {
    vars(&[("DASHSCOPE_API_KEY", FAKE_KEY), ("TRIPO_API_KEY", FAKE_KEY)])
}

fn env<'a>(var: &'a dyn Fn(&str) -> Option<String>, t: &'a dyn Transport, cap: SpendCap) -> Env<'a> {
    Env {
        var,
        transport: t,
        cap,
        provider_caps: &PCAPS,
        max_polls: 5,
        wait: &|_| {},
    }
}

fn recipe(name: &str, output: OutputKind) -> Recipe {
    Recipe {
        format: generate::recipe::FORMAT.into(),
        name: name.into(),
        output,
        prompt: None,
        size: None,
        texture: None,
        from: None,
        model: None,
        provider: None,
        notes: None,
        style: true,
    }
}

fn image_recipe(name: &str, prompt: &str, size: [u32; 2]) -> Recipe {
    Recipe {
        prompt: Some(prompt.into()),
        size: Some(size),
        ..recipe(name, OutputKind::Image)
    }
}

fn pin(provider: &str) -> Option<Choice> {
    Some(Choice {
        provider: provider.into(),
        model: None,
    })
}

fn target<'a>(root: &'a Path, names: &'a [String]) -> Target<'a> {
    Target {
        root,
        dir: DIR,
        names,
    }
}

fn write(root: &Path, r: &Recipe) {
    generate::write_recipe(&target(root, &[]), r, true).unwrap();
}

fn read(root: &Path, file: &str) -> Vec<u8> {
    std::fs::read(root.join(DIR).join(file)).unwrap()
}

fn code(e: &Errors) -> &'static str {
    e.0[0].code
}

/// The three acceptance assets: a reference image, a tileable texture, a model from the image.
fn three_recipes(root: &Path) {
    write(
        root,
        &image_recipe("crate_ref", "a wooden crate, plain background", [256, 256]),
    );
    write(
        root,
        &Recipe {
            prompt: Some("red brick wall".into()),
            size: Some([300, 200]),
            texture: Some(TextureOptions {
                resize: None,
                tileable: true,
                remove_background: false,
            }),
            ..recipe("bricks", OutputKind::Texture)
        },
    );
    write(
        root,
        &Recipe {
            from: Some("crate_ref".into()),
            model: Some(ModelOptions {
                height_m: Some(1.0),
                max_triangles: Some(10),
                max_texture_px: None,
                ..ModelOptions::default()
            }),
            ..recipe("crate", OutputKind::Model)
        },
    );
}

#[test]
fn three_assets_rebuild_identically_from_recipes() {
    let root = temp_project("three");
    three_recipes(&root);
    let none = vars(&[]);
    let e = env(&none, &NoNetwork, SpendCap::ZERO);
    let first = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert_eq!(first.calls, 3);
    assert!(first.blocked.is_empty(), "{:?}", first.blocked);
    let names: Vec<&str> = first.built.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(
        names,
        ["bricks", "crate_ref", "crate"],
        "images first, then models"
    );
    let files = [
        "bricks.png",
        "bricks.provenance.json",
        "crate_ref.png",
        "crate_ref.provenance.json",
        "crate.glb",
        "crate.provenance.json",
    ];
    let snapshot: Vec<Vec<u8>> = files.iter().map(|f| read(&root, f)).collect();

    // Every asset has its license and source recorded, and is blocked from the pool.
    for name in ["bricks", "crate_ref", "crate"] {
        let p = provenance::read(&root.join(DIR), name).unwrap();
        assert_eq!(p.license.status, "generated");
        assert_eq!(p.pool, "blocked");
        assert_eq!(p.source.provider, "mock");
        assert_eq!(p.recipe, format!("{name}.recipe.json"));
    }
    let crate_rec = provenance::read(&root.join(DIR), "crate").unwrap();
    let from = crate_rec.source.from.unwrap();
    assert_eq!(from.file, "crate_ref.png");
    assert_eq!(from.sha256, generate::sha256_hex(&read(&root, "crate_ref.png")));
    assert!(!from.approved, "mock is free, so no approval was needed");
    let notes = crate_rec.postprocess["notes"].to_string();
    assert!(
        notes.contains("decimated from 12 to") || notes.contains("over the budget of 10"),
        "triangle budget is applied and reported: {notes}"
    );

    // A second run does nothing.
    let again = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert_eq!(again.calls, 0);
    assert!(again.built.iter().all(|b| b.how == "up_to_date"));

    // Outputs deleted: rebuilt offline from the cache, byte for byte.
    for f in &files {
        std::fs::remove_file(root.join(DIR).join(f)).unwrap();
    }
    let offline = generate::run(&target(&root, &[]), &e, true).unwrap();
    assert_eq!(offline.calls, 0);
    assert!(offline.built.iter().all(|b| b.how == "cached"));
    assert_eq!(files.iter().map(|f| read(&root, f)).collect::<Vec<_>>(), snapshot);

    // Cache and outputs deleted: the mock regenerates the same bytes.
    std::fs::remove_dir_all(root.join(".sproutyard")).unwrap();
    for f in &files {
        std::fs::remove_file(root.join(DIR).join(f)).unwrap();
    }
    let fresh = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert_eq!(fresh.calls, 3);
    assert_eq!(files.iter().map(|f| read(&root, f)).collect::<Vec<_>>(), snapshot);

    // Offline with an empty cache refuses instead of calling.
    std::fs::remove_dir_all(root.join(".sproutyard")).unwrap();
    std::fs::remove_file(root.join(DIR).join("bricks.png")).unwrap();
    let err = generate::run(&target(&root, &["bricks".into()]), &e, true).unwrap_err();
    assert_eq!(code(&err), codes::NOT_CACHED);
}

#[test]
fn engine_formats_textures_are_powers_of_two_and_models_stand_on_the_ground() {
    let root = temp_project("formats");
    three_recipes(&root);
    let none = vars(&[]);
    generate::run(
        &target(&root, &[]),
        &env(&none, &NoNetwork, SpendCap::ZERO),
        false,
    )
    .unwrap();
    let tex = engine_assets::decode_png(&read(&root, "bricks.png")).unwrap();
    assert_eq!((tex.width, tex.height), (256, 128));
    let model = engine_assets::load_gltf(&root.join(DIR).join("crate.glb")).unwrap();
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for part in &model.parts {
        for p in &part.mesh.positions {
            let w = part.transform.transform_point3((*p).into());
            for i in 0..3 {
                lo[i] = lo[i].min(w[i]);
                hi[i] = hi[i].max(w[i]);
            }
        }
    }
    assert!(lo[1].abs() < 1e-5, "grounded: lowest point {}", lo[1]);
    assert!((hi[1] - 1.0).abs() < 1e-5, "scaled to 1 m: top {}", hi[1]);
    assert!(
        (lo[0] + hi[0]).abs() < 1e-5 && (lo[2] + hi[2]).abs() < 1e-5,
        "centered"
    );
}

#[test]
fn zero_cap_refuses_before_anything_is_sent() {
    let root = temp_project("zerocap");
    write(
        &root,
        &Recipe {
            provider: pin("qwen"),
            ..image_recipe("sky", "blue sky", [512, 512])
        },
    );
    let t = Scripted::new(vec![]);
    let k = keys();
    let e = env(&k, &t, SpendCap::ZERO);
    let plan = generate::plan(&target(&root, &[]), &e).unwrap();
    assert_eq!(plan.steps[0].status, StepStatus::Blocked);
    assert_eq!(
        plan.steps[0].blocked.as_ref().unwrap().code,
        providers::codes::SPEND_CAP
    );
    assert!(
        plan.steps[0]
            .blocked
            .as_ref()
            .unwrap()
            .fix
            .as_ref()
            .unwrap()
            .contains("SPROUTYARD_SPEND_CAP_USD")
    );
    let err = generate::run(&target(&root, &[]), &e, false).unwrap_err();
    assert_eq!(code(&err), providers::codes::SPEND_CAP);
    assert!(t.sent().is_empty());
    assert!(!root.join(spend::LEDGER_PATH).exists());
    assert!(!root.join(DIR).join("sky.png").exists());
    // Even with no key, the cap is the reason given first.
    let none = vars(&[]);
    let err = generate::run(&target(&root, &[]), &env(&none, &t, SpendCap::ZERO), false).unwrap_err();
    assert_eq!(code(&err), providers::codes::SPEND_CAP);
}

#[test]
fn a_paid_image_is_paid_once_and_then_comes_from_the_cache() {
    let root = temp_project("paidonce");
    write(
        &root,
        &Recipe {
            provider: pin("qwen"),
            texture: Some(TextureOptions {
                resize: Some([64, 64]),
                tileable: false,
                remove_background: false,
            }),
            prompt: Some("mossy stone".into()),
            size: Some([128, 128]),
            ..recipe("stone", OutputKind::Texture)
        },
    );
    let t = Scripted::new(vec![
        recorded("qwen_submit.json"),
        recorded("qwen_status_running.json"),
        recorded("qwen_status_succeeded.json"),
        bytes(mock_png(128, 128)),
    ]);
    let k = keys();
    let e = env(&k, &t, cap(1.0));
    let plan = generate::plan(&target(&root, &[]), &e).unwrap();
    assert_eq!(plan.steps[0].status, StepStatus::Call);
    assert_eq!(plan.total_estimate_usd, providers::qwen::PRICE_PER_IMAGE);
    assert!(plan.within_cap);

    let r = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert_eq!((r.calls, r.built[0].how.as_str()), (1, "called"));
    assert_eq!(t.left(), 0);
    let sent = t.sent();
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[0].body_json().unwrap()["input"]["prompt"], "mossy stone");
    assert!(
        !format!("{:?}", sent).contains(FAKE_KEY),
        "keys never show in debug output"
    );
    let ledger = spend::entries(&root.join(spend::LEDGER_PATH)).unwrap();
    assert_eq!(ledger.len(), 1);
    let rec = provenance::read(&root.join(DIR), "stone").unwrap();
    assert_eq!(rec.source.provider, "qwen");
    assert!(!rec.source.provider_verified);
    assert!(rec.license.terms.contains("terms of service"));
    assert_eq!(
        engine_assets::decode_png(&read(&root, "stone.png"))
            .unwrap()
            .width,
        64
    );

    // Same request again: nothing sent, nothing spent.
    let again = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert_eq!((again.calls, again.cost_usd), (0, 0.0));
    // Output lost and a post-processing change: rebuilt from the cache, still not paid.
    write(
        &root,
        &Recipe {
            provider: pin("qwen"),
            texture: Some(TextureOptions {
                resize: Some([32, 32]),
                tileable: true,
                remove_background: false,
            }),
            prompt: Some("mossy stone".into()),
            size: Some([128, 128]),
            ..recipe("stone", OutputKind::Texture)
        },
    );
    let rebuilt = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert_eq!(rebuilt.built[0].how, "cached");
    assert_eq!(t.sent().len(), 4);
    assert_eq!(spend::entries(&root.join(spend::LEDGER_PATH)).unwrap().len(), 1);
    assert_eq!(
        engine_assets::decode_png(&read(&root, "stone.png"))
            .unwrap()
            .width,
        32
    );
    // Switching providers.json does not invalidate the built asset either.
    let mut cfg = ProvidersConfig::new();
    cfg.set(providers::Kind::Image, Choice::mock());
    std::fs::write(ProvidersConfig::path(&root), cfg.to_text()).unwrap();
    assert_eq!(generate::run(&target(&root, &[]), &e, false).unwrap().calls, 0);
}

#[test]
fn a_paid_model_needs_a_person_to_approve_its_image() {
    let root = temp_project("approval");
    write(
        &root,
        &image_recipe("hero_ref", "a small robot, front view", [128, 128]),
    );
    write(
        &root,
        &Recipe {
            from: Some("hero_ref".into()),
            provider: pin("tripo"),
            ..recipe("hero", OutputKind::Model)
        },
    );
    let k = keys();
    // First run: the free image is built; the paid model is refused, nothing is sent.
    let t = Scripted::new(vec![]);
    let e = env(&k, &t, cap(5.0));
    let plan = generate::plan(&target(&root, &[]), &e).unwrap();
    let hero = plan.steps.iter().find(|s| s.name == "hero").unwrap();
    assert_eq!(hero.status, StepStatus::WaitsForImage);
    assert!(hero.needs_approval);
    let r = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert_eq!(r.built.len(), 1);
    assert_eq!(r.blocked[0].name, "hero");
    assert_eq!(r.blocked[0].problem.code, codes::NOT_APPROVED);
    assert!(t.sent().is_empty());

    // Tools cannot approve: the approval file name is refused by every writer, and the
    // approval call itself needs a person.
    let dir = root.join(DIR);
    let err = generate::write_file(&dir.join("hero_ref.approval.json"), "x", b"{}").unwrap_err();
    assert_eq!(code(&err), codes::APPROVAL_WRITE_REFUSED);
    let (_, file, sha) = generate::approvable(&target(&root, &[]), "hero_ref").unwrap();
    let err = approval::approve_by_person(&dir, "hero_ref", &file, &sha, false).unwrap_err();
    assert_eq!(code(&err), codes::APPROVAL_NEEDS_PERSON);

    // A person approves (as `sproutyard generate approve` does after typing the name).
    approval::approve_by_person(&dir, "hero_ref", &file, &sha, true).unwrap();
    let ref_png = read(&root, "hero_ref.png");
    let t = Scripted::new(vec![
        recorded("tripo_upload.json"),
        recorded("tripo_submit.json"),
        recorded("tripo_status_running.json"),
        recorded("tripo_status_success.json"),
        bytes(mock_glb()),
    ]);
    let e = env(&k, &t, cap(5.0));
    let r = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert!(r.blocked.is_empty(), "{:?}", r.blocked);
    let sent = t.sent();
    assert!(sent[0].url.ends_with("/v2/openapi/upload"));
    let body = sent[0].body.as_ref().unwrap();
    assert!(
        body.windows(ref_png.len()).any(|w| w == ref_png.as_slice()),
        "the approved image is what gets uploaded"
    );
    let submit = sent[1].body_json().unwrap();
    assert_eq!(submit["type"], "image_to_model");
    assert_eq!(submit["file"]["file_token"], "tripo-image-token-0001");
    let rec = provenance::read(&dir, "hero").unwrap();
    assert!(rec.source.from.as_ref().unwrap().approved);
    assert_eq!(rec.source.cost_usd, providers::tripo::PRICE_PER_MODEL);

    // The image changes: its approval no longer applies, and the model is refused again.
    write(
        &root,
        &image_recipe("hero_ref", "a tall robot, front view", [128, 128]),
    );
    let t = Scripted::new(vec![]);
    let r = generate::run(&target(&root, &[]), &env(&k, &t, cap(5.0)), false).unwrap();
    assert_eq!(r.blocked[0].problem.code, codes::NOT_APPROVED);
    assert!(t.sent().is_empty());
}

#[test]
fn an_owner_can_waive_reference_approval_in_their_personal_config() {
    let root = temp_project("waive");
    write(
        &root,
        &image_recipe("hero_ref", "a small robot, front view", [128, 128]),
    );
    write(
        &root,
        &Recipe {
            from: Some("hero_ref".into()),
            provider: pin("tripo"),
            ..recipe("hero", OutputKind::Model)
        },
    );
    let home = root.join("home");
    std::fs::create_dir_all(home.join("sproutyard")).unwrap();
    let home_s = home.to_string_lossy().to_string();
    let base = vars(&[
        ("DASHSCOPE_API_KEY", FAKE_KEY),
        ("TRIPO_API_KEY", FAKE_KEY),
        ("APPDATA", &home_s),
        ("XDG_CONFIG_HOME", &home_s),
    ]);
    let set = |list: &str| {
        std::fs::write(
            home.join("sproutyard").join("config.json"),
            format!("{{\"waive_reference_approval\": {list}}}"),
        )
        .unwrap()
    };
    // Another provider listed: still refused.
    set(r#"["qwen"]"#);
    let t = Scripted::new(vec![]);
    let r = generate::run(&target(&root, &[]), &env(&base, &t, cap(5.0)), false).unwrap();
    assert_eq!(r.blocked[0].problem.code, codes::NOT_APPROVED);
    assert!(t.sent().is_empty());

    // The model's provider listed (any case): no approval needed, and provenance says so.
    set(r#"["qwen", " Tripo "]"#);
    let plan = generate::plan(&target(&root, &[]), &env(&base, &Scripted::new(vec![]), cap(5.0))).unwrap();
    let hero = plan.steps.iter().find(|s| s.name == "hero").unwrap();
    assert!(!hero.needs_approval);
    assert!(hero.blocked.is_none());
    let t = Scripted::new(vec![
        recorded("tripo_upload.json"),
        recorded("tripo_submit.json"),
        recorded("tripo_status_running.json"),
        recorded("tripo_status_success.json"),
        bytes(mock_glb()),
    ]);
    let r = generate::run(&target(&root, &[]), &env(&base, &t, cap(5.0)), false).unwrap();
    assert!(r.blocked.is_empty(), "{:?}", r.blocked);
    let from = provenance::read(&root.join(DIR), "hero")
        .unwrap()
        .source
        .from
        .unwrap();
    assert!(!from.approved);
    assert!(from.approval_waived);

    // An environment variable cannot set it.
    set("[]");
    let with_env = |k: &str| match k {
        "SPROUTYARD_WAIVE_REFERENCE_APPROVAL" | "waive_reference_approval" => Some("tripo".to_string()),
        other => base(other),
    };
    assert!(approval::waived_providers(&with_env).is_empty());
}

#[test]
fn a_run_over_budget_is_refused_up_front() {
    let root = temp_project("budget");
    for name in ["a", "b"] {
        write(
            &root,
            &Recipe {
                provider: pin("qwen"),
                ..image_recipe(name, &format!("tile {name}"), [64, 64])
            },
        );
    }
    let t = Scripted::new(vec![]);
    let k = keys();
    // One image fits under the cap, two do not: nothing is sent at all.
    let e = env(&k, &t, cap(providers::qwen::PRICE_PER_IMAGE * 1.5));
    let plan = generate::plan(&target(&root, &[]), &e).unwrap();
    assert_eq!(plan.steps[1].status, StepStatus::Blocked);
    let err = generate::run(&target(&root, &[]), &e, false).unwrap_err();
    assert_eq!(code(&err), providers::codes::SPEND_CAP);
    assert!(t.sent().is_empty());
}

#[test]
fn unusable_provider_output_is_refused_and_not_written() {
    let root = temp_project("badglb");
    write(
        &root,
        &Recipe {
            prompt: Some("a barrel".into()),
            provider: pin("tripo"),
            ..recipe("barrel", OutputKind::Model)
        },
    );
    let mut fake = b"glTF".to_vec();
    fake.extend_from_slice(&[2, 0, 0, 0, 12, 0, 0, 0]);
    let t = Scripted::new(vec![
        recorded("tripo_submit.json"),
        recorded("tripo_status_success.json"),
        bytes(fake),
    ]);
    let k = keys();
    let err = generate::run(&target(&root, &[]), &env(&k, &t, cap(1.0)), false).unwrap_err();
    assert_eq!(code(&err), codes::POSTPROCESS);
    assert!(!root.join(DIR).join("barrel.glb").exists());
    // It was paid for, so it is cached and recorded in the ledger: a retry does not pay again.
    assert_eq!(spend::entries(&root.join(spend::LEDGER_PATH)).unwrap().len(), 1);
    let t2 = Scripted::new(vec![]);
    let err = generate::run(&target(&root, &[]), &env(&k, &t2, cap(1.0)), false).unwrap_err();
    assert_eq!(code(&err), codes::POSTPROCESS);
    assert!(t2.sent().is_empty());
}

#[test]
fn bad_recipes_are_refused() {
    let root = temp_project("bad");
    let t = target(&root, &[]);
    let bad = |r: Recipe| generate::write_recipe(&t, &r, true).unwrap_err();
    assert_eq!(
        code(&bad(recipe("x", OutputKind::Image))),
        codes::BAD_RECIPE,
        "no prompt"
    );
    assert_eq!(
        code(&bad(image_recipe("Bad Name", "p", [64, 64]))),
        codes::BAD_RECIPE
    );
    assert_eq!(code(&bad(image_recipe("x", "p", [8, 64]))), codes::BAD_RECIPE);
    assert_eq!(
        code(&bad(Recipe {
            texture: Some(TextureOptions {
                resize: Some([100, 64]),
                tileable: false,
                remove_background: false,
            }),
            ..Recipe {
                output: OutputKind::Texture,
                ..image_recipe("x", "p", [64, 64])
            }
        })),
        codes::BAD_RECIPE
    );
    assert_eq!(
        code(&bad(Recipe {
            provider: pin("tripo"),
            ..image_recipe("x", "p", [64, 64])
        })),
        codes::BAD_RECIPE,
        "tripo does not make images"
    );
    assert_eq!(
        code(&bad(Recipe {
            from: Some("nothing".into()),
            ..recipe("m", OutputKind::Model)
        })),
        codes::BAD_RECIPE,
        "from names a missing recipe"
    );
    // Hand-written files: unknown fields and a name that does not match the file.
    let dir = root.join(DIR);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("k.recipe.json"),
        r#"{"name": "k", "output": "image", "prompt": "p", "api_key": "x"}"#,
    )
    .unwrap();
    let err = generate::list(&t).unwrap_err();
    assert_eq!(code(&err), codes::BAD_RECIPE);
    assert!(err.0[0].line.is_some());
    std::fs::write(
        dir.join("k.recipe.json"),
        r#"{"name": "other", "output": "image", "prompt": "p"}"#,
    )
    .unwrap();
    assert_eq!(code(&generate::list(&t).unwrap_err()), codes::BAD_RECIPE);
    // Existing recipes are not replaced by accident.
    std::fs::remove_file(dir.join("k.recipe.json")).unwrap();
    generate::write_recipe(&t, &image_recipe("k", "p", [64, 64]), false).unwrap();
    assert_eq!(
        code(&generate::write_recipe(&t, &image_recipe("k", "q", [64, 64]), false).unwrap_err()),
        codes::BAD_RECIPE
    );
    // Unknown recipe names in a run.
    let none = vars(&[]);
    let names = ["nope".to_string()];
    let err = generate::run(
        &target(&root, &names),
        &env(&none, &NoNetwork, SpendCap::ZERO),
        false,
    )
    .unwrap_err();
    assert_eq!(code(&err), codes::NOT_FOUND);
}

#[test]
fn generated_assets_and_their_copies_are_blocked_from_the_pool() {
    let root = temp_project("pool");
    write(&root, &image_recipe("leaf", "a leaf", [64, 64]));
    let none = vars(&[]);
    generate::run(
        &target(&root, &[]),
        &env(&none, &NoNetwork, SpendCap::ZERO),
        false,
    )
    .unwrap();
    let dir = root.join(DIR);
    let asset = dir.join("leaf.png");
    let s = provenance::pool_status(&asset, &[]);
    assert!(s.generated && !s.admissible);
    let copy = root.join("elsewhere.png");
    std::fs::copy(&asset, &copy).unwrap();
    assert!(
        provenance::pool_status(&copy, &[]).admissible,
        "unknown without the folder"
    );
    assert!(!provenance::pool_status(&copy, &[dir.as_path()]).admissible);
    let other = root.join("other.png");
    std::fs::write(&other, mock_png(16, 16)).unwrap();
    assert!(provenance::pool_status(&other, &[dir.as_path()]).admissible);
    let listed = generate::list(&target(&root, &[])).unwrap();
    assert_eq!(listed[0].state, "built");
    assert_eq!(listed[0].pool, "blocked");
}

#[test]
fn per_provider_caps_unlimited_images_and_a_capped_model_provider() {
    let root = temp_project("pcaps");
    write(
        &root,
        &Recipe {
            provider: pin("qwen"),
            ..image_recipe("ref", "a beacon", [64, 64])
        },
    );
    let mut caps = ProviderCaps::default();
    caps.0.insert(
        "qwen".into(),
        providers::ProviderCap {
            limit: providers::Limit::Unlimited,
            source: CapSource::UserConfig,
        },
    );
    caps.0.insert(
        "tripo".into(),
        providers::ProviderCap {
            limit: providers::Limit::Usd(0.0),
            source: CapSource::UserConfig,
        },
    );
    let t = Scripted::new(vec![
        recorded("qwen_submit.json"),
        recorded("qwen_status_succeeded.json"),
        bytes(mock_png(64, 64)),
    ]);
    let k = keys();
    let e = Env {
        var: &k,
        transport: &t,
        cap: SpendCap::ZERO,
        provider_caps: &caps,
        max_polls: 5,
        wait: &|_| {},
    };
    // Qwen is unlimited: allowed with a zero total cap.
    let r = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert_eq!(r.calls, 1);
    // Tripo has its own cap of zero: a model is refused by that cap, after approval.
    write(
        &root,
        &Recipe {
            from: Some("ref".into()),
            provider: pin("tripo"),
            ..recipe("beacon", OutputKind::Model)
        },
    );
    let dir = root.join(DIR);
    let (_, file, sha) = generate::approvable(&target(&root, &[]), "ref").unwrap();
    approval::approve_by_person(&dir, "ref", &file, &sha, true).unwrap();
    let t2 = Scripted::new(vec![]);
    let e2 = Env { transport: &t2, ..e };
    let err = generate::run(&target(&root, &[]), &e2, false).unwrap_err();
    assert_eq!(code(&err), providers::codes::SPEND_CAP);
    assert!(err.0[0].message.contains("tripo"));
    assert!(t2.sent().is_empty());
}

// AST-9 (decisions 0554, 0555): measuring for placement and the new recipe kinds.

fn mock_model(model: &str) -> Option<Choice> {
    Some(Choice {
        provider: "mock".into(),
        model: Some(model.into()),
    })
}

#[test]
fn a_sprite_reports_the_box_of_its_visible_pixels() {
    let root = temp_project("sprite_bounds");
    write(
        &root,
        &Recipe {
            prompt: Some("a beetle, side view, plain background".into()),
            size: Some([128, 128]),
            texture: Some(TextureOptions {
                resize: None,
                tileable: false,
                remove_background: true,
            }),
            provider: mock_model("mock-sprite"),
            ..recipe("beetle", OutputKind::Texture)
        },
    );
    let none = vars(&[]);
    let r = generate::run(
        &target(&root, &[]),
        &env(&none, &NoNetwork, SpendCap::ZERO),
        false,
    )
    .unwrap();
    let b = &r.built[0];
    let [x, y, w, h] = b
        .measured
        .opaque_bounds
        .expect("a sprite with padding has a visible box");
    assert_eq!(b.measured.image_size, Some([128, 128]));
    // The mock pads every side by 6 to 25 percent.
    for v in [x, y, 128 - x - w, 128 - y - h] {
        assert!((7..=33).contains(&v), "padding {v} of {:?}", [x, y, w, h]);
    }
    // Check against the pixels: everything outside the box is see-through.
    let img = engine_assets::decode_png(&read(&root, "beetle.png")).unwrap();
    for (i, p) in img.rgba.as_chunks::<4>().0.iter().enumerate() {
        let (px, py) = (i as u32 % 128, i as u32 / 128);
        let inside = (x..x + w).contains(&px) && (y..y + h).contains(&py);
        if !inside {
            assert!(
                p[3] < generate::texture::VISIBLE_ALPHA,
                "pixel {px},{py} outside the box is visible"
            );
        }
    }
    // The second run reads the same numbers back from the record.
    let again = generate::run(
        &target(&root, &[]),
        &env(&none, &NoNetwork, SpendCap::ZERO),
        false,
    )
    .unwrap();
    assert_eq!(again.built[0].how, "up_to_date");
    assert_eq!(again.built[0].measured, b.measured);
}

#[test]
fn a_model_is_grounded_turned_to_face_forward_and_measured() {
    let root = temp_project("figure");
    write(
        &root,
        &Recipe {
            prompt: Some("a small robot".into()),
            provider: mock_model("mock-figure"),
            model: Some(ModelOptions {
                facing: Some(generate::recipe::Facing::PosX),
                collider: Some(generate::recipe::ColliderKind::Box),
                ..ModelOptions::default()
            }),
            ..recipe("robot", OutputKind::Model)
        },
    );
    let none = vars(&[]);
    let r = generate::run(
        &target(&root, &[]),
        &env(&none, &NoNetwork, SpendCap::ZERO),
        false,
    )
    .unwrap();
    let m = &r.built[0].measured;
    assert_eq!(m.facing, Some(generate::recipe::Facing::NegZ));
    let size = m.size.unwrap();
    // Loaded by the engine: lowest point on the ground, centered, the nose toward -Z.
    let model = engine_assets::load_gltf(&root.join(DIR).join("robot.glb")).unwrap();
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    let mut nose_z = f32::INFINITY;
    for part in &model.parts {
        for v in &part.mesh.positions {
            let p = part.transform.transform_point3(glam::Vec3::from(*v));
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
            nose_z = nose_z.min(p.z);
        }
    }
    assert!(lo[1].abs() < 1e-4, "lowest point {}", lo[1]);
    assert!((lo[0] + hi[0]).abs() < 1e-4 && (lo[2] + hi[2]).abs() < 1e-4);
    for i in 0..3 {
        assert!(((hi[i] - lo[i]) as f64 - size[i]).abs() < 1e-4, "axis {i}");
    }
    // The nose sticks out in front: the body is narrower along x than the model is deep.
    assert!(
        size[2] > size[0],
        "the nose made the model longer along z: {size:?}"
    );
    assert!(nose_z < -0.0, "front toward -Z");
    // Ground contact is the body's footprint only (the nose is in the air).
    let [[cx0, cz0], [cx1, cz1]] = m.ground_contact.unwrap();
    assert!(
        cz0 > lo[2] as f64 + 1e-3,
        "the nose is not on the ground: {cz0} vs {}",
        lo[2]
    );
    assert!(cx1 - cx0 > 0.1 && cz1 - cz0 > 0.1);
    let c = m.collider.as_ref().unwrap();
    assert_eq!(
        c.pointer("/Collider/shape/Cuboid/half_extents/y")
            .and_then(|v| v.as_f64()),
        Some((size[1] * 0.5 * 1e6).round() / 1e6)
    );
}

#[test]
fn environments_wrap_and_texture_sets_come_with_their_maps() {
    let root = temp_project("env_set");
    write(
        &root,
        &Recipe {
            prompt: Some("a dusk sky over dunes".into()),
            size: Some([256, 128]),
            ..recipe("dusk", OutputKind::Environment)
        },
    );
    write(
        &root,
        &Recipe {
            prompt: Some("mossy cobblestones".into()),
            size: Some([128, 128]),
            ..recipe("cobbles", OutputKind::TextureSet)
        },
    );
    let none = vars(&[]);
    let r = generate::run(
        &target(&root, &[]),
        &env(&none, &NoNetwork, SpendCap::ZERO),
        false,
    )
    .unwrap();
    assert!(r.blocked.is_empty(), "{:?}", r.blocked);
    let sky = engine_assets::decode_png(&read(&root, "dusk.png")).unwrap();
    assert_eq!([sky.width, sky.height], [256, 128]);
    for y in 0..128usize {
        let (a, b) = (y * 256 * 4, (y * 256 + 255) * 4);
        for c in 0..3 {
            let d = (sky.rgba[a + c] as i32 - sky.rgba[b + c] as i32).abs();
            assert!(d <= 1, "row {y} does not meet across the seam");
        }
    }
    let set = r.built.iter().find(|b| b.name == "cobbles").unwrap();
    assert_eq!(
        set.extra_files,
        ["cobbles_normal.png", "cobbles_metallic_roughness.png"]
    );
    let normal = engine_assets::decode_png(&read(&root, "cobbles_normal.png")).unwrap();
    assert_eq!([normal.width, normal.height], [128, 128]);
    // Normals point out of the surface (blue above the middle).
    assert!(normal.rgba.as_chunks::<4>().0.iter().all(|p| p[2] > 128));
    let mr = engine_assets::decode_png(&read(&root, "cobbles_metallic_roughness.png")).unwrap();
    assert!(
        mr.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[2] == 0 && p[1] >= 140)
    );
    // A changed map makes the recipe stale; the next run rebuilds it from the cache.
    std::fs::write(root.join(DIR).join("cobbles_normal.png"), b"x").unwrap();
    let again = generate::run(&target(&root, &[]), &env(&none, &NoNetwork, SpendCap::ZERO), true).unwrap();
    let set = again.built.iter().find(|b| b.name == "cobbles").unwrap();
    assert_eq!(set.how, "cached");
    assert_eq!(again.calls, 0);
}

#[test]
fn the_style_line_joins_every_prompt_unless_a_recipe_opts_out() {
    let root = temp_project("style");
    write(&root, &image_recipe("a", "a lantern", [64, 64]));
    write(
        &root,
        &Recipe {
            style: false,
            ..image_recipe("b", "a lantern", [64, 64])
        },
    );
    std::fs::write(
        root.join(DIR).join("style.txt"),
        "\n  flat colours, thick outlines  \n",
    )
    .unwrap();
    let none = vars(&[]);
    generate::run(
        &target(&root, &[]),
        &env(&none, &NoNetwork, SpendCap::ZERO),
        false,
    )
    .unwrap();
    let pa = provenance::read(&root.join(DIR), "a").unwrap();
    let pb = provenance::read(&root.join(DIR), "b").unwrap();
    assert_eq!(
        pa.source.prompt.as_deref(),
        Some("a lantern. flat colours, thick outlines")
    );
    assert_eq!(pb.source.prompt.as_deref(), Some("a lantern"));
    assert_ne!(pa.source.cache_key, pb.source.cache_key);
    std::fs::write(root.join(DIR).join("style.txt"), "x".repeat(401)).unwrap();
    let e = generate::plan(&target(&root, &[]), &env(&none, &NoNetwork, SpendCap::ZERO)).unwrap_err();
    assert_eq!(code(&e), codes::BAD_RECIPE);
}

#[test]
fn tripo_rigs_a_model_after_checking_it_can() {
    let root = temp_project("rig");
    write(
        &root,
        &Recipe {
            prompt: Some("a fox".into()),
            provider: pin("tripo"),
            model: Some(ModelOptions {
                rig: true,
                ..ModelOptions::default()
            }),
            ..recipe("fox", OutputKind::Model)
        },
    );
    let k = keys();
    // The plan counts the rig on top of the model.
    let plan = generate::plan(&target(&root, &[]), &env(&k, &NoNetwork, cap(5.0))).unwrap();
    let rig_price = providers::tripo::PRICE_PER_MODEL + providers::tripo::PRICE_PER_RIG;
    assert!((plan.total_estimate_usd - rig_price).abs() < 1e-12);

    let rigged = mock_bytes(Request::Model(ModelRequest {
        prompt: Some("sample download".into()),
        rig: true,
        ..Default::default()
    }));
    let t = Scripted::new(vec![
        recorded("tripo_submit.json"),
        recorded("tripo_status_running.json"),
        recorded("tripo_status_success.json"),
        recorded("tripo_prerigcheck_submit.json"),
        recorded("tripo_prerigcheck_success.json"),
        recorded("tripo_rig_submit.json"),
        recorded("tripo_rig_success.json"),
        bytes(rigged),
    ]);
    let r = generate::run(&target(&root, &[]), &env(&k, &t, cap(5.0)), false).unwrap();
    assert!(r.blocked.is_empty(), "{:?}", r.blocked);
    let sent = t.sent();
    let check = sent[3].body_json().unwrap();
    assert_eq!(check["type"], "animate_prerigcheck");
    assert_eq!(check["original_model_task_id"], "tripo-task-0001");
    let rig = sent[5].body_json().unwrap();
    assert_eq!(rig["type"], "animate_rig");
    assert_eq!(rig["original_model_task_id"], "tripo-task-0001");
    assert_eq!(rig["spec"], "mixamo");
    assert_eq!(rig["out_format"], "glb");
    assert!(sent[6].url.ends_with("/v2/openapi/task/tripo-task-0003"));
    assert_eq!(sent[7].url, "https://files.example/tripo/rigged-0003.glb");
    let rec = provenance::read(&root.join(DIR), "fox").unwrap();
    assert!((rec.source.cost_usd - rig_price).abs() < 1e-12);
    let glb = read(&root, "fox.glb");
    assert!(
        glb.windows(b"mixamorig:Hips".len())
            .any(|w| w == b"mixamorig:Hips"),
        "the written model keeps the rig"
    );
}

#[test]
fn a_model_that_cannot_be_rigged_is_refused_and_not_written() {
    let root = temp_project("norig");
    write(
        &root,
        &Recipe {
            prompt: Some("a pile of rocks".into()),
            provider: pin("tripo"),
            model: Some(ModelOptions {
                rig: true,
                ..ModelOptions::default()
            }),
            ..recipe("rocks", OutputKind::Model)
        },
    );
    let k = keys();
    let no = br#"{"code": 0, "data": {"status": "success", "output": {"riggable": false}}}"#;
    let t = Scripted::new(vec![
        recorded("tripo_submit.json"),
        recorded("tripo_status_success.json"),
        recorded("tripo_prerigcheck_submit.json"),
        bytes(no.to_vec()),
    ]);
    let e = generate::run(&target(&root, &[]), &env(&k, &t, cap(5.0)), false).unwrap_err();
    assert_eq!(code(&e), providers::codes::JOB_FAILED);
    assert!(e.0[0].message.contains("cannot be rigged"));
    assert_eq!(t.sent().len(), 4, "no rig job after a failed check");
    assert!(!root.join(DIR).join("rocks.glb").exists());
}

#[test]
fn new_kinds_check_their_fields() {
    let bad_env = Recipe {
        prompt: Some("sky".into()),
        size: Some([512, 512]),
        ..recipe("sky", OutputKind::Environment)
    };
    assert!(bad_env.validate("sky").is_err(), "an environment is 2:1");
    let set_with_cutout = Recipe {
        prompt: Some("stone".into()),
        texture: Some(TextureOptions {
            resize: None,
            tileable: false,
            remove_background: true,
        }),
        ..recipe("stone", OutputKind::TextureSet)
    };
    assert!(set_with_cutout.validate("stone").is_err());
    let ok = Recipe {
        prompt: Some("sky".into()),
        ..recipe("sky", OutputKind::Environment)
    };
    assert_eq!(ok.size(), [2048, 1024]);
    assert!(ok.validate("sky").is_ok());
}

/// Decision 0771: while one run makes an asset, another does not pay for the same one; a run
/// cut off while its job was running costs nothing more to finish.
#[test]
fn an_asset_is_made_and_paid_for_once() {
    let root = temp_project("once");
    write(
        &root,
        &Recipe {
            prompt: Some("a crate".into()),
            provider: pin("tripo"),
            ..recipe("crate", OutputKind::Model)
        },
    );
    let k = keys();
    let t = Scripted::new(vec![]);
    let plan = generate::plan(&target(&root, &[]), &env(&k, &t, cap(0.5))).unwrap();
    assert_eq!(plan.steps[0].estimate_usd, providers::tripo::PRICE_PER_MODEL);
    let key = plan.steps[0].cache_key.clone().unwrap();

    let claim = generate::cache::claim(&root, &key).unwrap();
    let r = generate::run(&target(&root, &[]), &env(&k, &t, cap(0.5)), false).unwrap_err();
    assert_eq!(code(&r), codes::BUSY);
    assert!(t.sent().is_empty());
    drop(claim);

    // The answer stops coming after the job was started.
    let t = Scripted::new(vec![recorded("tripo_submit.json")]);
    let r = generate::run(&target(&root, &[]), &env(&k, &t, cap(0.5)), false).unwrap_err();
    assert_eq!(code(&r), providers::codes::HTTP);

    // The cap has no room for a second model, and none is needed.
    let t = Scripted::new(vec![recorded("tripo_status_success.json"), bytes(mock_glb())]);
    let e = env(&k, &t, cap(0.5));
    let plan = generate::plan(&target(&root, &[]), &e).unwrap();
    assert_eq!(plan.steps[0].estimate_usd, 0.0);
    let r = generate::run(&target(&root, &[]), &e, false).unwrap();
    assert!(r.blocked.is_empty(), "{:?}", r.blocked);
    assert_eq!(t.left(), 0);
}

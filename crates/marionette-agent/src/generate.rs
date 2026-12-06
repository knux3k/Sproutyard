//! Generation operations: write recipes, plan a run (cache hits, cost, refusals) without
//! calling anything, run recipes into engine-ready assets with provenance, and list them.
//! Design: decision 0045; crate `marionette-generate`; guide `docs/ai/GENERATION.md`.
//!
//! Approving an image for a paid 3D model is not an operation: only a person approves, with
//! `marionette generate approve <name>` at a terminal.

use crate::{Agent, Op, op};
use marionette_core::{Diagnostic, Errors};
use marionette_generate::place::{self, Fit};
use marionette_generate::recipe::{self, ModelOptions, OutputKind, Recipe, TextureOptions};
use marionette_generate::{self as generate, Built, Listed, Placed, Plan, RunReport, Target};
use marionette_providers::http::{HttpRequest, HttpResponse, Transport};
use marionette_providers::{Choice, spend};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "generate_recipe",
            "Writes a generation recipe (<name>.recipe.json in assets/generated/ by default): an image, a texture or a 3D model to generate, with post-processing options. Generation is the LAST step of the asset lookup order: search the project, the owned library and CC0 sources first.",
            true,
            write_recipe,
        ),
        op(
            "generate_plan",
            "Shows what generate_run would do, without calling any provider or writing anything: per recipe the provider and model, cache hit or call, estimated cost, whether a person must approve the reference image, and why a step would be refused (spend cap, key, network, approval).",
            false,
            plan,
        ),
        op(
            "generate_run",
            "Builds recipes into engine-ready assets with a provenance record each and `measured` (a sprite's visible box, a model's size, ground contact, facing). `place` writes `Sprite` + `SpriteRegion`, a `ModelPlacement` fitted to the entity's collider (or the recipe's collider), `MaterialTextures` or `Environment`: never measure by hand. Cached outputs are reused, so nothing is paid twice; `offline` refuses uncached calls. Paid calls need the owner's spend cap; a model from an image needs that image approved by a person.",
            true,
            run,
        ),
        op(
            "generate_list",
            "Lists generation recipes and the state of their outputs (built, stale, missing), provider, model, approval and pool status (always blocked).",
            false,
            list,
        ),
    ]
}

fn default_dir() -> String {
    recipe::DEFAULT_DIR.into()
}

fn check_dir(agent: &Agent, dir: &str) -> Result<(), Errors> {
    // Same path rules as every other operation (no climbing out of the project).
    agent.resolve(dir).map(|_| ())
}

/// The network transport as the agent sees it: every provider request reports progress, and
/// once the caller cancelled (decision 0668) every request fails at once without touching the
/// network, so the run ends its remaining steps as blocked within a moment instead of polling
/// a provider for minutes. A borrowed trait object (a pointer plus a vtable, like a struct of
/// C function pointers) because the provider code takes `&dyn Transport`.
struct Watched<'a> {
    inner: &'a dyn Transport,
    agent: &'a Agent,
    requests: std::cell::Cell<u64>,
}

impl Transport for Watched<'_> {
    fn available(&self) -> bool {
        self.inner.available()
    }
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let n = self.requests.get() + 1;
        self.requests.set(n);
        if self
            .agent
            .step(n, 0, || format!("provider request {n}").into())
            .is_err()
        {
            return Err("cancelled by the caller".into());
        }
        self.inner.send(request)
    }
}

fn with_env<T>(agent: &Agent, f: impl FnOnce(&generate::Env) -> Result<T, Errors>) -> Result<T, Errors> {
    let env_var = crate::env_lookup(agent.root());
    let network = marionette_providers::http::default_transport();
    let transport = Watched {
        inner: network.as_ref(),
        agent,
        requests: std::cell::Cell::new(0),
    };
    // A cancelled run does not sleep between status checks (each check then fails at once).
    let wait = |_: u32| {
        if !agent.cancelled() {
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
    };
    let env = generate::Env {
        var: &env_var,
        transport: &transport,
        cap: spend::resolve_cap(&env_var)?,
        provider_caps: &spend::resolve_provider_caps(&env_var)?,
        max_polls: 200,
        wait: &wait,
    };
    f(&env)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RecipeInput {
    /// Lowercase letters, digits, `_` and `-`; the file stem of the recipe and its output.
    name: String,
    output: OutputKind,
    #[serde(default)]
    prompt: Option<String>,
    /// Image and texture: requested size `[width, height]` (default 1024 x 1024).
    #[serde(default)]
    size: Option<[u32; 2]>,
    #[serde(default)]
    texture: Option<TextureOptions>,
    /// Model only: name of the image or texture recipe to build the model from.
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    model: Option<ModelOptions>,
    /// Pin a provider (and model) for this recipe; default: providers.json.
    #[serde(default)]
    provider: Option<Choice>,
    #[serde(default)]
    notes: Option<String>,
    /// `false`: leave out the folder's `style.txt` line.
    #[serde(default = "yes")]
    style: bool,
    /// Recipe folder (default `assets/generated`).
    #[serde(default = "default_dir")]
    dir: String,
    /// Overwrite an existing recipe of the same name.
    #[serde(default)]
    replace: bool,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, JsonSchema)]
struct RecipeOutput {
    /// The recipe file written.
    recipe: String,
    /// What a run of this recipe would do now.
    plan: Plan,
}

fn write_recipe(agent: &mut Agent, input: RecipeInput) -> Result<RecipeOutput, Errors> {
    check_dir(agent, &input.dir)?;
    let r = Recipe {
        format: recipe::FORMAT.into(),
        name: input.name.clone(),
        output: input.output,
        prompt: input.prompt,
        size: input.size,
        texture: input.texture,
        from: input.from,
        model: input.model,
        provider: input.provider,
        notes: input.notes,
        style: input.style,
    };
    let names = [input.name];
    let target = Target {
        root: agent.root(),
        dir: &input.dir,
        names: &names,
    };
    let written = generate::write_recipe(&target, &r, input.replace)?;
    let plan = with_env(agent, |env| generate::plan(&target, env))?;
    Ok(RecipeOutput {
        recipe: written,
        plan,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SelectInput {
    /// Recipe names; empty or absent means every recipe in the folder. A model's `from`
    /// image is included automatically.
    #[serde(default)]
    names: Vec<String>,
    /// Recipe folder (default `assets/generated`).
    #[serde(default = "default_dir")]
    dir: String,
}

fn plan(agent: &mut Agent, input: SelectInput) -> Result<Plan, Errors> {
    check_dir(agent, &input.dir)?;
    let target = Target {
        root: agent.root(),
        dir: &input.dir,
        names: &input.names,
    };
    with_env(agent, |env| generate::plan(&target, env))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RunInput {
    #[serde(default)]
    names: Vec<String>,
    #[serde(default = "default_dir")]
    dir: String,
    /// Use cached provider outputs only; refuse any step that would call a provider.
    #[serde(default)]
    offline: bool,
    /// Put built assets on entities (or scenes) with the numbers measured from them
    /// (decision 0554). Each named recipe is built by this run too.
    #[serde(default)]
    place: Vec<PlaceInput>,
}

/// One asset to put in a scene.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PlaceInput {
    /// The recipe whose output to place.
    recipe: String,
    /// Scene file, relative to the project root.
    scene: String,
    /// The entity id. Image and texture: gets `Sprite` (image, width from the visible box)
    /// and `SpriteRegion`. Model: gets `Model` and, with a box-like `Collider` (cuboid,
    /// round cuboid, ball, capsule, cylinder, cone), a `ModelPlacement` that stands the model
    /// on the bottom of that box; without a collider, the recipe's collider if it made one.
    /// Texture set: gets `MaterialTextures`. Not used for an environment image, which sets
    /// the scene's `Environment`.
    #[serde(default)]
    entity: Option<u64>,
    /// How a model is sized to the collider's box (default `contain`).
    #[serde(default)]
    fit: Fit,
    /// Extra turn of a model about +Y in degrees (a multiple of 90), for a model whose recipe
    /// did not give the provider's `facing`.
    #[serde(default)]
    turn: f64,
    /// Sprite height in world units (default: the sprite's current height, else 1).
    #[serde(default)]
    height: Option<f64>,
}

fn run(agent: &mut Agent, input: RunInput) -> Result<RunReport, Errors> {
    check_dir(agent, &input.dir)?;
    for p in &input.place {
        agent.resolve(&p.scene)?;
    }
    let mut names = input.names.clone();
    if !names.is_empty() {
        for p in &input.place {
            if !names.contains(&p.recipe) {
                names.push(p.recipe.clone());
            }
        }
    }
    let target = Target {
        root: agent.root(),
        dir: &input.dir,
        names: &names,
    };
    let report = with_env(agent, |env| generate::run(&target, env, input.offline));
    // Steps blocked by the stop are not a provider's answer: say it was cancelled.
    if agent.cancelled() {
        return Err(crate::progress::cancelled());
    }
    let mut report = report?;
    for p in &input.place {
        let placed = place_one(agent, &input.dir, &report.built, p)?;
        report.placed.push(placed);
    }
    Ok(report)
}

fn place_err(p: &PlaceInput, msg: String, fix: &str) -> Errors {
    Diagnostic::error(generate::codes::PLACE, format!("place `{}`: {msg}", p.recipe))
        .fix(fix)
        .into()
}

fn vec3(x: f64, y: f64, z: f64) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn read_vec3(v: Option<&Value>, default: [f64; 3]) -> [f64; 3] {
    let f = |k: &str, d: f64| v.and_then(|v| v.get(k)).and_then(Value::as_f64).unwrap_or(d);
    [f("x", default[0]), f("y", default[1]), f("z", default[2])]
}

/// Writes one placement; see [`PlaceInput`].
fn place_one(agent: &mut Agent, dir: &str, built: &[Built], p: &PlaceInput) -> Result<Placed, Errors> {
    let Some(b) = built.iter().find(|b| b.name == p.recipe) else {
        return Err(place_err(
            p,
            "the recipe was not built by this run".into(),
            "see `blocked` in the report, or check the recipe name",
        ));
    };
    let rel = |file: &str| crate::port::relative(&p.scene, &format!("{dir}/{file}"));
    let asset = rel(&b.file);
    if b.output == OutputKind::Environment {
        let old = scene_resource(agent, &p.scene, "Environment")?;
        let value = json!({
            "image": asset,
            "intensity": old.as_ref().and_then(|o| o.get("intensity")).and_then(Value::as_f64).unwrap_or(1.0),
            "background": old.as_ref().and_then(|o| o.get("background")).and_then(Value::as_bool).unwrap_or(true),
        });
        agent.call(
            "resource_set",
            json!({"scene": p.scene, "resource": "Environment", "value": value}),
        )?;
        return Ok(Placed {
            recipe: p.recipe.clone(),
            scene: p.scene.clone(),
            entity: None,
            set: vec!["Environment".into()],
        });
    }
    let Some(id) = p.entity else {
        return Err(place_err(
            p,
            format!("a {} is placed on an entity", b.output.as_str()),
            "give `entity`",
        ));
    };
    let components = scene_entity(agent, &p.scene, id)?;
    let get = |k: &str| components.get(k);
    let mut set = Map::new();
    match b.output {
        OutputKind::Image | OutputKind::Texture => {
            let old = get("Sprite");
            let height = p
                .height
                .or_else(|| old.and_then(|s| s.pointer("/size/y")).and_then(Value::as_f64))
                .unwrap_or(1.0);
            let size = b.measured.image_size.unwrap_or([1, 1]);
            let (region, width) = place::sprite_region(size, b.measured.opaque_bounds, height);
            set.insert(
                "Sprite".into(),
                json!({
                    "image": asset,
                    "size": {"x": width, "y": height},
                    "color": old.and_then(|s| s.get("color")).cloned()
                        .unwrap_or(json!({"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0})),
                    "layer": old.and_then(|s| s.get("layer")).cloned().unwrap_or(json!(0)),
                }),
            );
            set.insert(
                "SpriteRegion".into(),
                json!({"x": region[0], "y": region[1], "width": region[2], "height": region[3]}),
            );
        }
        OutputKind::TextureSet => {
            let old = get("MaterialTextures");
            let files = &b.extra_files;
            let file = |i: usize| files.get(i).map(|f| rel(f)).unwrap_or_default();
            set.insert(
                "MaterialTextures".into(),
                json!({
                    "base_color": asset,
                    "normal": file(0),
                    "metallic_roughness": file(1),
                    "emissive": old.and_then(|o| o.get("emissive")).cloned().unwrap_or(json!("")),
                    "occlusion": old.and_then(|o| o.get("occlusion")).cloned().unwrap_or(json!("")),
                    "tiling": old.and_then(|o| o.get("tiling")).cloned().unwrap_or(json!({"x": 1.0, "y": 1.0})),
                    "offset": old.and_then(|o| o.get("offset")).cloned().unwrap_or(json!({"x": 0.0, "y": 0.0})),
                }),
            );
        }
        OutputKind::Model => {
            set.insert("Model".into(), json!({ "asset": asset }));
            let scale = read_vec3(get("Transform").and_then(|t| t.get("scale")), [1.0; 3]);
            match get("Collider") {
                Some(c) => {
                    let offset = get("ColliderOffset").map(|o| read_vec3(o.get("translation"), [0.0; 3]));
                    let Some((size, center)) = place::collider_box(c, scale, offset) else {
                        return Err(place_err(
                            p,
                            format!("entity {id}'s collider has no simple box to fit the model to"),
                            "use a cuboid, ball, capsule, cylinder or cone collider, or place the model on a child entity",
                        ));
                    };
                    let model_size = b.measured.size.unwrap_or([1.0; 3]);
                    let Some(f) = place::model_placement(model_size, size, center, p.turn, p.fit) else {
                        return Err(place_err(
                            p,
                            "the model or the collider has a zero size".into(),
                            "check the collider's sizes and the entity's scale",
                        ));
                    };
                    set.insert(
                        "ModelPlacement".into(),
                        json!({
                            "offset": vec3(f.offset[0], f.offset[1], f.offset[2]),
                            "rotation": {"x": f.rotation[0], "y": f.rotation[1], "z": f.rotation[2], "w": f.rotation[3]},
                            "scale": vec3(f.scale[0], f.scale[1], f.scale[2]),
                        }),
                    );
                }
                None => {
                    if let Some(Value::Object(made)) = &b.measured.collider {
                        for (k, v) in made {
                            let mut v = v.clone();
                            // Model files in the shape are named from the recipe folder.
                            if let Some(shape) = v.pointer_mut("/shape").and_then(Value::as_object_mut) {
                                for s in shape.values_mut() {
                                    if let Some(m) = s.get_mut("model")
                                        && let Some(f) = m.as_str()
                                    {
                                        *m = json!(rel(f));
                                    }
                                }
                            }
                            set.insert(k.clone(), v);
                        }
                    }
                    if p.turn != 0.0 {
                        let f =
                            place::model_placement([1.0; 3], [1.0; 3], [0.0, 0.5, 0.0], p.turn, Fit::Stretch)
                                .map(|f| f.rotation)
                                .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                        set.insert(
                            "ModelPlacement".into(),
                            json!({
                                "offset": vec3(0.0, 0.0, 0.0),
                                "rotation": {"x": f[0], "y": f[1], "z": f[2], "w": f[3]},
                                "scale": vec3(scale[0], scale[1], scale[2]),
                            }),
                        );
                    }
                }
            }
        }
        OutputKind::Environment => {}
    }
    let names: Vec<String> = set.keys().cloned().collect();
    agent.call("entity_update", json!({"scene": p.scene, "id": id, "set": set}))?;
    Ok(Placed {
        recipe: p.recipe.clone(),
        scene: p.scene.clone(),
        entity: Some(id),
        set: names,
    })
}

fn load_scene(agent: &Agent, scene: &str) -> Result<marionette_core::scene::Scene, Errors> {
    let path = agent.resolve(scene)?;
    let text = crate::read_text(&path, scene)?;
    marionette_core::scene::parse(&text).map_err(|e| e.with_file(scene))
}

fn scene_entity(
    agent: &Agent,
    scene: &str,
    id: u64,
) -> Result<std::collections::BTreeMap<String, Value>, Errors> {
    let s = load_scene(agent, scene)?;
    s.entities
        .into_iter()
        .find(|e| e.id == id)
        .map(|e| e.components)
        .ok_or_else(|| {
            Diagnostic::error(crate::codes::NO_ENTITY, format!("{scene} has no entity {id}"))
                .fix("check the id with scene_summary")
                .into()
        })
}

fn scene_resource(agent: &Agent, scene: &str, name: &str) -> Result<Option<Value>, Errors> {
    Ok(load_scene(agent, scene)?.resources.get(name).cloned())
}

#[derive(Serialize, JsonSchema)]
struct ListOutput {
    dir: String,
    recipes: Vec<Listed>,
}

fn list(agent: &mut Agent, input: SelectInput) -> Result<ListOutput, Errors> {
    check_dir(agent, &input.dir)?;
    let target = Target {
        root: agent.root(),
        dir: &input.dir,
        names: &input.names,
    };
    let mut recipes = generate::list(&target)?;
    if !input.names.is_empty() {
        recipes.retain(|l| input.names.contains(&l.name));
    }
    Ok(ListOutput {
        dir: input.dir,
        recipes,
    })
}

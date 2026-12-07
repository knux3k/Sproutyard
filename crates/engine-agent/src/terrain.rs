//! Terrain operations (decision 0428): make a terrain, edit it with strokes, sample it.
//!
//! Every edit goes through the terrain module's own [`engine_terrain::edit`], so a file, a
//! live session, a script and a Rust module make the same bytes. A scene file is edited by
//! loading it into a world, applying the strokes there and writing back only the
//! `Terrain.edits` strings; a session is edited in place and only the touched chunks are
//! rebuilt.
//!
//! Ownership: inputs are owned by the operation; the world is borrowed from the session or
//! from the temporary world `with_world` builds.

use crate::edit::{EditTarget, apply, load_pending};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use bevy_ecs::entity::Entity;
use bevy_ecs::world::World;
use engine_core::ground::{GroundEdit, GroundEditMode};
use engine_core::scene::{SceneEntity, SceneId};
use engine_core::{Diagnostic, Errors};
use engine_terrain::Terrain;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "terrain_create",
            "Add a Terrain entity: `columns` x `rows` cells of `cell_mm` mm (default 1000), \
             heights in steps of `step_mm` mm (default 10) from a greyscale PNG (`heights`), a \
             `noise` recipe, or flat; up to four `layers` blended by an RGBA weight image \
             (`splat`). Its corner sits at `position`. Needs PhysicsSettings for colliders.",
            true,
            terrain_create,
        ),
        op(
            "terrain_edit",
            "Apply strokes to a Terrain in order: `raise`/`lower` by `amount` steps, `smooth` \
             (`amount` 0-100 %), `flatten` toward `height` steps by up to `amount`, `paint` layer \
             `layer` by `amount` (1-255). Each stroke has a centre `x`, `z` and a `radius` in \
             metres and falls off to its edge. Edits are scene state (saved, hashed); a session is \
             edited in place.",
            true,
            terrain_edit,
        ),
        op(
            "terrain_sample",
            "Read a Terrain: its size, chunks, edited blocks and height range, and for up to 64 \
             world points (`points`: [[x, z], ...]) the height, the surface normal and the four \
             layer weights. Use it to place things on the ground.",
            false,
            terrain_sample,
        ),
    ]
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

/// Most points one `terrain_sample` reads, and most strokes one `terrain_edit` applies.
const MAX_POINTS: usize = 64;
const MAX_STROKES: usize = 256;

#[derive(Deserialize, JsonSchema)]
pub struct CreateInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub name: Option<String>,
    /// Corner, metres.
    #[serde(default)]
    pub position: [f32; 3],
    pub columns: u32,
    pub rows: u32,
    /// Default 1000.
    pub cell_mm: Option<u32>,
    /// Default 10.
    pub step_mm: Option<u32>,
    #[serde(default)]
    pub heights: String,
    /// As `Terrain.noise`; `kind` 1 and `octaves` 5 by default.
    pub noise: Option<Value>,
    /// As `Terrain.layers`; missing fields take defaults, `color` may be [r, g, b].
    #[serde(default)]
    pub layers: Vec<Value>,
    #[serde(default)]
    pub splat: String,
}

#[derive(Serialize, JsonSchema)]
pub struct CreateOutput {
    pub target: String,
    pub entity: u64,
    pub size_m: [f64; 2],
}

fn terrain_create(agent: &mut Agent, input: CreateInput) -> Result<CreateOutput, Errors> {
    let cell_mm = input.cell_mm.unwrap_or(1000);
    let step_mm = input.step_mm.unwrap_or(10);
    let mut noise = json!({"kind": 1, "seed": 0, "wavelength_m": 0.0, "amplitude_m": 0.0, "octaves": 5});
    if let (Some(Value::Object(given)), Some(n)) = (&input.noise, noise.as_object_mut()) {
        for (k, v) in given {
            n.insert(k.clone(), v.clone()); // the recipe's own fields win over the defaults
        }
    }
    let mut layers = Vec::with_capacity(input.layers.len());
    for l in &input.layers {
        let mut layer = json!({"texture": "", "color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0},
            "roughness": 0.9, "tiling_m": 4.0, "numbers": []});
        if let (Value::Object(given), Some(out)) = (l, layer.as_object_mut()) {
            for (k, v) in given {
                let v = match (k.as_str(), v.as_array()) {
                    ("color", Some(c)) if c.len() == 3 => json!({"r": c[0], "g": c[1], "b": c[2], "a": 1.0}),
                    _ => v.clone(), // copied into the new component
                };
                out.insert(k.clone(), v);
            }
        } else {
            return Err(bad(
                "each layer is an object",
                "give e.g. {\"color\": [0.3, 0.5, 0.2]}",
            ));
        }
        layers.push(layer);
    }
    let p = input.position;
    let components = json!({
        "Terrain": {
            "heights": input.heights,
            "noise": noise,
            "columns": input.columns,
            "rows": input.rows,
            "cell_mm": cell_mm,
            "step_mm": step_mm,
            "layers": layers,
            "splat": input.splat,
            "edits": [],
        },
        "Transform": {
            "translation": {"x": p[0], "y": p[1], "z": p[2]},
            "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
            "scale": {"x": 1.0, "y": 1.0, "z": 1.0},
        },
    });
    let Value::Object(map) = components else {
        return Err(Diagnostic::error(codes::INTERNAL, "terrain components are not an object").into());
    };
    let mut id = 0;
    let (shown, _) = apply(agent, &input.target, |scene, _| {
        id = scene.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        scene.entities.push(SceneEntity {
            id,
            name: input.name.clone(),
            components: map.into_iter().collect(),
        });
        Ok(())
    })?;
    Ok(CreateOutput {
        target: shown,
        entity: id,
        size_m: [
            f64::from(input.columns) * f64::from(cell_mm) / 1000.0,
            f64::from(input.rows) * f64::from(cell_mm) / 1000.0,
        ],
    })
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Raise,
    Lower,
    Smooth,
    Flatten,
    Paint,
}

#[derive(Deserialize, JsonSchema)]
pub struct Stroke {
    pub mode: Mode,
    pub x: f64,
    pub z: f64,
    pub radius: f64,
    pub amount: i64,
    #[serde(default)]
    pub layer: usize,
    #[serde(default)]
    pub height: i64,
}

#[derive(Deserialize, JsonSchema)]
pub struct EditInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub entity: u64,
    pub strokes: Vec<Stroke>,
}

#[derive(Serialize, JsonSchema)]
pub struct EditOutput {
    pub target: String,
    /// Vertices changed.
    pub changed: usize,
    pub edited_blocks: usize,
}

fn stroke(s: &Stroke) -> GroundEdit {
    GroundEdit {
        mode: match s.mode {
            Mode::Raise => GroundEditMode::Raise,
            Mode::Lower => GroundEditMode::Lower,
            Mode::Smooth => GroundEditMode::Smooth,
            Mode::Flatten => GroundEditMode::Flatten,
            Mode::Paint => GroundEditMode::Paint,
        },
        x: s.x,
        z: s.z,
        radius: s.radius,
        amount: s.amount,
        layer: s.layer,
        height: s.height,
    }
}

fn no_terrain(id: u64, target: &str) -> Errors {
    Diagnostic::error(
        codes::NO_ENTITY,
        format!("{target} has no entity {id} with a Terrain"),
    )
    .entity(id)
    .fix("`observe_tree` lists the entities; `terrain_create` adds one")
    .into()
}

fn find(world: &mut World, id: u64) -> Option<Entity> {
    let mut q = world.query::<(Entity, &SceneId, &Terrain)>();
    q.iter(world).find(|(_, s, _)| s.0 == id).map(|(e, _, _)| e)
}

/// Applies the strokes in order to the terrain on `e`; the vertices changed.
fn strokes(world: &mut World, e: Entity, list: &[Stroke]) -> Result<usize, Errors> {
    let mut changed = 0;
    for (i, s) in list.iter().enumerate() {
        changed += engine_terrain::edit(world, e, &stroke(s)).map_err(|m| {
            bad(
                format!("stroke {i}: {m}"),
                "see `terrain_edit` for each mode's amount",
            )
        })?;
    }
    Ok(changed)
}

fn terrain_edit(agent: &mut Agent, input: EditInput) -> Result<EditOutput, Errors> {
    if input.strokes.is_empty() || input.strokes.len() > MAX_STROKES {
        return Err(bad(
            "give 1 to 256 strokes",
            "split long edits into several calls",
        ));
    }
    let id = input.entity;
    match (&input.target.scene, &input.target.session) {
        (None, Some(sid)) => {
            load_pending(agent, sid)?;
            let session = crate::session::get_mut(agent, sid)?;
            let shown = format!("session {sid}");
            let world = &mut session.sim.world;
            let e = find(world, id).ok_or_else(|| no_terrain(id, &shown))?;
            let changed = strokes(world, e, &input.strokes)?;
            let errors = engine_terrain::refresh(world);
            if let Some(d) = errors.into_iter().next() {
                return Err(d.into());
            }
            let edited_blocks = world.get::<Terrain>(e).map_or(0, |t| t.edits.len());
            session.log("edit", format!("terrain entity {id}: {changed} vertices"));
            Ok(EditOutput {
                target: shown,
                changed,
                edited_blocks,
            })
        }
        (Some(scene), None) => {
            // The same code as a live world: load the file, stroke it there, write back the
            // edit strings only.
            let target = WorldTarget {
                session: None,
                scene: Some(scene.clone()),
                seed: 0,
                ticks: 0,
                input: None,
            };
            let (changed, edits) = with_world(agent, &target, |_, sim, shown| {
                let world = &mut sim.world;
                let e = find(world, id).ok_or_else(|| no_terrain(id, shown))?;
                let changed = strokes(world, e, &input.strokes)?;
                let edits = world
                    .get::<Terrain>(e)
                    .map(|t| t.edits.clone())
                    .unwrap_or_default();
                Ok((changed, edits))
            })?;
            let edited_blocks = edits.len();
            let (shown, _) = apply(agent, &input.target, |s, shown| {
                let ent = s
                    .entities
                    .iter_mut()
                    .find(|x| x.id == id)
                    .ok_or_else(|| no_terrain(id, shown))?;
                let t = ent
                    .components
                    .get_mut("Terrain")
                    .ok_or_else(|| no_terrain(id, shown))?;
                if let Some(obj) = t.as_object_mut() {
                    obj.insert("edits".into(), Value::from(edits));
                }
                Ok(())
            })?;
            Ok(EditOutput {
                target: shown,
                changed,
                edited_blocks,
            })
        }
        _ => Err(Diagnostic::error(
            codes::TARGET,
            "an edit needs exactly one of `scene` and `session`",
        )
        .fix("pass `scene` to edit a file, or `session` to edit a live world")
        .into()),
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct SampleInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub entity: u64,
    #[serde(default)]
    pub points: Vec<[f64; 2]>,
}

#[derive(Serialize, JsonSchema)]
pub struct Sample {
    pub x: f64,
    pub z: f64,
    pub height: Option<f64>,
    pub normal: Option<[f64; 3]>,
    pub weights: Option<[u8; 4]>,
}

#[derive(Serialize, JsonSchema)]
pub struct SampleOutput {
    pub columns: usize,
    pub rows: usize,
    pub chunks: usize,
    pub edited_blocks: usize,
    pub bodies: usize,
    pub low_m: f64,
    pub high_m: f64,
    pub samples: Vec<Sample>,
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn terrain_sample(agent: &mut Agent, input: SampleInput) -> Result<SampleOutput, Errors> {
    if input.points.len() > MAX_POINTS {
        return Err(bad(
            "at most 64 points per call",
            "split the points into several calls",
        ));
    }
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &mut sim.world;
        let e = find(world, input.entity).ok_or_else(|| no_terrain(input.entity, shown))?;
        let errors = engine_terrain::refresh(world);
        if let Some(d) = errors.into_iter().find(|d| d.entity == Some(input.entity)) {
            return Err(d.into());
        }
        let info =
            engine_terrain::info(world, input.entity).ok_or_else(|| no_terrain(input.entity, shown))?;
        let samples = input
            .points
            .iter()
            .map(|&[x, z]| {
                let hit = engine_terrain::height_at(world, e, x, z);
                Sample {
                    x,
                    z,
                    height: hit.map(|h| round3(h.0)),
                    normal: hit.map(|h| h.1.map(round3)),
                    weights: engine_terrain::weights_at(world, e, x, z),
                }
            })
            .collect();
        Ok(SampleOutput {
            columns: info.columns,
            rows: info.rows,
            chunks: info.chunks,
            edited_blocks: info.edited_blocks,
            bodies: info.bodies,
            low_m: round3(info.low_m),
            high_m: round3(info.high_m),
            samples,
        })
    })
}

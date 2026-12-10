//! Path operations (decisions 0426 and 0427): sweep an outline along a `Path` into a mesh,
//! and read points along a path.
//!
//! `mesh_sweep` builds the mesh with the path module's own [`engine_path::sweep_path`], so
//! the counts it reports are those of the mesh the module makes when the scene loads. With
//! `glb` the mesh is written to a file beside the scene instead and the entity draws that.
//!
//! Ownership: inputs are owned by the operation; the world is borrowed from the session or
//! from the temporary world `with_world` builds, and the built mesh is owned here until it is
//! written or dropped.

use crate::edit::{EditTarget, apply};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use bevy_ecs::entity::Entity;
use bevy_ecs::world::World;
use engine_core::module::PathAccess;
use engine_core::scene::SceneId;
use engine_core::spatial::Vec2;
use engine_core::{Diagnostic, Errors};
use engine_path::{Path, PathSweep};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "mesh_sweep",
            "Sweep a 2D `outline` ([[x, y]]: x right, y up, looking along the path; edges face \
             left, so list a road left to right, a `closed` outline clockwise) along the `Path` \
             of `entity`: a PathSweep and Model `mesh:<mesh>`, or the file `glb`. `banks`: \
             degrees per path point, + right side down. `collider`: TriMesh.",
            true,
            mesh_sweep,
        ),
        op(
            "path_sample",
            "A `Path`'s length and world points and directions at up to 64 `distances` or \
             `count` even steps.",
            false,
            path_sample,
        ),
    ]
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

fn no_path(id: u64, target: &str) -> Errors {
    Diagnostic::error(
        codes::NO_ENTITY,
        format!("{target} has no entity {id} with a Path"),
    )
    .entity(id)
    .fix("`observe_tree` lists the entities; give one a Path with `component_set`")
    .into()
}

fn find(world: &mut World, id: u64) -> Option<Entity> {
    let mut q = world.query::<(Entity, &SceneId, &Path)>();
    q.iter(world).find(|(_, s, _)| s.0 == id).map(|(e, _, _)| e)
}

/// Most points one `path_sample` reads.
const MAX_SAMPLES: usize = 64;

#[derive(Deserialize, JsonSchema)]
pub struct SweepInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub entity: u64,
    pub outline: Vec<[f32; 2]>,
    #[serde(default)]
    pub u: Vec<f32>,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub smooth: bool,
    #[serde(default)]
    pub caps: bool,
    #[serde(default)]
    pub banks: Vec<f32>,
    /// Default 1 (and `uv_length`).
    pub step: Option<f32>,
    pub uv_length: Option<f32>,
    /// Default `path-<entity>`.
    pub mesh: Option<String>,
    #[serde(default)]
    pub collider: bool,
    pub glb: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct SweepOutput {
    pub target: String,
    pub asset: String,
    pub length: f64,
    pub rings: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub bounds: [[f32; 3]; 2],
}

fn mesh_sweep(agent: &mut Agent, input: SweepInput) -> Result<SweepOutput, Errors> {
    let id = input.entity;
    let mesh = input.mesh.clone().unwrap_or_else(|| format!("path-{id}"));
    if mesh.is_empty() || mesh.contains(char::is_whitespace) {
        return Err(bad("`mesh` must be a name without spaces", "e.g. \"track-wall\""));
    }
    let glb = match (&input.glb, &input.target.scene) {
        (None, _) => None,
        (Some(name), Some(scene)) => {
            let plain = std::path::Path::new(name);
            let ok = name.ends_with(".glb")
                && plain
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)));
            if !ok {
                return Err(bad(
                    format!(
                        "`glb` must be a file name ending in .glb inside the scene's folder, not `{name}`"
                    ),
                    "e.g. \"track-wall.glb\"",
                ));
            }
            let dir = std::path::Path::new(scene).parent().map(|p| p.join(name));
            Some((name.clone(), dir.unwrap_or_else(|| plain.to_path_buf())))
        }
        (Some(_), None) => {
            return Err(bad(
                "`glb` writes a file beside a scene file, and a session has none",
                "pass `scene`, or leave out `glb` for a game mesh",
            ));
        }
    };
    let recipe = PathSweep {
        mesh: mesh.clone(), // the recipe owns its name; `mesh` names the Model below
        outline: input.outline.iter().map(|p| Vec2 { x: p[0], y: p[1] }).collect(),
        u: input.u,
        closed: input.closed,
        smooth: input.smooth,
        caps: input.caps,
        banks: input.banks,
        step: input.step.unwrap_or(1.0),
        uv_length: input.uv_length.unwrap_or(1.0),
    };
    let target = WorldTarget {
        session: input.target.session.clone(),
        scene: input.target.scene.clone(),
        seed: 0,
        ticks: 0,
        input: None,
    };
    let (built, stats, length) = with_world(agent, &target, |_, sim, shown| {
        let world = &mut sim.world;
        let e = find(world, id).ok_or_else(|| no_path(id, shown))?;
        let path = world.get::<Path>(e).ok_or_else(|| no_path(id, shown))?;
        let length = engine_path::build(path).map(|c| c.length()).map_err(|m| {
            Errors::from(
                Diagnostic::error(engine_path::codes::PATH, m)
                    .entity(id)
                    .fix("see the `Path` component"),
            )
        })?;
        let (built, stats) = engine_path::sweep_path(path, &recipe).map_err(|m| {
            Errors::from(
                Diagnostic::error(engine_path::codes::SWEEP, m)
                    .entity(id)
                    .fix("see `mesh_sweep`: outline, banks per path point, step"),
            )
        })?;
        Ok((built, stats, length))
    })?;
    let bounds = built.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
    let asset = match &glb {
        Some((name, file)) => {
            agent.write_file(&file.to_string_lossy(), &engine_path::glb::write(&built))?;
            name.clone() // the Model names the file relative to the scene
        }
        None => format!("mesh:{mesh}"),
    };
    let sweep_json = json!({
        "mesh": recipe.mesh,
        "outline": input.outline.iter().map(|p| json!({"x": p[0], "y": p[1]})).collect::<Vec<_>>(),
        "u": recipe.u,
        "closed": recipe.closed,
        "smooth": recipe.smooth,
        "caps": recipe.caps,
        "banks": recipe.banks,
        "step": recipe.step,
        "uv_length": recipe.uv_length,
    });
    let model = json!({ "asset": asset });
    let collider = json!({
        "shape": { "TriMesh": { "model": asset } },
        "friction": 0.5,
        "restitution": 0.0,
        "density": 1.0,
        "sensor": false,
    });
    let (shown, _) = apply(agent, &input.target, |scene, shown| {
        let ent = scene
            .entities
            .iter_mut()
            .find(|x| x.id == id)
            .ok_or_else(|| no_path(id, shown))?;
        if glb.is_some() {
            ent.components.remove("PathSweep");
        } else {
            ent.components.insert("PathSweep".into(), sweep_json);
        }
        ent.components.insert("Model".into(), model);
        if input.collider {
            ent.components.insert("Collider".into(), collider);
        }
        Ok(())
    })?;
    Ok(SweepOutput {
        target: shown,
        asset,
        length,
        rings: stats.rings,
        vertices: stats.vertices,
        triangles: stats.triangles,
        bounds: [bounds.0, bounds.1],
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct SampleInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub entity: u64,
    #[serde(default)]
    pub distances: Vec<f64>,
    #[serde(default)]
    pub count: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct SamplePoint {
    pub distance: f64,
    pub position: [f32; 3],
    pub direction: [f32; 3],
}

#[derive(Serialize, JsonSchema)]
pub struct SampleOutput {
    pub kind: String,
    pub closed: bool,
    pub length: f64,
    pub segments: usize,
    pub points: Vec<SamplePoint>,
}

fn path_sample(agent: &mut Agent, input: SampleInput) -> Result<SampleOutput, Errors> {
    if input.distances.len() > MAX_SAMPLES || input.count > MAX_SAMPLES {
        return Err(bad(
            "at most 64 points per call",
            "split the range into several calls",
        ));
    }
    let id = input.entity;
    let target = WorldTarget {
        session: input.target.session.clone(),
        scene: input.target.scene.clone(),
        seed: 0,
        ticks: 0,
        input: None,
    };
    with_world(agent, &target, |_, sim, shown| {
        let world = &mut sim.world;
        let e = find(world, id).ok_or_else(|| no_path(id, shown))?;
        let path = world.get::<Path>(e).ok_or_else(|| no_path(id, shown))?;
        let curve = engine_path::build(path)
            .map_err(|m| Errors::from(Diagnostic::error(engine_path::codes::PATH, m).entity(id)))?;
        let kind = match path.kind {
            engine_path::PathKind::Straight => "Straight",
            engine_path::PathKind::Smooth => "Smooth",
            engine_path::PathKind::Handles => "Handles",
        };
        let closed = path.closed;
        let length = curve.length();
        let distances: Vec<f64> = if input.distances.is_empty() {
            let n = input.count;
            // A closed path's last point would repeat its first.
            let span = if closed { n } else { n.saturating_sub(1).max(1) };
            (0..n).map(|i| length * i as f64 / span as f64).collect()
        } else {
            input.distances.clone() // a short list, also reported back
        };
        let Some(access) = world.get_resource::<PathAccess>().copied() else {
            return Err(Diagnostic::error(codes::INTERNAL, "the path module is not loaded").into());
        };
        let points = distances
            .into_iter()
            .filter_map(|d| {
                (access.at)(world, e, d).map(|p| SamplePoint {
                    distance: curve.wrap(d),
                    position: p.position,
                    direction: p.tangent,
                })
            })
            .collect();
        Ok(SampleOutput {
            kind: kind.into(),
            closed,
            length,
            segments: curve.segments(),
            points,
        })
    })
}

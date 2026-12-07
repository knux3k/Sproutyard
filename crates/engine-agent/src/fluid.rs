//! Fluid operations (decision 0719, package PHY-5): make a field, add, remove or fill fluid,
//! and read depth, volumes and a summary.
//!
//! A live session is edited in place through the module's functions (no scene reload). A
//! scene file is edited by loading it into a scratch simulation, making the change there, and
//! writing the field's new state strings and the ledger back as one validated scene edit, so
//! a file and a session give the same bytes.
//!
//! Ownership: the scratch simulation is owned by this call and dropped at its end; what is
//! copied back is the field component's JSON and the ledger's JSON, both owned values.

use crate::edit::{EditTarget, apply, load_pending};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use engine_core::scene::Scene;
use engine_core::{Diagnostic, Errors, Sim};
use engine_fluid::Region;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "fluid_create",
            "Add a fluid field: a grid of columns in the XZ plane from `position`, `cells` [x, z] of \
             `cell_mm`, on flat ground or a height image. Fluid types come from `types` (a \
             `*.fluids.json`; empty: water).",
            true,
            fluid_create,
        ),
        op(
            "fluid_add",
            "Add `volume` m3 of a fluid type spread over an area of a field (`at` + `radius`, or \
             `rect`; neither: the whole field).",
            true,
            fluid_add,
        ),
        op(
            "fluid_remove",
            "Remove up to `volume` m3 (omit: all) of one type (omit: every type) from an area.",
            true,
            fluid_remove,
        ),
        op(
            "fluid_fill_level",
            "Fill an area with a fluid type up to world height `level` (a lake or a flood).",
            true,
            fluid_fill_level,
        ),
        op(
            "fluid_sample",
            "Fluid at world points: ground and surface height, depth per type, flow (m/s).",
            false,
            fluid_sample,
        ),
        op(
            "fluid_volume",
            "Cubic metres of each fluid type in an area of a field.",
            false,
            fluid_volume,
        ),
        op(
            "fluid_summary",
            "A field at a glance: size, wet cells, chunks awake and stepped, and per type the volume \
             stored, added and removed, with whether they balance.",
            false,
            fluid_summary,
        ),
    ]
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

/// Cubic centimetres per cubic metre: the module counts whole cm3.
const CM3: f64 = 1e6;

fn to_cm3(m3: f64, what: &str) -> Result<u64, Errors> {
    if !(0.0..=1e12).contains(&m3) {
        return Err(bad(
            format!("`{what}` must be 0 to 1e12 cubic metres"),
            "pass a volume in m3",
        ));
    }
    Ok((m3 * CM3).round() as u64)
}

/// Part of a field, in world metres.
#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
pub struct Area {
    /// Centre [x, z] of a circle; with `radius` 0 the one cell under it.
    pub at: Option<[f32; 2]>,
    #[serde(default)]
    pub radius: f32,
    /// Rectangle [x0, z0, x1, z1].
    pub rect: Option<[f32; 4]>,
}

impl Area {
    fn region(self) -> Result<Region, Errors> {
        match (self.at, self.rect) {
            (Some(_), Some(_)) => Err(bad(
                "give `at` or `rect`, not both",
                "a circle (`at`, `radius`) or a rectangle (`rect`)",
            )),
            (Some([x, z]), None) => Ok(Region::Circle {
                x,
                z,
                r: self.radius.max(0.0),
            }),
            (None, Some([x0, z0, x1, z1])) => Ok(Region::Rect { x0, z0, x1, z1 }),
            (None, None) => Ok(Region::All),
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct CreateInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: Option<u64>,
    pub name: Option<String>,
    /// Corner of cell (0, 0) in world metres (default the origin).
    #[serde(default)]
    pub position: [f32; 3],
    /// Types file relative to the scene (default "": built-in water).
    #[serde(default)]
    pub types: String,
    /// Cells along X and Z.
    pub cells: [u32; 2],
    /// Cell width in millimetres (default 500).
    pub cell_mm: Option<u32>,
    /// Types one cell holds at once, 1 to 4 (default 1).
    pub layers: Option<u32>,
    /// Flat ground height in metres above `position` (default 0) ...
    #[serde(default)]
    pub height: f32,
    /// ... or a height image (red channel; 0 is `low`, 255 is `high` metres).
    pub image: Option<String>,
    #[serde(default)]
    pub low: f32,
    #[serde(default)]
    pub high: f32,
    /// Fluid leaves through the edges (counted as removed); default walls.
    #[serde(default)]
    pub open: bool,
    /// Ticks per step (default 1).
    pub every: Option<u32>,
}

#[derive(Serialize, JsonSchema)]
pub struct CreateOutput {
    pub target: String,
    pub id: u64,
}

fn fluid_create(agent: &mut Agent, input: CreateInput) -> Result<CreateOutput, Errors> {
    let ground = match &input.image {
        Some(image) => json!({"Image": {"image": image, "low": input.low, "high": input.high}}),
        None => json!({"Flat": {"height": input.height}}),
    };
    let [px, py, pz] = input.position;
    let components = [
        (
            "Transform".to_string(),
            json!({"translation": {"x": px, "y": py, "z": pz},
                   "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
                   "scale": {"x": 1.0, "y": 1.0, "z": 1.0}}),
        ),
        (
            "FluidField".to_string(),
            json!({"types": input.types, "cells": {"x": input.cells[0], "z": input.cells[1]},
                   "cell_mm": input.cell_mm.unwrap_or(500), "layers": input.layers.unwrap_or(1),
                   "ground": ground, "edges": if input.open { "Open" } else { "Closed" },
                   "every": input.every.unwrap_or(1), "chunks": []}),
        ),
    ];
    let mut new_id = 0;
    let (target, _) = apply(agent, &input.target, |scene: &mut Scene, shown| {
        let id = input
            .id
            .unwrap_or_else(|| scene.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1);
        if scene.entities.iter().any(|e| e.id == id) {
            return Err(
                Diagnostic::error(codes::EXISTS, format!("{shown} already has entity {id}"))
                    .entity(id)
                    .fix("omit `id` to get the next free one")
                    .into(),
            );
        }
        new_id = id;
        scene.entities.push(engine_core::scene::SceneEntity {
            id,
            name: input.name.clone(),
            components: components.clone().into_iter().collect(),
        });
        Ok(())
    })?;
    // The new field is checked when the scene loads: report its problem now, not later.
    let check = WorldTarget {
        session: input.target.session.clone(),
        scene: input.target.scene.clone(),
        seed: 0,
        ticks: 0,
        input: None,
    };
    with_world(agent, &check, |_, sim, _| {
        match engine_fluid::summary(&sim.world, Some(new_id)) {
            Some(_) => Ok(()),
            None => Err(bad(
                format!("entity {new_id} was added but its field does not work"),
                "`observe_diagnostics` names the problem (codes fluid.*)",
            )),
        }
    })?;
    Ok(CreateOutput { target, id: new_id })
}

#[derive(Deserialize, JsonSchema)]
pub struct AddInput {
    #[serde(flatten)]
    pub target: EditTarget,
    /// The field's entity (default: the field with the lowest id).
    pub field: Option<u64>,
    /// Fluid type name, e.g. "water".
    pub kind: String,
    /// Cubic metres.
    pub volume: f64,
    #[serde(flatten)]
    pub area: Area,
}

#[derive(Deserialize, JsonSchema)]
pub struct RemoveInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub field: Option<u64>,
    /// One type (default: every type).
    pub kind: Option<String>,
    /// Cubic metres at most (default: all of it).
    pub volume: Option<f64>,
    #[serde(flatten)]
    pub area: Area,
}

#[derive(Deserialize, JsonSchema)]
pub struct FillInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub field: Option<u64>,
    pub kind: String,
    /// World height of the surface, metres.
    pub level: f32,
    #[serde(flatten)]
    pub area: Area,
}

#[derive(Serialize, JsonSchema)]
pub struct EditOutput {
    pub target: String,
    /// Cubic metres moved, per type.
    pub types: Vec<TypeVolume>,
}

#[derive(Serialize, JsonSchema)]
pub struct TypeVolume {
    pub kind: String,
    /// Cubic metres.
    pub volume: f64,
}

fn volumes(list: Vec<(String, u64)>) -> Vec<TypeVolume> {
    list.into_iter()
        .map(|(kind, cm3)| TypeVolume {
            kind,
            volume: cm3 as f64 / CM3,
        })
        .collect()
}

fn fluid_add(agent: &mut Agent, input: AddInput) -> Result<EditOutput, Errors> {
    let (region, cm3) = (input.area.region()?, to_cm3(input.volume, "volume")?);
    let kind = input.kind.as_str();
    change(agent, &input.target, input.field, |sim, field| {
        engine_fluid::add(&mut sim.world, field, kind, region, cm3).map(|put| vec![(kind.to_string(), put)])
    })
}

fn fluid_remove(agent: &mut Agent, input: RemoveInput) -> Result<EditOutput, Errors> {
    let region = input.area.region()?;
    let cm3 = input.volume.map(|v| to_cm3(v, "volume")).transpose()?;
    let kind = input.kind.as_deref();
    change(agent, &input.target, input.field, |sim, field| {
        engine_fluid::remove(&mut sim.world, field, kind, region, cm3)
    })
}

fn fluid_fill_level(agent: &mut Agent, input: FillInput) -> Result<EditOutput, Errors> {
    let region = input.area.region()?;
    if !input.level.is_finite() {
        return Err(bad("`level` must be a number", "a world height in metres"));
    }
    let (kind, level) = (input.kind.as_str(), input.level);
    change(agent, &input.target, input.field, |sim, field| {
        engine_fluid::fill_level(&mut sim.world, field, kind, region, level)
            .map(|put| vec![(kind.to_string(), put)])
    })
}

/// Runs one fluid edit on a session in place, or on a scene file through a scratch
/// simulation whose field state and ledger are written back.
fn change(
    agent: &mut Agent,
    target: &EditTarget,
    field: Option<u64>,
    edit: impl FnOnce(&mut Sim, Option<u64>) -> Result<Vec<(String, u64)>, String>,
) -> Result<EditOutput, Errors> {
    let failed = |m: String| bad(m, "`fluid_summary` shows the field and its types");
    match (&target.scene, &target.session) {
        (None, Some(sid)) => {
            load_pending(agent, sid)?;
            let session = crate::session::get_mut(agent, sid)?;
            let moved = edit(&mut session.sim, field).map_err(failed)?;
            session.log("edit", format!("fluid: {moved:?}"));
            Ok(EditOutput {
                target: format!("session {sid}"),
                types: volumes(moved),
            })
        }
        (Some(file), None) => {
            let scratch = WorldTarget {
                session: None,
                scene: Some(file.clone()),
                seed: 0,
                ticks: 0,
                input: None,
            };
            let (moved, after) = with_world(agent, &scratch, |_, sim, _| {
                let moved = edit(sim, field).map_err(failed)?;
                Ok((moved, sim.snapshot()))
            })?;
            let (shown, _) = apply(agent, target, |scene: &mut Scene, _| {
                copy_state(&after, scene);
                Ok(())
            })?;
            Ok(EditOutput {
                target: shown,
                types: volumes(moved),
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

/// Copies every field's state strings and the ledger from `from` into `to`.
fn copy_state(from: &Scene, to: &mut Scene) {
    for e in &mut to.entities {
        let Some(field) = e.components.get_mut("FluidField") else {
            continue;
        };
        let chunks = from
            .entities
            .iter()
            .find(|f| f.id == e.id)
            .and_then(|f| f.components.get("FluidField"))
            .and_then(|f| f.get("chunks"));
        if let (Some(chunks), Some(obj)) = (chunks, field.as_object_mut()) {
            // An owned copy: the scratch scene is dropped when the call ends.
            obj.insert("chunks".into(), chunks.clone());
        }
    }
    if let Some(ledger) = from.resources.get("FluidLedger") {
        to.resources.insert("FluidLedger".into(), ledger.clone());
    }
}

fn no_field(field: Option<u64>, shown: &str) -> Errors {
    let what = field.map_or("no working fluid field".to_string(), |i| {
        format!("no working fluid field on entity {i}")
    });
    Diagnostic::error(codes::NO_ENTITY, format!("{shown} has {what}"))
        .fix("add one with `fluid_create`; `observe_diagnostics` names a broken one (codes fluid.*)")
        .into()
}

#[derive(Deserialize, JsonSchema)]
pub struct SampleInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub field: Option<u64>,
    /// World points [x, z], at most 64.
    pub points: Vec<[f32; 2]>,
}

#[derive(Serialize, JsonSchema)]
pub struct SampleOutput {
    pub field: u64,
    /// One per point; `null` outside the field.
    pub points: Vec<Option<Point>>,
}

#[derive(Serialize, JsonSchema)]
pub struct Point {
    pub ground: f32,
    pub surface: f32,
    pub depth: f32,
    /// Depth per type, densest first.
    pub layers: Vec<(String, f32)>,
    /// Mean velocity [x, z] in m/s of the top layer.
    pub flow: [f32; 2],
}

fn fluid_sample(agent: &mut Agent, input: SampleInput) -> Result<SampleOutput, Errors> {
    if input.points.len() > 64 {
        return Err(bad("more than 64 points", "split them into several calls"));
    }
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &sim.world;
        let field = engine_fluid::summary(world, input.field)
            .ok_or_else(|| no_field(input.field, shown))?
            .field;
        let points = input
            .points
            .iter()
            .map(|&[x, z]| {
                engine_fluid::sample(world, Some(field), x, z).map(|s| Point {
                    ground: s.ground,
                    surface: s.surface,
                    depth: s.depth,
                    layers: s.layers.into_iter().map(|l| (l.kind, l.depth)).collect(),
                    flow: s.flow,
                })
            })
            .collect();
        Ok(SampleOutput { field, points })
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct VolumeInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub field: Option<u64>,
    /// One type (default: every type present).
    pub kind: Option<String>,
    #[serde(flatten)]
    pub area: Area,
}

#[derive(Serialize, JsonSchema)]
pub struct VolumeOutput {
    pub field: u64,
    pub types: Vec<TypeVolume>,
}

fn fluid_volume(agent: &mut Agent, input: VolumeInput) -> Result<VolumeOutput, Errors> {
    let region = input.area.region()?;
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &sim.world;
        let field = engine_fluid::summary(world, input.field)
            .ok_or_else(|| no_field(input.field, shown))?
            .field;
        let list =
            engine_fluid::volume(world, Some(field), region, input.kind.as_deref()).ok_or_else(|| {
                bad(
                    format!("the field has no type `{}`", input.kind.as_deref().unwrap_or("")),
                    "`fluid_summary` lists its types",
                )
            })?;
        Ok(VolumeOutput {
            field,
            types: volumes(list),
        })
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct SummaryInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub field: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct SummaryOutput {
    pub field: u64,
    pub cells: [usize; 2],
    pub cell_m: f32,
    pub layers: usize,
    pub every: u32,
    pub wet: usize,
    pub chunks: usize,
    pub awake: usize,
    pub stepped: usize,
    /// Per type: cubic metres stored, ever added and ever removed.
    pub types: Vec<TypeTotal>,
    /// Stored equals added minus removed for every type, to the cubic centimetre.
    pub conserved: bool,
    /// Every field of the world.
    pub fields: Vec<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct TypeTotal {
    pub kind: String,
    pub stored: f64,
    pub added: f64,
    pub removed: f64,
}

fn fluid_summary(agent: &mut Agent, input: SummaryInput) -> Result<SummaryOutput, Errors> {
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &sim.world;
        let s = engine_fluid::summary(world, input.field).ok_or_else(|| no_field(input.field, shown))?;
        let m3 = |v: u64| v as f64 / CM3;
        Ok(SummaryOutput {
            field: s.field,
            cells: s.cells,
            cell_m: s.cell_m,
            layers: s.layers,
            every: s.every,
            wet: s.wet,
            chunks: s.chunks,
            awake: s.awake,
            stepped: s.stepped,
            types: s
                .types
                .into_iter()
                .map(|t| TypeTotal {
                    kind: t.kind,
                    stored: m3(t.stored),
                    added: m3(t.added),
                    removed: m3(t.removed),
                })
                .collect(),
            conserved: s.conserved,
            fields: engine_fluid::fields(world),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_area_is_a_circle_a_rectangle_or_everything() {
        let all = Area::default();
        assert_eq!(all.region().unwrap(), Region::All);
        let both = Area {
            at: Some([1.0, 2.0]),
            rect: Some([0.0, 0.0, 1.0, 1.0]),
            radius: 0.0,
        };
        assert!(both.region().is_err());
        assert!(to_cm3(-1.0, "volume").is_err());
        assert_eq!(to_cm3(0.25, "volume").unwrap(), 250_000);
    }
}

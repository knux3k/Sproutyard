//! Fluid operations (decision 0719, package PHY-5): `fluid_create`, `fluid_edit` (add,
//! remove, fill to a level) and `fluid_read` (a summary, volumes in an area, points). Three
//! operations rather than seven keep the tool listing small (decision 0477).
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
            "Add a fluid field: `cells` [x, z] of `cell_mm` from `position` (XZ plane) on flat, \
             image or terrain ground; types from a `*.fluids.json` (none: water).",
            true,
            fluid_create,
        ),
        op(
            "fluid_edit",
            "Change fluid in an area (`at` + `radius`, `rect`, or the whole field): `add` `volume` \
             m3 of `kind`, `remove` up to `volume` (all) of `kind` (every type), or `fill` to world \
             height `level`.",
            true,
            fluid_edit,
        ),
        op(
            "fluid_read",
            "A field's size, chunks awake, per type m3 stored/added/removed and `conserved`; m3 per \
             type in an area; at `points` [x, z] ground, surface, depth per type, flow m/s.",
            false,
            fluid_read,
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

/// Part of a field, world metres: a circle (`at` [x, z], `radius`; 0 is one cell), a
/// rectangle (`rect` [x0, z0, x1, z1]), or neither for the whole field.
#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
pub struct Area {
    pub at: Option<[f32; 2]>,
    #[serde(default)]
    pub radius: f32,
    pub rect: Option<[f32; 4]>,
    /// Round world: points are metres on this face (0-5).
    pub face: Option<u32>,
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
    /// Corner of cell 0, 0.
    #[serde(default)]
    pub position: [f32; 3],
    /// Types file ("": water).
    #[serde(default)]
    pub types: String,
    pub cells: [u32; 2],
    /// Default 500.
    pub cell_mm: Option<u32>,
    /// Types per cell, 1-4 (default 1).
    pub layers: Option<u32>,
    /// Flat ground height, or `image` (red 0 `low`, 255 `high`, metres).
    #[serde(default)]
    pub height: f32,
    pub image: Option<String>,
    #[serde(default)]
    pub low: f32,
    #[serde(default)]
    pub high: f32,
    /// Fluid leaves at edges.
    #[serde(default)]
    pub open: bool,
    /// Terrain ground: samples a cell side, 1-8.
    pub ground_detail: Option<u32>,
    /// Ticks per step (default 1).
    pub every: Option<u32>,
}

#[derive(Serialize, JsonSchema)]
pub struct CreateOutput {
    pub target: String,
    pub id: u64,
}

fn fluid_create(agent: &mut Agent, input: CreateInput) -> Result<CreateOutput, Errors> {
    let ground = match (&input.image, input.ground_detail) {
        (_, Some(detail)) => json!({"Ground": {"detail": detail}}),
        (Some(image), None) => json!({"Image": {"image": image, "low": input.low, "high": input.high}}),
        (None, None) => json!({"Flat": {"height": input.height}}),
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

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Add,
    Remove,
    Fill,
}

#[derive(Deserialize, JsonSchema)]
pub struct EditInput {
    #[serde(flatten)]
    pub target: EditTarget,
    /// Field entity (default: lowest id).
    pub field: Option<u64>,
    pub mode: Mode,
    pub kind: Option<String>,
    /// m3.
    pub volume: Option<f64>,
    /// World height, for `fill`.
    pub level: Option<f32>,
    #[serde(flatten)]
    pub area: Area,
}

#[derive(Serialize, JsonSchema)]
pub struct EditOutput {
    pub target: String,
    /// m3 moved per type.
    pub types: Vec<TypeVolume>,
}

#[derive(Serialize, JsonSchema)]
pub struct TypeVolume {
    pub kind: String,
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

/// The region on the field's plane: on a round world with `face`, moved onto the strip.
fn on_plane(
    world: &bevy_ecs::world::World,
    field: Option<u64>,
    area: Area,
    region: Region,
) -> Result<Region, String> {
    match area.face {
        Some(f) => Ok(region.shifted(engine_fluid::face_offset(world, field, f)?)),
        None => Ok(region),
    }
}

fn fluid_edit(agent: &mut Agent, input: EditInput) -> Result<EditOutput, Errors> {
    let region = input.area.region()?;
    let area = input.area;
    let cm3 = input.volume.map(|v| to_cm3(v, "volume")).transpose()?;
    let kind = input.kind.as_deref();
    let need_kind = || kind.ok_or_else(|| bad("`kind` is needed", "name a type, e.g. \"water\""));
    match input.mode {
        Mode::Add => {
            let (kind, cm3) = (
                need_kind()?,
                cm3.ok_or_else(|| bad("`volume` is needed", "m3 to add"))?,
            );
            change(agent, &input.target, input.field, |sim, field| {
                let region = on_plane(&sim.world, field, area, region)?;
                engine_fluid::add(&mut sim.world, field, kind, region, cm3)
                    .map(|put| vec![(kind.to_string(), put)])
            })
        }
        Mode::Remove => change(agent, &input.target, input.field, |sim, field| {
            let region = on_plane(&sim.world, field, area, region)?;
            engine_fluid::remove(&mut sim.world, field, kind, region, cm3)
        }),
        Mode::Fill => {
            let kind = need_kind()?;
            let level = input
                .level
                .filter(|l| l.is_finite())
                .ok_or_else(|| bad("`fill` needs `level`", "a world height in metres"))?;
            change(agent, &input.target, input.field, |sim, field| {
                let region = on_plane(&sim.world, field, area, region)?;
                engine_fluid::fill_level(&mut sim.world, field, kind, region, level)
                    .map(|put| vec![(kind.to_string(), put)])
            })
        }
    }
}

/// Runs one fluid edit on a session in place, or on a scene file through a scratch
/// simulation whose field state and ledger are written back.
fn change(
    agent: &mut Agent,
    target: &EditTarget,
    field: Option<u64>,
    edit: impl FnOnce(&mut Sim, Option<u64>) -> Result<Vec<(String, u64)>, String>,
) -> Result<EditOutput, Errors> {
    let failed = |m: String| bad(m, "`fluid_read` shows the field and its types");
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
pub struct ReadInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub field: Option<u64>,
    /// At most 64.
    #[serde(default)]
    pub points: Vec<[f32; 2]>,
    /// Volumes of one type only.
    pub kind: Option<String>,
    #[serde(flatten)]
    pub area: Area,
}

#[derive(Serialize, JsonSchema)]
pub struct ReadOutput {
    pub field: u64,
    /// Every field of the world.
    pub fields: Vec<u64>,
    pub cells: [usize; 2],
    pub cell_m: f32,
    pub layers: usize,
    pub every: u32,
    pub wet: usize,
    pub chunks: usize,
    pub awake: usize,
    pub stepped: usize,
    /// Per type m3: stored, ever added, ever removed.
    pub totals: Vec<(String, f64, f64, f64)>,
    pub conserved: bool,
    /// m3 per type in the area.
    pub area: Vec<TypeVolume>,
    /// Per point (null outside): ground, surface, depth, layers (type, depth), flow [x, z].
    pub points: Vec<Option<Point>>,
    /// `meet` cells now (first 32): event, cell, x z.
    pub meets: Vec<(String, [usize; 2], [f32; 2])>,
    /// Open fine tiles [x, z].
    pub tiles: Vec<[u32; 2]>,
}

#[derive(Serialize, JsonSchema)]
pub struct Point {
    pub ground: f32,
    pub surface: f32,
    pub depth: f32,
    pub layers: Vec<(String, f32)>,
    pub flow: [f32; 2],
    /// (layer, dissolved type, share).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dissolved: Vec<(String, String, f32)>,
}

fn fluid_read(agent: &mut Agent, input: ReadInput) -> Result<ReadOutput, Errors> {
    if input.points.len() > 64 {
        return Err(bad("more than 64 points", "split them into several calls"));
    }
    let region = input.area.region()?;
    with_world(agent, &input.target, |_, sim, shown| {
        let world = &sim.world;
        let s = engine_fluid::summary(world, input.field).ok_or_else(|| no_field(input.field, shown))?;
        let field = s.field;
        let dx = match input.area.face {
            Some(f) => engine_fluid::face_offset(world, Some(field), f)
                .map_err(|m| bad(m, "`face` is for a field on a round world, 0 to 5"))?,
            None => 0.0,
        };
        let region = region.shifted(dx);
        let list =
            engine_fluid::volume(world, Some(field), region, input.kind.as_deref()).ok_or_else(|| {
                bad(
                    format!("the field has no type `{}`", input.kind.as_deref().unwrap_or("")),
                    "`totals` lists its types",
                )
            })?;
        let points = input
            .points
            .iter()
            .map(|&[x, z]| {
                engine_fluid::sample(world, Some(field), x + dx, z).map(|p| {
                    // The answer owns its strings: each dissolved entry names its layer.
                    let dissolved = p
                        .layers
                        .iter()
                        .flat_map(|l| l.dissolved.iter().map(|(k, f)| (l.kind.clone(), k.clone(), *f)))
                        .collect();
                    Point {
                        ground: p.ground,
                        surface: p.surface,
                        depth: p.depth,
                        // Gases follow the layers as (gas, m3 per m2 of column).
                        layers: p
                            .layers
                            .into_iter()
                            .map(|l| (l.kind, l.depth))
                            .chain(p.gases)
                            .collect(),
                        flow: p.flow,
                        dissolved,
                    }
                })
            })
            .collect();
        let m3 = |v: u64| v as f64 / CM3;
        Ok(ReadOutput {
            field,
            fields: engine_fluid::fields(world),
            cells: s.cells,
            cell_m: s.cell_m,
            layers: s.layers,
            every: s.every,
            wet: s.wet,
            chunks: s.chunks,
            awake: s.awake,
            stepped: s.stepped,
            totals: s
                .types
                .into_iter()
                .map(|t| (t.kind, m3(t.stored), m3(t.added), m3(t.removed)))
                .collect(),
            conserved: s.conserved,
            area: volumes(list),
            points,
            meets: engine_fluid::meetings(world, Some(field))
                .unwrap_or_default()
                .into_iter()
                .map(|m| (m.event, m.cell, m.at))
                .collect(),
            tiles: s.tiles,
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
            face: None,
        };
        assert!(both.region().is_err());
        assert!(to_cm3(-1.0, "volume").is_err());
        assert_eq!(to_cm3(0.25, "volume").unwrap(), 250_000);
    }
}

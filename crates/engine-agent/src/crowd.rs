//! Crowd operations (package NAV-5, decision 0492): add and remove rows, send rows to a goal,
//! take one out as an entity and put it back, and read a crowd in numbers. Rows change while
//! a world runs, so the edits act on a live session; a scene file starts its rows with
//! `CrowdSpawn` components. `crowd_info` reads a session or a scene run for some ticks.
//!
//! Ownership: each call borrows the session's simulation for its length; inputs and outputs
//! are owned values.

use crate::edit::load_pending;
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use engine_core::module::{CrowdFilter, CrowdRowLook, CrowdRowPose, CrowdTarget};
use engine_core::{Diagnostic, Errors, Sim};
use engine_nav::crowd::{self, CrowdSummary};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "crowd_add",
            "Add `count` rows to a Crowd in a session, scattered over `spread` m round `at`, \
             heading for goal index `goal`, of kind `kind`; or one row at each of `points`.",
            true,
            add,
        ),
        op(
            "crowd_remove",
            "Remove crowd rows: `rows`, those that pass a filter (`goal`, `kind`, `tag`, \
             `near`), or `all`.",
            true,
            remove,
        ),
        op(
            "crowd_goal",
            "Send crowd rows in a session to goal index `goal`: those in `rows`, or every row \
             that passes the filter (`from_goal`, `kind`, `tag`, `near`).",
            true,
            goal,
        ),
        op(
            "crowd_send",
            "Send crowd rows in a session to a place of their own (NAV-8): `to_point`, or follow \
             row `to_row` or entity `to_entity`; rows in `rows`, or those that pass the filter. \
             `to_points`: a point per row of `rows`.",
            true,
            send,
        ),
        op(
            "crowd_look",
            "Rows' own looks (ANI-12, meanings in `CrowdLooks`): `second` [r, g, b, strength], \
             `fade` 0-1, `patch` (0 none), `place`, `hide` bits; none given: plain. `body` \
             alone: the rows' body (ANI-13, 0 none), the look kept. `clip` with `yaw_degrees`: \
             hold that clip, for example lying down (-1: none).",
            true,
            look,
        ),
        op(
            "crowd_near",
            "Who stands near whom (NAV-9): for each row in `rows`, up to `max` rows of the crowd \
             within `radius` m, nearest first; one shared lookup per crowd until the rows change.",
            false,
            near,
        ),
        op(
            "crowd_take",
            "Take crowd row `row` out of a session's crowd as an entity (picked up, spoken to), \
             or `put` such an entity back as its row where it stands.",
            true,
            take,
        ),
        op(
            "crowd_info",
            "A Crowd in numbers: rows per status, band and goal, the busiest `cells` with rows \
             per goal, flow fields built, events; `row` gives one row.",
            false,
            info,
        ),
    ]
}

fn bad(message: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message.into())
        .fix("`crowd_info` shows the crowd's rows, goals and fields")
        .into()
}

/// Runs a crowd edit on a live session.
fn in_session<T>(
    agent: &mut Agent,
    session: &str,
    what: &str,
    f: impl FnOnce(&mut Sim) -> Result<T, String>,
) -> Result<T, Errors> {
    load_pending(agent, session)?;
    let s = crate::session::get_mut(agent, session)?;
    let out = f(&mut s.sim).map_err(bad)?;
    s.log("edit", format!("crowd: {what}"));
    Ok(out)
}

/// Which rows: every condition given must hold.
#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
pub struct Filter {
    pub kind: Option<u32>,
    pub tag: Option<u32>,
    /// World x, y, z and radius.
    pub near: Option<[f32; 4]>,
}

#[derive(Deserialize, JsonSchema)]
pub struct AddInput {
    pub session: String,
    /// The entity with the `Crowd`.
    pub crowd: u64,
    /// Default 1, at most 10,000 a call.
    pub count: Option<u32>,
    /// Where `count` rows go (unused with `points`).
    #[serde(default)]
    pub at: [f32; 3],
    /// One row at each point instead (at most 10,000).
    pub points: Option<Vec<[f32; 3]>>,
    /// Metres; default 0 (all at `at`, moved to the nearest open cell).
    pub spread: Option<f32>,
    pub goal: u32,
    pub kind: Option<u32>,
    pub tag: Option<u32>,
}

#[derive(Serialize, JsonSchema)]
pub struct AddOutput {
    pub added: usize,
    /// The first rows added (at most 32).
    pub rows: Vec<u32>,
}

fn add(agent: &mut Agent, input: AddInput) -> Result<AddOutput, Errors> {
    if let Some(points) = &input.points {
        let mut rows = in_session(agent, &input.session, "add", |sim| {
            crowd::add_rows_at(
                &mut sim.world,
                input.crowd,
                points,
                input.goal,
                input.kind.unwrap_or(0),
                input.tag.unwrap_or(0),
            )
        })?;
        let added = rows.len();
        rows.truncate(32);
        return Ok(AddOutput { added, rows });
    }
    let count = input.count.unwrap_or(1);
    if count > 10_000 {
        return Err(bad("`count` is at most 10,000 a call"));
    }
    let mut rows = in_session(agent, &input.session, "add", |sim| {
        crowd::add_rows(
            &mut sim.world,
            input.crowd,
            input.at,
            input.spread.unwrap_or(0.0),
            count,
            input.goal,
            input.kind.unwrap_or(0),
            input.tag.unwrap_or(0),
        )
    })?;
    let added = rows.len();
    rows.truncate(32);
    Ok(AddOutput { added, rows })
}

#[derive(Deserialize, JsonSchema)]
pub struct RemoveInput {
    pub session: String,
    pub crowd: u64,
    /// By index. Left out: the filter decides.
    #[schemars(with = "Vec<u32>")]
    #[serde(default)]
    pub rows: Option<Vec<u32>>,
    pub goal: Option<u32>,
    #[serde(flatten)]
    pub filter: Filter,
    /// Every row.
    #[serde(default)]
    pub all: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct CountOutput {
    pub rows: u32,
}

fn remove(agent: &mut Agent, input: RemoveInput) -> Result<CountOutput, Errors> {
    let filter = CrowdFilter {
        goal: input.goal,
        kind: input.filter.kind,
        tag: input.filter.tag,
        near: input.filter.near,
    };
    let listed = match input.rows {
        Some(r) if r.is_empty() => return Ok(CountOutput { rows: 0 }),
        Some(r) => r,
        None => {
            let any = filter.goal.is_some()
                || filter.kind.is_some()
                || filter.tag.is_some()
                || filter.near.is_some();
            if !any && !input.all {
                return Err(crate::bad_input(
                    "nothing says which rows to remove",
                    "give `rows`, a filter (`goal`, `kind`, `tag`, `near`), or `all: true`",
                ));
            }
            Vec::new()
        }
    };
    let rows = in_session(agent, &input.session, "remove", |sim| {
        crowd::remove_rows(&mut sim.world, input.crowd, &listed, &filter)
    })?;
    Ok(CountOutput { rows })
}

#[derive(Deserialize, JsonSchema)]
pub struct GoalInput {
    pub session: String,
    pub crowd: u64,
    /// The goal index to head for.
    pub goal: u32,
    #[schemars(with = "Vec<u32>")]
    #[serde(default)]
    pub rows: Option<Vec<u32>>,
    /// Only rows heading for this goal now.
    pub from_goal: Option<u32>,
    #[serde(flatten)]
    pub filter: Filter,
}

fn goal(agent: &mut Agent, input: GoalInput) -> Result<CountOutput, Errors> {
    let filter = CrowdFilter {
        goal: input.from_goal,
        kind: input.filter.kind,
        tag: input.filter.tag,
        near: input.filter.near,
    };
    // An empty list is no rows; only a list left out means the filter's.
    if input.rows.as_ref().is_some_and(Vec::is_empty) {
        return Ok(CountOutput { rows: 0 });
    }
    let listed = input.rows.unwrap_or_default();
    let rows = in_session(agent, &input.session, "goal", |sim| {
        crowd::set_goal(&mut sim.world, input.crowd, &listed, &filter, input.goal)
    })?;
    Ok(CountOutput { rows })
}

#[derive(Deserialize, JsonSchema)]
pub struct SendInput {
    pub session: String,
    pub crowd: u64,
    #[schemars(with = "Vec<u32>")]
    #[serde(default)]
    pub rows: Option<Vec<u32>>,
    /// Only rows heading for this shared goal now.
    pub from_goal: Option<u32>,
    #[serde(flatten)]
    pub filter: Filter,
    /// One of these three: a world point, a row of the crowd to follow, an entity to follow.
    pub to_point: Option<[f32; 3]>,
    pub to_row: Option<u32>,
    pub to_entity: Option<u64>,
    /// Or one point per row of `rows`, in order (at most 10,000).
    pub to_points: Option<Vec<[f32; 3]>>,
}

fn send(agent: &mut Agent, input: SendInput) -> Result<CountOutput, Errors> {
    if let Some(points) = &input.to_points {
        if input.to_point.is_some() || input.to_row.is_some() || input.to_entity.is_some() {
            return Err(bad(
                "give `to_points` alone, or one of `to_point`, `to_row` and `to_entity`",
            ));
        }
        let Some(rows) = &input.rows else {
            return Err(bad("`to_points` needs `rows`, one row per point"));
        };
        let targets: Vec<CrowdTarget> = points.iter().map(|&p| CrowdTarget::Point(p)).collect();
        let rows = in_session(agent, &input.session, "send", |sim| {
            crowd::send_rows_each(&mut sim.world, input.crowd, rows, &targets)
        })?;
        return Ok(CountOutput { rows });
    }
    let target = match (input.to_point, input.to_row, input.to_entity) {
        (Some(p), None, None) => CrowdTarget::Point(p),
        (None, Some(r), None) => CrowdTarget::Row(r),
        (None, None, Some(e)) => CrowdTarget::Entity(e),
        _ => return Err(bad("give exactly one of `to_point`, `to_row` and `to_entity`")),
    };
    let filter = CrowdFilter {
        goal: input.from_goal,
        kind: input.filter.kind,
        tag: input.filter.tag,
        near: input.filter.near,
    };
    if input.rows.as_ref().is_some_and(Vec::is_empty) {
        return Ok(CountOutput { rows: 0 });
    }
    let listed = input.rows.unwrap_or_default();
    let rows = in_session(agent, &input.session, "send", |sim| {
        crowd::send_rows(&mut sim.world, input.crowd, &listed, &filter, target)
    })?;
    Ok(CountOutput { rows })
}

#[derive(Deserialize, JsonSchema)]
pub struct LookInput {
    pub session: String,
    pub crowd: u64,
    pub rows: Vec<u32>,
    // Meanings in the operation's description and `CrowdLooks`: the listing stays short.
    pub second: Option<[f32; 4]>,
    pub fade: Option<f32>,
    pub patch: Option<u32>,
    pub place: Option<u32>,
    pub hide: Option<u32>,
    pub body: Option<u32>,
    pub clip: Option<i32>,
    pub yaw_degrees: Option<f32>,
}

fn look(agent: &mut Agent, input: LookInput) -> Result<CountOutput, Errors> {
    if input.yaw_degrees.is_some() && input.clip.is_none_or(|c| c < 0) {
        return Err(bad("`yaw_degrees` goes with `clip`, the clip the rows hold"));
    }
    let pose = input.clip.map(|clip| {
        u32::try_from(clip).ok().map(|clip| CrowdRowPose {
            clip,
            yaw_degrees: input.yaw_degrees.unwrap_or(0.0),
        })
    });
    // A body or a clip given alone leaves the look as it is.
    let look_kept = input.second.is_none()
        && input.fade.is_none()
        && input.patch.is_none()
        && input.place.is_none()
        && input.hide.is_none()
        && (input.body.is_some() || pose.is_some());
    let plain = CrowdRowLook::default();
    let l = CrowdRowLook {
        second: input.second.unwrap_or(plain.second),
        fade: input.fade.unwrap_or(plain.fade),
        patch: input.patch.unwrap_or(0),
        patch_place: input.place.unwrap_or(0),
        hide: input.hide.unwrap_or(0),
    };
    let rows = in_session(agent, &input.session, "look", |sim| {
        for &r in &input.rows {
            if !look_kept {
                crowd::set_row_look(&mut sim.world, input.crowd, r, l)?;
            }
            if let Some(b) = input.body {
                crowd::set_row_body(&mut sim.world, input.crowd, r, b)?;
            }
            if let Some(p) = pose {
                crowd::set_row_pose(&mut sim.world, input.crowd, r, p)?;
            }
        }
        Ok(input.rows.len() as u32)
    })?;
    Ok(CountOutput { rows })
}

#[derive(Deserialize, JsonSchema)]
pub struct NearInput {
    pub session: String,
    pub crowd: u64,
    /// The rows asked about (at most 4,096).
    pub rows: Vec<u32>,
    /// Metres, straight through space.
    pub radius: f32,
    /// Rows given back per row asked (at most 256; default 16).
    #[serde(default = "default_near_max")]
    pub max: u32,
}

fn default_near_max() -> u32 {
    16
}

#[derive(Serialize, JsonSchema)]
pub struct NearOutput {
    /// One list per row asked, in the order asked: rows nearest first.
    pub near: Vec<Vec<u32>>,
}

fn near(agent: &mut Agent, input: NearInput) -> Result<NearOutput, Errors> {
    load_pending(agent, &input.session)?;
    let s = crate::session::get_mut(agent, &input.session)?;
    let near = crowd::near_rows(
        &mut s.sim.world,
        input.crowd,
        &input.rows,
        input.radius,
        input.max,
    )
    .map_err(bad)?;
    Ok(NearOutput { near })
}

#[derive(Deserialize, JsonSchema)]
pub struct TakeInput {
    pub session: String,
    /// With `row`: take that row out of this crowd.
    pub crowd: Option<u64>,
    pub row: Option<u32>,
    /// Or: put the row this entity stands for back.
    pub put: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct TakeOutput {
    pub entity: u64,
    pub row: u32,
}

fn take(agent: &mut Agent, input: TakeInput) -> Result<TakeOutput, Errors> {
    match (input.crowd, input.row, input.put) {
        (Some(c), Some(row), None) => {
            let entity = in_session(agent, &input.session, "take", |sim| {
                crowd::take(&mut sim.world, c, row)
            })?;
            Ok(TakeOutput { entity, row })
        }
        (None, None, Some(entity)) => {
            let row = in_session(agent, &input.session, "put", |sim| {
                crowd::put(&mut sim.world, entity)
            })?;
            Ok(TakeOutput { entity, row })
        }
        _ => Err(bad(
            "give `crowd` and `row` to take a row out, or `put` to put one back",
        )),
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct InfoInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub crowd: u64,
    /// Busiest cells to list (default 8, at most 64).
    pub cells: Option<usize>,
    /// Only rows heading for this goal.
    pub goal: Option<u32>,
    #[serde(flatten)]
    pub filter: Filter,
    /// One row in full.
    pub row: Option<u32>,
}

#[derive(Serialize)]
pub struct RowOutput {
    pub row: u32,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub status: String,
    pub goal: u32,
    pub kind: u32,
    pub tag: u32,
    pub data: [f32; 2],
    pub band: u32,
    pub pace: f32,
    /// A place of its own (goal 65535, NAV-8): a world point, a row or an entity it follows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_point: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_row: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_entity: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct InfoOutput {
    pub tick: u64,
    /// See `CrowdSummary` in the navigation crate: rows, statuses, bands, goals, fields and
    /// the busiest cells.
    #[schemars(with = "serde_json::Value")]
    pub crowd: CrowdSummary,
    /// With `row`: position, velocity, status, goal, kind, tag, data, band.
    #[schemars(with = "Option<serde_json::Value>")]
    pub row: Option<RowOutput>,
}

fn info(agent: &mut Agent, input: InfoInput) -> Result<InfoOutput, Errors> {
    let filter = CrowdFilter {
        goal: input.goal,
        kind: input.filter.kind,
        tag: input.filter.tag,
        near: input.filter.near,
    };
    let cells = input.cells.unwrap_or(8).min(64);
    with_world(agent, &input.target, |_, sim, _| {
        let tick = sim.tick();
        let crowd = crowd::summary(&sim.world, input.crowd, &filter, cells).map_err(bad)?;
        let row = match input.row {
            Some(r) => {
                let v = crowd::row_view(&sim.world, input.crowd, r).map_err(bad)?;
                let t = crowd::row_target(&sim.world, input.crowd, r);
                Some(RowOutput {
                    to_point: match t {
                        Some(CrowdTarget::Point(p)) => Some(p),
                        _ => None,
                    },
                    to_row: match t {
                        Some(CrowdTarget::Row(o)) => Some(o),
                        _ => None,
                    },
                    to_entity: match t {
                        Some(CrowdTarget::Entity(e)) => Some(e),
                        _ => None,
                    },
                    row: r,
                    position: v.position,
                    velocity: v.velocity,
                    status: v.status.to_string(),
                    goal: v.goal,
                    kind: v.kind,
                    tag: v.tag,
                    data: v.data,
                    band: v.band,
                    pace: v.pace,
                })
            }
            None => None,
        };
        Ok(InfoOutput { tick, crowd, row })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A pose given alone leaves the rows' looks, a look given alone leaves their poses, and -1
    /// takes a pose away (decision 0953).
    #[test]
    fn crowd_look_sets_poses_and_looks_apart() {
        let dir = engine_host::temp_dir("crowd-pose").unwrap();
        let scene = json!({ "format": "marionette.scene", "version": 1, "entities": [
            { "id": 10, "name": "area", "components": {
                "NavArea": { "size": { "x": 20.0, "y": 4.0, "z": 20.0 }, "cell": 1.0, "max_grade": 1.0,
                             "step_height": 0.5, "clearance": 0.5 },
                "Transform": { "translation": { "x": 0.0, "y": 0.0, "z": 0.0 },
                               "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                               "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } } } },
            { "id": 100, "name": "crowd", "components": { "Crowd": {
                "area": 10, "capacity": 8, "arrive_distance": 1.5, "state": [],
                "goals": [ { "x": 5.0, "y": 0.0, "z": 5.0 } ],
                "kinds": [ { "name": "walker", "speed": 2.0, "radius": 0.3, "draw": null,
                             "walk_clip": 0, "idle_clip": 0 } ] } } },
            { "id": 101, "name": "spawn", "components": { "CrowdSpawn": {
                "crowd": 100, "count": 4, "per_tick": 4, "at": { "x": -5.0, "y": 0.0, "z": -5.0 },
                "spread": 2.0, "goal": 0, "kind": 0, "tag": 1 } } }
        ], "resources": { "FixedStep": { "dt": 0.016666668 } } });
        std::fs::write(dir.path().join("pose.scene.json"), scene.to_string()).unwrap();
        let mut agent = Agent::new(dir.path(), false);
        let started = agent
            .call("session_start", json!({ "scene": "pose.scene.json", "seed": 1 }))
            .unwrap();
        let id = started["session"].as_str().unwrap().to_string();
        agent
            .call("session_step", json!({ "session": id, "ticks": 5 }))
            .unwrap();
        let mut set = |row: u32, fields: serde_json::Value| {
            let mut input = json!({ "session": id, "crowd": 100, "rows": [row] });
            let given = fields.as_object().unwrap().clone();
            input.as_object_mut().unwrap().extend(given);
            agent.call("crowd_look", input).unwrap();
            let w = &crate::session::get_mut(&mut agent, &id).unwrap().sim.world;
            (
                crowd::row_look(w, 100, row).map(|l| l.hide),
                crowd::row_pose(w, 100, row).map(|p| (p.clip, p.yaw_degrees)),
            )
        };
        assert_eq!(set(2, json!({ "hide": 1 })), (Some(1), None));
        let lying = Some((7, 45.0));
        assert_eq!(
            set(2, json!({ "clip": 7, "yaw_degrees": 45.0 })),
            (Some(1), lying)
        );
        assert_eq!(set(2, json!({ "hide": 3 })), (Some(3), lying));
        assert_eq!(set(2, json!({ "clip": -1 })), (Some(3), None));
        assert_eq!(set(3, json!({ "clip": 2 })), (None, Some((2, 0.0))));
    }
}

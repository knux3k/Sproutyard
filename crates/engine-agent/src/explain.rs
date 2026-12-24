//! `observe_explain` (decision 0636): why an entity is or is not visible, moving, colliding,
//! audible, clickable or animating, as the chain of facts that decides it.
//!
//! The world is the same as every `observe_*` operation's (a live session, or a scene run
//! `ticks` with `seed`); this reads a snapshot of it and its event log and never steps or
//! changes it. The facts are checked in order and the chain stops at the first that fails:
//! that one is the `cause`, with a `fix`. Facts are plain reads of the snapshot through
//! `lint::World`, the same reading the scene lints use, so the two agree.

use crate::lint::{self, Files, World};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) fn op_explain() -> Op {
    op(
        "observe_explain",
        "Why entity `id` is or is not visible, moving, colliding, audible, clickable or animating: \
         the deciding facts in order, the first failing one as `cause` with a `fix`.",
        false,
        explain,
    )
}

#[derive(Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Question {
    Visible,
    Moving,
    Colliding,
    Audible,
    Clickable,
    Animating,
}

#[derive(Deserialize, JsonSchema)]
pub struct ExplainInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub id: u64,
    pub question: Question,
}

#[derive(Serialize, JsonSchema, Debug)]
pub struct Fact {
    pub fact: &'static str,
    pub value: Value,
    pub ok: bool,
}

#[derive(Serialize, JsonSchema, Debug)]
pub struct ExplainOutput {
    pub tick: u64,
    pub id: u64,
    /// True when every fact holds.
    pub answer: bool,
    pub facts: Vec<Fact>,
    /// The first fact that does not hold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// A fact this tool could not decide (a file past what it reads): the chain stops there
    /// without a cause, and `answer` is false.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<&'static str>,
}

/// Longest text value kept in a fact (the answer stays under 2 KB).
const VALUE_CHARS: usize = 80;

/// The facts so far; stops taking more after the first failure.
struct Chain {
    facts: Vec<Fact>,
    cause: Option<&'static str>,
    fix: Option<String>,
    unknown: Option<&'static str>,
}

impl Chain {
    fn new() -> Self {
        Self {
            facts: Vec::new(),
            cause: None,
            fix: None,
            unknown: None,
        }
    }

    /// Records a fact that could not be decided, with why: the chain stops, with no cause.
    fn unknown(&mut self, fact: &'static str, why: &str) {
        if self.cause.is_some() || self.unknown.is_some() {
            return;
        }
        self.facts.push(Fact {
            fact,
            value: json!({ "unknown": why }),
            ok: false,
        });
        self.unknown = Some(fact);
    }

    /// Records a fact; false when the chain has stopped (this or an earlier fact failed).
    fn check(&mut self, fact: &'static str, value: Value, ok: bool, fix: &str) -> bool {
        if self.cause.is_some() {
            return false;
        }
        let value = match value {
            Value::String(s) if s.chars().count() > VALUE_CHARS => {
                Value::String(s.chars().take(VALUE_CHARS).collect::<String>() + "...")
            }
            v => v,
        };
        self.facts.push(Fact { fact, value, ok });
        if !ok {
            self.cause = Some(fact);
            self.fix = Some(fix.to_string());
        }
        ok
    }

    fn done(&self) -> bool {
        self.cause.is_some() || self.unknown.is_some()
    }
}

fn explain(agent: &mut Agent, input: ExplainInput) -> Result<ExplainOutput, Errors> {
    with_world(agent, &input.target, |agent, sim, scene_path| {
        let snapshot = sim.snapshot();
        let dir = agent
            .resolve(scene_path)
            .ok()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
        let w = World::new(&snapshot, dir.as_deref());
        let Some(&i) = w.index.get(&input.id) else {
            return Err(
                Diagnostic::error(codes::NO_ENTITY, format!("no entity {}", input.id))
                    .entity(input.id)
                    .fix("list entities with observe_tree")
                    .into(),
            );
        };
        let events: Vec<&engine_core::EngineEvent> = sim
            .events()
            .events
            .iter()
            .filter(|e| e.entity == Some(input.id) || e.other == Some(input.id))
            .collect();
        let files = Files::read(&w);
        let facts = Facts {
            w: &w,
            i,
            files: &files,
            events: &events,
            tick: sim.tick(),
            dt: lint::num(w.resource("FixedStep").and_then(|s| s.get("dt"))).unwrap_or(1.0 / 60.0),
        };
        let mut c = Chain::new();
        match input.question {
            Question::Visible => facts.visible(&mut c),
            Question::Moving => facts.moving(&mut c),
            Question::Colliding => facts.colliding(&mut c),
            Question::Audible => facts.audible(&mut c),
            Question::Clickable => facts.clickable(&mut c),
            Question::Animating => facts.animating(&mut c),
        }
        Ok(ExplainOutput {
            tick: sim.tick(),
            id: input.id,
            answer: c.cause.is_none() && c.unknown.is_none(),
            facts: c.facts,
            cause: c.cause,
            fix: c.fix,
            unknown: c.unknown,
        })
    })
}

/// Everything a question reads, borrowed for one call.
struct Facts<'a> {
    w: &'a World<'a>,
    i: usize,
    files: &'a Files,
    events: &'a [&'a engine_core::EngineEvent],
    tick: u64,
    dt: f32,
}

impl Facts<'_> {
    fn get(&self, component: &str) -> Option<&Value> {
        self.w.get(self.i, component)
    }

    fn active(&self, c: &mut Chain) -> bool {
        // Name the entity whose `Inactive` switches this one off.
        let mut by = Value::Null;
        if self.w.off[self.i] {
            let mut at = Some(self.i);
            let mut steps = 0;
            while let Some(j) = at {
                if self.w.has(j, "Inactive") {
                    by = json!(self.w.scene.entities[j].id);
                    break;
                }
                steps += 1;
                if steps > 64 {
                    break;
                }
                at = self
                    .w
                    .get(j, "ChildOf")
                    .and_then(|p| p.get("parent"))
                    .and_then(Value::as_u64)
                    .and_then(|p| self.w.index.get(&p).copied());
            }
        }
        let value = if self.w.off[self.i] {
            json!({ "inactive_on": by })
        } else {
            json!(true)
        };
        c.check(
            "active",
            value,
            !self.w.off[self.i],
            "take Inactive off the entity named in the value (it switches off everything under it)",
        )
    }

    fn time_runs(&self, c: &mut Chain) -> bool {
        let t = self.w.resource("TimeControl");
        let paused = t
            .and_then(|t| t.get("paused"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let scale = lint::num(t.and_then(|t| t.get("scale"))).unwrap_or(1.0);
        let exempt = self.w.has(self.i, "WhilePaused");
        c.check(
            "time_runs",
            json!({ "paused": paused, "scale": scale }),
            exempt || (!paused && scale > 0.0),
            "game time is stopped: set TimeControl.paused false and scale above 0, or give the \
             entity WhilePaused",
        )
    }

    fn visible(&self, c: &mut Chain) {
        let w = self.w;
        if !self.active(c) {
            return;
        }
        c.check(
            "not_hidden",
            json!(!w.has(self.i, "Hidden")),
            !w.has(self.i, "Hidden"),
            "remove the Hidden component",
        );
        if self.get("UiNode").is_some() {
            self.ui_shown(c);
            return;
        }
        let kind = ["Model", "Sprite", "TileMap", "ParticleEmitter"]
            .into_iter()
            .find(|k| w.has(self.i, k));
        if !c.check(
            "draws",
            json!(kind),
            kind.is_some(),
            "nothing to draw: add Model (e.g. primitive:cube) with Material, or Sprite",
        ) {
            return;
        }
        let path = self
            .get("Model")
            .and_then(|m| m.get("asset"))
            .or_else(|| self.get("Sprite").and_then(|s| s.get("image")))
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(file) = w.file(path) {
            if !c.check(
                "file_exists",
                json!(path),
                file.exists(),
                "the file is missing: paths are relative to the scene file",
            ) {
                return;
            }
            let lower = path.to_ascii_lowercase();
            if lower.ends_with(".glb") || lower.ends_with(".gltf") {
                let meshes = lint::gltf_meshes(&file);
                c.check(
                    "meshes",
                    json!(meshes),
                    meshes != Some(0),
                    "the model file holds no mesh: export it again with its meshes",
                );
            }
        }
        let pose = w.pose[self.i];
        let scale = pose.map_or([1.0; 3], |p| p.s);
        c.check(
            "scale",
            json!(scale),
            scale.iter().all(|s| *s != 0.0),
            "a zero scale draws nothing: set Transform.scale",
        );
        let alpha = self
            .get("Material")
            .and_then(|m| m.get("base_color"))
            .or_else(|| self.get("Sprite").and_then(|s| s.get("color")))
            .and_then(|col| lint::num(col.get("a")))
            .unwrap_or(1.0);
        c.check(
            "alpha",
            json!(alpha),
            alpha > 0.0,
            "its colour's alpha is 0: raise base_color.a or color.a",
        );
        let cameras = w.cameras();
        if !c.check(
            "camera",
            json!(cameras.len()),
            !cameras.is_empty(),
            "no camera is on: add an entity with Camera and Transform",
        ) {
            return;
        }
        let Some((centre, radius)) = w.drawing(self.i) else {
            return;
        };
        let seen_by = cameras
            .iter()
            .find(|(ci, pose)| w.sees(*ci, pose, centre, radius))
            .map(|(ci, _)| *ci);
        if !c.check(
            "in_view",
            json!({ "position": centre, "seen_by": seen_by.map(|ci| w.scene.entities[ci].id) }),
            seen_by.is_some(),
            "no camera's view holds it (behind, aside or past `far`): move it or turn the \
             camera (LookAt); observe_screenshot shows the view",
        ) {
            return;
        }
        if let (Some(ci), Some(mask)) = (seen_by, self.get("RenderLayers").and_then(|r| r.get("mask"))) {
            let mine = mask.as_u64().unwrap_or(u64::MAX);
            let cams = w
                .get(ci, "RenderLayers")
                .and_then(|r| r.get("mask"))
                .and_then(Value::as_u64)
                .unwrap_or(u64::MAX);
            c.check(
                "render_layers",
                json!({ "entity": mine, "camera": cams }),
                mine & cams != 0,
                "its RenderLayers share no bit with the camera's: add the camera's bit",
            );
        }
        if w.has(self.i, "Model") && !w.has(self.i, "Emissive") && !w.has(self.i, "ShaderMaterial") {
            let lights = w
                .on()
                .filter(|&j| {
                    ["DirectionalLight", "PointLight", "SpotLight"]
                        .iter()
                        .any(|l| w.has(j, l))
                })
                .count();
            let ambient = ["AmbientLight", "SkyLight", "Environment", "Sky"]
                .iter()
                .any(|r| w.resource(r).is_some());
            c.check(
                "lit",
                json!({ "lights": lights, "ambient_or_sky": ambient }),
                lights > 0 || ambient,
                "drawn black: add a DirectionalLight or the AmbientLight resource",
            );
        }
    }

    /// A screen node: drawn, of some size, on screen.
    fn ui_shown(&self, c: &mut Chain) {
        let w = self.w;
        let draws = ["UiRect", "UiText", "UiImage"]
            .into_iter()
            .find(|k| w.has(self.i, k));
        if !c.check(
            "draws",
            json!(draws),
            draws.is_some(),
            "a UiNode alone draws nothing: add UiRect, UiText or UiImage",
        ) {
            return;
        }
        self.node_placed(c);
        let alpha = self
            .get(draws.unwrap_or("UiRect"))
            .and_then(|d| d.get("color"))
            .and_then(|col| lint::num(col.get("a")))
            .unwrap_or(1.0);
        c.check(
            "alpha",
            json!(alpha),
            alpha > 0.0,
            "its colour's alpha is 0: raise color.a",
        );
    }

    fn node_placed(&self, c: &mut Chain) -> bool {
        let Some(node) = self.get("UiNode") else {
            return c.check(
                "ui_node",
                json!(false),
                false,
                "add a UiNode with a size in pixels",
            );
        };
        let size = [
            lint::num(node.get("size").and_then(|s| s.get("x"))).unwrap_or(0.0),
            lint::num(node.get("size").and_then(|s| s.get("y"))).unwrap_or(0.0),
        ];
        if !c.check(
            "node_size",
            json!(size),
            size[0] > 0.0 && size[1] > 0.0,
            "give UiNode.size a width and height in pixels",
        ) {
            return false;
        }
        let off = lint::node_off_screen(self.w, self.i, node, size);
        c.check(
            "on_screen",
            json!(!off),
            !off,
            "offset is in pixels from the anchor point (+x right, +y down): bring it within the screen",
        )
    }

    fn moving(&self, c: &mut Chain) {
        let w = self.w;
        if !self.active(c) || !self.time_runs(c) {
            return;
        }
        const MOVERS: [&str; 9] = [
            "Velocity",
            "RigidBody",
            "CharacterController",
            "CharacterInput",
            "Script",
            "Tweens",
            "Follow",
            "NavAgent",
            "ChildOf",
        ];
        let movers: Vec<&str> = MOVERS.into_iter().filter(|m| w.has(self.i, m)).collect();
        if !c.check(
            "mover",
            json!(movers),
            !movers.is_empty(),
            "nothing moves it: add RigidBody (Dynamic), Velocity, Tweens, or move it from a script",
        ) {
            return;
        }
        if let Some(kind) = lint::body_kind(w, self.i) {
            if !c.check(
                "body_kind",
                json!(kind),
                kind != "Fixed",
                "a Fixed body never moves: use Dynamic (physics moves it) or Kinematic (you do)",
            ) {
                return;
            }
            if kind == "Dynamic" {
                let g = lint::num(self.get("RigidBody").and_then(|b| b.get("gravity_scale"))).unwrap_or(1.0);
                let pushed = g != 0.0 || self.speed() > 0.0 || w.has(self.i, "ExternalForce");
                if !c.check(
                    "pushed",
                    json!({ "gravity_scale": g }),
                    pushed,
                    "no gravity and no force: set gravity_scale, ExternalForce or ExternalImpulse",
                ) {
                    return;
                }
            }
        }
        if let Some(cc) = self.get("CharacterController")
            && !w.has(self.i, "CharacterInput")
        {
            let names: Vec<&str> = ["move_x", "move_forward"]
                .iter()
                .filter_map(|k| cc.get(*k).and_then(Value::as_str))
                .filter(|s| !s.is_empty())
                .collect();
            let bound = self.files.bound.as_ref();
            let ok = !names.is_empty() && names.iter().any(|n| bound.is_some_and(|b| b.contains(*n)));
            if !c.check(
                "input",
                json!({ "actions": names, "map": bound.is_some() }),
                ok,
                "the controller's move actions are not bound: name them in CharacterController and \
                 bind them in the action map (input_bind), or drive it with CharacterInput",
            ) {
                return;
            }
        }
        // Physics writes `Velocity` only on bodies that carry one, so without it the speed is
        // unknown and the chain ends here.
        let speed = self.speed();
        if self.get("Velocity").is_some() {
            c.check(
                "speed",
                json!(speed),
                speed > 1e-4,
                "it is at rest now: something holds it (ground, damping, lock) or nothing pushes it; \
                 observe_events lists its collisions",
            );
        }
    }

    fn speed(&self) -> f32 {
        lint::v3(self.get("Velocity")).map_or(0.0, |v| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt())
    }

    fn colliding(&self, c: &mut Chain) {
        let w = self.w;
        if !self.active(c) {
            return;
        }
        if !c.check(
            "collider",
            json!(lint::has_collider(w, self.i)),
            lint::has_collider(w, self.i),
            "add a Collider (sizes before Transform.scale)",
        ) {
            return;
        }
        let me = lint::layers(w, self.i);
        let moves = |j: usize| {
            matches!(lint::body_kind(w, j), Some("Dynamic") | Some("Kinematic"))
                || w.has(j, "CharacterController")
        };
        let i_moves = moves(self.i);
        let others: Vec<usize> = w
            .on()
            .filter(|&j| j != self.i && (w.has(j, "Collider") || w.has(j, "TileMap")))
            .collect();
        let meeting: Vec<usize> = others
            .iter()
            .copied()
            .filter(|&j| lint::meet(me, lint::layers(w, j)))
            .collect();
        if !c.check(
            "layers_meet",
            json!({ "member": me.0, "collides_with": me.1, "colliders_met": meeting.len(), "others": others.len() }),
            !meeting.is_empty(),
            "no other collider's layers meet its own: each side's member needs a bit in the \
             other's collides_with",
        ) {
            return;
        }
        let partner = i_moves || meeting.iter().any(|&j| moves(j));
        if !c.check(
            "something_moves",
            json!({ "self": i_moves }),
            partner,
            "two static colliders never meet: give one a RigidBody (Dynamic or Kinematic)",
        ) {
            return;
        }
        if i_moves && !w.has(self.i, "ContinuousCollision") {
            let size = self.smallest_half_size();
            let step = self.speed() * self.dt;
            if !c.check(
                "not_tunnelling",
                json!({ "step_m": step, "half_size_m": size }),
                step <= size,
                "it moves further per tick than its own size and can pass through thin walls: add \
                 ContinuousCollision",
            ) {
                return;
            }
        }
        let touched = self
            .events
            .iter()
            .filter(|e| e.kind == "collision_started")
            .count();
        c.check(
            "touched",
            json!({ "collision_started": touched, "tick": self.tick }),
            touched > 0,
            "nothing touched it in this run: run more ticks, or check where it is with observe_overlap",
        );
    }

    fn smallest_half_size(&self) -> f32 {
        let shape = self.get("Collider").and_then(|c| c.get("shape"));
        let k = self.w.pose[self.i].map_or(1.0, |p| p.s.iter().fold(f32::MAX, |a, s| a.min(s.abs())));
        let raw = shape.and_then(|s| {
            if let Some(b) = s.get("Ball") {
                lint::num(b.get("radius"))
            } else if let Some(b) = s.get("Cuboid").or_else(|| s.get("RoundCuboid")) {
                lint::v3(b.get("half_extents")).map(|h| h[0].min(h[1]).min(h[2]))
            } else if let Some(b) = s.get("Capsule").or_else(|| s.get("Cylinder")) {
                lint::num(b.get("radius"))
            } else {
                None
            }
        });
        raw.map_or(f32::MAX, |r| r * k)
    }

    fn audible(&self, c: &mut Chain) {
        let w = self.w;
        if !self.active(c) {
            return;
        }
        let source = ["AudioSource", "Music", "SoundCues"]
            .into_iter()
            .find(|k| w.has(self.i, k));
        if !c.check(
            "source",
            json!(source),
            source.is_some(),
            "add an AudioSource with a sound file (or Music for layered music)",
        ) {
            return;
        }
        if let Some(a) = self.get("AudioSource") {
            let sound = a.get("sound").and_then(Value::as_str).unwrap_or("");
            if let Some(file) = w.file(sound)
                && !c.check(
                    "file_exists",
                    json!(sound),
                    file.exists(),
                    "the sound file is missing: paths are relative to the scene file",
                )
            {
                return;
            }
            let volume = lint::num(a.get("volume")).unwrap_or(1.0);
            if !c.check(
                "volume",
                json!(volume),
                volume > 0.0,
                "volume is 0: set it (1.0 is as recorded)",
            ) {
                return;
            }
            let trigger = a.get("trigger").cloned().unwrap_or(Value::Null);
            if let Some(action) = trigger
                .get("OnAction")
                .and_then(|t| t.get("action"))
                .and_then(Value::as_str)
            {
                let bound =
                    self.files.bound.as_ref().is_some_and(|b| b.contains(action)) || action.contains('.');
                if !c.check(
                    "trigger",
                    trigger.clone(),
                    bound,
                    "its OnAction action is not bound in the action map: bind it (input_bind)",
                ) {
                    return;
                }
            } else if trigger.as_str() == Some("OnCollision") {
                if !c.check(
                    "trigger",
                    trigger.clone(),
                    lint::has_collider(w, self.i),
                    "OnCollision needs a Collider on the entity",
                ) {
                    return;
                }
            } else if trigger.as_str() == Some("OnJump")
                && !c.check(
                    "trigger",
                    trigger.clone(),
                    w.has(self.i, "CharacterController"),
                    "OnJump plays when its CharacterController jumps: add one, or pick another trigger",
                )
            {
                return;
            }
        }
        let listener = w.on().find(|&j| w.has(j, "AudioListener"));
        let Some(li) = listener else {
            c.check(
                "listener",
                json!(null),
                false,
                "no AudioListener is on: add one (usually on the camera)",
            );
            return;
        };
        let lv = lint::num(w.get(li, "AudioListener").and_then(|l| l.get("volume"))).unwrap_or(1.0);
        if !c.check(
            "listener",
            json!({ "id": w.scene.entities[li].id, "volume": lv }),
            lv > 0.0,
            "the AudioListener's volume is 0: raise it",
        ) {
            return;
        }
        if !w.has(self.i, "SoundSpatial")
            && let (Some(a), Some(b)) = (w.pose[self.i], w.pose[li])
        {
            let d = engine_core::vmath::len(engine_core::vmath::sub(a.t, b.t));
            let gain = 1.0 / (1.0 + d);
            if !c.check(
                "near_enough",
                json!({ "distance_m": d, "falloff": gain }),
                gain > 0.01,
                "it is so far from the listener that gain falls to almost nothing: move it closer, \
                 or set SoundSpatial with a larger max_distance",
            ) {
                return;
            }
        }
        if c.done() {
            return;
        }
        let played = self
            .events
            .iter()
            .filter(|e| e.kind == "sound" || e.kind.starts_with("music"))
            .count();
        c.check(
            "played",
            json!({ "sounds": played, "tick": self.tick }),
            played > 0,
            "it has not played in this run: its trigger has not happened yet (run more ticks)",
        );
    }

    fn clickable(&self, c: &mut Chain) {
        let w = self.w;
        if !self.active(c) {
            return;
        }
        c.check(
            "not_hidden",
            json!(!w.has(self.i, "Hidden")),
            !w.has(self.i, "Hidden"),
            "remove the Hidden component",
        );
        let action = self
            .get("UiButton")
            .and_then(|b| b.get("action"))
            .and_then(Value::as_str);
        if !c.check(
            "button",
            json!(action),
            action.is_some_and(|a| !a.is_empty()),
            "add UiButton with an `action` name (a click sets it to 1 for one tick)",
        ) {
            return;
        }
        if !self.node_placed(c) {
            return;
        }
        if let Some(canvas) = self
            .get("UiOnCanvas")
            .and_then(|o| o.get("canvas"))
            .and_then(Value::as_u64)
            .and_then(|id| w.index.get(&id))
        {
            let interactive = w
                .get(*canvas, "UiCanvas")
                .and_then(|u| u.get("interactive"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !c.check(
                "canvas_interactive",
                json!(interactive),
                interactive,
                "its UiCanvas has interactive false: set it true",
            ) {
                return;
            }
        }
        if let Some(over) = self.covered_by() {
            c.check(
                "not_covered",
                json!({ "by": w.scene.entities[over].id }),
                false,
                "a button on a higher layer covers its centre and takes the click: move one or \
                 change UiNode.layer",
            );
            return;
        }
        let name = action.unwrap_or("");
        let read = name.contains('.')
            || self.files.scripts.values().any(|t| {
                lint::literal_calls(t, &["action", "pressed", "justPressed"])
                    .iter()
                    .any(|a| a == name)
            });
        // Only the scripts' own files are read, not what they import.
        if !read && self.files.scripts.values().any(|t| t.contains("import ")) {
            c.unknown(
                "action_read",
                "no script file reads it, and their imports are not read here",
            );
            return;
        }
        c.check(
            "action_read",
            json!(name),
            read,
            "no script reads its action: read it with engine.justPressed(name) in a script",
        );
    }

    /// The top button over this button's centre on a 1280x720 screen, if it is another one.
    fn covered_by(&self) -> Option<usize> {
        let w = self.w;
        let (sw, sh) = (1280.0, 720.0);
        let rect = |j: usize| lint::node_rect(w, j, sw, sh);
        let (x, y, nw, nh) = rect(self.i)?;
        let (cx, cy) = (x + nw * 0.5, y + nh * 0.5);
        let layer = |j: usize| {
            w.get(j, "UiNode")
                .and_then(|n| n.get("layer"))
                .and_then(Value::as_i64)
                .unwrap_or(0)
        };
        let me = (layer(self.i), w.scene.entities[self.i].id);
        w.shown()
            .filter(|&j| {
                j != self.i && w.has(j, "UiButton") && !w.has(j, "UiOnCanvas") && !w.has(self.i, "UiOnCanvas")
            })
            .filter(|&j| (layer(j), w.scene.entities[j].id) > me)
            .find(|&j| {
                rect(j).is_some_and(|(bx, by, bw, bh)| cx >= bx && cx < bx + bw && cy >= by && cy < by + bh)
            })
    }

    fn animating(&self, c: &mut Chain) {
        let w = self.w;
        if !self.active(c) || !self.time_runs(c) {
            return;
        }
        let driver = ["Animator", "AnimGraph"].into_iter().find(|k| w.has(self.i, k));
        if !c.check(
            "animator",
            json!(driver),
            driver.is_some(),
            "add Animator (anim_play) or AnimGraph to a Model with animations",
        ) {
            return;
        }
        let asset = self
            .get("Model")
            .and_then(|m| m.get("asset"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let file = w.file(asset);
        if !c.check(
            "model_file",
            json!(asset),
            file.as_ref().is_some_and(|f| f.exists()),
            "animation needs a glTF Model file with clips (primitives have none)",
        ) {
            return;
        }
        let Some(clips) = file.as_deref().and_then(gltf_clips) else {
            c.unknown(
                "clips",
                "the model file could not be read here (glTF JSON past 1 MiB, or damaged)",
            );
            return;
        };
        if !c.check(
            "clips",
            json!(clips.len()),
            !clips.is_empty(),
            "the model file has no animations: export it with its clips",
        ) {
            return;
        }
        let Some(layers) = self
            .get("Animator")
            .and_then(|a| a.get("layers"))
            .and_then(Value::as_array)
        else {
            return;
        };
        if !c.check(
            "layers",
            json!(layers.len()),
            !layers.is_empty(),
            "the Animator plays nothing: anim_play a clip",
        ) {
            return;
        }
        let missing: Vec<&str> = layers
            .iter()
            .filter_map(|l| l.get("clip").and_then(Value::as_str))
            .filter(|name| !clip_found(&clips, name))
            .collect();
        if !c.check(
            "clips_found",
            json!(missing),
            missing.is_empty(),
            "a layer names a clip the model does not have: anim_clips lists them",
        ) {
            return;
        }
        let weight = layers
            .iter()
            .map(|l| {
                lint::num(l.get("weight"))
                    .unwrap_or(0.0)
                    .max(lint::num(l.get("target_weight")).unwrap_or(0.0))
            })
            .fold(0.0f32, f32::max);
        if !c.check(
            "weight",
            json!(weight),
            weight > 0.0,
            "every layer has weight 0: raise target_weight",
        ) {
            return;
        }
        let speed = layers
            .iter()
            .map(|l| lint::num(l.get("speed")).unwrap_or(1.0).abs())
            .fold(0.0f32, f32::max);
        if !c.check(
            "speed",
            json!(speed),
            speed > 0.0,
            "every layer has speed 0: set speed (1 is as made)",
        ) {
            return;
        }
        let time = layers
            .iter()
            .map(|l| lint::num(l.get("time")).unwrap_or(0.0))
            .fold(0.0f32, f32::max);
        c.check(
            "advancing",
            json!({ "time": time, "tick": self.tick }),
            self.tick == 0 || time > 0.0,
            "clip time has not moved: check the anim module is in the engine and the clip loops or is not over",
        );
    }
}

/// Names of the animations in a glTF file, `None` when it cannot be read.
fn gltf_clips(path: &std::path::Path) -> Option<Vec<String>> {
    let doc = lint::gltf_json(path)?;
    Some(
        doc.get("animations")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|x| x.get("name").and_then(Value::as_str).unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// A clip name as `Animator` reads it: a name, or `#n` for the n-th clip.
fn clip_found(clips: &[String], name: &str) -> bool {
    match name.strip_prefix('#').and_then(|n| n.parse::<usize>().ok()) {
        Some(n) => n < clips.len(),
        None => clips.iter().any(|c| c == name),
    }
}

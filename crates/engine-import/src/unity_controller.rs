//! Unity animator controllers (`.controller`, text serialization) to animation graphs
//! (`*.animgraph.json`, decision 0544).
//!
//! Parameters, layers, states, blend trees and transitions map one to one where the graph
//! has the same idea; the evaluation rules line up (decision 0452):
//! - Unity tests the Any State transitions first, then the current state's in list order, and
//!   takes the first that holds; the graph tests in file order and only transitions from the
//!   current state or `*` can hold, so Any State transitions are written first.
//! - A trigger is reset when a transition uses it in Unity and after every tick in the graph:
//!   the same for a trigger set and read in the same tick, which is how scripts use them.
//! - A transition duration in normalized time becomes seconds through the source clip's
//!   length when the clip is known.
//!
//! What has no graph equivalent (sub-state machines, synced layers, direct and nested blend
//! trees, speed and cycle parameters, interruption settings) is counted per kind and left out
//! or simplified, never dropped silently.
//!
//! Ownership, for a C reader: [`convert_controller`] borrows the text and the lookup tables
//! and returns an owned [`Controller`]; the parsed documents live only during the call.

use crate::unity_yaml::{self, UnityDoc, num, object_ref, ref_file_id};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// A clip a controller can name, from a `.anim` file or a model's sub-clip.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipInfo {
    pub name: String,
    pub looping: bool,
    /// Seconds; 0 when not known.
    pub duration: f32,
}

/// Clips by (GUID of the file, file id inside it).
pub type ClipTable = BTreeMap<(String, i64), ClipInfo>;

/// A converted controller.
#[derive(Debug, Clone)]
pub struct Controller {
    pub name: String,
    /// The `marionette.animgraph` version 1 document.
    pub graph: Value,
    /// Clip names the graph uses, sorted: the model that runs it must have them.
    pub clips: Vec<String>,
    pub states: usize,
    pub transitions: usize,
    pub notes: Vec<String>,
    /// What was left out or simplified, by kind, with counts.
    pub unsupported: BTreeMap<String, usize>,
}

const CONTROLLER: u32 = 91;
const STATE_MACHINE: u32 = 1107;
const STATE: u32 = 1102;
const TRANSITION: u32 = 1101;
const BLEND_TREE: u32 = 206;

struct Ctx<'a> {
    docs: BTreeMap<i64, &'a UnityDoc>,
    clips: &'a ClipTable,
    /// Unity parameter types by name (1 float, 3 int, 4 bool, 9 trigger).
    params: BTreeMap<String, i64>,
    unsupported: BTreeMap<String, usize>,
    notes: Vec<String>,
    used: std::collections::BTreeSet<String>,
    spaces: Vec<Value>,
}

impl<'a> Ctx<'a> {
    /// The document a reference names; borrowed from the parsed file, not from `self`.
    fn doc(&self, v: &Value) -> Option<&'a UnityDoc> {
        ref_file_id(v)
            .filter(|id| *id != 0)
            .and_then(|id| self.docs.get(&id).copied())
    }

    fn skip(&mut self, kind: &str) {
        *self.unsupported.entry(kind.to_string()).or_default() += 1;
    }

    /// The clip a motion names, or a graph space made from a blend tree; with its loop flag
    /// and length.
    fn motion(&mut self, v: &Value, state: &str) -> (String, bool, f32) {
        if let Some(d) = self.doc(v).filter(|d| d.class_id == BLEND_TREE) {
            return (self.blend_tree(&d.body, state), true, 0.0);
        }
        match object_ref(v) {
            Some((id, Some(guid))) => match self.clips.get(&(guid.clone(), id)) {
                Some(c) => {
                    self.used.insert(c.name.clone());
                    (c.name.clone(), c.looping, c.duration)
                }
                None => {
                    self.skip("motions whose clip was not imported");
                    (String::new(), true, 0.0)
                }
            },
            _ => (String::new(), true, 0.0),
        }
    }

    fn blend_tree(&mut self, b: &Value, state: &str) -> String {
        let kind = b.get("m_BlendType").and_then(num).unwrap_or(0.0) as i64;
        if kind == 4 {
            self.skip("direct blend trees (the first child is played)");
        } else if kind == 1 || kind == 2 {
            self.skip("directional 2D blend trees (blended as freeform cartesian)");
        }
        let x = b["m_BlendParameter"].as_str().unwrap_or("").to_string();
        let y = b["m_BlendParameterY"].as_str().unwrap_or("").to_string();
        let two_d = kind != 0 && kind != 4;
        let mut points = Vec::new();
        for c in b["m_Childs"].as_array().into_iter().flatten() {
            if self.doc(&c["m_Motion"]).is_some_and(|d| d.class_id == BLEND_TREE) {
                self.skip("blend trees inside blend trees");
                continue;
            }
            if c.get("m_TimeScale")
                .and_then(num)
                .is_some_and(|s| (s - 1.0).abs() > 1e-6)
            {
                self.skip("blend tree child speeds");
            }
            let (clip, _, _) = self.motion(&c["m_Motion"], state);
            if clip.is_empty() {
                continue;
            }
            let (px, py) = if two_d {
                let p = &c["m_Position"];
                (
                    p.get("x").and_then(num).unwrap_or(0.0),
                    p.get("y").and_then(num).unwrap_or(0.0),
                )
            } else {
                (c.get("m_Threshold").and_then(num).unwrap_or(0.0), 0.0)
            };
            points.push(if two_d {
                json!({"clip": clip, "x": px, "y": py})
            } else {
                json!({"clip": clip, "x": px})
            });
            if kind == 4 {
                break;
            }
        }
        let name = format!("{state} (blend)");
        let mut space = json!({"name": name, "x": x, "sync": true, "points": points});
        if two_d && !y.is_empty() {
            space["y"] = json!(y);
        }
        self.spaces.push(space);
        name
    }

    /// Conditions of a transition, or `None` when one cannot be written (unknown parameter).
    fn conditions(&mut self, t: &Value) -> Option<Vec<Value>> {
        let mut when = Vec::new();
        for c in t["m_Conditions"].as_array().into_iter().flatten() {
            let mode = c.get("m_ConditionMode").and_then(num).unwrap_or(1.0) as i64;
            let p = c["m_ConditionEvent"].as_str().unwrap_or("").to_string();
            let Some(&ty) = self.params.get(&p) else {
                self.skip("conditions on unknown parameters (transition left out)");
                return None;
            };
            let v = c.get("m_EventTreshold").and_then(num).unwrap_or(0.0);
            let cond = match (mode, ty) {
                (1, _) => json!({"param": p}),
                (2, _) => json!({"param": p, "op": "==", "value": false}),
                (3, _) => json!({"param": p, "op": ">", "value": v}),
                (4, _) => json!({"param": p, "op": "<", "value": v}),
                (6, _) => json!({"param": p, "op": "==", "value": v}),
                (7, _) => json!({"param": p, "op": "!=", "value": v}),
                _ => {
                    self.skip("unknown condition modes (transition left out)");
                    return None;
                }
            };
            when.push(cond);
        }
        Some(when)
    }
}

/// Converts the text of a Unity `.controller` file. `clips` names the clips its motions point
/// at; `masks` holds the text of avatar mask files by GUID.
pub fn convert_controller(
    text: &str,
    clips: &ClipTable,
    masks: &BTreeMap<String, String>,
) -> Result<Controller, String> {
    let docs = unity_yaml::parse(text)?;
    let root = docs
        .iter()
        .find(|d| d.class_id == CONTROLLER)
        .ok_or("no AnimatorController object in the file")?;
    let name = root.body["m_Name"].as_str().unwrap_or("controller").to_string();
    let mut ctx = Ctx {
        docs: docs.iter().map(|d| (d.file_id, d)).collect(),
        clips,
        params: BTreeMap::new(),
        unsupported: BTreeMap::new(),
        notes: Vec::new(),
        used: Default::default(),
        spaces: Vec::new(),
    };

    // Parameters.
    let mut params = Vec::new();
    for p in root.body["m_AnimatorParameters"].as_array().into_iter().flatten() {
        let pname = p["m_Name"].as_str().unwrap_or("").to_string();
        let ty = p.get("m_Type").and_then(num).unwrap_or(1.0) as i64;
        let (kind, default) = match ty {
            4 => (
                "bool",
                json!(p.get("m_DefaultBool").and_then(num).unwrap_or(0.0) != 0.0),
            ),
            9 => ("trigger", Value::Null),
            3 => (
                "number",
                json!(p.get("m_DefaultInt").and_then(num).unwrap_or(0.0)),
            ),
            _ => (
                "number",
                json!(p.get("m_DefaultFloat").and_then(num).unwrap_or(0.0)),
            ),
        };
        let mut o = json!({"name": pname, "type": kind});
        if !default.is_null() {
            o["default"] = default;
        }
        params.push(o);
        ctx.params.insert(pname, ty);
    }

    let mut layers = Vec::new();
    let mut state_count = 0;
    let mut transition_count = 0;
    let unity_layers: &[Value] = root.body["m_AnimatorLayers"]
        .as_array()
        .map_or(&[], Vec::as_slice);
    for (li, l) in unity_layers.iter().enumerate() {
        let lname = l["m_Name"].as_str().unwrap_or("Base Layer").to_string();
        if l.get("m_SyncedLayerIndex").and_then(num).unwrap_or(-1.0) >= 0.0 {
            ctx.skip("synced layers (left out)");
            continue;
        }
        let Some(sm) = ctx
            .doc(&l["m_StateMachine"])
            .filter(|d| d.class_id == STATE_MACHINE)
        else {
            ctx.notes
                .push(format!("layer `{lname}` has no state machine; left out"));
            continue;
        };
        let sm = &sm.body;
        let sub = sm["m_ChildStateMachines"].as_array().map_or(0, Vec::len);
        if sub > 0 {
            *ctx.unsupported
                .entry("sub-state machines (their states are left out)".into())
                .or_default() += sub;
        }
        if sm["m_EntryTransitions"].as_array().is_some_and(|a| !a.is_empty()) {
            ctx.skip("conditional entry transitions (the default state is the start)");
        }

        // States, in the state machine's order; the file ids map to unique names.
        let mut states: Vec<Value> = Vec::new();
        let mut names: BTreeMap<i64, String> = BTreeMap::new();
        let mut lengths: BTreeMap<i64, f32> = BTreeMap::new();
        let mut state_bodies: Vec<(i64, &Value)> = Vec::new();
        for cs in sm["m_ChildStates"].as_array().into_iter().flatten() {
            let Some(d) = ctx.doc(&cs["m_State"]).filter(|d| d.class_id == STATE) else {
                continue;
            };
            let (id, body) = (d.file_id, &d.body);
            let mut sname = body["m_Name"].as_str().unwrap_or("State").to_string();
            while names.values().any(|n| *n == sname) {
                sname.push('_');
            }
            if body.get("m_SpeedParameterActive").and_then(num).unwrap_or(0.0) != 0.0 {
                ctx.skip("speed parameters (the fixed speed is used)");
            }
            if body.get("m_CycleOffset").and_then(num).unwrap_or(0.0) != 0.0 {
                ctx.skip("cycle offsets");
            }
            if body.get("m_Mirror").and_then(num).unwrap_or(0.0) != 0.0 {
                ctx.skip("mirrored states");
            }
            let (clip, looping, length) = ctx.motion(&body["m_Motion"], &sname);
            if clip.is_empty() && li == 0 {
                ctx.notes.push(format!(
                    "state `{sname}` of the first layer has no motion; check the graph before use"
                ));
            }
            let speed = body.get("m_Speed").and_then(num).unwrap_or(1.0);
            let mut st = json!({"name": sname});
            if !clip.is_empty() {
                st["clip"] = json!(clip);
            }
            if (speed - 1.0).abs() > 1e-9 {
                st["speed"] = json!(speed);
            }
            if !looping {
                st["loop"] = json!(false);
            }
            states.push(st);
            names.insert(id, sname);
            lengths.insert(id, length);
            state_bodies.push((id, body));
        }
        if states.is_empty() {
            ctx.notes.push(format!("layer `{lname}` has no states; left out"));
            continue;
        }
        let start = ref_file_id(&sm["m_DefaultState"])
            .and_then(|id| names.get(&id).cloned())
            .or_else(|| names.values().next().cloned());
        state_count += states.len();

        // Transitions: Any State first, then each state's in its order.
        let mut transitions = Vec::new();
        let write = |ctx: &mut Ctx, from: Option<i64>, tref: &Value, out: &mut Vec<Value>| {
            let Some(t) = ctx.doc(tref).filter(|d| d.class_id == TRANSITION) else {
                return;
            };
            let t = &t.body;
            if t.get("m_Mute").and_then(num).unwrap_or(0.0) != 0.0 {
                return;
            }
            let to = if t.get("m_IsExit").and_then(num).unwrap_or(0.0) != 0.0 {
                ctx.skip("exit transitions (go to the layer's start state)");
                start.clone()
            } else if ref_file_id(&t["m_DstStateMachine"]).unwrap_or(0) != 0 {
                ctx.skip("transitions into sub-state machines (left out)");
                return;
            } else {
                ref_file_id(&t["m_DstState"]).and_then(|id| names.get(&id).cloned())
            };
            let Some(to) = to else {
                ctx.skip("transitions to states outside the layer (left out)");
                return;
            };
            let Some(when) = ctx.conditions(t) else {
                return;
            };
            let has_exit = t.get("m_HasExitTime").and_then(num).unwrap_or(0.0) != 0.0;
            let mut o = json!({"from": from.and_then(|id| names.get(&id).cloned()).unwrap_or_else(|| "*".into()), "to": to});
            if !when.is_empty() {
                o["when"] = Value::Array(when);
            }
            if has_exit {
                let e = t.get("m_ExitTime").and_then(num).unwrap_or(0.0).max(0.0);
                if e > 1.0 {
                    ctx.skip("exit times past one loop (taken as the end of the clip)");
                }
                o["exit"] = json!(e.min(1.0));
            }
            let d = t
                .get("m_TransitionDuration")
                .and_then(num)
                .unwrap_or(0.25)
                .max(0.0);
            let fixed = t.get("m_HasFixedDuration").and_then(num).unwrap_or(1.0) != 0.0;
            let fade = if fixed {
                d
            } else {
                match from.and_then(|id| lengths.get(&id).copied()).filter(|l| *l > 0.0) {
                    Some(l) => d * f64::from(l),
                    None => {
                        ctx.skip("durations in clip time whose clip length is unknown (taken as seconds)");
                        d
                    }
                }
            };
            o["fade"] = json!(fade);
            if t.get("m_TransitionOffset").and_then(num).unwrap_or(0.0) != 0.0 {
                ctx.skip("transition offsets");
            }
            if t.get("m_InterruptionSource").and_then(num).unwrap_or(0.0) != 0.0 {
                ctx.skip("interruption sources (any transition may interrupt a fade)");
            }
            if from.is_none() && t.get("m_CanTransitionToSelf").and_then(num).unwrap_or(1.0) != 0.0 {
                ctx.skip("Any State transitions to their own state (the graph never re-enters)");
            }
            out.push(o);
        };
        for tref in sm["m_AnyStateTransitions"].as_array().into_iter().flatten() {
            write(&mut ctx, None, tref, &mut transitions);
        }
        for (id, body) in &state_bodies {
            let list: &[Value] = body["m_Transitions"].as_array().map_or(&[], Vec::as_slice);
            // Unity takes only the soloed transitions of a state when any is soloed.
            let solo: Vec<&Value> = list
                .iter()
                .filter(|r| {
                    ctx.doc(r)
                        .is_some_and(|t| t.body.get("m_Solo").and_then(num).unwrap_or(0.0) != 0.0)
                })
                .collect();
            let take: Vec<&Value> = if solo.is_empty() {
                list.iter().collect()
            } else {
                solo
            };
            for tref in take {
                write(&mut ctx, Some(*id), tref, &mut transitions);
            }
        }
        transition_count += transitions.len();

        let mut layer = json!({"name": lname, "states": states, "transitions": transitions});
        if let Some(s) = &start {
            layer["start"] = json!(s);
        }
        if li > 0 {
            let w = l
                .get("m_DefaultWeight")
                .and_then(num)
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            layer["weight"] = json!(w);
            if l.get("m_BlendingMode").and_then(num).unwrap_or(0.0) == 1.0 {
                layer["additive"] = json!(true);
            }
            match object_ref(&l["m_Mask"]).and_then(|(_, g)| g) {
                Some(g) => match masks.get(&g).map(|t| mask_bones(t)) {
                    Some(Ok(bones)) if !bones.is_empty() => layer["mask"] = json!(bones),
                    _ => ctx.notes.push(format!(
                        "layer `{lname}`: its avatar mask was not read; the layer covers the whole body"
                    )),
                },
                None => {}
            }
        }
        if l.get("m_IKPass").and_then(num).unwrap_or(0.0) != 0.0 {
            ctx.skip("IK passes");
        }
        layers.push(layer);
    }
    if layers.is_empty() {
        return Err("the controller has no layer with states".into());
    }
    let mut graph = Map::new();
    graph.insert("format".into(), json!("marionette.animgraph"));
    graph.insert("version".into(), json!(1));
    graph.insert("params".into(), Value::Array(params));
    if !ctx.spaces.is_empty() {
        graph.insert("spaces".into(), Value::Array(std::mem::take(&mut ctx.spaces)));
    }
    graph.insert("layers".into(), Value::Array(layers));
    Ok(Controller {
        name,
        graph: Value::Object(graph),
        clips: ctx.used.into_iter().collect(),
        states: state_count,
        transitions: transition_count,
        notes: ctx.notes,
        unsupported: ctx.unsupported,
    })
}

/// The bones an avatar mask (`.mask`) turns on: the topmost path of each switched-on branch,
/// by its last name (graph masks name bones whose subtrees they cover).
pub fn mask_bones(text: &str) -> Result<Vec<String>, String> {
    let docs = unity_yaml::parse(text)?;
    let d = docs
        .iter()
        .find(|d| d.class_id == 319)
        .ok_or("no AvatarMask object")?;
    let mut on: Vec<String> = Vec::new();
    let mut off: Vec<String> = Vec::new();
    for e in d.body["m_Elements"].as_array().into_iter().flatten() {
        let p = e["m_Path"].as_str().unwrap_or("").to_string();
        if e.get("m_Weight").and_then(num).unwrap_or(0.0) > 0.5 {
            on.push(p);
        } else {
            off.push(p);
        }
    }
    let mut bones: Vec<String> = on
        .iter()
        .filter(|p| !p.is_empty())
        .filter(|p| {
            let parent = p.rsplit_once('/').map_or("", |(a, _)| a);
            parent.is_empty() || off.iter().any(|o| o == parent)
        })
        .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
        .collect();
    bones.sort();
    bones.dedup();
    Ok(bones)
}

/// Clip names and loop flags a model file's `.meta` gives its sub-clips (class 74), keyed by
/// file id: `internalIDToNameTable` (2019.3 and later) and `fileIDToRecycleName` (before),
/// with the loop flag from `clipAnimations` when the clip is named there.
pub fn model_clips(meta: &str) -> BTreeMap<i64, ClipInfo> {
    let mut out = BTreeMap::new();
    let lines: Vec<&str> = meta.lines().collect();
    // internalIDToNameTable:
    // - first:
    //     74: 1827226128182048838
    //   second: Run
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        if let Some(id) = t.strip_prefix("74: ").and_then(|s| s.trim().parse::<i64>().ok()) {
            // The name is on the next `second:` line, or on this line (old table: `7400000: Take`).
            if let Some(name) = lines[i + 1..]
                .iter()
                .take(2)
                .find_map(|l| l.trim().strip_prefix("second: "))
            {
                out.insert(
                    id,
                    ClipInfo {
                        name: name.trim().to_string(),
                        looping: false,
                        duration: 0.0,
                    },
                );
            }
        } else if let Some((k, v)) = t.split_once(": ")
            && k.starts_with("74")
            && k.len() == 7
            && let Ok(id) = k.parse::<i64>()
            && !v.trim().is_empty()
        {
            out.insert(
                id,
                ClipInfo {
                    name: v.trim().to_string(),
                    looping: false,
                    duration: 0.0,
                },
            );
        }
        i += 1;
    }
    // clipAnimations: `- serializedVersion: 16` / `name: Run` / ... / `loopTime: 1`.
    let mut current: Option<String> = None;
    for l in &lines {
        let t = l.trim().trim_start_matches("- ");
        if let Some(n) = t.strip_prefix("name: ") {
            current = Some(n.trim().to_string());
        } else if let (Some(v), Some(n)) = (t.strip_prefix("loopTime: "), &current)
            && v.trim() == "1"
        {
            for c in out.values_mut() {
                if &c.name == n {
                    c.looping = true;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_meta_names_its_clips() {
        let meta = "ModelImporter:
  internalIDToNameTable:
  - first:
      74: 1827226128182048838
    second: Run
  animations:
    clipAnimations:
    - serializedVersion: 16
      name: Run
      loopTime: 1
";
        let m = model_clips(meta);
        let c = &m[&1827226128182048838];
        assert_eq!(c.name, "Run");
        assert!(c.looping);
        let old = model_clips("  fileIDToRecycleName:\n    7400000: Take 001\n");
        assert_eq!(old[&7400000].name, "Take 001");
    }

    #[test]
    fn masks_name_the_top_bone_of_each_branch() {
        let mask = "%YAML 1.1
--- !u!319 &31900000
AvatarMask:
  m_Name: Upper
  m_Elements:
  - m_Path:
    m_Weight: 0
  - m_Path: Hips
    m_Weight: 0
  - m_Path: Hips/Spine
    m_Weight: 1
  - m_Path: Hips/Spine/Chest
    m_Weight: 1
  - m_Path: Hips/LegL
    m_Weight: 0
";
        assert_eq!(mask_bones(mask).unwrap(), vec!["Spine".to_string()]);
    }
}

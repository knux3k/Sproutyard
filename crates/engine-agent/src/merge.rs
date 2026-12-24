//! Three-way scene merge (decision 0659): two branches that changed one scene file are joined
//! by entity id, component and field, not by lines of text.
//!
//! Ownership: [`merge_scenes`] borrows the three scenes and builds a new [`Scene`] that the
//! caller owns; the only copy of an input is the other side's scene when some of its entities
//! must take new ids (it is rewritten, so it cannot be borrowed). Values move into the result
//! by `clone` from the borrowed inputs, since the inputs stay with the caller.
//!
//! Rules, one value at a time (an entity, a component, a field of a component):
//! - both sides the same, or only one side changed it from the base: take that;
//! - both changed it, and both are JSON objects: merge their keys the same way;
//! - otherwise it is a conflict, reported with the base and both values, never chosen.
//!
//! An id that both sides added for different entities is a collision: the other side's entity
//! takes the next free id and every reference to it on that side moves with it (parents,
//! prefab roots and any other [`engine_core::builtin::SceneRef`] field, found through the
//! types, as a prefab copy finds them).

use crate::{Agent, Op, op, read_text};
use engine_core::registry::Registry;
use engine_core::scene::{self, Scene, SceneEntity};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A value both sides of a merge changed (the merge driver's exit report).
pub const CONFLICT: &str = "scene.merge_conflict";
/// A merged scene that does not validate, or ids that could not be moved.
pub const PROBLEM: &str = "scene.merge_problem";

/// Most conflicts and problems listed in one result; the totals count all.
const LIST_MAX: usize = 20;
/// A conflicting value longer than this (as JSON text) is shown by its size only.
const VALUE_SHOWN: usize = 160;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "merge_scene",
        "Three-way merge of one scene: `base`, `ours`, `theirs` (git's %O %A %B) by entity, component \
         and field. Ids added on both sides are renumbered on theirs with references moved. Conflicts \
         list both values and are never chosen: pass `resolve` to choose. Writes `out` (default ours) \
         only when clean, or always with `keep_ours`.",
        true,
        merge_scene,
    )]
}

/// Which side's value a resolved conflict takes.
#[derive(Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Ours,
    Theirs,
}

/// A choice for one conflict of an earlier result.
#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Resolve {
    /// The conflict's `at`, as reported.
    pub at: String,
    pub take: Side,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MergeInput {
    /// The scene both sides started from (git's `%O`).
    pub base: String,
    /// This branch's scene (git's `%A`).
    pub ours: String,
    /// The other branch's scene (git's `%B`). Its new entities are the ones renumbered.
    pub theirs: String,
    /// Where to write the result (default: `ours`).
    pub out: Option<String>,
    /// Choices for conflicts an earlier call reported.
    #[serde(default)]
    pub resolve: Vec<Resolve>,
    /// Write even with conflicts or problems left, keeping our value at each conflict (what
    /// the merge driver does: the file stays valid JSON and git marks it conflicted).
    #[serde(default)]
    pub keep_ours: bool,
}

/// One value both sides changed in different ways. A missing side means the value (or the
/// whole entity) is absent there: deleted, or never added.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Conflict {
    /// Where: `/entities/<id>`, `/entities/<id>/components/<Name>/<field>...`, `/resources/<Name>/...`.
    pub at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ours: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theirs: Option<Value>,
}

/// An entity of theirs that took a new id.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Renumbered {
    pub from: u64,
    pub to: u64,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct MergeOutput {
    /// The file written, or that would have been.
    pub out: String,
    /// False when conflicts or problems are left and `keep_ours` is off: nothing changed.
    pub written: bool,
    /// Entities in the merged scene.
    pub entities: usize,
    pub renumbered: Vec<Renumbered>,
    /// The first conflicts left (see `conflicts_total`). Each needs a `resolve` or an edit.
    pub conflicts: Vec<Conflict>,
    pub conflicts_total: usize,
    /// What makes the merged scene wrong although no value conflicts (a reference to an
    /// entity one side deleted, a type whose references could not be moved), first ones.
    pub problems: Vec<String>,
    pub problems_total: usize,
}

/// The result of [`merge_scenes`]: the merged scene (our value at every conflict left) and
/// what still needs a person or an agent.
#[derive(Debug)]
pub struct Merged {
    pub scene: Scene,
    pub renumbered: Vec<Renumbered>,
    /// Every conflict, in id and field order.
    pub conflicts: Vec<Conflict>,
    pub problems: Vec<String>,
}

/// One part of a JSON pointer, escaped (RFC 6901).
fn part(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// Walks one three-way merge, collecting conflicts and using the given choices.
struct Walk<'a> {
    resolve: &'a [Resolve],
    used: Vec<bool>,
    conflicts: Vec<Conflict>,
}

impl Walk<'_> {
    /// The merged value at `at`; `None` means absent.
    fn value(
        &mut self,
        at: &str,
        base: Option<&Value>,
        ours: Option<&Value>,
        theirs: Option<&Value>,
    ) -> Option<Value> {
        if ours == theirs || theirs == base {
            return ours.cloned();
        }
        if ours == base {
            return theirs.cloned();
        }
        // Both changed it. Two objects merge key by key; an object added on both sides counts
        // as added to an empty one, so two sides adding one component merge field by field.
        if let (Some(Value::Object(o)), Some(Value::Object(t))) = (ours, theirs) {
            let empty = Map::new();
            let b = match base {
                Some(Value::Object(b)) => Some(b),
                None => Some(&empty),
                Some(_) => None,
            };
            if let Some(b) = b {
                return Some(Value::Object(self.object(at, b, o, t)));
            }
        }
        if let Some(i) = self.resolve.iter().position(|r| r.at == at) {
            self.used[i] = true;
            return match self.resolve[i].take {
                Side::Ours => ours.cloned(),
                Side::Theirs => theirs.cloned(),
            };
        }
        self.conflicts.push(Conflict {
            at: at.to_string(),
            base: base.map(shown),
            ours: ours.map(shown),
            theirs: theirs.map(shown),
        });
        ours.cloned()
    }

    fn object(
        &mut self,
        at: &str,
        base: &Map<String, Value>,
        ours: &Map<String, Value>,
        theirs: &Map<String, Value>,
    ) -> Map<String, Value> {
        let keys: BTreeSet<&String> = base.keys().chain(ours.keys()).chain(theirs.keys()).collect();
        let mut out = Map::new();
        for k in keys {
            let here = format!("{at}/{}", part(k));
            if let Some(v) = self.value(&here, base.get(k), ours.get(k), theirs.get(k)) {
                out.insert(k.clone(), v);
            }
        }
        out
    }
}

/// A conflicting value as reported: itself when short, else its size.
fn shown(v: &Value) -> Value {
    let len = v.to_string().len();
    if len <= VALUE_SHOWN {
        v.clone()
    } else {
        Value::String(format!("({len} bytes of JSON; read it from that side's file)"))
    }
}

/// An entity as one JSON object (`name`, `components`), so it merges like any value.
fn entity_value(e: &SceneEntity) -> Value {
    let mut o = Map::new();
    if let Some(n) = &e.name {
        o.insert("name".into(), Value::String(n.clone()));
    }
    o.insert(
        "components".into(),
        Value::Object(e.components.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
    );
    Value::Object(o)
}

fn entity_from(id: u64, v: Value) -> SceneEntity {
    let Value::Object(mut o) = v else {
        return SceneEntity {
            id,
            ..SceneEntity::default()
        };
    };
    let name = match o.remove("name") {
        Some(Value::String(s)) => Some(s),
        _ => None,
    };
    let components = match o.remove("components") {
        Some(Value::Object(c)) => c.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    SceneEntity { id, name, components }
}

fn by_id(s: &Scene) -> BTreeMap<u64, &SceneEntity> {
    s.entities.iter().map(|e| (e.id, e)).collect()
}

/// `theirs` with the entities `moved` names at their new ids and every reference to them
/// moved too. Problems name types whose references could not be looked for.
fn renumbered(
    theirs: &Scene,
    moved: &BTreeMap<u64, u64>,
    registry: &Registry,
    problems: &mut Vec<String>,
) -> Result<Scene, Errors> {
    let mut out = Scene {
        resources: BTreeMap::new(),
        entities: Vec::with_capacity(theirs.entities.len()),
    };
    for (name, value) in &theirs.resources {
        let v = engine_core::copy::renumber_value(registry, name, value, moved)?;
        out.resources
            .insert(name.clone(), v.unwrap_or_else(|| value.clone()));
    }
    let mut unknown = BTreeSet::new();
    for e in &theirs.entities {
        let mut components = BTreeMap::new();
        for (name, value) in &e.components {
            if registry.get(name).is_none() && registry.game().get(name).is_none() {
                unknown.insert(name.as_str());
            }
            let v = engine_core::copy::renumber_value(registry, name, value, moved).map_err(|mut err| {
                for d in &mut err.0 {
                    d.entity.get_or_insert(e.id);
                }
                err
            })?;
            components.insert(name.clone(), v.unwrap_or_else(|| value.clone()));
        }
        out.entities.push(SceneEntity {
            id: moved.get(&e.id).copied().unwrap_or(e.id),
            name: e.name.clone(),
            components,
        });
    }
    for name in unknown {
        problems.push(format!(
            "`{name}` is not a known type, so ids inside it on theirs were not renumbered: check them"
        ));
    }
    Ok(out)
}

/// Merges `ours` and `theirs`, which both started from `base`. `registry` finds the
/// references inside values (for renumbering) and validates the result.
pub fn merge_scenes(
    base: &Scene,
    ours: &Scene,
    theirs: &Scene,
    registry: &Registry,
    resolve: &[Resolve],
) -> Result<Merged, Errors> {
    let mut problems = Vec::new();
    let (b, o) = (by_id(base), by_id(ours));
    // Ids both sides added for different entities: theirs take the next free ids, in id order.
    let mut next = b
        .keys()
        .chain(o.keys())
        .chain(theirs.entities.iter().map(|e| &e.id))
        .max()
        .copied()
        .unwrap_or(0)
        + 1;
    let mut moved = BTreeMap::new();
    for t in by_id(theirs).values() {
        if !b.contains_key(&t.id) && o.get(&t.id).is_some_and(|e| *e != *t) {
            moved.insert(t.id, next);
            next += 1;
        }
    }
    let theirs_moved = if moved.is_empty() {
        None
    } else {
        Some(renumbered(theirs, &moved, registry, &mut problems)?)
    };
    let t = by_id(theirs_moved.as_ref().unwrap_or(theirs));

    let mut walk = Walk {
        resolve,
        used: vec![false; resolve.len()],
        conflicts: Vec::new(),
    };
    let ids: BTreeSet<u64> = b.keys().chain(o.keys()).chain(t.keys()).copied().collect();
    let mut entities = Vec::with_capacity(ids.len());
    for id in ids {
        let (bv, ov, tv) = (
            b.get(&id).map(|e| entity_value(e)),
            o.get(&id).map(|e| entity_value(e)),
            t.get(&id).map(|e| entity_value(e)),
        );
        if let Some(v) = walk.value(&format!("/entities/{id}"), bv.as_ref(), ov.as_ref(), tv.as_ref()) {
            entities.push(entity_from(id, v));
        }
    }
    let resources = |s: &Scene| -> Map<String, Value> {
        s.resources.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    let theirs_res = theirs_moved.as_ref().map_or_else(|| resources(theirs), resources);
    let resources = walk
        .object("/resources", &resources(base), &resources(ours), &theirs_res)
        .into_iter()
        .collect();
    for (r, used) in resolve.iter().zip(&walk.used) {
        if !used {
            problems.push(format!(
                "`resolve` names `{}`, which is not a conflict of this merge: copy `at` from the result",
                r.at
            ));
        }
    }
    let scene = Scene { resources, entities };
    if let Err(errs) = scene::validate(&scene, registry, None) {
        problems.extend(
            errs.0
                .iter()
                .filter(|d| d.severity == engine_core::Severity::Error)
                .map(|d| d.to_string()),
        );
    }
    Ok(Merged {
        scene,
        renumbered: moved
            .into_iter()
            .map(|(from, to)| Renumbered { from, to })
            .collect(),
        conflicts: walk.conflicts,
        problems,
    })
}

fn load(agent: &Agent, file: &str) -> Result<Scene, Errors> {
    let path = agent.resolve(file)?;
    let text = read_text(&path, file)?;
    scene::parse(&text).map_err(|e| e.with_file(file))
}

fn merge_scene(agent: &mut Agent, input: MergeInput) -> Result<MergeOutput, Errors> {
    // Edits a batch still holds must be on disk before the files are read.
    agent.scenes.flush()?;
    let base = load(agent, &input.base)?;
    let ours = load(agent, &input.ours)?;
    let theirs = load(agent, &input.theirs)?;
    let out = input.out.unwrap_or_else(|| input.ours.clone());
    let dir = Path::new(&input.ours).parent().unwrap_or(Path::new(""));
    let registry = agent.registry_for(dir)?;
    let merged = merge_scenes(&base, &ours, &theirs, &registry, &input.resolve)?;
    let clean = merged.conflicts.is_empty() && merged.problems.is_empty();
    let written = clean || input.keep_ours;
    if written {
        let path = agent.resolve(&out)?;
        agent.write_file(&out, merged.scene.to_text().as_bytes())?;
        agent.scenes.forget(&path);
    }
    Ok(MergeOutput {
        out,
        written,
        entities: merged.scene.entities.len(),
        renumbered: merged.renumbered,
        conflicts_total: merged.conflicts.len(),
        conflicts: merged.conflicts.into_iter().take(LIST_MAX).collect(),
        problems_total: merged.problems.len(),
        problems: merged.problems.into_iter().take(LIST_MAX).collect(),
    })
}

/// What the merge driver prints when a merge is not clean: one diagnostic per conflict and
/// problem listed, each saying how to finish. Empty when clean.
pub fn report(out: &MergeOutput) -> Errors {
    let mut errs: Vec<Diagnostic> = out
        .conflicts
        .iter()
        .map(|c| {
            let side = |v: &Option<Value>| v.as_ref().map_or("(absent)".to_string(), |v| v.to_string());
            Diagnostic::error(
                CONFLICT,
                format!(
                    "{} changed on both sides: base {}, ours {}, theirs {}",
                    c.at,
                    side(&c.base),
                    side(&c.ours),
                    side(&c.theirs)
                ),
            )
            .file(&out.out)
            .fix("the file keeps ours here: set the value you want with an edit operation, then `git add` the file")
        })
        .collect();
    errs.extend(out.problems.iter().map(|p| {
        Diagnostic::error(PROBLEM, p.clone())
            .file(&out.out)
            .fix("fix it with an edit operation, then `git add` the file")
    }));
    let hidden = (out.conflicts_total + out.problems_total).saturating_sub(errs.len());
    if hidden > 0 {
        errs.push(Diagnostic::error(
            crate::codes::TRUNCATED,
            format!("{hidden} more not listed: run the `merge_scene` operation for the full result"),
        ));
    }
    Errors(errs)
}

#[cfg(test)]
mod tests {
    //! Pinned merge cases (AI-4 "Done when"): add and add, different components, edit against
    //! delete, id collision, parent links. Each merged scene must validate.
    use super::*;
    use serde_json::json;

    fn scene(v: Value) -> Scene {
        let doc =
            json!({ "format": scene::FORMAT, "version": scene::VERSION, "resources": {}, "entities": v });
        scene::parse(&doc.to_string()).unwrap()
    }

    fn pos(x: f32) -> Value {
        json!({ "x": x, "y": 0.0, "z": 0.0 })
    }

    fn child_of(parent: u64) -> Value {
        json!({ "parent": parent, "translation": { "x": 0.0, "y": 0.0, "z": 0.0 },
                "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
    }

    fn run(base: &Scene, ours: &Scene, theirs: &Scene, resolve: &[Resolve]) -> Merged {
        merge_scenes(base, ours, theirs, &crate::engine::registry(), resolve).unwrap()
    }

    fn get(m: &Merged, id: u64) -> &SceneEntity {
        m.scene.entities.iter().find(|e| e.id == id).unwrap()
    }

    #[test]
    fn add_and_add_keeps_both() {
        let base = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } }]));
        let ours = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } },
                                { "id": 2, "name": "a", "components": { "Position": pos(1.0) } }]));
        let theirs = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } },
                                  { "id": 3, "name": "b", "components": { "Position": pos(2.0) } }]));
        let m = run(&base, &ours, &theirs, &[]);
        assert!(m.conflicts.is_empty() && m.problems.is_empty(), "{m:?}");
        assert_eq!(
            m.scene.entities.iter().map(|e| e.id).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert!(m.renumbered.is_empty());
        // The same entity added on both sides is one entity.
        let m = run(&base, &ours, &ours, &[]);
        assert_eq!(m.scene.entities.len(), 2);
    }

    #[test]
    fn different_components_and_fields_merge() {
        let base = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } }]));
        let ours = scene(json!([{ "id": 1, "components": { "Position": pos(0.0),
                                  "Velocity": { "x": 1.0, "y": 0.0, "z": 0.0 } } }]));
        let theirs = scene(json!([{ "id": 1, "name": "ball", "components": { "Position": pos(5.0) } }]));
        let m = run(&base, &ours, &theirs, &[]);
        assert!(m.conflicts.is_empty() && m.problems.is_empty(), "{m:?}");
        let e = get(&m, 1);
        assert_eq!(e.name.as_deref(), Some("ball"));
        assert_eq!(e.components["Position"]["x"], json!(5.0));
        assert!(e.components.contains_key("Velocity"));
        // Two fields of one component, one per side.
        let ours =
            scene(json!([{ "id": 1, "components": { "Position": { "x": 0.0, "y": 3.0, "z": 0.0 } } }]));
        let m = run(&base, &ours, &theirs, &[]);
        assert!(m.conflicts.is_empty(), "{m:?}");
        assert_eq!(
            get(&m, 1).components["Position"],
            json!({ "x": 5.0, "y": 3.0, "z": 0.0 })
        );
    }

    #[test]
    fn one_field_changed_two_ways_is_a_conflict_with_both_values() {
        let base = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } }]));
        let ours = scene(json!([{ "id": 1, "components": { "Position": pos(1.0) } }]));
        let theirs = scene(json!([{ "id": 1, "components": { "Position": pos(2.0) } }]));
        let m = run(&base, &ours, &theirs, &[]);
        assert_eq!(
            m.conflicts,
            [Conflict {
                at: "/entities/1/components/Position/x".into(),
                base: Some(json!(0.0)),
                ours: Some(json!(1.0)),
                theirs: Some(json!(2.0)),
            }]
        );
        // Ours stays in the scene until someone chooses.
        assert_eq!(get(&m, 1).components["Position"]["x"], json!(1.0));
        let pick = [Resolve {
            at: "/entities/1/components/Position/x".into(),
            take: Side::Theirs,
        }];
        let m = run(&base, &ours, &theirs, &pick);
        assert!(m.conflicts.is_empty() && m.problems.is_empty(), "{m:?}");
        assert_eq!(get(&m, 1).components["Position"]["x"], json!(2.0));
    }

    #[test]
    fn edit_against_delete_is_a_conflict() {
        let base = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } },
                                { "id": 2, "components": { "Position": pos(0.0) } }]));
        let ours = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } }]));
        let theirs = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } },
                                  { "id": 2, "components": { "Position": pos(9.0) } }]));
        let m = run(&base, &ours, &theirs, &[]);
        assert_eq!(m.conflicts.len(), 1, "{m:?}");
        let c = &m.conflicts[0];
        assert_eq!(
            (c.at.as_str(), c.ours.is_none(), c.theirs.is_some()),
            ("/entities/2", true, true)
        );
        assert_eq!(m.scene.entities.len(), 1);
        // A delete against no edit is clean.
        let m = run(&base, &ours, &base, &[]);
        assert!(m.conflicts.is_empty() && m.scene.entities.len() == 1);
        // Choosing the edit keeps the entity.
        let pick = [Resolve {
            at: "/entities/2".into(),
            take: Side::Theirs,
        }];
        let m = run(&base, &ours, &theirs, &pick);
        assert!(m.conflicts.is_empty() && m.problems.is_empty(), "{m:?}");
        assert_eq!(get(&m, 2).components["Position"]["x"], json!(9.0));
    }

    #[test]
    fn id_collision_renumbers_theirs_and_moves_references() {
        let base = scene(json!([{ "id": 1, "name": "ground", "components": { "Position": pos(0.0) } }]));
        let ours = scene(
            json!([{ "id": 1, "name": "ground", "components": { "Position": pos(0.0) } },
                                { "id": 2, "name": "lamp", "components": { "Position": pos(1.0) } }]),
        );
        // Theirs adds 2 (a different entity), a child of it, a follower of it, and points the
        // existing ground at it.
        let theirs = scene(json!([
            { "id": 1, "name": "ground", "components": { "Position": pos(0.0),
              "Follow": { "target": 2, "gain": 1.0 } } },
            { "id": 2, "name": "crate", "components": { "Position": pos(3.0) } },
            { "id": 3, "name": "lid", "components": { "ChildOf": child_of(2),
              "PrefabLink": { "prefab": "crate.prefab.json", "key": 2, "root": 2, "overrides": [] } } }
        ]));
        let m = run(&base, &ours, &theirs, &[]);
        assert!(m.conflicts.is_empty() && m.problems.is_empty(), "{m:?}");
        assert_eq!(m.renumbered, [Renumbered { from: 2, to: 4 }]);
        assert_eq!(get(&m, 2).name.as_deref(), Some("lamp"));
        assert_eq!(get(&m, 4).name.as_deref(), Some("crate"));
        let lid = get(&m, 3);
        assert_eq!(lid.components["ChildOf"]["parent"], json!(4));
        assert_eq!(lid.components["PrefabLink"]["root"], json!(4));
        // `key` is an id inside the prefab file, not in the scene: it stays.
        assert_eq!(lid.components["PrefabLink"]["key"], json!(2));
        assert_eq!(get(&m, 1).components["Follow"]["target"], json!(4));
    }

    #[test]
    fn parent_deleted_on_one_side_and_used_on_the_other_is_a_problem() {
        let base = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } },
                                { "id": 2, "components": { "Position": pos(0.0) } }]));
        let ours = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } }]));
        let theirs = scene(json!([{ "id": 1, "components": { "Position": pos(0.0) } },
                                  { "id": 2, "components": { "Position": pos(0.0) } },
                                  { "id": 5, "components": { "ChildOf": child_of(2) } }]));
        let m = run(&base, &ours, &theirs, &[]);
        assert!(m.conflicts.is_empty());
        assert_eq!(m.problems.len(), 1, "{m:?}");
        assert!(m.problems[0].contains("dangling_ref"), "{m:?}");
        // Both sides re-parenting one child to different parents is a conflict on that field.
        let base = scene(
            json!([{ "id": 1, "components": {} }, { "id": 2, "components": {} },
                                { "id": 3, "components": { "ChildOf": child_of(1) } }]),
        );
        let mut ours = base.clone();
        ours.entities[2].components.insert("ChildOf".into(), child_of(2));
        let mut theirs = base.clone();
        theirs.entities[2].components.remove("ChildOf");
        let m = run(&base, &ours, &theirs, &[]);
        assert_eq!(m.conflicts.len(), 1, "{m:?}");
        assert_eq!(m.conflicts[0].at, "/entities/3/components/ChildOf");
    }

    #[test]
    fn unused_resolve_is_reported() {
        let base = scene(json!([]));
        let pick = [Resolve {
            at: "/entities/7".into(),
            take: Side::Ours,
        }];
        let m = run(&base, &base, &base, &pick);
        assert_eq!(m.problems.len(), 1);
    }
}

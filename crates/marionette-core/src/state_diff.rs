//! Comparing two simulation snapshots: what differs, field by field, and a hash per
//! component type (decision 0637, package TLS-5).
//!
//! Everything here is pure data work on [`SimSnapshot`] text: nothing touches a world, so a
//! diff never changes the simulation. Entities are matched by scene id, components by name
//! and fields by JSON pointer, all in sorted order, so the same two snapshots always give the
//! same report.

use crate::error::Result;
use crate::module::{Modules, SimSnapshot};
use crate::scene::{self, Scene, SceneEntity};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// A shown value is cut to this many bytes of JSON so one huge array cannot fill a report.
const SHOWN_BYTES: usize = 120;

/// The name used for a difference that is a whole entity present on one side only.
pub const ENTITY: &str = "<entity>";
/// The name used for a difference in the tick counter or the random number generator.
pub const CLOCK: &str = "<clock>";

/// One difference. `a` and `b` are `None` where that side has no such entity, component,
/// resource or field.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldDiff {
    /// Scene id of the entity; `None` for a resource and for the clock.
    pub entity: Option<u64>,
    /// Name of the entity when the scene gives it one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Component or resource type name (or [`ENTITY`], [`CLOCK`]).
    pub component: String,
    /// JSON pointer to the field inside the component; empty for the whole value.
    pub field: String,
    pub a: Option<Value>,
    pub b: Option<Value>,
}

/// How many things differ in one component type.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TypeCount {
    /// Entities (or 1 for a resource) whose value of this type differs.
    pub instances: usize,
    /// Fields that differ, counted over all of those.
    pub fields: usize,
}

/// The result of [`diff`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StateDiff {
    pub equal: bool,
    pub tick_a: u64,
    pub tick_b: u64,
    /// Differences found in all, which may be more than `differences` holds.
    pub total: usize,
    /// The first differences in a stable order: resources, then entities by id and
    /// components by name, then fields by pointer.
    pub differences: Vec<FieldDiff>,
    /// Counts for every differing type, not only for the listed differences.
    pub per_type: BTreeMap<String, TypeCount>,
    /// Modules whose saved runtime state (not components) differs.
    pub modules: Vec<String>,
}

/// A hash of every value of one type, in entity id order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TypeHash {
    pub name: String,
    /// `component` or `resource`.
    pub kind: &'static str,
    /// Entities that have it (1 for a resource).
    pub count: usize,
    /// First 16 hex digits of a SHA-256: enough to tell two states apart in a report.
    pub hash: String,
}

/// Cuts a value that is long as JSON to a string of its start, so reports stay small.
fn shown(v: &Value) -> Value {
    let text = v.to_string();
    if text.len() <= SHOWN_BYTES {
        return v.clone(); // a short value, copied into the report
    }
    let mut end = SHOWN_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Value::String(format!("{}… ({} bytes)", &text[..end], text.len()))
}

fn pointer_escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// One leaf difference: pointer, value of `a`, value of `b`.
type Leaf = (String, Option<Value>, Option<Value>);

/// Collects the leaf differences between two JSON values.
fn leaves(path: &str, a: Option<&Value>, b: Option<&Value>, out: &mut Vec<Leaf>) {
    match (a, b) {
        (Some(Value::Object(x)), Some(Value::Object(y))) => {
            let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys {
                leaves(&format!("{path}/{}", pointer_escape(k)), x.get(k), y.get(k), out);
            }
        }
        (Some(Value::Array(x)), Some(Value::Array(y))) => {
            for i in 0..x.len().max(y.len()) {
                leaves(&format!("{path}/{i}"), x.get(i), y.get(i), out);
            }
        }
        (Some(x), Some(y)) if x == y => {}
        (x, y) => out.push((path.to_string(), x.map(shown), y.map(shown))),
    }
}

/// Collects differences in a stable order, counting all and keeping the first `limit`.
struct Collector {
    limit: usize,
    total: usize,
    kept: Vec<FieldDiff>,
    per_type: BTreeMap<String, TypeCount>,
}

impl Collector {
    fn add(&mut self, d: FieldDiff) {
        self.total += 1;
        self.per_type.entry(d.component.clone()).or_default().fields += 1;
        if self.kept.len() < self.limit {
            self.kept.push(d);
        }
    }

    fn instance(&mut self, component: &str) {
        self.per_type.entry(component.to_string()).or_default().instances += 1;
    }

    /// Compares one value of a type on both sides.
    fn value(&mut self, e: Option<&SceneEntity>, component: &str, a: Option<&Value>, b: Option<&Value>) {
        if a == b {
            return;
        }
        self.instance(component);
        let mut found = Vec::new();
        leaves("", a, b, &mut found);
        for (field, a, b) in found {
            self.add(FieldDiff {
                entity: e.map(|e| e.id),
                name: e.and_then(|e| e.name.clone()),
                component: component.to_string(),
                field,
                a,
                b,
            });
        }
    }
}

/// Compares two snapshots. `limit` is how many differences the result lists (the counts
/// cover all of them). Both scene texts are parsed, which is the whole cost: about the
/// time of loading the two scenes.
pub fn diff(a: &SimSnapshot, b: &SimSnapshot, limit: usize) -> Result<StateDiff> {
    let (sa, sb) = (scene::parse(&a.scene)?, scene::parse(&b.scene)?);
    let mut c = Collector {
        limit,
        total: 0,
        kept: Vec::new(),
        per_type: BTreeMap::new(),
    };
    diff_scenes(&sa, &sb, &mut c);
    for (field, x, y) in [("tick", a.tick, b.tick), ("rng", a.rng, b.rng)] {
        if x != y {
            c.instance(CLOCK);
            c.add(FieldDiff {
                entity: None,
                name: None,
                component: CLOCK.to_string(),
                field: format!("/{field}"),
                a: Some(Value::from(x)),
                b: Some(Value::from(y)),
            });
        }
    }
    let names: BTreeSet<&&str> = a.modules.keys().chain(b.modules.keys()).collect();
    let modules: Vec<String> = names
        .into_iter()
        .filter(|n| a.modules.get(**n) != b.modules.get(**n))
        .map(|n| (**n).to_string())
        .collect();
    let equal = c.total == 0 && modules.is_empty();
    Ok(StateDiff {
        equal,
        tick_a: a.tick,
        tick_b: b.tick,
        total: c.total,
        differences: c.kept,
        per_type: c.per_type,
        modules,
    })
}

fn diff_scenes(a: &Scene, b: &Scene, c: &mut Collector) {
    let names: BTreeSet<&String> = a.resources.keys().chain(b.resources.keys()).collect();
    for n in names {
        c.value(None, n, a.resources.get(n), b.resources.get(n));
    }
    let by_id = |s: &Scene| -> BTreeMap<u64, usize> {
        s.entities.iter().enumerate().map(|(i, e)| (e.id, i)).collect()
    };
    let (ia, ib) = (by_id(a), by_id(b));
    let ids: BTreeSet<&u64> = ia.keys().chain(ib.keys()).collect();
    for id in ids {
        let ea = ia.get(id).map(|&i| &a.entities[i]);
        let eb = ib.get(id).map(|&i| &b.entities[i]);
        match (ea, eb) {
            (Some(x), Some(y)) => {
                let comps: BTreeSet<&String> = x.components.keys().chain(y.components.keys()).collect();
                for n in comps {
                    c.value(Some(x), n, x.components.get(n), y.components.get(n));
                }
            }
            (x, y) => {
                // One side lacks the entity: one entry that lists what the other has.
                let kinds = |e: Option<&SceneEntity>| {
                    e.map(|e| shown(&Value::from(e.components.keys().cloned().collect::<Vec<_>>())))
                };
                c.instance(ENTITY);
                c.add(FieldDiff {
                    entity: Some(*id),
                    name: x.or(y).and_then(|e| e.name.clone()),
                    component: ENTITY.to_string(),
                    field: String::new(),
                    a: kinds(x),
                    b: kinds(y),
                });
            }
        }
    }
}

/// A hash per component and resource type over one snapshot's scene text, in name order. Two
/// snapshots that differ show which types differ by comparing these lists.
pub fn type_hashes(snap: &SimSnapshot) -> Result<Vec<TypeHash>> {
    let scene = scene::parse(&snap.scene)?;
    let mut hashes: BTreeMap<String, (Sha256, usize, &'static str)> = BTreeMap::new();
    for (name, value) in &scene.resources {
        let mut h = Sha256::new();
        h.update(value.to_string().as_bytes());
        hashes.insert(name.clone(), (h, 1, "resource"));
    }
    let mut ents: Vec<&SceneEntity> = scene.entities.iter().collect();
    ents.sort_by_key(|e| e.id);
    for e in ents {
        for (name, value) in &e.components {
            let slot = hashes
                .entry(name.clone())
                .or_insert_with(|| (Sha256::new(), 0, "component"));
            slot.0.update(e.id.to_le_bytes());
            slot.0.update(value.to_string().as_bytes());
            slot.1 += 1;
        }
    }
    Ok(hashes
        .into_iter()
        .map(|(name, (h, count, kind))| TypeHash {
            name,
            kind,
            count,
            hash: h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect(),
        })
        .collect())
}

/// Which module registers each type: the module's name, or `core` for the built-in types.
/// A module registers into a copy of the built-in registry, and what it adds is its own.
pub fn owners(modules: &Modules) -> BTreeMap<String, &'static str> {
    let mut seen: BTreeSet<&'static str> = crate::default_registry().entries().map(|e| e.name).collect();
    let mut out: BTreeMap<String, &'static str> = seen.iter().map(|n| (n.to_string(), "core")).collect();
    for m in modules.iter() {
        let mut r = crate::default_registry();
        m.register(&mut r);
        for e in r.entries() {
            if seen.insert(e.name) {
                out.insert(e.name.to_string(), m.name());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(scene: &str, tick: u64) -> SimSnapshot {
        SimSnapshot {
            scene: scene.to_string(),
            tick,
            rng: 7,
            modules: BTreeMap::new(),
        }
    }

    fn scene(entities: &str) -> String {
        format!(r#"{{"format":"marionette.scene","version":1,"entities":[{entities}]}}"#)
    }

    #[test]
    fn equal_snapshots_have_no_differences() {
        let s = scene(r#"{"id":1,"components":{"Position":{"x":1.0,"y":2.0,"z":3.0}}}"#);
        let d = diff(&snap(&s, 3), &snap(&s, 3), 10).unwrap();
        assert!(d.equal && d.total == 0 && d.differences.is_empty());
    }

    #[test]
    fn differences_come_in_stable_order_with_counts() {
        let a = scene(
            r#"{"id":2,"components":{"Position":{"x":1.0,"y":2.0,"z":3.0}}},
               {"id":1,"name":"first","components":{"Position":{"x":0.0,"y":0.0,"z":0.0},"Velocity":{"x":1.0,"y":0.0,"z":0.0}}}"#,
        );
        let b = scene(
            r#"{"id":1,"name":"first","components":{"Position":{"x":0.0,"y":5.0,"z":0.0},"Velocity":{"x":2.0,"y":0.0,"z":0.0}}},
               {"id":2,"components":{"Position":{"x":1.0,"y":2.0,"z":4.0}}},
               {"id":3,"components":{}}"#,
        );
        let d = diff(&snap(&a, 1), &snap(&b, 1), 2).unwrap();
        assert_eq!(d.total, 4);
        assert_eq!(d.differences.len(), 2, "only `limit` are listed");
        assert_eq!(d.differences[0].entity, Some(1));
        assert_eq!(d.differences[0].component, "Position");
        assert_eq!(d.differences[0].field, "/y");
        assert_eq!(d.differences[1].component, "Velocity");
        assert_eq!(
            d.per_type["Position"],
            TypeCount {
                instances: 2,
                fields: 2
            }
        );
        assert_eq!(d.per_type[ENTITY].instances, 1);
        assert_eq!(d, diff(&snap(&a, 1), &snap(&b, 1), 2).unwrap());
    }

    #[test]
    fn type_hashes_name_the_type_that_differs() {
        let a = scene(
            r#"{"id":1,"components":{"Position":{"x":1.0,"y":0.0,"z":0.0},"Velocity":{"x":1.0,"y":0.0,"z":0.0}}}"#,
        );
        let b = scene(
            r#"{"id":1,"components":{"Position":{"x":1.0,"y":0.0,"z":0.0},"Velocity":{"x":9.0,"y":0.0,"z":0.0}}}"#,
        );
        let (ha, hb) = (
            type_hashes(&snap(&a, 0)).unwrap(),
            type_hashes(&snap(&b, 0)).unwrap(),
        );
        let differing: Vec<&str> = ha
            .iter()
            .zip(&hb)
            .filter(|(x, y)| x.hash != y.hash)
            .map(|(x, _)| x.name.as_str())
            .collect();
        assert_eq!(differing, ["Velocity"]);
    }

    #[test]
    fn long_values_are_cut() {
        let v = shown(&Value::from(vec![1.5; 200]));
        assert!(v.as_str().is_some_and(|s| s.contains("bytes")));
    }
}

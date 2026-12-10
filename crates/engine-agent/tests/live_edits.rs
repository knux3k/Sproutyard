//! Decision 0350 (roadmap CORE-6): an edit of a live session changes the world in place, and
//! must leave exactly the saved and hashed state a reload of the edited scene leaves. One
//! agent edits in place; a second, with `whole_scene_edits`, rebuilds the world for every
//! edit, as every session edit did before. Both run the same random edits, drawn from the
//! JSON Schema of every registered component and resource, and must agree after each one on
//! whether it was taken and on the state hash. A refused edit must leave the hash as it was.

use engine_agent::Agent;
use serde_json::{Map, Value, json};

/// Sequences of random edits; each starts from the same stepped world.
const SEQUENCES: usize = 1_000;
/// Edits per sequence, at most.
const EDITS: u64 = 5;

/// A small deterministic generator (xorshift64*), so a failure names a seed that repeats.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

/// A random value for `schema` (a JSON Schema of the registry's), refs resolved in `defs`.
/// Entity references point at one of `ids`, or now and then at a missing entity.
fn value(schema: &Value, defs: &Map<String, Value>, ids: &[u64], rng: &mut Rng, depth: u32) -> Value {
    if let Some(r) = schema.get("$ref").and_then(Value::as_str) {
        let name = r.rsplit('/').next().unwrap_or("");
        return defs
            .get(name)
            .map_or(Value::Null, |s| value(s, defs, ids, rng, depth + 1));
    }
    if let Some(c) = schema.get("const") {
        return c.clone();
    }
    if let Some(e) = schema.get("enum").and_then(Value::as_array) {
        return rng.pick(e).clone();
    }
    if let Some(any) = schema
        .get("oneOf")
        .or_else(|| schema.get("anyOf"))
        .and_then(Value::as_array)
    {
        return value(rng.pick(any), defs, ids, rng, depth + 1);
    }
    let ty = match schema.get("type") {
        Some(Value::Array(types)) => rng.pick(types).as_str().unwrap_or("null").to_string(),
        Some(Value::String(t)) => t.clone(),
        _ => "object".to_string(),
    };
    match ty.as_str() {
        "number" => json!((rng.below(25) as f64 - 12.0) / 4.0),
        "integer" => {
            // An entity reference is the only integer type that goes up to u64::MAX.
            if schema.get("maximum").and_then(Value::as_u64) == Some(u64::MAX) {
                if rng.below(10) == 0 {
                    json!(999)
                } else {
                    json!(*rng.pick(ids))
                }
            } else {
                let min = schema.get("minimum").and_then(Value::as_i64).unwrap_or(0);
                json!(min + rng.below(4) as i64)
            }
        }
        "boolean" => json!(rng.below(2) == 0),
        "string" => json!(*rng.pick(&["", "a", "primitive:cube", "Jump"])),
        "null" => Value::Null,
        "array" => {
            let n = if depth > 4 { 0 } else { rng.below(3) };
            let item = schema.get("items").cloned().unwrap_or(json!({}));
            Value::Array((0..n).map(|_| value(&item, defs, ids, rng, depth + 1)).collect())
        }
        _ => {
            let mut out = Map::new();
            let props = schema.get("properties").and_then(Value::as_object);
            let required: Vec<&str> = schema
                .get("required")
                .and_then(Value::as_array)
                .map(|r| r.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            for (k, s) in props.into_iter().flatten() {
                // Optional fields are left out now and then; a wrong value once in a while.
                if !required.contains(&k.as_str()) && rng.below(3) == 0 {
                    continue;
                }
                let v = if rng.below(40) == 0 {
                    json!("wrong")
                } else {
                    value(s, defs, ids, rng, depth + 1)
                };
                out.insert(k.clone(), v);
            }
            Value::Object(out)
        }
    }
}

fn t(x: f64, y: f64) -> Value {
    json!({ "translation": { "x": x, "y": y, "z": 0 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn cuboid(h: f64) -> Value {
    json!({ "density": 1, "friction": 0.7, "restitution": 0.1, "sensor": false,
            "shape": { "Cuboid": { "half_extents": { "x": h, "y": h, "z": h } } } })
}

/// A world with physics, a parent and child, an inactive entity and a follower.
fn scene() -> Value {
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "PhysicsSettings": { "gravity": { "x": 0, "y": -9.81, "z": 0 }, "mode": "Dim3" }
        },
        "entities": [
            { "id": 1, "name": "floor", "components": { "Transform": t(0.0, -0.5), "Collider": cuboid(5.0) } },
            { "id": 2, "name": "crate", "components": { "Transform": t(0.0, 2.0), "Collider": cuboid(0.4),
                "RigidBody": { "angular_damping": 0.1, "gravity_scale": 1, "kind": "Dynamic",
                               "linear_damping": 0, "lock_rotations": false },
                "Velocity": { "x": 0, "y": 0, "z": 0 } } },
            { "id": 3, "name": "parent", "components": { "Transform": t(1.0, 1.0), "Velocity": { "x": 0.5, "y": 0, "z": 0 } } },
            { "id": 4, "name": "child", "components": { "Model": { "asset": "primitive:cube" },
                "ChildOf": { "parent": 3, "translation": { "x": 0, "y": 1, "z": 0 },
                             "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } } } },
            { "id": 5, "name": "off", "components": { "Transform": t(2.0, 0.0), "Inactive": {} } },
            { "id": 6, "name": "follower", "components": { "Position": { "x": 0, "y": 0, "z": 0 },
                "Velocity": { "x": 0, "y": 0, "z": 0 }, "Follow": { "target": 3, "gain": 1 } } }
        ]
    })
}

/// Runs `op` and gives the session's state hash after it, and whether the op was taken.
fn edit(agent: &mut Agent, op: &str, input: &Value) -> (bool, String) {
    let ok = agent.call(op, input.clone()).is_ok();
    (ok, hash(agent))
}

fn hash(agent: &mut Agent) -> String {
    let out = agent
        .call("session_step", json!({ "session": "s1", "ticks": 0 }))
        .expect("step");
    out["state_hash"].as_str().unwrap_or_default().to_string()
}

/// The scene ids now in the session.
fn ids(agent: &mut Agent) -> Vec<u64> {
    agent
        .call(
            "session_save",
            json!({ "session": "s1", "scene": "scenes/now.scene.json" }),
        )
        .expect("save");
    let text = std::fs::read_to_string(agent.root().join("scenes/now.scene.json")).unwrap();
    let tree: Value = serde_json::from_str(&text).unwrap();
    tree["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["id"].as_u64())
        .collect()
}

/// One random edit of the session, the first of a sequence aimed at `focus` (a component or
/// resource name).
fn random_edit(
    rng: &mut Rng,
    focus: &str,
    is_resource: bool,
    components: &[(String, Value)],
    resources: &[(String, Value)],
    defs: &Map<String, Value>,
    ids: &[u64],
) -> (&'static str, Value) {
    let s = "s1";
    let comp = |rng: &mut Rng| -> (String, Value) {
        let (name, schema) = rng.pick(components).clone();
        let v = value(&schema, defs, ids, rng, 0);
        (name, v)
    };
    let id = *rng.pick(ids);
    if !focus.is_empty() {
        if is_resource {
            let schema = resources
                .iter()
                .find(|(n, _)| n == focus)
                .map(|(_, s)| s.clone())
                .unwrap();
            return if rng.below(4) == 0 {
                ("resource_remove", json!({ "session": s, "resource": focus }))
            } else {
                let v = value(&schema, defs, ids, rng, 0);
                (
                    "resource_set",
                    json!({ "session": s, "resource": focus, "value": v }),
                )
            };
        }
        let schema = components
            .iter()
            .find(|(n, _)| n == focus)
            .map(|(_, s)| s.clone())
            .unwrap();
        let v = value(&schema, defs, ids, rng, 0);
        return match rng.below(3) {
            0 => (
                "entity_create",
                json!({ "session": s, "components": { focus: v } }),
            ),
            _ => (
                "component_set",
                json!({ "session": s, "id": id, "component": focus, "value": v }),
            ),
        };
    }
    match rng.below(7) {
        0 => {
            let (n, v) = comp(rng);
            let mut c = Map::new();
            c.insert(n, v);
            if rng.below(2) == 0 {
                c.insert("Transform".into(), t(rng.below(5) as f64, 1.0));
            }
            (
                "entity_create",
                json!({ "session": s, "name": "new", "components": c }),
            )
        }
        1 => ("entity_delete", json!({ "session": s, "id": id })),
        2 => {
            let (n, _) = comp(rng);
            (
                "component_remove",
                json!({ "session": s, "id": id, "component": n }),
            )
        }
        3 => {
            let (n, v) = comp(rng);
            let gone = rng
                .pick(&["Velocity", "Transform", "Inactive", "Nope"])
                .to_string();
            let name = *rng.pick(&["", "renamed"]);
            (
                "entity_update",
                json!({ "session": s, "id": id, "name": name, "set": { n: v }, "remove": [gone] }),
            )
        }
        4 => {
            let (n, schema) = rng.pick(resources).clone();
            let v = value(&schema, defs, ids, rng, 0);
            ("resource_set", json!({ "session": s, "resource": n, "value": v }))
        }
        5 => {
            let (n, _) = rng.pick(resources).clone();
            ("resource_remove", json!({ "session": s, "resource": n }))
        }
        _ => {
            // The common case: one value of a common type.
            let v = json!({ "x": rng.below(5) as f64, "y": 0.5, "z": 0 });
            let n = *rng.pick(&["Velocity", "Position"]);
            (
                "component_set",
                json!({ "session": s, "id": id, "component": n, "value": v }),
            )
        }
    }
}

#[test]
fn live_edits_leave_what_a_reload_leaves() {
    let dir = engine_host::temp_dir("live-edits").unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("scenes")).unwrap();
    std::fs::write(root.join("scenes/live.scene.json"), scene().to_string()).unwrap();
    let mut live = Agent::new(root, false);
    let mut whole = Agent::new(root, false);
    whole.whole_scene_edits();
    for a in [&mut live, &mut whole] {
        a.call(
            "session_start",
            json!({ "scene": "scenes/live.scene.json", "ticks": 5 }),
        )
        .expect("start");
        a.call("session_snapshot", json!({ "session": "s1", "name": "base" }))
            .expect("snapshot");
    }
    assert_eq!(hash(&mut live), hash(&mut whole));

    let schema = engine_core::schema::schema(live.registry());
    let defs = schema["$defs"].as_object().unwrap().clone();
    let kind = |k: &str| -> Vec<(String, Value)> {
        defs.iter()
            .filter(|(_, s)| s["x-sproutyard-kind"] == k)
            .map(|(n, s)| (n.clone(), s.clone()))
            .collect()
    };
    let components = kind("component");
    let resources = kind("resource");
    // The store of a game's declared components has no schema of its own (decision 0365).
    let registered = live
        .registry()
        .of_kind(engine_core::Kind::Component)
        .filter(|e| e.name != engine_core::game_data::STORE)
        .count();
    assert_eq!(
        components.len(),
        registered,
        "every registered component has a schema"
    );
    let focus: Vec<(String, bool)> = components
        .iter()
        .map(|(n, _)| (n.clone(), false))
        .chain(resources.iter().map(|(n, _)| (n.clone(), true)))
        .collect();

    let mut rng = Rng(0x0350_c0de);
    let (mut taken, mut refused) = (0, 0);
    for seq in 0..SEQUENCES {
        for a in [&mut live, &mut whole] {
            a.call("session_restore", json!({ "session": "s1", "snapshot": "base" }))
                .expect("restore");
        }
        let (name, is_resource) = &focus[seq % focus.len()];
        let mut known = ids(&mut live);
        for step in 0..1 + rng.below(EDITS) {
            let aim = if step == 0 { name.as_str() } else { "" };
            let (op, input) = random_edit(
                &mut rng,
                aim,
                *is_resource,
                &components,
                &resources,
                &defs,
                &known,
            );
            let before = hash(&mut live);
            let (ok_live, h_live) = edit(&mut live, op, &input);
            let (ok_whole, h_whole) = edit(&mut whole, op, &input);
            let at = format!("sequence {seq} step {step}: {op} {input}");
            assert_eq!(ok_live, ok_whole, "taken in one and not the other at {at}");
            assert_eq!(h_live, h_whole, "state differs from a reload at {at}");
            if ok_live {
                taken += 1;
                if op == "entity_create" || op == "entity_delete" {
                    known = ids(&mut live);
                }
            } else {
                refused += 1;
                assert_eq!(before, h_live, "a refused edit changed the world at {at}");
            }
        }
    }
    println!("{taken} edits taken, {refused} refused, over {SEQUENCES} sequences");
    assert!(
        taken > SEQUENCES / 2 && refused > SEQUENCES / 10,
        "the edits test both outcomes"
    );
}

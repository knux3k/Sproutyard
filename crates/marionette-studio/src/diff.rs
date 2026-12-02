//! What an AI turn changed in a scene file, as rows a person can read and as the operation
//! calls that take it back (decision 0131).
//!
//! Both scene texts are parsed into `serde_json::Value` trees owned by the caller; this module
//! only borrows them and returns a new [`SceneDiff`] that owns its strings and call inputs.

use marionette_editor::inspect::number;
use serde_json::{Map, Value, json};

/// One changed value: `label` is "name: Component field", `before` and `after` are short
/// display strings ("" when the thing did not exist on that side).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: String,
    pub before: String,
    pub after: String,
}

/// Rows for the card plus the calls that undo the change, in the order they must run.
#[derive(Debug, Default)]
pub struct SceneDiff {
    pub rows: Vec<Row>,
    /// `(operation, input)` pairs; run front to back to get the old scene back.
    pub undo: Vec<(String, Value)>,
}

impl SceneDiff {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.undo.is_empty()
    }
}

/// Rows past this many are only counted, so a large change keeps a small card.
pub const MAX_ROWS: usize = 24;

/// Compares two scene files (`before`, `after`: the parsed JSON of `scene`).
///
/// Undo order: entities the turn removed are created again first (so references to them are
/// valid), then changed entities get their old components and names back, then entities the
/// turn added are deleted (nothing old refers to them any more), then resources.
pub fn diff(scene: &str, before: &Value, after: &Value) -> SceneDiff {
    let old = entities(before);
    let new = entities(after);
    let mut out = SceneDiff::default();

    for (id, e) in &old {
        if !new.iter().any(|(n, _)| n == id) {
            out.rows.push(Row {
                label: format!("Removed {}", display_name(*id, e)),
                before: "there".into(),
                after: "gone".into(),
            });
            let mut input = json!({ "scene": scene, "id": id, "components": e.get("components").cloned().unwrap_or(json!({})) }); // the undo call owns its input
            if let Some(name) = e.get("name").and_then(Value::as_str) {
                input["name"] = json!(name);
            }
            out.undo.push(("entity_create".into(), input));
        }
    }

    for (id, e_new) in &new {
        let Some((_, e_old)) = old.iter().find(|(o, _)| o == id) else {
            continue;
        };
        let who = display_name(*id, e_old);
        let mut set = Map::new();
        let mut remove = Vec::new();
        let c_old = components(e_old);
        let c_new = components(e_new);
        for (ty, v_old) in c_old {
            match c_new.get(ty) {
                Some(v_new) if v_new == v_old => {}
                Some(v_new) => {
                    // Fields read on their own ("Hero: jump speed"); a component that is one
                    // value or a vector keeps its type name ("Hero: position").
                    let prefix = if v_old.is_object() && v_new.is_object() && !is_vector(v_old) {
                        format!("{who}:")
                    } else {
                        format!("{who}: {}", words(ty))
                    };
                    leaf_rows(&mut out.rows, &prefix, v_old, v_new);
                    // The undo call owns its input; both trees stay borrowed by the caller.
                    // The undo call owns its input; both trees stay borrowed by the caller.
                    set.insert(ty.clone(), v_old.clone());
                }
                None => {
                    out.rows.push(Row {
                        label: format!("{who}: {}", words(ty)),
                        before: "on".into(),
                        after: "removed".into(),
                    });
                    set.insert(ty.clone(), v_old.clone());
                }
            }
        }
        for ty in c_new.keys() {
            if !c_old.contains_key(ty) {
                out.rows.push(Row {
                    label: format!("{who}: {}", words(ty)),
                    before: String::new(),
                    after: "added".into(),
                });
                remove.push(json!(ty));
            }
        }
        let n_old = e_old.get("name").and_then(Value::as_str);
        let n_new = e_new.get("name").and_then(Value::as_str);
        let renamed = n_old != n_new;
        if renamed {
            out.rows.push(Row {
                label: format!("{who}: name"),
                before: n_old.unwrap_or("").into(),
                after: n_new.unwrap_or("").into(),
            });
        }
        if !set.is_empty() || !remove.is_empty() || renamed {
            let mut input = json!({ "scene": scene, "id": id });
            if !set.is_empty() {
                input["set"] = Value::Object(set);
            }
            if !remove.is_empty() {
                input["remove"] = Value::Array(remove);
            }
            if renamed {
                input["name"] = json!(n_old.unwrap_or(""));
            }
            out.undo.push(("entity_update".into(), input));
        }
    }

    for (id, e) in &new {
        if !old.iter().any(|(o, _)| o == id) {
            out.rows.push(Row {
                label: format!("Added {}", display_name(*id, e)),
                before: String::new(),
                after: "new".into(),
            });
            out.undo
                .push(("entity_delete".into(), json!({ "scene": scene, "id": id })));
        }
    }

    let r_old = resources(before);
    let r_new = resources(after);
    for (ty, v_old) in r_old {
        match r_new.get(ty) {
            Some(v_new) if v_new == v_old => {}
            Some(v_new) => {
                leaf_rows(&mut out.rows, &words(ty), v_old, v_new);
                out.undo.push((
                    "resource_set".into(),
                    json!({ "scene": scene, "resource": ty, "value": v_old }),
                ));
            }
            None => {
                out.rows.push(Row {
                    label: format!("Removed {}", words(ty)),
                    before: "there".into(),
                    after: "gone".into(),
                });
                out.undo.push((
                    "resource_set".into(),
                    json!({ "scene": scene, "resource": ty, "value": v_old }),
                ));
            }
        }
    }
    for ty in r_new.keys() {
        if !r_old.contains_key(ty) {
            out.rows.push(Row {
                label: format!("Added {}", words(ty)),
                before: String::new(),
                after: "new".into(),
            });
            out.undo.push((
                "resource_remove".into(),
                json!({ "scene": scene, "resource": ty }),
            ));
        }
    }
    for r in &mut out.rows {
        r.label = sentence(&r.label);
    }
    out
}

/// `(id, entity object)` pairs in file order. Entities without an integer id are skipped (the
/// scene validator refuses them anyway).
fn entities(scene: &Value) -> Vec<(u64, &Value)> {
    scene
        .get("entities")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|e| e.get("id").and_then(Value::as_u64).map(|id| (id, e)))
                .collect()
        })
        .unwrap_or_default()
}

static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);

fn components(e: &Value) -> &Map<String, Value> {
    e.get("components").and_then(Value::as_object).unwrap_or(&EMPTY)
}

fn resources(scene: &Value) -> &Map<String, Value> {
    scene
        .get("resources")
        .and_then(Value::as_object)
        .unwrap_or(&EMPTY)
}

fn display_name(id: u64, e: &Value) -> String {
    match e.get("name").and_then(Value::as_str) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => format!("#{id}"),
    }
}

/// One row per changed leaf value under `prefix`. Small vectors ({x,y,z}) stay one row so
/// "Position 0, 1, 0 -> 0, 2, 0" reads as one change.
fn leaf_rows(rows: &mut Vec<Row>, prefix: &str, a: &Value, b: &Value) {
    if a == b {
        return;
    }
    match (a, b) {
        (Value::Object(ma), Value::Object(mb)) if !is_vector(a) || !is_vector(b) => {
            for (k, va) in ma {
                let label = format!("{prefix} {}", words(k));
                match mb.get(k) {
                    Some(vb) => leaf_rows(rows, &label, va, vb),
                    None => rows.push(Row {
                        label,
                        before: short(va),
                        after: String::new(),
                    }),
                }
            }
            for (k, vb) in mb {
                if !ma.contains_key(k) {
                    rows.push(Row {
                        label: format!("{prefix} {}", words(k)),
                        before: String::new(),
                        after: short(vb),
                    });
                }
            }
        }
        _ => rows.push(Row {
            label: prefix.to_string(),
            before: short(a),
            after: short(b),
        }),
    }
}

fn is_vector(v: &Value) -> bool {
    v.as_object().is_some_and(|m| {
        !m.is_empty()
            && m.len() <= 4
            && m.iter().all(|(k, v)| {
                v.is_number() && matches!(k.as_str(), "x" | "y" | "z" | "w" | "r" | "g" | "b" | "a")
            })
    })
}

/// A value in a few characters: numbers trimmed, vectors as "x, y, z", long things cut.
pub fn short(v: &Value) -> String {
    let s = match v {
        Value::Number(n) => n.as_f64().map(number).unwrap_or_else(|| n.to_string()),
        Value::String(s) => s.clone(), // shown as is; a display copy is needed
        Value::Bool(b) => if *b { "on" } else { "off" }.into(),
        Value::Null => "none".into(),
        Value::Object(m) if is_vector(v) => ["x", "y", "z", "w", "r", "g", "b", "a"]
            .iter()
            .filter_map(|k| m.get(*k).and_then(Value::as_f64))
            .map(number)
            .collect::<Vec<_>>()
            .join(", "),
        Value::Array(a) => format!("{} items", a.len()),
        Value::Object(m) => format!("{} fields", m.len()),
    };
    if s.chars().count() > 28 {
        let cut: String = s.chars().take(27).collect();
        format!("{cut}…")
    } else {
        s
    }
}

/// "jump_height" and "JumpHeight" both become "jump height".
pub fn words(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_lower = false;
    for c in s.chars() {
        if c == '_' || c == '-' {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() {
            if prev_lower {
                out.push(' ');
            }
            out.extend(c.to_lowercase());
            prev_lower = false;
        } else {
            out.push(c);
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
        }
    }
    out
}

/// Upper-cases the first letter ("hero: position" -> "Hero: position").
pub fn sentence(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(f) => f.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(entities: Value, resources: Value) -> Value {
        json!({ "format": "marionette.scene", "version": 1, "entities": entities, "resources": resources })
    }

    #[test]
    fn a_changed_number_is_one_row_and_one_update() {
        let a = scene(
            json!([{ "id": 1, "name": "hero", "components": { "CharacterController": { "jump_speed": 2.4, "speed": 4.0 } } }]),
            json!({}),
        );
        let b = scene(
            json!([{ "id": 1, "name": "hero", "components": { "CharacterController": { "jump_speed": 3.8, "speed": 4.0 } } }]),
            json!({}),
        );
        let d = diff("s.scene.json", &a, &b);
        assert_eq!(
            d.rows,
            vec![Row {
                label: "Hero: jump speed".into(),
                before: "2.4".into(),
                after: "3.8".into()
            }]
        );
        assert_eq!(d.undo.len(), 1);
        assert_eq!(d.undo[0].0, "entity_update");
        assert_eq!(
            d.undo[0].1["set"]["CharacterController"]["jump_speed"],
            json!(2.4)
        );
    }

    #[test]
    fn vectors_stay_one_row() {
        let a = scene(
            json!([{ "id": 2, "components": { "Position": { "x": 0.0, "y": 1.0, "z": 0.0 } } }]),
            json!({}),
        );
        let b = scene(
            json!([{ "id": 2, "components": { "Position": { "x": 0.0, "y": 2.5, "z": 0.0 } } }]),
            json!({}),
        );
        let d = diff("s", &a, &b);
        assert_eq!(d.rows.len(), 1);
        assert_eq!(d.rows[0].label, "#2: position");
        assert_eq!(d.rows[0].before, "0, 1, 0");
        assert_eq!(d.rows[0].after, "0, 2.5, 0");
    }

    #[test]
    fn undo_recreates_then_updates_then_deletes() {
        let a = scene(
            json!([
                { "id": 1, "name": "lamp", "components": { "PointLight": { "intensity": 1.0 } } },
                { "id": 2, "name": "rock", "components": {} }
            ]),
            json!({ "Fog": { "density": 0.1 } }),
        );
        let b = scene(
            json!([
                { "id": 1, "name": "beacon", "components": { "PointLight": { "intensity": 3.0 }, "Hidden": {} } },
                { "id": 3, "name": "island", "components": {} }
            ]),
            json!({ "Bloom": { "strength": 0.2 } }),
        );
        let d = diff("s", &a, &b);
        let ops: Vec<&str> = d.undo.iter().map(|(o, _)| o.as_str()).collect();
        assert_eq!(
            ops,
            vec![
                "entity_create",
                "entity_update",
                "entity_delete",
                "resource_set",
                "resource_remove"
            ]
        );
        let update = &d.undo[1].1;
        assert_eq!(update["name"], json!("lamp"));
        assert_eq!(update["remove"], json!(["Hidden"]));
        assert_eq!(update["set"]["PointLight"]["intensity"], json!(1.0));
        assert_eq!(d.undo[0].1["name"], json!("rock"));
        assert!(d.rows.iter().any(|r| r.label == "Added island"));
        assert!(d.rows.iter().any(|r| r.label == "Removed rock"));
    }

    #[test]
    fn same_scene_is_empty() {
        let a = scene(json!([{ "id": 1, "components": {} }]), json!({}));
        assert!(diff("s", &a, &a).is_empty());
    }

    #[test]
    fn words_reads_both_cases() {
        assert_eq!(words("JumpHeight"), "jump height");
        assert_eq!(words("jump_height"), "jump height");
        assert_eq!(sentence(&words("PointLight")), "Point light");
        assert_eq!(short(&json!("a".repeat(40))).chars().count(), 28);
    }
}

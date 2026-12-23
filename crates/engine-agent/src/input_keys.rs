//! Refuses input fields an operation does not have (decision 0772).
//!
//! `deny_unknown_fields` does not work together with `flatten`, which most operations use for
//! their target, so a misspelled field was dropped and the operation ran without it. The
//! input's JSON Schema knows every field, flattened or not: this walks both together.

use crate::codes;
use engine_core::{Diagnostic, Errors};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Deepest nesting followed; schemas may refer to themselves.
const MAX_DEPTH: usize = 12;

/// The fields a schema names, and whether it takes others too.
#[derive(Default)]
struct Fields<'a> {
    known: BTreeMap<&'a str, Vec<&'a Value>>,
    items: Vec<&'a Value>,
    open: bool,
    /// A nested type that refuses unknown fields itself. It may take one its schema leaves out
    /// on purpose (`InputEvent.answer`), so what it does with them is up to it.
    strict: bool,
}

pub(crate) fn check(op: &str, schema: &Value, input: &Value) -> Result<(), Errors> {
    let mut found = Vec::new();
    walk(op, schema, &[schema], input, "", 0, &mut found);
    if found.is_empty() {
        Ok(())
    } else {
        Err(Errors(found))
    }
}

fn walk(
    op: &str,
    root: &Value,
    schemas: &[&Value],
    input: &Value,
    at: &str,
    depth: usize,
    out: &mut Vec<Diagnostic>,
) {
    if depth > MAX_DEPTH || !(input.is_object() || input.is_array()) {
        return;
    }
    let mut f = Fields::default();
    for s in schemas {
        gather(root, s, &mut f, 0);
    }
    // At the top a flattened part's own rule can stand in the whole input's schema, where
    // nothing enforces it.
    f.strict &= depth > 0;
    match input {
        Value::Object(m) if !f.open && !f.known.is_empty() => object(op, root, &f, m, at, depth, out),
        Value::Array(list) if !f.items.is_empty() => {
            for (i, x) in list.iter().enumerate() {
                walk(op, root, &f.items, x, &format!("{at}{i}."), depth + 1, out);
            }
        }
        _ => {}
    }
}

fn object(
    op: &str,
    root: &Value,
    f: &Fields,
    input: &Map<String, Value>,
    at: &str,
    depth: usize,
    out: &mut Vec<Diagnostic>,
) {
    for (key, value) in input {
        match f.known.get(key.as_str()) {
            None if f.strict => {}
            Some(schemas) => walk(op, root, schemas, value, &format!("{at}{key}."), depth + 1, out),
            None => {
                let names: Vec<&str> = f.known.keys().copied().collect();
                out.push(
                    Diagnostic::error(codes::BAD_INPUT, format!("`{op}` has no field `{at}{key}`"))
                        .fix(format!("fields here: {}", names.join(", "))),
                );
            }
        }
    }
}

/// Adds what `schema` says about fields: its own, those of the schemas it refers to and those
/// of every alternative.
fn gather<'a>(root: &'a Value, schema: &'a Value, f: &mut Fields<'a>, depth: usize) {
    if depth > MAX_DEPTH {
        f.open = true;
        return;
    }
    let Some(s) = schema.as_object() else {
        // `true`: anything goes.
        f.open |= schema.as_bool() == Some(true);
        return;
    };
    if let Some(target) = s
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|r| r.strip_prefix('#'))
        .and_then(|p| root.pointer(p))
    {
        gather(root, target, f, depth + 1);
    }
    for (name, sub) in s
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        f.known.entry(name).or_default().push(sub);
    }
    match s.get("items") {
        Some(items) => f.items.push(items),
        None => f.items.extend(
            s.get("prefixItems")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        ),
    }
    // A map, or a type this schema does not describe further.
    f.strict |= s.get("additionalProperties") == Some(&Value::Bool(false));
    f.open |= s
        .get("additionalProperties")
        .is_some_and(|a| *a != Value::Bool(false))
        || s.contains_key("patternProperties");
    let is_object = s
        .get("type")
        .is_some_and(|t| t == "object" || t.as_array().is_some_and(|a| a.iter().any(|x| x == "object")));
    let mut parts = 0;
    for key in ["allOf", "anyOf", "oneOf"] {
        for sub in s.get(key).and_then(Value::as_array).into_iter().flatten() {
            parts += 1;
            gather(root, sub, f, depth + 1);
        }
    }
    let says_nothing = parts == 0 && !s.contains_key("$ref") && !s.contains_key("properties");
    f.open |= says_nothing
        && (is_object || !s.contains_key("type") && !s.contains_key("const") && !s.contains_key("enum"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Agent, engine::Engine, op};
    use schemars::JsonSchema;
    use serde::{Deserialize, Serialize};
    use serde_json::json;

    #[derive(Deserialize, JsonSchema)]
    struct Target {
        #[allow(dead_code)]
        scene: Option<String>,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct Part {
        name: String,
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct Input {
        #[serde(flatten)]
        target: Target,
        rect: Option<[f32; 4]>,
        #[serde(default)]
        parts: Vec<Part>,
        /// Any JSON.
        set: Option<Value>,
        #[serde(default)]
        map: BTreeMap<String, i32>,
    }

    #[derive(Serialize, JsonSchema)]
    struct Empty {}

    fn call(input: Value) -> Result<Value, Errors> {
        let engine = Engine::builder()
            .op(op("critic_check", "Test.", false, |_, _: Input| Ok(Empty {})))
            .build()
            .unwrap();
        Agent::with_engine(std::env::temp_dir(), false, engine).call("critic_check", input)
    }

    #[test]
    fn a_misspelled_field_is_refused_at_any_depth() {
        let e = call(json!({"scene": "a", "rects": [0, 0, 1, 1]})).unwrap_err();
        assert_eq!(e.0[0].code, codes::BAD_INPUT);
        assert!(e.0[0].message.contains("`rects`"), "{e}");
        assert!(e.0[0].fix.as_deref().unwrap_or("").contains("rect"), "{e}");
        let e = call(json!({"parts": [{"name": "a"}, {"name": "b", "sise": 1}]})).unwrap_err();
        assert!(e.0[0].message.contains("`parts.1.sise`"), "{e}");
    }

    #[test]
    fn known_fields_maps_and_free_values_pass() {
        call(
            json!({"scene": "a", "rect": [0, 0, 1, 1], "parts": [{"name": "a"}],
            "set": {"Anything": {"x": 1}}, "map": {"k": 2}}),
        )
        .unwrap();
        call(Value::Null).unwrap();
    }
}

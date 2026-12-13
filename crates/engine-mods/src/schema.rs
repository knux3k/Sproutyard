//! The shape a game gives one of its data tables (decision 0625): `<table>.schema.json` beside
//! a table the game lists under `mods.tables` (for `data/items.json`, `data/items.schema.json`).
//! A table changed by packs must still fit it, or the pack that broke it is refused.
//!
//! The keywords are a small part of JSON Schema, enough for tables of rows: `type` (`object`,
//! `array`, `string`, `number`, `integer`, `boolean`, `null`, or a list of them),
//! `properties`, `required`, `additionalProperties: false`, `items`, `enum`, `minimum`,
//! `maximum`. Any other keyword is ignored, so a game may write a fuller schema for its own
//! tools.

use serde_json::Value;

/// The schema file of table `file`: `data/items.json` -> `data/items.schema.json`.
pub fn file_for(table: &str) -> String {
    let stem = table.strip_suffix(".json").unwrap_or(table);
    format!("{stem}.schema.json")
}

/// Whether `value` fits `schema`; the error names the first place that does not.
pub fn check(value: &Value, schema: &Value) -> Result<(), String> {
    walk(value, schema, &mut String::new())
}

fn type_fits(value: &Value, name: &str) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    }
}

/// `at` is the pointer of `value` in the table; it grows and shrinks as the walk goes down
/// and back up, so one string serves the whole walk.
fn walk(value: &Value, schema: &Value, at: &mut String) -> Result<(), String> {
    let place = |at: &str| {
        if at.is_empty() {
            "/".to_string()
        } else {
            at.to_string()
        }
    };
    let fits = match &schema["type"] {
        Value::String(t) => type_fits(value, t),
        Value::Array(ts) => ts.iter().any(|t| t.as_str().is_some_and(|t| type_fits(value, t))),
        _ => true,
    };
    if !fits {
        return Err(format!("`{}` is not of type {}", place(at), schema["type"]));
    }
    if let Some(choices) = schema["enum"].as_array()
        && !choices.contains(value)
    {
        return Err(format!("`{}` is not one of {}", place(at), schema["enum"]));
    }
    if let Some(n) = value.as_f64() {
        if schema["minimum"].as_f64().is_some_and(|m| n < m) {
            return Err(format!("`{}` is below {}", place(at), schema["minimum"]));
        }
        if schema["maximum"].as_f64().is_some_and(|m| n > m) {
            return Err(format!("`{}` is above {}", place(at), schema["maximum"]));
        }
    }
    if let Some(map) = value.as_object() {
        if let Some(required) = schema["required"].as_array() {
            for key in required.iter().filter_map(Value::as_str) {
                if !map.contains_key(key) {
                    return Err(format!("`{}` lacks `{key}`", place(at)));
                }
            }
        }
        let props = schema["properties"].as_object();
        for (key, v) in map {
            let mark = at.len();
            at.push('/');
            at.push_str(&key.replace('~', "~0").replace('/', "~1"));
            match props.and_then(|p| p.get(key)) {
                Some(s) => walk(v, s, at)?,
                None if schema["additionalProperties"] == false => {
                    return Err(format!("`{}` is not a known field", place(at)));
                }
                None => {}
            }
            at.truncate(mark);
        }
    }
    if let (Some(list), Some(items)) = (value.as_array(), schema.get("items")) {
        for (i, v) in list.iter().enumerate() {
            let mark = at.len();
            at.push('/');
            at.push_str(&i.to_string());
            walk(v, items, at)?;
            at.truncate(mark);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tables_are_checked_against_their_shape() {
        let schema = json!({"type": "object", "required": ["rows"], "properties": {"rows": {
            "type": "array", "items": {"type": "object", "required": ["id"], "additionalProperties": false,
            "properties": {"id": {"type": "string"}, "cost": {"type": "integer", "minimum": 0, "maximum": 99},
            "kind": {"enum": ["a", "b"]}}}}}});
        assert!(check(&json!({"rows": [{"id": "x", "cost": 3, "kind": "a"}]}), &schema).is_ok());
        for (bad, want) in [
            (json!({}), "`/` lacks `rows`"),
            (json!({"rows": [{"id": 1}]}), "`/rows/0/id` is not of type"),
            (
                json!({"rows": [{"id": "x", "cost": 100}]}),
                "`/rows/0/cost` is above 99",
            ),
            (json!({"rows": [{"id": "x", "cost": -1}]}), "is below 0"),
            (json!({"rows": [{"id": "x", "cost": 1.5}]}), "is not of type"),
            (json!({"rows": [{"id": "x", "kind": "c"}]}), "is not one of"),
            (
                json!({"rows": [{"id": "x", "more": 1}]}),
                "`/rows/0/more` is not a known field",
            ),
        ] {
            let e = check(&bad, &schema).unwrap_err();
            assert!(e.contains(want), "{e}");
        }
        assert_eq!(file_for("data/items.json"), "data/items.schema.json");
    }
}

//! Colours of solids and faces from presentation styles (`STYLED_ITEM` and
//! `OVER_RIDING_STYLED_ITEM`): the style chain is walked down to its first `COLOUR_RGB` or
//! `DRAUGHTING_PRE_DEFINED_COLOUR`. The walk is bounded in depth and in instances visited, so a
//! style that refers to itself, or a long chain, ends.

use std::collections::{HashMap, HashSet};

use crate::model::Decoder;
use crate::p21::{Exchange, Value};

/// Instances visited per styled item before its walk gives up.
const MAX_VISITS: usize = 64;
/// Levels of references followed from a styled item.
const MAX_DEPTH: usize = 12;

/// Colour (linear 0..1 as written in the file) by the id of the item it styles. Overriding
/// styles are applied after plain ones, each kind in id order.
pub fn colours(x: &Exchange) -> HashMap<u64, [f32; 3]> {
    let d = Decoder::new(x);
    let mut out = HashMap::new();
    for kind in ["STYLED_ITEM", "OVER_RIDING_STYLED_ITEM"] {
        for id in d.all(kind) {
            let Ok(r) = d.record(id, kind) else { continue };
            // STYLED_ITEM(name, styles, item); the overriding kind adds the item it overrides.
            let Some(Value::Ref(item)) = r.params.get(2) else {
                continue;
            };
            let mut seen = HashSet::new();
            if let Some(c) = r.params.get(1).and_then(|s| find(&d, s, 0, &mut seen)) {
                out.insert(*item, c);
            }
        }
    }
    out
}

fn find(d: &Decoder, v: &Value, depth: usize, seen: &mut HashSet<u64>) -> Option<[f32; 3]> {
    if depth > MAX_DEPTH {
        return None;
    }
    match v {
        Value::List(items) => items.iter().find_map(|i| find(d, i, depth + 1, seen)),
        Value::Typed(_, inner) => find(d, inner, depth + 1, seen),
        Value::Ref(id) => {
            if seen.len() >= MAX_VISITS || !seen.insert(*id) {
                return None;
            }
            let e = d.entity(*id).ok()?;
            for r in &e.records {
                match r.name.as_str() {
                    "COLOUR_RGB" => return rgb(&r.params),
                    "DRAUGHTING_PRE_DEFINED_COLOUR" => {
                        return match r.params.first() {
                            Some(Value::Str(name)) => named(name),
                            _ => None,
                        };
                    }
                    _ => {}
                }
            }
            e.records
                .iter()
                .flat_map(|r| &r.params)
                .find_map(|p| find(d, p, depth + 1, seen))
        }
        _ => None,
    }
}

fn rgb(params: &[Value]) -> Option<[f32; 3]> {
    let mut c = [0.0f32; 3];
    for (slot, v) in c.iter_mut().zip(params.iter().skip(1)) {
        let x = match v {
            Value::Real(x) => *x,
            Value::Int(i) => *i as f64,
            _ => return None,
        };
        if !x.is_finite() {
            return None;
        }
        *slot = x.clamp(0.0, 1.0) as f32;
    }
    Some(c)
}

/// The predefined colours of ISO 10303-46.
fn named(name: &str) -> Option<[f32; 3]> {
    Some(match name {
        "black" => [0.0, 0.0, 0.0],
        "red" => [1.0, 0.0, 0.0],
        "green" => [0.0, 1.0, 0.0],
        "blue" => [0.0, 0.0, 1.0],
        "yellow" => [1.0, 1.0, 0.0],
        "magenta" => [1.0, 0.0, 1.0],
        "cyan" => [0.0, 1.0, 1.0],
        "white" => [1.0, 1.0, 1.0],
        _ => return None,
    })
}

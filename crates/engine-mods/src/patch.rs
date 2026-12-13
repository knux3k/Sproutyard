//! Data patches (decision 0625): a pack changes single fields of a game's JSON files, or adds
//! and removes rows, instead of replacing the whole file, so two packs that touch different
//! rows of one table both apply.
//!
//! A patch file lies in the pack's `patches/` folder:
//!
//! ```json
//! {"format": "sproutyard.patch", "version": 1, "file": "scenes/main.scene.json", "ops": [
//!   {"op": "set", "path": "/entities/id=5/components/UiText/color/b", "value": 1.0},
//!   {"op": "add", "path": "/entities/-", "value": {"id": 90, "components": {}}},
//!   {"op": "remove", "path": "/entities/id=7"}
//! ]}
//! ```
//!
//! A path is a JSON pointer (RFC 6901: `/` between parts, `~1` for `/` and `~0` for `~` in
//! a name). In a list a part may also be `key=value`, the row whose `key` field is `value`
//! (as text: `id=5` finds `"id": 5`), so a patch names a row by its id, not by a place that
//! another pack's added row would move. `-` is the end of a list (add only).
//!
//! - `set` changes a value that is there; `add` puts a new one where there was none (a new
//!   key, or a row at the end of a list); `remove` takes one away.
//! - A pack may patch only the files its game lists under `mods.tables`.
//!
//! Everything here runs once, before the game loads.

use serde_json::Value;

pub const FORMAT: &str = "sproutyard.patch";
/// The folder of a pack that holds its patch files (`patches/<name>.json`).
pub const FOLDER: &str = "patches/";
/// Most operations in one patch file.
pub const MAX_OPS: usize = 4096;

/// What an operation does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Add,
    Set,
    Remove,
}

/// One operation of a patch file.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    pub kind: Kind,
    /// The pointer as written.
    pub path: String,
    /// The value for `add` and `set` (`Null` for `remove`).
    pub value: Value,
}

/// A parsed patch file.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    /// The game file it changes, relative to the game folder.
    pub file: String,
    pub ops: Vec<Op>,
}

/// Reads a patch file's bytes; the error says what is wrong.
pub fn parse(bytes: &[u8]) -> Result<Patch, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
    if v["format"] != FORMAT || v["version"] != 1 {
        return Err(format!("not a version 1 `{FORMAT}` file"));
    }
    let file = v["file"]
        .as_str()
        .filter(|f| crate::check::relative_name(f))
        .ok_or("`file` must name a game file relative to the game folder")?
        .to_string();
    let list = v["ops"]
        .as_array()
        .filter(|l| l.len() <= MAX_OPS)
        .ok_or_else(|| format!("`ops` must be a list of at most {MAX_OPS} operations"))?;
    let mut ops = Vec::with_capacity(list.len());
    for (i, o) in list.iter().enumerate() {
        let kind = match o["op"].as_str() {
            Some("add") => Kind::Add,
            Some("set") => Kind::Set,
            Some("remove") => Kind::Remove,
            _ => return Err(format!("operation {i}: `op` must be add, set or remove")),
        };
        let path = o["path"]
            .as_str()
            .filter(|p| p.starts_with('/'))
            .ok_or_else(|| format!("operation {i}: `path` must be a pointer starting with `/`"))?
            .to_string();
        let value = match (kind, o.get("value")) {
            (Kind::Remove, _) => Value::Null,
            (_, Some(v)) => v.clone(),
            (_, None) => return Err(format!("operation {i}: add and set need a `value`")),
        };
        ops.push(Op { kind, path, value });
    }
    Ok(Patch { file, ops })
}

/// The parts of a pointer, unescaped (`~1` is `/`, `~0` is `~`).
fn parts(path: &str) -> Vec<String> {
    path.split('/')
        .skip(1)
        .map(|p| p.replace("~1", "/").replace("~0", "~"))
        .collect()
}

/// A value as the text a `key=value` part compares with.
fn as_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// The index in `list` that `part` names: a number, or `key=value`.
fn index_in(list: &[Value], part: &str) -> Option<usize> {
    if let Ok(i) = part.parse::<usize>() {
        return (i < list.len()).then_some(i);
    }
    let (key, want) = part.split_once('=')?;
    list.iter()
        .position(|row| row.get(key).and_then(as_text).as_deref() == Some(want))
}

/// The value one part below `v`.
fn child<'a>(v: &'a mut Value, part: &str) -> Option<&'a mut Value> {
    match v {
        Value::Object(map) => map.get_mut(part),
        Value::Array(list) => {
            let i = index_in(list, part)?;
            list.get_mut(i)
        }
        _ => None,
    }
}

/// Applies one operation to `doc`. On success gives the key two packs' operations are
/// compared by for the conflict report: the path, or for a row added at the end of a list
/// the list's path and the row's `id=<id>`; `None` for a row without an id (two such rows
/// never conflict). The error says which part of the path did not fit.
pub fn apply(doc: &mut Value, op: &Op) -> Result<Option<String>, String> {
    let all = parts(&op.path);
    let Some((last, above)) = all.split_last() else {
        return Err(format!(
            "`{}` names the whole file; replace the file instead",
            op.path
        ));
    };
    let mut at = doc;
    for (n, part) in above.iter().enumerate() {
        at =
            child(at, part).ok_or_else(|| format!("`{}`: nothing at `/{}`", op.path, all[..=n].join("/")))?;
    }
    let missing = || format!("`{}`: nothing there to {}", op.path, kind_name(op.kind));
    match (op.kind, at) {
        (Kind::Add, Value::Object(map)) => {
            if map.contains_key(last) {
                return Err(format!("`{}` is already there; use set", op.path));
            }
            map.insert(last.clone(), op.value.clone());
        }
        (Kind::Add, Value::Array(list)) => {
            if last != "-" {
                return Err(format!("`{}`: add a row at the end of a list with `-`", op.path));
            }
            list.push(op.value.clone());
            let parent = op.path.strip_suffix("/-").unwrap_or(&op.path);
            return Ok(op
                .value
                .get("id")
                .and_then(as_text)
                .map(|id| format!("{parent}/id={id}")));
        }
        (Kind::Set, Value::Object(map)) => *map.get_mut(last).ok_or_else(missing)? = op.value.clone(),
        (Kind::Set, Value::Array(list)) => {
            let i = index_in(list, last).ok_or_else(missing)?;
            list[i] = op.value.clone();
        }
        (Kind::Remove, Value::Object(map)) => {
            map.remove(last).ok_or_else(missing)?;
        }
        (Kind::Remove, Value::Array(list)) => {
            let i = index_in(list, last).ok_or_else(missing)?;
            list.remove(i);
        }
        _ => return Err(format!("`{}`: the parent is not an object or a list", op.path)),
    }
    Ok(Some(op.path.clone()))
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Add => "add",
        Kind::Set => "set",
        Kind::Remove => "remove",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn op(kind: Kind, path: &str, value: Value) -> Op {
        Op {
            kind,
            path: path.into(),
            value,
        }
    }

    #[test]
    fn rows_are_found_by_id_and_fields_set() {
        let mut doc = json!({"rows": [{"id": "lamp", "cost": 3}, {"id": 7, "cost": 1}], "a/b": {"~": 1}});
        assert_eq!(
            apply(&mut doc, &op(Kind::Set, "/rows/id=lamp/cost", json!(5))).unwrap(),
            Some("/rows/id=lamp/cost".into())
        );
        apply(&mut doc, &op(Kind::Set, "/rows/id=7/cost", json!(2))).unwrap();
        apply(&mut doc, &op(Kind::Set, "/a~1b/~0", json!(2))).unwrap();
        assert_eq!(
            apply(&mut doc, &op(Kind::Add, "/rows/-", json!({"id": "torch"}))).unwrap(),
            Some("/rows/id=torch".into())
        );
        assert_eq!(
            apply(&mut doc, &op(Kind::Add, "/rows/-", json!(4))).unwrap(),
            None
        );
        apply(&mut doc, &op(Kind::Remove, "/rows/id=7", Value::Null)).unwrap();
        apply(&mut doc, &op(Kind::Add, "/rows/0/new", json!(true))).unwrap();
        assert_eq!(
            doc,
            json!({"rows": [{"id": "lamp", "cost": 5, "new": true}, {"id": "torch"}, 4], "a/b": {"~": 2}})
        );
    }

    #[test]
    fn a_path_that_does_not_fit_says_where() {
        let mut doc = json!({"rows": [{"id": 1}], "n": 1});
        for (o, want) in [
            (op(Kind::Set, "/rows/id=2/x", json!(1)), "nothing at `/rows/id=2`"),
            (op(Kind::Set, "/rows/id=1/x", json!(1)), "nothing there to set"),
            (op(Kind::Add, "/n", json!(1)), "already there"),
            (op(Kind::Add, "/rows/0", json!(1)), "with `-`"),
            (op(Kind::Remove, "/gone", Value::Null), "nothing there to remove"),
            (op(Kind::Set, "/n/x", json!(1)), "not an object or a list"),
        ] {
            let e = apply(&mut doc, &o).unwrap_err();
            assert!(e.contains(want), "{e}");
        }
        assert_eq!(doc, json!({"rows": [{"id": 1}], "n": 1}));
    }

    #[test]
    fn patch_files_are_checked() {
        let good = br#"{"format":"sproutyard.patch","version":1,"file":"data/t.json","ops":[{"op":"set","path":"/a","value":1},{"op":"remove","path":"/b"}]}"#;
        let p = parse(good).unwrap();
        assert_eq!(
            (p.file.as_str(), p.ops.len(), p.ops[1].kind),
            ("data/t.json", 2, Kind::Remove)
        );
        for bad in [
            &br#"{"format":"sproutyard.patch","version":2,"file":"a.json","ops":[]}"#[..],
            br#"{"format":"sproutyard.patch","version":1,"file":"../a.json","ops":[]}"#,
            br#"{"format":"sproutyard.patch","version":1,"file":"a.json","ops":[{"op":"move","path":"/a"}]}"#,
            br#"{"format":"sproutyard.patch","version":1,"file":"a.json","ops":[{"op":"set","path":"a","value":1}]}"#,
            br#"{"format":"sproutyard.patch","version":1,"file":"a.json","ops":[{"op":"set","path":"/a"}]}"#,
            b"nope",
        ] {
            assert!(parse(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }
}

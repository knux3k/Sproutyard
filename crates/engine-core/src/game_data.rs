//! Components a game declares as data, without Rust (decision 0365).
//!
//! A game folder (the one holding `marionette.json`) may hold `components.json`:
//!
//! ```json
//! {
//!   "version": 1,
//!   "components": {
//!     "Health": {
//!       "description": "Hit points.",
//!       "fields": {
//!         "hp": { "type": "integer", "default": 10 },
//!         "drops": { "type": "entity[]", "description": "What falls out." }
//!       }
//!     }
//!   }
//! }
//! ```
//!
//! Scene files write each declared component under its own name, checked like a built-in
//! type. In the world all of an entity's declared components live in one built-in component,
//! [`GameData`], a list sorted by name, so the core holds no game types and a scene without
//! declared components has no `GameData` and hashes as before.
//!
//! Ownership: [`GameTypes`] shares one immutable list of declarations (`Arc`), so the
//! registry, the world resource and every script host point at the same memory; nothing
//! clones the declarations themselves.

use crate::builtin::SceneRef;
use crate::error::{Diagnostic, Errors, Result, codes};
use bevy_ecs::component::Component;
use bevy_ecs::resource::Resource;
use bevy_reflect::Reflect;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The declarations file, beside the game's `marionette.json`.
pub const FILE: &str = "components.json";
/// The project file that marks a game folder.
pub const PROJECT: &str = "marionette.json";
/// Name of the built-in component that holds an entity's declared components. Never written
/// in scene files under this name.
pub const STORE: &str = "GameData";
/// Upper bounds, so a file or a script cannot grow one entity without limit.
pub const MAX_COMPONENTS: usize = 64;
pub const MAX_FIELDS: usize = 32;
pub const MAX_TEXT: usize = 1024;
pub const MAX_LIST: usize = 256;
const MAX_NAME: usize = 48;
/// Folders looked at above a scene for its game folder.
const MAX_UP: usize = 8;

/// The kind of one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scalar {
    Number,
    Integer,
    Boolean,
    Text,
    Vector,
    Entity,
}

impl Scalar {
    const ALL: [(Scalar, &'static str); 6] = [
        (Scalar::Number, "number"),
        (Scalar::Integer, "integer"),
        (Scalar::Boolean, "boolean"),
        (Scalar::Text, "string"),
        (Scalar::Vector, "vector"),
        (Scalar::Entity, "entity"),
    ];

    pub fn word(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(s, _)| *s == self)
            .map_or("number", |(_, w)| w)
    }

    fn from_word(word: &str) -> Option<Scalar> {
        Self::ALL.iter().find(|(_, w)| *w == word).map(|(s, _)| *s)
    }
}

/// A field's type: one value, or a list of them (`"number[]"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldType {
    pub scalar: Scalar,
    pub list: bool,
}

impl FieldType {
    /// As written in the file: `integer`, `vector[]`.
    pub fn word(self) -> String {
        if self.list {
            format!("{}[]", self.scalar.word())
        } else {
            self.scalar.word().to_string()
        }
    }

    fn parse(word: &str) -> Option<FieldType> {
        match word.strip_suffix("[]") {
            Some(s) => Scalar::from_word(s).map(|scalar| FieldType { scalar, list: true }),
            None => Scalar::from_word(word).map(|scalar| FieldType { scalar, list: false }),
        }
    }

    /// The value a field takes when neither the file nor the scene gives one.
    fn zero(self) -> GameValue {
        match (self.scalar, self.list) {
            (Scalar::Number, false) => GameValue::Number(0.0),
            (Scalar::Integer, false) => GameValue::Integer(0),
            (Scalar::Boolean, false) => GameValue::Boolean(false),
            (Scalar::Text, false) => GameValue::Text(String::new()),
            (Scalar::Vector, false) => GameValue::Vector(GameVector::default()),
            (Scalar::Entity, false) => GameValue::Entity(None),
            (Scalar::Number, true) => GameValue::Numbers(Vec::new()),
            (Scalar::Integer, true) => GameValue::Integers(Vec::new()),
            (Scalar::Boolean, true) => GameValue::Booleans(Vec::new()),
            (Scalar::Text, true) => GameValue::Texts(Vec::new()),
            (Scalar::Vector, true) => GameValue::Vectors(Vec::new()),
            (Scalar::Entity, true) => GameValue::Entities(Vec::new()),
        }
    }

    /// The TypeScript type of the field (generated typings).
    pub fn typescript(self) -> String {
        let one = match self.scalar {
            Scalar::Number | Scalar::Integer => "number",
            Scalar::Boolean => "boolean",
            Scalar::Text => "string",
            Scalar::Vector => "{ x: number; y: number; z: number }",
            Scalar::Entity if self.list => "number",
            Scalar::Entity => "number | null",
        };
        if self.list {
            format!("Array<{one}>")
        } else {
            one.to_string()
        }
    }

    /// A JSON Schema of the field's value (`project_schema`, the scene-file schema).
    pub fn schema(self) -> Value {
        let one = match self.scalar {
            Scalar::Number => json!({ "type": "number" }),
            Scalar::Integer => json!({ "type": "integer" }),
            Scalar::Boolean => json!({ "type": "boolean" }),
            Scalar::Text => json!({ "type": "string", "maxLength": MAX_TEXT }),
            Scalar::Vector => json!({
                "type": "object",
                "properties": { "x": { "type": "number" }, "y": { "type": "number" }, "z": { "type": "number" } },
                "required": ["x", "y", "z"],
                "additionalProperties": false
            }),
            Scalar::Entity if self.list => json!({ "type": "integer", "minimum": 1 }),
            Scalar::Entity => json!({ "type": ["integer", "null"], "minimum": 1 }),
        };
        if self.list {
            json!({ "type": "array", "items": one, "maxItems": MAX_LIST })
        } else {
            one
        }
    }
}

/// One declared field.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldDecl {
    pub name: String,
    pub ty: FieldType,
    pub default: GameValue,
    pub description: String,
}

/// One declared component; `fields` sorted by name.
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentDecl {
    pub name: String,
    pub description: String,
    pub fields: Vec<FieldDecl>,
}

/// A three-number vector; `f64` like every number a script holds.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct GameVector {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// One field's value. A tagged union of the declared kinds; lists hold one kind each.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum GameValue {
    Number(f64),
    Integer(i64),
    Boolean(bool),
    Text(String),
    Vector(GameVector),
    /// `None` is "no entity" (`null`).
    Entity(Option<SceneRef>),
    Numbers(Vec<f64>),
    Integers(Vec<i64>),
    Booleans(Vec<bool>),
    Texts(Vec<String>),
    Vectors(Vec<GameVector>),
    Entities(Vec<SceneRef>),
}

/// One field of a stored component.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct GameField {
    pub name: String,
    pub value: GameValue,
}

/// One declared component on an entity: every declared field, sorted by name.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct GamePart {
    pub name: String,
    pub fields: Vec<GameField>,
}

/// Every declared component of one entity, sorted by name (decision 0365). Scene files and
/// snapshots show the parts under their own names; this name never appears in them.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct GameData {
    pub parts: Vec<GamePart>,
}

impl GameData {
    pub fn get(&self, name: &str) -> Option<&GamePart> {
        self.parts
            .binary_search_by(|p| p.name.as_str().cmp(name))
            .ok()
            .and_then(|i| self.parts.get(i))
    }

    /// Puts `part` in, replacing one of the same name.
    pub fn set(&mut self, part: GamePart) {
        match self.parts.binary_search_by(|p| p.name.cmp(&part.name)) {
            Ok(i) => self.parts[i] = part,
            Err(i) => self.parts.insert(i, part),
        }
    }

    /// Takes the part out; true when there was one.
    pub fn remove(&mut self, name: &str) -> bool {
        match self.parts.binary_search_by(|p| p.name.as_str().cmp(name)) {
            Ok(i) => {
                self.parts.remove(i);
                true
            }
            Err(_) => false,
        }
    }
}

/// The declarations of one game, shared (`Arc`) and immutable. Also a world resource while a
/// game declares any, so script hosts read the same list; never registered, so it is not part
/// of scene text or the state hash.
#[derive(Resource, Debug, Clone, Default)]
pub struct GameTypes {
    list: Arc<Vec<ComponentDecl>>,
}

/// One problem with a value given for a declared component.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub code: &'static str,
    pub field: Option<String>,
    pub message: String,
    pub fix: String,
}

impl GameTypes {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&ComponentDecl> {
        self.list
            .binary_search_by(|c| c.name.as_str().cmp(name))
            .ok()
            .and_then(|i| self.list.get(i))
    }

    /// Every declaration, sorted by name.
    pub fn iter(&self) -> impl Iterator<Item = &ComponentDecl> {
        self.list.iter()
    }

    /// The declarations file of the game a scene in `dir` belongs to: `components.json` in the
    /// nearest folder at or above `dir` that holds `marionette.json`, when it has one.
    pub fn file_for(dir: &Path) -> Option<PathBuf> {
        let game = dir
            .ancestors()
            .take(MAX_UP)
            .find(|d| engine_host::files::exists(&d.join(PROJECT)))?;
        Some(game.join(FILE)).filter(|f| engine_host::files::exists(f))
    }

    /// The declarations for a scene in `dir` (none when its game has no file). `builtin`
    /// tells whether a name is already a registered type, which a game may not shadow.
    pub fn for_dir(dir: &Path, builtin: impl Fn(&str) -> bool) -> Result<GameTypes> {
        let Some(file) = GameTypes::file_for(dir) else {
            return Ok(GameTypes::default());
        };
        let shown = file.display().to_string();
        let text = engine_host::files::read_to_string(&file).map_err(|e| {
            Errors::from(
                Diagnostic::error(codes::IO_READ, format!("cannot read `{shown}`: {e}")).file(shown.clone()),
            )
        })?;
        GameTypes::parse(&text, builtin).map_err(|e| e.with_file(&shown))
    }

    /// Reads a declarations file. Every problem is reported, not just the first.
    pub fn parse(text: &str, builtin: impl Fn(&str) -> bool) -> Result<GameTypes> {
        let doc: Value = serde_json::from_str(text).map_err(|e| {
            Errors::from(
                Diagnostic::error(codes::GAME_PARSE, format!("invalid JSON: {e}"))
                    .at(Some(e.line()), Some(e.column()))
                    .fix("fix the JSON syntax at this position"),
            )
        })?;
        let spans = crate::json_span::spans(text);
        let shape = |msg: &str, ptr: &str, fix: &str| {
            Diagnostic::error(codes::GAME_SHAPE, msg.to_string())
                .at_pos(spans.get(ptr))
                .pointer(ptr.to_string())
                .fix(fix.to_string())
        };
        let mut errs = Vec::new();
        let Value::Object(root) = &doc else {
            return Err(shape(
                "the file must be a JSON object",
                "",
                "write {\"version\": 1, \"components\": {}}",
            )
            .into());
        };
        if root.get("version").and_then(Value::as_u64) != Some(1) {
            errs.push(shape(
                "missing or unsupported `version`",
                "/version",
                "add \"version\": 1",
            ));
        }
        for key in root.keys().filter(|k| *k != "version" && *k != "components") {
            let ptr = crate::json_span::pointer([key.as_str()]);
            errs.push(shape(
                &format!("unknown key `{key}`"),
                &ptr,
                "only `version` and `components` belong at the top",
            ));
        }
        let empty = Map::new();
        let comps = match root.get("components") {
            Some(Value::Object(c)) => c,
            _ => {
                errs.push(shape(
                    "missing `components` object",
                    "/components",
                    "add \"components\": { \"Name\": { \"fields\": {} } }",
                ));
                &empty
            }
        };
        if comps.len() > MAX_COMPONENTS {
            errs.push(shape(
                &format!("{} components declared; at most {MAX_COMPONENTS}", comps.len()),
                "/components",
                "merge components that always go together",
            ));
        }
        let mut list = Vec::new();
        for (name, body) in comps {
            let ptr = crate::json_span::pointer(["components", name.as_str()]);
            let at = |code, msg: String, ptr: &str, fix: String| {
                Diagnostic::error(code, msg)
                    .at_pos(spans.get(ptr))
                    .pointer(ptr.to_string())
                    .component(name.clone())
                    .fix(fix)
            };
            if !valid_name(name, true) {
                errs.push(at(
                    codes::GAME_NAME,
                    format!("component name `{name}` is not 1 to {MAX_NAME} letters and digits starting with an upper-case letter"),
                    &ptr,
                    "use a name like `Health` or `PickupValue`".into(),
                ));
                continue;
            }
            if name == STORE || builtin(name) {
                errs.push(at(
                    codes::GAME_SHADOWS,
                    format!("`{name}` is already an engine type"),
                    &ptr,
                    format!("pick another name, e.g. `Game{name}`"),
                ));
                continue;
            }
            let Value::Object(body) = body else {
                errs.push(at(
                    codes::GAME_SHAPE,
                    format!("`{name}` must be an object"),
                    &ptr,
                    "write { \"fields\": { ... } }".into(),
                ));
                continue;
            };
            for key in body.keys().filter(|k| *k != "fields" && *k != "description") {
                let p = format!("{ptr}{}", crate::json_span::pointer([key.as_str()]));
                errs.push(at(
                    codes::GAME_SHAPE,
                    format!("`{name}` has unknown key `{key}`"),
                    &p,
                    "a component has `description` and `fields`".into(),
                ));
            }
            let description = body
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let fields_ptr = format!("{ptr}/fields");
            let fields = match body.get("fields") {
                Some(Value::Object(f)) => f,
                None => &empty,
                Some(_) => {
                    errs.push(at(
                        codes::GAME_SHAPE,
                        format!("`{name}.fields` must be an object"),
                        &fields_ptr,
                        "write \"fields\": { \"hp\": { \"type\": \"integer\" } }".into(),
                    ));
                    continue;
                }
            };
            if fields.len() > MAX_FIELDS {
                errs.push(at(
                    codes::GAME_SHAPE,
                    format!("`{name}` has {} fields; at most {MAX_FIELDS}", fields.len()),
                    &fields_ptr,
                    "split it into two components".into(),
                ));
            }
            let mut decls = Vec::new();
            for (field, spec) in fields {
                let fp = format!("{fields_ptr}{}", crate::json_span::pointer([field.as_str()]));
                let bad =
                    |code, msg: String, ptr: &str, fix: String| at(code, msg, ptr, fix).field(field.clone());
                if !valid_name(field, false) {
                    errs.push(bad(
                        codes::GAME_NAME,
                        format!("field name `{field}` is not 1 to {MAX_NAME} letters, digits or `_` starting with a lower-case letter"),
                        &fp,
                        "use a name like `hp` or `maxHp`".into(),
                    ));
                    continue;
                }
                let Value::Object(spec) = spec else {
                    errs.push(bad(
                        codes::GAME_SHAPE,
                        format!("`{name}.{field}` must be an object"),
                        &fp,
                        "write { \"type\": \"number\" }".into(),
                    ));
                    continue;
                };
                for key in spec
                    .keys()
                    .filter(|k| !matches!(k.as_str(), "type" | "default" | "description"))
                {
                    let p = format!("{fp}{}", crate::json_span::pointer([key.as_str()]));
                    errs.push(bad(
                        codes::GAME_SHAPE,
                        format!("`{name}.{field}` has unknown key `{key}`"),
                        &p,
                        "a field has `type`, `default` and `description`".into(),
                    ));
                }
                let word = spec.get("type").and_then(Value::as_str).unwrap_or("");
                let Some(ty) = FieldType::parse(word) else {
                    errs.push(bad(
                        codes::GAME_TYPE,
                        format!("`{name}.{field}` has unknown type `{word}`"),
                        &format!("{fp}/type"),
                        "types: number, integer, boolean, string, vector, entity, each also as a list (`number[]`)".into(),
                    ));
                    continue;
                };
                let default = match spec.get("default") {
                    None => ty.zero(),
                    Some(v) => match value_from_json(ty, v) {
                        Ok(GameValue::Entity(Some(_))) | Ok(GameValue::Entities(_)) if !is_empty_list(v) => {
                            errs.push(bad(
                                codes::GAME_DEFAULT,
                                format!("`{name}.{field}` defaults to an entity; scene ids differ per scene"),
                                &format!("{fp}/default"),
                                "leave the default out (null, or an empty list)".into(),
                            ));
                            continue;
                        }
                        Ok(v) => v,
                        Err(msg) => {
                            errs.push(bad(
                                codes::GAME_DEFAULT,
                                format!("`{name}.{field}` default is wrong: {msg}"),
                                &format!("{fp}/default"),
                                format!("give a {} value", ty.word()),
                            ));
                            continue;
                        }
                    },
                };
                decls.push(FieldDecl {
                    name: field.clone(),
                    ty,
                    default,
                    description: spec
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                });
            }
            // `serde_json::Map` is a sorted map here (no `preserve_order`), so `decls` is sorted.
            list.push(ComponentDecl {
                name: name.clone(),
                description,
                fields: decls,
            });
        }
        if errs.is_empty() {
            Ok(GameTypes { list: Arc::new(list) })
        } else {
            Err(Errors(errs))
        }
    }
}

fn is_empty_list(v: &Value) -> bool {
    matches!(v, Value::Null) || v.as_array().is_some_and(Vec::is_empty)
}

fn valid_name(name: &str, upper: bool) -> bool {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| {
        if upper {
            c.is_ascii_uppercase()
        } else {
            c.is_ascii_lowercase()
        }
    });
    first_ok && name.len() <= MAX_NAME && chars.all(|c| c.is_ascii_alphanumeric() || (!upper && c == '_'))
}

impl ComponentDecl {
    /// Reads a value given for this component (a scene file, an operation, a script). Fields
    /// left out take their defaults; unknown fields and wrong values are problems. Entity
    /// references are not checked against the world here (the caller knows the ids).
    pub fn read(&self, value: &Value) -> std::result::Result<GamePart, Vec<Problem>> {
        let Value::Object(obj) = value else {
            return Err(vec![Problem {
                code: codes::SCENE_FIELD_TYPE,
                field: None,
                message: format!("`{}` must be an object, not {value}", self.name),
                fix: format!("write {{ {} }}", self.example()),
            }]);
        };
        let mut problems = Vec::new();
        for key in obj.keys() {
            if self.field(key).is_none() {
                let names: Vec<&str> = self.fields.iter().map(|f| f.name.as_str()).collect();
                problems.push(Problem {
                    code: codes::SCENE_UNKNOWN_FIELD,
                    field: Some(key.clone()),
                    message: format!("`{}` has no field `{key}`", self.name),
                    fix: crate::scene::closest(key, &names).map_or_else(
                        || format!("fields of `{}`: {}", self.name, names.join(", ")),
                        |b| format!("did you mean `{b}`?"),
                    ),
                });
            }
        }
        let mut fields = Vec::with_capacity(self.fields.len());
        for f in &self.fields {
            let value = match obj.get(&f.name) {
                None => f.default.clone(),
                Some(v) => match value_from_json(f.ty, v) {
                    Ok(v) => v,
                    Err(msg) => {
                        problems.push(Problem {
                            code: codes::SCENE_FIELD_TYPE,
                            field: Some(f.name.clone()),
                            message: format!("`{}.{}` has a wrong value: {msg}", self.name, f.name),
                            fix: format!("give a {} value", f.ty.word()),
                        });
                        continue;
                    }
                },
            };
            fields.push(GameField {
                name: f.name.clone(),
                value,
            });
        }
        if problems.is_empty() {
            Ok(GamePart {
                name: self.name.clone(),
                fields,
            })
        } else {
            Err(problems)
        }
    }

    pub fn field(&self, name: &str) -> Option<&FieldDecl> {
        self.fields
            .binary_search_by(|f| f.name.as_str().cmp(name))
            .ok()
            .and_then(|i| self.fields.get(i))
    }

    fn example(&self) -> String {
        self.fields
            .iter()
            .take(3)
            .map(|f| format!("\"{}\": {}", f.name, value_to_json(&f.default)))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// A JSON Schema of the component as scene files write it.
    pub fn schema(&self) -> Value {
        let mut props = Map::new();
        for f in &self.fields {
            let mut s = f.ty.schema();
            if let Value::Object(o) = &mut s {
                o.insert("default".into(), value_to_json(&f.default));
                if !f.description.is_empty() {
                    o.insert("description".into(), Value::String(f.description.clone()));
                }
            }
            props.insert(f.name.clone(), s);
        }
        // Every field is listed as required: a read always has all of them (a scene file may
        // leave any out, and gets its default).
        let required: Vec<&str> = self.fields.iter().map(|f| f.name.as_str()).collect();
        let mut out = json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false });
        if !self.description.is_empty()
            && let Value::Object(o) = &mut out
        {
            o.insert("description".into(), Value::String(self.description.clone()));
        }
        out
    }
}

/// Reads one value of type `ty` from JSON.
pub fn value_from_json(ty: FieldType, v: &Value) -> std::result::Result<GameValue, String> {
    if ty.list {
        let Value::Array(items) = v else {
            return Err(format!("expected a list, got {v}"));
        };
        if items.len() > MAX_LIST {
            return Err(format!("{} items; at most {MAX_LIST}", items.len()));
        }
        return Ok(match ty.scalar {
            Scalar::Number => GameValue::Numbers(list(items, number)?),
            Scalar::Integer => GameValue::Integers(list(items, integer)?),
            Scalar::Boolean => GameValue::Booleans(list(items, boolean)?),
            Scalar::Text => GameValue::Texts(list(items, text)?),
            Scalar::Vector => GameValue::Vectors(list(items, vector)?),
            Scalar::Entity => GameValue::Entities(list(items, entity)?),
        });
    }
    scalar(ty.scalar, v, true)
}

/// Integers JavaScript holds exactly: a script's `3` arrives as `3`, `3.0` or `3e0`.
const SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

fn list<T>(
    items: &[Value],
    one: fn(&Value) -> std::result::Result<T, String>,
) -> std::result::Result<Vec<T>, String> {
    items.iter().map(one).collect()
}

fn scalar(s: Scalar, v: &Value, null_entity: bool) -> std::result::Result<GameValue, String> {
    Ok(match s {
        Scalar::Number => GameValue::Number(number(v)?),
        Scalar::Integer => GameValue::Integer(integer(v)?),
        Scalar::Boolean => GameValue::Boolean(boolean(v)?),
        Scalar::Text => GameValue::Text(text(v)?),
        Scalar::Vector => GameValue::Vector(vector(v)?),
        Scalar::Entity if null_entity && v.is_null() => GameValue::Entity(None),
        Scalar::Entity => GameValue::Entity(Some(entity(v)?)),
    })
}

fn number(v: &Value) -> std::result::Result<f64, String> {
    v.as_f64().ok_or_else(|| format!("expected a number, got {v}"))
}

fn boolean(v: &Value) -> std::result::Result<bool, String> {
    v.as_bool()
        .ok_or_else(|| format!("expected true or false, got {v}"))
}

fn text(v: &Value) -> std::result::Result<String, String> {
    let t = v.as_str().ok_or_else(|| format!("expected a string, got {v}"))?;
    if t.len() > MAX_TEXT {
        return Err(format!("a string of {} bytes; at most {MAX_TEXT}", t.len()));
    }
    Ok(t.to_string())
}

fn vector(v: &Value) -> std::result::Result<GameVector, String> {
    let Value::Object(o) = v else {
        return Err(format!("expected {{x, y, z}}, got {v}"));
    };
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "x" | "y" | "z")) {
        return Err(format!("a vector has no `{k}`"));
    }
    let part = |k: &str| {
        o.get(k)
            .ok_or_else(|| format!("a vector needs `{k}`"))
            .and_then(number)
    };
    Ok(GameVector {
        x: part("x")?,
        y: part("y")?,
        z: part("z")?,
    })
}

fn entity(v: &Value) -> std::result::Result<SceneRef, String> {
    match integer(v) {
        // Positive, so the conversion keeps the value.
        Ok(id) if id > 0 => Ok(SceneRef(id as u64)),
        _ => Err(format!("expected an entity id (a positive integer), got {v}")),
    }
}

fn integer(v: &Value) -> std::result::Result<i64, String> {
    if let Some(i) = v.as_i64() {
        return Ok(i);
    }
    match v.as_f64() {
        // In range and whole, so the conversion is exact.
        Some(f) if f.fract() == 0.0 && f.abs() <= SAFE_INTEGER => Ok(f as i64),
        _ => Err(format!("expected a whole number, got {v}")),
    }
}

/// The JSON of one value, as scene files write it.
pub fn value_to_json(v: &GameValue) -> Value {
    let vector = |g: &GameVector| json!({ "x": g.x, "y": g.y, "z": g.z });
    match v {
        GameValue::Number(n) => json!(n),
        GameValue::Integer(i) => json!(i),
        GameValue::Boolean(b) => json!(b),
        GameValue::Text(t) => json!(t),
        GameValue::Vector(g) => vector(g),
        GameValue::Entity(e) => e.map_or(Value::Null, |r| json!(r.0)),
        GameValue::Numbers(l) => json!(l),
        GameValue::Integers(l) => json!(l),
        GameValue::Booleans(l) => json!(l),
        GameValue::Texts(l) => json!(l),
        GameValue::Vectors(l) => Value::Array(l.iter().map(vector).collect()),
        GameValue::Entities(l) => Value::Array(l.iter().map(|r| json!(r.0)).collect()),
    }
}

/// The JSON of one stored component, every field written.
pub fn part_to_json(part: &GamePart) -> Value {
    Value::Object(
        part.fields
            .iter()
            .map(|f| (f.name.clone(), value_to_json(&f.value)))
            .collect(),
    )
}

/// The entity ids a part refers to.
pub fn part_refs(part: &GamePart, out: &mut Vec<u64>) {
    for f in &part.fields {
        match &f.value {
            GameValue::Entity(Some(r)) => out.push(r.0),
            GameValue::Entities(l) => out.extend(l.iter().map(|r| r.0)),
            _ => {}
        }
    }
}

/// The problems of one value as text, for a script's error.
pub fn problems_text(problems: &[Problem]) -> String {
    problems
        .iter()
        .map(|p| format!("{} ({})", p.message, p.fix))
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE_TEXT: &str = r#"{
  "version": 1,
  "components": {
    "Health": { "description": "Hit points.", "fields": {
      "hp": { "type": "integer", "default": 10 },
      "max": { "type": "integer", "default": 10 },
      "regen": { "type": "number" }
    } },
    "Pickup": { "fields": {
      "kind": { "type": "string", "default": "coin" },
      "value": { "type": "number", "default": 1 },
      "at": { "type": "vector" },
      "owner": { "type": "entity" },
      "chain": { "type": "entity[]" },
      "flags": { "type": "boolean[]", "default": [true] }
    } }
  }
}"#;

    fn types() -> GameTypes {
        GameTypes::parse(FILE_TEXT, |n| n == "Position").unwrap()
    }

    #[test]
    fn a_file_reads_and_fields_take_defaults() {
        let t = types();
        let h = t.get("Health").unwrap();
        let part = h.read(&json!({ "hp": 3 })).unwrap();
        assert_eq!(part_to_json(&part), json!({ "hp": 3, "max": 10, "regen": 0.0 }));
        let p = t
            .get("Pickup")
            .unwrap()
            .read(&json!({ "owner": 4, "chain": [5, 6] }))
            .unwrap();
        let mut refs = Vec::new();
        part_refs(&p, &mut refs);
        assert_eq!(refs, vec![5, 6, 4]); // fields by name: `chain`, then `owner`
        assert_eq!(part_to_json(&p)["flags"], json!([true]));
        assert_eq!(part_to_json(&p)["at"], json!({ "x": 0.0, "y": 0.0, "z": 0.0 }));
    }

    #[test]
    fn wrong_values_are_named() {
        let t = types();
        let problems = t
            .get("Health")
            .unwrap()
            .read(&json!({ "hp": 2.5, "mana": 1 }))
            .unwrap_err();
        let codes: Vec<&str> = problems.iter().map(|p| p.code).collect();
        assert_eq!(codes, vec![codes::SCENE_UNKNOWN_FIELD, codes::SCENE_FIELD_TYPE]);
        assert!(
            t.get("Pickup")
                .unwrap()
                .read(&json!({ "chain": [null] }))
                .is_err()
        );
        assert!(
            t.get("Pickup")
                .unwrap()
                .read(&json!({ "at": { "x": 1, "y": 2 } }))
                .is_err()
        );
        assert!(
            t.get("Pickup")
                .unwrap()
                .read(&json!({ "kind": "x".repeat(MAX_TEXT + 1) }))
                .is_err()
        );
    }

    #[test]
    fn bad_files_report_every_problem() {
        let text = r#"{ "version": 1, "components": {
            "Position": { "fields": {} },
            "health": { "fields": {} },
            "Ok": { "fields": { "a": { "type": "float" }, "b": { "type": "entity", "default": 3 }, "C": { "type": "number" } } }
        } }"#;
        let errs = GameTypes::parse(text, |n| n == "Position").unwrap_err();
        let mut codes: Vec<&str> = errs.0.iter().map(|d| d.code).collect();
        codes.sort_unstable();
        assert_eq!(
            codes,
            vec![
                codes::GAME_DEFAULT,
                codes::GAME_NAME,
                codes::GAME_NAME,
                codes::GAME_SHADOWS,
                codes::GAME_TYPE
            ]
        );
        assert!(errs.0.iter().all(|d| d.line.is_some()));
        assert_eq!(
            GameTypes::parse("{", |_| false).unwrap_err().0[0].code,
            codes::GAME_PARSE
        );
    }

    #[test]
    fn the_store_keeps_parts_sorted() {
        let t = types();
        let mut d = GameData::default();
        d.set(t.get("Pickup").unwrap().read(&json!({})).unwrap());
        d.set(t.get("Health").unwrap().read(&json!({})).unwrap());
        assert_eq!(d.parts[0].name, "Health");
        assert!(d.get("Pickup").is_some());
        assert!(d.remove("Health"));
        assert!(d.get("Health").is_none());
    }

    fn registry() -> crate::Registry {
        let mut r = crate::default_registry();
        let game = GameTypes::parse(FILE_TEXT, |n| r.get(n).is_some()).unwrap();
        r.set_game(game);
        r
    }

    const SCENE: &str = r#"{
  "entities": [
    { "id": 1, "components": { "Health": { "hp": 4 }, "Position": { "x": 0.0, "y": 0.0, "z": 0.0 } } },
    { "id": 2, "components": { "Pickup": { "owner": 1, "chain": [1, 2] } } },
    { "id": 3, "components": {} }
  ],
  "format": "marionette.scene",
  "resources": {},
  "version": 1
}"#;

    #[test]
    fn scenes_hold_declared_components_under_their_own_names() {
        let r = registry();
        let text = crate::scene::format_text(SCENE, &r).unwrap();
        assert!(
            text.contains("\"Health\": {\n          \"hp\": 4,\n          \"max\": 10,"),
            "{text}"
        );
        assert!(!text.contains(STORE));
        // Canonical text reads back to itself.
        assert_eq!(crate::scene::format_text(&text, &r).unwrap(), text);
        // The same entities in a world: one store each.
        let mut world = bevy_ecs::world::World::new();
        crate::scene::load(&text, None, &r, &mut world).unwrap();
        let mut q = world.query::<&GameData>();
        assert_eq!(q.iter(&world).count(), 2);
        // A capture (saves) gives the same scene as an extract.
        let captured = crate::scene::capture(&mut world, &r).into_scene(&r).to_text();
        assert_eq!(captured, text);
    }

    #[test]
    fn declared_components_are_checked_like_built_in_ones() {
        let r = registry();
        let bad = SCENE
            .replace("\"hp\": 4", "\"hp\": \"four\", \"armour\": 1")
            .replace("[1, 2]", "[1, 9]")
            .replace(
                "\"components\": {} }",
                "\"components\": { \"GameData\": { \"parts\": [] }, \"Helth\": {} } }",
            );
        let errs = crate::scene::format_text(&bad, &r).unwrap_err();
        let mut got: Vec<&str> = errs.0.iter().map(|d| d.code).collect();
        got.sort_unstable();
        assert_eq!(
            got,
            vec![
                codes::SCENE_DANGLING_REF,
                codes::SCENE_FIELD_TYPE,
                codes::SCENE_UNKNOWN_COMPONENT,
                codes::SCENE_UNKNOWN_COMPONENT,
                codes::SCENE_UNKNOWN_FIELD
            ]
        );
        let typo = errs
            .0
            .iter()
            .find(|d| d.component.as_deref() == Some("Helth"))
            .unwrap();
        assert_eq!(typo.fix.as_deref(), Some("did you mean `Health`?"));
        assert!(errs.0.iter().all(|d| d.line.is_some()), "{errs:?}");
        // Without the declarations the names are unknown.
        assert!(crate::scene::format_text(SCENE, &crate::default_registry()).is_err());
    }

    #[test]
    fn a_save_restores_declared_components() {
        let r = registry();
        let mut sim = crate::Sim::from_text(SCENE, None, r, 7).unwrap();
        assert!(sim.world.get_resource::<GameTypes>().is_some());
        sim.run(3);
        let hash = sim.state_hash();
        let snap = sim.save_state();
        sim.run(2);
        sim.restore(&snap).unwrap();
        assert_eq!(sim.state_hash(), hash);
        assert!(snap.scene.contains("\"Pickup\""));
    }

    #[test]
    fn a_scene_without_declared_components_hashes_as_before() {
        let text = r#"{ "entities": [ { "id": 1, "components": { "Position": { "x": 1.0, "y": 0.0, "z": 0.0 } } } ],
            "format": "marionette.scene", "resources": {}, "version": 1 }"#;
        let mut plain = crate::Sim::from_text(text, None, crate::default_registry(), 1).unwrap();
        let mut declared = crate::Sim::from_text(text, None, registry(), 1).unwrap();
        plain.run(5);
        declared.run(5);
        assert_eq!(plain.state_hash(), declared.state_hash());
    }
}

//! Player settings for agents and tests (decisions 0610, 0611): read and change a settings
//! file with the same keys, checks and writer a game's host uses. The game's own keys come from
//! the project's `marionette.json`.

use crate::{Agent, Op, op};
use engine_core::Errors;
use engine_settings::HostSettings;
use engine_settings::keys::{Key, Kind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op("settings_get", "Read a player settings file.", false, get),
        op("settings_set", "Change a player settings file.", true, set),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetInput {
    /// The settings file (`marionette.settings`), relative to the project root. Missing file or
    /// none given: the defaults.
    pub settings: Option<String>,
    /// Also describe these keys: type, default, range or choices (`*`: every key).
    #[serde(default)]
    pub keys: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetOutput {
    /// Every key's value (set or default), built-in and the game's.
    #[schemars(with = "Value")]
    pub values: Map<String, Value>,
    /// The asked keys' descriptions.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<Value>")]
    pub keys: Vec<Value>,
    /// What was wrong in the file (each bad value is replaced by its default).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

fn host(agent: &Agent, file: Option<&str>) -> Result<HostSettings, Errors> {
    let path = file.map(|f| agent.resolve(f)).transpose()?;
    Ok(HostSettings::for_project(path, agent.root()))
}

fn describe(k: &Key) -> Value {
    let mut d = json!({ "name": k.name, "default": k.default });
    match &k.kind {
        Kind::Bool => d["type"] = json!("bool"),
        Kind::Number { min, max } => {
            d["type"] = json!("number");
            d["min"] = json!(min);
            d["max"] = json!(max);
        }
        Kind::Choice(words) => {
            d["type"] = json!("choice");
            d["choices"] = json!(words);
        }
        Kind::Text => d["type"] = json!("text"),
        Kind::Size => d["type"] = json!("size"),
        Kind::Names => d["type"] = json!("names"),
    }
    d
}

fn get(agent: &mut Agent, input: GetInput) -> Result<GetOutput, Errors> {
    let host = host(agent, input.settings.as_deref())?;
    let s = &host.settings;
    let all = input.keys.iter().any(|k| k == "*");
    let keys = if all {
        s.keys().iter().map(describe).collect()
    } else {
        input
            .keys
            .iter()
            .map(|n| {
                s.key(n)
                    .map_or_else(|| json!({ "name": n, "unknown": true }), |k| describe(&k))
            })
            .collect()
    };
    Ok(GetOutput {
        values: s.values().iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        keys,
        problems: host.problems,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetInput {
    /// The settings file to change (made when missing), relative to the project root.
    pub settings: String,
    /// Keys and new values, e.g. `{"quality": "low", "volume.music": 0.5}`. All are checked
    /// before anything is written.
    #[schemars(with = "Value")]
    pub values: Map<String, Value>,
}

#[derive(Serialize, JsonSchema)]
pub struct SetOutput {
    pub settings: String,
    /// The changed keys' values as stored.
    #[schemars(with = "Value")]
    pub values: Map<String, Value>,
}

fn set(agent: &mut Agent, input: SetInput) -> Result<SetOutput, Errors> {
    let mut host = host(agent, Some(&input.settings))?;
    host.set_values(&input.values)?;
    let values = input
        .values
        .keys()
        .filter_map(|k| Some((k.clone(), host.settings.get(k)?)))
        .collect();
    Ok(SetOutput {
        settings: input.settings,
        values,
    })
}

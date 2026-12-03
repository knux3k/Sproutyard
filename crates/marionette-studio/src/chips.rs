//! Suggestion chips made from what is in the scene, never fixed examples: a scene with a
//! character named "hero" offers "Make Hero jump higher", one with a lamp offers "Brighter
//! Lamp". Pure function of the scene JSON so it is tested without a window.

use crate::diff::{sentence, words};
use serde_json::Value;

/// At most this many chips are shown.
pub const MAX_CHIPS: usize = 3;

/// Suggestions for `scene` (parsed scene file), most specific first.
pub fn suggest(scene: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let list = scene.get("entities").and_then(Value::as_array);
    let has_res = |ty: &str| scene.get("resources").and_then(|r| r.get(ty)).is_some();
    let named = |comp: &str| -> Option<String> {
        list?.iter().find_map(|e| {
            let has = e.get("components").and_then(|c| c.get(comp)).is_some();
            let name = e.get("name").and_then(Value::as_str).filter(|n| !n.is_empty())?;
            has.then(|| sentence(&words(name)))
        })
    };
    let any = |comp: &str| {
        list.is_some_and(|l| {
            l.iter()
                .any(|e| e.get("components").and_then(|c| c.get(comp)).is_some())
        })
    };

    if let Some(n) = named("CharacterController").or_else(|| named("PlanetCharacter")) {
        out.push(format!("Make {n} jump higher"));
    }
    if let Some(n) = named("PointLight").or_else(|| named("SpotLight")) {
        out.push(format!("Brighter {}", n.to_lowercase()));
    }
    if let Some(n) = named("ParticleEmitter") {
        out.push(format!("More {}", n.to_lowercase()));
    }
    if any("RigidBody") && out.len() < MAX_CHIPS {
        out.push("Lower the gravity".into());
    }
    if any("DirectionalLight") && out.len() < MAX_CHIPS {
        out.push(if has_res("Fog") { "Thicker fog" } else { "Add fog" }.into());
    }
    if any("Camera") && out.len() < MAX_CHIPS {
        out.push("Move the camera closer".into());
    }
    if list.is_none_or(|l| l.is_empty()) {
        out.push("Add a ground and a light".into());
    }
    out.truncate(MAX_CHIPS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn chips_name_the_things_in_the_scene() {
        let s = json!({ "entities": [
            { "id": 1, "name": "hero", "components": { "CharacterController": {} } },
            { "id": 2, "name": "beacon", "components": { "PointLight": {} } },
            { "id": 3, "components": { "DirectionalLight": {} } }
        ], "resources": {} });
        assert_eq!(
            suggest(&s),
            vec!["Make Hero jump higher", "Brighter beacon", "Add fog"]
        );
    }

    #[test]
    fn an_empty_scene_asks_for_a_start() {
        assert_eq!(
            suggest(&json!({ "entities": [] })),
            vec!["Add a ground and a light"]
        );
    }
}

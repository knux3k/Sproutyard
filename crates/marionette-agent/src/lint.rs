//! Cross-component checks that return warnings, not errors: the scene is valid and runs, but
//! something in it will probably not do what its author meant. `scene_validate` and
//! `project_validate` report them next to the errors; a warning never fails validation.
//!
//! Each check reads the parsed scene (`marionette_core::scene::Scene`, owned by the caller;
//! nothing here keeps a reference) and returns zero or more `Diagnostic`s whose code starts
//! with the area of the problem. Add a check as one function and one line in `lint`.

use marionette_core::{Diagnostic, scene::Scene};

/// All warnings for a scene, in entity order.
pub fn lint(scene: &Scene) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    character_cuboid(scene, &mut out);
    out
}

/// A `CharacterController` on a sharp `Cuboid` collider drags on flat ground: the controller
/// keeps hitting the ground face with a box edge (gap G14).
fn character_cuboid(scene: &Scene, out: &mut Vec<Diagnostic>) {
    for (index, entity) in scene.entities.iter().enumerate() {
        let c = &entity.components;
        if !c.contains_key("CharacterController") {
            continue;
        }
        let is_cuboid = c
            .get("Collider")
            .and_then(|v| v.get("shape"))
            .is_some_and(|shape| shape.get("Cuboid").is_some());
        if !is_cuboid {
            continue;
        }
        let mut d = Diagnostic::warning(
            "physics.character_cuboid",
            "a character with a sharp Cuboid collider drags on flat ground",
        )
        .fix("use RoundCuboid (same half_extents, plus a border) or Capsule")
        .pointer(format!("/entities/{index}/components/Collider/shape"));
        d.entity = Some(entity.id);
        d.component = Some("Collider".into());
        out.push(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use marionette_core::scene;

    fn scene_with(shape: serde_json::Value, controller: bool) -> Scene {
        let mut components = serde_json::json!({
            "Collider": { "shape": shape, "friction": 0.7, "restitution": 0, "density": 1, "sensor": false }
        });
        if controller {
            components["CharacterController"] = serde_json::json!({});
        }
        let text = serde_json::json!({
            "format": "marionette.scene", "version": 1,
            "entities": [{ "id": 4, "components": components }]
        })
        .to_string();
        scene::parse(&text).expect("test scene parses")
    }

    #[test]
    fn a_character_on_a_sharp_box_is_warned() {
        let cuboid = serde_json::json!({ "Cuboid": { "half_extents": { "x": 1, "y": 1, "z": 1 } } });
        let w = lint(&scene_with(cuboid, true));
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].code, "physics.character_cuboid");
        assert_eq!(w[0].severity, marionette_core::Severity::Warning);
        assert_eq!(w[0].entity, Some(4));
        assert!(w[0].fix.as_deref().unwrap_or("").contains("RoundCuboid"));
    }

    #[test]
    fn rounded_shapes_and_boxes_without_a_character_are_quiet() {
        let round = serde_json::json!({ "RoundCuboid": { "half_extents": { "x": 1, "y": 1, "z": 1 }, "border": 0.1 } });
        let capsule = serde_json::json!({ "Capsule": { "half_height": 0.5, "radius": 0.3 } });
        let cuboid = serde_json::json!({ "Cuboid": { "half_extents": { "x": 1, "y": 1, "z": 1 } } });
        assert!(lint(&scene_with(round, true)).is_empty());
        assert!(lint(&scene_with(capsule, true)).is_empty());
        assert!(lint(&scene_with(cuboid, false)).is_empty());
    }
}

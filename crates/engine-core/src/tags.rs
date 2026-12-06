//! Tags (decision 0344): free-form labels on an entity, for "all enemies" or "everything a
//! door opens", without a marker component per label.
//!
//! [`Tags`] holds a list of strings. Its value rule (run on every value read from JSON: scene
//! files, operations, scripts) keeps the list sorted and without repeats and refuses an empty
//! string, so two entities with the same labels always hash the same. A scene without `Tags`
//! computes exactly what it did before: no system reads it.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// Labels on an entity, e.g. `["enemy", "flying"]`. Kept sorted and without repeats (the
/// engine sorts a list it is given); an empty string is refused. Scripts find tagged
/// entities with `engine.tagged(tag)` and test one with `entity.hasTag(tag)`; operations
/// filter with `observe_query`'s `tag`. Use a component instead when the label carries data.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq, Default)]
pub struct Tags {
    pub tags: Vec<String>,
}

impl Tags {
    /// True when the entity has `tag`. A binary search: the list is sorted.
    pub fn has(&self, tag: &str) -> bool {
        self.tags.binary_search_by(|t| t.as_str().cmp(tag)).is_ok()
    }
}

/// The value rule for `Tags` (see [`crate::registry::CheckFn`]): sorts, drops repeats and
/// refuses an empty string.
pub fn check(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(tags) = value.downcast_mut::<Tags>() else {
        return Err("a value of another type was given for `Tags`".to_string());
    };
    if tags.tags.iter().any(String::is_empty) {
        return Err("a tag is an empty string; give every tag at least one character".to_string());
    }
    tags.tags.sort_unstable();
    tags.tags.dedup();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tags_are_sorted_without_repeats_and_never_empty() {
        let r = crate::default_registry();
        let entry = r.get("Tags").unwrap();
        let v = r.from_json(entry, &json!({ "tags": ["b", "a", "b"] })).unwrap();
        let t = v.downcast_ref::<Tags>().unwrap();
        assert_eq!(t.tags, ["a", "b"]);
        assert!(t.has("a") && t.has("b") && !t.has("c"));
        let err = r.from_json(entry, &json!({ "tags": ["a", ""] })).unwrap_err();
        assert!(err.contains("empty string"), "{err}");
    }
}

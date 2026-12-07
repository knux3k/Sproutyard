//! The experimental list of the compatibility promise (`docs/ai/COMPATIBILITY.md`, decision
//! 0695). Everything else in the surface file (`docs/ai/reference/surface.txt`) is stable:
//! renaming or removing it needs a row in `docs/ai/MIGRATIONS.md`.
//!
//! Keys are surface-file keys, `<kind> <name>`, as `sproutyard docs` writes them. A key covers
//! itself and every entry below it (`op port_scan` covers `op port_scan in.root`).

/// Items whose shape may change in any release without a migration. Kept sorted.
pub const EXPERIMENTAL: &[&str] = &[
    "op perf_compare",
    "op perf_realistic_scene",
    "op port_convert",
    "op port_map",
    "op port_scaffold",
    "op port_scan",
    "op port_serde",
];

/// True when `row` is `key` or a prefix of it that ends at a `.` or a space, so a row for
/// `component Foo` covers `component Foo.bar` but not `component FooBar`.
pub fn covers(row: &str, key: &str) -> bool {
    match key.strip_prefix(row) {
        Some(rest) => rest.is_empty() || rest.starts_with('.') || rest.starts_with(' '),
        None => false,
    }
}

/// True when an entry of `list` covers `key`.
pub fn listed(list: &[&str], key: &str) -> bool {
    list.iter().any(|row| covers(row, key))
}

/// True when `key` is experimental.
pub fn is_experimental(key: &str) -> bool {
    listed(EXPERIMENTAL, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_covers_its_children_only() {
        assert!(covers("component Foo", "component Foo"));
        assert!(covers("component Foo", "component Foo.bar"));
        assert!(covers("op foo", "op foo in.x"));
        assert!(!covers("component Foo", "component FooBar"));
        assert!(!covers("op foo in.x", "op foo"));
    }

    #[test]
    fn the_schema_marks_listed_types() {
        let registry = crate::default_registry();
        let doc = crate::schema::schema_with(&registry, &["component Transform"]);
        assert_eq!(doc["$defs"]["Transform"]["x-sproutyard-experimental"], true);
        assert!(doc["$defs"]["Camera"].get("x-sproutyard-experimental").is_none());
    }

    #[test]
    fn the_list_is_sorted() {
        let mut sorted = EXPERIMENTAL.to_vec();
        sorted.sort_unstable();
        assert_eq!(sorted, EXPERIMENTAL);
    }
}

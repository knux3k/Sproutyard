//! The supported Rust surface (decision 0698): the names `engine-sdk` exports are the names
//! the surface file promises, each kind is right, and the example game builds on them alone.

use std::collections::BTreeSet;

#[test]
fn the_exports_are_the_names_the_surface_file_lists() {
    assert_eq!(
        engine_sdk::SURFACE,
        engine_agent::docs::RUST_SURFACE,
        "engine-sdk's `supported!` list and `engine_agent::docs::RUST_SURFACE` must match"
    );
    let names: BTreeSet<&str> = engine_sdk::SURFACE.iter().map(|(n, _)| *n).collect();
    assert_eq!(names.len(), engine_sdk::SURFACE.len(), "a name is listed twice");
    // The committed file carries a line for each (`sproutyard docs --check` keeps it current).
    let file = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/ai/reference/surface.txt"
    ))
    .unwrap_or_default();
    for (name, kind) in engine_sdk::SURFACE {
        let line = format!("rust engine_sdk::{name}: {kind}\n");
        assert!(file.contains(&line), "surface.txt lacks `{}`", line.trim_end());
    }
}

#[test]
fn the_kinds_are_the_ones_rust_has() {
    for (name, kind) in engine_sdk::SURFACE {
        assert!(
            ["struct", "enum", "trait", "fn", "const", "module", "type"].contains(kind),
            "{name}: {kind}"
        );
    }
}

# 0365: A game declares its own components in `components.json`

Date: 2026-12-10. Status: accepted. Roadmap package SCR-5. Focuses 1 (modularity, custom
code without Rust), 2 (limited context), 3 (performance).

## Context

A script game kept all its data in `self.state`, one JSON text per entity: nothing checked
it, `observe_query` could not filter on it, and a script could not ask for every entity
with health. Games with Rust modules have real components (decision 0062). Script games
need the same, while the core stays free of game types and a scene without them hashes as
before.

## Options

1. One registered component per declared type, made at run time. `bevy_reflect` types are
   Rust types; a dynamic type would need unsafe or a second reflection system.
2. One built-in component holding every declared component of an entity, shown in scene
   files under each component's own name.
3. Keep data in `self.state` and add a schema for it. Still one blob, no queries.

## Decision

Option 2.

- **File**: `components.json` beside the game's `marionette.json` (found from the scene's
  folder upwards, at most eight folders): `{"version": 1, "components": {"Health":
  {"description", "fields": {"hp": {"type": "integer", "default": 10, "description"}}}}}`.
  Types: `number` (f64, what a script holds), `integer` (i64, a whole JSON number up to
  2^53), `boolean`, `string` (at most 1,024 bytes), `vector` (`{x, y, z}`, f64), `entity`
  (an id or null), and a list of each (`number[]`, at most 256 items). At most 64
  components of 32 fields. Names: upper-case first, letters and digits; fields lower-case
  first. Codes `components.parse`, `.shape`, `.name`, `.shadows` (an engine type's name or
  `GameData`), `.type`, `.default` (an entity default is refused: ids differ per scene),
  every problem at once with line and column, the file named.
- **Storage**: `engine_core::game_data::GameData`, a registered component holding a list of
  parts sorted by name, each a list of fields sorted by name: plain flat data (C: an array
  of `{name, tagged union}` records), found by binary search. Entity references are
  `SceneRef`, so copies (prefabs, `engine.clone`) move them like any other reference.
- **Scenes**: each declared component is written under its own name; a field left out takes
  its default, and the canonical form writes every field. Problems use the built-in codes
  (`scene.unknown_field`, `scene.field_type`, `scene.dangling_ref`); a typo gets "did you
  mean". `GameData` itself is refused in a file. Extraction and the save capture write the
  parts back by name, so the state hash, saves and `observe_*` see `Health`, never
  `GameData`.
- **Where the declarations live**: `Registry::set_game` (shared `Arc`, no copy), read by
  `Sim::with_modules` from the scene's folder, and a world resource for script hosts, never
  registered, so not in scene text. A scene whose game declares nothing gets no store and
  no resource: its hash is unchanged (unit test
  `a_scene_without_declared_components_hashes_as_before`, and every pinned hash).

Focuses: modularity (a game adds data types with no Rust and no engine change), context (one
small file; errors name it), performance (one store per entity; the core pays nothing when
a game declares none). Hot code: one call in `Sim::with_modules`, the rest in
`game_data.rs`.

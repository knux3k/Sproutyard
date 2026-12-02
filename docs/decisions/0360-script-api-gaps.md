# 0360: Script API gaps (resources, spawn state, patch, read-only state, shape queries)

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context).

## Context

Scripts could read resources but not write them, spawn with starting state, change one field
of a component, read another entity's state or run shape queries (gaps G2, G3, G12).

## Decision

- `engine.setResource(name, value)` checks the value with the registry, the code behind the
  `resource_set` operation, and writes the live resource, so later reads in the tick see it.
- Starting state for `engine.spawn` and `engine.clone` is kept in a new component,
  `ScriptInit`, read by the first turn as `self.state` and removed after it. `ScriptState`
  cannot carry it: its absence is how the engine knows `start` has not run.
- `entity.patch` merges plain objects in the prelude and then calls `set`, so validation is
  `set`'s. A missing component throws `script.no_component`.
- Another entity's `state` is a read-only Proxy over a private parsed copy (not a frozen
  object, since a frozen target would force the proxy to return unwrapped children). Writes
  throw `script.read_only_state`.
- Queries: core defines `OverlapQuery`, `ShapeCastQuery` and `RayAllQuery` beside `RayCaster`,
  with plain shape and filter types; physics registers them. Scripts see scene entities
  only: game bodies belong to Rust modules.
- `setResource` can replace any registered resource, as `resource_set` can. A script that
  replaces engine-owned ones (`SimClock`) can break its own run; no list of protected
  resources was added.

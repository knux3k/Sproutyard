# 0557: The porting tables follow the reference docs

Date: 2026-12-02. Status: accepted. Focuses 2 (limited context), 1 (modularity).

## Context

The Unity and Unreal tables told agents that features were missing which have since landed:
skeletal animation, particles, joints, collision layers, point and spot lights, forces,
scene change, save data, ray casts in scripts, mouse look and cursor lock. An agent
porting a game was told to work around things that exist, and nothing noticed the drift.

## Options

1. Fix the entries once. The tables drift again at the next feature.
2. Fix the entries and add tests that compare the tables with `docs/ai/reference/`.
3. Generate the tables from the reference docs. The tables hold judgement (what a Unity
   call becomes), which a generator cannot write.

## Decision

Option 2. Every `gap` and `rewrite` entry was checked against the reference docs. Where the
feature exists the status and target say so. Where only part exists (a resource that a
script cannot yet write, navigation on round worlds only) the entry is a `rewrite` and the
note names the package that finishes it. A real gap names the roadmap package that closes
it, or says "Not planned" for editor-only things.

Two tests in `crates/marionette-port/tests/table_names.rs` keep it true:

- A component, resource, `engine` call, entity method or operation named in a `marionette`
  field must be listed in `components.md`, `marionette.d.ts` or `operations.md`. A short
  list in the test holds words that are not engine names (Rust types, enum variants).
- A `gap` note must name a package that is a heading in `docs/ai/roadmap/` or say
  "Not planned".

## Consequences

When a roadmap package lands, the person doing it flips its gap entries; the package id in
the note says which. A name removed from the engine fails the first test.

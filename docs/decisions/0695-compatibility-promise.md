# 0695: The compatibility promise and the surface file

Date: 2026-12-02. Status: accepted. Package DOC-1. Focuses 1 (modularity), 2 (limited
context).

## Context

Thirty roadmap packages are about to change the engine in parallel. A game in another
repository pins an engine commit and builds on its scene format, component fields,
operations, CLI flags, script calls and error codes. Before this, `CHANGELOG.md` said a 0.x
version may break things if it says how, scenes refused any version but 1, and RULES.md
rule 11 kept error codes stable, but nothing checked any of it by machine.

## Options

1. A written rule only. Cheap, and each package would still judge alone what a break is.
2. A surface file compared with the previous engine version from git in CI. Exact, but a
   pull request job has a shallow checkout and a local run may have no remote.
3. A generated surface file that the docs command compares with the committed one before
   it overwrites it, plus a migrations table that allows a listed break.

## Decision

Option 3. `docs/ai/COMPATIBILITY.md` states what is promised and to whom, what an
experimental item is, and what is promised about hashes. `marionette docs` writes
`docs/ai/reference/surface.txt`: one sorted line per promised name with its shape (formats,
component and resource fields, operation inputs and outputs, CLI subcommands and flags,
script and job declarations, error codes). Before writing it, the command compares it with
the committed copy; an entry that is gone, changed shape, became required, or a new
required input of an existing item, is refused with `docs.surface_break` unless a row of
`docs/ai/MIGRATIONS.md` covers it. `marionette docs --check` fails the same way. A test
plants a rename and checks the refusal and the release by a migration row; another checks
that every migration row's name appears in `CHANGELOG.md`.

Experimental items are one flat list, `marionette_core::compat::EXPERIMENTAL`, in surface
keys. The schema marks listed components and resources with
`"x-marionette-experimental": true`; the reference pages print an "Experimental" line;
the surface file marks the lines and the check skips them. The first list holds the
porting tools and the two benchmark-comparison operations: reports for an agent that no
game runs, and that the asset and tools packages will reshape. Everything else that exists
today is stable, because a large game port already builds on most of it.

Error codes are read from the sources (constants in `pub mod codes` blocks and literal
first arguments of `Diagnostic::error`), because codes have no registry at run time. Codes
built at run time are not found; none exist today (the code argument is `&'static str`).

Not in the surface: the Rust API of the crates (DOC-3 decides what is public), message
text, and the shape of nested objects behind a `$ref` (the line shows the type name).

## Consequences

- Adding stays free: run `marionette docs` and commit the new lines.
- The check trusts the committed surface file. Editing it by hand defeats it; the file says
  it is generated, and review is the guard.
- DOC-2 builds the loader-side migration steps and `engine_changes` on the same table.
- Focus 2: the surface file is about 1,800 lines and is searched, never read whole; the
  promise page is about 6 KB and read only before a change of shape.
- Focus 1: a game's own operations and components appear in its own build's surface;
  games can run the same check on their own surface.

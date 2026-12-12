# 0701: Docs that stay small and true

Date: 2026-12-12

Status: accepted (package DOC-6)

## Decision

1. The first plan, WORKSTREAMS.md, leaves `docs/ai/` for `docs/history/WORKSTREAMS.md`,
   frozen, with one line saying so. START-HERE.md no longer lists it (the game starter
   page, which nothing linked, takes its row); ROADMAP.md names the history path. Records
   under `docs/decisions/` keep the old path: they are history, and the path test reads
   only `docs/ai/` and the roadmap pages. Its open follow-ups were checked against the
   roadmap pages; those that no package covers are listed under "Not done yet" for the plan
   refresh, not turned into packages here.
2. The components reference has a "Cargo features" table near its top: one row per crate
   that has a type in the registry (a type's crate is the first segment of its Rust type),
   naming the cargo feature of `engine-agent` that builds it in and whether that feature is
   on by default, or that the crate is always built in. The generator reads it from
   `engine-agent`'s own `Cargo.toml`: the first feature that lists the crate as `dep:`, or
   a plain dependency for always built in. The type entries keep their old "Rust type"
   line unchanged. A repository test fails when an engine type's crate has no row, or a row
   names a crate with no type.
3. The decisions index stays written by hand. A new test checks that every number it lists
   has a record. Roadmap records stay out of it, as before: their title lines are their
   index.
4. Three new tests: every page under `docs/ai` (all folders) is at most two markdown links
   from START-HERE.md; relative links in the pages for people (`README.md`,
   `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`, the pages directly under `docs/`)
   point to files that exist; every gap row in FOCUSES.md names what closes it.
5. The open-gap table of PROOF-SCENES.md is marked up to date; the line that maps gaps to
   packages stays.

## Why

- History in the read path costs tokens and misleads: an agent that finds the old plan
  in `docs/ai/` may take its "next" lists as current. Moving it, rather than deleting it,
  keeps the record a link away for a person; git keeps the rest.
- The components reference is generated from the CLI's build, which turns on every
  module, so a type of a module that is off by default in `engine-agent` (terrain, scatter,
  fluid, weather; world UI was the example when the package was written and is on by
  default since decision 0524) was listed with nothing saying a game must turn it on. The
  registry does not know features, so the generator reads them from the manifest. A
  hand-written table beside the generator was tried first and failed on the first crate
  that landed after it (`engine-timeline`); the manifest is already updated with every crate.
- Once per crate, not on every type line: a note on every type line made the page every
  in-flight pull request that adds a type generates differ from the page on main, so each
  would conflict with it and turn the generated-docs test red after this landed. The
  table changes only when a crate is added, and costs one row per crate instead of a
  clause per type.
- Generating DECISIONS.md was rejected for now: its status column ("accepted, proofs and
  cost done") is written only there, not in the records, so a generated file would lose it
  or every record would need a new line; and it is a shared file that many open pull
  requests edit, so rewriting it whole would collide with all of them. The row test keeps
  the hand-written index from naming records that do not exist.
- Reachability counts only markdown links `](path)`, relative, with fragments dropped:
  backticked paths are not links a reader can follow. Hop one is a page START-HERE.md
  links; hop two a page that page links. The pages under `docs/ai/reference/` and
  `docs/ai/proofs/` are reached through START-HERE.md and PROOFS.md.
- A FOCUSES.md row passes when it names a roadmap package (any heading ID in the roadmap
  pages, owner sessions included); a row closed before the roadmap may name its decision
  instead. A row not done, or with a part still "open", must name a package.

Focuses: tokens (2) gain: the history page leaves the read path and START-HERE.md and
FOCUSES.md shrink (always-read set 20,666 to 20,564 bytes); the components reference grows
by one table row per crate (about 1,200 bytes), where a clause on every type line would
have cost about 9,100. Modularity (1) gains: a game sees which feature each type's crate
needs. Performance (3) and graphics (4): no change; no engine code path changes.

## Rejected

- Deleting WORKSTREAMS.md outright: the package asks for the history to be kept.
- The cargo feature on each type's Rust type line (the first version of this package):
  every pull request that adds a type would conflict with the generated page, and the page
  grows by a clause per type.
- Counting backticked paths as links for reachability: they are not followable.

## Not done yet

- Follow-ups from the first plan that no roadmap package names (for the plan refresh):
  job TypeScript speed work (an unchecked option per schedule step, loop versioning to drop
  index checks, SIMD for simple loops, zero-copy arrays in shared WebAssembly memory) and a
  low-poly sphere for `JobDraw`; OBJ to glTF conversion in the importer; persistent instance
  buffers and a leaner extract (decisions 0300 to 0304 may have overtaken these; not
  checked).
- Two proof-game gaps stay open with no package: G5 (`screenshot` takes no `--input`) and
  G8 (colors are linear).
- DECISIONS.md has no rows for 0739 and 0741 (work outside the roadmap); the row test does
  not check that direction, because a package may not edit that file.

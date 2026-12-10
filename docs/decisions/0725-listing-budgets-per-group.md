# 0725: Listing budgets per group, in a file each

Status: accepted

## Problem

The MCP tool listing was pinned by one number per preset (`all`, `all lean`, `core`, `core
lean`) in `crates/engine-agent/tests/output_budget.rs`, and `resources/list` by one number in
`mcp_client.rs` (decisions 0657, 0668). Nearly every roadmap package adds tools, so nearly
every package raised the same numbers and wrote a sentence in the same comment. With about
eight packages open at once, each merge put every other open pull request into conflict on
those lines: it had to merge main, measure again and wait for CI again (one package did this
six times in an afternoon). The guard itself worked; its shape made parallel work collide.

## Options

- Keep one number with more headroom: fewer edits, but the guard stops guarding, and the
  edits that remain still collide.
- Derive the limit from the build (operation count times an average): nothing to edit, and
  nothing reviewed either.
- One budget per group of tools (the name up to the first `_`), each in its own file.

## Decision

- `crates/engine-agent/tests/budgets/tools/<group>.txt` pins the listing bytes of the tools in
  that group, one `<preset> <bytes>` line per preset they are listed in (`all`, `all_lean`,
  `core`, `core_lean`). `tests/budgets/resources/<skill>.txt` pins one skill's entry and its
  pages in `resources/list` (`resources <bytes>`); the scene schema is `scene-schema.txt`.
- A budget is the measured size rounded up to the next 500 bytes. A raise sets the new rounded
  size and adds a `#` line in that file saying what grew and why; it needs no decision record.
  `SPROUTYARD_BLESS=1` writes the rounded sizes of the groups that are over or new, and never
  lowers one. Measure with `cargo test -p engine-agent -p engine-cli --all-features --test
  output_budget`, so a group of an optional module is measured with it. A group whose feature
  is off in a build is not checked there.
- The default listing keeps whole ceilings, because every client that does not choose reads
  it on every request: `core` 125,000 and `core lean` 70,000 bytes (118,754 and 65,655 on
  main 8444ca6). `resources/list` keeps 16,000 (12,296 bytes of entries). Raising a ceiling needs a decision
  record. The `all` presets have no whole number: a client that asks for everything gets
  everything, and each group's growth is reviewed in its own file.
- The single-tool (10,750) and description (700) limits stay as they were.
- `docs/ai/ROADMAP.md` "Shared files" says a package edits only its own groups' files.

## Consequences

Two packages collide on a budget only when both grow the same group, which is rare. The core
listing is still guarded as a whole. The history of the old numbers (decisions 0657 to 0679
and the package decisions that raised them) stays in git and in those records.

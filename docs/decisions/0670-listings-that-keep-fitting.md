# 0670: Listings that keep fitting as the engine grows

Date: 2026-12-06. Status: accepted. Package AI-11. Focus 2 (context and token use) first,
modularity second.

## Context

Decision 0657 bounded every read answer at 2 KB, but four answers list everything of a kind
and grow with the engine: `project_schema` (every component and resource name; 2,232 bytes
on main, exempt at 3 KB after three raises), `marionette ops --brief` (one line per
operation; it had about 200 bytes left under its tenth of the full listing), `kit_list`
(every kit) and the genre choices of `game_interview` (every template). A limit raised each
time a module lands is no limit.

## Decision

1. **A listing is a summary, then pages.** The summary counts per group: a type's group is
   the crate that registers it without `marionette_` (`physics`, a game's own crate name),
   an operation's is its prefix before the first `_`. Groups grow with modules, not with
   types, and the summary is held under 1 KB. Pages use the engine's one paging function
   (`crate::page`, decision 0657) and its names: `offset`, `limit`, `next_offset`.
2. **`project_schema`** answers the summary (`groups`), `total` and the first page of names
   (about 1.4 KB) with `{}`; `group` lists one group, `offset` pages on. `types` answers the
   asked types' schemas with only those names; `full` is unchanged. Its exemption is gone.
3. **`marionette ops --brief`** alone prints operations per group (615 bytes); with
   `--tools` it prints one line per selected operation, a page at a time (`--offset`).
   `--tools all` pages through everything.
4. **`kit_list`** pages its rows and says `total`.
5. **The genre choices** keep what each template means for the first 800 bytes and name
   the rest only. Every template stays a valid answer; today's two fit, so the interview,
   the made games and the starter digest are unchanged.
6. **A test lists twice today's of each kind.** Operations: `output_budget.rs` builds an
   engine with a twin of every operation (`EngineBuilder::op`) and pages every group and
   `all` under 2 KB. Types and kits cannot be registered twice without new Rust types, so
   the unit tests in `listing.rs` and `kits.rs` run the same paging code over twice
   today's rows (and kits over twenty times). The starter test does it for templates.
7. **The `core` MCP listing limit moves from 110,000 to 111,000 bytes.** Main stood at
   109,978, and the paging inputs and outputs add 400 bytes to `project_schema`'s tool
   entry after trimming its text. This is the one raise this package makes.

## Compatibility

Only additions to the surface file. Two defaults answer less than before, as in decision
0657 point 4: `project_schema` `{}` gives a page of names, not all (`next_offset` says
there are more, and `types` still takes any name), and `ops --brief` without `--tools` gives
the group counts. A caller that collected every type name from one call now pages; the
skills test was the one such caller in this repository.

## Focuses

Context: the answers an agent reads first stay the same size as types, operations, kits and
templates are added. Modularity: a game's module shows as its own group, and the listing
code is one helper file over the existing paging function. Performance: a page serializes
only the rows it measures. Graphics: none.

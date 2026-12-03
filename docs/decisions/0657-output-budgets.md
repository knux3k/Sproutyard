# 0657: Output budgets, discovery and a call record

Date: 2026-12-03. Status: accepted. Package AI-2. Focus 2 (context and token use) first,
modularity second.

## Decision

1. **Every read operation answers in at most 2 KB by default**, on the showcase scene and
   on a 10,000-entity scene. `crates/marionette-agent/tests/output_budget.rs` calls every
   operation that is not mutating (73 today) and fails over 2,048 bytes, errors included. An
   operation with no special input is called with the scene (or a live session) when its
   input has one, so a new operation is covered the day it is added. The test has an
   exemption list (none today) naming the bytes allowed and why.
2. **A list page without a `limit` ends at 1,400 bytes of items** (or 50 items). A caller
   that names a `limit` gets exactly that many, up to 500. This is one function
   (`page`), so `observe_tree`, `observe_query`, `port_map`, `scene_find`, logs and every
   other list follow it. Output shapes keep their fields; `next_offset` or `next` says a
   page was cut.
3. **Answers that carry diagnostics are capped at the outermost call.** More than about 2 KB
   of diagnostics is cut to the first ones that fit (each `message` and `fix` at 300
   characters) plus one warning `agent.errors_truncated` that counts the rest. A scene with
   2,000 unknown components answered 2.8 MB before; it answers 1.3 KB now. Calls inside
   `batch_run` are not cut: the batch's own answer is.
4. **Two answers shrank by default**: `synth_patches` lists preset names and the default
   patch, and returns presets in full only with `preset` or `all` (3.9 KB before);
   `skills_list` pages (5.8 KB before) and takes `query`. Both are optional inputs on the
   same operations, so no game or script that passed no input breaks beyond getting a page.
5. **Discovery without the full list.** Group `ops` (in `core`): `ops_find` (words to names
   with one line each; `name` for one operation's description and input schema),
   `ops_call` (any operation by name, listed or not) and `ops_stats`. `ops_call` is marked
   mutating, because it can run any operation; a read-only server hides it, but still
   serves `ops_find` and every listed read operation.
6. **`core` is the default MCP listing.** `marionette mcp` with no `--tools` lists the 53
   core tools (102 KB, 58 KB with `--lean`) instead of 141 (337 KB). A client that calls an
   unlisted operation is refused with a fix that names `ops_call`; `--tools all` restores the
   old listing. `marionette ops` still lists every operation. This is a behaviour change of
   the CLI, recorded here as the package asks.
7. **A bounded call record per server**, read with `ops_stats`: calls, failures by error
   code and bytes per operation, biggest first. On only in `marionette mcp` (the one-shot CLI
   has nothing to record; the benchmark's file log, decision 0656, covers it). Its size is
   bounded by the operation table plus 16 codes per operation, never by the number of
   calls; a name outside the table counts under `(unknown)`. A call through `ops_call` is
   recorded (and written to the benchmark log) under the operation that ran.
8. **The listing is pinned** in the same test: bytes per preset (all 360 KB, all lean 185
   KB, core 110 KB, core lean 63 KB), 700 bytes per description, 10.5 KB per tool. Raising
   one needs a decision record.

## Focuses

Context: this is the package. An answer, an error and the listing each have a number a test
holds. Modularity: one `page` function and one error cap instead of per-operation limits. Performance: the page cap serializes at most the
items it returns; the error cap and call record cost one serialization of a result, the
record only in `marionette mcp`. Graphics: none.

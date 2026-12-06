# 0664: The starter's output is pinned by one digest, and its flow cost by ceilings

Date: 2026-12-06. Status: accepted (AI-6). Focuses 2 (limited context), 1 (modularity).

## Decision

- `templates_make_the_same_games_as_before` (`crates/marionette-cli/tests/starter.rs`) makes
  six games (maze 2D and 3D, platformer; easy to hard, small to large, from prompts and from
  answers) and folds into one FNV-1a digest: every file `game_make` lists except
  `marionette.json`, the autoplay result, and the `game_interview` and `game_brief` answers.
  The handoff files and skills are left out: other features own them. Digest
  `5eeb4f0b0702c74c`, pinned on main before the templates moved and unchanged after.
- `the_make_flow_costs_three_calls_and_few_bytes` records what an agent spends to make a
  game from an idea: three calls (`game_interview`, `game_brief`, `game_make`). Measured on
  a cloud Linux container, debug build: maze 381 bytes sent and 5,830 read (interview 3,702,
  brief 1,102, make 1,026), 14 questions; platformer 360 sent and 5,569 read (3,052, 1,364,
  1,153), 11 questions. The test fails above 460 bytes sent or 7,000 read for either. The
  three operations' lines in `marionette ops --brief` are 566 bytes; their full schemas
  22.6 KB.

## Why

- "The same games as before" needs a check that sees all of a game, not one hash per test
  file: a digest over the whole output catches a changed map, script, scene or pinned hash
  at once, in about 25 seconds.
- Cost in bytes is what a template adds to every agent's context; a ceiling makes a dearer
  template say so in its pull request.

## Consequences

- A change to what the starter makes moves the digest and must say so, with the reason, in
  its decision, as a changed pinned hash does (RULES.md rule 10).
- Most of the bytes read are the interview's questions (about 260 bytes each).

## Rejected

- Committing the six games as golden files: a large diff on every template change, for a
  check one digest gives.

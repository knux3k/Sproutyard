# 0641: Listing room for playtest_run

Date: 2026-12-09. Status: accepted. Focus 2 (limited context).

## Context

The full tool listing has pinned limits (decision 0657); raising one needs a record.
`playtest_run` lists about 6.3 KB: an input schema of 3.5 KB (the goal file: rules, actions,
players) and an answer schema of 3 KB (per-player counts and places).

## Decision

- Its field notes were cut to the few that a schema alone cannot say (the bot's
  `self.state.press`); the goal file is explained in the test skill's page `playtests.md`.
- All goes from 407,000 to 413,000 and all lean from 212,500 to 214,000 (412,263 and 213,491
  with it on main 1fc0b20, `--all-features`). The core preset is unchanged: the operation's
  group is `playtest`, not `test` (decision 0639).

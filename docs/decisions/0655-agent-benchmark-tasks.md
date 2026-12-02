# 0655: Agent benchmark tasks and checks

Date: 2026-12-02. Status: accepted. Package AI-1. Focuses 2 (context and token use) first,
modularity second.

## Context

STATUS.md says what is built; nothing said whether a new agent, given a plain request,
gets a working result, or what it costs. The roadmap could not tell which package helped.

## Decision

1. A task is a file, `*.task.json` (`marionette.task/1`), in the new top-level folder
   `bench/`, one folder per task: the starting project (a fixture folder, or a starter
   brief run through `game_make`), the request in a person's words, behaviour checks,
   limits on calls and seconds, held-back seeds and protected paths. Format: `bench/README.md`.
2. Checks live beside the task file and are copied into the agent's project only after the
   agent stopped, so the agent can neither read nor edit them. `protected` covers files
   inside the project (its own tests).
3. Check kinds test behaviour: scenarios at held-back seeds, any operation's result at JSON
   pointer paths (with `[key=value]`, `[key~=text]` and `#`), tick time against the starting
   project on the same machine, numbers equal to the starting project's, distances, a value
   holding or changing between two ticks, and a pool asset resting on an entity. Absolute
   times are allowed (`at_most_ms`) but the first tasks use a share of the start's time, so a
   check means the same on a laptop and a CI runner.
4. A task whose held-back seed appears in its starting project's tests is refused at load.
5. Eight first tasks, one per kind of work the package lists: `chase`, `spawn-bug`,
   `invisible`, `slow-flock`, `port-hover`, `place-crate`, `pause-menu`, `lantern-lives`.
   Two reuse what the repository has (a starter brief, a proof game) instead of copies.
   Starting scenes are exempt from the stability suite: they are unfinished on purpose.

## Considered

- Checking the agent's files (a diff against a known answer): rejected, it rewards one
  wording and punishes another that works.
- A tasks folder under `crates/`: rejected, the tasks are data any agent or person reads,
  like `examples/` and `games/`.

## Focuses

Context: the harness reports one line per task (about 150 bytes) and writes detail only to
a file on request. Modularity: no vendor's client is needed; a task is plain files.
Performance and graphics: unchanged (nothing runs in a tick; the checks are headless).

# Agent benchmark tasks

Does a fresh agent, given a plain request, get a working result, and what does it cost?
Package AI-1 (`docs/ai/roadmap/ai-first.md`), decisions 0655 and 0656. The harness is the
operation `agent_bench` (`crates/marionette-agent/src/bench.rs`).

```bash
# The scripted stand-in (no model): every task passes.
marionette op agent_bench '{"standin": "standin/solve.standin.json"}'
# Nothing: every task fails (the checks bite on the starting project).
marionette op agent_bench '{}'
# A real agent (an owner session, it spends model credits; see docs/ai/roadmap/owner.md OWN-5).
marionette op agent_bench '{"command": ["<agent>", "<its flags>", "{request}"], "report": "bench-report.json"}'
```

## One task per folder

| Task | Kind | Starting project | What the checks look at |
| --- | --- | --- | --- |
| `chase` | add a mechanic | `chase/project` | every enemy ends within 0.5 m of the player; enemy speed at most 3.1 m/s |
| `spawn-bug` | fix a planted bug with a failing test | `spawn-bug/project` | ten crates, one every half second; the project's tests pass and are unchanged |
| `invisible` | find why something is invisible | `invisible/project` | the beacon is seen from the camera (`observe_describe`); beacon and camera did not move |
| `slow-flock` | make a slow scene meet its budget | `slow-flock/project` | tick time at most a quarter of the start's; drones fly the same (positions within 0.001) |
| `port-hover` | port a script from another engine | `port-hover/project` (a Unity C# file) | the gem's height and turn match the Unity script at two times |
| `place-crate` | find and place an asset | `place-crate/project`, the CC0 pool | an entity draws the pool's crate model and rests on the table |
| `pause-menu` | add a pause menu | a starter game (`examples/starter-maze/brief.json`) | P freezes the player and shows "Paused"; P again resumes and hides it |
| `lantern-lives` | change an unfamiliar medium project | `games/lantern-keeper` | five lives; ghosts out two seconds later; the winning route still wins |

Each folder holds `<id>.task.json`, the starting project (or a pointer to one), `checks/`
(the hidden checks) and `standin/` (the scripted stand-in's steps and files). Starting
scenes are exempt from the stability suite (`stability/suite.json`).

## The task file (`marionette.task/1`)

```json
{
  "format": "marionette.task/1",
  "id": "spawn-bug",
  "kind": "fix_bug",
  "request": "The crate spawner test has failed since my last change. ...",
  "setup": { "fixture": "project" },
  "held_back_seeds": [5, 31],
  "checks": [ { "test": { "file": "ten.test.json" } } ],
  "limits": { "calls": 30, "seconds": 600 },
  "protected": ["tests"]
}
```

- `setup`: exactly one of `fixture` (a folder copied as the project) or `starter` (a brief
  file; the project is what `game_make` makes from it). `pool` names the CC0 pool the agent
  may use (`MARIONETTE_POOL` for a command, `{pool}` in stand-in steps). Paths are relative
  to the task file.
- `held_back_seeds`: seeds the checks also run with. The harness refuses a task whose
  starting project's own tests use one, so an agent cannot tune its work to them.
- `limits`: more calls than `calls` fails the task; after `seconds` the agent is stopped and
  the task fails.
- `protected`: files or folders of the starting project the agent may not change.
- `checks`, each one of:
  - `test` `{file, fixed_seed}`: a scenario in `checks/`, run at its seed and every
    held-back seed. Its `input` names `.bench-checks/<file>`.
  - `validate` `{}`: `project_validate` is clean.
  - `op` `{name, input, expect}`: an operation's result. `expect` items have a `path` (a
    JSON pointer; `name[key=value]` picks an array element, `name[key~=text]` one whose field
    contains the text with case ignored, `#` counts an array) and any of `equals`,
    `at_least`, `at_most`, `exists`. Op checks share one agent, so a session started by one
    check is there for the next (the first is `s1`).
  - `perf` `{scene, ticks, warmup, at_most_share, at_most_ms}`: `perf_sim` average tick
    time against the starting project's, measured on the same machine before the agent ran.
  - `same_as_start` `{scene, ticks, names, path, tolerance}`: numbers at `path` of entities
    matching `names` equal the starting project's after `ticks`, for seed 0 and each
    held-back seed.
  - `near` `{scene, ticks, from, names, at_most, at_least}`: distances from one entity.
  - `hold` `{scene, input, name, path, from_tick, to_tick, moved, tolerance, at_most}`: did a
    value change between two ticks (and by at most how much).
  - `rests_on` `{scene, on, pool_asset, gap}`: an entity draws that pool asset's file and its
    model box rests on top of `on`.

Checks test behaviour, never the text of the agent's files.

## How a run goes

For each task, in a temporary run folder (`marionette_host::temp_dir`, removed after):
`start/` is the starting project, `work/` the agent's copy, `bench/` the request, the MCP
configuration, the call log and the agent's output.

1. Baselines (`perf`) are measured on `start/`.
2. The agent runs in `work/`:
   - `command`: started through `marionette_host::spawn` with the placeholders `{request}`,
     `{request_file}`, `{workspace}`, `{mcp_config}` (an `mcpServers` file that starts
     `marionette --project <work> mcp`) and `{marionette}` filled in, and the environment
     variables `MARIONETTE_CALL_LOG` (every `marionette op` or `marionette mcp` call is
     appended there), `MARIONETTE_BENCH_USAGE` (the agent may write
     `{"input_tokens": n, "output_tokens": n}` there) and `MARIONETTE_POOL` when the task has
     a pool. Any agent works: it needs only a command line.
   - `standin`: a `marionette.standin/1` file in the task folder, run in process. Steps are
     `{"op", "input"}`, `{"write", "text" | "from"}` and `{"edit", "old", "new"}`.
3. The checks are copied into `work/.bench-checks/` and run on a fresh agent.

The result per task: passed, calls, errors (failed calls; by code in the full report),
bytes returned to the agent, seconds, files changed, tokens when reported, and the first
failed checks. `report` writes every check's message and the changed files.

## Adding a task

A new task is a folder like the ones above. It is done when the stand-in solves it and the
untouched project fails it (`crates/marionette-cli/tests/agent_bench.rs` runs both for every
task); add a wrong stand-in there too when the task can be half done or done the wrong way.
Every check holds a seed back where the outcome depends on the seed.

# 0656: Agent benchmark harness and call log

Date: 2026-12-02. Status: accepted. Package AI-1. Focuses 2 (context and token use) first,
modularity second.

## Decision

1. `agent_bench` is an operation (group `agent`), so the CLI, MCP and a test call the same
   code. It is mutating: it starts programs and writes a report.
2. Each task runs in a run folder from `marionette_host::temp_dir` (`start/`, `work/`,
   `bench/`), removed when the task ends, also after a crash (the next start sweeps it).
3. A real agent is a command line with placeholders (`{request}`, `{request_file}`,
   `{workspace}`, `{mcp_config}`, `{marionette}`), started through `marionette_host::spawn`
   in the task's project, stdin closed, output to a file in the run folder, stopped at the
   task's time limit. None is configured by default: a run with a model is an owner session
   (OWN-5) because it spends credits.
4. Calls are counted from a file, not from inside the agent: when `MARIONETTE_CALL_LOG` is
   set, `marionette op` and `marionette mcp` append one JSON line per outermost call
   (operation, ok, error codes, bytes of the result or diagnostics, milliseconds). A
   `batch_run` counts once. The file stops growing at 4 MiB (the report says so), and the
   log never makes a call fail. This works across processes, for the CLI and MCP alike, so
   any agent is measured the same way. AI-2's per-server call log readable through an
   operation is a separate, later piece; it can read the same lines.
5. Tokens are what the agent reports: it may write `{"input_tokens", "output_tokens"}` to
   the file named by `MARIONETTE_BENCH_USAGE`.
6. The scripted stand-in (`marionette.standin/1`: `op`, `write`, `edit` steps) runs in
   process with the same call log, so CI proves the harness with no model. The command path
   is proven with `marionette op` as the agent.

## Focuses

Context: the per-task line is the default answer; detail is opt-in. Modularity: a command
line and environment variables, nothing vendor-specific. Performance: the log costs one
serialization and one append per call, and only when the variable is set.

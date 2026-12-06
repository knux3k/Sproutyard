# 0668: MCP resources, prompts, progress and cancel

Date: 2026-12-06. Status: accepted. Package AI-9. Focus 2 (token use) first; focus 1
(modularity).

## Context

The MCP server offered tools only. A client that reads resources or prompts found nothing; a
long operation (a stability run, a package build, a generation that polls a provider) gave no
sign of life for minutes and could not be stopped except by killing the server; and a game
host that rebuilt its own operations had no way to tell a connected client. The engine is for
any coding agent, not one client, so these are the standard protocol's own answers.

## Decision

1. Resources. Every game skill compiled into the build is a resource
   `marionette://skills/<name>` (the whole `SKILL.md`, front matter included), each page is
   `marionette://skills/<name>/<page>`, and the scene schema is `marionette://schema/scene`
   with a template `marionette://schema/scene/{type}` for one component or resource. Engine
   skills are readable by URI but not listed, like `skills_list`. The schema is made on first
   read and kept until the engine changes. `resources/list` costs about 10 KB and is pinned
   at 12,000 bytes; `prompts/list` at 2,000 (test `mcp_client`).
2. Prompts. Seven prompts (`build_scene`, `write_script`, `test_game`, `find_slowdown`,
   `make_game`, `port_code`, `start_session`) each serve one named section of a main skill
   plus its `## Checks` section, with an optional `task` argument. The text comes from the
   skill at run time, so a prompt never drifts from its skill; a test fails when a named
   section is missing, and caps each prompt at 3,000 bytes. A prompt whose skill is left out
   of a build is not listed.
3. Progress and cancel. A host gives the agent a `RunControl` for one call: a shared cancel
   flag (`Arc<AtomicBool>`) and an optional unbounded sender of reports. Long operations call
   `Agent::step(done, total, message)` between units of work: it sends a report when the
   percent done changed and returns `agent.cancelled` once the flag is up, so the operation
   unwinds with `?`. Units: `perf_sim` ticks (outside the timed part), `perf_suite` cases,
   `stability_run` mode and seed runs, `package_build` targets (new
   `marionette_package::package_with`, additive), and `generate_run` provider requests: the
   agent wraps the network transport so a cancelled run's requests fail at once without the
   network and status checks stop sleeping, and the run reports `agent.cancelled`. The MCP
   server forwards reports as `notifications/progress` when the request carried a progress
   token, and raises the flag when the client sends `notifications/cancelled` (the SDK sends
   no answer to a cancelled request). Without a control (CLI, tests, budgets) `step` is one
   branch and allocates nothing, so `perf_sim`'s allocation count is unchanged.
4. Tool list notice. `McpServer::set_engine` swaps the agent's engine, rebuilds the listing
   with the same `--tools` selection (refusing, and keeping the old engine, when that
   selection names an operation the new engine lacks), and bumps a watch channel. Clients on
   the handshake protocol get `notifications/tools/list_changed` from a task started at
   `notifications/initialized`; clients on protocol 2026-07-28 get it on a
   `subscriptions/listen` stream that asked for it. The server declares `tools.listChanged`.
5. Tested with the SDK's own client over an in-memory pipe (`crates/marionette-agent/tests/
   mcp_client.rs`): read a resource and a schema type, run every prompt, see progress on
   `perf_sim`, cancel a three-million-tick run after its first report and see the next call
   served and the run recorded as cancelled, and see the notice and the new tool after
   `set_engine`. The check list for one session with a real client is in `roadmap/owner.md`
   under OWN-4.

## Alternatives

- The protocol's skills extension (SEP-2640, in the SDK) instead of plain resources: few
  clients speak it yet; plain resources work in every client that reads resources. It can be
  added beside them later.
- A progress callback (`Box<dyn FnMut>`) on the agent: a channel and an atomic are plain data
  the host owns, need no lifetime, and let the host cancel from another thread without the
  agent's lock.
- Cancelling a package target's cargo build part way: the child would be killed between
  compiler steps and leave a half-written target folder; cancel waits for the target that is
  building.
- Watching the project for new operations: a game's operations are compiled into its binary,
  so only the host that rebuilt them knows; it calls `set_engine`.

## Focuses

Token use: listings stay pinned (tools unchanged; resources and prompts have their own
limits) and a prompt is a few hundred bytes to 2 KB taken from the skill. Modularity: a
game's own operations reach clients without a restart. Performance: no cost without a host
control; with one, an atomic load per unit and about a hundred reports per run. Graphics:
none.

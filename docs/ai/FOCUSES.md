# The four focuses

The owner set four standing focuses for the engine (2026-11-12, decision 0060). Every change is
weighed against them. When two choices are otherwise equal, take the one that serves more of
them; when a change hurts one, say so in its decision record.

1. **Modularity, including custom code.**
2. **Limit context memory and optimize token usage.**
3. **Performance.**
4. **Graphics.**

## What each focus means here

### 1. Modularity, including custom code

- Every engine feature is a crate (or a `Module`, decision 0011) that a game can take or leave.
  Lower crates never depend on higher ones (crate map in ARCHITECTURE.md).
- A game's own code plugs in without forking the engine: TypeScript scripts (decision 0022),
  job TypeScript (decision 0030; from scenes and scripts, decision 0070), and Rust modules and operations of its own (decision 0062,
  HOWTO.md "Add a game's own Rust module").
- Check: a new feature adds a crate or module, not branches inside an unrelated one.

### 2. Limit context memory and optimize token usage

This is about the AI that works on the engine and on games made with it. A task should need as
little text loaded as possible.

- Docs are small and split by task. Always-read docs stay under the budget in
  `crates/marionette-cli/tests/doc_budget.rs` (decision 0061). Long proof lists, logs and
  references are read only when a task needs them.
- Operation outputs are compact by default: paged lists, paths instead of pixels, summaries
  before details, no repeated input.
- MCP clients can load only the operation groups they need (`marionette mcp --tools`), and
  tool listings can leave out output schemas (`--lean`).
- Procedures are skills (`.claude/skills/`, decision 0160): descriptions always in context,
  bodies loaded when the task matches.
- Check: before adding a doc section or an output field, ask who reads it and how often.

### 3. Performance

- Budgets and how to measure: PERFORMANCE.md (decisions 0023 to 0026). Jobs: decision 0024.
  Stability per game mode: STABILITY.md.
- Check: a change on a hot path (tick, render, load) runs the perf proofs; a new budget gets a
  test.

### 4. Graphics

- The renderer (ARCHITECTURE.md, "Renderer") must look good, not only draw correctly: lighting,
  shadows, materials, sky, post-processing, at the performance budgets above.
- Every visual feature is opt-in through scene data, so existing reference images and scenes do
  not change by surprise.
- Check: a visual change adds or updates a reference image and says so in PROOFS.md.

## Gaps (2026-11-12 audit)

Each line is one session of work; mark it done on landing.

| Focus | Gap | Status |
| --- | --- | --- |
| Tokens | START-HERE read order loaded about 75 KB (STATE.md alone 40 KB) before any task | done: 18.7 KB always-read set, budget test (decision 0061) |
| Tokens | `marionette mcp` listed all 72 operations with input and output schemas (158 KB) | done: `--tools core --lean` is 27.6 KB (decision 0061) |
| Graphics | No shadows; directional lights only (no point or spot lights) | done (decisions 0063, 0065, 0090, 0093) |
| Graphics | No HDR or tone mapping (colors clamp at 1.0); no emissive materials; no bloom | done (decisions 0063, 0064, 0067) |
| Graphics | No sky, environment lighting or fog (ambient is a flat color) | done (decisions 0063, 0066, 0091 to 0093) |
| Modularity | The module set and operation table are fixed in `marionette-agent`: a game cannot add a Rust module or operation without editing the engine | done: `Engine::builder()`, `marionette_cli::main_with`, template `examples/rust-module` (decision 0062) |
| Modularity | `marionette-agent` links every crate: no cargo features to leave out import, pool, generation, porting or job TypeScript | done: features for every optional part, CI lean build (decisions 0062, 0290) |
| Modularity | Job TypeScript cannot be called from scenes or scripts yet (WJ next) | done: `JobData`, `JobSchedule`, `engine.jobs`, `JobDraw` (decision 0070) |
| Tokens | Procedures reached an agent only as docs it had to find and read; games in their own repositories got none | done: 16 task skills, loaded by description, installed into games, checked by a test (decision 0160) |
| Modularity | A game project had no handoff files and no way for parallel agents to claim work | done: handoff files, claims, session notes, `handoff_*` operations (decision 0161) |
| Performance | No hardware-GPU run of frame budgets yet (needs the owner's PC) | done: OWN-1 on one desktop GPU, 2026-12-06 (proofs/hardware-gpu.md); repeat per wave |
| Performance | Saving a large scene held the tick for 50 to 70 ms at 4x (a real port's budget is 2 ms) | done: `Sim::capture`, text written off the tick (decision 0073) |
| Modularity | Porting tools could not see Unity Burst jobs and crashed on real code | done: job role, `jobs.rs` skeletons, partial classes (decision 0072) |
| Performance | Every instance drawn in every view; far parts drawn at full detail | done: frustum culling always on, `LevelOfDetail` (decision 0080); render scale, upscaling and foveation open |
| Performance | Script games allocate 900 to 2,200 times per tick | open; scripts 3x faster (decision 0271) |
| Performance | Every scene edit rewrote and checked the whole scene (1,000 creates: 89 s) | done (decision 0270); single live session edits still rebuild the world |

Gaps found by the 2026-12-02 plan are packages in [ROADMAP.md](ROADMAP.md), not rows here.
The open rows above are covered by owner session OWN-1 (hardware GPU), SCR-3 (script
allocations) and CORE-6 (single live edits).

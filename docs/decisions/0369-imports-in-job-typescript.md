# 0369: Imports in job TypeScript

Date: 2026-12-11. Status: proposed (package SCR-6 in progress). Focus 1 (modularity), focus 2
(limited context).

## Context

SCR-2 (decision 0360 and the scripting roadmap page) gave script files relative imports and
left jobs out, because a job is compiled to WebAssembly by its own compiler
(`crates/engine-jobs-ts`). Two jobs that need the same helper each carry a copy.

## Decision

To be written with the build: how imported job files are found, how their code joins the
job's one module, what the compile cache key covers, and which of SCR-2's error codes apply.

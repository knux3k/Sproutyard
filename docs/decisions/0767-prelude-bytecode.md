# 0767: The script prelude is compiled once per process

Date: 2026-12-17. Status: accepted. Decision 0104 (unsafe only in listed FFI files): one more
use in `engine-script`, approved by the project owner. Focus 3 (performance).

## Context

Restoring a rollback checkpoint builds a new world and so a new script host, and every host
compiled `prelude.js` again: 3.4 ms of an 8 ms restore budget, which `rollback_budgets` missed
(9.2 ms).

## Decision

- The prelude is compiled once per process, as a QuickJS module in a runtime of its own, and
  its bytecode is kept in a `static`. Each host reads the bytecode (`Module::load`) and runs it.
  The prelude is one strict-mode call that sets globals, so it behaves the same as a module.
- The module keeps the name `eval_script`, which `ctx.eval` gave the script, so error stacks
  read the same; `imports::load` refuses a game script of that name.
- `Module::load` is `unsafe`: QuickJS does not check bytecode. The bytes only ever come from
  `Module::write` in the same process (this QuickJS build), never from a file, cache or script.
  The SAFETY comment in `run_prelude` states this; `repo_hygiene` lists the use.

## Consequences

- Rollback restore of 1,000 entities: 9.2 -> 5.3 to 5.7 ms.
- Bytecode is never written to disk: a build of QuickJS other than the one that wrote it never
  reads it.

## The page build keeps compiling in the host

The web build (WebAssembly) compiles the prelude in the host itself, as before. With the
bytecode path, the web test failed on every script scene with "cannot create the script
engine: Maximum call stack size exceeded": the one-time compile in a runtime of its own ran
out of the page's call stack. A page does not restore rollback checkpoints tick after tick,
which is what the bytecode is for, so only native builds use it (`cfg(target_arch)`).

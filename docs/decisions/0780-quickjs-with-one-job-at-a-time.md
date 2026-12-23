# 0780: QuickJS 0.18, run one job at a time by the engine's own call

Status: accepted. The owner approved its `unsafe` call on 2026-12-22. Amends 0104 (`unsafe`) and
0773 (work budget).

## Problem

rquickjs-sys before 0.15 carries a QuickJS with use-after-free faults (RUSTSEC-2026-0709). Game
scripts and mods run in it.

rquickjs 0.15 removed `Ctx::execute_pending_job`, which ran one promise job. Its `drain_jobs`
runs until the queue is empty. For `(async () => { while (true) await 0 })()` that is never:
each job leaves another, and jobs are too short to reach an interrupt check, so the work budget
does not see them. A mod could hang a game with one line.

## Decision

- rquickjs 0.15.0, with QuickJS 0.18.0 (was 0.16.2).
- `run_one_job` in engine-script calls `JS_ExecutePendingJob` itself, as rquickjs 0.14 did
  inside. It is the only new `unsafe`: one block, two C calls. The budget of 12,500 jobs a call
  stays as it was.
- Strings read in place are checked to be UTF-8 (`CString<Utf8>`). A name with half a surrogate
  pair is an error for the script.

## Alternatives

- `drain_jobs`, with the promise hook to count jobs: the hook is not called for the jobs of an
  `await`.
- A marker promise behind the queue, to run it in rounds: safe Rust cannot tell when the queue
  is empty, as `Runtime::is_job_pending` takes a lock that is already held inside `Context::with`.
- Staying on 0.14: the faults are in the C code and no 0.14 release fixes them.

## Consequences

- Results were the same in every comparison of the two builds: the state hash after 240 ticks of
  75 example scenes with scripts, and a script that goes through number formatting, parsing,
  sorting, regular expressions, Unicode, JSON and big integers.
- Saves of the version before loaded and went on the same in seven example scenes. Peers of both
  versions stayed in step in two, a late joiner included. Recordings of twelve starter games made
  by the version before replay to the same hash.
- A script that is stopped by its budget may stop at another point than before, as the
  interpreter's interrupt checks may fall elsewhere. This was not compared.
- QuickJS now draws random numbers for its hash tables. No comparison showed them reaching a
  script: objects and maps keep insertion order, and `Math.random` is not there.

# 0885: Checks and reports that said all was well without looking

Date: 2026-12-24. Status: accepted. On decisions 0032, 0290, 0626, 0639, 0645, 0657, 0884.

## Problem

Medium findings of the whole-engine critic of 2026-12-22 where a check or report went green
when it had not looked: a zero baseline, a dropped event, a skipped case, a shortened list, an
ignored exit code or an unknown name became "nothing found". Each one now has a test that
failed on the code before the fix:

| fault | test |
|---|---|
| `perf_compare` read a rise from 0 (allocations per tick 0 to 500) as no change | engine-agent `perf_suite::tests::allocations_rising_from_zero_are_a_change` |
| `perf_history` skipped series whose median was 0 | engine-agent `perf_history::tests::allocations_rising_from_zero_are_flagged` |
| `outputs_identical` was true with cases missing on one side, skipped, without a hash, or none at all | engine-agent `perf_suite::tests::cases_not_compared_do_not_count_as_identical` |
| Stability counted `script_error` among the kept events only: an early error in a chatty soak was lost | engine-agent `stability::tests::an_early_script_error_is_seen_after_the_log_dropped_it` |
| A scenario `event` with `at_most` counted kept events only; a scenario with no assertions passed; a typo in `count.with` passed with `equals: 0` | engine-agent `tests/safe_calls.rs` `scenarios_that_cannot_fail_are_not_passed` |
| `same_as_start` passed when the path held no numbers | engine-agent `bench::tests::same_as_start_fails_when_the_path_holds_no_numbers` |
| `asset_compare` compared only the five listed materials, textures and clips | engine-agent `asset_bench::tests::a_change_past_the_listed_rows_still_counts` |
| `script_check` with `types: true` ignored tsc's exit code: a rejected option gave no error | engine-agent `script::tests::a_failed_tsc_run_with_no_placed_error_is_an_error` |
| `structure_break` and `structure_set_stage` answered Ok for a piece the structure lacks | engine-cli `tests/structures.rs` `the_structure_operations_change_and_report_a_live_house` |
| Playtest runs went on after a lose event, so a later win counted as won | engine-cli `tests/playtest.rs` `a_lose_event_ends_the_run_before_a_later_win` |
| `pool_verify` did not require a page or the library's licence file, re-read no licence text and followed any `files[].path` | engine-pool `tests/pool.rs` `verify_holds_hand_written_records_to_the_admission_rules` |
| A prompt with a number past 12 ("collect 50 coins") made the starter's brief fail | engine-starter `interview::tests::a_prompt_with_a_large_number_still_makes_a_brief` |
| `scripts/perf-history.sh` read any failed fetch as "no history" and force-pushed one point over it | checked by hand: a repository whose origin cannot be reached keeps its history and stops (exit 1) |

## Decision

- A change from a base of 0 to 1 or more reads as +100 percent (`perf_history::change_pct`),
  in both `perf_compare` and `perf_history`.
- `outputs_identical` is true only when every case was in every report and compared:
  unmatched, skipped or hash-less cases, and an empty comparison, make it false. A `perf_suite`
  `only` that matches no case is refused.
- Stability reads script errors as events arrive (`ScriptErrors`, by absolute log position),
  in the scene and in the agent modes; ticks played again after a rollback are not counted
  twice; events dropped before they were read fail the check when errors are not allowed.
- A scenario with no assertions and no image is refused; `count.with` names are checked
  against the world's registry, as `observe_query` does; an `event` assertion with `at_most`
  fails while the log has dropped events it may have needed. `run_project_tests` counts an
  error other than "no tests" as one failure.
- `same_as_start` fails on an entity with no numbers at its path.
- `asset_compare` compares every material, texture and clip; the answer still lists five.
- A failed tsc run with no placed error is an error carrying tsc's first line.
- Structure edits answer the `structure_error` events they caused as an error (code
  `structure.piece`); the names that exist are still applied, and the error says so.
- A lose event ends a playtest run (and an explorer branch) where it happens; the log is no
  longer read at the end.
- `pool_verify` applies admission's rules to records: clean relative file paths, a page for
  online assets, the library's CC0 licence file where it needs one, every licence and note
  text classified, no library or page on a made asset.
- The starter holds a pickup count read from the prompt to 1 to 12 and says so in a note.
- `perf-history.sh` starts an empty history only when `git ls-remote` says the branch is
  missing, stops on any other failure, and pushes with `--force-with-lease`.

## Results that change

- Only answers of checks that had not looked: they now fail or report the change. No
  simulation changed; the drift hash is unchanged.

## Left as proposals

- Failures that leave `ok: true` and exit code 0 (`op test_run`, suite errors, `replay_play`
  with `verified: false`, blocked generation): a common `passed` field mapped to the exit
  code (M).
- `perf_compare` could report compared, unmatched and skipped counts as their own fields.
- Stability `agent` mode: compare the hash after `session_restore` with a run from the
  snapshot (S, needs the inputs replayed from the snapshot tick).
- Playtest: count runs cut by the time limit apart, and check field rules' paths at tick 0
  (M with the rest of the finding).
- `host.finish()` problems of a scenario with `saves` are still dropped.
- `phone` writes `ok: true` without comparing the windowed hash: the docs ask the reader to
  compare it with the desktop's, so left as is.
- Pinning third-party actions and tools in the workflows (ship finding 12): a workflow
  change, not made here.

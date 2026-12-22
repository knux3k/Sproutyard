# 0771: Paid calls reserve their price first and settle afterwards

Status: accepted. Amends 0019 (providers), 0045 (spend cap) and 0555 (rigged models).

## Problem

The spend cap could be passed in two ways, both found by the critical read of the engine:

- A call that failed after the service had billed it (a model that cannot be rigged, a lost
  status answer, a broken download, too many status checks) wrote nothing to the ledger. The
  next try paid again, and the cap never moved.
- The ledger was read before a call and written after it, minutes later. Runs side by side all
  saw the same room under the cap, and two runs of one recipe both paid for it.

## Decision

- Before anything is sent, `Call::reserve` checks the cap and appends an `open` line with the
  estimate, both under a file lock (`spend.jsonl.lock`). Afterwards a line with the same `call`
  name replaces it: the cost, or what the started jobs cost when the call failed.
- A request counts as billed when the service took it or may have (`SendError::sent`, a 408 or
  any 5xx). It counts nothing when no connection was made, when the service refused it, or when the
  service itself reports the job failed or cancelled: Tripo gives those credits back and
  Alibaba bills finished images only, by their documentation.
- The line keeps the ids of started jobs. When the failure left a job that may still finish, the
  same request within 24 hours goes on with that job, needs no room under the cap, and pays only
  for steps not yet started. A step whose answer was lost has no id to go on with: it is asked
  for again and both count, the second under the cap. While a call runs, the same image or
  model request is refused with `provider.busy`. The request is stored as a hash, never as its prompt.
- `provider_generate` checks its `out` file before paying, and keeps the result in
  `.sproutyard/unsaved/` when the file cannot be written after all.
- Up to two failed status or download requests in a row are tried again.
- `engine-generate` claims a cache entry (`<key>.lock`) while it is made. A second run of the
  same asset is refused with `generate.busy`, then finds the result in the cache.
- An asset's provenance record is written after the engine has loaded the asset. Written
  before, a refused model was "up to date" on the next run.

## Alternatives

- Hold the lock for the whole call: runs of different assets would wait minutes for each other.
- Drop a reservation whose process died: it may have been billed, so it keeps counting. A
  person can remove the line.

## Consequences

- The ledger may count more than was billed (a lost answer, a killed run), never less by its
  own fault. Prices are still assumed ones for Qwen and Tripo.
- A build from before this refuses paid calls on a ledger with the new fields.
- Proof: `cargo test -p engine-providers`, `cargo test -p engine-generate`. No live call was made.

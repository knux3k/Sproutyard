# 0628: Asset verdicts: only a person approves

Date: 2026-12-11. Status: accepted (package AST-16, number lent by SHP, decision 0334).
Focuses 1 (modularity: a file beside the asset, no database), 2 (limited context: a filter
on `asset_list` instead of a new listing).

## Context

A person's judgement of a model had nowhere to live, and an agent must not be able to mark
its own work as approved.

## Decision

- A verdict is `<asset>.verdict.json`: format `sproutyard.verdict`, `verdict` (`approved`,
  `rejected`, `needs_work`), `asset_sha256` (the version judged), an optional note of at most
  280 characters, and `by` (`person` or `agent`). Never a name.
- Approval is written only by `sproutyard view`, when a person presses Y
  (`asset_verdict::write_by_person`, not reachable from any operation). `asset_verdict` takes
  `rejected` or `needs_work` only, and the engine's write helper refuses any verdict file whose
  `verdict` reads `approved` or cannot be read (`engine_core::person_only::refuse_content`,
  code `asset.verdict_approve_refused`), so no other operation can write one either. As with
  image approvals, this keeps tools honest; it is not a security boundary.
- An agent's verdict does not replace a person's on the same version (`asset.verdict_person`).
- A verdict on an older version is stale: shown with `stale: true`, and `asset_list` counts
  it as `none`. Verdict files are skipped when the asset scan reads files for references.

## Consequences

Approving needs a window and a person. Packages leave verdict files out, as they do approvals
(`engine_package::files::DEFAULT_EXCLUDES`).

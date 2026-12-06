# 0651: Nightly alarms that clear and name themselves

Date: 2026-12-06. Status: accepted. Focuses 2 (limited context), 3 (performance).

## Context

Package TLS-16. The nightly soak was green on 2026-12-05 but the issue from an earlier red
night stayed open: nothing closed it. The dependency audit shared the `nightly` label and,
with no issue open, would create one titled "Nightly soak is red". The host skipped the
scheduled start on two days and nobody was told.

## Decision

- Each job has its own issue: soak keeps label `nightly` and title "Nightly soak is red";
  the audit uses label `nightly-audit` and title "Dependency audit found advisories".
- A scheduled green run closes its own open issue with one line that names the run. A manual
  run never closes one (it may cover one mode or other seeds).
- Each job reads the newest scheduled run of the other (`gh run list --event schedule`) and,
  when it is older than 36 hours or missing, writes a stale notice to its summary and, when its
  own issue is open, to that issue (a comment, or the closing line's comment).
- Dry runs: the soak's `plant_fault` and the audit's new `plant_fault` print the title, the
  red text, the closing line and the stale notice, and touch no issue.
- The determinism workflow (TLS-12) opens no issue; it is left as it is and not watched here.

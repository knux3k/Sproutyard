# 0506: The "all" tool listing limit goes from 360,000 to 365,000 bytes

Date: 2026-12-06. Status: accepted (roadmap AUD-5, spare number of the audio area).

## Context

Decision 0657 asks for a record when a listing limit is raised. Main's "all" listing stood at
359,110 bytes of 360,000 when `sfx_make` (2,005 bytes with both schemas) was added; the
parallel roadmap packages each add operations, so the headroom was used up.

## Decision

The limit for "all" is 365,000. The other three presets are unchanged. `sfx_make` keeps
its description and field docs short; a later package that adds an operation trims first and
raises only with its own record.

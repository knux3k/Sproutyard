# 0519: The full tool listing gets room for the hands operations

Date: 2026-12-07. Status: accepted. Roadmap package INP-6. Focuses: token use (weighed
against modularity).

## Context

Decision 0657 pins the size of the tool listing; raising a limit needs a record. The hands
operations (`hand_state`, `hand_grab`, `input_script`, decision 0517) were cut to about
2,300 bytes in the full listing (one grab operation whose entity 0 lets go, no plain steps
in `input_script`, short outputs). Packages merged meanwhile (CORE-8, AST-15, AUD-8) took the
rest of the room: with main at 46fddd7 plus the hands the full listing measured 380,133
bytes against 380,000.

## Decision

The `all` limit in `crates/engine-agent/tests/output_budget.rs` goes from 380,000 to
382,500. The lean and core limits stay: the hands operations fit them.

## Consequences

A client that does not cache the listing reads about 2.3 KB more per request. The next
package that adds operations to the full listing finds about 2,400 bytes of room.

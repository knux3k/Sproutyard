# 0374: The full tool listing gets room for the world cell operations

Date: 2026-12-07. Status: accepted. Roadmap package WLD-11. Focuses: token use (weighed
against modularity).

## Context

Decision 0657 pins the size of the tool listing; raising a limit needs a record. The world
cell operations (`world_cells_info`, `world_cells_bake`, decision 0377) were cut to about
3,770 bytes in the full listing (short descriptions, counters as one untyped object, few
field notes). The hands operations (decision 0519) took the room left: with main at 1b149f6
plus the cell operations the full listing measured 383,895 bytes against 382,500, and the
lean full listing 196,160 against 194,500.

## Decision

The `all` limit in `crates/engine-agent/tests/output_budget.rs` goes from 382,500 to
386,500, and the `all lean` limit from 194,500 to 197,500. The core limits stay: the cell
operations are not in the core groups.

## Consequences

A client that does not cache the listing reads about 3.8 KB more per request. The next
package that adds operations to the full listing finds about 2,600 bytes of room
(1,300 in the lean listing).

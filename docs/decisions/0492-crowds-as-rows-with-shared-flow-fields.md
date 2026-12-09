# 0492: Crowds are rows in one component, routed by shared flow fields

Date: 2026-12-09. Status: accepted. Package NAV-5.

## Decision

A crowd is one component, `Crowd`, whose agents are rows in arrays owned by the navigation
module, not entities. Every row with the same goal follows one flow field for that goal (a
Dijkstra from the goal over the area's cells, built a slice of cells per tick). Draft: the
measurements and the rules follow as the package is built.

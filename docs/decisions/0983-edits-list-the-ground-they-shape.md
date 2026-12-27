# 0983: A ground edit lists the ground it shapes

Status: accepted. Corrects 0428 (edits) and 0719 (fluids over a ground module).

## Problem

An edit tells its readers (fluids, navigation, scatter) which rectangle changed. The rectangle
ran from the first changed vertex to the last. A vertex is a corner of the cells on all its sides,
so the ground moved in cells outside the rectangle too, and a reader kept the old height there. A
loaded state reads all ground again, so a run restored from a snapshot parted from the run it came
from at the next tick. The stability mode of `games/many-hands` found it.

## Decision

The rectangle reaches one cell past the changed vertices on each side, for a `Terrain` and for
terrain tiles (`vertices_rect`). Readers already clip it to their own bounds.

State hashes of scenes that edit ground under water or paths change; `games/many-hands` has a new
pin. Scenes without edits keep theirs, the drift hash included.

## Checked

`an_edit_lists_every_point_it_moves` (engine-terrain) reads the ground before and after a stroke
between the vertices. `proof-many-hands` passes its snapshot check.

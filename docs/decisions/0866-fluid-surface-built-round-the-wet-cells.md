# 0866: A fluid surface mesh is built round its wet cells only

Date: 2026-12-24. Status: accepted. On decision 0439 (WLD-10). Focus 3 (performance).

## Problem

Each changed surface chunk worked out every corner of its 32 x 32 cells and made a vertex
for every corner at each of its three levels, though only wet cells get triangles. A pond
or a stream fills a small part of its chunks, so most of that work was for dry land. With
a pond poured into every tick, the chunk meshes were the largest single part of the water's
time in our test scene.

## Decision

- `draw::corners` keeps the box of the drawn cells. Corners that touch a drawn cell, and the
  ring next to them that takes its neighbours' values, are worked out as before. Every
  corner further out took the mean height with no colour and no flow, and is now set to that
  directly. The mean is summed in the same order, so it has the same bits.
- `draw::mesh` makes only the vertices of the level's blocks round the drawn box. Each
  vertex's slope still reads the corners beside it, so every vertex is the one the whole
  grid gave. Triangles and skirts come in the same order with the same vertex values. Only
  vertices no triangle used are gone.

Scratch checks over 400 ticks of a pond, a stream and a fine tile hashed every drawn
triangle's vertices: the same hash before and after, with and without tiles. The fluid
draw tests pass unchanged.

## Results

Measured in a release build on 4 cores, in a 1 km field with a walled 64 m pond and two
moving pours. At 8 m cells the coarse surface went from about 0.6 to 0.24 ms a tick, and
at 4 m cells from about 0.55 to 0.20 ms a tick. The whole tick with tiles and surface went
from 1.6 to 0.85 ms at 8 m and from 2.0 to 1.6 ms at 4 m, on a noisy machine.

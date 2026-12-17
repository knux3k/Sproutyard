# 0359: Round ground for crowds and paths through the ground seam

Date: 2026-12-17. Status: accepted. Package NAV-7 (decision 0335). Focuses 1 (modularity),
3 (performance).

## Context

A `NavSurface` found its ground by ray casts against colliders. Streamed round terrain
(WLD-15) has colliders only round the anchors, so on a round world crowd rows and route
corners lay on the bare sphere while the ground stood tens of metres above it. NAV-6 read
the ground seam for a flat `NavArea` only.

## Options

1. Colliders for all ground the surface covers: bodies nobody stands on, and still the
   sphere wherever tiles are not loaded.
2. The seam, per navigation cell: carry each cell's centre onto the face strip and read the
   height there. The navigation grid keeps its own cube layout; only the lookup crosses.
3. Rebuild the navigation grid on the terrain's faces: a second sphere grid and every
   search, crowd and save path changed.

## Decision

Option 2.

- **Opt-in.** `NavGround` beside a `NavSurface` (the component NAV-6 put beside a
  `NavArea`, no new field) makes the surface read the seam. Without it nothing changes.
- **The map.** A cell's centre, turned by the surface's rotation, is located on the round
  world's cube map (`engine_core::round::Sphere::locate`); its face point, clamped into the
  face, is a strip point in mm, read as one sample. Its height is the round world's radius
  plus the seam's height, measured from the surface's centre.
- **The face side** comes from a new hook in core, `GroundFaces`, filled by the terrain
  module beside `GroundAccess`: only the terrain knows its tiles, and the round world's
  2% tolerance means the side cannot be worked out from the radius.
- **Changes.** A changed strip rectangle queues the navigation cells within its half
  diagonal and one and a half cells of its middle, as one rectangle of cells per cube face
  of the grid, in NAV-6's bounded queue (rectangles merged past the bound are read face by
  face); the cap per tick and the saved queue are NAV-6's. A cell's neighbours are read with
  it, since its height changes their slope.
- **No ground.** A cell the seam has no ground for keeps the ground it last read; one never
  read stands on the sphere at the surface's radius and stays open. Flat areas close such
  cells (NAV-6), but a round crowd would then be walled into the loaded tiles; WLD-19 later
  answers those cells from tile files or noise.
- **Walkable.** Slope by central differences over the side neighbours whose ground is
  known, against `max_grade`; below `sea_level` closed; layer costs as on flat ground. The
  clearance ring round closed cells (decision 0489) is kept up to date round each read.

## Cost

Nothing without `NavGround`. The first read is one seam sample per cell (a resolution of 128
is 98,304 cells): about 0.2 to 0.4 s once, in the first tick's effects stage (release, four
cloud cores, on the scale scene). A change reads only the cells under it and their
neighbours, capped per tick. Afterwards rows and routes cost what they did, since heights sit
in the grid as probed heights did: 600 ticks of 2,000 rows measured 1.87 to 2.02 ms a tick
with the seam and 1.87 to 2.06 ms on the bare sphere, the same within the noise.

## Not done

Ground for tiles not loaded (WLD-19). Colliders standing on the ground are not seen: block
them with `NavObstacle`, as on flat ground.

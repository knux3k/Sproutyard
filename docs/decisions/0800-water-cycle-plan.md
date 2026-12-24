# 0800: A closed water cycle, planned as WLD-22 to WLD-25, PHY-19 and PHY-20

Date: 2026-12-24. Status: accepted. On decisions 0423, 0424, 0477, 0480, 0580, 0582, 0719
and the modules plan (0333). Focuses 1 (modularity), 3 (performance).

## Problem

A game with a large simulated world wants water that is never placed: it leaves the sea
and the ground for the air, the wind carries it, it rains out, runs off, soaks in, comes
back, and the running water slowly reshapes the ground. A warmer world must end up with more
water in the air and more rain, whatever warmed it. The engine has the parts but not the
links: weather humidity drifts to a background and rain makes no water (0423, 0424), fluid
never writes terrain (0719), and the modules page left erosion and soaking to the game.

## Decision

- Six packages on a new page, `docs/ai/roadmap/water-cycle.md` (the world and physics pages
  are near their size limit), with numbers 0801 to 0809 set aside on their
  `Decision numbers` lines (the roadmap's own range is used up):
  - WLD-22 warmth a game holds: a whole-world shift and a coarse field per weather cell,
    added to the warmth each cell relaxes toward, set by an operation and a hook, saved.
  - WLD-23 water in the air as a counted store: vapour and cloud water in cubic centimetres
    per weather cell, moved by integer upwind fluxes, a pinned saturation table that rises
    about 7 % a degree, evaporation from the fluid under each cell, rain given back to it,
    a bulk fluid seam, a counted sea for a drawn sea, and one joint total.
  - WLD-24 high ground, snow and melt: capacity at the ground's height through the ground
    seam (windward rain, dry lee), a snow store per weather cell that melts into the fluid.
  - WLD-25 ground water: a ground store (WLD-16) that flows by its water table, soaks in and
    comes out as springs by itself, read and drawn from at a point.
  - PHY-19 ground carried by running water: carried ground as an exact dissolved share of
    the water (0480), take-up and drop by speed at rates from data, a bulk ground write in
    whole height steps on a slow system, one ground total.
  - PHY-20 banks that wear: side wear at the fine scale, so bends move.
- All four asks go into the engine; the rates and meanings stay with the game. Each one
  runs over the whole coarse grid every pass, needs the inside of a module (face flows, the
  weather step, the ground seam) and needs a ledger across two modules. Built in a game they
  would go through rectangle reads and one edit per change, slower and with no shared books.
- Fluid writes terrain only through the new bulk seam and only when a scene opts in with
  `FluidBed`; without it, 0719's rule stands. The modules page's erosion line points here.
- Order: WLD-22, WLD-23, WLD-24 first (the game needs warmth and water in the air first);
  PHY-19 after WLD-23 (one thread at a time in the fluid crate), PHY-20 after PHY-19;
  WLD-25 after WLD-23.

## What the roadmap already covered

- Warmth per cell from a world recipe's climate at load on flat weather grids (WLD-18);
  nothing a game can hold and change, and nothing on round grids.
- Exact water moves between fluid and ground stores, called by the game (WLD-16).
- Dissolved amounts carried exactly with the water (PHY-8), which PHY-19 reuses.
- Navigation, colliders and meshes that follow changed ground (NAV-6, WLD-3, PHY-10).
- Nothing counted water in the air, rain into fluid, erosion or ground water flow.

## Why not

- Keeping the background-humidity step and adding sources from rain in the game: humidity
  would still be made from nothing, so no ledger could close.
- The existing semi-Lagrangian carry for counted water: blending four cells does not keep a
  total. Upwind fluxes per face do, and stay a pure function of the finished grid.
- A second carrier for ground in the fluid: PHY-8's shares are already exact and measured.

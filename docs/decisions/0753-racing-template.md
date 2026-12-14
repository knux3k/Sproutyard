# 0753: The racing template

Date: 2026-12-14. Status: accepted (package TPL-6). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics). The number was the first free one when the work began
(0752 was the last on main); the kits page's AI spare is used up.

## Context

TPL-6 asks for a starter with a generated track from a path, laps, and rivals that follow the
racing line. It needs AI-6 (templates), PHY-3 (vehicles), WLD-2 (paths and swept meshes) and
KIT-19 (the arcade car), all on main.

## Options

1. A script with its own car physics and a track made of boxes.
2. A template on the `car` kit: the kit's `Vehicle` car, gates and pure-pursuit driver; the
   track is a `Path` with a swept road, generated from the seed.

## Decision

Option 2. The template is `racing` (`crates/engine-starter/src/templates/racing/`), 3D, kits
`menus` and `car`.

- The map is the track: one row per control point, its distance from the middle in metres (52 to
  76), the points at equal angles of a ring of 8, 10 or 12 points (small, medium, large). The
  angles are a table of thousandths, so the level is the same on every platform. Each radius is
  within 4 m (easy) or 6 m (normal, hard) of the one before it, round the loop. A star-shaped loop
  cannot cross itself; a unit test over 80 seeds, every size and difficulty checks that no bend
  is tighter than 14 m, that parts of the road more than 45 m apart along it are at least 20 m
  apart, and that the grid stands on the road. A first version put the points on a 4 m grid of
  text cells; the rounding made bends of 7 m, so the rows are metres.
- A Catmull-Rom curve through the points is sampled every 3 m into a closed `Path` of kind
  `Straight` (the scene needs no code to read it, and the gates come from the same polyline).
  The road and two kerbs are three `PathSweep` outlines on that path (12 m wide, 0.7 m kerbs).
  The road is a picture on a ground slab: the wheels run on the slab.
- Gates are plain scene entities named `gate0`, `gate1`, ... about every 22 m (`gate0` is the
  line, thicker), sensor strips as the kit's gate prefab, set into the scene across the track.
  The kit counts a gate only when it is the next one, so cutting across the infield counts
  nothing.
- Cars pass through one another: each is on layer 2 and touches layer 1 only (the ground and the
  gates). Cars that touch are the one thing a snapshot does not restore exactly (the open question
  of decision 0685): with solid cars the stability mode failed its snapshot check on a seed whose
  random input drove into a rival (restoring tick 1800 and running on ended on another hash), and
  with layers the same seed passes. A race of ghosts can be saved, rolled back and soaked, and a
  rival can never block the autopilot. A game that wants bumping cars changes the layers in
  `spawnCar` and takes the open question with it.
- The cars are spawned by the script from the kit's car prefab (listed in `PrefabSet`), index 0
  yours and the rest rivals, two to a row behind the line, 7 m between rows. The game script is
  also the cars' script (`role: "car"`): it hands every tick to the kit's `start`,
  `onTriggerEnter` and `update`, so the kit is used as it is and its files are not changed.
- A rival is the kit's driver (`bot`) at its own top speed: 14 to 16.5 m/s on easy, 17 to 19.5
  on normal and 19 to 21 on hard. The autopilot (F1 sets the player's `bot`) is the same driver
  at the kit's 22 m/s, so it is the proof and it wins on every level; holding the keys gives the
  kit's own handling. A three-second countdown holds every car with a `VehicleInput` brake; once
  the lights go out a player on keys gets their actions back through the same input.
- The race ends when the first car finishes the laps (2, 3 and 3 by size): `won` if it is yours,
  `lost` if not. Places come from gates crossed less the distance to the next gate. R races
  again.
- The genre choices of the interview keep their 850 bytes by shortening seven means lines (the
  maze's, tower's, arena's, puzzle's, physics toy's, rooms' and village's); the bound for twelve
  times today's templates (156 names) goes to 3,600 bytes (3,558). The tool listing grows by the
  name and a line: the `game` group budget and the biggest tool's limit are raised (see the
  budget files). The make-game skill's description names "racing". "racing" and "racer" leave the
  list of genres the starter has no template for.

## Consequences

A made game has one script, and per tick the cars' work (the kit's, with a bot driver each). The
car's slots are placeholder shapes until art is made; a generated model's forward must be -Z.
Games made before keep their files; the starter digest moves because the interview lists a
thirteenth genre and seven lines were shortened.

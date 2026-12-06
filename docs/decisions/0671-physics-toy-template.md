# 0671: The physics toy template, and what a third template needed

Date: 2026-12-06. Status: accepted (package TPL-11). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics).

## Context

TPL-11 is the third starter template and the first test of AI-6's promise that a template is
its own folder plus one name in the registration line (decision 0663). A physics toy also
needed a choice the two grid templates never made: who moves the game, the script or the
engine's physics.

## Options

1. Script physics, like the platformer (the script integrates the ball): fully hand-tuned,
   but then the "hinges and springs" would be drawn animations, not bodies.
2. The engine's rigid bodies and joints (Rapier in `Dim2`): the seesaws, flaps and pads really
   move and push the ball; the script only pushes the ball and keeps score.
3. 3D physics with a perspective camera: nicer to look at, but steering a ball in depth with
   one stick is not a toy any more, and the course would need a second axis.

## Decision

Option 2, 2D side view. Template `physics` (`crates/marionette-starter/src/templates/physics/`):

- The course is a text map like the other templates (one tile one meter, readable in the
  brief): `_` planks, runs of `\` that become one sloped plank, `h` seesaws (hinge right of
  the middle with stops at 0 and -0.3 rad, so they rest level and tip once the ball is past
  the hinge), `|` flaps hanging on a hinge, `s` spring pads (a `Slider` joint keeps the pad
  vertical, a `Spring` joint from a fixed foot pushes it up against its stop), `#` walls. Every
  course has each kind; a spring sits in a walled pit three rows deep whose far wall reaches
  the next flat, so a weak throw falls back onto the pad instead of out of the course.
- Tuned numbers, all in CONFIG: gravity 12 m/s², ball radius 0.35, push 1.6 N (in the air
  too), top speed 6 m/s, spring stiffness 220 with a 0.15 m preload, pad restitution 0.2.
- Losing a life: falling below the map, or sitting low in a pit for three seconds. The ball
  comes back at rest on the last flat it rested on. A time limit as in the platformer.
- The autopilot holds 3 m/s, slows to 1.4 before a pit, aims at the pad while falling and
  leaves to the right after the throw. It won 56 of 56 sampled courses (every size and
  difficulty) on their first seed, so `game_make` rarely needs another seed.
- `examples/starter-physics` is a made game (handoff skill copies left out, they go stale in
  the repository), with stability modes `starter-physics` and `starter-physics-render` and
  reference image `examples/reference/starter-physics.png` (`starter.rs`, test 9).

What "one folder and one line" did not cover, fixed generically here:

- The pitch said "avoid {enemy}" and the README counted enemies for every template. Both now
  leave that out when the template has no `enemy` slot (`template::has_enemies`). Maze and
  platformer output is byte for byte as before.
- AI-11's test asked twice today's templates to keep every genre meaning inside the 800
  bytes. With three that cannot hold for any wording, and decision 0670 already says the later
  ones are named only. The test now asks today's to keep theirs and the size limits at twice
  and twelve times.
- The starter digest moves (`fe7dcf35b18df95c` to `c854c66f02a6d848`) only because the
  interview lists a third genre: with the template unregistered the old digest comes back.
  The make flow of a maze reads 6,870 bytes (was 6,566), a platformer 6,626 (was 6,305).

- The example is the first made game with a kit record in the repository. The secret scan
  read `"…/access.prefab.json": "<sha-256>"` as a key, so `.gitleaks.toml` allows a file name
  ending in `.json` or `.ts` mapped to a 64-digit hex hash, the shape of that record.

## Consequences

A made physics game is a scene of about 40 static and dynamic bodies and a dozen joints;
its tick cost is the stability mode's to watch. Joints and bodies come from scene components
only, so the template needed no engine change. Games made before keep their files; the
maze and platformer are unchanged.

# 0636: `observe_explain` returns the chain of facts behind one yes or no

Date: 2026-12-06. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3 (performance).

## Context

The lints (decision 0635) look at a scene before it runs. After a run an agent asks about one
entity: why is it not visible, not moving, not colliding, silent, not clickable, not
animating. Answering means reading several components, resources, files and the event log;
an agent does that in five to ten calls and often misses the one that matters.

## Options

1. A free-text explanation. Short to write, hard to test and to act on.
2. A fixed list of facts per question, checked in order on a snapshot of the world, each with
   its value; the first that fails is the `cause`, with a `fix`.
3. Step the world to watch it change. Changes a session, and the rules forbid that.

## Decision

Option 2: operation `observe_explain` (`crates/marionette-agent/src/explain.rs`) in the
`observe` group (core preset), on any `observe_*` target (a session, or a scene run `ticks`).

- Questions: `visible`, `moving`, `colliding`, `audible`, `clickable`, `animating`. Facts are
  named (`active`, `not_hidden`, `draws`, `file_exists`, `in_view`, `lit`, `time_runs`,
  `body_kind`, `input`, `speed`, `layers_meet`, `something_moves`, `not_tunnelling`,
  `touched`, `listener`, `played`, `node_size`, `on_screen`, `not_covered`, `action_read`,
  `clips`, `layers`, `weight`, `advancing`, ...). The chain stops at the first failure, so the
  answer stays short (under 2 KB; values cut at 80 characters).
- Facts read a snapshot through the lints' `lint::World`, so both agree on poses, views and
  layers, plus the event log (collisions, sounds). Nothing is stepped or written: a test holds
  a session's state hash equal across all six questions.
- Physics writes `Velocity` only on bodies that carry it, so `speed` is a fact only there.
  The engine refuses unknown clips at load and drops faded-out layers, so those causes show as
  a load error and as an empty layer list.
- The core listing limit went from 111,000 to 112,500 bytes and core lean from 63,000 to
  64,500 (decision 0657 asks for a record): the operation adds 1,827 and about 1,350 bytes.

## Consequences

`explain.rs` plants sixteen faults (hidden, switched off by a parent, behind the camera,
missing file, Fixed body, paused time, layers that never meet, no collider, missing sound,
volume 0, no listener, a covering button, a zero-size button, speed 0, weight 0) and checks
each cause, plus healthy twins. A new question is one method and its planted faults.

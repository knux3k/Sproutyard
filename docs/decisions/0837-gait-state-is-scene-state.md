# 0837: The gait's state is saved and hashed with the scene

Status: accepted. Roadmap package ANI-15, decision 0836.

## Problem

Stepping needs memory between ticks: the stride phase, the gait (its bands need the gait it
was in), each foot's planted point and its swing, and the last position and heading for the
speed. Kept as runtime only, a restored snapshot would replant every foot and start a new
stride, and two machines that restored at different ticks would pose differently.

## Decision

Component `AnimGaitState`, written by the engine every tick like `HandPoseState` (decision
0467): saved, hashed and restored with the scene. Its numbers come from `+ - * /`, `sqrt` and
`libm` on the tick, in scene-id order, so they are the same on every machine. Posing at load
(no tick) leaves a restored state as it is. The design plan (decision 0830) had it runtime;
a hashed component is simpler and makes snapshots exact.

## Cost

About 60 bytes plus 24 per foot per character in a snapshot.

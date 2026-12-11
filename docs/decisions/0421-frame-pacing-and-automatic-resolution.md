# 0421: Frame pacing and automatic resolution

Date: 2026-12-11. Status: draft. Focuses 3 (performance), 2 (AI-first). Roadmap package
FRM-8.

## Context

A game window presents as fast as the surface lets it. A player cannot cap the frame rate
or choose a sync mode, and when a scene gets heavier than the machine the frame rate drops
instead of the resolution. `RenderScale` (decision 0084) is set by hand.

## Decision

To be written with the build: a frame-rate cap and a sync mode as player settings, an
automatic render scale between two bounds that holds a target frame time in small steps,
and a counter of late frames. All of it is presentation and stays out of the state hash.

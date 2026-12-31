# 0980: Terrain and water in the web build, and a browser game that proves them

Status: accepted. Builds on 0588 (the `engine-web` crate), 0590 (the `web` package) and 0719
(fluids).

## Problem

A page could not play a game with editable ground or with the height-field fluid: `engine-web`
left both modules out, so such a scene failed on an unknown component. No proof game used
either of them, touch drawing, or state kept across a reload of the same scene.

## Decision

- `engine-web` carries `engine-terrain` and `engine-fluid` for every page, like its other
  modules. The module list of a page is one list, not a choice per game: one build serves all
  games, and a page of its own per game would be a second build to keep.
- Cost: the module grows to 26.8 MB (7.6 MB gzipped) from 23.8 MB (6.7 MB) at 0590, which
  includes everything else added since. `wasm-opt -Oz` takes a quarter off the file and nothing
  off the gzipped size, so it is not part of the build.
- `games/many-hands` is the proof: a time-loop garden made for a browser. Its days are strings of
  input samples kept in `engine.game`; each new day loads the same scene again and plays the
  strings through the code the player's own hand uses.
- Its page (`web/index.html`) carries the pack as base64 in a JSON file. Some static hosts serve
  unknown binary types only as downloads; text always loads. That costs a third of the pack's
  size (under 1 MB here) before compression.

## Checked

- `tests/alone.test.json` and `playthroughs/play.test.json` pin the state hashes and the outcome: one
  day alone wakes two of five trees, the third day of three wakes all five.
- The page starts and runs in headless Chromium with SwiftShader WebGPU, drawing to a plain
  texture: that Chromium cannot make a presentable WebGPU canvas image and drops the device.

## Known gap

A lost WebGPU device ends the page with a panic instead of a message or a new device.

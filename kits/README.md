# Kits

Tested gameplay parts a game adds with `kit_add` (decisions 0661, 0662; roadmap AI-5 and
`docs/ai/roadmap/kits.md`). Each folder mirrors a game's root: scripts and prefabs in
`scenes/kits/<name>/`, a test scene `scenes/kit-<name>.scene.json`, scenario tests and
reference images in `tests/`, and `kit.json` (under 1.5 KB) at the top.

To add a kit: build it in its folder with operations (`--project kits/<name>`), pin its tests
with `test_run`, list every file in `crates/marionette-agent/src/kits.rs`, add a stability
mode for its scene, and record the cost of 100 users in `kit.json`. The bar every kit meets is
in `docs/ai/roadmap/kits.md`, "Area rules".

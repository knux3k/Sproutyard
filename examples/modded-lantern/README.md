# Modded Lantern

A copy of the Lantern Keeper proof game that takes mods (SHP-7, decisions 0619 and 0620).
`marionette.json` turns mods on and lets a mod replace only `assets/generated/keeper.png`.

The sample mod `mods/night-garden` adds a level (`scenes/garden.scene.json`, a new maze) and
replaces the keeper's texture. Turn it on per player with the `mods` setting:

    {"format": "marionette.settings", "version": 1, "values": {"mods": ["night-garden"]}}

Without that setting the game runs exactly as Lantern Keeper does.

Two more sample packs show load order, data patches and the conflict report (SHP-11,
decision 0625). The game lists `scenes/main.scene.json` under `mods.tables`, so packs may
change single fields of it:

- `warm-floor` patches the floor's and the HUD's colours.
- `cool-hud` needs `night-garden` and patches the HUD's colour too.

With all three enabled, in any order, the load order is `night-garden`, `cool-hud`,
`warm-floor` (needs first, then ids), and `mods_check` names the HUD colour as the one
conflict, won by `warm-floor`.

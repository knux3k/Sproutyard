# Modded Lantern

A copy of the Lantern Keeper proof game that takes mods (SHP-7, decisions 0619 and 0620).
`marionette.json` turns mods on and lets a mod replace only `assets/generated/keeper.png`.

The sample mod `mods/night-garden` adds a level (`scenes/garden.scene.json`, a new maze) and
replaces the keeper's texture. Turn it on per player with the `mods` setting:

    {"format": "marionette.settings", "version": 1, "values": {"mods": ["night-garden"]}}

Without that setting the game runs exactly as Lantern Keeper does.

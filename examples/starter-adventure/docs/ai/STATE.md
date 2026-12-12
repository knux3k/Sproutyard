# State

What is true now. Not history (that is `docs/ai/sessions/`) and not reasons (that is
`docs/decisions/`). Change only the rows of the area you worked on, so parallel work merges
cleanly.

## Status per area

| Area | Status |
| --- | --- |
| Game | `Keys of the Old Keep` (adventure 3d): 9 gems, enemies in waves, seed 4311; the autopilot wins in 19.0 s. |
| Tests | `tests/autoplay.test.json` (the autopilot wins) and `tests/idle.test.json` (doing nothing does not win); `game_make` with `refresh` re-pins both. |

## UNVERIFIED

Things written or assumed but not checked, each with what would check it. Remove a line when
it is checked.

- Some art is still a placeholder shape (`assets/generated/*.recipe.json`); check by running `sproutyard generate run` and then `game_make` with `refresh`.

## Next

The few most useful next pieces of work, most useful first. Claim one before starting it.

- Nothing yet.

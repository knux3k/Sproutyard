# Rollback play for fast action (decisions 0566 to 0568)

Lockstep makes every player feel the round trip to the host. Rollback runs each player's own
input at once, guesses the others' ("no change": their actions keep their last values) and, when
a guessed tick turns out wrong, restores that tick's checkpoint and runs again. Fixed roster:
no late join, watchers or host migration (lockstep has those).

## Check a scene

`sproutyard op net_simulate '{"scene":"scenes/main.scene.json","mode":"rollback","players":2,"ticks":3600,"actions":["move_x","jump","attack"],"link":{"latency_ms":120,"loss":0.02}}'`

- `all_equal` true and `desyncs` empty: every player confirmed every tick with equal hashes.
- `rollback`: `rollbacks_per_second`, `mean_depth`, `max_depth` (ticks), `rerun_ticks_per_second`
  (extra ticks the sim runs), `stalls` (waits at `max_rollback`), `sync_waits`.
- `rollback.warnings`: scripts with top-level `let`/`var` (script.module_state). A restore
  starts the file again and loses that state, so peers drift apart. Move it to `self.state`.
- An input delay of 1 to 3 ticks trades felt delay for fewer, shallower rollbacks;
  `max_rollback` (default 12) is how far a player may run ahead of what it knows.
- Pass `actions` when the scene's action map names per-player actions (`p0.move_x`) for
  players sharing one keyboard.

## Wire it in Rust

- Every player: `engine_net::RollbackSession::new(cfg, my_slot, &peers, sim.tick())` and
  `engine_net::RollbackSim::new(&sim, &session)`. Each fixed step: `session.poll(t, now)`,
  `session.set_local(&values)`, `driver.step(&mut sim, &mut session, t)`, `session.flush(t)`,
  then drain `session.event()` (`engine_net::RollbackEvent`: a desync, a lost player who ends
  or pauses the match, a refused version).
- `session.confirmed()`: ticks below it are final everywhere.
- Present events once with `engine_net::EffectFeed`: predicted plays at once and lists ids to
  cancel when a rollback took an event back (swings, sparks, footsteps); confirmed plays only
  final ticks (score, announcer). Call `feed.update(sim.events(), session.confirmed())` after
  each step.
- Checkpoints: `Sim::checkpoint` and `Sim::rewind` (about 0.4 ms and 4 ms for 1,000 entities
  with physics, release; same run only). Saves keep the full snapshot. A module whose state
  only grows overrides `Module::checkpoint` and `Module::rewind`.

## Example

The engine's duel example: two fighters, `p<slot>.move_x`, `p<slot>.jump`, `p<slot>.attack`
(`hit` and `swing` events). Stability mode `rollback-duel` (mode field `rollback` with
`every` and `depth`) rewinds it 8 ticks every 4 ticks.

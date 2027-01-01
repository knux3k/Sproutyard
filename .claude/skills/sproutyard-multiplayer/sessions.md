# Sessions from the game's own menus (decision 0817)

Host, join by code, leave, come back and play on when the host leaves, in a window or a headset.
Everything is in `engine-sdk` with the cargo feature `netplay`; the `session-game` example in
the engine's repository is a whole game to copy.

## One function

```rust
fn menu() -> SessionFn {
    Box::new(|world, session| {
        while let Some(news) = session.news() { /* joined, left, host changed, ended: why */ }
        let Some(a) = session.actions(world) else { return }; // this player's own presses
        let (host, leave) = (a.just_pressed("host"), a.just_pressed("leave"));
        if host { session.host(HostAt::Relay("relay.example:7777".into()), SessionOptions::default()); }
        if leave { session.leave(); }
    })
}
Engine::builder().module(MyModule).sessions(menu).build()
```

It runs after every tick. It reads the world and cannot change it: in a session the world is
everybody's. Buttons, pads and controllers reach it as actions.

- `session.host(HostAt::Relay(addr), options)`: a room on a relay (`join-code.md`); the code is
  `session.code()`. `HostAt::Address("0.0.0.0:7777")` for a home network.
- `session.join(JoinAt::Code { relay, code }, options)` or `JoinAt::Address(addr)`; `watch` the same
  without a slot. The host's world replaces this one.
- `session.leave()`, and `session.rejoin()` into the same slot with what is going on now.
- `session.players()`: slot, name, and which is `here`. Names are what players typed: show them,
  never trust them.
- When the host goes, the lowest slot hosts on by itself (`SessionNews::HostChanged`).
- `SessionNews::OutOfStep` is a bug: `desync.md`. The host may call `session.resync(slot)`.
- `engine_sdk::SessionOptions`: `name`, `max_players`, `actions` that travel (empty: the whole action map) and
  `streams` for hand poses. Every machine uses the same `actions` and `streams`.

## In the shared world

- Gameplay reads `p<n>.<action>` and the `NetPlayers` resource, in a session as alone: let slot 0
  also take the plain names, which are 0 while a session plays.
- Show `{setting:session.status}`, `{setting:session.code}`, `{setting:session.players}` and
  `{setting:session.problem}` in any `UiText`. They are this machine's own and in no hash.
- Keep what one player sees (a menu, a camera) out of hashed components, or key it by slot.
- The host saves and loads; a guest's quick save and load are refused. Text typed in a session is
  not sent.

## Test it

- The run's report has `session`: slot, shared ticks and, at the host, hashes compared and how many
  differed (must be 0).
- No screen: `Session::advance(&mut sim, now_us, &mut menu)` in a loop, one process for each player
  (`tests/sessions.rs` of the example); window and headset: its `tests/live.rs`.

## Without the session type

With `engine_net::Host` and `engine_net::Client` on a transport of your own, each fixed step:

- Host: `poll`, `set_local`, `next_frame`, `apply_frame` then `Sim::step`, `record_hash` when
  `should_hash`, `provide_snapshot` when `needs_snapshot`, `flush`.
- Client: `poll`, `set_local`, run `frames_due` frames the same way, `flush`; on
  `SessionEvent::Welcomed` with a snapshot, `restore_snapshot` first.

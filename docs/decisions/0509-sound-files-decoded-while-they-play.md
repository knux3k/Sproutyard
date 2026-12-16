# 0509: Sound files decoded while they play

Date: 2026-12-16. Status: accepted (roadmap AST-7, the pending streaming part; a number lent
by the audio area). Amends the streaming part of 0551. Focuses 1 (modularity), 3
(performance).

## Context

Decision 0551 added `"streaming": true` to a sound's sidecar but no loader read it: every
sound file was decoded whole before it played. A three-minute OGG of music is about 3 MB on
disk and about 60 MB as decoded frames, and decoding it whole stalls the frame that first
plays it.

## Decision

- The player keeps a `Clip` per file (`engine_audio::clip`): `Decoded` (kira's
  `StaticSoundData`, as before) or `Streamed` (the encoded bytes in one shared array and the
  length read from the header). A streamed play gives kira a cursor over the shared bytes and
  kira decodes on its own thread; nothing is copied per play. The same code serves voices,
  sound fields and music stems.
- Only the device player streams. The offline mixdown (and any other backend, unless the
  caller asks with `Player::set_stream_files`) decodes whole even when the sidecar says
  stream: kira's decoder thread runs in real time, and a render faster than real time would
  outrun it, so the mixdown would differ from run to run. The sound is the same; only memory
  and load time differ.
- The audio crate reads only the `streaming` field of the sidecar, not the whole format of
  `engine_assets::import_settings`, so the audio module does not pull in the image and model
  loaders. `asset_check` still checks the whole file. A sidecar that cannot be read, or whose
  `streaming` is not a boolean, is a problem naming the sidecar and the sound is not played.
- A file is opened once when loaded, so a file kira cannot decode is refused then, not when it
  first plays; a decode error later in the file is reported by `Player::update`.
- Built-in and `bank:` sounds are never streamed: they are made in memory.
- The web build decodes every file whole: kira has no streaming on WebAssembly (it needs a
  decoder thread), so the streamed variants are compiled out there.

## Consequences

A streamed sound starts after kira's decoder fills its first buffer (milliseconds), and
seeking a looping stream costs a decoder seek; mark long music and ambience, not short
effects. Hot reload re-reads a streamed file like any other.

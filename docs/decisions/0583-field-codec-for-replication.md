# 0583: Field codec for replication: registry values as compact bytes against a baseline

Date: 2026-12-16
Status: accepted (roadmap package NET-11; design in decision 0569, section 3)

## Problem

Server-authoritative play (decision 0569) sends component values to every guest many times a
second. The scene text is JSON and far too large, and a hand-written codec per type would need
code for every game type. Decision 0569 fixed the scheme (a change mask per field, integer
differences, float bits XORed, quantised `Transform`, bounded decoders); this record fixes the
bytes, the limits and the list a game writes.

## Decision

- **One module, `engine_net::fields`.** A `ReplicationList` (JSON `{"types": [{"name": ...,
  "steps": {"field.path": step}}]}`) is checked against the registry once and compiled into a
  `FieldCodec`, which encodes and decodes values of its types by their place in the list. The
  codec holds only static reflection data, so it is built once per session. It knows nothing
  about entities, packets or channels: NET-12 frames its output.
- **Walk the reflection data, not the value.** Encoder and decoder follow the type's
  `TypeInfo`, so the decoder needs no value to know the shape, and a type with a shape the
  codec cannot send is refused when the list is built (`net.fields.unsupported`), never while
  playing. Every type the example, kit and starter scenes use passes (226 types with every
  optional module).
- **Bytes per kind.** Struct-like values: against a baseline a change mask (`var`, one bit per
  field, so an unchanged value is one byte), then the changed fields; whole, every field.
  Integers: the zig-zag `var` of the difference, wrapping in the type's own width (so `u8`
  255 to 0 is one byte). Floats: the `var` of the XOR of their bits with the baseline's (exact,
  including -0.0 and NaN), four or eight raw bytes when whole. `bool` a byte, `char` a `var`,
  text its length and UTF-8. Lists: length, then each item against the baseline's item at the
  same place. Arrays: items only. Enums and `Option`: the variant index, then fields against the
  baseline's when the variant is the same. Maps and sets: whole when changed, keys must be plain
  values (numbers, `bool`, `char`, text), which is checked when the list is built because a
  decoded key must hash. Kinds without their own mask (enums, lists) get a one-byte "changed"
  flag at the top, so every unchanged value is one byte.
- **`Transform`** as decision 0569 says: a one-byte mask (moved, turned, scaled); translation
  as three zig-zag differences of 1/1024 m step counts; rotation "smallest three" in 48 bits
  (2 bits for the largest component, 15 for each other, codes 0 to 32,766 so an unturned axis
  comes back exactly 0); scale as XORed bits, written only when it is not 1 (whole) or changed.
  A zero or non-finite rotation is sent as no turn, a non-finite translation as 0.
- **Canonical quantised values.** The sender encodes `count(x) = round(f32(round(x/step) *
  step) / step)` for both the value and the baseline, and the rotation code packed, unpacked and
  packed again. The receiver holds the decoded value, whose canonical count or code is the same
  number (tested over 200,000 rotations, near-ties included). So the server can keep its exact
  values as baselines, a guest's copy agrees with it, and a value equal to the one the guest
  holds is "unchanged" from either side.
- **A game's own steps** go in the list by field path (`aim`, `aim.x`, `0` for a tuple field;
  lists are passed through, so `points.x` is every item's `x`; a map's float values may take a
  step too). Every float at or under the path is sent as a step count. Codes: `bad_step` (not
  finite, or 0 or less), `step_field` (no such field, no float under it, or on `Transform`).
- **Limits, part of the format** (`fields::VERSION` 1): 64 types per list, 64 fields per
  struct, tuple or variant (the mask is a `u64`), 4,096 items per list, map or set, 64 KiB
  of text (packed state such as a fluid grid's chunks is text), nesting 16, 65,536 values in
  one encoded value. The encoder refuses what the decoder would refuse, so a sender finds out
  first. `var`s longer than ten bytes or past 64 bits, a mask naming a missing field, a difference wider than its integer, a bad `bool`, `char`,
  UTF-8, variant or rotation are errors, never panics.

## Alternatives

- **Serde through the reflection serializer into a binary format** (bincode-like): no
  baselines, no masks, floats always four bytes; the delta and quantisation rules would need a
  second walk anyway. Rejected.
- **A derive macro or hand-written codec per type**: faster, but every game type needs code
  (decision 0569 rejected it); a hot type can still get one behind `FieldCodec` later, as
  `Transform` has.
- **Quantised copies of every baseline on the server**: the canonical count makes them
  unneeded, and the server keeps one kind of value.
- **Per-item change masks for lists**: a 4,096-bit mask costs more than one byte per
  unchanged item for short lists, which is what components hold; items against items is
  simpler and one byte for an unchanged plain item.

## Consequences

- NET-12 frames values with a type index and an entity id, keeps baselines per guest and
  calls `FieldCodec::same` to skip unchanged components. `GameData` (decision 0365) carries all
  of an entity's declared components, so listing it replicates them.
- Measured on the cloud container (release): 1,000 moving `Transform`s against their
  baselines in the budget `replication_field_budgets` (`engine_budgets`), at most 0.15 ms and
  15 bytes each.
- Proofs: `fields::tests` (every kind, steps, limits, codes), `engine-agent --test
  replication_fields` (every scene type, whole, unchanged in one byte, against another value;
  `GameData`), `engine-net --test hostile` (10,000 cases in the gate, 100,000 in
  `a_hundred_thousand_hostile_values`, the list's JSON).
- Focuses: modularity (any registered type, no code per type, a list per game); tokens (one
  small JSON list with stable codes); performance (one-byte unchanged values, a `Transform`
  path that allocates nothing beyond its output, a stated time budget).

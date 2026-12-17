# 0766: The `self.state` accessor is shared; patches skip the key check

Date: 2026-12-17. Status: accepted. Amends decision 0733. Focus 3 (performance).

## Context

The `script_budgets` check of 1,000 scripts that move their entity was over its 18 ms budget
(19.7 ms). Timed per entity: making a `state` descriptor with two new closures every turn
cost about 1.9 us, and `convert::patch` asked for each key twice (a `has` and a `get`).

## Decision

- One `state` accessor is made when the prelude runs and shared by every turn. A turn's state
  text and whether it was touched live in that turn's object, found from the entity through a
  `WeakMap`. The accessor finds the entity as the first registered object on `this`'s
  prototype chain, so `Object.create(self).state` and `Reflect.get(self, "state", o)` work as
  before.
- `convert::patch` reads each key once; a missing key and a key set to `undefined` both read
  `undefined` and both decline, as before.

## Consequences

- Reaching `state` through a Proxy around the entity now throws `script.state_receiver`
  instead of reading or writing the entity's state (a closure over the entity used to hide the
  Proxy). No engine script or example does this.
- An entity kept past its turn holds that turn's object (its timers and module reference), not
  only its state text, until it is collected.
- 1,000 moving scripts: 17.3 to 17.9 ms; an empty update 4.5 -> 3.5 ms.

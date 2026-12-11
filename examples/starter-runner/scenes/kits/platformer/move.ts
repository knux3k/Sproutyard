// Kit `platformer` (KIT-7): the movement rules of a side-view platformer, as one function
// over plain numbers. No engine calls here: `platformer.ts` feeds it from a character
// controller, and a game with its own collision (a tile map it walks itself) calls `step`
// directly, once per tick, before it moves its body by `vx`, `vy`.
//
// The rules: run with acceleration; jump with variable height (letting go while rising cuts
// the jump once); a grace after leaving a ledge (coyote time); a jump pressed slightly early
// still counts (buffer); wall slide; wall jump; dash. A feature whose number is 0 is off.
// Units are metres and seconds; one tile is one metre.

export interface Params {
  /** Top running speed. */
  run_speed: number;
  /** Speed gained or lost per second towards the wanted speed, on the ground and in the air. */
  accel_ground: number;
  accel_air: number;
  /** Upward speed at the start of a jump. */
  jump_speed: number;
  gravity: number;
  /** Fastest fall. */
  max_fall: number;
  /** Rising speed is multiplied by this when jump is let go early (1 = fixed height). */
  jump_cut: number;
  /** A jump still starts this long after walking off a ledge. */
  coyote_seconds: number;
  /** A jump pressed this long before landing starts on landing. */
  buffer_seconds: number;
  /** Fastest fall while pushing into a wall in the air (0 = no wall slide). */
  wall_slide_speed: number;
  /** Speed away from and up a wall on a wall jump (wall_jump_y 0 = no wall jump). */
  wall_jump_x: number;
  wall_jump_y: number;
  /** Steering is ignored this long after a wall jump, so the jump carries away from the wall. */
  wall_jump_lock_seconds: number;
  /** Dash speed along the facing (0 = no dash), how long it lasts and how many before
   *  touching ground or a wall again. */
  dash_speed: number;
  dash_seconds: number;
  dashes: number;
}

/** The tuned defaults. Jump held: apex after 0.41 s at 2.6 m; tapped: about 0.8 m. */
export const DEFAULTS: Params = {
  run_speed: 6.5,
  accel_ground: 60,
  accel_air: 30,
  jump_speed: 13,
  gravity: 32,
  max_fall: 18,
  jump_cut: 0.55,
  coyote_seconds: 0.1,
  buffer_seconds: 0.1,
  wall_slide_speed: 2.5,
  wall_jump_x: 7,
  wall_jump_y: 12,
  wall_jump_lock_seconds: 0.15,
  dash_speed: 18,
  dash_seconds: 0.15,
  dashes: 1,
};

/** Movement state. Keep it in `self.state` so saves, replays and hashes see it. Counters are
 *  in ticks. `did` names what started this tick: "", "jump", "wall_jump" or "dash". */
export interface Move {
  vx: number;
  vy: number;
  face: number;
  coyote: number;
  buffer: number;
  cut: boolean;
  /** Side of the wall last touched in the air (-1 left, 1 right) and ticks it still counts. */
  wall: number;
  wall_coyote: number;
  lock: number;
  dash: number;
  dashes: number;
  did: string;
}

/** This tick's controls: `x` steering (-1..1), `held` jump held, `pressed` jump went down
 *  this tick, `dash` dash went down this tick. */
export interface Pad {
  x: number;
  held: boolean;
  pressed: boolean;
  dash: boolean;
}

/** What the body touched after last tick's move: standing on ground, a wall at a side
 *  (-1, 0, 1), a ceiling above. */
export interface Touch {
  ground: boolean;
  wall: number;
  ceiling: boolean;
}

/** Parameters with every missing one taken from `DEFAULTS`. */
export function params(p?: Partial<Params>): Params {
  return { ...DEFAULTS, ...(p ?? {}) };
}

export function fresh(): Move {
  return { vx: 0, vy: 0, face: 1, coyote: 0, buffer: 0, cut: false, wall: 0, wall_coyote: 0, lock: 0, dash: 0, dashes: 0, did: "" };
}

const ticks = (seconds: number, dt: number) => Math.round(seconds / dt);

/** Advances `m` by one tick: new `vx`, `vy` (gravity applied) for the body to move by. */
export function step(m: Move, pad: Pad, t: Touch, P: Params, dt: number): void {
  m.did = "";
  // What the body ran into stops it: ground and ceiling stop vy.
  if ((t.ground && m.vy < 0) || (t.ceiling && m.vy > 0)) m.vy = 0;
  if (t.ground || t.wall !== 0) m.dashes = P.dashes;

  // A dash runs its course: fixed speed along the facing, no gravity, no steering. A wall
  // ahead ends it.
  if (m.dash > 0 && t.wall === m.face) m.dash = 1;
  if (m.dash > 0) {
    m.dash -= 1;
    m.vx = m.face * P.dash_speed;
    m.vy = 0;
    if (m.dash === 0) m.vx = m.face * Math.min(P.dash_speed, P.run_speed);
    return;
  }

  // Run with acceleration towards the wanted speed (not while a wall jump carries).
  if (m.lock > 0) m.lock -= 1;
  else {
    const target = pad.x * P.run_speed;
    const accel = (t.ground ? P.accel_ground : P.accel_air) * dt;
    m.vx = m.vx < target ? Math.min(m.vx + accel, target) : Math.max(m.vx - accel, target);
    if (pad.x !== 0) m.face = pad.x > 0 ? 1 : -1;
  }

  // Grace after a ledge, early presses kept for a moment.
  m.coyote = t.ground ? ticks(P.coyote_seconds, dt) : Math.max(m.coyote - 1, 0);
  m.buffer = pad.pressed ? ticks(P.buffer_seconds, dt) : Math.max(m.buffer - 1, 0);
  if (P.wall_jump_y > 0) {
    if (!t.ground && t.wall !== 0) {
      m.wall = t.wall;
      m.wall_coyote = ticks(P.coyote_seconds, dt);
    } else m.wall_coyote = t.ground ? 0 : Math.max(m.wall_coyote - 1, 0);
  }
  if (m.buffer > 0 && m.coyote > 0) {
    m.vy = P.jump_speed;
    m.buffer = 0;
    m.coyote = 0;
    m.cut = false;
    m.did = "jump";
  } else if (m.buffer > 0 && m.wall_coyote > 0) {
    m.vy = P.wall_jump_y;
    m.vx = -m.wall * P.wall_jump_x;
    m.face = -m.wall;
    m.buffer = 0;
    m.wall_coyote = 0;
    m.lock = ticks(P.wall_jump_lock_seconds, dt);
    m.cut = false;
    m.did = "wall_jump";
  }
  // Letting go of jump while rising cuts the jump short (once per jump).
  if (!pad.held && m.vy > 0 && !m.cut) {
    m.vy *= P.jump_cut;
    m.cut = true;
  }

  if (P.dash_speed > 0 && pad.dash && m.dashes > 0) {
    m.dashes -= 1;
    m.dash = ticks(P.dash_seconds, dt);
    m.lock = 0;
    m.vx = m.face * P.dash_speed;
    m.vy = 0;
    m.did = "dash";
    return;
  }

  // A wall stops speed into it (pushing on would only rub along it).
  if (t.wall !== 0 && m.vx * t.wall > 0) m.vx = 0;
  m.vy = Math.max(m.vy - P.gravity * dt, -P.max_fall);
  // Pushing into a wall while falling slides down it slowly.
  if (P.wall_slide_speed > 0 && !t.ground && t.wall !== 0 && pad.x * t.wall > 0 &&m.vy < -P.wall_slide_speed) {
    m.vy = -P.wall_slide_speed;
  }
}

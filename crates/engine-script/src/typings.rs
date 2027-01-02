//! `sproutyard.d.ts`: TypeScript declarations for scripts, generated from the schema, so
//! component types in scripts cannot drift from the engine. Global declarations (no
//! imports needed); check scripts with `tsc --noEmit --strict` next to this file.

use engine_core::Registry;
use serde_json::Value;
use std::fmt::Write;

fn doc(out: &mut String, indent: &str, text: Option<&str>) {
    if let Some(t) = text.filter(|t| !t.is_empty()) {
        let _ = writeln!(
            out,
            "{indent}/** {} */",
            t.replace("*/", "* /").replace('\n', " ")
        );
    }
}

/// TypeScript type for one JSON Schema node (the subset `engine_core::schema` emits).
fn ty(s: &Value, indent: &str) -> String {
    if let Some(r) = s.get("$ref").and_then(Value::as_str) {
        return r.rsplit('/').next().unwrap_or("unknown").to_string();
    }
    if let Some(c) = s.get("const") {
        return c.to_string();
    }
    if let Some(alts) = s
        .get("oneOf")
        .or_else(|| s.get("anyOf"))
        .and_then(Value::as_array)
    {
        let parts: Vec<String> = alts.iter().map(|a| ty(a, indent)).collect();
        return parts.join(" | ");
    }
    if let Some(e) = s.get("enum").and_then(Value::as_array) {
        return e.iter().map(Value::to_string).collect::<Vec<_>>().join(" | ");
    }
    match s.get("type") {
        Some(Value::Array(types)) => types
            .iter()
            .map(|t| ty(&serde_json::json!({ "type": t }), indent))
            .collect::<Vec<_>>()
            .join(" | "),
        Some(Value::String(t)) => match t.as_str() {
            "number" | "integer" => "number".into(),
            "string" => "string".into(),
            "boolean" => "boolean".into(),
            "null" => "null".into(),
            "array" => match (s.get("prefixItems").and_then(Value::as_array), s.get("items")) {
                (Some(items), _) => format!(
                    "[{}]",
                    items.iter().map(|i| ty(i, indent)).collect::<Vec<_>>().join(", ")
                ),
                (None, Some(items)) => format!("Array<{}>", ty(items, indent)),
                _ => "unknown[]".into(),
            },
            "object" => object(s, indent),
            _ => "unknown".into(),
        },
        _ => "unknown".into(),
    }
}

fn object(s: &Value, indent: &str) -> String {
    let props = s.get("properties").and_then(Value::as_object);
    match props {
        Some(props) if !props.is_empty() => {
            let inner = format!("{indent}  ");
            let required: Vec<&str> = s
                .get("required")
                .and_then(Value::as_array)
                .map(|r| r.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut out = String::from("{\n");
            for (k, v) in props {
                doc(&mut out, &inner, v.get("description").and_then(Value::as_str));
                let opt = if required.contains(&k.as_str()) { "" } else { "?" };
                let _ = writeln!(out, "{inner}{k}{opt}: {};", ty(v, &inner));
            }
            out.push_str(indent);
            out.push('}');
            out
        }
        _ => match s.get("additionalProperties") {
            Some(v @ Value::Object(_)) => format!("Record<string, {}>", ty(v, indent)),
            _ => "Record<string, never>".into(),
        },
    }
}

const ENGINE_API: &str = r#"
/** A point or direction in meters (2D uses x and y). */
type Vec3 = { x: number; y: number; z: number };
type DeepPartial<T> = T extends object ? { [P in keyof T]?: DeepPartial<T[P]> } : T;
/** A shape for `engine.overlap` and `engine.shapeCast`, sizes in meters (capsules and
 *  cylinders lie along Y). */
type QueryShape =
  | { Ball: { radius: number } }
  | { Cuboid: { half_extents: [number, number, number] } }
  | { Capsule: { half_height: number; radius: number } }
  | { Cylinder: { half_height: number; radius: number } };
/** Which colliders a query sees. `layers` is a `CollisionLayers.member` bit mask (0 or
 *  omitted: every layer). */
interface QueryOptions {
  layers?: number;
  exclude?: Entity | number;
  skipSensors?: boolean;
  /** Overlap and shape cast only: quaternion, default upright. */
  rotation?: { x: number; y: number; z: number; w: number };
}
/** What `engine.raycast` hit. */
interface RayHit {
  entity: Entity;
  /** Meters along the ray. */
  distance: number;
  point: Vec3;
  normal: Vec3;
  /** Set when a solid cell of a tile map was hit: `entity` is the map and this names the
   *  cell (layer, column, row from the top). */
  tile?: { layer: number; x: number; y: number };
}
/** A part of a full character, as `engine.bodyPick` found it. */
interface BodyPart {
  /** Its place in the crowd's part library, and the layer there: 0 the body's own, 1 worn
   *  under, 2 worn over. */
  place: string;
  layer: number;
  /** The byte the body has there (`bodyParts`) and that variant's name (0: its surface). */
  byte: number;
  variant: string;
  /** Metres along the ray, or from the point. */
  distance: number;
  point: Vec3;
  normal: Vec3;
}
/** A part `engine.bodyEase` holds off its body. */
interface HeldPart {
  place: string;
  layer?: number;
  /** Metres out of the body (a sleeve: along the limb). */
  lift?: number;
  /** Metres from there in the world: where a hand has it. */
  shift?: Vec3;
  /** How strongly its edges shine, 0 to 1. */
  mark?: number;
}
/** Options of `engine.debug.*`. */
interface DebugOptions {
  color?: [number, number, number, number?];
  frames?: number;
}
/** A ray from `engine.screenRay`; `direction` has length 1. */
interface ScreenRay {
  origin: Vec3;
  direction: Vec3;
}
/** Where `engine.worldToScreen` puts a point: `x`, `y` as the pointer counts them, `depth`
 *  along the view direction, `inFront` when the point is before the camera's near plane. */
interface ScreenPoint {
  x: number;
  y: number;
  depth: number;
  inFront: boolean;
}
/** The entity a hook runs for, or one found with `engine.entity` / `engine.query`. */
interface Entity {
  /** Stable scene id. */
  readonly id: number;
  /** Scene name (`entity_create` name, or the name given to `engine.spawn`), or null. */
  readonly name: string | null;
  /** Per-entity script state. Saved after every turn (component `ScriptState`), so it survives
   *  snapshots and is part of the state hash. Plain JSON values only. On `self` it is
   *  writable; on any other entity it is a read-only copy as of that entity's last finished
   *  turn, and writing throws `script.read_only_state`. */
  state: Record<string, any>;
  /** A copy of the component, or `undefined` if the entity does not have it. */
  get<K extends keyof Components>(name: K): Components[K] | undefined;
  /** Adds or replaces the component. Throws `script.bad_value` if the value does not fit. */
  set<K extends keyof Components>(name: K, value: Components[K]): void;
  /** Changes some fields of a component: plain objects merge field by field, arrays and
   *  other values replace. Checked like `set`; throws `script.no_component` without it. */
  patch<K extends keyof Components>(name: K, partial: DeepPartial<Components[K]>): void;
  has(name: keyof Components): boolean;
  /** Plays a clip of this entity's animated `Model`, cross-fading other clips out over
   *  `fade` seconds (default 0.2). Changes the `Animator` component, like `anim_play`.
   *  Throws `anim.unknown_clip` for a clip the model does not have. */
  playClip(clip: string, options?: { fade?: number; speed?: number; looping?: boolean }): void;
  /** Sets one clip's blend weight (e.g. walk 0.7 + run 0.3) without touching other clips. */
  blendClip(clip: string, weight: number, options?: { fade?: number; speed?: number; looping?: boolean }): void;
  /** Fades out one clip, or every clip when `clip` is omitted. */
  stopClip(clip?: string, options?: { fade?: number }): void;
  /** Steers blend space `space` (see `anim_space`) to parameter (x, y), gliding at `rate`
   *  units per second when given. Play the space with `playClip(space)`. */
  setBlend(space: string, x: number, y?: number, options?: { rate?: number }): void;
  /** Plays a clip on overlay `name` over the base pose: only `mask` bones (with children),
   *  replacing them or `additive`, at strength `weight` (default 1). Like `anim_overlay`. */
  playOverlay(name: string, clip: string, options?: { weight?: number; mask?: string[]; additive?: boolean; fade?: number; speed?: number; looping?: boolean }): void;
  /** Fades overlay `name` out. */
  stopOverlay(name: string, options?: { fade?: number }): void;
  /** Plays clip `clip` of this entity's `SpriteAnim` from now (a clip already playing goes
   *  on unless `restart`); `speed` and `looping` replace the component's when given. An event
   *  `sprite_anim_done` follows the end of a clip that does not loop. Throws
   *  `script.no_component` without `SpriteAnim`, `script.bad_value` for an unknown clip. */
  playSprite(clip: string, options?: { speed?: number; looping?: boolean; restart?: boolean }): void;
  /** Sets parameter `name` of this entity's `AnimGraph` (a number, or a boolean for a bool
   *  parameter); the graph acts on it in this tick's animation step.
   *  Throws `anim.unknown_param` for a name the graph does not have. */
  setParam(name: string, value: number | boolean): void;
  /** Sets trigger `name` of this entity's `AnimGraph` for this tick (e.g. "jump"). */
  trigger(name: string): void;
  /** The current state of the graph's first layer, or of `layer`; null without a graph or
   *  before its first step. The whole picture is the `AnimGraphState` component. */
  animState(layer?: string): string | null;
  /** On an entity with `Hand`: take `target` (it must have `Grabbable`; reach does not
   *  apply) in this tick's hands step, and hold it until `release()` whatever the grip does.
   *  What the hand points at and holds is in its `HandTarget` and `HandState` components;
   *  its touch, grab, strain, impact and release arrive next tick as `onMessage` with kind
   *  `hand_touch` ... `hand_release` (detail: `kind` of what was under the hand, `point`,
   *  `strength`; `hand_grab` adds `grabbed` and `target`). With `HandGestures`, gestures
   *  arrive the same way as kind `hand_gesture` (detail `name`, `stage` "begin" | "more" |
   *  "done", `strength`, `kind`, `point` and the gesture's own fields). */
  grab(target: Entity | number): void;
  /** On an entity with `Hand`: let go, throwing with the hand's motion. */
  release(): void;
  /** Same as `engine.destroy(this, seconds)`: takes the entity's children with it. */
  destroy(seconds?: number): void;
  /** True when the entity's `Tags` list has `tag` (Unity `CompareTag`, Unreal `ActorHasTag`). */
  hasTag(tag: string): boolean;
  /** The entity this one follows through `ChildOf`, or null (Unity `transform.parent`). */
  readonly parent: Entity | null;
  /** The entities whose `ChildOf.parent` is this one, in id order (Unity `GetChild`,
   *  `childCount`). Direct children only; walk `children` again for grandchildren. */
  readonly children: Entity[];
  /** False while this entity or a parent (`ChildOf`) is switched off (Unity
   *  `activeInHierarchy`). An off entity gets no turn, body, sound, drawing or UI. */
  readonly active: boolean;
  /** Switches the entity off (adds `Inactive`) or back on (Unity `SetActive`). Takes effect
   *  after the script stage, when `onDisable` / `onEnable` run. A child with its own
   *  `Inactive` stays off when its parent comes on. */
  setActive(on: boolean): void;
}

/** A message from `engine.send`. `from` is the sender's id (it may be gone by now). */
/** Which crowd rows a call applies to: every condition given must hold. */
interface CrowdFilter { goal?: number; kind?: number; tag?: number; near?: [number, number, number, number] }
interface CrowdRow {
  position: Vec3;
  velocity: Vec3;
  status: "waiting" | "moving" | "arrived" | "blocked" | "out";
  goal: number;
  kind: number;
  tag: number;
  data: [number, number];
  band: number;
  /** Times its kind's speed (`crowdPace`). */
  pace: number;
}
/** Which scatter rows a call applies to: every condition given must hold. `near` is world
 *  x, z and a radius across the ground; `cells` is a range of cell indexes. */
interface ScatterFilter { item?: number; stage?: number; near?: [number, number, number]; cells?: [number, number] }
/** A copy of a `Scatter` with a `ScatterState` (decision 0581), in world space. */
interface ScatterRow {
  scatter: number;
  /** Lasts across saves, and across a take and a put. */
  row: number;
  item: number;
  stage: number;
  /** Stage passes the row has aged at its stage. */
  age: number;
  /** The two whole numbers the game keeps on the row. */
  data: [number, number];
  position: Vec3;
  turnDegrees: number;
  scale: number;
  cell: number;
  /** From the point or the ray's origin, metres. */
  distance: number;
}

interface Message {
  from: number;
  kind: string;
  detail: any;
}
/** An event of the engine's log, as `onEvent` hears it (decision 0367). */
interface EngineEvent {
  kind: string;
  tick: number;
  /** The entity that emitted it (a script's own id for `engine.emit`), if any. */
  entity: number | null;
  other: number | null;
  detail: any;
}
/** A clip event: playback passed mark `name` at `time` s of `clip` on the previous tick.
 *  Marks live in the model's `*.animevents.json`. `entity` is the animated entity. */
interface AnimEvent {
  entity: number;
  name: string;
  clip: string;
  time: number;
  /** The clip's weight in the pose (0..1): skip faint ones during cross-fades. */
  weight: number;
}
/** What a script module exports. Only `update` is required. Hooks for one entity run in
 *  this order each tick: `start` (first tick only), `onCollisionEnter`, `onCollisionExit`,
 *  `onTriggerEnter`, `onTriggerExit`, `onAnimEvent`, `onMessage` (once per waiting message, in the order
 *  sent), `onEvent` (once per event heard), due timers, `update`. Entities run in id order.
 *  After every entity's turn, entities marked by `engine.destroy` and their children get
 *  `onDestroy` (id order) and are removed. */
interface ScriptHooks {
  /** Once, on the first tick this entity runs (Unity `Start`, Unreal `BeginPlay`). */
  start?(self: Entity): void;
  /** Every fixed tick (Unity `Update` and `FixedUpdate`, Unreal `Tick`). */
  update(self: Entity): void;
  /** A physics contact with `other` began on the previous tick. */
  onCollisionEnter?(self: Entity, other: Entity): void;
  /** A physics contact with `other` ended on the previous tick. */
  onCollisionExit?(self: Entity, other: Entity): void;
  /** Like `onCollisionEnter`, for contacts where either collider is a sensor (`Collider.sensor`). */
  onTriggerEnter?(self: Entity, other: Entity): void;
  onTriggerExit?(self: Entity, other: Entity): void;
  /** A clip of this entity's model, or of a child model without a script, passed a mark
   *  on the previous tick (once per mark per pass, in the order passed). */
  onAnimEvent?(self: Entity, event: AnimEvent): void;
  /** A message sent with `engine.send` to this entity. */
  onMessage?(self: Entity, message: Message): void;
  /** An event of a kind this entity listens to (`engine.listen`), one tick after it was
   *  recorded; listeners hear it in id order. */
  onEvent?(self: Entity, event: EngineEvent): void;
  /** Just before the entity is removed by `engine.destroy` (Unity `OnDestroy`, Unreal
   *  `EndPlay`). It may change, spawn or destroy other entities. */
  onDestroy?(self: Entity): void;
  /** The entity came back on (Unity `OnEnable`): before the turns, or right after the
   *  script stage when a script switched it. Only after `start` has run; its timers resume
   *  with the time they had left. */
  onEnable?(self: Entity): void;
  /** The entity was switched off (Unity `OnDisable`); its timers wait until it is on. */
  onDisable?(self: Entity): void;
}

/** A timer callback: an exported function of the same script. `arg` is the JSON value given
 *  when the timer was set (null if none). */
type TimerCallback = ((self: Entity, arg: any) => void) | string;
type SliceCallback = ((self: Entity, from: number, to: number) => void) | string;

/** The easing names: `In` starts slow, `Out` ends slow, `InOut` both. */
type Easing =
  | "Linear" | "QuadIn" | "QuadOut" | "QuadInOut" | "CubicIn" | "CubicOut" | "CubicInOut"
  | "BackIn" | "BackOut" | "BackInOut" | "BounceIn" | "BounceOut" | "BounceInOut"
  | "ElasticIn" | "ElasticOut" | "ElasticInOut";

declare const engine: {
  /** Ticks simulated so far. */
  readonly tick: number;
  /** Seconds per tick (fixed). */
  readonly dt: number;
  /** The tick counter, game time (ticks and seconds that ran unpaused), whether the game is
   *  paused, the speed asked (`TimeControl.scale` within the limit) and the limit
   *  (`TimeLimits.max_scale`, 8 without it). The speed a machine reached is not here: it
   *  differs between machines (operation `time_info` has it). */
  readonly time: {
    readonly tick: number;
    readonly gameTick: number;
    readonly gameSeconds: number;
    readonly paused: boolean;
    readonly asked: number;
    readonly maxScale: number;
  };
  /** Seeded random number in [0, 1) from the simulation's RNG (Math.random does not exist). */
  rand(): number;
  /** Value of an input action this tick (buttons 0 or 1, axes -1..1). */
  action(name: string): number;
  pressed(name: string): boolean;
  /** Pressed this tick and not the tick before. */
  justPressed(name: string): boolean;
  /** The cursor over the game view (Unity `Input.mousePosition`): `x` and `y` from 0 to 1 from
   *  the top-left corner, `inside` while it is over the focused window and not locked, and
   *  `hover` the `UiButton` under it. Recorded input (`pointer.*` actions), so replays and
   *  other window sizes give the same values; headless and before any move it is the centre. */
  readonly pointer: { readonly x: number; readonly y: number; readonly inside: boolean; readonly hover: Entity | null };
  /** The game view's shape (Unity `Screen.width / Screen.height`), recorded as `window.aspect`;
   *  16/9 until a window sets it. */
  readonly screen: { readonly aspect: number };
  /** The ray through pointer point (`x`, `y`) of camera `camera` (Unity
   *  `Camera.ScreenPointToRay`); pass it to `engine.raycast` to click on the world. Without a
   *  camera: the top-most `CameraView` under the point, else the first window camera. Null
   *  without a camera. */
  screenRay(x: number, y: number, camera?: Entity | number): ScreenRay | null;
  /** Where a world point shows in the game view (Unity `Camera.WorldToScreenPoint`), in the
   *  pointer's 0 to 1 units. Without a camera: the first window camera (name it with split
   *  screen). Null without a camera. */
  worldToScreen(position: Vec3, camera?: Entity | number): ScreenPoint | null;
  /** Debug shapes for screenshots (`observe_screenshot` with `debug: ["script"]`). Write-only:
   *  they cannot change the world, and a packaged game ignores them. `color` is `[r, g, b, a]`
   *  (0 to 1, default white); `frames` is how many ticks it stays (default 1, at most 36,000). */
  readonly debug: {
    line(a: Vec3, b: Vec3, options?: DebugOptions): void;
    box(center: Vec3, half: Vec3, options?: DebugOptions): void;
    sphere(center: Vec3, radius: number, options?: DebugOptions): void;
    text(at: Vec3, text: string, options?: DebugOptions): void;
  };
  /** Records an event (`observe_events`, test assertions) for the current entity.
   *  Entities that listen to `kind` hear it next tick (`onEvent`). */
  emit(kind: string, detail?: unknown): void;
  /** This entity hears events of `kind` from now on (`onEvent`), a script's or the
   *  engine's (`collision_started`, `sound`...). Kept on the entity (`EventListen`); call it
   *  in `start`. */
  listen(kind: string): void;
  /** Stops hearing `kind`. */
  unlisten(kind: string): void;
  /** Adds a command to the development console (`sproutyard run --window`, key `` ` ``) and
   *  makes this entity hear it: typing `name args` there gives this entity an `onEvent` with
   *  kind `console_command` and `detail` `{ name, args }`, one tick later. Call it in
   *  `start`. A release package has no console, so the command is never typed. */
  command(name: string, help?: string): void;
  /** Asks the host to save after this tick (`save_request`); no slot: an autosave. */
  save(slot?: string, label?: string): void;
  /** Asks the host to load a slot after this tick (`load_request`); no slot: the newest
   *  that would load. Answer: action `save.load` for one tick (1 loaded, -1 not found,
   *  -2 damaged, -3 newer, -4 other game, -5 bad name, -6 migration, -7 other). */
  load(slot?: string): void;
  /** Asks the host to delete a slot after this tick (`delete_request`): its file, backup
   *  and parts only. Answer: `save.slot.<slot>` becomes 0. A replay never deletes. */
  deleteSave(slot: string): void;
  /** Action `save.slot.<slot>`: 1 would load, -1 would not, 0 empty (`save.slots` counts
   *  the ones that load). Text shows a slot with `{save:<slot>}`. */
  saveSlot(slot: string): number;
  /** Records a `script_log` event. `console.log` does the same. */
  log(...parts: unknown[]): void;
  entity(id: number): Entity | null;
  /** The entity with this scene name (lowest id if several), or null. */
  find(name: string): Entity | null;
  /** Every entity with the component, in id order. */
  query(name: keyof Components): Entity[];
  /** Every entity whose `Tags` list has `tag`, in id order (Unity
   *  `FindGameObjectsWithTag`). */
  tagged(tag: string): Entity[];
  /** The easing named `name` at progress `t` (clamped to 0..1): 0 at 0 and 1 at 1, back and
   *  elastic overshoot between. The same function `engine.tween` and `Tweens` use. Throws
   *  `script.bad_value` for an unknown name. */
  ease(name: Easing, t: number): number;
  /** Seeded 2D noise in [-1, 1] (pure: same inputs, same bits, on every machine; job TypeScript
   *  has the same `noise2`). `kind`: 0 value, 1 gradient (default), 2 simplex. */
  noise2(x: number, y: number, seed?: number, kind?: number): number;
  /** Seeded 3D noise in [-1, 1]; see `noise2`. */
  noise3(x: number, y: number, z: number, seed?: number, kind?: number): number;
  /** Layered 2D noise in [-1, 1]: `octaves` 1 to 16 (default 4), each `lacunarity` times finer
   *  (default 2) and `gain` times weaker (default 0.5). */
  fbm2(x: number, y: number, seed?: number, kind?: number, octaves?: number, lacunarity?: number, gain?: number): number;
  /** A value over time from keys (times strictly increasing, 1 to 256 keys). A key's `mode`
   *  is how it reaches the next key: `step` holds, `linear` (default) or `cubic` (smooth).
   *  `at(t)` holds the first value before the first key and the last after the last. */
  curve(keys: { t: number; v: number; mode?: "step" | "linear" | "cubic" }[]): { at(t: number): number };
  /** Eases a number (`f32`) field of one of `entity`'s components to `to` over `seconds`,
   *  starting from its value now (or `options.from`). `path` is a component, then dotted
   *  fields: `"Transform.translation.y"`, `"Tint.a"`. Options: `ease` (default `"Linear"`),
   *  `delay` seconds, `repeat` extra plays (`Infinity` for no end), `yoyo` (every second play
   *  runs backwards). A new tween on the same path replaces the old one. It writes the value
   *  each tick from its own start (nothing accumulates) in game time, so a paused game or a
   *  saved game continues exactly; an event `tween_done` follows the last write. Needs
   *  `Tweens` to be a known component, and the field to exist: otherwise the entry is
   *  dropped with a `tween_failed` event. */
  tween(entity: Entity | number, path: string, to: number, seconds: number, options?: { from?: number; ease?: Easing; delay?: number; repeat?: number; yoyo?: boolean }): void;
  resource<K extends keyof Resources>(name: K): Resources[K] | undefined;
  /** Adds or replaces a resource, checked like the `resource_set` operation (so a game can
   *  change scene with `SceneChange`, lock the cursor or quit with `WindowControl`, or change
   *  lighting). Later reads in the same tick see it. Throws `script.unknown_resource` or
   *  `script.bad_value`. */
  setResource<K extends keyof Resources>(name: K, value: Resources[K]): void;
  /** Values kept across scene changes (resource `GameState`, one JSON object; Unity
   *  `DontDestroyOnLoad` holders, Unreal `UGameInstance`). `get` gives the value under `key`
   *  or `undefined`; `set` writes a JSON value, and `null` or `undefined` deletes the key.
   *  Saved and hashed; the old scene's value replaces the new file's at a `SceneChange`. */
  readonly game: { get(key: string): any; set(key: string, value: any): void };
  /** World cells (`WorldCells`, `StreamAnchor`): `state(x, z)` is "unloaded", "arriving"
   *  or "live" for cell column `x`, row `z`; `at(point)` is the cell holding a point (null
   *  without `WorldCells`); `band(point)` is its detail band from the nearest anchor (0 is
   *  full detail; null without anchors). Answers are as of the end of the last tick.
   *  Cell positions (`CellPosition`, decision 0379), for worlds where an entity has one:
   *  `size()` is the cell side in metres (null when off); `relative(from, to)` the exact
   *  vector between two entities however far out (null when one is missing); `split` turns
   *  metres from the origin into a cell and an offset, `join` back (null when off). */
  readonly cells: {
    state(x: number, z: number): "unloaded" | "arriving" | "live";
    at(point: Vec3): { x: number; z: number } | null;
    band(point: Vec3): number | null;
    size(): number | null;
    relative(from: Entity | number, to: Entity | number): Vec3 | null;
    split(point: Vec3): { cell: { x: number; y: number; z: number }; offset: Vec3 } | null;
    join(cell: { x: number; y: number; z: number }, offset: Vec3): Vec3 | null;
  };
  /** Adds the entities of another scene file after this tick (Unity
   *  `LoadScene(name, Additive)`): new ids, references moved, each marked `FromScene` with
   *  `tag` (default: the path). The file's resources are ignored. Relative paths start at the
   *  running scene's folder. Emits `scene_added` or `scene_add_failed`. */
  addScene(path: string, tag?: string): void;
  /** Removes, after this tick, every entity an added scene with this tag brought, and their
   *  children (Unity `UnloadSceneAsync`). Runs before this tick's adds. Emits `scene_removed`. */
  removeScene(tag: string): void;
  /** Plays a sound once (Unity `PlayClipAtPoint`): a file, `builtin:` name or `bank:` name.
   *  `at` places it in the world; `follow` makes it follow an entity (use one or none: with
   *  neither it is heard at the listener, unspatialized). An entity's `SoundSpatial`,
   *  `SoundPitch`, `SoundBus` and `SoundVariants` apply when `follow` names it. `volume` is
   *  linear gain, `pitch` a playback rate (0 to 8). The player may drop it when too many voices
   *  play (`audio_render` counts them). Throws `script.bad_value` or `script.no_entity`. */
  playSound(sound: string, options?: { at?: Vec3; follow?: Entity | number; volume?: number; pitch?: number; bus?: string }): void;
  /** Posts a caption with no sound for players who cannot hear (decision 0687). `key` is a
   *  string-table key; `text` shows when the game has no tables. `speaker` names who speaks,
   *  `importance` is 0 to 3 (longer and kept longer), `seconds` how long it shows (0 to 30),
   *  `pan` -1 (left) to 1 (right) for a direction mark. Shown only when the player has captions
   *  on and the scene draws `{captions}`; never changes the game. Throws `script.bad_value`. */
  caption(key: string, options?: { text?: string; speaker?: string; importance?: number; seconds?: number; pan?: number }): void;
  /** Stops the sounds playing from an entity (its `AudioSource` or `playSound` with `follow`),
   *  fading out over `fade` seconds (default 0: a short ramp so it does not click). */
  stopSound(entity: Entity | number, fade?: number): void;
  /** Every solid entity overlapping the shape at `at`, in id order. Sees the physics world as
   *  the last step left it. A `TileMap` with a solid cell under the shape is listed once.
   *  Throws `script.no_physics` without physics. */
  overlap(shape: QueryShape, at: Vec3, options?: QueryOptions): Entity[];
  /** Pushes every dynamic body whose centre is within `radius` meters of `at` away from it in
   *  the next physics step: `impulse` newton-seconds at the centre, less toward the edge
   *  (`falloff`: `linear` default, `sharp` squared, `flat` the same everywhere). `lift` tilts the
   *  push upward (0.5 is a good blast). Bodies are pushed in id order, several blasts in the order
   *  asked. Throws `script.bad_value` for a radius of 0 or less or numbers that are not finite. */
  blast(at: Vec3, radius: number, impulse: number, options?: { falloff?: "linear" | "sharp" | "flat"; lift?: number }): void;
  /** Puts pieces of a `Structure` up (`add`) or takes them away (`remove`), by name, before
   *  the next physics step (PHY-16). Set its stage with `set("Structure", ...)`. */
  structurePieces(structure: Entity | number, change: { add?: string[]; remove?: string[] }): void;
  /** Breaks pieces of a `Structure` loose into bodies before the next physics step: named
   *  `pieces`, or a blow at `at` that reaches `radius` meters with `strength` falling to 0 at
   *  the radius (a piece breaks where that reaches its own strength). With the support rule,
   *  what rested on them falls too. Events: `structure_piece_freed`, `structure_fallen`. */
  structureBreak(structure: Entity | number, blow: { pieces?: string[]; at?: Vec3; radius?: number; strength?: number }): void;
  /** First entity hit by sweeping the shape from `from` along `direction` up to `max` meters
   *  (default 1000), or null. */
  shapeCast(shape: QueryShape, from: Vec3, direction: Vec3, max?: number, options?: QueryOptions): RayHit | null;
  /** Every collider along a ray, nearest first (ties by id). */
  raycastAll(origin: Vec3, direction: Vec3, max?: number, options?: QueryOptions): RayHit[];
  /** First solid collider hit by a ray from `origin` along `direction` (any length) within
 *  `maxDistance` meters (default 1000), skipping sensors and `exclude` (usually `self`).
 *  Sees the physics world as the last physics step left it. Null without a hit or without
 *  physics. 2D ignores z. A solid tile of a `TileMap` stops the ray: the hit's `entity` is the
 *  map and `tile` names the cell. */
  raycast(origin: Vec3, direction: Vec3, maxDistance?: number, exclude?: Entity | number): RayHit | null;
  /** The character in a cell of a `TileMap` (column `x`, row `y`, row 0 at the top; layer
   *  default 0), or "" outside the map or without one. */
  tile(map: Entity | number, x: number, y: number, layer?: number): string;
  /** Writes one cell of a `TileMap` (one printable ASCII character). Its drawing and
   *  colliders follow before this tick's physics step; only the cell's chunk is rebuilt.
   *  Throws `script.bad_value` outside the map. */
  setTile(map: Entity | number, x: number, y: number, symbol: string, layer?: number): void;
  /** The world point `distance` along a `Path` entity from its start (wrapped round a
   *  closed path, held to the ends of an open one), the way it runs there (unit length) and
   *  its whole length; null without a path or one that cannot be built. */
  pathAt(path: Entity | number, distance: number): (Vec3 & { tangent: Vec3; length: number }) | null;
  /** Ground height in metres at world `x`, `z` (a `Terrain`), or NaN off the ground or
   *  without one. */
  groundHeight(x: number, z: number): number;
  /** One stroke on the ground under its centre, the same edit `terrain_edit` makes:
   *  `mode` raise | lower (amount in steps), smooth (0-100 %), flatten (toward `height`
   *  steps), paint (`layer` 0-3, 1-255); `x`, `z`, `radius` in metres. Returns the vertices
   *  changed; drawing and colliders follow before this tick's physics step. */
  groundEdit(edit: { mode: "raise" | "lower" | "smooth" | "flatten" | "paint"; x: number; z: number; radius: number; amount: number; layer?: number; height?: number }): number;
  /** Amount of ground store `store` (a `GroundStores` store) in the cell under world `x`,
   *  `z`; 0 off the stores or without them. */
  groundStore(store: string, x: number, z: number): number;
  /** Changes a ground store exactly, as `terrain_store_edit` does: give, take, move (to store
   *  `to`), soak (fluid `kind` into the store) or spring (store into fluid) up to `amount`
   *  units per cell of a circle (`radius` 0: one cell). Returns the units moved. */
  groundStoreEdit(edit: { mode: "give" | "take" | "move" | "soak" | "spring"; store: string; x: number; z: number; radius?: number; amount: number; to?: string; kind?: string }): number;
  /** Fluid depth in metres at world `x`, `z` (all layers; 0 outside a `FluidField`). */
  fluidDepth(x: number, z: number): number;
  /** World height of the fluid surface (the ground where dry), or null outside a field. */
  fluidSurface(x: number, z: number): number | null;
  /** Cubic metres of a type ("": every type) within `radius` of `x`, `z` (0: one cell). */
  fluidVolume(kind: string, x: number, z: number, radius?: number): number;
  /** Adds cubic metres of a type over a circle; returns what fitted. The ledger counts it.
   *  Throws `script.no_module` without a field, `script.bad_value` for an unknown type. */
  fluidAdd(kind: string, x: number, z: number, radius: number, volume: number): number;
  /** Takes up to `volume` cubic metres (omit: all) of a type ("": every type) from a
   *  circle; returns what was taken. */
  fluidRemove(kind: string, x: number, z: number, radius?: number, volume?: number): number;
  /** Adds a row to a `Crowd` (decision 0492) at a world point (moved to the nearest open
   *  cell), heading for goal index `goal`; returns its row. Throws `script.no_module`
   *  without a crowd, `script.bad_value` when it is full or an index is out of range. */
  crowdAdd(crowd: Entity | number, at: Vec3, goal: number, kind?: number, tag?: number): number;
  /** Removes a row (not one taken out); returns 1, or 0 for an empty slot. */
  crowdRemove(crowd: Entity | number, row: number): number;
  /** Sends every row that passes `filter` to goal index `goal`; returns how many. */
  crowdGoal(crowd: Entity | number, goal: number, filter?: CrowdFilter): number;
  /** Sends one row to goal index `goal` without a scan; a row already heading there keeps
   *  walking. Returns 1. Throws `script.bad_value` for an empty slot or a goal out of range. */
  crowdGoalRow(crowd: Entity | number, row: number, goal: number): number;
  /** Sends one row to a place of its own beside the shared goals (NAV-8): a point, another
   *  row of the crowd (`{ row }`) or an entity (`{ entity }`), the last two followed where they
   *  go. The row waits in the crowd's route queue, then walks; its goal reads 65535. A shared
   *  goal set again ends it. Returns 1. Throws `script.bad_value` for an empty slot, a missing
   *  entity or row, or a row that would follow itself. */
  crowdSend(crowd: Entity | number, row: number, to: Vec3 | { row: number } | { entity: Entity | number }): number;
  /** Adds one row at each point (each moved to the nearest open cell), heading for goal
   *  index `goal`; returns the rows in the points' order. All or nothing, at most 10,000: throws
   *  `script.bad_value` when they do not all fit, a point is not finite or an index is out of
   *  range. One call for many rows: each script call costs a few microseconds. */
  crowdAddMany(crowd: Entity | number, points: Vec3[], goal: number, kind?: number, tag?: number): number[];
  /** Sends each row of `rows` to its own point, the one at the same place in `to`, as
   *  `crowdSend` does for one. Returns how many. All or nothing, at most 10,000: throws
   *  `script.bad_value` when the lists differ in length or a row or point is refused. */
  crowdSendMany(crowd: Entity | number, rows: number[], to: Vec3[]): number;
  /** A row's look (ANI-12): a second colour (`a` its strength) on the parts the drawing
   *  entity's `CrowdLooks.second_parts` names, a fade (0 to 1), patch `patch` (1 is the first;
   *  0 none) in place `place`, and a hide mask over `CrowdLooks.hide_parts`. Presentation only:
   *  never in the state hash. `{}` gives the row its plain look back. Returns 1. */
  crowdLook(crowd: Entity | number, row: number, look: { second?: { r: number; g: number; b: number; a: number }; fade?: number; patch?: number; place?: number; hide?: number }): number;
  /** Sets body `index`'s part per place (ANI-14): one byte per place of the part library its
   *  crowd draws with (`CrowdParts`), 0 the place's own piece of the body surface, `k` its
   *  `k`-th variant as `anim_bake_parts` lists them, 255 nothing (a cut limb, a chain the
   *  body lacks); then a byte per place for the under and over worn layers (0 none).
   *  Presentation only. Returns 1. */
  bodyParts(index: number, parts: number[]): number;
  /** The same bytes over the places of the crowd's middle library (`CrowdMidParts`), drawn
   *  between `near` and `mid`; `[]` takes them away, and the body draws there from its
   *  `bodyParts`. A limb `bodyParts` ends stays ended. Returns 1. */
  bodyMidParts(index: number, parts: number[]): number;
  /** A row's body (ANI-13): draws the row with body `body` of the body table (`bodySet`); 0
   *  takes it away. Presentation only, never in the state hash, not saved: set it again after a
   *  load. Returns 1. */
  crowdBody(crowd: Entity | number, row: number, body: number): number;
  /** Draws a row holding clip `clip` of its bake (by number, as `anim_bake_crowd` lists them),
   *  turned `yaw_degrees` (0 by default), whether it stands or walks: lying asleep, sitting,
   *  kneeling. `null` lets it walk and idle again. Presentation only: never in the state hash;
   *  saved with the row. Returns 1. */
  crowdPose(crowd: Entity | number, row: number, pose: { clip: number; yaw_degrees?: number } | null): number;
  /** Sets body `index` (1 to 65,535) of the body table (ANI-13): one byte (0 to 255) per shape
   *  channel of the bake that draws it, in the bake's channel order (`null` leaves a channel at
   *  the bake's own value), and a stance from 0 (all legs carry) to 1 (only the back pair).
   *  `legs` is the length of each leg of the bake's `gait` in its order: 1 whole, 0 gone, between
   *  them a peg (ANI-17); the legs left share the steps. `anim_bake_body` lists what each byte
   *  means. Presentation only. Returns 1. */
  bodySet(index: number, channels: (number | null)[], stance?: number, legs?: number[]): number;
  /** The part of a full character (an entity with a `BodyCharacter`, ANI-17) that a ray from
   *  `from` along `way` meets first within `most` metres (10), or without `way` the part nearest
   *  `from`; null when there is none. Reads what is drawn: parts, shape, pose, held parts. */
  bodyPick(entity: Entity | number, from: Vec3, way?: Vec3 | null, most?: number): BodyPart | null;
  /** Holds these parts (at most 16) of a full character off its body, and puts back all others.
   *  What lies under them shows. Looks only: call it as often as a hand moves. Returns 1. */
  bodyEase(entity: Entity | number, parts: HeldPart[]): number;
  /** Who stands near whom (NAV-9): for each of `rows` (at most 4,096), up to `max` (at most
   *  256) rows of the crowd within `radius` metres, straight through space, nearest first, the
   *  lower row first at equal distance. The row itself, empty slots and taken-out rows are left
   *  out. One lookup is shared by every call until the rows change, so ask for many rows in
   *  one call. */
  crowdNear(crowd: Entity | number, rows: number[], radius: number, max: number): number[][];
  /** How fast a row walks, times its kind's speed (decision 0950): 1 as its kind, 1.5 on a road,
   *  0 stands still, at most 10. It lasts until set again or the row is removed, and the walk
   *  clip plays faster or slower with it. Cheap: call it for the rows that change. Returns 1. */
  crowdPace(crowd: Entity | number, row: number, pace: number): number;
  /** Sets a row's tag and the two numbers the game owns (read back by `crowdRow`). Returns 1. */
  crowdSetData(crowd: Entity | number, row: number, tag: number, data: [number, number]): number;
  /** Rows that pass `filter` (0 without a crowd). */
  crowdCount(crowd: Entity | number, filter?: CrowdFilter): number;
  /** One row (world space), or null for an empty slot. */
  crowdRow(crowd: Entity | number, row: number): CrowdRow | null;
  /** Takes a row out as an entity with a `Transform` and a `CrowdMember`; the row waits,
   *  undrawn, until `crowdPut`. Destroying the entity removes the row. */
  crowdTake(crowd: Entity | number, row: number): Entity;
  /** Puts the row an entity stands for back where the entity is; returns the row. */
  crowdPut(entity: Entity | number): number;
  /** Takes a scatter copy out as an entity (decision 0581) at its place, with a `Model` or
   *  its stage's prefab and a `ScatterPiece`; the copy is not drawn while it is out, and
   *  destroying the entity removes it. Throws `script.no_module` without a scatter,
   *  `script.bad_value` without a `ScatterState` or for an unknown row. */
  scatterTake(scatter: Entity | number, row: number): Entity;
  /** Makes the copy an entity stands for a row again where the entity is (inside the
   *  scatter's area) and removes the entity; returns the row. */
  scatterPut(entity: Entity | number): number;
  /** Plants a new copy of item `item` on the surface under `at`; returns its row. */
  scatterPlant(scatter: Entity | number, item: number, at: Vec3, options?: { stage?: number; turnDegrees?: number; scale?: number }): number;
  /** Moves up to `limit` (default 10,000) rows that pass `filter` to `stage`; returns how
   *  many moved. The drawing and colliders follow in this tick. */
  scatterSetStage(scatter: Entity | number, stage: number, filter?: ScatterFilter, limit?: number): number;
  /** Sets the two whole numbers the game keeps on a row. */
  scatterSetData(scatter: Entity | number, row: number, data: [number, number]): void;
  /** Rows that pass `filter` (0 without a scatter state). */
  scatterCount(scatter: Entity | number, filter?: ScatterFilter): number;
  /** One row, or null. */
  scatterRow(scatter: Entity | number, row: number): ScatterRow | null;
  /** Rows nearest `at` across the ground within `radius`, nearest first, `limit` (default 16,
   *  at most 64) per page. `scatter` 0: every scatter with a state. */
  scatterNear(scatter: Entity | number, at: Vec3, radius: number, limit?: number, page?: number): ScatterRow[];
  /** The first scatter copy along a ray (a hand's ray: `HandState.ray_origin` and
   *  `ray_direction`) before anything solid, or null; `max` default 100 m. */
  scatterRay(origin: Vec3, dir: Vec3, max?: number, scatter?: Entity | number): ScatterRow | null;
  /** A route over a `NavArea` or `NavSurface` (decision 0488) between two world points:
   *  corners on the ground (each link's two ends among them), length in metres, and whether
   *  it reaches `to` (else it ends as close as it gets). `clearance`: metres more kept from
   *  walls, as a `NavSize`. Null when this tick's queries (`NavSettings.searches_per_tick`)
   *  are used up or the area is not baked yet: ask again next tick. Throws
   *  `script.bad_value` when the entity has neither. */
  navPath(surface: Entity | number, from: Vec3, to: Vec3, clearance?: number): { corners: Vec3[]; length: number; complete: boolean } | null;
  /** Whether a route reaches `to`, by the same search and cap as `navPath` (null: ask again
   *  next tick). */
  navReachable(surface: Entity | number, from: Vec3, to: Vec3, clearance?: number): boolean | null;
  /** The weather cell under world `x`, `z` (a `Weather`), or null outside it: wind m/s
   *  along X and Z, cloud and humidity 0-1, rain (or snow) mm/h of water, warmth C. The
   *  last finished pass: every reader in a tick sees the same. */
  weatherSample(x: number, z: number): { wind: [number, number]; cloud: number; rain: number; temperature: number; humidity: number; snow: boolean } | null;
  /** A rectangle of `nx` by `nz` read cells of `cellM` whole metres from corner `x`, `z`,
   *  rows along +X, in grid units: wind_x/wind_z mm/s, cloud/humidity thousandths,
   *  temperature hundredths of a C (means), rain mm3/s per read cell (a sum, so any cell size
   *  gives the same total). Fills `out` when given. [] without a `Weather`. */
  weatherRead(quantity: "wind_x" | "wind_z" | "cloud" | "rain" | "temperature" | "humidity", x: number, z: number, cellM: number, nx: number, nz: number, out?: number[]): number[];
  /** Paints values (units as `weatherSample`; omitted ones stay) into a circle
   *  `{x, z, radius}`, a rectangle `{rect: [x0, z0, x1, z1]}`, a front `{line: [x0, z0, x1,
   *  z1], width}`, or every cell (no area): at once between passes, else at the end of the
   *  pass under way.
   *  Returns the cells covered. Wind and rain are worked out again each pass. */
  weatherSet(area: { x: number; z: number; radius?: number } | { rect: [number, number, number, number] } | { line: [number, number, number, number]; width: number } | null, values: { wind?: [number, number]; cloud?: number; rain?: number; temperature?: number; humidity?: number }): number;
  /** Holds warmth over the weather (kept and added each pass, so the cells relax toward
   *  it): `"shift"` adds `celsius` everywhere; an area (as `weatherSet`, or null for every
   *  cell) sets the field there. `world`: a round world's entity, whose field takes a circle
   *  `{x, z, radius}` on `face` (metres on it) or null. -50 to 50 C. Applies at the end of
   *  the pass under way. Returns the cells covered. */
  weatherWarmth(area: "shift" | { x: number; z: number; radius?: number } | { rect: [number, number, number, number] } | { line: [number, number, number, number]; width: number } | null, celsius: number, world?: number, face?: number): number;
  /** Adds an entity now, with a new id that is never reused (Unity `Instantiate`, Unreal
   *  `SpawnActor`). Throws `script.bad_value` and spawns nothing if a component does not
   *  fit. Its script's `start` and `update` first run on the next tick; physics gives it a
   *  body in this tick's physics step. `state` is what its first `start` sees as `self.state`. */
  spawn(components: Partial<Components>, name?: string, state?: Record<string, any>): Entity;
  /** Spawns a copy of `source` (every component except ScriptState, ScriptTimers and
   *  DestroyAt), with `overrides` replacing whole components. The name defaults to the
   *  source's name. A copy's script starts fresh. */
  clone(source: Entity | number, overrides?: Partial<Components>, name?: string, state?: Record<string, any>): Entity;
  /** Spawns a copy of a prefab file listed in the scene's `PrefabSet` resource (Unity
   *  `Instantiate(prefab)`): one entity per file entity, each with a `PrefabLink`, ids never
   *  reused. `at` places the root (default: the file root's `Transform`); `overrides` replaces
   *  whole components of the root; `state` is what the root's first `start` sees. Returns the
   *  root; the copy's other entities have the next ids, and their `PrefabLink.root` is the
   *  root's id. Throws `prefab.not_in_set` for a file the set does not list. */
  spawnPrefab(file: string, options?: { at?: Transform; overrides?: Partial<Components>; state?: Record<string, any> }, name?: string): Entity;
  /** Removes the entity at the end of this tick's script stage, after its `onDestroy`
   *  (Unity `Destroy(gameObject, seconds)`). With `seconds`, at the end of the script stage
   *  that many seconds later. Recorded as component `DestroyAt`, so it survives snapshots;
   *  the earliest removal wins. Emits a `destroyed` event. Its children (through
   *  `ChildOf`, all levels) are removed with it, each after its own `onDestroy`, all in id
   *  order in the same tick. */
  destroy(entity: Entity | number, seconds?: number): void;
  /** Calls `fn(self, arg)` once, `seconds` from now, rounded to whole ticks (at least the
   *  next tick); Unity `Invoke`, a coroutine's `WaitForSeconds`, Unreal `SetTimer`. Timers
   *  belong to the entity whose hook is running, fire before its `update`, are saved as the
   *  `ScriptTimers` component (snapshots and the state hash include them) and are dropped
   *  when it is destroyed. Returns a handle for `cancel`. */
  after(seconds: number, fn: TimerCallback, arg?: unknown): number;
  /** Like `after`, counted in ticks (a whole number >= 1). */
  afterTicks(ticks: number, fn: TimerCallback, arg?: unknown): number;
  /** Calls `fn(self, arg)` every `seconds`, first after `firstSeconds` (default: `seconds`);
   *  Unity `InvokeRepeating`, Unreal looping `SetTimer`. Returns a handle for `cancel`. */
  every(seconds: number, fn: TimerCallback, arg?: unknown, firstSeconds?: number): number;
  /** Cancels this entity's timers: one handle, every timer calling `fn`, or all (no
   *  argument). Returns how many were cancelled. */
  cancel(which?: number | TimerCallback): number;
  /** How many of this entity's timers are pending (all, one handle, or those calling `fn`);
   *  Unity `IsInvoking`. */
  pending(which?: number | TimerCallback): number;
  /** A slow system (decision 0355): each tick of game time calls `fn(self, from, to)` with
   *  the next slice of `count` units, so one pass over all of them takes `seconds`; a pass of
   *  10,000 units over 2 s at 60 ticks a second does about 83 a tick. Slices are fixed by the
   *  tick, never by measured time, and `SlowSystems.budget_units` may make one wait a tick.
   *  Call again to change `count` or `seconds` (the pass keeps its place). Waits while the
   *  entity is off or the game paused; saved and hashed (`SlowCursors`). */
  everySliced(seconds: number, count: number, fn: SliceCallback): void;
  /** Ends this entity's slow system calling `fn`. Returns 1 when there was one, else 0. */
  cancelSliced(fn: SliceCallback): number;
  /** Asks the shipped game to save a problem report (decision 0578): the folder a crash
   *  leaves (last snapshot, inputs since, versions, settings) plus the state hash now, under
   *  the player's `crashes` folder as `report-*`; `crash_replay` replays it to that hash.
   *  Raises `ReportRequest.serial`; `note` (cut at 200 characters) goes in the report.
   *  Headless runs and editors write nothing. */
  reportProblem(note?: string): void;
  /** Sends a message to another scripted entity (or this one). It is kept in the target's
   *  `ScriptInbox` component and delivered to its `onMessage` at the start of the target's
   *  next turn: this tick if the target's id is higher than the sender's, otherwise next
   *  tick. `detail` must be plain JSON. Throws if the target has no `Script`. An inbox
   *  keeps 256 messages (an off entity's waits); past it the oldest go. */
  send(target: Entity | number, kind: string, detail?: unknown): void;
  /** Job TypeScript (`*.job.ts`, compiled, parallel) and job arrays (`JobData`). */
  readonly jobs: Jobs;
};

/** The typed arrays a job function takes. */
type JobArray = Float32Array | Float64Array | Int32Array;
/** An array argument made by `engine.jobs.read` or `engine.jobs.whole`. */
interface JobArgRef { readonly mode: "write" | "read" | "whole" }
/** One argument of a job function, in parameter order: a number (for `number` or `i32`),
 *  a boolean, a job array name of this entity (chunked, changes kept), a typed array of the
 *  script (chunked, changed in place), or a `read`/`whole`/`chunkStart` argument. */
type JobArg = number | boolean | string | JobArray | JobArgRef;
interface Jobs {
  /** Runs an exported function of a job file (path relative to the scene) in parallel
   *  chunks of `chunk` elements (default 16384) over the chunked arrays, which must have
   *  equal lengths (no chunked array: one call). Job arrays are used in place. Returns one
   *  value per chunk in chunk order (empty for `void`). Throws `jobts.*` errors. */
  run(path: string, fn: string, args?: JobArg[], options?: { chunk?: number }): number[];
  /** `run`, then the per-chunk values added in chunk order (deterministic). */
  sum(path: string, fn: string, args?: JobArg[], options?: { chunk?: number }): number;
  /** A copy of a job array of `entity` (default: the entity whose hook runs), or null. */
  get(name: string, entity?: Entity | number): JobArray | null;
  /** Creates or replaces a job array (its type follows the typed array). Saved as state. */
  set(name: string, values: JobArray, entity?: Entity | number): void;
  /** A chunked, read-only argument (a job array name, or a typed array). */
  read(array: string | JobArray, entity?: Entity | number): JobArgRef;
  /** The whole array to every chunk, read only (lookup tables, neighbours). */
  whole(array: string | JobArray, entity?: Entity | number): JobArgRef;
  /** A job array of another entity, chunked, changes kept. */
  write(array: string | JobArray, entity?: Entity | number): JobArgRef;
  /** An `i32` argument receiving the chunk's first element index. */
  readonly chunkStart: JobArgRef;
}

declare const console: { log(...parts: unknown[]): void; warn(...parts: unknown[]): void; error(...parts: unknown[]): void };
"#;

/// Names of the members of the global `engine` object, read from its declaration above, so
/// `script_check` cannot drift from the typings.
pub fn engine_members() -> Vec<&'static str> {
    let Some(start) = ENGINE_API.find("declare const engine: {") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in ENGINE_API[start..].lines().skip(1) {
        if line.starts_with("};") {
            break;
        }
        // Members sit at two spaces; comment lines start with `/` or ` *` there.
        let Some(rest) = line
            .strip_prefix("  ")
            .filter(|r| r.starts_with(|c: char| c.is_ascii_alphabetic()))
        else {
            continue;
        };
        let rest = rest.strip_prefix("readonly ").unwrap_or(rest);
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        out.push(&rest[..end]);
    }
    out
}

/// The full `sproutyard.d.ts` text for `registry`.
pub fn typings(registry: &Registry) -> String {
    let doc_v = engine_core::schema::schema(registry);
    let mut out = String::from(
        "// GENERATED by `sproutyard docs` (operation `script_types`) from the engine schema. Do not edit.\n\
         // Sproutyard game scripts are TypeScript ES modules: export the hooks of `ScriptHooks`.\n\
         // Determinism: no Date, no Math.random (use engine.rand), Math functions are platform-independent.\n",
    );
    out.push_str(ENGINE_API);
    let defs = doc_v["$defs"].as_object().cloned().unwrap_or_default();
    let mut comps = Vec::new();
    let mut res = Vec::new();
    for (name, s) in &defs {
        let kind = s.get("x-sproutyard-kind").and_then(Value::as_str);
        match kind {
            Some("component") => comps.push(name.clone()),
            Some("resource") => res.push(name.clone()),
            _ => continue,
        }
        out.push('\n');
        doc(&mut out, "", s.get("description").and_then(Value::as_str));
        let _ = writeln!(out, "type {name} = {};", ty(s, ""));
    }
    out.push_str("\n/** Every component, by the name used in scene files. */\ninterface Components {\n");
    for c in &comps {
        let _ = writeln!(out, "  {c}: {c};");
    }
    out.push_str("}\n\n/** Every resource, by the name used in scene files. */\ninterface Resources {\n");
    for r in &res {
        let _ = writeln!(out, "  {r}: {r};");
    }
    out.push_str("}\n");
    out
}

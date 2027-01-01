// Runs once per script host, before any game script. Wraps the native `__host` functions
// into the `engine` object and the `Entity` class described by `sproutyard.d.ts`.
"use strict";
(() => {
  const h = globalThis.__host;
  delete globalThis.__host;
  const parse = (t) => (t === undefined || t === null ? undefined : JSON.parse(t));
  // What a plain object's prototype is, for the direct path of `Entity.set`.
  const plain = Object.prototype;
  // Kept from before any game script runs, so a script cannot replace it.
  const MakeFunction = Function;
  const leaves = new Float64Array(64);
  const plans = new Map();
  const planOf = (name) => {
    let p = plans.get(name);
    if (p === undefined) {
      const d = typeof name === "string" ? h.plan(name) : null;
      // Not a component: nothing is remembered, so the map holds component names only.
      if (d === null) return null;
      p = d ? { index: d[0], make: new MakeFunction("b", d[1]) } : null;
      plans.set(name, p);
    }
    return p;
  };

  const isPlain = (v) => v !== null && typeof v === "object" && Object.getPrototypeOf(v) === plain;
  const merge = (a, b) => {
    if (!isPlain(a) || !isPlain(b)) return b;
    const out = { ...a };
    for (const k of Object.keys(b)) out[k] = k in a ? merge(a[k], b[k]) : b[k];
    return out;
  };
  // A view that refuses every write. The copy under it is never shared, so nothing else can
  // change it.
  const refuse = () => {
    throw new Error("script.read_only_state: only self.state can be written; this is another entity's state");
  };
  const views = new WeakMap();
  const readOnlyHandler = {
    get: (t, k, r) => {
      const v = Reflect.get(t, k, r);
      return v !== null && typeof v === "object" ? readOnly(v) : v;
    },
    set: refuse,
    defineProperty: refuse,
    deleteProperty: refuse,
    setPrototypeOf: refuse,
    preventExtensions: refuse,
  };
  const readOnly = (v) => {
    let p = views.get(v);
    if (p === undefined) {
      p = new Proxy(v, readOnlyHandler);
      views.set(v, p);
    }
    return p;
  };
  const others = new WeakMap();
  // Read-only views of other entities' state by id, with the text each was parsed from: 200
  // enemies looking at the same four players parse each player's state once, not 200 times,
  // and a changed text is parsed again. Cleared when it grows past `SHARED_MAX` (ids of
  // removed entities would otherwise stay).
  // Most messages waiting in one inbox (an off entity's, decision 0343): past it the
  // oldest go. Each full inbox is logged once while the scripts run (`fullInboxes` is not
  // saved; it only quiets the log, bounded like `shared`).
  const INBOX_MAX = 256;
  const fullInboxes = new Set();
  const SHARED_MAX = 4096;
  const shared = new Map();
  const stateOf = (id) => {
    const text = h.state(id);
    if (!text) return readOnly({});
    const kept = shared.get(id);
    if (kept !== undefined && kept.text === text) return kept.view;
    if (shared.size >= SHARED_MAX) shared.clear();
    const view = readOnly(JSON.parse(text));
    shared.set(id, { text, view });
    return view;
  };
  // The writable state of the entity whose turn it is.
  const own = (self, value) => Object.defineProperty(self, "state", { value, writable: true, enumerable: true, configurable: true });

  class Entity {
    constructor(id) {
      this.id = id;
    }
    // Another entity's state: a read-only copy as of its last finished turn, parsed on first
    // use. The entity whose turn it is gets its own writable `state` (see `own`).
    get state() {
      let v = others.get(this);
      if (v === undefined) {
        v = stateOf(this.id);
        others.set(this, v);
      }
      return v;
    }
    // Reading: the type's plan (numbers through `leaves`, then an object literal), else the
    // direct conversion. Writing: the direct conversion, else JSON text, which also words
    // every refusal. All give the same result.
    get(name) {
      const p = planOf(name);
      if (p) {
        const r = h.read(this.id, p.index, leaves);
        if (r === 1) return p.make(leaves);
        if (r === 0) return undefined;
      }
      return h.get_value(this.id, name);
    }
    // Plain objects merge field by field; arrays and other values replace. Checked like `set`.
    patch(name, partial) {
      const now = this.get(name);
      if (now === undefined) throw new Error(`script.no_component: entity ${this.id} has no ${String(name)} to patch`);
      this.set(name, merge(now, partial));
    }
    set(name, value) {
      if (!h.set_value(this.id, name, value, plain)) h.set(this.id, name, JSON.stringify(value));
    }
    has(name) {
      return h.has(this.id, name);
    }
    playClip(clip, o = {}) {
      h.anim(this.id, JSON.stringify({ op: "play", clip: String(clip), fade: o.fade, speed: o.speed, looping: o.looping }));
    }
    blendClip(clip, weight, o = {}) {
      h.anim(this.id, JSON.stringify({ op: "blend", clip: String(clip), weight, fade: o.fade, speed: o.speed, looping: o.looping }));
    }
    stopClip(clip, o = {}) {
      h.anim(this.id, JSON.stringify({ op: "stop", clip: clip === undefined || clip === null ? undefined : String(clip), fade: o.fade }));
    }
    setBlend(space, x, y, o = {}) {
      h.anim(this.id, JSON.stringify({ op: "param", space: String(space), x, y: y ?? 0, rate: o.rate }));
    }
    playOverlay(name, clip, o = {}) {
      h.anim(this.id, JSON.stringify({ op: "overlay", name: String(name), clip: String(clip), weight: o.weight, mask: o.mask, additive: o.additive, fade: o.fade, speed: o.speed, looping: o.looping }));
    }
    stopOverlay(name, o = {}) {
      h.anim(this.id, JSON.stringify({ op: "overlay_stop", name: String(name), fade: o.fade }));
    }
    // Sprite clips (decision 0442): a new clip starts now; the same clip keeps playing
    // unless `restart`. Unknown clips are refused by the component's check.
    playSprite(clip, o = {}) {
      const a = this.get("SpriteAnim");
      if (a === undefined) throw new Error(`script.no_component: entity ${this.id} has no SpriteAnim to play`);
      const name = String(clip);
      const restart = o.restart === true || name !== a.clip;
      this.set("SpriteAnim", {
        ...a,
        clip: name,
        start_tick: restart ? h.tick() : a.start_tick,
        speed: o.speed === undefined ? a.speed : o.speed,
        looping: o.looping === undefined ? a.looping : o.looping === true,
      });
    }
    // Animation graphs (decision 0451): parameters of the entity's AnimGraph.
    setParam(name, value) {
      h.anim(this.id, JSON.stringify({ op: "set_param", name: String(name), value: typeof value === "boolean" ? (value ? 1 : 0) : value }));
    }
    trigger(name) {
      h.anim(this.id, JSON.stringify({ op: "trigger", name: String(name) }));
    }
    animState(layer) {
      const s = this.get("AnimGraphState");
      if (!s || !s.layers.length) return null;
      const l = layer === undefined ? s.layers[0] : s.layers.find((x) => x.name === String(layer));
      return l ? l.state : null;
    }
    // Hands (decision 0517): code grabs and releases through HandCommand; the hands step
    // acts on it in this tick's logic stage.
    grab(target) {
      if (!h.has(this.id, "Hand")) throw new Error(`script.no_component: entity ${this.id} has no Hand to grab with`);
      this.set("HandCommand", { grab: idOf(target), release: false });
    }
    release() {
      if (!h.has(this.id, "Hand")) throw new Error(`script.no_component: entity ${this.id} has no Hand to release`);
      this.set("HandCommand", { grab: 0, release: true });
    }
    get name() {
      return h.name(this.id) ?? null;
    }
    // False while the entity or one of its parents is switched off (decision 0342).
    get active() {
      return h.active(this.id);
    }
    // Takes effect after the script stage: `onDisable` / `onEnable` run then.
    setActive(on) {
      h.set_active(this.id, Boolean(on));
    }
    // Tags and children (decision 0344).
    hasTag(tag) {
      return h.has_tag(this.id, String(tag));
    }
    get parent() {
      const id = h.parent(this.id);
      return id === undefined || id === null ? null : new Entity(id);
    }
    get children() {
      return h.children(this.id).map((id) => new Entity(id));
    }
    // Takes the entity's children (through ChildOf) with it, each with its own `onDestroy`.
    destroy(seconds) {
      engine.destroy(this, seconds);
    }
  }
  Object.freeze(Entity.prototype);

  // Seconds to whole ticks (at least 1: "after 0 seconds" means the next tick).
  const ticksOf = (seconds, what) => {
    if (typeof seconds !== "number" || !(seconds >= 0) || seconds === Infinity)
      throw new Error(`script.bad_value: ${what} must be a finite number of seconds >= 0, got ${seconds}`);
    const t = Math.round(seconds / h.dt());
    return t < 1 ? 1 : t;
  };
  const idOf = (e) => (typeof e === "number" ? e : e && typeof e.id === "number" ? e.id : NaN);
  const vec = (a) => (a && typeof a === "object" ? [a.x ?? a[0], a.y ?? a[1], a.z ?? a[2] ?? 0] : a);
  // Queues one structure request (PHY-16): every field present, as the resource needs.
  const structureAsk = (r) => {
    if (!Number.isFinite(r.structure)) throw new Error("script.bad_value: a structure is an entity or its id");
    const q = parse(h.resource("StructureRequests")) ?? { list: [] };
    q.list.push({ at: { x: 0, y: 0, z: 0 }, radius: 0, strength: 0, ...r });
    h.set_resource("StructureRequests", JSON.stringify(q));
  };
  // A crowd filter as [goal, kind, tag, x, y, z, radius]; -1 is "any".
  const crowdFilter = (f) => {
    const o = f ?? {};
    const n = o.near ?? [0, 0, 0, -1];
    return [o.goal ?? -1, o.kind ?? -1, o.tag ?? -1, n[0], n[1], n[2], n[3]].map(Number);
  };
  // A scatter filter as [item, stage, x, z, radius, cell from, cell to]; -1 is "any".
  const scatterFilter = (f) => {
    const o = f ?? {};
    const n = o.near ?? [0, 0, -1];
    const c = o.cells ?? [0, -1];
    return [o.item ?? -1, o.stage ?? -1, n[0], n[1], n[2], c[0], c[1]].map(Number);
  };
  // Scatter rows from 14 numbers each (see the host's `scatter_rows`).
  const scatterRows = (v) => {
    const out = [];
    for (let i = 0; i + 13 < v.length; i += 14) {
      out.push({
        scatter: v[i], row: v[i + 1], item: v[i + 2], stage: v[i + 3], age: v[i + 4], data: [v[i + 5], v[i + 6]],
        position: { x: v[i + 7], y: v[i + 8], z: v[i + 9] }, turnDegrees: v[i + 10], scale: v[i + 11],
        cell: v[i + 12], distance: v[i + 13],
      });
    }
    return out;
  };
  const query = (q, o) => {
    const opts = o ?? {};
    const quat = opts.rotation;
    return JSON.stringify({
      shape: q.shape,
      at: vec(q.at),
      dir: vec(q.dir),
      max: q.max === undefined ? undefined : q.max,
      rotation: quat && typeof quat === "object" ? [quat.x ?? quat[0], quat.y ?? quat[1], quat.z ?? quat[2], quat.w ?? quat[3]] : undefined,
      layers: opts.layers,
      exclude: opts.exclude === undefined || opts.exclude === null ? undefined : idOf(opts.exclude),
      skip_sensors: opts.skipSensors,
    });
  };
  const hitOf = (hit) => (hit ? { ...hit, entity: new Entity(hit.entity) } : null);
  const startState = (state) => (state === undefined ? undefined : JSON.stringify(state));
  const json = (v) => JSON.stringify(v === undefined ? {} : v);

  // Timers of the entity whose turn it is: { next, list: [{ id, at, every, call, arg }] }.
  let turn = null;
  const timerName = (fn) => {
    if (!turn) throw new Error("script.no_turn: timers can only be set while a hook runs");
    const name = typeof fn === "function" ? fn.name : fn;
    if (typeof name !== "string" || typeof turn.mod[name] !== "function" || (typeof fn === "function" && turn.mod[name] !== fn))
      throw new Error(`script.timer_function: timers call an exported function of this script; \`${String(name)}\` is not one`);
    return name;
  };
  const schedule = (delay, every, fn, arg) => {
    const call = timerName(fn);
    const t = (turn.timers ??= { next: 1, list: [] });
    const id = t.next++;
    t.list.push({ id, at: h.tick() + delay, every, call, arg: arg === undefined ? null : JSON.parse(JSON.stringify(arg)) });
    turn.used = true;
    return id;
  };
  const matches = (t, which) =>
    which === undefined || (typeof which === "number" ? t.id === which : t.call === (typeof which === "function" ? which.name : which));

  // Job arguments as the native side reads them (see `parse_job_args`).
  const jobRef = (mode) => (x, entity) => {
    const e = entity === undefined || entity === null ? -1 : idOf(entity);
    return Object.freeze(typeof x === "string" ? { mode, data: x, entity: e } : { mode, array: x });
  };
  const jobArg = (a) => (typeof a === "string" ? { mode: "write", data: a, entity: -1 } : ArrayBuffer.isView(a) ? { mode: "write", array: a } : a);
  const jobRun = (path, fn, args, options) => {
    if (args !== undefined && !Array.isArray(args)) throw new Error("jobts.args: job arguments are an array, in parameter order");
    const chunk = options && options.chunk !== undefined ? options.chunk : 0;
    return h.jobs_run(String(path), String(fn), (args ?? []).map(jobArg), chunk);
  };
  const jobs = Object.freeze({
    run: jobRun,
    sum: (path, fn, args, options) => jobRun(path, fn, args, options).reduce((a, b) => a + b, 0),
    get: (name, entity) => h.jobs_get(entity === undefined || entity === null ? -1 : idOf(entity), String(name)) ?? null,
    set: (name, values, entity) => h.jobs_set(entity === undefined || entity === null ? -1 : idOf(entity), String(name), values),
    read: jobRef("read"),
    whole: jobRef("whole"),
    write: jobRef("write"),
    chunkStart: Object.freeze({ mode: "chunk_start" }),
  });

  const engine = Object.freeze({
    jobs,
    get tick() {
      return h.tick();
    },
    get dt() {
      return h.dt();
    },
    // Decision 0357: the speed asked, never the speed reached (that differs by machine).
    get time() {
      const [tick, gameTick, gameSeconds, paused, asked, maxScale] = h.time_info();
      return Object.freeze({ tick, gameTick, gameSeconds, paused: paused > 0, asked, maxScale });
    },
    rand: () => h.rand(),
    action: (name) => h.action(name),
    pressed: (name) => h.pressed(name),
    justPressed: (name) => h.just_pressed(name),
    // The pointer and the window's shape (decision 0512): recorded actions the window sets.
    get pointer() {
      const [x, y, inside, hover] = h.pointer();
      return Object.freeze({ x, y, inside: inside > 0, hover: hover >= 1 && h.exists(hover) ? new Entity(hover) : null });
    },
    get screen() {
      return Object.freeze({ aspect: h.pointer()[4] });
    },
    screenRay: (x, y, camera) => parse(h.screen_ray(Number(x), Number(y), camera === undefined || camera === null ? undefined : idOf(camera))) ?? null,
    worldToScreen: (position, camera) =>
      parse(h.world_to_screen(vec(position) ?? [0, 0, 0], camera === undefined || camera === null ? undefined : idOf(camera))) ?? null,
    // A missing detail must not be passed as `undefined` (the native side takes an optional
    // string and refuses an explicit undefined).
    listen: (kind) => h.listen(String(kind), true),
    unlisten: (kind) => h.listen(String(kind), false),
    command: (name, help) => h.command(String(name), help === undefined ? "" : String(help)),
    emit: (kind, detail) => (detail === undefined ? h.emit(String(kind)) : h.emit(String(kind), JSON.stringify(detail))),
    // Requests are events the save host reads after the tick (decision 0370); no detail
    // keys are sent for missing arguments, so `save()` stays an autosave.
    save: (slot, label) => {
      const d = {};
      if (slot !== undefined && slot !== null) d.slot = String(slot);
      if (label !== undefined && label !== null) d.label = String(label);
      return Object.keys(d).length === 0 ? h.emit("save_request") : h.emit("save_request", JSON.stringify(d));
    },
    load: (slot) => (slot === undefined || slot === null ? h.emit("load_request") : h.emit("load_request", JSON.stringify({ slot: String(slot) }))),
    // No slot, no request: a delete always names its slot (decision 0916).
    deleteSave: (slot) => (slot === undefined || slot === null ? undefined : h.emit("delete_request", JSON.stringify({ slot: String(slot) }))),
    saveSlot: (slot) => h.action("save.slot." + String(slot)),
    // Debug shapes (TLS-2): write-only, drawn by `observe_screenshot` with `debug: ["script"]`.
    // Options: `color` as [r, g, b, a] (0 to 1) and `frames` (ticks to keep it, default 1).
    debug: {
      line: (a, b, o) => h.debug_shape("line", JSON.stringify({ ...(o ?? {}), a: vec(a), b: vec(b) })),
      box: (center, half, o) => h.debug_shape("box", JSON.stringify({ ...(o ?? {}), center: vec(center), half: vec(half) })),
      sphere: (center, radius, o) => h.debug_shape("sphere", JSON.stringify({ ...(o ?? {}), center: vec(center), radius: Number(radius) })),
      text: (at, text, o) => h.debug_shape("text", JSON.stringify({ ...(o ?? {}), at: vec(at), text: String(text) })),
    },
    log: (...parts) => h.log(parts.map((p) => (typeof p === "string" ? p : JSON.stringify(p))).join(" ")),
    entity: (id) => (h.exists(id) ? new Entity(id) : null),
    find: (name) => {
      const id = h.find(String(name));
      return id === undefined || id === null ? null : new Entity(id);
    },
    query: (name) => h.query(name).map((id) => new Entity(id)),
    tagged: (tag) => h.tagged(String(tag)).map((id) => new Entity(id)),
    // Easing and curves (decision 0352). `ease` and `Curve.at` are the engine's own functions.
    ease: (name, t) => h.ease(String(name), Number(t)),
    // Noise (decision 0353): defaults are seed 0, gradient noise, 4 octaves, 2 and 0.5.
    noise2: (x, y, seed = 0, kind = 1) => h.noise2(Number(x), Number(y), Number(seed), Number(kind)),
    noise3: (x, y, z, seed = 0, kind = 1) =>
      h.noise3(Number(x), Number(y), Number(z), Number(seed), Number(kind)),
    fbm2: (x, y, seed = 0, kind = 1, octaves = 4, lacunarity = 2, gain = 0.5) =>
      h.fbm2(Number(x), Number(y), Number(seed), Number(kind), Number(octaves), Number(lacunarity), Number(gain)),
    curve: (keys) => {
      const modes = { step: 0, linear: 1, cubic: 2 };
      if (!Array.isArray(keys)) throw new Error("script.bad_value: curve keys must be a list of { t, v, mode? }");
      const flat = [];
      for (const k of keys) {
        const m = k && k.mode !== undefined ? modes[k.mode] : 1;
        if (!k || typeof k.t !== "number" || typeof k.v !== "number" || m === undefined)
          throw new Error("script.bad_value: a curve key is { t: number, v: number, mode?: 'step' | 'linear' | 'cubic' }");
        flat.push(k.t, k.v, m);
      }
      h.curve_at(flat, 0);
      return Object.freeze({ at: (t) => h.curve_at(flat, Number(t)) });
    },
    // Eases a number field of one of the entity's components to `to` over `seconds`, from its
    // value now. Adds an entry to the entity's `Tweens`, replacing one for the same path.
    tween: (entity, path, to, seconds, o) => {
      const opts = o ?? {};
      const id = idOf(entity);
      if (!(id >= 0) || !h.exists(id)) throw new Error(`script.no_entity: tween needs an entity, got ${String(entity)}`);
      const p = String(path);
      const dot = p.indexOf(".");
      if (dot < 1 || dot === p.length - 1)
        throw new Error(`script.bad_value: tween path \`${p}\` must be a component, a dot and a field, like \`Tint.a\``);
      const e = new Entity(id);
      let from = opts.from;
      if (from === undefined) {
        let v = e.get(p.slice(0, dot));
        if (v === undefined) throw new Error(`script.no_component: entity ${id} has no ${p.slice(0, dot)} to tween`);
        for (const k of p.slice(dot + 1).split(".")) v = v === undefined || v === null ? undefined : v[k];
        from = v;
      }
      if (typeof from !== "number" || typeof to !== "number" || !Number.isFinite(from) || !Number.isFinite(to))
        throw new Error(`script.bad_value: tween \`${p}\` needs a number field and a number target (name \`from\` if the field is not readable)`);
      const ease = String(opts.ease ?? "Linear");
      h.ease(ease, 0);
      const forever = opts.repeat === Infinity;
      const repeat = forever ? 0 : opts.repeat === undefined ? 0 : Math.floor(Number(opts.repeat));
      if (!(repeat >= 0) || repeat > 4294967295) throw new Error("script.bad_value: tween `repeat` is a count of extra plays >= 0, or Infinity");
      const delay = opts.delay === undefined || opts.delay === 0 ? 0 : ticksOf(opts.delay, "tween delay");
      const list = (e.get("Tweens")?.list ?? []).filter((t) => t.path !== p);
      list.push({
        path: p, from, to, start: h.tick() + delay, length: ticksOf(seconds, "tween seconds"),
        ease, repeat, forever, yoyo: opts.yoyo === true,
      });
      e.set("Tweens", { list });
    },
    resource: (name) => parse(h.resource(name)),
    raycast: (origin, direction, maxDistance, exclude) => {
      const v = (a) => [a.x, a.y, a.z ?? 0].map((c) => (typeof c === "number" ? c : 0));
      const hit = parse(h.raycast(v(origin), v(direction), maxDistance === undefined ? 1000 : maxDistance, exclude === undefined || exclude === null ? undefined : idOf(exclude)));
      if (hit) hit.entity = new Entity(hit.entity);
      return hit ?? null;
    },
    // Tile maps (decision 0440): column x, row y (row 0 at the top), layer default 0.
    tile: (map, x, y, layer) => h.tile(idOf(map), x, y, layer ?? 0),
    setTile: (map, x, y, symbol, layer) => h.set_tile(idOf(map), x, y, String(symbol), layer ?? 0),
    // Paths (decision 0426): a world point and direction at a distance along a Path entity.
    pathAt: (path, distance) => {
      const v = h.path_at(idOf(path), distance);
      return v.length ? { x: v[0], y: v[1], z: v[2], tangent: { x: v[3], y: v[4], z: v[5] }, length: v[6] } : null;
    },
    // Ground (decision 0430): height in metres (NaN off the ground); edits as terrain_edit.
    groundHeight: (x, z) => h.ground_height(x, z),
    groundEdit: (e) => h.ground_edit(String(e.mode), [e.x, e.z, e.radius, e.amount, e.layer ?? 0, e.height ?? 0].map(Number)),
    groundStore: (store, x, z) => h.ground_store(String(store), Number(x), Number(z)),
    groundStoreEdit: (e) => h.ground_store_edit(String(e.mode), [e.store, e.to ?? "", e.kind ?? ""].map(String), [e.x, e.z, e.radius ?? 0, e.amount].map(Number)),
    // Fluids (decision 0719): world x, z; an area is a circle (radius 0: one cell); m3.
    fluidDepth: (x, z) => h.fluid_sample(x, z)[0] ?? 0,
    fluidSurface: (x, z) => h.fluid_sample(x, z)[1] ?? null,
    fluidVolume: (kind, x, z, radius) => h.fluid_volume(String(kind ?? ""), x, z, radius ?? 0),
    fluidAdd: (kind, x, z, radius, volume) => h.fluid_add(String(kind), x, z, radius ?? 0, volume),
    fluidRemove: (kind, x, z, radius, volume) => h.fluid_remove(String(kind ?? ""), x, z, radius ?? 0, volume ?? 0),
    // Crowds (decision 0492): rows of a Crowd entity; a filter { goal, kind, tag, near: [x, y, z, r] }.
    crowdAdd: (crowd, at, goal, kind, tag) => h.crowd_add(idOf(crowd), vec(at).map(Number), goal, kind ?? 0, tag ?? 0),
    crowdRemove: (crowd, row) => h.crowd_remove(idOf(crowd), row),
    crowdGoal: (crowd, goal, filter) => h.crowd_goal(idOf(crowd), goal, crowdFilter(filter)),
    crowdGoalRow: (crowd, row, goal) => h.crowd_goal_row(idOf(crowd), row, goal),
    // A target of its own (NAV-8): [x, y, z], { row }, or { entity }.
    crowdSend: (crowd, row, to) => {
      if (to && to.row !== undefined) return h.crowd_send(idOf(crowd), row, 1, Number(to.row), 0, 0);
      if (to && to.entity !== undefined) return h.crowd_send(idOf(crowd), row, 2, idOf(to.entity), 0, 0);
      const v = vec(to);
      return h.crowd_send(idOf(crowd), row, 0, Number(v[0]), Number(v[1]), Number(v[2]));
    },
    // Many rows at once (decision 0827): points as [x, y, z] or { x, y, z }, sent flat.
    crowdAddMany: (crowd, points, goal, kind, tag) =>
      h.crowd_add_many(idOf(crowd), points.flatMap((p) => vec(p).map(Number)), goal, kind ?? 0, tag ?? 0),
    crowdSendMany: (crowd, rows, to) =>
      h.crowd_send_many(idOf(crowd), rows.map(Number), to.flatMap((p) => vec(p).map(Number))),
    // A row's look (ANI-12): { second: {r, g, b, a}, fade, patch, place, hide }; {} clears it.
    crowdLook: (crowd, row, look) => {
      const l = look ?? {};
      const c = l.second ?? {};
      return h.crowd_look(idOf(crowd), row, [c.r ?? 1, c.g ?? 1, c.b ?? 1, c.a ?? 0, l.fade ?? 1, l.patch ?? 0, l.place ?? 0, l.hide ?? 0].map(Number));
    },
    // A body's part per place (ANI-14): 0 the surface, k the place's k-th variant.
    bodyParts: (index, parts) => h.body_parts(Number(index), (parts ?? []).map(Number)),
    bodyMidParts: (index, parts) => h.body_mid_parts(Number(index), (parts ?? []).map(Number)),
    // A row's body (ANI-13): its index in the body table, 0 none.
    crowdBody: (crowd, row, body) => h.crowd_body(idOf(crowd), row, Number(body ?? 0)),
    // A row's pose (decision 0953): { clip, yaw_degrees }; null takes it away.
    crowdPose: (crowd, row, pose) => h.crowd_pose(idOf(crowd), row, pose ? Number(pose.clip) : -1, Number(pose?.yaw_degrees ?? 0)),
    // A body (ANI-13): a byte per shape channel (null or undefined leaves it at the bake's own
    // value) and a stance 0 to 1.
    bodySet: (index, channels, stance, legs) => h.body_set(Number(index), (channels ?? []).map((v) => (v === null || v === undefined ? -1 : Number(v))), Number(stance ?? 0), (legs ?? []).map(Number)),
    // Parts of a full character (ANI-17): under a ray or nearest a point, and held off the body.
    bodyPick: (entity, from, way, most) => {
      const v = (a) => [a.x, a.y, a.z ?? 0].map(Number);
      return parse(h.body_pick(idOf(entity), v(from), way ? v(way) : [], Number(most ?? 10))) ?? null;
    },
    bodyEase: (entity, parts) =>
      h.body_ease(idOf(entity), (parts ?? []).map((p) => String(p.place)), (parts ?? []).flatMap((p) => [p.layer ?? 0, p.lift ?? 0, p.shift?.x ?? 0, p.shift?.y ?? 0, p.shift?.z ?? 0, p.mark ?? 0].map(Number))),
    // Who stands near whom (NAV-9): one list of rows per row asked.
    crowdNear: (crowd, rows, radius, max) => h.crowd_near(idOf(crowd), (rows ?? []).map(Number), Number(radius), Number(max)),
    crowdPace: (crowd, row, pace) => h.crowd_pace(idOf(crowd), row, pace),
    crowdSetData: (crowd, row, tag, data) => h.crowd_set_data(idOf(crowd), row, tag, (data ?? [0, 0]).map(Number)),
    crowdCount: (crowd, filter) => h.crowd_count(idOf(crowd), crowdFilter(filter)),
    crowdRow: (crowd, row) => {
      const v = h.crowd_row(idOf(crowd), row);
      if (v.length === 0) return null;
      return {
        position: { x: v[0], y: v[1], z: v[2] }, velocity: { x: v[3], y: v[4], z: v[5] },
        status: ["free", "waiting", "moving", "arrived", "blocked", "out"][v[6]],
        goal: v[7], kind: v[8], tag: v[9], data: [v[10], v[11]], band: v[12], pace: v[13],
      };
    },
    crowdTake: (crowd, row) => new Entity(h.crowd_take(idOf(crowd), row)),
    crowdPut: (entity) => h.crowd_put(idOf(entity)),
    // Scatter rows (decision 0581): copies of a Scatter with a ScatterState; a filter
    // { item, stage, near: [x, z, r], cells: [from, to] }.
    scatterTake: (scatter, row) => new Entity(h.scatter_take(idOf(scatter), row)),
    scatterPut: (entity) => h.scatter_put(idOf(entity)),
    scatterPlant: (scatter, item, at, o) =>
      h.scatter_plant(idOf(scatter), [item, o?.stage ?? 0, ...vec(at), o?.turnDegrees ?? 0, o?.scale ?? 1].map(Number)),
    scatterSetStage: (scatter, stage, filter, limit) => h.scatter_set_stage(idOf(scatter), scatterFilter(filter), stage, limit ?? 10000),
    scatterSetData: (scatter, row, data) => h.scatter_set_data(idOf(scatter), row, Number(data[0]), Number(data[1])),
    scatterCount: (scatter, filter) => h.scatter_count(idOf(scatter), scatterFilter(filter)),
    scatterRow: (scatter, row) => scatterRows(h.scatter_row(idOf(scatter), row))[0] ?? null,
    scatterNear: (scatter, at, radius, limit, page) => {
      const n = Math.min(limit ?? 16, 64);
      return scatterRows(h.scatter_near(idOf(scatter ?? 0), [...vec(at), radius].map(Number), n, n * (page ?? 0)));
    },
    scatterRay: (origin, dir, max, scatter) =>
      scatterRows(h.scatter_ray(idOf(scatter ?? 0), vec(origin).map(Number), vec(dir).map(Number), max ?? 100))[0] ?? null,
    // Routes (decision 0488): over a NavArea or NavSurface; null when this tick's queries are
    // used up or the area is not baked yet.
    navPath: (surface, from, to, clearance) => {
      const v = h.nav_path(idOf(surface), vec(from).map(Number), vec(to).map(Number), clearance ?? 0);
      if (v.length === 0) return null;
      const corners = [];
      let length = 0;
      for (let i = 1; i + 2 < v.length; i += 3) {
        const c = { x: v[i], y: v[i + 1], z: v[i + 2] };
        const p = corners[corners.length - 1];
        if (p) length += Math.sqrt((c.x - p.x) ** 2 + (c.y - p.y) ** 2 + (c.z - p.z) ** 2);
        corners.push(c);
      }
      return { corners, length, complete: v[0] === 1 };
    },
    navReachable: (surface, from, to, clearance) => {
      const v = h.nav_path(idOf(surface), vec(from).map(Number), vec(to).map(Number), clearance ?? 0);
      return v.length === 0 ? null : v[0] === 1;
    },
    // Weather (decision 0424): world x, z; a sample in m/s, 0-1, mm/h, C; reads in grid units.
    weatherSample: (x, z) => {
      const v = h.weather_sample(x, z);
      return v.length ? { wind: [v[0], v[1]], cloud: v[2], rain: v[3], temperature: v[4], humidity: v[5], snow: v[6] > 0 } : null;
    },
    weatherRead: (quantity, x, z, cellM, nx, nz, out) => {
      const r = [x, z, cellM, nx, nz];
      if (!r.every(Number.isInteger) || !(cellM >= 1) || !(nx >= 1) || !(nz >= 1))
        throw new Error("script.bad_value: weatherRead takes whole metres x, z, cellM >= 1 and counts nx, nz >= 1");
      const v = h.weather_read(String(quantity), r);
      if (!out) return v;
      out.length = v.length;
      for (let i = 0; i < v.length; i++) out[i] = v[i];
      return out;
    },
    weatherSet: (area, values) => {
      const a = area ?? {};
      const [shape, nums] = a.line ? [2, [...a.line, a.width ?? 0]] : a.rect ? [1, a.rect] : a.x !== undefined ? [0, [a.x, a.z, a.radius ?? 0]] : [3, []];
      const v = values ?? {};
      const n = (x) => (x === undefined || x === null ? NaN : Number(x));
      const wind = v.wind ?? [];
      return h.weather_set(shape, nums.map(Number), [n(wind[0]), n(wind[1]), n(v.cloud), n(v.rain), n(v.temperature), n(v.humidity)]);
    },
    weatherWarmth: (area, celsius, world, face) => {
      const a = area ?? {};
      const [shape, nums] = area === "shift" ? [4, []] : a.line ? [2, [...a.line, a.width ?? 0]] : a.rect ? [1, a.rect] : a.x !== undefined ? [0, [a.x, a.z, a.radius ?? 0]] : [3, []];
      return h.weather_warmth(shape, nums.map(Number), Number(celsius), world === undefined || world === null ? -1 : Number(world), Number(face ?? 0));
    },
    // `state` is what the new entity's first `start` sees as `self.state`.
    spawn: (components, name, state) =>
      new Entity(h.spawn(json(components), name === undefined ? undefined : String(name), startState(state))),
    clone: (source, overrides, name, state) =>
      new Entity(h.clone(idOf(source), json(overrides), name === undefined ? undefined : String(name), startState(state))),
    // A copy of a prefab listed in the scene's PrefabSet; `options`: { at, overrides, state }.
    spawnPrefab: (file, options, name) => {
      const o = options ?? {};
      return new Entity(
        h.spawn_prefab(String(file), JSON.stringify(o.at ?? null), json(o.overrides), name === undefined ? undefined : String(name), startState(o.state)),
      );
    },
    // A sound at a point (`at`), or one that follows an entity (`follow`); volume, pitch and bus
    // are optional. A one-shot: it ends by itself or by `stopSound`.
    playSound: (sound, options) => {
      const o = options ?? {};
      const at = o.at === undefined || o.at === null ? null : vec(o.at);
      const follow = o.follow === undefined || o.follow === null ? null : idOf(o.follow);
      if (follow !== null && !(follow >= 0)) throw new Error("script.bad_value: playSound `follow` must be an entity");
      h.play_sound(
        JSON.stringify({ sound: String(sound), at, entity: follow, volume: o.volume, pitch: o.pitch, bus: o.bus === undefined ? null : String(o.bus) }),
      );
    },
    // A caption with no sound (decision 0687): `key` is a string-table key (`text` is shown when
    // the game has no tables); options: { speaker, importance 0..3, seconds, pan -1..1 }.
    caption: (key, options) => {
      const o = options ?? {};
      h.caption(
        JSON.stringify({ key: String(key), text: o.text === undefined ? "" : String(o.text), speaker: o.speaker === undefined ? "" : String(o.speaker), importance: o.importance, seconds: o.seconds, pan: o.pan }),
      );
    },
    stopSound: (entity, fade) => h.stop_sound(idOf(entity), fade === undefined ? 0 : fade),
    setResource: (name, value) => h.set_resource(String(name), JSON.stringify(value === undefined ? null : value)),
    // Scene composition (decisions 0348, 0349). Game state is one JSON object in the
    // `GameState` resource; its value rule keeps the text canonical, so key order never shows.
    game: Object.freeze({
      get: (key) => {
        const g = parse(h.resource("GameState"));
        const v = g ? JSON.parse(g.data || "{}")[String(key)] : undefined;
        return v === undefined ? undefined : v;
      },
      set: (key, value) => {
        const g = parse(h.resource("GameState"));
        const o = g ? JSON.parse(g.data || "{}") : {};
        if (value === undefined || value === null) delete o[String(key)];
        else o[String(key)] = JSON.parse(JSON.stringify(value));
        h.set_resource("GameState", JSON.stringify({ data: JSON.stringify(o) }));
      },
    }),
    // World cells (decision 0377): a cell's state, the cell holding a point, a point's band.
    cells: Object.freeze({
      state: (x, z) => h.cell_state(x, z),
      at: (p) => parse(h.cell_at(p.x, p.y ?? 0, p.z ?? 0)),
      band: (p) => {
        const b = h.cell_band(p.x, p.y ?? 0, p.z ?? 0);
        return b < 0 ? null : b;
      },
      // Cell positions (decision 0379).
      size: () => {
        const m = h.cell_size();
        return m > 0 ? m : null;
      },
      relative: (from, to) => {
        const v = h.cell_relative(idOf(from), idOf(to));
        return v.length === 3 ? { x: v[0], y: v[1], z: v[2] } : null;
      },
      split: (p) => {
        const m = h.cell_size();
        if (!(m > 0)) return null;
        const c = { x: Math.floor(p.x / m), y: Math.floor((p.y ?? 0) / m), z: Math.floor(p.z / m) };
        return { cell: c, offset: { x: p.x - c.x * m, y: (p.y ?? 0) - c.y * m, z: p.z - c.z * m } };
      },
      join: (cell, offset) => {
        const m = h.cell_size();
        if (!(m > 0)) return null;
        return { x: cell.x * m + offset.x, y: cell.y * m + offset.y, z: cell.z * m + offset.z };
      },
    }),
    // Requests honoured after the tick, appended so several in one tick all run.
    addScene: (path, tag) => {
      const a = parse(h.resource("SceneAdd")) ?? { list: [] };
      a.list.push({ path: String(path), tag: tag === undefined || tag === null ? "" : String(tag) });
      h.set_resource("SceneAdd", JSON.stringify(a));
    },
    removeScene: (tag) => {
      const r = parse(h.resource("SceneRemove")) ?? { tags: [] };
      r.tags.push(String(tag));
      h.set_resource("SceneRemove", JSON.stringify(r));
    },
    // A problem report from the shipped game (decision 0578): the host writes the folder
    // when `serial` rises; the world only counts the requests, so a replay makes the same.
    reportProblem: (note) => {
      const r = parse(h.resource("ReportRequest")) ?? { serial: 0, note: "" };
      const text = note === undefined || note === null ? "" : String(note).slice(0, 200);
      h.set_resource("ReportRequest", JSON.stringify({ serial: r.serial + 1, note: text }));
    },
    // Shapes: { Ball: { radius } }, { Cuboid: { half_extents } }, { Capsule: { half_height, radius } },
    // { Cylinder: { half_height, radius } }. Options: rotation, layers, exclude, skipSensors.
    overlap: (shape, at, options) => parse(h.overlap(query({ shape, at }, options))).map((id) => new Entity(id)),
    shapeCast: (shape, from, direction, max, options) =>
      hitOf(parse(h.shape_cast(query({ shape, at: from, dir: direction, max }, options)))),
    raycastAll: (origin, direction, max, options) =>
      parse(h.ray_all(query({ at: origin, dir: direction, max }, options))).map(hitOf),
    // A blast request, applied to the bodies in the next physics step (PHY-7).
    blast: (at, radius, impulse, options) => {
      const o = options ?? {};
      const p = vec(at);
      const falloff = { linear: "Linear", sharp: "Sharp", flat: "Flat" }[o.falloff ?? "linear"];
      const fin = (n) => typeof n === "number" && Number.isFinite(n);
      if (!Array.isArray(p) || !p.every(fin) || !fin(radius) || radius <= 0 || !fin(impulse) || !fin(o.lift ?? 0) || !falloff)
        throw new Error("script.bad_value: blast needs a point, a radius above 0, an impulse, and falloff linear, sharp or flat");
      const a = parse(h.resource("Blasts")) ?? { list: [] };
      a.list.push({ at: { x: p[0], y: p[1], z: p[2] }, radius, impulse, falloff, lift: o.lift ?? 0 });
      h.set_resource("Blasts", JSON.stringify(a));
    },
    // Structure requests, applied before the next physics step (PHY-16, decision 0626).
    structurePieces: (structure, change) => {
      const c = change ?? {};
      const names = (l) => (l === undefined ? [] : Array.isArray(l) ? l.map(String) : [String(l)]);
      structureAsk({ structure: idOf(structure), add: names(c.add), remove: names(c.remove), free: [] });
    },
    structureBreak: (structure, blow) => {
      const b = blow ?? {};
      const fin = (n) => typeof n === "number" && Number.isFinite(n);
      const p = b.at === undefined ? [0, 0, 0] : vec(b.at);
      const radius = b.at === undefined ? 0 : b.radius;
      const strength = b.strength ?? 0;
      if (!Array.isArray(p) || !p.every(fin) || !fin(radius) || radius < 0 || (b.at !== undefined && radius <= 0) || !fin(strength) || strength < 0)
        throw new Error("script.bad_value: structureBreak needs pieces, or a point with a radius above 0 and a strength of 0 or more");
      const free = b.pieces === undefined ? [] : b.pieces.map(String);
      structureAsk({ structure: idOf(structure), add: [], remove: [], free, at: { x: p[0], y: p[1], z: p[2] }, radius, strength });
    },
    destroy: (e, seconds) => h.destroy(idOf(e), seconds === undefined || seconds === 0 ? 0 : ticksOf(seconds, "destroy delay")),
    after: (seconds, fn, arg) => schedule(ticksOf(seconds, "after"), 0, fn, arg),
    afterTicks: (ticks, fn, arg) => {
      if (!Number.isInteger(ticks) || ticks < 1) throw new Error(`script.bad_value: ticks must be a whole number >= 1, got ${ticks}`);
      return schedule(ticks, 0, fn, arg);
    },
    every: (seconds, fn, arg, firstSeconds) => {
      const every = ticksOf(seconds, "every");
      return schedule(firstSeconds === undefined ? every : ticksOf(firstSeconds, "first delay"), every, fn, arg);
    },
    cancel: (which) => {
      if (!turn) throw new Error("script.no_turn: timers can only be cancelled while a hook runs");
      if (!turn.timers) return 0;
      const before = turn.timers.list.length;
      turn.timers.list = turn.timers.list.filter((t) => !matches(t, which));
      if (turn.timers.list.length !== before) turn.used = true;
      return before - turn.timers.list.length;
    },
    pending: (which) => (turn && turn.timers ? turn.timers.list.filter((t) => matches(t, which)).length : 0),
    // Slow systems (decision 0355): the engine hands `fn(self, from, to)` the next slice of
    // `count` units each tick, so one pass takes `seconds` of game time.
    everySliced: (seconds, count, fn) => {
      const call = timerName(fn);
      if (!Number.isInteger(count) || count < 0) throw new Error(`script.bad_value: count must be a whole number >= 0, got ${count}`);
      h.slow_set(call, ticksOf(seconds, "everySliced"), count);
    },
    cancelSliced: (fn) => {
      if (!turn) throw new Error("script.no_turn: slow systems can only be cancelled while a hook runs");
      return h.slow_cancel(typeof fn === "function" ? fn.name : String(fn)) ? 1 : 0;
    },
    send: (target, kind, detail) => {
      if (!turn) throw new Error("script.no_turn: messages can only be sent while a hook runs");
      const id = idOf(target);
      if (!h.exists(id)) throw new Error(`script.no_entity: entity ${id} does not exist`);
      if (!h.has(id, "Script")) throw new Error(`script.no_script: entity ${id} has no script to receive messages`);
      const inbox = parse(h.get(id, "ScriptInbox"));
      const list = inbox ? JSON.parse(inbox.data) : [];
      if (list.length >= INBOX_MAX) {
        list.splice(0, list.length - INBOX_MAX + 1);
        if (!fullInboxes.has(id)) {
          if (fullInboxes.size >= SHARED_MAX) fullInboxes.clear();
          fullInboxes.add(id);
          h.log(`script.inbox_full: entity ${id} has ${INBOX_MAX} messages waiting (switched off?); the oldest are dropped`);
        }
      }
      list.push({ from: turn.id, kind: String(kind), detail: detail === undefined ? null : JSON.parse(JSON.stringify(detail)) });
      h.set(id, "ScriptInbox", JSON.stringify({ data: JSON.stringify(list) }));
    },
  });

  const define = (name, value) =>
    Object.defineProperty(globalThis, name, { value, writable: false, enumerable: false, configurable: false });
  define("engine", engine);
  define("console", Object.freeze({ log: engine.log, warn: engine.log, error: engine.log }));
  // One entity's turn: start (first time only), contact hooks, clip events, then update.
  // A hook must not be async: the work after its first `await` would run outside the turn,
  // unsaved, and what it throws would reach nobody.
  const sync = (r, fn) => {
    if (r instanceof Promise) {
      r.catch(() => {});
      throw new Error(`script.async_hook: \`${fn.name}\` returned a Promise; hooks must be plain functions (no \`async\`)`);
    }
  };
  const each = (fn, self, others) => {
    if (typeof fn === "function") for (const o of others) sync(fn(self, new Entity(o)), fn);
  };
  // Promises rejected with no handler yet (from the engine's rejection tracker), reported as
  // the error of the call whose jobs were drained. A handler added later takes one back out.
  const rejected = [];
  define("__rejected", (reason, handled) => {
    if (handled) {
      const i = rejected.indexOf(reason);
      if (i >= 0) rejected.splice(i, 1);
    } else if (rejected.length < 16) {
      rejected.push(reason);
    }
  });
  define("__takeRejected", () => {
    if (!rejected.length) return undefined;
    const first = rejected[0];
    rejected.length = 0;
    return `script.unhandled_rejection: a promise was rejected and nothing handled it: ${errorText(first)}`;
  });
  const errorText = (e) =>
    e instanceof Error ? (e.stack ? `${e.message}\n${e.stack.trimEnd()}` : e.message) : JSON.stringify(e) ?? String(e);
  // Timers due this tick, in (tick, id) order. A one-shot timer is removed before its
  // call; a repeating one is moved to its next tick first. Cancelled ones are skipped.
  const fire = (mod, self) => {
    const now = h.tick();
    const due = turn.timers.list.filter((t) => t.at <= now).sort((a, b) => a.at - b.at || a.id - b.id);
    for (const t of due) {
      if (!turn.timers.list.includes(t)) continue;
      turn.used = true;
      if (t.every > 0) t.at = now + t.every;
      else turn.timers.list = turn.timers.list.filter((x) => x !== t);
      const f = mod[t.call];
      if (typeof f !== "function") throw new Error(`script.timer_function: \`${t.call}\` is no longer exported; its timer was dropped`);
      sync(f(self, t.arg), f);
    }
  };
  // Returns [state text | null, timers text | null, error text | null], each only when there
  // is something to save: a state text that differs from the one the turn started from (or
  // the first one), a timers text that differs from the entity's, an error. Nothing at all
  // when none of these. `c` is absent when the entity had no contacts; timers are made on
  // first use (`turn.timers` stays null for an entity that never set one).
  // The `state` accessor of the entity whose turn it is, made once and shared by every turn:
  // a descriptor with two new functions per turn cost more than the rest of an empty turn.
  // Each turn's state text and whether it was touched live in that turn's `turn` object,
  // found from the entity through `turnOf`, so an entity kept past its turn still reads the
  // text its own turn started from, as before.
  // The accessor is reached with `this` the entity, or an object made from it
  // (`Object.create(self)`, `Reflect.get(self, "state", other)`), so the entity is the first
  // registered object on `this`'s prototype chain. A Proxy around the entity hides it: that
  // throws rather than losing a write.
  const turnOf = new WeakMap();
  const entityOf = (o) => {
    while (o !== null && typeof o === "object" && !turnOf.has(o)) o = Object.getPrototypeOf(o);
    if (o === null || typeof o !== "object") {
      throw new Error("script.state_receiver: `state` was reached through an object that is not the entity (a Proxy?); use the entity itself");
    }
    return o;
  };
  const ownState = {
    get() {
      const e = entityOf(this);
      const t = turnOf.get(e);
      t.touched = true;
      return own(e, t.stateText === "{}" ? {} : JSON.parse(t.stateText)).state;
    },
    set(value) {
      const e = entityOf(this);
      turnOf.get(e).touched = true;
      own(e, value);
    },
    enumerable: true,
    configurable: true,
  };
  define("__run", (mod, id, stateText, isNew, c, timersText, extra) => {
    const slow = extra ? extra[0] : undefined;
    const heard = extra ? extra[1] : undefined;
    const hadTimers = timersText !== undefined && timersText !== null;
    const now = { mod, id, used: hadTimers, timers: hadTimers ? (timersText ? JSON.parse(timersText) : { next: 1, list: [] }) : null, stateText, touched: isNew };
    turn = now;
    let state = null;
    let error = null;
    let self = null;
    try {
      self = new Entity(id);
      // Parsed on first use: a turn that never reads or sets `self.state` (a script that
      // thinks every few ticks, say) leaves its text as it was, with no parse and no
      // stringify. The first turn always goes through, so the saved text is the stringified one.
      turnOf.set(self, now);
      Object.defineProperty(self, "state", ownState);
      if (isNew && typeof mod.start === "function") sync(mod.start(self), mod.start);
      if (c) {
        each(mod.onCollisionEnter, self, c.collisionEnter);
        each(mod.onCollisionExit, self, c.collisionExit);
        each(mod.onTriggerEnter, self, c.triggerEnter);
        each(mod.onTriggerExit, self, c.triggerExit);
        if (c.animEvents && typeof mod.onAnimEvent === "function") for (const ev of JSON.parse(c.animEvents)) sync(mod.onAnimEvent(self, ev), mod.onAnimEvent);
      }
      // Messages: taken out of the inbox first, so a throwing handler does not see them again.
      const mail = h.inbox(id);
      if (mail !== undefined && mail !== null && mail !== "[]") {
        h.set(id, "ScriptInbox", JSON.stringify({ data: "[]" }));
        if (typeof mod.onMessage === "function") for (const m of JSON.parse(mail)) sync(mod.onMessage(self, m), mod.onMessage);
      }
      // Events of the previous tick it listens to (decision 0367), in log order.
      if (heard && typeof mod.onEvent === "function") for (const ev of JSON.parse(heard)) sync(mod.onEvent(self, ev), mod.onEvent);
      if (turn.timers && turn.timers.list.length) fire(mod, self);
      // This tick's slices of the entity's slow systems: [function, from, to] each.
      if (slow) for (const [call, from, to] of slow) {
        const f = mod[call];
        if (typeof f !== "function") throw new Error(`script.timer_function: \`${call}\` is no longer exported; its slice was dropped`);
        h.slow_begin();
        sync(f(self, from, to), f);
        h.slow_end(call);
      }
      sync(mod.update(self), mod.update);
      state = now.touched ? JSON.stringify(self.state ?? {}) : stateText;
    } catch (e) {
      error = errorText(e);
      // The first turn saves its state also when it threw, so `start` runs once (as in
      // Unity): run again, it would repeat its spawns and other effects every tick.
      if (isNew) {
        try {
          state = self === null ? stateText : JSON.stringify(self.state ?? {});
        } catch {
          state = stateText;
        }
      }
    }
    const timers = turn.used ? JSON.stringify(turn.timers) : null;
    turn = null;
    const saveState = state !== null && (isNew || state !== stateText) ? state : null;
    const saveTimers = timers !== null && timers !== timersText ? timers : null;
    if (error === null && saveTimers === null && saveState === null) return undefined;
    return [saveState, saveTimers, error];
  });
  // `onEnable` / `onDisable` when the entity was switched on or off (decision 0342). Going
  // off writes the tick into the timers (`off`); coming on moves every timer later by the
  // ticks spent off, so each keeps the time it had left.
  define("__switch", (mod, id, stateText, on, timersText) => {
    const hadTimers = timersText !== undefined && timersText !== null;
    turn = { mod, id, used: false, timers: hadTimers ? JSON.parse(timersText) : null };
    let state = null;
    let error = null;
    try {
      const now = h.tick();
      const t = turn.timers;
      if (t && on && typeof t.off === "number") {
        for (const x of t.list) x.at += now - t.off;
        delete t.off;
        turn.used = true;
      }
      const self = new Entity(id);
      own(self, JSON.parse(stateText));
      const f = on ? mod.onEnable : mod.onDisable;
      if (typeof f === "function") sync(f(self), f);
      // After the hook, so timers it set wait too.
      const after = turn.timers;
      if (!on && after && after.list.length && typeof after.off !== "number") {
        after.off = now;
        turn.used = true;
      }
      state = JSON.stringify(self.state ?? {});
    } catch (e) {
      error = errorText(e);
    }
    const timers = turn.used ? JSON.stringify(turn.timers) : null;
    turn = null;
    if (error === null && timers === null && state === stateText) return undefined;
    return [state, timers, error];
  });
  // `onDestroy` before the entity is removed. Timers set here are dropped with the entity.
  define("__destroy", (mod, id, stateText) => {
    turn = { mod, id, used: false, timers: { next: 1, list: [] } };
    let error = null;
    try {
      const self = new Entity(id);
      own(self, JSON.parse(stateText));
      if (typeof mod.onDestroy === "function") sync(mod.onDestroy(self), mod.onDestroy);
    } catch (e) {
      error = errorText(e);
    }
    turn = null;
    return [null, null, error];
  });
})();

// One use of every `engine` call and entity method of the generated typings, checked with
// `tsc --strict` by `typings_check.rs`. The test fails when a call has no line here.
export function update(self: Entity): void {
  const t: number = engine.tick + engine.dt + engine.rand();
  const time: number = engine.time.gameSeconds + engine.time.asked + (engine.time.paused ? 1 : 0);
  const a: number = engine.action("move");
  const down: boolean = engine.pressed("fire") || engine.justPressed("jump");
  engine.emit("sample", { t, a, down, time });
  engine.log("sample", t);
  engine.debug.line({ x: 0, y: 0, z: 0 }, { x: 1, y: 1, z: 1 }, { color: [1, 0, 0, 1], frames: 2 });
  engine.debug.box({ x: 0, y: 0, z: 0 }, { x: 1, y: 1, z: 1 });
  engine.debug.sphere({ x: 0, y: 0, z: 0 }, 1);
  engine.debug.text({ x: 0, y: 1, z: 0 }, "label");
  engine.save("slot-1", "Gate");
  engine.save();
  engine.load("slot-1");
  engine.load();
  engine.deleteSave("slot-1");
  const slot: number = engine.saveSlot("slot-1");
  engine.log(slot);
  const byId: Entity | null = engine.entity(1);
  const byName: Entity | null = engine.find("player");
  const withTransform: Entity[] = engine.query("Transform");
  const tagged: Entity[] = engine.tagged("enemy");
  const eased: number = engine.ease("QuadInOut", 0.25);
  const curved: number = engine.curve([{ t: 0, v: 0, mode: "cubic" }, { t: 1, v: 5 }]).at(0.5);
  engine.tween(self, "Transform.translation.y", 2, 1.5, { ease: "BackOut", delay: 0.5, repeat: 1, yoyo: true });
  engine.tween(1, "Tint.a", 0, 1, { from: 1, repeat: Infinity });
  const n2: number = engine.noise2(1.5, 2.5);
  const n3: number = engine.noise3(1.5, 2.5, 3.5, 7, 2);
  const layered: number = engine.fbm2(1.5, 2.5, 7, 1, 5, 2, 0.5);
  engine.log(eased, curved, n2, n3, layered);
  const mix = engine.resource("AudioMix");
  engine.setResource("AudioMix", mix as NonNullable<typeof mix>);
  const score: number = (engine.game.get("score") ?? 0) + 1;
  engine.game.set("score", score);
  const here = engine.cells.at({ x: 0, y: 0, z: 0 });
  const live: boolean = here !== null && engine.cells.state(here.x, here.z) === "live";
  const band: number | null = engine.cells.band({ x: 0, y: 0, z: 0 });
  if (live && band === 0) engine.log("full detail");
  engine.addScene("hud.scene.json", "hud");
  engine.removeScene("hud");
  engine.playSound("builtin:click", { at: { x: 0, y: 1, z: 0 }, volume: 0.5, pitch: 1 });
  engine.playSound("builtin:click", { follow: self, bus: "sfx" });
  engine.caption("npc.hello", { text: "Hello", speaker: "Mara", importance: 2, seconds: 3, pan: -0.5 });
  engine.stopSound(self, 0.1);
  const at = { x: 0, y: 0, z: 0 };
  const hits: Entity[] = engine.overlap({ Ball: { radius: 1 } }, at, { skipSensors: true });
  engine.blast(at, 6, 150, { falloff: "sharp", lift: 0.5 });
  engine.structurePieces(self, { add: ["Chimney"], remove: ["Door"] });
  engine.structureBreak(self, { at, radius: 2, strength: 10 });
  engine.structureBreak(7, { pieces: ["WallN1"] });
  const cast = engine.shapeCast({ Cuboid: { half_extents: [1, 1, 1] } }, at, { x: 0, y: -1, z: 0 }, 10, { exclude: self });
  const all = engine.raycastAll(at, { x: 0, y: -1, z: 0 }, 5, { layers: 1 });
  const ray = engine.raycast(at, { x: 0, y: -1, z: 0 }, 5, self);
  if (ray) {
    const d: number = ray.distance + ray.point.x + ray.normal.y;
    engine.log(d, ray.entity.id);
  }
  const p = engine.pointer;
  const aspect: number = engine.screen.aspect;
  const pick = p.inside ? engine.screenRay(p.x, p.y) : null;
  if (pick) engine.log(pick.origin.z + pick.direction.z, p.hover ? p.hover.id : 0, aspect);
  const shown = engine.worldToScreen({ x: 0, y: 1, z: 0 }, 1);
  if (shown && shown.inFront) engine.log(shown.x + shown.y + shown.depth);
  const map = engine.find("map");
  if (map) {
    const cell: string = engine.tile(map, 1, 2, 0);
    engine.setTile(map, 1, 2, cell, 0);
    const on = engine.pathAt(map, 12.5);
    if (on) engine.log(on.x + on.tangent.z + on.length);
    const ground: number = engine.groundHeight(3, 4);
    const changed: number = engine.groundEdit({ mode: "raise", x: 3, z: 4, radius: 2, amount: ground > 0 ? 10 : 5, layer: 0 });
    engine.log(changed);
    const ore: number = engine.groundStore("ore", 3, 4);
    const moved: number = engine.groundStoreEdit({ mode: "move", store: "ore", to: "spoil", x: 3, z: 4, radius: 8, amount: ore > 10 ? 10 : ore });
    engine.log(moved + engine.groundStoreEdit({ mode: "soak", store: "soil", kind: "water", x: 3, z: 4, amount: 5 }));
  }
  const wet: number = engine.fluidDepth(1, 2) + engine.fluidVolume("water", 1, 2, 0.5);
  const top: number | null = engine.fluidSurface(1, 2);
  if (top !== null && wet > 0) engine.fluidRemove("", 1, 2, 0.5, engine.fluidAdd("water", 1, 2, 0, 0.1));
  const air = engine.weatherSample(1, 2);
  const rain: number[] = engine.weatherRead("rain", 0, 0, 1000, 2, 2, []);
  if (air !== null && air.snow) engine.weatherSet({ line: [0, 0, 9, 9], width: 4 }, { cloud: air.cloud, rain: rain[0] });
  engine.weatherWarmth("shift", 3); engine.weatherWarmth({ rect: [0, 0, 9, 9] }, -1.5); engine.weatherWarmth(null, 2, 7, 1);
  const spawned: Entity = engine.spawn({ Transform: self.get("Transform") as Transform }, "copy", { n: 1 });
  const cloned: Entity = engine.clone(self, {}, "twin", { n: 2 });
  const prefab: Entity = engine.spawnPrefab("prefabs/crate.prefab.json", { at: self.get("Transform") as Transform, state: { n: 3 } }, "crate");
  engine.destroy(spawned, 1);
  engine.destroy(cloned);
  const timer: number = engine.after(1, "done", { n: 1 });
  engine.afterTicks(2, (me: Entity, arg: any) => me.setActive(arg === null));
  const every: number = engine.every(1, "done", null, 0.5);
  const cancelled: number = engine.cancel(timer) + engine.cancel("done") + engine.cancel();
  const waiting: number = engine.pending(every) + engine.pending("done") + engine.pending();
  engine.everySliced(2, 10000, "grow");
  engine.reportProblem("stuck door");
  const slow: number = engine.cancelSliced("grow");
  const row: number = engine.crowdAdd(5, { x: 1, y: 0, z: 2 }, 0, 1, 2);
  const crowdRow: CrowdRow | null = engine.crowdRow(5, row);
  const sent: number = engine.crowdGoal(5, 1, { goal: 0, kind: 1, near: [0, 0, 0, 10] }) + engine.crowdCount(5);
  const taken: Entity = engine.crowdTake(5, row);
  const close: number[][] = engine.crowdNear(5, [row, 2], 3.5, 8);
  const many: number[] = engine.crowdAddMany(5, [{ x: 1, y: 0, z: 2 }, { x: 3, y: 0, z: 4 }], 0, 1, 2);
  engine.log(engine.crowdSendMany(5, many, [{ x: 4, y: 0, z: 1 }, { x: 5, y: 0, z: 1 }]));
  engine.log(close.length, close[0].length);
  engine.crowdLook(5, row, { second: { r: 0.8, g: 0.1, b: 0.1, a: 1 }, fade: 0.5, patch: 2, place: 1, hide: 3 });
  engine.crowdLook(5, row, {});
  engine.crowdPose(5, row, { clip: 3, yaw_degrees: 90 });
  engine.crowdPose(5, row, null);
  engine.crowdBody(5, row, 3);
  engine.log(engine.crowdPace(5, row, 1.5), crowdRow?.pace ?? 1);
  engine.bodySet(3, [128, null, 200], 0.5, [1, 0.7, 0]);
  engine.bodyParts(3, [1, 255, 0, 0, 1, 0]);
  engine.bodyMidParts(3, [1, 0]);
  const part: BodyPart | null = engine.bodyPick(6, { x: 0, y: 1, z: 3 }, { x: 0, y: 0, z: -1 }) ?? engine.bodyPick(6, { x: 0, y: 1, z: 0 }, null, 0.2);
  engine.bodyEase(6, part ? [{ place: part.place, layer: part.layer, lift: 0.1, mark: 1 }] : []);
  engine.log(crowdRow, sent, engine.crowdGoalRow(5, row, 1) + engine.crowdSetData(5, row, 3, [1, 2]) + engine.crowdSend(5, row, { x: 4, y: 0, z: 1 }) + engine.crowdSend(5, row, { row: 2 }) + engine.crowdSend(5, row, { entity: taken }), engine.crowdPut(taken), engine.crowdRemove(5, row));
  const copy: ScatterRow | null = engine.scatterRay({ x: 0, y: 9, z: 0 }, { x: 0, y: -1, z: 0 }, 20, 3);
  const nearRows: ScatterRow[] = engine.scatterNear(3, { x: 0, y: 0, z: 0 }, 5, 8, 0);
  const cut: Entity = engine.scatterTake(3, nearRows[0].row);
  const planted: number = engine.scatterPlant(3, 0, { x: 2, y: 0, z: 1 }, { stage: 1, turnDegrees: 90, scale: 0.5 });
  engine.scatterSetData(3, planted, [1, 2]);
  const grown: number = engine.scatterSetStage(3, 2, { item: 0, stage: 1, near: [0, 0, 10], cells: [0, 4] }, 100) + engine.scatterCount(3, { stage: 2 });
  engine.log(copy, grown, engine.scatterRow(3, planted), engine.scatterPut(cut));
  const route: { corners: Vec3[]; length: number; complete: boolean } | null = engine.navPath(10, { x: 6, y: 0, z: 4 }, { x: -8, y: 3, z: 0 }, 0.5);
  const reaches: boolean | null = engine.navReachable(10, { x: 6, y: 0, z: 4 }, { x: -8, y: 3, z: 0 });
  engine.log(route?.length ?? 0, reaches);
  engine.send(self, "ping", { n: 1 });
  engine.listen("pickup_taken");
  engine.unlisten("pickup_taken");
  engine.command("god", "toggle god mode");
  const jobs: number[] = engine.jobs.run("jobs/swarm.job.ts", "step", [1, "x", true, engine.jobs.read("pos")], { chunk: 64 });
  const total: number = engine.jobs.sum("jobs/swarm.job.ts", "energy", [engine.jobs.whole("pos"), engine.jobs.write("vel", self), engine.jobs.chunkStart]);
  const arr = engine.jobs.get("pos", self);
  if (arr) engine.jobs.set("pos", arr, self);
  engine.log(byId, byName, withTransform, tagged, hits, cast, all, prefab, cancelled, waiting, slow, jobs, total);

  const id: number = self.id;
  const name: string | null = self.name;
  self.state.count = (self.state.count ?? 0) + 1;
  const transform: Transform | undefined = self.get("Transform");
  if (transform) self.set("Transform", transform);
  self.patch("Transform", { translation: { x: 1 } });
  const has: boolean = self.has("Transform") && self.hasTag("enemy");
  self.playClip("walk", { fade: 0.2, speed: 1, looping: true });
  self.playSprite("walk", { speed: 1, looping: true, restart: false });
  self.blendClip("run", 0.3, { fade: 0.1 });
  self.setBlend("move", 0.5, 0.5, { rate: 2 });
  self.playOverlay("wave", "wave", { weight: 1, mask: ["arm"], additive: true });
  self.stopOverlay("wave", { fade: 0.1 });
  self.setParam("speed", 2.5);
  self.setParam("grounded", true);
  self.trigger("jump");
  const graphState: string | null = self.animState();
  void graphState;
  self.stopClip("walk", { fade: 0.1 });
  self.stopClip();
  const parent: Entity | null = self.parent;
  const kids: Entity[] = self.children;
  const active: boolean = self.active;
  self.setActive(active);
  self.grab(3);
  self.release();
  self.destroy(2);
  engine.log(id, name, has, parent, kids);
}

export function done(self: Entity, arg: any): void {
  engine.log(self.id, arg);
}

// Every hook of `ScriptHooks`, with the argument types the typings promise.
export const hooks: ScriptHooks = {
  start(self) { engine.log(self.id); },
  update(self) { engine.log(self.id); },
  onCollisionEnter(self, other) { engine.log(self.id, other.id); },
  onCollisionExit(self, other) { engine.log(self.id, other.id); },
  onTriggerEnter(self, other) { engine.log(self.id, other.id); },
  onTriggerExit(self, other) { engine.log(self.id, other.id); },
  onAnimEvent(self, event) { engine.log(self.id, event.entity, event.name, event.clip, event.time, event.weight); },
  onEvent(self, event: EngineEvent) { engine.log(self.id, event.kind, event.tick, event.entity, event.other, event.detail); },
  onMessage(self, message) { engine.log(self.id, message.from, message.kind, message.detail); },
  onDestroy(self) { engine.log(self.id); },
  onEnable(self) { engine.log(self.id); },
  onDisable(self) { engine.log(self.id); },
};

// Kit `quests`: the test scene's play, so the proof replays. A three-step ordered quest and a
// two-step unordered one; progress that comes too early is reported on purpose.
import { report } from "./quests";

export function update(_self: Entity): void {
  const t = engine.tick;
  if (t === 10) report("herb"); // too early: the elder has not been talked to
  if (t === 20) report("talk");
  if (t === 30) engine.send(engine.tagged("quests")[0], "quest_start", { id: "tidy" });
  if (t === 40 || t === 60 || t === 80) report("herb");
  if (t === 50) report("shelf"); // second step first: allowed, the quest is unordered
  if (t === 70) report("lamp");
  if (t === 110) report("return");
}

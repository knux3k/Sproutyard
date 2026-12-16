// The talking-character example (decision 0665, roadmap AI-7). Every four seconds a
// traveller says a line and the keeper's model is asked for an answer: say, mood and how far
// the keeper trusts the traveller. The answer arrives as recorded input some ticks later, so a
// recording replays without the model. Without a host nothing answers and the keeper waits.
const LINES = [
  "Good evening, keeper.",
  "What is the fare across?",
  "Is the river safe tonight?",
  "Can you take my cart too?",
];

export function start(self: Entity): void {
  engine.listen("ask_answer");
  engine.listen("ask_refused");
  self.state.asked = 0;
  self.state.answers = 0;
  self.state.trust = 0;
  self.state.mood = "calm";
}

export function update(self: Entity): void {
  if (engine.tick % 240 !== 60) return;
  const n: number = self.state.asked;
  const line = LINES[n % LINES.length];
  self.state.asked = n + 1;
  engine.emit("ask", { id: n, text: line });
  engine.find("traveller")?.patch("UiText", { text: `Traveller: ${line}` });
}

export function onEvent(self: Entity, event: EngineEvent): void {
  if (event.entity !== self.id) return;
  if (event.kind === "ask_answer") {
    const d = event.detail.data;
    self.state.answers += 1;
    self.state.trust += d.trust;
    self.state.mood = d.mood;
    engine.find("keeper line")?.patch("UiText", { text: `Keeper (${d.mood}): ${d.say}` });
  } else if (event.kind === "ask_refused") {
    engine.find("keeper line")?.patch("UiText", { text: "Keeper: ..." });
  }
}

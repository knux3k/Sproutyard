// Kit `dialogue`: conversations with branches. A dialogue file is a small TypeScript file that
// hands its text to `dialogue()` (see guard.dialogue.ts); the text is checked when the script
// loads, so a broken link stops the load with the file and line. A box script (demo.ts is one
// to copy) imports its files and calls `init`, `update` and `onMessage` here. Everything that
// changes lives in `self.state.dialogue` and in the two panels, so it saves and replays.
//
// The text, line by line:
//   # note                  ignored, like an empty line
//   == name                 starts a node; the first node is where a conversation starts
//   Speaker: words          a line (`: words` or no colon at all: no speaker)
//   ~ set key = value       an effect on the game state (`engine.game`); also
//   ~ add key 2             `add`, `emit kind` (an event) and
//   ~ send tag kind         `send` (a message to every entity with the tag)
//   -> name                 goes to a node; `-> END` ends the conversation
//   * words -> name         a choice; choices end a node
//   [gold >= 5 and not met] in front of any of them: only while it holds. Terms are `key`,
//                           `not key` or `key == value` (!= < <= > >=), joined by `and`
// Translated text: end a line or a choice with the key of its text, `Guard: Halt! {t:guard.halt}`.
//   The words before the key are the base language: they set how long the line takes to type
//   (so the state is the same in every language) and are what a test reads. What the player
//   sees is the key's text in the player's language, typed out to the same fraction. The speaker
//   may be a key too: `{t:who.guard}: Halt! {t:guard.halt}`. Keep the base text in the base
//   table (`l10n_extract` lists the keys a file uses). Any other token (`{state:gold}`,
//   `{bind:jump}`) works in the words or a table text.
// A node that runs out with no choice left ends the conversation.
//
// Parameters in `self.state.dialogue` (the entity's ScriptInit):
//   cps      characters typed a second; 0 shows a line at once (40)
//   auto     seconds a finished line waits before it goes on by itself; 0 waits for a press (0)
//   open     file opened at the start, by its name in the box script's table ("")
//   box      name of the text panel ("dialogue box")
//   choices  name of the choice panel ("dialogue choices")
//   notify   tag of entities told `dialogue_opened` and `dialogue_closed` ("": nobody)

export type DialogueTerm = { key: string; op: string; value: any };
/** A `{t:key}` token as written at the end of a line or a choice: not part of its base words. */
export type DialogueKey = string | null;
export type DialogueItem = {
  /** "say", "set", "add", "emit", "send" or "go". */
  t: string;
  /** say: the speaker. set, add: the key. emit: the kind. send: the tag. go: the node. */
  a: string;
  /** say: the words. set, add: the value. send: the kind. */
  b: any;
  when: DialogueTerm[] | null;
  line: number;
  /** say: the `{t:key}` token its words are shown by, or null. */
  k?: DialogueKey;
};
export type DialogueChoice = { text: string; to: string; when: DialogueTerm[] | null; line: number; k?: DialogueKey };
export type DialogueNode = { line: number; items: DialogueItem[]; choices: DialogueChoice[] };
export type DialogueFile = { file: string; start: string; nodes: Record<string, DialogueNode> };

const NAME = /^[A-Za-z0-9_.-]+$/;
const OPS = ["==", "!=", "<=", ">=", "<", ">"];
/** Jumps followed in one tick before a conversation is closed as going in circles. */
const MAX_HOPS = 64;

function value(text: string): any {
  if (text === "true") return true;
  if (text === "false") return false;
  if (text !== "" && !Number.isNaN(Number(text))) return Number(text);
  if (text.length >= 2 && text.startsWith('"') && text.endsWith('"')) return text.slice(1, -1);
  return text;
}

function parseWhen(text: string): DialogueTerm[] | null {
  const out: DialogueTerm[] = [];
  for (const raw of text.split(" and ")) {
    const p = raw.trim().split(/\s+/);
    if (p.length === 1 && NAME.test(p[0])) out.push({ key: p[0], op: "set", value: true });
    else if (p.length === 2 && p[0] === "not" && NAME.test(p[1])) out.push({ key: p[1], op: "unset", value: true });
    else if (p.length >= 3 && NAME.test(p[0]) && OPS.includes(p[1])) out.push({ key: p[0], op: p[1], value: value(p.slice(2).join(" ")) });
    else return null;
  }
  return out;
}

/** Splits a trailing `{t:key}` token (its closing brace is the last character) off `text`. */
function splitKey(text: string): { words: string; key: string | null } {
  if (!text.endsWith("}")) return { words: text, key: null };
  let depth = 0;
  for (let i = text.length - 1; i >= 0; i--) {
    if (text[i] === "}") depth += 1;
    else if (text[i] === "{") {
      depth -= 1;
      if (depth === 0) {
        if (!text.startsWith("{t:", i)) return { words: text, key: null };
        return { words: text.slice(0, i).trim(), key: text.slice(i) };
      }
    }
  }
  return { words: text, key: null };
}

/** Index of the colon that ends a speaker: the first one outside braces, or -1. */
function speakerColon(text: string): number {
  let depth = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === "{") depth += 1;
    else if (c === "}") depth = Math.max(0, depth - 1);
    else if (c === ":" && depth === 0) return i;
  }
  return -1;
}

function parseEffect(text: string): { t: string; a: string; b: any } | null {
  const p = text.split(/\s+/);
  if (p[0] === "set" && p.length >= 4 && p[2] === "=" && NAME.test(p[1])) return { t: "set", a: p[1], b: value(p.slice(3).join(" ")) };
  if (p[0] === "add" && p.length === 3 && NAME.test(p[1]) && !Number.isNaN(Number(p[2]))) return { t: "add", a: p[1], b: Number(p[2]) };
  if (p[0] === "emit" && p.length === 2 && NAME.test(p[1])) return { t: "emit", a: p[1], b: null };
  if (p[0] === "send" && p.length === 3 && NAME.test(p[1]) && NAME.test(p[2])) return { t: "send", a: p[1], b: p[2] };
  return null;
}

/** Reads and checks a dialogue text. `file` is the path shown in refusals; `firstLine` is the
 *  line of the file the text's opening backtick is on (2 with the usual two-line header).
 *  Throws one error listing every problem as `code: file:line: what`; the codes are
 *  `dialogue.syntax`, `dialogue.duplicate_node`, `dialogue.bad_link` and `dialogue.empty`. */
export function dialogue(file: string, text: string, firstLine = 2): DialogueFile {
  const errors: { line: number; text: string }[] = [];
  const fail = (code: string, line: number, what: string): void => {
    errors.push({ line, text: `${code}: ${file}:${line}: ${what}` });
  };
  const nodes: Record<string, DialogueNode> = {};
  const links: { to: string; line: number }[] = [];
  let start = "";
  let node: DialogueNode | null = null;
  let headless = false;
  const rows = text.split("\n");
  for (let i = 0; i < rows.length; i++) {
    const line = firstLine + i;
    let s = rows[i].trim();
    if (s === "" || s.startsWith("#")) continue;
    if (s.startsWith("==")) {
      const name = s.slice(2).trim();
      node = { line, items: [], choices: [] };
      if (!NAME.test(name) || name === "END") fail("dialogue.syntax", line, "a node name is letters, digits, `_`, `.` or `-`, and not END");
      else if (nodes[name]) fail("dialogue.duplicate_node", line, `node "${name}" is already on line ${nodes[name].line}`);
      else {
        nodes[name] = node;
        if (start === "") start = name;
      }
      continue;
    }
    if (!node) {
      if (!headless) fail("dialogue.syntax", line, "text before the first `== node` line");
      headless = true;
      continue;
    }
    let when: DialogueTerm[] | null = null;
    if (s.startsWith("[")) {
      const end = s.indexOf("]");
      when = end > 0 ? parseWhen(s.slice(1, end)) : null;
      if (!when) {
        fail("dialogue.syntax", line, "a condition is `[key]`, `[not key]` or `[key == value]` (!= < <= > >=), joined by `and`");
        continue;
      }
      s = s.slice(end + 1).trim();
    }
    if (s.startsWith("*")) {
      const arrow = s.lastIndexOf("->");
      const words = arrow > 0 ? s.slice(1, arrow).trim() : "";
      const to = arrow > 0 ? s.slice(arrow + 2).trim() : "";
      if (words === "" || to === "") fail("dialogue.syntax", line, "a choice is `* words -> node`");
      else if (words.startsWith("[")) fail("dialogue.syntax", line, "a condition goes in front of the `*`: `[key] * words -> node`");
      else {
        const t = splitKey(words);
        if (t.key !== null && t.words === "") fail("dialogue.syntax", line, "a translated choice keeps its base words before the key: `* words {t:key} -> node`");
        else {
          node.choices.push(t.key === null ? { text: words, to, when, line } : { text: t.words, to, when, line, k: t.key });
          links.push({ to, line });
        }
      }
    } else if (node.choices.length > 0) {
      fail("dialogue.syntax", line, "choices end a node: only more choices may follow them");
    } else if (s.startsWith("->")) {
      const to = s.slice(2).trim();
      if (to === "") fail("dialogue.syntax", line, "a jump is `-> node` or `-> END`");
      else {
        node.items.push({ t: "go", a: to, b: null, when, line });
        links.push({ to, line });
      }
    } else if (s.startsWith("~")) {
      const e = parseEffect(s.slice(1).trim());
      if (!e) fail("dialogue.syntax", line, "an effect is `~ set key = value`, `~ add key 2`, `~ emit kind` or `~ send tag kind`");
      else node.items.push({ ...e, when, line });
    } else {
      const colon = speakerColon(s);
      const said = colon >= 0 ? s.slice(colon + 1).trim() : s;
      const who = colon >= 0 ? s.slice(0, colon).trim() : "";
      const t = splitKey(said);
      if (said === "") fail("dialogue.syntax", line, "a line needs words after the speaker");
      else if (t.key !== null && t.words === "") fail("dialogue.syntax", line, "a translated line keeps its base words before the key: `Speaker: words {t:key}`");
      else node.items.push(t.key === null ? { t: "say", a: who, b: said, when, line } : { t: "say", a: who, b: t.words, when, line, k: t.key });
    }
  }
  if (start === "" && errors.length === 0) fail("dialogue.empty", firstLine, "the text has no `== node` line");
  for (const l of links) {
    if (l.to !== "END" && !nodes[l.to]) fail("dialogue.bad_link", l.line, `"${l.to}" is not a node of this file (and not END)`);
  }
  if (errors.length > 0) {
    errors.sort((a, b) => a.line - b.line);
    throw new Error(errors.map((e) => e.text).join("\n"));
  }
  return { file, start, nodes };
}

function holds(when: DialogueTerm[] | null): boolean {
  if (!when) return true;
  for (const w of when) {
    const v = engine.game.get(w.key);
    let ok: boolean;
    if (w.op === "set") ok = !!v;
    else if (w.op === "unset") ok = !v;
    else if (w.op === "==") ok = (v ?? null) === w.value;
    else if (w.op === "!=") ok = (v ?? null) !== w.value;
    else {
      // An amount nobody has set yet counts as 0.
      const a = Number(v ?? 0);
      const b = Number(w.value);
      ok = w.op === "<" ? a < b : w.op === "<=" ? a <= b : w.op === ">" ? a > b : a >= b;
    }
    if (!ok) return false;
  }
  return true;
}

function tell(d: any, kind: string): void {
  if (d.notify === "") return;
  for (const e of engine.tagged(d.notify)) engine.send(e, kind, { file: d.file, node: d.node });
}

// The text panel ("box") or the choice panel ("choices"): found by name once, then by id.
function panel(d: any, which: string): Entity | null {
  const known = d[which + "_id"] > 0 ? engine.entity(d[which + "_id"]) : null;
  if (known || d[which] === "") return known;
  const found = engine.find(d[which]);
  d[which + "_id"] = found ? found.id : 0;
  return found;
}

// What the text panel shows of the line. A plain line is cut at the typed character. A line with
// a key or another token is handed over whole inside `{reveal:<permille>|..}`: the engine cuts
// the text as the player's language has it, so the state holds only the permille, counted from
// the base words, and is the same in every language (decision 0371).
function typedText(d: any): string {
  const shown = d.key ?? d.text;
  if (d.shown >= d.len) return shown;
  if (d.key === undefined && !(d.text as string).includes("{")) return Array.from(d.text as string).slice(0, d.shown).join("");
  return "{reveal:" + Math.floor((d.shown * 1000) / d.len) + "|" + shown + "}";
}

// Writes the speaker and the typed part of the line into the text panel.
function write(d: any): void {
  const p = panel(d, "box");
  const c = p?.get("UiContent");
  if (!p || !c) return;
  const typed = typedText(d);
  for (const item of c.items) {
    const label = (item.widget as any).Label;
    if (!label) continue;
    if (item.id === "speaker") label.text = d.who;
    else if (item.id === "text") label.text = typed;
  }
  p.set("UiContent", c);
}

// Fills the choice panel with one button per listed choice and sizes it to fit them.
function showChoices(d: any, n: DialogueNode): void {
  const p = panel(d, "choices");
  if (!p) return;
  const items = (d.listed as number[]).map((at, k) => ({
    id: "c" + k,
    span: 1,
    height: 0,
    widget: { Button: { action: "dialogue.choice." + k, text: n.choices[at].k ?? n.choices[at].text } },
  }));
  p.set("UiContent", { items });
  const ui = p.get("UiPanel");
  const node = p.get("UiNode");
  if (ui && node && ui.size.x > 0) {
    ui.size.y = 2 * ui.padding + items.length * 2 * ui.text_size + (items.length - 1) * ui.gap;
    node.size.y = Math.round((node.size.x * ui.size.y) / ui.size.x);
    p.set("UiPanel", ui);
    p.set("UiNode", node);
  }
  p.setActive(true);
}

/** Ends the conversation: hides the panels and reports the node it ended in. */
export function close(self: Entity): void {
  const d = self.state.dialogue;
  if (d.mode === "off") return;
  panel(d, "box")?.setActive(false);
  panel(d, "choices")?.setActive(false);
  d.mode = "off";
  d.listed = [];
  d.ended = d.node;
  engine.emit("dialogue.closed", { file: d.file, node: d.node });
  tell(d, "dialogue_closed");
}

// Runs effects and jumps from where the conversation stands until a line is shown, the
// choices are shown or it ends.
function advance(self: Entity, f: DialogueFile): void {
  const d = self.state.dialogue;
  let hops = 0;
  for (;;) {
    const n = f.nodes[d.node];
    if (d.at >= n.items.length) {
      const listed: number[] = [];
      n.choices.forEach((c, i) => {
        if (holds(c.when)) listed.push(i);
      });
      if (listed.length === 0) {
        close(self);
      } else {
        d.listed = listed;
        d.mode = "choices";
        showChoices(d, n);
      }
      return;
    }
    const it = n.items[d.at];
    d.at += 1;
    if (!holds(it.when)) continue;
    if (it.t === "say") {
      d.mode = "line";
      d.who = it.a;
      d.text = it.b;
      // Set only for a translated line, so a game without keys keeps the state it always had.
      if (it.k) d.key = it.k;
      else delete d.key;
      d.len = Array.from(d.text as string).length;
      d.shown = d.cps > 0 ? 0 : d.len;
      d.t = 0;
      write(d);
      engine.emit("dialogue.line", { file: d.file, node: d.node, line: it.line });
      if (d.shown >= d.len) lineShown(self, f);
      return;
    }
    if (it.t === "go") {
      hops += 1;
      if (it.a === "END" || hops > MAX_HOPS) {
        if (hops > MAX_HOPS) engine.emit("dialogue.stuck", { file: d.file, node: d.node });
        close(self);
        return;
      }
      d.node = it.a;
      d.at = 0;
    } else if (it.t === "set") engine.game.set(it.a, it.b);
    else if (it.t === "add") engine.game.set(it.a, Number(engine.game.get(it.a) ?? 0) + it.b);
    else if (it.t === "emit") engine.emit(it.a, { file: d.file, node: d.node });
    else if (it.t === "send") {
      for (const e of engine.tagged(it.a)) engine.send(e, it.b, { file: d.file, node: d.node });
    }
  }
}

// A fully shown line that is the last thing of its node brings up the node's choices at once.
function lineShown(self: Entity, f: DialogueFile): void {
  const d = self.state.dialogue;
  const n = f.nodes[d.node];
  d.t = 0;
  if (d.at >= n.items.length && n.choices.length > 0) advance(self, f);
}

/** Call from the box script's `start`. `files` maps a short name to each imported file. */
export function init(self: Entity, files: Record<string, DialogueFile>): void {
  const p = self.state.dialogue ?? {};
  self.state.dialogue = {
    cps: p.cps ?? 40,
    auto: p.auto ?? 0,
    open: p.open ?? "",
    box: p.box ?? "dialogue box",
    choices: p.choices ?? "dialogue choices",
    notify: p.notify ?? "",
    box_id: 0,
    choices_id: 0,
    mode: "off",
    file: "",
    node: "",
    at: 0,
    who: "",
    text: "",
    len: 0,
    shown: 0,
    t: 0,
    since: 0,
    listed: [],
    ended: "",
  };
  const d = self.state.dialogue;
  panel(d, "box")?.setActive(false);
  panel(d, "choices")?.setActive(false);
  if (d.open !== "") open(self, files, d.open);
}

/** True while a conversation is open. */
export function active(self: Entity): boolean {
  return self.state.dialogue.mode !== "off";
}

/** Opens file `name` at `node` (its first node when ""). An open conversation is closed
 *  first. False, with a `dialogue.missing` event, when the file or node is not there. */
export function open(self: Entity, files: Record<string, DialogueFile>, name: string, node = ""): boolean {
  const d = self.state.dialogue;
  const f = files[name];
  if (!f || (node !== "" && !f.nodes[node])) {
    engine.emit("dialogue.missing", { file: name, node });
    return false;
  }
  close(self);
  d.file = name;
  d.node = node !== "" ? node : f.start;
  d.at = 0;
  d.who = "";
  d.text = "";
  d.len = 0;
  d.shown = 0;
  d.since = engine.tick;
  d.mode = "line";
  panel(d, "box")?.setActive(true);
  engine.emit("dialogue.opened", { file: name, node: d.node });
  tell(d, "dialogue_opened");
  advance(self, f);
  return true;
}

/** Takes the k-th listed choice of the open choice list, as the press of its button does (a
 *  script that plays for the person, an autopilot or a test, calls this). False when no
 *  choice list is open or `k` is not listed. */
export function choose(self: Entity, files: Record<string, DialogueFile>, k: number): boolean {
  const d = self.state.dialogue;
  const f = files[d.file];
  if (d.mode !== "choices" || !f || !(k >= 0 && k < d.listed.length)) return false;
  const c = f.nodes[d.node].choices[d.listed[k]];
  engine.emit("dialogue.choice", { file: d.file, node: d.node, choice: d.listed[k], to: c.to });
  panel(d, "choices")?.setActive(false);
  d.listed = [];
  if (c.to === "END") close(self);
  else {
    d.node = c.to;
    d.at = 0;
    d.mode = "line";
    advance(self, f);
  }
  return true;
}

/** Call from the box script's `update`. The action `dialogue.next` shows the rest of a line
 *  that is still being typed, and goes on from a line that is shown; `dialogue.choice.<n>`
 *  (the choice panel's buttons) takes the n-th listed choice. */
export function update(self: Entity, files: Record<string, DialogueFile>): void {
  const d = self.state.dialogue;
  if (d.mode === "off") return;
  const f = files[d.file];
  if (!f || !f.nodes[d.node]) {
    close(self);
    return;
  }
  if (d.mode === "choices") {
    for (let k = 0; k < d.listed.length; k++) {
      if (engine.justPressed("dialogue.choice." + k)) {
        choose(self, files, k);
        return;
      }
    }
    return;
  }
  // The press that opened the conversation does not also skip its first line.
  const next = engine.tick > d.since && engine.justPressed("dialogue.next");
  d.t += 1;
  if (d.shown < d.len) {
    const shown = next ? d.len : Math.min(d.len, Math.floor(d.t * d.cps * engine.dt));
    if (shown !== d.shown) {
      d.shown = shown;
      write(d);
    }
    if (d.shown >= d.len) lineShown(self, f);
  } else if (next || (d.auto > 0 && d.t * engine.dt >= d.auto)) {
    advance(self, f);
  }
}

/** Call from the box script's `onMessage`: `dialogue_open {file, node}` opens a conversation
 *  and `dialogue_close` ends one. */
export function onMessage(self: Entity, files: Record<string, DialogueFile>, m: Message): void {
  if (m.kind === "dialogue_open") open(self, files, String(m.detail?.file ?? ""), String(m.detail?.node ?? ""));
  else if (m.kind === "dialogue_close") close(self);
}

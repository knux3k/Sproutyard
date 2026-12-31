// Kit `menus`: one controller for the title, pause, save slots, settings, confirm, credits and loading
// screens. The screens are panels named "menu <screen>" (prefabs beside this file); a
// screen the game does not add is skipped. Menu buttons set input actions `menu.*`; this
// script answers them. State lives in `self.state.menus`, so it saves and replays.
//
// Parameters in `self.state.menus` (the entity's ScriptInit):
//   start        screen shown first: "title", "pause", or "play" (no screen, a pause key opens the
//                pause menu: put the controller in the game's own scene) or "" for none ("title")
//   play         scene path New game loads; "" just closes the menus ("")
//   title_scene  scene path of the title screen, for "Title screen" in the pause menu ("")
//   languages    codes in the order of the language list (en, fr, de, es)
//   title        optional: the game's name on the title screen (upper-cased)
//   privacy      optional: address of the privacy policy, shown on the credits screen (app stores ask;
//                the font has capitals only, so use an address that works in any case)
import { applyTheme } from "./theme";

// Height of a list row in text sizes, as the engine lays a List out.
const ROW = 1.5;
// Letters that fit in a row of the credits screen, and rows it has room for as it is.
const WIDTH = 20;
const SPARE_ROWS = 2;
const SCREENS = ["title", "pause", "slots", "settings", "video", "sound", "controls", "language", "access", "confirm", "credits", "loading"];
// Panel item id -> player setting key. A list maps its row to `values`, a toggle to `on`/`off`.
const SETTINGS: Record<string, { key: string; values?: string[]; on?: string; off?: string }> = {
  quality: { key: "quality", values: ["low", "medium", "high"] },
  fullscreen: { key: "window.mode", on: "fullscreen", off: "windowed" },
  brightness: { key: "brightness" },
  master: { key: "volume.master" },
  music: { key: "volume.music" },
  effects: { key: "volume.effects" },
  voice: { key: "volume.voice" },
  subtitles: { key: "a11y.subtitles", on: "true", off: "false" },
  reduce_motion: { key: "a11y.reduce_motion", on: "true", off: "false" },
  ui_scale: { key: "ui_scale" },
  language: { key: "language" },
};

function panel(name: string): Entity | null {
  return engine.find("menu " + name);
}

function show(m: any, name: string): void {
  panel(name)?.setActive(true);
  if (!m.stack.includes(name)) m.stack.push(name);
}

function hideAll(m: any): void {
  for (const s of SCREENS) panel(s)?.setActive(false);
  m.stack = [];
}

function setPaused(on: boolean): void {
  const t = engine.resource("TimeControl") ?? { paused: false, scale: 1, paused_ticks: 0 };
  engine.setResource("TimeControl", { ...t, paused: on });
}

// Adds the privacy policy's address to the credits screen, which grows by the rows added.
function showPrivacy(address: string): void {
  const p = panel("credits");
  const c = p?.get("UiContent");
  const list = c?.items.find((i: any) => i.id === "lines")?.widget.List;
  if (!p || !c || !list) return;
  const rows = ["PRIVACY POLICY:"];
  for (let i = 0; i < address.length; i += WIDTH) rows.push(address.slice(i, i + WIDTH));
  list.rows = [...list.rows, ...rows];
  list.visible += rows.length;
  p.set("UiContent", c);
  const panelSize = p.get("UiPanel")!.size;
  const node = p.get("UiNode");
  const grow = Math.max(rows.length - SPARE_ROWS, 0) * ROW * p.get("UiPanel")!.text_size;
  if (node) p.patch("UiNode", { size: { x: node.size.x, y: node.size.y * (1 + grow / panelSize.y) } });
  p.patch("UiPanel", { size: { x: panelSize.x, y: panelSize.y + grow } });
}

// Opens a screen on top of the one below it; the one below stays drawn only for dialogs.
function open(m: any, name: string): void {
  if (!panel(name)) return;
  const top = m.stack[m.stack.length - 1];
  if (top && name !== "confirm") panel(top)?.setActive(false);
  show(m, name);
  engine.emit("menu.opened", { screen: name });
}

function back(m: any): void {
  const top = m.stack.pop();
  if (!top) return;
  panel(top)?.setActive(false);
  const below = m.stack[m.stack.length - 1];
  if (below) {
    panel(below)?.setActive(true);
  } else if (m.mode === "play") {
    setPaused(false);
    engine.emit("menu.resumed");
  }
}

function ask(m: any, what: string, text: string): void {
  m.ask = what;
  const p = panel("confirm");
  if (!p) return;
  const c = p.get("UiContent");
  if (c) {
    c.items[0].widget.Label.text = text;
    p.set("UiContent", c);
  }
  open(m, "confirm");
}

function leave(m: any, path: string): void {
  open(m, "loading");
  m.pending = path;
  m.wait = 2; // two ticks, so the loading card is drawn before the scene is replaced
}

function readSetting(item: any): string | null {
  const w = item.widget;
  const s = SETTINGS[item.id];
  if (!s) return null;
  if (w.Slider) return String(Math.round(w.Slider.value * 100) / 100);
  if (w.Toggle) return w.Toggle.on ? (s.on ?? "true") : (s.off ?? "false");
  if (w.List) return s.values ? (s.values[w.List.selected] ?? null) : null;
  return null;
}

// Sends a changed setting to the host, one per tick, and remembers what was last sent.
function syncSettings(self: Entity, m: any): void {
  const langs: string[] = m.languages;
  for (const name of ["video", "sound", "access", "language"]) {
    const p = panel(name);
    const c = p?.get("UiContent");
    if (!c) continue;
    for (const item of c.items) {
      let v = readSetting(item);
      if (item.id === "language" && item.widget.List) v = langs[item.widget.List.selected] ?? null;
      if (v === null || SETTINGS[item.id] === undefined) continue;
      if (m.seen[item.id] === undefined) m.seen[item.id] = v; // first look: the shown value is the baseline
      else if (m.seen[item.id] !== v) {
        m.seen[item.id] = v;
        m.queue.push({ key: SETTINGS[item.id].key, value: v });
      }
    }
  }
  const req = engine.resource("SettingsRequest");
  // A host answers within a tick and empties the key; a run with no host never does, so an
  // unanswered request is replaced after 3 ticks instead of blocking the ones behind it.
  if (m.queue.length > 0 && (!req || req.key === "" || engine.tick - m.sent >= 3)) {
    const next = m.queue.shift();
    m.sent = engine.tick;
    engine.setResource("SettingsRequest", next);
    engine.emit("menu.setting", next);
  }
}

export function start(self: Entity): void {
  const p = self.state.menus ?? {};
  self.state.menus = {
    start: p.start ?? "title",
    play: p.play ?? "",
    title_scene: p.title_scene ?? "",
    languages: p.languages ?? ["en", "fr", "de", "es"],
    ...(p.title ? { title: String(p.title) } : {}), // only when given, so a kit without it keeps its state hash
    stack: [],
    mode: "title",
    ask: "",
    pending: "",
    wait: 0,
    seen: {},
    queue: [],
    sent: -10,
  };
  const m = self.state.menus;
  for (const s of SCREENS) {
    const e = panel(s);
    if (e) applyTheme(e);
  }
  hideAll(m);
  if (m.title) {
    const t = panel("title");
    const c = t?.get("UiContent");
    const name = c?.items.find((i: any) => i.id === "name");
    if (t && c && name?.widget.Label) {
      name.widget.Label.text = m.title.toUpperCase();
      t.set("UiContent", c);
    }
  }
  if (p.privacy) showPrivacy(String(p.privacy));
  if (m.start === "pause" || m.start === "play") m.mode = "play";
  if (m.start === "pause") setPaused(true);
  if (m.start) open(m, m.start);
}

export function update(self: Entity): void {
  const m = self.state.menus;
  if (m.pending !== "") {
    if (--m.wait <= 0) {
      const path = m.pending;
      m.pending = "";
      engine.setResource("SceneChange", { path });
    }
    return;
  }
  syncSettings(self, m);
  const top = m.stack[m.stack.length - 1];

  if (engine.justPressed("menu.new")) {
    engine.emit("menu.new_game");
    m.mode = "play";
    if (m.play !== "") leave(m, m.play);
    else {
      hideAll(m);
      setPaused(false);
    }
  } else if (engine.justPressed("menu.slots")) open(m, "slots");
  else if (engine.justPressed("menu.resume")) {
    hideAll(m);
    setPaused(false);
    engine.emit("menu.resumed");
  } else if (engine.justPressed("menu.settings")) open(m, "settings");
  else if (engine.justPressed("menu.credits")) open(m, "credits");
  else if (engine.justPressed("menu.quit")) ask(m, "quit", "QUIT THE GAME?");
  else if (engine.justPressed("menu.title")) ask(m, "title", "LEAVE TO THE TITLE SCREEN?");
  // A button with action `menu.report` (none by default) saves a problem report (decision 0578).
  else if (engine.justPressed("menu.report")) ask(m, "report", "SAVE A PROBLEM REPORT?");
  else if (engine.justPressed("menu.yes")) {
    const what = m.ask;
    back(m); // closes the dialog
    m.ask = "";
    if (what === "quit") {
      engine.emit("menu.quit");
      engine.setResource("WindowControl", { ...(engine.resource("WindowControl") ?? { lock_cursor: false }), close: true });
    } else if (what === "report") {
      engine.reportProblem("from the menu");
      engine.emit("menu.report");
    } else if (what === "title") {
      setPaused(false);
      m.mode = "title";
      if (m.title_scene !== "") leave(m, m.title_scene);
      else {
        hideAll(m);
        open(m, "title");
      }
    }
  } else if (engine.justPressed("menu.no")) {
    m.ask = "";
    back(m);
  } else if (engine.justPressed("menu.back") || engine.justPressed("ui.cancel")) {
    // The title screen is the floor; a dialog answers its own cancel through `menu.no`.
    if (top && top !== "title" && top !== "confirm") back(m);
  } else if (engine.justPressed("menu.pause")) {
    if (m.mode === "play" && m.stack.length === 0) {
      setPaused(true);
      open(m, "pause");
    } else if (top === "pause") back(m);
    else if (top && top !== "title") back(m);
  } else if (engine.justPressed("menu.rebind_reset")) {
    engine.setResource("RebindRequest", { action: "*", reset: true, slot: 0, swap: false });
  }
  for (const page of ["video", "sound", "controls", "language", "access", "mods"]) {
    if (engine.justPressed("menu.page." + page)) open(m, page);
  }
  // Slot buttons: `menu.load.<slot>` loads it, `menu.save.<slot>` writes it (names as in SaveFormat).
  const slots = panel("slots")?.get("UiContent");
  for (const item of slots?.items ?? []) {
    const b = item.widget.Button;
    if (!b || !engine.justPressed(b.action)) continue;
    if (b.action.startsWith("menu.load.")) {
      const slot = b.action.slice("menu.load.".length);
      engine.emit("menu.load", { slot });
      engine.load(slot);
    } else if (b.action.startsWith("menu.save.")) {
      const slot = b.action.slice("menu.save.".length);
      engine.emit("menu.save", { slot });
      engine.save(slot, slot);
    }
  }
  // Every controls-page button whose action is `menu.rebind.<input action>` rebinds that action.
  const controls = panel("controls")?.get("UiContent");
  for (const item of controls?.items ?? []) {
    const b = item.widget.Button;
    if (b && b.action.startsWith("menu.rebind.") && engine.justPressed(b.action)) {
      const action = b.action.slice("menu.rebind.".length);
      engine.setResource("RebindRequest", { action, reset: false, slot: 0, swap: true });
      engine.emit("menu.rebind", { action });
    }
  }
}

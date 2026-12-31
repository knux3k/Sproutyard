// The screen's plates, labels and panel.
export const INK = { r: 0.02, g: 0.05, b: 0.075, a: 1 };
export const PAPER = { r: 1, g: 0.94, b: 0.82, a: 1 };
export const SUN = { r: 1, g: 0.5, b: 0.06, a: 1 };
const FADED = { r: 0.42, g: 0.52, b: 0.56, a: 1 };
type Look = { anchor: string; x: number; y: number; w: number; h: number; layer?: number };

export const wide = () => engine.screen.aspect >= 1;

function node(at: Look): any {
  return { UiNode: { anchor: at.anchor, offset: { x: at.x, y: at.y }, size: { x: at.w, y: at.h }, layer: at.layer ?? 1 } };
}
export function label(name: string, at: Look, text: string, size: number, color: any, align = "Center"): void {
  engine.spawn({
    ...node({ ...at, layer: at.layer ?? 3 }), UiText: { text, size, color },
    UiTextStyle: { font: "builtin:sans", align, wrap: true, line_height: 1, outline: { width: name === "hud-hint" ? 3 : 0, color: { r: 0.62, g: 0.8, b: 0.84, a: 1 } }, shadow: { color: INK, offset: { x: 0, y: 0 } } },
  }, name);
}
export function plate(name: string, at: Look, image: string, color: any, action?: string): void {
  engine.spawn({ ...node(at), UiImage: { image: `../assets/ui/${image}.png`, color }, ...(action ? { UiButton: { action } } : {}) }, name);
}
export function write(name: string, text: string): void {
  const e = engine.find(name);
  if (e && e.get("UiText")?.text !== text) e.patch("UiText", { text });
}
export function dropUi(prefix: string): void {
  for (const e of engine.query("UiNode")) if (e.name?.startsWith(prefix)) engine.destroy(e);
}
/** Lights the chosen tool's button. */
export function bar(tool: number): void {
  for (let i = 0; i < 4; i++) {
    engine.find(`hud-b${i}`)?.patch("UiImage", { color: i === tool ? SUN : INK });
    for (const k of ["t", "n"]) engine.find(`hud-${k}${i}`)?.patch("UiText", { color: i === tool ? INK : PAPER });
  }
}
export function panel(title: string, body: string, first: [string, string], second?: [string, string], stars?: number): void {
  dropUi("panel");
  const w = wide(), pw = w ? 700 : 590, ph = w ? 420 : 470;
  plate("panel-back", { anchor: "Center", x: 0, y: 0, w: pw, h: ph, layer: 10 }, "panel", INK);
  label("panel-title", { anchor: "Center", x: 0, y: -ph / 2 + 76, w: pw - 70, h: 70, layer: 12 }, title, 58, PAPER);
  label("panel-body", { anchor: "Center", x: 0, y: w ? 6 : 0, w: pw - 90, h: ph - 260, layer: 12 }, body, 27, PAPER);
  const by = ph / 2 - 74, bw = second ? (pw - 90) / 2 : 330;
  if (stars !== undefined) for (let i = 0; i < 3; i++) plate(`panel-s${i}`, { anchor: "Center", x: (i - 1) * 52, y: by - 82, w: 42, h: 42, layer: 11 }, "dot", i < stars ? SUN : FADED);
  const button = (x: number, [text, action]: [string, string], color: any) => {
    plate(`panel-${action}`, { anchor: "Center", x, y: by, w: bw, h: 76, layer: 11 }, "button", color, action);
    label(`panel-${action}-t`, { anchor: "Center", x, y: by + 2, w: bw, h: 40, layer: 12 }, text, 30, INK);
  };
  button(second ? -bw / 2 - 8 : 0, first, SUN);
  if (second) button(bw / 2 + 8, second, FADED);
}
/** The level list: a button for each, with the stars it has given. */
export function picker(names: string[], stars: number[], now: number): void {
  dropUi("panel");
  const w = wide(), cols = w ? 3 : 2, rows = names.length / cols, bw = w ? 250 : 262, bh = 116;
  const pw = cols * (bw + 14) + 40, ph = rows * (bh + 14) + 220;
  plate("panel-back", { anchor: "Center", x: 0, y: 0, w: pw, h: ph, layer: 10 }, "panel", INK);
  label("panel-title", { anchor: "Center", x: 0, y: -ph / 2 + 60, w: pw - 60, h: 60, layer: 12 }, "Levels", 48, PAPER);
  names.forEach((name, i) => {
    const x = ((i % cols) - (cols - 1) / 2) * (bw + 14), y = -ph / 2 + 160 + Math.floor(i / cols) * (bh + 14);
    plate(`panel-l${i}`, { anchor: "Center", x, y, w: bw, h: bh, layer: 11 }, "button", i + 1 === now ? SUN : FADED, `level${i + 1}`);
    label(`panel-lt${i}`, { anchor: "Center", x, y: y - 16, w: bw - 12, h: 36, layer: 13 }, `${i + 1}. ${name}`, 25, INK);
    for (let k = 0; k < 3; k++) plate(`panel-ls${i}-${k}`, { anchor: "Center", x: x + (k - 1) * 32, y: y + 26, w: 24, h: 24, layer: 13 }, "dot", { ...(k < stars[i] ? PAPER : INK), a: k < stars[i] ? 1 : 0.25 });
  });
  plate("panel-close", { anchor: "Center", x: 0, y: ph / 2 - 52, w: 220, h: 62, layer: 11 }, "button", PAPER, "menu");
  label("panel-close-t", { anchor: "Center", x: 0, y: ph / 2 - 50, w: 220, h: 36, layer: 12 }, "Back", 27, INK);
}

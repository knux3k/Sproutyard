// Kit `menus`: the look of every menu in one place. Edit these values; `menus.ts` applies
// them to every panel whose name starts with "menu " when the game starts. Presentation
// only: no value here is read by anything that changes game state.
export const THEME = {
  accent: { r: 1.0, g: 0.72, b: 0.2, a: 1.0 },
  background: { r: 0.02, g: 0.03, b: 0.05, a: 0.92 },
  hover: { r: 0.2, g: 0.3, b: 0.42, a: 1.0 },
  widget: { r: 0.12, g: 0.17, b: 0.24, a: 1.0 },
  text: { r: 0.92, g: 0.95, b: 1.0, a: 1.0 },
  textSize: 0.03,
};

export function applyTheme(panel: Entity): void {
  panel.patch("UiPanel", {
    accent: THEME.accent,
    background: THEME.background,
    hover: THEME.hover,
    widget: THEME.widget,
    text_color: THEME.text,
    text_size: THEME.textSize,
  });
}

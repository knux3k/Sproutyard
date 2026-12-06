import json, os, sys
R = "/home/user/marionette/kits/menus"
H = R + "/scenes/kits/menus"
os.makedirs(H, exist_ok=True); os.makedirs(R + "/tests", exist_ok=True)

def dump(path, obj):
    with open(path, "w") as f:
        json.dump(obj, f, indent=2, sort_keys=True); f.write("\n")

def rgba(r, g, b, a=1.0): return {"a": a, "b": b, "g": g, "r": r}
ACCENT, BG, HOVER, WIDGET, TEXT = rgba(1, .72, .2), rgba(.02, .03, .05, .92), rgba(.2, .3, .42), rgba(.12, .17, .24), rgba(.92, .95, 1)

def label(id, text, size=0.04, span=1): return {"height": 0.0, "id": id, "span": span, "widget": {"Label": {"align": "Center", "size": size, "text": text}}}
def button(id, text, action, span=1): return {"height": 0.0, "id": id, "span": span, "widget": {"Button": {"action": action, "text": text}}}
def toggle(id, text, on, span=1): return {"height": 0.0, "id": id, "span": span, "widget": {"Toggle": {"on": on, "text": text}}}
def slider(id, text, lo, hi, v, span=1): return {"height": 0.0, "id": id, "span": span, "widget": {"Slider": {"max": hi, "min": lo, "text": text, "value": v}}}
def lst(id, rows, sel, span=1): return {"height": 0.0, "id": id, "span": span, "widget": {"List": {"rows": rows, "scroll": 0.0, "selected": sel, "visible": len(rows)}}}

def panel(name, items, width=0.5, first="", trap="", inactive=True, columns=1, layer=0, bg=BG):
    h = 0.04 + sum(0.075 if i["widget"].get("Label") is None else 0.06 for i in items)
    for i in items:
        w = i["widget"]
        if "List" in w: h += 0.07 * (len(w["List"]["rows"]) - 1) + 0.0
    comps = {
        "UiContent": {"items": items},
        "UiFocusLinks": {"first": first, "links": []},
        "UiNode": {"anchor": "Center", "layer": layer, "offset": {"x": 0.0, "y": 0.0}, "size": {"x": round(width * 540), "y": round(h * 540)}},
        "UiPanel": {"accent": ACCENT, "background": bg, "columns": columns, "face": "Fixed", "gap": 0.012, "hover": HOVER,
                    "interactive": True, "max_distance": 0.0, "padding": 0.02, "size": {"x": width, "y": round(h, 3)},
                    "text_color": TEXT, "text_size": 0.03, "widget": WIDGET},
    }
    if inactive: comps["Inactive"] = {}
    if trap: comps["UiFocusTrap"] = {"cancel_action": trap}
    return {"entities": [{"components": comps, "id": 1, "name": "menu " + name}], "format": "marionette.prefab", "version": 1}

def save(name, prefab): dump(f"{H}/{name}.prefab.json", prefab)

save("title", panel("title", [label("name", "MY GAME", 0.06), button("new", "NEW GAME", "menu.new"), button("settings", "SETTINGS", "menu.settings"),
     button("credits", "CREDITS", "menu.credits"), button("quit", "QUIT", "menu.quit")], first="new"))
save("pause", panel("pause", [label("title", "PAUSED"), button("resume", "RESUME", "menu.resume"), button("settings", "SETTINGS", "menu.settings"),
     button("title_screen", "TITLE SCREEN", "menu.title"), button("quit", "QUIT", "menu.quit")], first="resume"))
save("settings", panel("settings", [label("title", "SETTINGS"), button("video", "VIDEO", "menu.page.video"), button("sound", "SOUND", "menu.page.sound"),
     button("controls", "CONTROLS", "menu.page.controls"), button("language", "LANGUAGE", "menu.page.language"),
     button("access", "ACCESSIBILITY", "menu.page.access"), button("back", "BACK", "menu.back")], first="video"))
save("video", panel("video", [label("title", "VIDEO"), lst("quality", ["LOW", "MEDIUM", "HIGH"], 2), toggle("fullscreen", "FULLSCREEN", False),
     slider("brightness", "BRIGHTNESS", 0.5, 2.0, 1.0), button("back", "BACK", "menu.back")], first="quality"))
save("sound", panel("sound", [label("title", "SOUND"), slider("master", "MASTER", 0.0, 1.0, 1.0), slider("music", "MUSIC", 0.0, 1.0, 1.0),
     slider("effects", "EFFECTS", 0.0, 1.0, 1.0), slider("voice", "VOICE", 0.0, 1.0, 1.0), button("back", "BACK", "menu.back")], first="master"))
save("controls", panel("controls", [label("title", "CONTROLS"), button("rebind_jump", "JUMP  {bind:jump}", "menu.rebind.jump"),
     button("rebind_action", "ACTION  {bind:action}", "menu.rebind.action"), button("rebind_pause", "PAUSE  {bind:menu.pause}", "menu.rebind.menu.pause"),
     button("reset", "RESET ALL", "menu.rebind_reset"), button("back", "BACK", "menu.back")], first="rebind_jump"))
save("language", panel("language", [label("title", "LANGUAGE"), lst("language", ["ENGLISH", "FRANCAIS", "DEUTSCH", "ESPANOL"], 0), button("back", "BACK", "menu.back")], first="language"))
save("access", panel("access", [label("title", "ACCESSIBILITY"), toggle("subtitles", "SUBTITLES", False), toggle("reduce_motion", "REDUCE MOTION", False),
     slider("ui_scale", "TEXT SIZE", 0.75, 2.0, 1.0), button("back", "BACK", "menu.back")], first="subtitles"))
save("confirm", panel("confirm", [label("ask", "ARE YOU SURE?", 0.04, 2), button("yes", "YES", "menu.yes"), button("no", "NO", "menu.no")],
     width=0.5, first="no", trap="menu.no", columns=2, layer=2))
save("credits", panel("credits", [label("title", "CREDITS"), lst("lines", ["MADE WITH MARIONETTE", "ART: POOL ASSETS (CC0)", "SEE CREDITS.TXT", "THANKS FOR PLAYING"], -1), button("back", "BACK", "menu.back")], first="back"))
save("loading", panel("loading", [label("title", "LOADING"), {"height": 0.0, "id": "bar", "span": 1, "widget": {"Progress": {"text": "", "value": 0.0}}}], layer=3))

dump(H + "/menus.prefab.json", {"entities": [{"components": {
    "Script": {"path": "kits/menus/menus.ts"},
    "ScriptInit": {"data": json.dumps({"menus": {"start": "title", "play": "", "title_scene": "", "languages": ["en", "fr", "de", "es"]}}, separators=(",", ":"))},
    "WhilePaused": {}}, "id": 1, "name": "menus"}], "format": "marionette.prefab", "version": 1})

def act(*binds): return {"bindings": [{"input": b} for b in binds]}
dump(H + "/menus.actions.json", {"actions": {
    "ui.up": act("key:ArrowUp", "pad:DPadUp"), "ui.down": act("key:ArrowDown", "pad:DPadDown"),
    "ui.left": act("key:ArrowLeft", "pad:DPadLeft"), "ui.right": act("key:ArrowRight", "pad:DPadRight"),
    "ui.accept": act("key:Enter", "pad:South"), "ui.cancel": act("key:Backspace", "pad:East"),
    "ui.next_tab": act("key:KeyE", "pad:RightTrigger"), "ui.prev_tab": act("key:KeyQ", "pad:LeftTrigger"),
    "menu.pause": act("key:Escape", "pad:Start"), "jump": act("key:Space", "pad:South"), "action": act("key:KeyF", "pad:West")},
    "format": "marionette.input-map", "version": 1})

# ---- test scene
def ent(id, name, comps): return {"components": comps, "id": id, "name": name}
tr = lambda x, y, z: {"rotation": {"w": 1.0, "x": 0.0, "y": 0.0, "z": 0.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0}, "translation": {"x": x, "y": y, "z": z}}
ents = [
    ent(1, "camera", {"Camera": {"clear_color": rgba(.05, .06, .09), "projection": {"Perspective": {"far": 50.0, "fov_y_degrees": 60.0, "near": 0.05}}}, "Transform": tr(0, 0, 1.2)}),
    ent(2, "demo game", {"Script": {"path": "kits/menus/demo_game.ts"}, "Transform": tr(0, 0, 0), "WhilePaused": None}),
]
del ents[1]["components"]["WhilePaused"]  # the game must stop when paused
c = json.load(open(H + "/menus.prefab.json"))["entities"][0]
ents.append(ent(3, "menus", c["components"]))
nid = 10
for s in ["title", "pause", "settings", "video", "sound", "controls", "language", "access", "confirm", "credits", "loading"]:
    e = json.load(open(f"{H}/{s}.prefab.json"))["entities"][0]
    ents.append(ent(nid, e["name"], e["components"])); nid += 1
nav = {"accept": "ui.accept", "cancel": "ui.cancel", "down": "ui.down", "left": "ui.left", "next_tab": "ui.next_tab", "prev_tab": "ui.prev_tab", "right": "ui.right", "up": "ui.up"}
dump(R + "/scenes/kit-menus.scene.json", {"entities": ents, "format": "marionette.scene", "version": 1, "resources": {
    "InputConfig": {"action_map": "kits/menus/menus.actions.json"},
    "TimeControl": {"paused": False, "paused_ticks": 0, "scale": 1.0},
    "UiNavigation": {"players": [nav], "repeat_delay": 0.4, "repeat_interval": 0.1, "slider_steps": 20}}})

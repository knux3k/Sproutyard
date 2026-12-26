"""Writes the trial's scene, action map and stand-in script from the example headset scene."""
import json, math, pathlib
here = pathlib.Path(__file__).parent
root = here.parents[2]
scene = json.load(open(root / "examples/xr.scene.json"))
scene["resources"]["InputConfig"]["action_map"] = "trial.actions.json"
json.dump(scene, open(here / "trial.scene.json", "w"), indent=1)
acts = json.load(open(root / "examples/xr.actions.json"))
# Nothing may move the player, so the hands keep meeting the blocks; each button is an action
# of its own, so the recording shows which ones arrived.
acts["actions"] = {k: v for k, v in acts["actions"].items() if k.startswith("grab_")}
for hand in ("left", "right"):
    for b in ("trigger", "squeeze", "primary", "secondary", "thumbstick_x", "thumbstick_y", "thumbstick_click"):
        acts["actions"][f"seen_{hand}_{b}"] = {"bindings": [{"input": f"xr:{hand}/{b}", "scale": 1}]}
json.dump(acts, open(here / "trial.actions.json", "w"), indent=1)

ev = []
def pose(t, src, p):
    for k, v in zip(("px", "py", "pz", "qx", "qy", "qz", "qw", "tracked"), (*p, 0, 0, 0, 1, 1)):
        ev.append({"tick": t, "action": f"xr.{src}.{k}", "value": round(v, 4)})
def button(t, hand, b, v):
    ev.append({"tick": t, "input": f"xr:{hand}/{b}", "value": v})
CYCLE, CYCLES = 360, 50  # 6 s each, 5 minutes
for c in range(CYCLES):
    b = c * CYCLE
    for t in (0, 180):
        a = 0.03 if t else 0.0
        pose(b + t, "head", (a, 1.6, 0))
    for hand, x in (("left", -0.3), ("right", 0.3)):
        # Wait at the block, grab, lift, throw forward, come back.
        for t, y, z in ((0, .86, -.5), (60, .86, -.5), (90, 1.05, -.45), (120, 1.05, -.45), (140, 1.35, -1.2), (200, .86, -.5)):
            pose(b + t, hand, (x, y, z))
        button(b + 40, hand, "squeeze", 1.0)
        button(b + 135, hand, "squeeze", 0.0)
        for i, name in enumerate(("trigger", "primary", "secondary", "thumbstick_click", "thumbstick_y")):
            button(b + 210 + i * 25, hand, name, 1.0)
            button(b + 225 + i * 25, hand, name, 0.0)
ev.sort(key=lambda e: e["tick"])
json.dump({"format": "marionette.input-events", "version": 1, "events": ev}, open(here / "trial.input.json", "w"))

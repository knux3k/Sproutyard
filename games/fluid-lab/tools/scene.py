"""Writes build.ops.json, the recipe of the scene (run it with batch_run), and the key map."""
import json, os
H = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
S = "scenes/main.scene.json"
ops = [{"op": "scene_create", "input": {"scene": S}}]


def op(op_, **k):
    ops.append({"op": op_, "input": {"scene": S, **k}})


def vec(x, y, z):
    return {"x": x, "y": y, "z": z}


def at(x, y, z, q=(0, 0, 0, 1), s=(1, 1, 1)):
    return {"translation": vec(x, y, z), "rotation": dict(zip("xyzw", q)), "scale": vec(*s)}


op("resource_set", resource="FixedStep", value={"dt": 1 / 60})
op("resource_set", resource="InputConfig", value={"action_map": "main.actions.json"})
op("entity_create", name="camera", components={
    "Transform": at(0, 0, 10),
    "Camera": {"clear_color": {"r": .01, "g": .014, "b": .02, "a": 1}, "projection": {"Orthographic": {"height": 10.0, "near": .1, "far": 50.0}}}})
# A plane lies flat; a quarter turn about x stands it up to face the camera.
op("entity_create", name="tank", components={
    "Transform": at(0, 0, 0, (.70710678, 0, 0, .70710678), (60, 1, 60)), "Model": {"asset": "primitive:plane"},
    "ShaderMaterial": {"shader": "shaders/tank.wgsl", "params": [80, 98, 0, 10, 0, 0, 4, 4.9], "textures": ["game:matter", "game:warmth", "game:gas", "game:walls"]}})
op("entity_create", name="lab", components={"Script": {"path": "scripts/lab.ts"}, "JobData": {"arrays": []}})
json.dump({"format": "marionette.ops", "version": 1, "ops": ops}, open(f"{H}/build.ops.json", "w"), indent=1)

keys = {"use": "mouse:Left", "tanks": "key:KeyT", "back": "key:Escape", "heat": "key:KeyH", "pause": "key:Space", "size": "key:KeyB", "clear": "key:Backspace", "lean": "key:F9"}
row = [f"Digit{i}" for i in range(1, 10)] + ["KeyQ", "KeyW", "KeyE", "KeyR", "KeyA", "KeyS", "KeyD", "KeyF", "KeyX", "KeyZ", "KeyC", "KeyV", "KeyN", "KeyM", "KeyG", "KeyJ", "KeyK", "KeyL", "KeyY"]
keys.update({f"t{i + 1}": f"key:{k}" for i, k in enumerate(row)})
keys.update({f"k{i}": f"key:Numpad{i}" for i in range(1, 10)})
keys.update({"k10": "key:Numpad0", "k11": "key:NumpadAdd", "k12": "key:NumpadSubtract"})
json.dump({"format": "marionette.input-map", "version": 1, "actions": {n: {"bindings": [{"input": k, "scale": 1.0}]} for n, k in keys.items()}},
          open(f"{H}/scenes/main.actions.json", "w"), indent=1)

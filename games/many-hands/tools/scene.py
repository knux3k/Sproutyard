"""Writes build.ops.json, the recipe of scenes/main.scene.json (run it with batch_run)."""
import json, math, os, random, sys
sys.path.insert(0, os.path.dirname(__file__))
from yard import height, SPRING, BEDS
S = "scenes/main.scene.json"
ops = [{"op": "scene_create", "input": {"scene": S}}]
def op(op_, **k): ops.append({"op": op_, "input": {"scene": S, **k}})
def res(name, value): op("resource_set", resource=name, value=value)
def rgb(r, g, b, a=1.0): return {"r": r, "g": g, "b": b, "a": a}
def v(x, y, z): return {"x": x, "y": y, "z": z}
def ent(name, comps): op("entity_create", name=name, components=comps)
def at(x, y, z, yaw=0.0, s=(1, 1, 1)):
    return {"translation": v(x, y, z), "rotation": {"x": 0, "y": math.sin(yaw / 2), "z": 0, "w": math.cos(yaw / 2)}, "scale": v(*s)}
def model(name, asset, *a, **k): ent(name, {"Transform": at(*a, **k), "Model": {"asset": f"../assets/models/{asset}.glb"}})

res("FixedStep", {"dt": 1 / 60})
res("TimeControl", {"paused": False, "scale": 1.0, "paused_ticks": 0})
res("InputConfig", {"action_map": "main.actions.json"})
res("SkyLight", {"sky": rgb(.78, .86, 1.0), "ground": rgb(.5, .34, .22), "intensity": .55})
res("ToneMapping", {"exposure": 0.62})
res("AntiAliasing", {"post": True, "cutouts": False, "specular": 0})
res("Shadows", {"distance": 44.0, "resolution": 2048, "softness": 1.5})
ent("camera", {"Transform": at(10, 40, 40), "LookAt": {"target": v(10, 1, 10), "up": v(0, 1, 0)},
    "Camera": {"clear_color": rgb(.33, .55, .53), "projection": {"Perspective": {"fov_y_degrees": 28.0, "near": 1.0, "far": 200.0}}}})
ent("sun", {"DirectionalLight": {"color": rgb(1, .9, .75), "direction": v(-.5, -.8, .3), "illuminance": 1.3}})
op("terrain_create", name="ground", columns=80, rows=80, cell_mm=250, step_mm=1, heights="../assets/ground/heights.png", splat="../assets/ground/splat.png",
   layers=[{"color": c, "texture": "builtin:soft", "tiling_m": t, "roughness": .95} for c, t in (([.50, .27, .13], 2.5), ([.16, .33, .06], 1.6), ([.72, .52, .31], 2.0))])
op("fluid_create", id=40, name="water", cells=[80, 80], cell_mm=250, ground_detail=1, every=1, open=True)
op("component_set", id=40, component="FluidSurface", value={"roughness": .08, "waves": .3, "fade_m": .35, "min_depth_mm": 4, "chunks_per_tick": 32})
op("component_set", id=40, component="FluidSurfaceEdge", value={"fade_m": .06, "depth_tint": True})
ent("source", {"Transform": at(SPRING[0], 2.3, SPRING[1]), "FluidSource": {"field": 40, "kind": "water", "radius": .45, "rate": .13}})
model("slice", "slice", 10, 0, 10)
ent("table", {"Transform": at(10, -.7, 10, s=(160, 1, 160)), "Model": {"asset": "primitive:plane"}, "Material": {"base_color": rgb(.33, .55, .53), "metallic": 0, "roughness": 1}})
model("spring", "spring", 3.55, height(3.7, 2.0) - .12, 1.75, .65, s=(1.25, 1.25, 1.25))
rnd = random.Random(3)
for i in range(10):
    p = 1 + 2 * i
    for name, x, z, yaw in (("back", p, .1, 0), ("left", .1, p, math.pi / 2), ("right", 19.9, p, math.pi / 2)):
        a, b = (height(p - 1, 0), height(p + 1, 0)) if name == "back" else (height(x, max(0, p - 1)), height(x, p + 1))
        model(f"wall-{name}{i}", f"wall{rnd.randrange(3)}", x, min(a, b) - .08, z, yaw + math.pi * rnd.randrange(2))
for x, z in ((.1, .1), (19.9, .1), (.1, 19.9), (19.9, 19.9)):
    model(f"post{x}{z}", "post", x, height(min(20, x), min(20, z)) - .1, z)
for i, (x, z) in enumerate(BEDS): model(f"ring{i}", "ring", x, height(x + 1.75, z) - .03, z, i * 1.3)
for name, gain in (("stream", .3), ("tune", .35)):
    ent(name, {"AudioSource": {"sound": f"../assets/sfx/{name}.ogg", "volume": gain, "looping": True, "trigger": "OnStart"}})
ent("game", {"Script": {"path": "scripts/game.ts"}})
ent("garden", {"Script": {"path": "scripts/garden.ts"}})
json.dump({"format": "marionette.ops", "version": 1, "ops": ops}, open(os.path.join(os.path.dirname(__file__), "../build.ops.json"), "w"), indent=1)

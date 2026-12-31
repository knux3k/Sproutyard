"""Writes build.ops.json, the recipe of every scene (run it with batch_run)."""
import json, math, os, random, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from land import *
def op(op_, **k): ops.append({"op": op_, "input": {"scene": S, **k}})
def res(name, value): op("resource_set", resource=name, value=value)
def rgb(r, g, b, a=1.0): return {"r": r, "g": g, "b": b, "a": a}
def vec(x, y, z): return {"x": x, "y": y, "z": z}
def ent(name, comps): op("entity_create", name=name, components=comps)
def at(x, y, z, yaw=0.0, s=(1, 1, 1)):
    return {"translation": vec(x, y, z), "rotation": {"x": 0, "y": math.sin(yaw / 2), "z": 0, "w": math.cos(yaw / 2)}, "scale": vec(*s)}
def model(name, asset, *a, **k): ent(name, {"Transform": at(*a, **k), "Model": {"asset": f"../assets/models/{asset}.glb"}})
def way(v, x, z): return min(path(x, z, v["river"]), path(x, z, v["route"]))
def fire(v, x, z): return min([path(x, z, r) for r in v["runs"]], default=9)
ops = []
for n, v in enumerate(LEVELS, 1):
    S = "scenes/main.scene.json" if n == 1 else f"scenes/level{n}.scene.json"
    ops.append({"op": "scene_create", "input": {"scene": S}})
    res("FixedStep", {"dt": 1 / 60})
    res("TimeControl", {"paused": False, "scale": 1.0, "paused_ticks": 0})
    res("InputConfig", {"action_map": "main.actions.json"})
    res("PhysicsSettings", {"mode": "Dim3", "gravity": vec(0, -9.81, 0)})
    res("SkyLight", {"sky": rgb(.72, .86, 1.0), "ground": rgb(.36, .42, .3), "intensity": .6})
    res("ToneMapping", {"exposure": 0.66})
    res("AntiAliasing", {"post": True, "cutouts": False, "specular": 0})
    res("Shadows", {"distance": 60.0, "resolution": 2048, "softness": 1.5})
    ent("camera", {"Transform": at(9, 40, 50), "LookAt": {"target": vec(9, 1, 14), "up": vec(0, 1, 0)},
        "Camera": {"clear_color": rgb(.62, .80, .84), "projection": {"Perspective": {"fov_y_degrees": 28.0, "near": 1.0, "far": 250.0}}}})
    ent("sun", {"DirectionalLight": {"color": rgb(1, .92, .78), "direction": vec(-.6, -.85, -.25), "illuminance": 1.45}})
    op("terrain_create", name="ground", columns=NX, rows=NZ, cell_mm=250, step_mm=1, heights=f"../assets/ground/heights{n}.png", splat=f"../assets/ground/splat{n}.png",
       layers=[{"color": c, "texture": "builtin:soft", "tiling_m": t, "roughness": .95} for c, t in (([.20, .36, .08], 2.4), ([.74, .58, .36], 2.0), ([.10, .085, .08], 1.8))])
    op("fluid_create", id=40, name="water", cells=[NX, NZ], cell_mm=250, ground_detail=1, every=1, layers=2, types="main.fluids.json")
    op("component_set", id=40, component="FluidSurface", value={"roughness": .07, "waves": .45, "fade_m": .9, "min_depth_mm": 6, "chunks_per_tick": 48})
    op("component_set", id=40, component="FluidSurfaceEdge", value={"fade_m": .08, "depth_tint": True})
    op("fluid_edit", field=40, mode="fill", kind="water", level=LAKE_LEVEL, rect=[1.5, .5, 16.5, 8.6])
    op("fluid_edit", field=40, mode="fill", kind="water", level=SEA_LEVEL, rect=[0, 21.5, W, L])
    ent("spring", {"Transform": at(9, 5, 2), "FluidSource": {"field": 40, "kind": "water", "radius": .9, "rate": .0}})
    for i, ((x, z), _, rate) in enumerate(v["fires"]): ent(f"crater{i}", {"Transform": at(x, 3, z), "FluidSource": {"field": 40, "kind": "lava", "radius": .3, "rate": rate}})
    ent("table", {"Transform": at(9, -1.2, 15, s=(240, 1, 240)), "Model": {"asset": "primitive:plane"}, "Material": {"base_color": rgb(.62, .80, .84), "metallic": 0, "roughness": 1}})
    model("tray", f"tray{n}", 9, 0, 15)
    for i, (x, z) in enumerate(v["houses"]): model(f"house{i}", f"house{i % 3}", x, height(v, x, z) - .1, z, (-.5, -.3, .5, .4, -.6)[i], s=(1.05, 1.05, 1.05))
    model("lighthouse", "lighthouse", 15.6, .15, 26.4)
    rnd = random.Random(5 + n); k = 0
    while k < 46:
        x, z = rnd.uniform(.6, 17.4), rnd.uniform(.5, 21.4)
        if ((x - 9) / 7.6) ** 2 + ((z - 4.4) / 4.5) ** 2 < 1 or way(v, x, z) < 1.9 or fire(v, x, z) < 1.7 or min(math.hypot(x - a, z - b) for a, b in v["houses"]) < 1.35: continue
        s = rnd.uniform(.65, 1.15); model(f"plant{k}", rnd.choice(("pine", "pine", "tree")), x, height(v, x, z) - .05, z, rnd.uniform(0, 6), s=(s, s, s)); k += 1
    for i in range(16):
        x, z = rnd.uniform(.6, 17.4), rnd.uniform(9.6, 25)
        if way(v, x, z) > 1.3 and fire(v, x, z) > 1.0: s = rnd.uniform(.7, 1.3); model(f"rock{i}", f"rock{i % 3}", x, height(v, x, z) - .05, z, rnd.uniform(0, 6), s=(s, s, s))
    for name, gain in (("stream", .4), ("tune", .3)):
        ent(name, {"AudioSource": {"sound": f"../assets/sfx/{name}.ogg", "volume": gain, "looping": True, "trigger": "OnStart"}})
    ent(f"game{n}", {"Script": {"path": "scripts/game.ts"}})
json.dump({"format": "marionette.ops", "version": 1, "ops": ops}, open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../build.ops.json"), "w"), indent=1)

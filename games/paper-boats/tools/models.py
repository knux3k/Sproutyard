"""Builds every model of Paper Boats in Blender (bpy) and writes assets/models/*.glb.
Run: python tools/models.py (a Python that has bpy)."""
from kit import *
from land import LEVELS, W, L, NX, NZ, height
import kit
kit.OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../assets/models")
clear()
# A folded paper boat, bow toward -Y (the engine's +Z). White: each boat tints it.
p = mat("paper", "ffffff", .85)
hw, hl = .42, .82
def fold(vs, fs, t=.018):
    o = mesh(p, vs, fs); s = o.modifiers.new("t", "SOLIDIFY"); s.thickness = t
    bpy.context.view_layer.objects.active = o; bpy.ops.object.modifier_apply(modifier="t")
for s in (-1, 1):
    fold([(0, -hl, .34), (0, hl, .34), (s * hw, -.16, .2), (s * hw, .16, .2), (0, -.42, -.2), (0, .42, -.2)],
         [(0, 2, 4), (2, 3, 5, 4), (3, 1, 5)])
fold([(0, -.40, .1), (0, .40, .1), (.05, 0, .82)], [(0, 1, 2)]); fold([(0, -.40, .1), (0, .40, .1), (-.05, 0, .82)], [(0, 1, 2)])
save("boat")
# Small houses.
for i, (wall, roof) in enumerate((("f6e7cf", "d9553f"), ("efd9b4", "3f7f8c"), ("fbf3e6", "e39a34"))):
    w_, r_, d_, g_ = mat("wall", wall), mat("roof", roof, .7), mat("door", "6b4632"), mat("pane", "ffd98a", .4)
    box(w_, (0, 0, .35), (1.0, 1.15, .9), bevel=.03)
    mesh(r_, [(-.68, -.72, .74), (.68, -.72, .74), (.68, .72, .74), (-.68, .72, .74), (0, -.72, 1.42), (0, .72, 1.42)], [(0, 1, 4), (1, 2, 5, 4), (2, 3, 5), (3, 0, 4, 5), (0, 3, 2, 1)])
    box(d_, (0, -.58, .27), (.24, .04, .46), bevel=.01)
    for s in (-1, 1): box(g_, (s * .32, -.58, .42), (.17, .04, .2), bevel=.01); box(g_, (s * .51, .1, .42), (.04, .24, .22), bevel=.01)
    box(w_, (.3, .3, 1.2), (.17, .17, .5), bevel=.02); save(f"house{i}")
bark, n1, n2 = mat("bark", "7a5540", .95), mat("n1", "3f7d43", .9), mat("n2", "55954a", .9)
cyl(bark, (0, 0, -.2), (0, 0, .5), .09, .07)
for k, (z, r) in enumerate(((.35, .55), (.75, .45), (1.12, .33), (1.45, .2))):
    bpy.ops.mesh.primitive_cone_add(vertices=9, radius1=r, radius2=.02, depth=.62, location=(0, 0, z + .28), rotation=(0, 0, k)); done(bpy.context.object, n2 if k % 2 else n1, False)
save("pine")
bark, t1, t2 = mat("bark", "8a6246", .95), mat("t1", "7fb24a", .9), mat("t2", "93c25a", .9)
cyl(bark, (0, 0, -.2), (0, 0, .75), .1, .07)
for at_, r in (((0, 0, 1.15), .5), ((.28, .1, .95), .33), ((-.26, -.12, 1.0), .36), ((.02, -.24, 1.35), .3)): ico(rnd.choice((t1, t2)), at_, r, (1, 1, .9), 2, .06, False)
save("tree")
for i in range(3):
    ms = [mat("s1", "b7b0a4"), mat("s2", "9b968c"), mat("s3", "cdc6b8")]
    for k in range(3): ico(ms[(i + k) % 3], (rnd.uniform(-.25, .25), rnd.uniform(-.2, .2), .05), rnd.uniform(.14, .3), (1.1, .9, .75), 2, .1, False)
    save(f"rock{i}")
# The lighthouse that the boats sail for.
wh, rd, dk, lt = mat("wh", "fbf3e6"), mat("rd", "d9553f", .7), mat("dk", "39434a", .6), mat("lt", "ffdf7a", .3)
for i in range(5): cyl(rd if i % 2 else wh, (0, 0, .1 + i * .5), (0, 0, .6 + i * .5), .5 - i * .045, .455 - i * .045, 24)
cyl(dk, (0, 0, 2.6), (0, 0, 2.7), .42, .42, 24); cyl(lt, (0, 0, 2.7), (0, 0, 3.1), .2, .2, 16)
bpy.ops.mesh.primitive_cone_add(vertices=24, radius1=.36, radius2=.02, depth=.36, location=(0, 0, 3.28)); done(bpy.context.object, rd)
ms = [mat("g1", "8d877c"), mat("g2", "a49d90")]
for k in range(9): a = k * .7; ico(rnd.choice(ms), (.72 * math.cos(a), .72 * math.sin(a), .02), .32, (1, 1, .7), 2, .1, False)
save("lighthouse")
cone, band_ = mat("buoy", "ff7a3c", .6), mat("band", "fff6e6", .7)
lathe(cone, [(0, -.1), (.26, -.08), (.28, .06), (.12, .4), (.05, .6), (0, .62)], 16); ball(band_, (0, 0, .66), .07); save("buoy")
# The jug that pours: its lip is at the origin, its body behind it, so it tips about the lip.
p = mat("paper", "ffffff", .85); hx = 12
rim = [(.34 * math.sin(2 * math.pi * i / hx), .62 - .34 * math.cos(2 * math.pi * i / hx) * (1.0 if i else 1.82), 0 if i else .06) for i in range(hx)]
low = [(.46 * math.sin(2 * math.pi * i / hx), .62 - .46 * math.cos(2 * math.pi * i / hx), -.62) for i in range(hx)]
foot = [(.3 * math.sin(2 * math.pi * i / hx), .62 - .3 * math.cos(2 * math.pi * i / hx), -.98) for i in range(hx)]
fold(rim + low + foot, [(r * hx + i, r * hx + (i + 1) % hx, (r + 1) * hx + (i + 1) % hx, (r + 1) * hx + i) for r in (0, 1) for i in range(hx)] + [tuple(range(2 * hx, 3 * hx))], .03)
for a, b in (((0, .94, -.1), (0, 1.36, -.18)), ((0, 1.36, -.18), (0, 1.34, -.55)), ((0, 1.34, -.55), (0, 1.05, -.7))): cyl(p, a, b, .055, .055, 6)
save("jug")
# What falls from it: one metre, thinner as it falls.
lathe(mat("fall", "ffffff", .15), [(.17, 0), (.15, -.12), (.115, -.4), (.1, -.75), (.12, -1)], 12); save("fall")
# The table-top tray that holds the land: each level's cut hillside, and a wooden rim.
edge = [(i * .25, 0.0) for i in range(NX)] + [(W, i * .25) for i in range(NZ)] + [(W - i * .25, L) for i in range(NX)] + [(0.0, L - i * .25) for i in range(NZ)]
def band(v, m, fa, fb):
    vs = []
    for x, z in edge:
        ox, oz = (x - 9) * 1.006, (z - 15) * 1.004; h = height(v, x, z); vs += [(ox, -oz, fa(x, z, h)), (ox, -oz, fb(x, z, h))]
    n = len(edge); mesh(m, vs, [(2 * i, 2 * i + 1, 2 * ((i + 1) % n) + 1, 2 * ((i + 1) % n)) for i in range(n)])
wob = lambda x, z, k: .1 * math.sin(x * .9 + z * .7 + k)
for n, v in enumerate(LEVELS, 1):
    s1, s2, s3 = mat("e1", "8f6a45", .95), mat("e2", "a98258", .95), mat("e3", "6e4e36", .95)
    top, mid = (lambda x, z, h: h * .7 + wob(x, z, 0) * min(1, h)), (lambda x, z, h: h * .3 + wob(x, z, 2) * min(1, h))
    band(v, s1, lambda x, z, h: h + .01, top); band(v, s2, top, mid); band(v, s3, mid, lambda x, z, h: -1.1)
    oak = mat("oak", "b98a5a", .7); g = .32
    for s in (-1, 1): box(oak, (s * (9 + g), -11.4, .2), (.55, 8.4, 2.6), bevel=.12)
    box(oak, (0, -15 - g, .2), (18 + 4 * g, .55, 2.6), bevel=.12)
    save(f"tray{n}")

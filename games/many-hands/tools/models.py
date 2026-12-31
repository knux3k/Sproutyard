"""Builds every model of Many Hands in Blender (bpy) and writes assets/models/*.glb.
Blender is Z up; the exporter turns it, so Blender -Y is the engine's +Z (the front)."""
import bpy, math, os, random, sys
from mathutils import Vector
sys.path.insert(0, os.path.dirname(__file__))
from yard import SIZE, CELL, N, height

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../assets/models")
rnd = random.Random(7)

def lin(hexa):
    c = [int(hexa[i:i + 2], 16) / 255 for i in (0, 2, 4)]
    return tuple(v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in c) + (1.0,)

def mat(name, hexa, rough=0.85, metal=0.0):
    m = bpy.data.materials.new(name); m.use_nodes = True
    p = next(n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
    p.inputs["Base Color"].default_value = lin(hexa)
    p.inputs["Roughness"].default_value = rough; p.inputs["Metallic"].default_value = metal
    return m

def clear():
    bpy.ops.wm.read_factory_settings(use_empty=True)

def done(o, m, smooth=True, bevel=0.0, seg=2):
    o.data.materials.clear(); o.data.materials.append(m)
    bpy.context.view_layer.objects.active = o
    bpy.ops.object.select_all(action="DESELECT"); o.select_set(True)
    bpy.ops.object.transform_apply(location=False, rotation=True, scale=True)
    if bevel:
        b = o.modifiers.new("b", "BEVEL"); b.width = bevel; b.segments = seg
        bpy.ops.object.modifier_apply(modifier="b")
    if smooth: bpy.ops.object.shade_smooth()
    return o

def ball(m, at, r, scale=(1, 1, 1), rot=(0, 0, 0), seg=20, smooth=True):
    bpy.ops.mesh.primitive_uv_sphere_add(segments=seg, ring_count=max(6, seg // 2), radius=r, location=at, rotation=rot)
    o = bpy.context.object; o.scale = scale
    return done(o, m, smooth)

def ico(m, at, r, scale=(1, 1, 1), sub=2, jitter=0.0, smooth=True, rot=(0, 0, 0)):
    bpy.ops.mesh.primitive_ico_sphere_add(subdivisions=sub, radius=r, location=at, rotation=rot)
    o = bpy.context.object; o.scale = scale
    for v in o.data.vertices: v.co *= 1 + rnd.uniform(-jitter, jitter)
    return done(o, m, smooth)

def cyl(m, a, b, r1, r2=None, seg=10, bevel=0.0):
    a, b = Vector(a), Vector(b); d = b - a
    bpy.ops.mesh.primitive_cone_add(vertices=seg, radius1=r1, radius2=r1 if r2 is None else r2, depth=d.length,
                                    location=(a + b) / 2, rotation=d.to_track_quat("Z", "Y").to_euler())
    return done(bpy.context.object, m, True, bevel)

def box(m, at, size, rot=(0, 0, 0), bevel=0.05):
    bpy.ops.mesh.primitive_cube_add(size=1, location=at, rotation=rot)
    o = bpy.context.object; o.scale = size
    return done(o, m, True, bevel)

def lathe(m, profile, seg=28):
    vs, fs = [], []
    for r, z in profile:
        for i in range(seg):
            a = 2 * math.pi * i / seg; vs.append((r * math.cos(a), r * math.sin(a), z))
    for k in range(len(profile) - 1):
        for i in range(seg):
            j = (i + 1) % seg; fs.append((k * seg + i, k * seg + j, (k + 1) * seg + j, (k + 1) * seg + i))
    return mesh(m, vs, fs, True)

def mesh(m, vs, fs, smooth=False):
    me = bpy.data.meshes.new("m"); me.from_pydata(vs, [], fs); me.update()
    o = bpy.data.objects.new("m", me); bpy.context.collection.objects.link(o)
    return done(o, m, smooth)

def save(name):
    obs = [o for o in bpy.context.scene.objects if o.type == "MESH"]
    bpy.ops.object.select_all(action="DESELECT")
    for o in obs: o.select_set(True)
    bpy.context.view_layer.objects.active = obs[0]
    if len(obs) > 1: bpy.ops.object.join()
    o = bpy.context.object; o.name = name
    s = o.modifiers.new("s", "EDGE_SPLIT"); s.split_angle = math.radians(42)
    bpy.ops.object.modifier_apply(modifier="s")
    bpy.context.scene.cursor.location = (0, 0, 0)
    bpy.ops.object.origin_set(type="ORIGIN_CURSOR")
    bpy.ops.export_scene.gltf(filepath=f"{OUT}/{name}.glb", export_format="GLB", export_apply=True, export_texcoords=False)
    print(name, len(o.data.polygons)); clear()

clear()
# The gardener: a clay figure, so every you is the same person in another hat.
clay, blue, cream, dark = mat("clay", "c9764f", .8), mat("overall", "2f5d62", .9), mat("shirt", "f1dfc0", .9), mat("boot", "3b2a26", .7)
for s in (-1, 1):
    ball(dark, (s * .15, -.05, .11), .15, (1, 1.45, .8))
    cyl(blue, (s * .14, 0, .1), (s * .13, 0, .45), .13, .16)
    cyl(cream, (s * .27, 0, .92), (s * .33, -.2, .66), .095, .085)
    ball(clay, (s * .32, -.26, .62), .095)
lathe(blue, [(0, .34), (.25, .36), (.34, .48), (.345, .64), (.29, .8), (.0, .82)])
lathe(cream, [(.0, .7), (.30, .74), (.29, .88), (.2, 1.03), (0, 1.06)])
box(blue, (0, -.255, .84), (.3, .07, .24), (-.12, 0, 0), .03)
ball(clay, (0, -.01, 1.22), .215, (1, .97, .98), seg=24)
ball(clay, (0, -.215, 1.2), .045)
for s in (-1, 1): ball(dark, (s * .085, -.2, 1.25), .026, seg=10)
save("gardener")
hat = mat("hat", "ffffff", .95)
lathe(hat, [(.0, .30), (.09, .295), (.17, .26), (.215, .15), (.235, .05), (.36, .025), (.50, -.02), (.565, -.055), (.55, -.075), (.36, -.01), (.2, .0), (0, .01)], 32)
save("hat")
wood, iron = mat("wood", "a8743f", .8), mat("iron", "8d979c", .45, .6)
cyl(wood, (0, 0, .05), (0, 0, 1.05), .028); cyl(wood, (-.1, 0, 1.06), (.1, 0, 1.06), .03)
box(iron, (0, 0, -.1), (.25, .035, .34), bevel=.016)
save("shovel")
stones = lambda: [mat("s1", "b9a892"), mat("s2", "a3937f"), mat("s3", "cbbba3"), mat("s4", "94867a")]
for v in range(3):
    ms = stones()
    for row, (z, h) in enumerate(((.16, .34), (.46, .3), (.72, .24))):
        x = -1.0
        while x < .98:
            w = min(rnd.uniform(.3, .55), 1.0 - x)
            if 1.0 - x - w < .2: w = 1.0 - x
            box(rnd.choice(ms), (x + w / 2, rnd.uniform(-.02, .02), z), (w - .02, .42 - .05 * row + rnd.uniform(-.03, .03), h), (0, 0, rnd.uniform(-.03, .03)), .05)
            x += w
    save(f"wall{v}")
ms = stones()
for i, (z, s) in enumerate(((.2, .62), (.62, .56), (.98, .5))): box(ms[i], (0, 0, z), (s, s, .42), (0, 0, rnd.uniform(-.08, .08)), .06)
box(ms[2], (0, 0, 1.24), (.72, .72, .13), bevel=.04)
save("post")
# The spring: a carved stone mouth in a heap of boulders.
ms = stones(); deep, moss = mat("deep", "23302f"), mat("moss", "6f8f3f")
for at, r in (((-.75, .25, .3), .55), ((.8, .3, .25), .5), ((0, .65, .65), .75), ((-.45, .6, 1.0), .45), ((.5, .7, .95), .4), ((-1.15, -.1, .1), .3), ((1.2, -.15, .1), .28)):
    ico(rnd.choice(ms), at, r, (1, .9, .85), 2, .09, False)
box(ms[2], (0, .05, .62), (.95, .4, .9), bevel=.1); box(deep, (0, -.15, .62), (.5, .06, .42), bevel=.02)
box(ms[0], (0, -.3, .4), (.62, .5, .1), bevel=.03)
ico(moss, (-.4, .25, 1.12), .26, (1.3, 1, .4), 2, .1); ico(moss, (.65, .15, .72), .2, (1.2, 1, .5), 2, .1)
save("spring")
bar = mat("bar", "4a4744", .5, .5)
for i in range(7): cyl(bar, (-.9 + .3 * i, 0, -.2), (-.9 + .3 * i, 0, .85), .035)
for z in (.12, .74): box(bar, (0, 0, z), (2.0, .07, .07), bevel=.01)
save("drain")
ms = stones()
for i in range(22):
    a = 2 * math.pi * i / 22 + rnd.uniform(-.05, .05); r = 1.86 + rnd.uniform(-.06, .06)
    ico(rnd.choice(ms), (r * math.cos(a), r * math.sin(a), .03), rnd.uniform(.12, .19), (1.2, .9, .75), 1, .1, False, (0, 0, a))
save("ring")
# Plants.
dry, drier = mat("dry", "8d6e4b"), mat("drier", "6d5238")
for a in (0, 2.1, 4.2):
    c, s = math.cos(a), math.sin(a)
    cyl(dry, (0, 0, 0), (.06 * c, .06 * s, .25), .016, .012, 6); cyl(dry, (.06 * c, .06 * s, .25), (.17 * c, .17 * s, .3), .012, .009, 6)
    ico(drier, (.2 * c, .2 * s, .26), .05, (1, 1, 1.3), 1, .15, False)
save("withered")
def leaf(m, a, l, w, z0, z1, droop=0.06):
    c, s = math.cos(a), math.sin(a); p = lambda r, o, z: (r * c - o * s, r * s + o * c, z)
    vs = [p(.01, 0, z0), p(l * .5, w, z1), p(l * .5, 0, z1 - .03), p(l * .5, -w, z1), p(l, 0, z1 - droop)]
    mesh(m, vs + [(x, y, z - .012) for x, y, z in vs], [(0, 2, 1), (0, 3, 2), (1, 2, 4), (2, 3, 4), (5, 6, 7), (5, 7, 8), (6, 9, 7), (7, 9, 8)])
def stalk(m, h, r=.02): cyl(m, (0, 0, 0), (0, 0, h), r, r * .8, 7)
g = mat("g", "5f9a3c"); stalk(g, .14); leaf(g, .4, .2, .05, .1, .19); leaf(g, 3.5, .2, .05, .1, .19); save("sprout")
def petals(m, n, z, l, w, up, tilt=0.0):
    for i in range(n):
        a = 2 * math.pi * i / n + tilt
        ball(m, (l * .6 * math.cos(a), l * .6 * math.sin(a), z + up * .5), l * .5, (1, w, .28), (0, -math.atan2(up, l), a), 10)
g = mat("g", "4f8f3a"); r = mat("tulip", "e8455a", .6); stalk(g, .5); leaf(g, .3, .3, .06, .02, .3, -.08); leaf(g, 3.3, .28, .06, .02, .28, -.08)
lathe(r, [(0, .48), (.1, .5), (.15, .6), (.135, .72), (.09, .8), (.1, .7), (.0, .55)], 9); save("flower0")
g = mat("g", "4f8f3a"); y, w_ = mat("eye", "f3b61f", .7), mat("daisy", "fff6e6", .7); stalk(g, .42); [leaf(g, a, .2, .04, .03, .12) for a in (0, 2, 4)]
petals(w_, 11, .43, .2, .3, .02); ball(y, (0, 0, .45), .075, (1, 1, .6), seg=12); save("flower1")
g = mat("g", "4c8440"); v = mat("violet", "7a5be0", .7); v2 = mat("violet2", "a78bf5", .7); stalk(g, .6); [leaf(g, a, .24, .035, .03, .2) for a in (0, 1.6, 3.1, 4.7)]
for i in range(16):
    a = i * 2.4; z = .28 + i * .025; rr = .085 * (1 - i / 22); ico(v if i % 3 else v2, (rr * math.cos(a), rr * math.sin(a), z), .055 * (1.1 - i / 26), sub=1)
save("flower2")
g = mat("g", "5a9640"); o, bk = mat("poppy", "ff8a2b", .6), mat("heart", "4a2a1c"); stalk(g, .46, .015); [leaf(g, a, .2, .05, .02, .1) for a in (.5, 2.6, 4.6)]
petals(o, 5, .47, .2, .62, .1); ball(bk, (0, 0, .5), .055, seg=10); save("flower3")
g = mat("g", "4c8a4a"); p, pk = mat("pink", "ff7fb0", .6), mat("pinkeye", "ffe08a"); stalk(g, .44); [leaf(g, a, .24, .06, .03, .14) for a in (.2, 2.3, 4.4)]
petals(p, 7, .45, .19, .5, .05); petals(p, 6, .49, .12, .5, .07, .3); ball(pk, (0, 0, .52), .045, seg=10); save("flower4")
g, g2 = mat("g", "7fae45"), mat("g2", "5c9440")
for i in range(9): leaf(rnd.choice((g, g2)), rnd.uniform(0, 6.3), rnd.uniform(.1, .24), .022, 0, rnd.uniform(.14, .26), -.06)
save("grass")
# Trees: the bare tree always stands; its crown is one white model that each bed tints.
bark = mat("bark", "7a5a48", .95)
def limb(a, b, r1, r2, depth):
    cyl(bark, a, b, r1, r2, 9)
    if depth == 0: return
    d = Vector(b) - Vector(a)
    for k in range(3 if depth == 2 else 2):
        t = rnd.uniform(0, 6.3); n = d.normalized() * rnd.uniform(.5, .7) + Vector((math.cos(t), math.sin(t), rnd.uniform(.1, .6))) * .55
        limb(b, Vector(b) + n * (.75 if depth == 2 else .5), r2, r2 * .5, depth - 1)
limb((0, 0, -.15), (.05, 0, .55), .19, .14, 0); limb((.05, 0, .5), (0, .05, 1.15), .14, .1, 2)
for i in range(5):
    a = i * 1.26; cyl(bark, (.05 * math.cos(a), .05 * math.sin(a), .2), (.36 * math.cos(a), .36 * math.sin(a), -.06), .09, .04, 7)
save("tree")
wh = mat("crown", "ffffff", .9)
for i in range(46):
    u, t = rnd.uniform(-.55, 1), i * 2.39996; q = math.sqrt(1 - u * u); R = 1.0 + rnd.uniform(-.08, .1)
    ico(wh, (R * q * math.cos(t), R * q * math.sin(t), 2.05 + .72 * R * u), rnd.uniform(.26, .4), (1, 1, .85), 2, .05)
ico(wh, (0, 0, 2.05), .95, (1, 1, .75), 2)
save("crown")
# The yard is a slice of earth: soil bands under the ground's edge, from the same heights.
top, midc, low, base = mat("soil1", "8a5a3a", .95), mat("soil2", "a06c45", .95), mat("soil3", "6b4632", .95), mat("soil4", "54382b", .95)
edge = [(i * CELL, 0.0) for i in range(N)] + [(SIZE, i * CELL) for i in range(N)] + [(SIZE - i * CELL, SIZE) for i in range(N)] + [(0.0, SIZE - i * CELL) for i in range(N)]
def band(m, fa, fb, push):
    vs = []
    for x, z in edge:
        ox = (x - 10) * (1 + push); oz = (z - 10) * (1 + push); h = height(x, z)
        vs += [(ox, -oz, fa(x, z, h)), (ox, -oz, fb(x, z, h))]
    n = len(edge); mesh(m, vs, [(2 * i, 2 * i + 1, 2 * ((i + 1) % n) + 1, 2 * ((i + 1) % n)) for i in range(n)])
wob = lambda x, z, k: .07 * math.sin(x * 1.1 + z * .8 + k) + .04 * math.sin(x * 2.7 - z * 2.3 + k * 2)
l1 = lambda x, z, h: h - .42 + wob(x, z, 0); l2 = lambda x, z, h: .55 + wob(x, z, 2); l3 = lambda x, z, h: -.1 + wob(x, z, 4)
band(top, lambda x, z, h: h + .01, l1, .021); band(midc, l1, l2, .021); band(low, l2, l3, .021); band(base, l3, lambda x, z, h: -.7, .021)
save("slice")

"""Small helpers over Blender (bpy) for tools/models.py.
Blender is Z up; the exporter turns it, so Blender -Y is the engine's +Z (the front)."""
import bpy, math, os, random, sys
from mathutils import Vector
sys.path.insert(0, os.path.dirname(__file__))

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../assets/models")
rnd = random.Random(11)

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


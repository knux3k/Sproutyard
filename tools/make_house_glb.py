"""Writes examples/assets/house.glb: the PHY-16 example house, one named node per piece.

Every piece is a unit cube scaled by its node (so the pieces' node scales are exercised),
with one of three materials: stone, wood and roof tiles. Run from the repository root:
`python3 tools/make_house_glb.py`. CC0, made for the engine.
"""
import json, math, struct

def cube():
    pos, nor, idx = [], [], []
    faces = [((1,0,0),(0,1,0),(0,0,1)), ((-1,0,0),(0,1,0),(0,0,-1)),
             ((0,1,0),(0,0,1),(1,0,0)), ((0,-1,0),(0,0,-1),(1,0,0)),
             ((0,0,1),(1,0,0),(0,1,0)), ((0,0,-1),(-1,0,0),(0,1,0))]
    for n, u, v in faces:
        base = len(pos)
        for su, sv in ((-1,-1),(1,-1),(1,1),(-1,1)):
            pos.append(tuple(0.5*n[k] + 0.5*su*u[k] + 0.5*sv*v[k] for k in range(3)))
            nor.append(n)
        # Counter-clockwise seen from outside: u x v = n for every face above.
        idx += [base, base+1, base+2, base, base+2, base+3]
    return pos, nor, idx

def quat_x(deg):
    a = math.radians(deg) / 2
    return [math.sin(a), 0.0, 0.0, math.cos(a)]

# name, material, translation, scale, rotation
P = []
P.append(("Foundation", 0, (0, 0.15, 0), (6, 0.3, 5), None))
for name, x, z in (("PostNW", -2.85, -2.35), ("PostNE", 2.85, -2.35), ("PostSW", -2.85, 2.35), ("PostSE", 2.85, 2.35)):
    P.append((name, 1, (x, 1.5, z), (0.3, 2.4, 0.3), None))
P.append(("BeamN", 1, (0, 2.85, -2.35), (6, 0.3, 0.3), None))
P.append(("BeamS", 1, (0, 2.85, 2.35), (6, 0.3, 0.3), None))
for c in range(3):
    y = 0.7 + 0.8 * c
    P.append((f"WallN{c+1}", 1, (0, y, -2.35), (5.4, 0.8, 0.1), None))
    P.append((f"WallS{c+1}", 1, (0, y, 2.35), (5.4, 0.8, 0.1), None))
    P.append((f"WallE{c+1}", 1, (2.85, y, 0), (0.1, 0.8, 4.4), None))
    P.append((f"WallW{c+1}", 1, (-2.85, y, 0), (0.1, 0.8, 4.4), None))
ang = 25.0
zc = 0.08 + 1.6 * math.cos(math.radians(ang))
yc = 4.45 - 1.6 * math.sin(math.radians(ang))
P.append(("RoofN", 2, (0, yc, -zc), (6.4, 0.15, 3.2), quat_x(-ang)))
P.append(("RoofS", 2, (0, yc, zc), (6.4, 0.15, 3.2), quat_x(ang)))

pos, nor, idx = cube()
bin_ = b"".join(struct.pack("<3f", *p) for p in pos)
nor_off = len(bin_)
bin_ += b"".join(struct.pack("<3f", *n) for n in nor)
idx_off = len(bin_)
bin_ += b"".join(struct.pack("<H", i) for i in idx)
while len(bin_) % 4:
    bin_ += b"\0"
mats = [("stone", [0.55, 0.53, 0.5, 1]), ("wood", [0.55, 0.36, 0.2, 1]), ("roof", [0.6, 0.2, 0.15, 1])]
nodes = []
for name, m, t, s, r in P:
    n = {"name": name, "mesh": m, "translation": list(t), "scale": list(s)}
    if r:
        n["rotation"] = r
    nodes.append(n)
doc = {
    "asset": {"version": "2.0", "generator": "sproutyard tools/make_house_glb.py"},
    "scene": 0,
    "scenes": [{"nodes": list(range(len(nodes)))}],
    "nodes": nodes,
    "materials": [{"name": n, "pbrMetallicRoughness": {"baseColorFactor": c, "metallicFactor": 0, "roughnessFactor": 0.9}} for n, c in mats],
    "meshes": [{"name": n, "primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1}, "indices": 2, "material": i, "mode": 4}]} for i, (n, _) in enumerate(mats)],
    "buffers": [{"byteLength": len(bin_)}],
    "bufferViews": [
        {"buffer": 0, "byteOffset": 0, "byteLength": nor_off, "target": 34962},
        {"buffer": 0, "byteOffset": nor_off, "byteLength": idx_off - nor_off, "target": 34962},
        {"buffer": 0, "byteOffset": idx_off, "byteLength": len(idx) * 2, "target": 34963},
    ],
    "accessors": [
        {"bufferView": 0, "componentType": 5126, "count": len(pos), "type": "VEC3", "min": [-0.5]*3, "max": [0.5]*3},
        {"bufferView": 1, "componentType": 5126, "count": len(nor), "type": "VEC3"},
        {"bufferView": 2, "componentType": 5123, "count": len(idx), "type": "SCALAR"},
    ],
}
text = json.dumps(doc, separators=(",", ":")).encode()
while len(text) % 4:
    text += b" "
out = b"glTF" + struct.pack("<II", 2, 12 + 8 + len(text) + 8 + len(bin_))
out += struct.pack("<I", len(text)) + b"JSON" + text
out += struct.pack("<I", len(bin_)) + b"BIN\0" + bin_
open("examples/assets/house.glb", "wb").write(out)
print(len(out), "bytes,", len(nodes), "pieces")

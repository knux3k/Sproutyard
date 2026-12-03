#!/usr/bin/env python3
"""Keep only the named animation clips of a .glb and drop every buffer region nothing uses.

usage: slim_glb.py in.glb out.glb Clip1 Clip2 ...
Used to make examples/assets/knight.glb from the CC0 pool model (see examples/assets/LICENSE.md).
"""
import json, struct, sys

src, dst, *keep = sys.argv[1:]
b = open(src, 'rb').read()
jl = struct.unpack('<I', b[12:16])[0]
j = json.loads(b[20:20 + jl])
bl = struct.unpack('<I', b[20 + jl:24 + jl])[0]
bin_ = b[28 + jl:28 + jl + bl]

j['animations'] = [a for a in j['animations'] if a['name'] in keep]
missing = set(keep) - {a['name'] for a in j['animations']}
if missing:
    sys.exit(f'clips not found: {sorted(missing)}')

used = set()
for m in j['meshes']:
    for p in m['primitives']:
        used.update(p['attributes'].values())
        if 'indices' in p:
            used.add(p['indices'])
        for t in p.get('targets', []):
            used.update(t.values())
for s in j.get('skins', []):
    if 'inverseBindMatrices' in s:
        used.add(s['inverseBindMatrices'])
for a in j['animations']:
    for s in a['samplers']:
        used.update((s['input'], s['output']))
order = sorted(used)
amap = {o: i for i, o in enumerate(order)}

out = bytearray()
views, vmap = [], {}

def view(old):
    if old in vmap:
        return vmap[old]
    v = j['bufferViews'][old]
    while len(out) % 4:
        out.append(0)
    nv = {'buffer': 0, 'byteOffset': len(out), 'byteLength': v['byteLength']}
    out.extend(bin_[v.get('byteOffset', 0):v.get('byteOffset', 0) + v['byteLength']])
    for k in ('byteStride', 'target'):
        if k in v:
            nv[k] = v[k]
    views.append(nv)
    vmap[old] = len(views) - 1
    return vmap[old]

accs = []
for o in order:
    a = dict(j['accessors'][o])
    if 'bufferView' in a:
        a['bufferView'] = view(a['bufferView'])
    accs.append(a)
for img in j.get('images', []):
    if 'bufferView' in img:
        img['bufferView'] = view(img['bufferView'])

for m in j['meshes']:
    for p in m['primitives']:
        p['attributes'] = {k: amap[v] for k, v in p['attributes'].items()}
        if 'indices' in p:
            p['indices'] = amap[p['indices']]
        p['targets'] = [{k: amap[v] for k, v in t.items()} for t in p.get('targets', [])] or None
        if p['targets'] is None:
            del p['targets']
for s in j.get('skins', []):
    if 'inverseBindMatrices' in s:
        s['inverseBindMatrices'] = amap[s['inverseBindMatrices']]
for a in j['animations']:
    for s in a['samplers']:
        s['input'], s['output'] = amap[s['input']], amap[s['output']]

j['accessors'], j['bufferViews'] = accs, views
j['buffers'] = [{'byteLength': len(out)}]
while len(out) % 4:
    out.append(0)
js = json.dumps(j, separators=(',', ':')).encode()
js += b' ' * (-len(js) % 4)
total = 12 + 8 + len(js) + 8 + len(out)
open(dst, 'wb').write(
    struct.pack('<4sII', b'glTF', 2, total) + struct.pack('<I4s', len(js), b'JSON') + js
    + struct.pack('<I4s', len(out), b'BIN\0') + bytes(out))
print(dst, total, 'bytes')

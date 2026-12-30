"""Writes assets/ground/heights<n>.png (16-bit, a step a millimetre), splat<n>.png and scenes/scripts/land.ts."""
import json, math, os, struct, sys, zlib
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import land
from land import LEVELS, NX, NZ, CELL, height, smooth, path
HERE = os.path.dirname(os.path.abspath(__file__))
def png(name, depth, kind, rows):
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    with open(f"{HERE}/../assets/ground/{name}.png", "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", NX + 1, NZ + 1, depth, kind, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(b"".join(b"\0" + r for r in rows), 9)) + chunk(b"IEND", b""))
for n, v in enumerate(LEVELS, 1):
    png(f"heights{n}", 16, 0, [b"".join(struct.pack(">H", round(height(v, c * CELL, r * CELL) * 1000)) for c in range(NX + 1)) for r in range(NZ + 1)])
    rows = []
    for r in range(NZ + 1):
        b = bytearray()
        for c in range(NX + 1):
            x, z = c * CELL, r * CELL
            ash = max([1 - smooth(1.3, 2.6, min(math.hypot(x - f[0][0], z - f[0][1]), path(x, z, f[1]) + .7)) for f in v["fires"]], default=0)
            lake = ((x - 9) / 6.9) ** 2 + ((z - 4.4) / 3.7) ** 2
            sand = max(smooth(20.6, 22.6, z + .5 * math.sin(x * .7)), 1 - smooth(.3, 1.5, path(x, z, v["river"])), 1 - smooth(.8, 1.2, lake)) * (1 - ash)
            a, s = round(255 * ash), round(255 * sand); b += bytes((255 - a - s if a + s <= 255 else 0, s, a, 0))
        rows.append(bytes(b))
    png(f"splat{n}", 8, 6, rows)
with open(f"{HERE}/../scenes/scripts/land.ts", "w") as f:
    f.write("// Written by tools/ground.py from tools/land.py: the levels, and the places the ground was shaped for.\n")
    for k in ("W", "L", "SEA_LEVEL", "LAKE_LEVEL"): f.write(f"export const {k} = {json.dumps(getattr(land, k))};\n")
    keep = ("name", "tip", "spring", "need", "dry", "back", "dig", "raise", "pour", "par", "houses", "runs", "route", "plan")
    f.write("export const LEVELS: any[] = [\n" + "".join("  " + json.dumps({k: v[k] for k in keep}) + ",\n" for v in LEVELS) + "];\n")

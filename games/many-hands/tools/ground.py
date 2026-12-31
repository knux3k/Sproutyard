"""Writes assets/ground/heights.png (16-bit, one step a millimetre) and splat.png."""
import os, struct, zlib, sys
sys.path.insert(0, os.path.dirname(__file__))
from yard import N, CELL, SIZE, height, GULLY, BEDS, SPRING, seg, smooth

def png(path, w, h, depth, kind, rows):
    raw = b"".join(b"\0" + r for r in rows)
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, depth, kind, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))

out = os.path.join(os.path.dirname(__file__), "../assets/ground")
V = N + 1
hs = [[height(c * CELL, r * CELL) for c in range(V)] for r in range(V)]
png(f"{out}/heights.png", V, V, 16, 0, [b"".join(struct.pack(">H", round(h * 1000)) for h in row) for row in hs])
# Red: dry soil. Blue: the pale sand of the old stream bed. Green (moss) is painted in play.
rows = []
for r in range(V):
    b = bytearray()
    for c in range(V):
        d = min(seg(c * CELL, r * CELL, p, q) for p, q in zip(GULLY, GULLY[1:]))
        s = round(255 * (1 - smooth(0.35, 0.95, d)))
        b += bytes((255 - s, 0, s, 0))
    rows.append(bytes(b))
png(f"{out}/splat.png", V, V, 8, 6, rows)
print(min(map(min, hs)), max(map(max, hs)))

with open(os.path.join(os.path.dirname(__file__), "../scenes/scripts/yard.ts"), "w") as f:
    f.write("// Written by tools/ground.py from tools/yard.py: the places the ground was shaped for.\n")
    f.write(f"export const SIZE = {SIZE};\nexport const SPRING = {list(SPRING)};\n")
    f.write(f"export const BEDS = {[list(b) for b in BEDS]};\nexport const GULLY = {[list(g) for g in GULLY]};\n")

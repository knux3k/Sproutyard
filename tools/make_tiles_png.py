#!/usr/bin/env python3
"""Makes examples/assets/tiles-16.png for the 2D scene helper proofs (TWO-4, decision 0446).

A 4 x 5 sheet of 16 x 16 pixel tiles, drawn from the rules below and nothing else (CC0):
  tiles 0..15   ground with a grass rim on every side that has no neighbour; the tile number is
                the neighbour mask (1 north, 2 east, 4 south, 8 west joined), as an edge rule
                indexes its sixteen tiles
  tiles 16..19  four frames of water, a light ripple moving one step each frame
Run: python3 tools/make_tiles_png.py
"""
from PIL import Image

T = 16
SOIL = (104, 76, 52, 255)
SOIL_DARK = (88, 62, 42, 255)
GRASS = (92, 168, 76, 255)
WATER = (52, 112, 200, 255)
RIPPLE = (150, 200, 245, 255)

sheet = Image.new("RGBA", (4 * T, 5 * T), (0, 0, 0, 0))


def put(index, tile):
    sheet.paste(tile, ((index % 4) * T, (index // 4) * T))


for mask in range(16):
    tile = Image.new("RGBA", (T, T), SOIL)
    px = tile.load()
    # A fixed speckle, so the soil is not flat.
    for i in range(T):
        for j in range(T):
            if (i * 7 + j * 13 + mask) % 11 == 0:
                px[i, j] = SOIL_DARK
    for bit, rim in ((1, "n"), (2, "e"), (4, "s"), (8, "w")):
        if mask & bit:
            continue
        for k in range(T):
            for d in range(3):
                x, y = {"n": (k, d), "s": (k, T - 1 - d), "w": (d, k), "e": (T - 1 - d, k)}[rim]
                px[x, y] = GRASS
    put(mask, tile)

for frame in range(4):
    tile = Image.new("RGBA", (T, T), WATER)
    px = tile.load()
    for i in range(T):
        # The ripple crest runs along the top and moves right by 4 pixels a frame.
        if (i - 4 * frame) % 8 < 3:
            px[i, 3] = RIPPLE
            px[i, 4] = RIPPLE
    put(16 + frame, tile)

sheet.save("examples/assets/tiles-16.png", optimize=True)

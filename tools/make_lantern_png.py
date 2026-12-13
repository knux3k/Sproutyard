#!/usr/bin/env python3
"""Makes the images of the 2D lantern proof (TWO-3, decisions 0444 and 0445), from the rules
below and nothing else (CC0):
  examples/assets/dungeon-16.png         a 2 x 1 sheet of 16 x 16 tiles: 0 stone floor, 1 brick wall
  examples/assets/crate-16.png           a wooden crate, 16 x 16
  examples/assets/crate-16-normal.png    its normal map (bevelled edges, planks), green up; read
                                         linear through crate-16-normal.png.import.json
  examples/assets/lantern-16.png         a small lantern, 16 x 16
Run: python3 tools/make_lantern_png.py
"""
import json
import math
from PIL import Image

T = 16
OUT = "examples/assets/"


def speckle(px, base, dark, seed):
    for i in range(T):
        for j in range(T):
            px[i, j] = dark if (i * 7 + j * 13 + seed) % 9 == 0 else base


# Tileset: floor and wall.
sheet = Image.new("RGBA", (2 * T, T), (0, 0, 0, 0))
floor = Image.new("RGBA", (T, T))
speckle(floor.load(), (150, 150, 160, 255), (120, 120, 130, 255), 1)
fp = floor.load()
for k in range(T):
    fp[k, 0] = fp[0, k] = (105, 105, 115, 255)
wall = Image.new("RGBA", (T, T))
wp = wall.load()
for j in range(T):
    for i in range(T):
        course = j // 4
        joint = j % 4 == 3 or (i + (course % 2) * 4) % 8 == 7
        wp[i, j] = (70, 60, 60, 255) if joint else (170, 90, 70, 255)
sheet.paste(floor, (0, 0))
sheet.paste(wall, (T, 0))
sheet.save(OUT + "dungeon-16.png")

# Crate and its normal map: a bevel two texels wide round the edge, three planks.
crate = Image.new("RGBA", (T, T))
cp = crate.load()
normal = Image.new("RGBA", (T, T))
nq = normal.load()
for j in range(T):
    for i in range(T):
        edge = min(i, j, T - 1 - i, T - 1 - j)
        plank_gap = j in (5, 10)
        cp[i, j] = (120, 80, 40, 255) if edge < 2 or plank_gap else (190, 140, 80, 255)
        nx = ny = 0.0
        if edge < 2:
            # Faces lean outward: left edge points -x, top edge +y (image rows go down).
            if i == edge:
                nx = -0.7
            elif T - 1 - i == edge:
                nx = 0.7
            if j == edge:
                ny = 0.7
            elif T - 1 - j == edge:
                ny = -0.7
        elif plank_gap:
            ny = 0.5 if j == 5 else -0.5
        nz = math.sqrt(max(0.0, 1.0 - nx * nx - ny * ny))
        nq[i, j] = (round((nx * 0.5 + 0.5) * 255), round((ny * 0.5 + 0.5) * 255), round((nz * 0.5 + 0.5) * 255), 255)
crate.save(OUT + "crate-16.png")
normal.save(OUT + "crate-16-normal.png")
with open(OUT + "crate-16-normal.png.import.json", "w") as f:
    json.dump({"colour_space": "linear"}, f)
    f.write("\n")

# Lantern: a dark frame round a bright glass.
lamp = Image.new("RGBA", (T, T), (0, 0, 0, 0))
lp = lamp.load()
for j in range(2, 15):
    for i in range(4, 12):
        frame = i in (4, 11) or j in (2, 3, 14)
        lp[i, j] = (60, 50, 40, 255) if frame else (255, 220, 120, 255)
for i in range(6, 10):
    lp[i, 1] = (60, 50, 40, 255)
lamp.save(OUT + "lantern-16.png")

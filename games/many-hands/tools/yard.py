"""The shape of the yard, shared by the ground image and the Blender models."""
import math, random

SIZE = 20.0      # metres a side
CELL = 0.25      # ground cell, metres
N = int(SIZE / CELL)
SPRING = (4.2, 2.6)
GULLY = [(4.2, 2.6), (6.6, 5.4), (9.6, 8.2), (9.4, 12.0), (10.6, 16.0), (10.8, 20.2)]
BEDS = [(4.0, 9.6), (15.6, 4.6), (16.2, 11.2), (4.4, 16.0), (16.2, 17.0)]
BED_R = 1.7

def seg(px, pz, a, b):
    ax, az = a; bx, bz = b
    dx, dz = bx - ax, bz - az
    t = max(0.0, min(1.0, ((px - ax) * dx + (pz - az) * dz) / (dx * dx + dz * dz)))
    return math.hypot(px - ax - t * dx, pz - az - t * dz)

def smooth(a, b, x):
    t = max(0.0, min(1.0, (x - a) / (b - a)))
    return t * t * (3 - 2 * t)

def bumps(x, z):
    return (0.05 * math.sin(x * 0.9 + 1.3) * math.cos(z * 0.7) + 0.03 * math.sin(x * 2.1 + z * 1.7)
            + 0.012 * math.sin(x * 5.3 - z * 4.1))

def height(x, z):
    h = 2.3 - 0.062 * z + bumps(x, z)
    # The yard tips a little toward its middle, so spilt water comes back to the gully.
    h += 0.012 * abs(x - 10.0)
    # A low rise shields the far back bed: water must be led round it or cut through it.
    h += 0.30 * math.exp(-(((x - 11.6) / 1.3) ** 2 + ((z - 4.6) / 2.6) ** 2))
    for bx, bz in BEDS:
        d = math.hypot(x - bx, z - bz)
        level = 2.3 - 0.062 * bz + 0.012 * abs(bx - 10.0) + 0.02
        k = 1 - smooth(BED_R * 0.9, BED_R * 1.9, d)
        h = h * (1 - k) + level * k
        h -= 0.13 * (1 - smooth(BED_R * 0.55, BED_R, d))
    g = min(seg(x, z, a, b) for a, b in zip(GULLY, GULLY[1:]))
    h -= 0.42 * math.exp(-((g / 0.66) ** 2))
    return h

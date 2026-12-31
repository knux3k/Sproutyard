"""The shapes of the hillsides, shared by the ground images, the scenes and the models."""
import math
W, L = 18.0, 30.0   # metres: across, and from the mountain lake (0) down to the sea
CELL = 0.25
NX, NZ = int(W / CELL), int(L / CELL)
LAKE, LAKE_LEVEL, SEA_LEVEL = (9.0, 4.4), 4.42, 1.25
BEND = [(9.0, 9.4), (6.2, 12.0), (8.6, 14.6), (11.2, 17.0), (9.4, 20.0), (8.8, 24.0)]
DAM = [(9.0, 7.2), (9.0, 10.0)]
# river, bed: a ready riverbed and its depth; ridge: z, height, half width across the slope.
# fires: crater, the lava's bed, m3 a second. spring: the most it gives, m3 a second.
# need, dry: boats and dry houses to win; back: a lost boat returns; dig, raise, pour: strokes (0: no limit).
# par: seconds for a star. route: the way the water is meant to go. plan: the test player's strokes: tool, passes, line.
LEVELS = [
    {"name": "First Water", "tip": "Dig through the lake's edge and let the water out.",
     "river": BEND, "bed": .95, "pool": (8.6, 14.4), "fires": [], "houses": [(13.4, 11.6), (15.4, 13.2), (3.0, 15.4), (4.0, 18.4), (14.2, 17.0)],
     "spring": 1.3, "need": 5, "dry": 0, "back": True, "dig": 0, "raise": 0, "pour": 0, "par": 75, "route": BEND, "plan": [(0, 10, DAM)]},
    {"name": "Hot Stone", "tip": "Lava burns paper boats. Water turns lava to stone.",
     "river": BEND, "bed": .95, "pool": (8.6, 14.4), "fires": [((15.6, 18.4), [(15.6, 18.4), (13.6, 18.0), (10.6, 18.3), (8.4, 18.8)], .014)],
     "houses": [(13.4, 11.6), (15.4, 13.2), (3.0, 15.4), (4.0, 18.4), (13.6, 14.4)],
     "spring": 1.3, "need": 5, "dry": 2, "back": True, "dig": 0, "raise": 0, "pour": 0, "par": 75, "route": BEND, "plan": [(0, 10, DAM)]},
    {"name": "The Old Bed", "tip": "The old bed leads to the village. Dig a new one.",
     "river": [(9.0, 9.4), (10.6, 11.6), (12.6, 14.6)], "bed": .8, "low": -.85, "fires": [((2.4, 20.0), [(2.4, 20.0), (4.4, 20.2), (7.6, 20.8)], .012)],
     "houses": [(12.6, 16.2), (14.4, 15.2), (11.2, 17.6), (14.2, 18.2), (3.2, 13.0)],
     "spring": 1.3, "need": 4, "dry": 5, "back": True, "dig": 400, "raise": 120, "pour": 120, "par": 110,
     "route": [(9.0, 9.4), (7.4, 12.0), (6.2, 14.6), (6.6, 17.6), (8.0, 20.4), (9.0, 24.0)],
     "plan": [(0, 10, [(8.6, 10.6), (7.4, 12.0), (6.2, 14.6), (6.6, 17.6), (8.0, 20.4), (8.6, 22.0)]), (1, 9, [(9.7, 11.6), (11.2, 11.2)]), (0, 10, DAM)]},
    {"name": "Two Fires", "tip": "Wall off both fires. Burnt boats stay lost. Save four.",
     "river": [(9.0, 9.4), (11.0, 12.0), (8.0, 15.4), (6.8, 18.0), (9.6, 20.6), (9.6, 24.0)], "bed": .8,
     "fires": [((15.8, 13.8), [(15.8, 13.8), (13.4, 13.6), (9.6, 13.8)], .09), ((2.4, 17.4), [(2.4, 17.4), (4.4, 18.0), (7.2, 18.6)], .09)],
     "houses": [(13.6, 17.2), (15.4, 19.4), (3.2, 13.4), (5.0, 11.8), (14.4, 10.6)],
     "spring": .9, "need": 4, "dry": 4, "back": False, "dig": 200, "raise": 130, "pour": 80, "par": 90,
     "route": [(9.0, 9.4), (11.0, 12.0), (8.0, 15.4), (6.8, 18.0), (9.6, 20.6), (9.6, 24.0)], "plan": [(1, 11, [(12.4, 12.7), (12.4, 14.7)]), (1, 11, [(5.0, 17.1), (5.0, 19.1)]), (0, 10, DAM)]},
    {"name": "The Second Lake", "tip": "Cut the ridge, and raise a bank against the lava.",
     "river": [(9.0, 9.4), (9.0, 11.0)], "bed": .5, "ridge": (15.6, 1.15, 1.5), "fires": [((15.4, 19.6), [(15.4, 19.6), (13.0, 19.8), (9.6, 20.4)], .02)],
     "houses": [(3.0, 11.4), (15.0, 11.2), (4.6, 12.8), (13.4, 12.8), (4.0, 19.4)],
     "spring": 1.0, "need": 4, "dry": 4, "back": False, "dig": 400, "raise": 90, "pour": 80, "par": 110,
     "route": [(9.0, 9.4), (9.0, 13.0), (9.0, 17.6), (8.2, 20.0), (8.8, 24.0)],
     "plan": [(1, 14, [(10.7, 19.2), (10.5, 21.2)]), (0, 13, [(9.0, 13.4), (9.0, 17.8)]), (0, 6, [(9.0, 10.4), (9.0, 13.4)]), (0, 6, [(8.8, 17.8), (7.8, 20.0), (8.2, 22.4)]), (0, 10, DAM)]},
    {"name": "The Mountain", "tip": "Find a way past two lava streams. Save four.",
     "river": [(9.0, 9.4), (9.0, 10.8)], "bed": .5, "ridge": (13.2, .8, 1.3),
     "fires": [((8.6, 17.2), [(8.6, 17.2), (6.4, 18.8), (4.6, 20.4)], .02), ((9.8, 17.6), [(9.8, 17.6), (11.8, 19.0), (13.8, 20.2)], .03)],
     "houses": [(2.8, 15.8), (4.6, 16.6), (2.4, 18.2), (15.6, 11.0), (2.8, 11.2)],
     "spring": 1.1, "need": 4, "dry": 4, "back": False, "dig": 460, "raise": 110, "pour": 60, "par": 130,
     "route": [(9.0, 9.4), (10.4, 11.6), (12.8, 14.0), (14.8, 17.0), (14.8, 20.0), (13.6, 24.0)],
     "plan": [(1, 12, [(11.2, 18.0), (12.6, 18.8), (12.9, 20.4)]), (0, 12, [(10.4, 11.6), (12.8, 14.0), (13.8, 15.4)]), (0, 8, [(9.2, 10.2), (10.4, 11.6)]), (0, 8, [(13.8, 15.4), (14.8, 17.0), (14.8, 20.0), (14.2, 22.4)]), (0, 10, DAM)]},
]
for v in LEVELS: v["runs"] = [f[1] for f in v["fires"]]

def seg(px, pz, a, b):
    dx, dz = b[0] - a[0], b[1] - a[1]
    t = max(0.0, min(1.0, ((px - a[0]) * dx + (pz - a[1]) * dz) / (dx * dx + dz * dz)))
    return math.hypot(px - a[0] - t * dx, pz - a[1] - t * dz)
def path(px, pz, line): return min(seg(px, pz, a, b) for a, b in zip(line, line[1:]))
def smooth(a, b, x):
    t = max(0.0, min(1.0, (x - a) / (b - a)))
    return t * t * (3 - 2 * t)
def bumps(x, z):
    return 0.10 * math.sin(x * .8 + 1.1) * math.cos(z * .62) + 0.05 * math.sin(x * 1.9 + z * 1.4) + .02 * math.sin(x * 4.7 - z * 3.9)
def hill(v, x, z):
    """The slope without its river, for things that stand on it."""
    h = 4.75 - 2.95 * smooth(9.0, 23.5, z) * .55 - 2.95 * .45 * max(0.0, min(1.0, (z - 9.0) / 14.0))
    side = abs(x - 9.0) / 9.0
    h += 0.75 * side * side * smooth(26.0, 20.0, z)          # the valley's sides
    h += 0.7 * smooth(3.0, 0.0, z)                            # the back ridge
    if "ridge" in v:
        z0, up, half = v["ridge"]
        h += up * math.exp(-(((z - z0 - .5 * math.sin(x * .5)) / half) ** 2))
    return h + bumps(x, z)
def height(v, x, z):
    h = hill(v, x, z)
    d = math.hypot((x - LAKE[0]) / 6.9, (z - LAKE[1]) / 3.7)
    h = h * smooth(.72, 1.08, d) + 3.35 * (1 - smooth(.72, 1.08, d))
    h -= v["bed"] * math.exp(-((path(x, z, v["river"]) / 1.05) ** 2)) * smooth(24.0, 21.0, z)
    if "pool" in v: h -= 0.45 * math.exp(-(((x - v["pool"][0]) / 1.9) ** 2 + ((z - v["pool"][1]) / 1.3) ** 2))
    for (cx, cz), run, _ in v["fires"]:
        c = math.hypot(x - cx, z - cz)
        h += 1.5 * math.exp(-((c / 1.55) ** 2)) - 1.25 * math.exp(-((c / .62) ** 2))
        h -= 0.42 * math.exp(-((path(x, z, run) / .55) ** 2)) * smooth(.3, 1.0, c)
        h -= 0.28 * math.exp(-(((x - run[-1][0]) / 1.5) ** 2 + ((z - run[-1][1]) / 1.1) ** 2))   # where the lava pools
    for hx, hz in v["houses"]:
        k = 1 - smooth(.7, 1.5, math.hypot(x - hx, z - hz)); h = h * (1 - k) + (hill(v, hx, hz) + (v.get("low", 0) if hx > 9 else 0) + .12) * k
    beach = smooth(22.0, 25.4, z + .5 * math.sin(x * .7))
    return max(0.05, h * (1 - beach) + (.25 + .1 * bumps(x, z)) * beach)

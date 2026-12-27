"""Draws the buttons' plates and pictures (white, tinted in play), writes the small sounds and
the license records of both."""
import json, math, os, random, struct, wave
from PIL import Image, ImageDraw
A = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../assets")
K = 6


def save(name, im, w, h):
    out = Image.new("RGBA", (w, h), (255, 255, 255, 0))
    out.putalpha(im.resize((w, h), Image.LANCZOS))
    out.save(f"{A}/ui/{name}.png")


def plate(name, w, h, r):
    im = Image.new("L", (w * K, h * K), 0)
    ImageDraw.Draw(im).rounded_rectangle((0, 0, w * K - 1, h * K - 1), r * K, fill=255)
    save(name, im, w, h)


def icon(name, draw):
    im = Image.new("L", (64 * K, 64 * K), 0)
    draw(ImageDraw.Draw(im))
    save(name, im, 64, 64)


def pts(*p):
    return [(x * K, y * K) for x, y in p]


def line(d, w, *p, fill=255):
    d.line(pts(*p), fill=fill, width=int(w * K), joint="curve")
    for x, y in p:
        d.ellipse([(x - w / 2) * K, (y - w / 2) * K, (x + w / 2) * K, (y + w / 2) * K], fill=fill)


def drop(d, cx=32, cy=38, r=19, tip=5, fill=255):
    side = [(cx + r * math.sin(a) * (1 if a < math.pi else 1), cy + r * math.cos(a)) for a in [i * math.pi / 60 for i in range(-42, 43)]]
    d.polygon(pts(*side, (cx, tip)), fill=fill)


def flame(d):
    d.polygon(pts((33, 3), (45, 19), (52, 36), (47, 52), (32, 61), (17, 52), (12, 37), (19, 25), (24, 31), (25, 16)), fill=255)
    d.polygon(pts((33, 33), (41, 45), (38, 54), (32, 57), (25, 53), (24, 44)), fill=0)


def flake(d):
    for i in range(6):
        a = i * math.pi / 3
        at = lambda r, o=0: (32 + r * math.sin(a + o), 32 - r * math.cos(a + o))
        line(d, 4.5, (32, 32), at(28))
        line(d, 4, at(17), at(25, .38))
        line(d, 4, at(17), at(25, -.38))


def stir(d):
    line(d, 6, *[(32 + (4 + 23 * t) * math.cos(t * 10.5), 32 + (4 + 23 * t) * math.sin(t * 10.5)) for t in [i / 80 for i in range(81)]])


def wall(d):
    for x0, y0, x1, y1 in ((5, 9, 36, 23), (40, 9, 59, 23), (5, 26, 22, 40), (26, 26, 59, 40), (5, 43, 36, 57), (40, 43, 59, 57)):
        d.rounded_rectangle([x0 * K, y0 * K, x1 * K, y1 * K], 3 * K, fill=255)


def burner(d):
    d.rounded_rectangle([5 * K, 45 * K, 59 * K, 58 * K], 4 * K, fill=255)
    for x in (16, 32, 48):
        line(d, 5, *[(x + 4 * math.sin(t * 6.3), 38 - t * 30) for t in [i / 20 for i in range(21)]])


def chiller(d):
    d.rounded_rectangle([5 * K, 6 * K, 59 * K, 19 * K], 4 * K, fill=255)
    for x, h in ((13, 34), (26, 52), (39, 42), (51, 30)):
        d.polygon(pts((x - 6, 18), (x + 6, 18), (x, h + 6)), fill=255)


def tap(d):
    line(d, 9, (8, 26), (36, 26))
    line(d, 9, (36, 26), (46, 29), (47, 38))
    line(d, 6, (24, 24), (24, 10))
    line(d, 6, (14, 9), (34, 9))
    drop(d, 47, 54, 6, 43)


def drain(d):
    line(d, 6, (6, 14), (22, 34), (22, 40))
    line(d, 6, (58, 14), (42, 34), (42, 40))
    line(d, 6, (32, 12), (32, 52))
    d.polygon(pts((20, 47), (44, 47), (32, 62)), fill=255)


def erase(d):
    line(d, 9, (14, 14), (50, 50))
    line(d, 9, (50, 14), (14, 50))


def brick(d):
    d.rounded_rectangle([10 * K, 10 * K, 54 * K, 54 * K], 7 * K, fill=255)
    line(d, 4, (18, 18), (34, 18), fill=120)
    line(d, 4, (18, 18), (18, 30), fill=120)


def grains(d):
    for x, y, r in ((32, 16, 5), (22, 29, 5), (41, 28, 6), (12, 43, 5), (30, 42, 6), (49, 43, 5), (7, 56, 4), (20, 56, 5), (38, 56, 5), (55, 56, 4)):
        d.ellipse([(x - r) * K, (y - r) * K, (x + r) * K, (y + r) * K], fill=255)


def swap(d):
    line(d, 6, (10, 22), (50, 22))
    line(d, 6, (40, 11), (52, 22), (40, 33))
    line(d, 6, (54, 44), (14, 44))
    line(d, 6, (24, 33), (12, 44), (24, 55))


def gauge(d):
    line(d, 18, (32, 14), (32, 46))
    d.ellipse([17 * K, 33 * K, 47 * K, 63 * K], fill=255)
    line(d, 8, (32, 15), (32, 46), fill=0)
    line(d, 5, (32, 30), (32, 48))
    d.ellipse([25 * K, 41 * K, 39 * K, 55 * K], fill=255)


def ring(d):
    d.ellipse([8 * K, 8 * K, 56 * K, 56 * K], fill=255)
    d.ellipse([14 * K, 14 * K, 50 * K, 50 * K], fill=0)
    d.ellipse([26 * K, 26 * K, 38 * K, 38 * K], fill=255)


def pause(d):
    line(d, 11, (21, 14), (21, 50))
    line(d, 11, (43, 14), (43, 50))


def cloud(d):
    for x, y, r in ((20, 38, 13), (33, 28, 16), (46, 38, 12)):
        d.ellipse([(x - r) * K, (y - r) * K, (x + r) * K, (y + r) * K], fill=255)
    d.rounded_rectangle([20 * K, 34 * K, 46 * K, 51 * K], 6 * K, fill=255)


def metal(d):
    d.rounded_rectangle([5 * K, 14 * K, 59 * K, 50 * K], 5 * K, fill=255)
    for x in (14, 50):
        for y in (23, 41):
            d.ellipse([(x - 3.5) * K, (y - 3.5) * K, (x + 3.5) * K, (y + 3.5) * K], fill=0)


def fuse(d):
    line(d, 6, *[(8 + 32 * t, 52 - 22 * t + 8 * math.sin(t * 9)) for t in [i / 30 for i in range(31)]])
    for i in range(7):
        a = i * math.pi / 3.5
        line(d, 3.5, (46 + 6 * math.cos(a), 20 + 6 * math.sin(a)), (46 + 14 * math.cos(a), 20 + 14 * math.sin(a)))


def blocks(d):
    for x0, y0 in ((8, 35), (34, 35), (21, 9)):
        d.rounded_rectangle([x0 * K, y0 * K, (x0 + 22) * K, (y0 + 22) * K], 4 * K, fill=255)


def fan(way):
    # Three arrows of air, turned: up, right, down, left.
    def draw(d):
        def at(x, y):
            x, y = x - 32, y - 32
            for _ in range(way):
                x, y = -y, x
            return x + 32, y + 32
        d.rounded_rectangle([min(at(8, 50)[0], at(56, 60)[0]) * K, min(at(8, 50)[1], at(56, 60)[1]) * K,
                             max(at(8, 50)[0], at(56, 60)[0]) * K, max(at(8, 50)[1], at(56, 60)[1]) * K], 4 * K, fill=255)
        for x, y in ((15, 18), (32, 6), (49, 18)):
            line(d, 5, at(x, 42), at(x, y))
            line(d, 5, at(x - 6, y + 7), at(x, y), at(x + 6, y + 7))
    return draw


plate("chip", 120, 88, 18)
plate("row", 380, 66, 18)
plate("panel", 440, 628, 30)
icon("drop", drop)
for f in (flame, flake, stir, wall, burner, chiller, tap, drain, erase, brick, grains, swap, gauge, ring, pause, cloud, metal, fuse, blocks):
    icon(f.__name__, f)
for way in range(4):
    icon(f"fan{way}", fan(way))

R = 32000
rnd = random.Random(4)


def wav(name, n, f):
    s = [f(i / R) for i in range(int(n * R))]
    top = max(map(abs, s))
    with wave.open(f"{A}/sfx/{name}.wav", "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(R)
        w.writeframes(b"".join(struct.pack("<h", int(v / top * 24000)) for v in s))


lo = [0.0, 0.0]
bubbles = [(rnd.uniform(.02, .42), rnd.uniform(420, 1100)) for _ in range(9)]


def noise(a, b):
    lo[0] += (rnd.uniform(-1, 1) - lo[0]) * a
    lo[1] += (lo[0] - lo[1]) * b
    return lo[0] - lo[1]


wav("pour", .56, lambda t: (noise(.2, .03) * .5 + sum(.3 * math.sin(2 * math.pi * f * (t - a) * (1 + 2 * (t - a))) * math.exp(-(t - a) * 45) for a, f in bubbles if t > a)) * min(1, t * 9, (.56 - t) * 9))
wav("sizzle", .7, lambda t: noise(.8, .4) * min(1, t * 30) * math.exp(-t * 5))
wav("fire", .7, lambda t: (noise(.06, .01) + (rnd.uniform(-1, 1) * .8 if rnd.random() < .004 else 0)) * min(1, t * 8, (.7 - t) * 6))
wav("boom", 1.5, lambda t: math.sin(2 * math.pi * (38 + 60 * math.exp(-t * 9)) * t) * math.exp(-t * 4) + noise(.09, .004) * 2.4 * math.exp(-t * 3.4) * min(1, t * 300))
wav("tick", .06, lambda t: math.sin(2 * math.pi * 880 * t) * math.exp(-t * 80) * min(1, t * 900))

for folder, name in (("ui", "Fluid Lab buttons"), ("sfx", "Fluid Lab sounds")):
    files = sorted(f for f in os.listdir(f"{A}/{folder}") if f != "asset.json")
    with open(f"{A}/{folder}/asset.json", "w") as out:
        json.dump({"files": [{"path": f} for f in files], "format": "marionette.pool_asset/1", "license": "CC0-1.0", "name": name,
                   "source": {"author": "Marionette Contributors", "origin": "made", "tool": "tools/art.py"}}, out, indent=2)

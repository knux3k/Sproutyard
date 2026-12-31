"""Draws the buttons' plates and pictures (white, tinted in play), writes the small sounds and
the license records of both."""
import json, math, os, random, struct, wave
from PIL import Image, ImageChops, ImageDraw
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


def frame(name, w, h, r, t):
    im = Image.new("L", (w * K, h * K), 0)
    d = ImageDraw.Draw(im)
    d.rounded_rectangle((0, 0, w * K - 1, h * K - 1), r * K, fill=255)
    d.rounded_rectangle((t * K, t * K, (w - t) * K - 1, (h - t) * K - 1), (r - t) * K, fill=0)
    save(name, im, w, h)


def sample(name, w, h, form):
    """What a button pours, lying in the lower part of its plate: grey, tinted in play. It is
    drawn at the size it is shown, so the rounded corners fit."""
    k, r = 4, random.Random(w * 7 + h)
    top = max(33, h * 0.46)
    shade, mask = Image.new("L", (w * k, h * k), 200), Image.new("L", (w * k, h * k), 0)
    d, m = ImageDraw.Draw(shade), ImageDraw.Draw(mask)

    def ell(on, x, y, a, b, fill):
        on.ellipse([(x - a) * k, (y - b) * k, (x + a) * k, (y + b) * k], fill=fill)
    if form == "liquid":
        line_ = [(x, top + 3 * math.sin(x * 6.283 / w * 1.5 + 0.6)) for x in range(-2, w + 3, 2)]
        m.polygon([(x * k, y * k) for x, y in line_ + [(w + 2, h), (-2, h)]], fill=255)
        d.line([(x * k, (y + 1.5) * k) for x, y in line_], fill=255, width=4 * k)
        for x, y, a in ((0.72, 0.5, 2.6), (0.8, 0.72, 1.8), (0.24, 0.62, 2.2)):
            ell(d, w * x, top + (h - top) * y, a, a, 238)
    elif form == "powder":
        heap = lambda x: top + 3 + (h - top) * 0.55 * abs(x / w - 0.5) ** 1.5 * 2.2
        m.polygon([(x * k, heap(x) * k) for x in range(-2, w + 3, 2)] + [(w * k, h * k), (0, h * k)], fill=255)
        d.rectangle([0, 0, w * k, h * k], fill=176)
        for _ in range(int(w * h / 7)):
            x, y = r.uniform(0, w), r.uniform(top, h)
            if y > heap(x) - 1.2:
                a = r.uniform(1.1, 1.9)
                ell(m, x, y, a, a, 255)
                ell(d, x, y, a, a, r.choice((120, 150, 205, 235, 255)))
    elif form == "brick":
        n, g = max(3, round(w / 38)), 3
        bw = (w - g * (n + 1)) / n
        rows = 1 if h - top < 45 else 2
        bh = (h - top - g * rows) / rows
        for j in range(rows):
            for i in range(n):
                x, y = g + i * (bw + g), top + j * (bh + g)
                d.rectangle([x * k, y * k, (x + bw) * k, (y + bh) * k], fill=r.choice((178, 194, 210)))
                d.rectangle([x * k, y * k, (x + bw) * k, (y + 2.5) * k], fill=250)
                m.rounded_rectangle([x * k, y * k, (x + bw) * k, (y + bh) * k], 2.5 * k, fill=255)
    elif form == "gas":
        # Two banks of cloud, the near one lighter.
        for deep, fill in ((0.0, 178), (0.42, 235)):
            x = -6.0
            while x < w + 12:
                a = r.uniform(9, 21)
                y = top + (h - top) * deep + 21 - a * r.uniform(0.1, 0.5)
                for on, tone in ((m, 255), (d, fill)):
                    ell(on, x, y, a, a, tone)
                    on.rectangle([(x - a) * k, y * k, (x + a) * k, h * k], fill=tone)
                x += a * 1.5
    elif form == "flame":
        n = round(w / 25)
        for tall, fill in ((1.0, 150), (0.66, 205), (0.36, 255)):
            for i in range(n):
                x, half = w * (i + 0.5) / n, w / n * (0.4 + 0.2 * tall)
                y = (h - top + 4) * tall * (0.78 + 0.22 * ((i * 7) % 5) / 4)
                lean = 5 * math.sin(i * 2.1)
                rim = [(t / 14, (1 - t / 14) ** 0.75 * (1 + 0.35 * math.sin(t / 14 * 3.14))) for t in range(15)]
                q = [(x - half * b + lean * a * a, h - y * a) for a, b in rim] + [(x + half * b + lean * a * a, h - y * a) for a, b in reversed(rim)]
                d.polygon([(u * k, v * k) for u, v in q], fill=fill)
                if tall == 1.0:
                    m.polygon([(u * k, v * k) for u, v in q], fill=255)
    clip = Image.new("L", (w * k, h * k), 0)
    ImageDraw.Draw(clip).rounded_rectangle((0, 0, w * k - 1, h * k - 1), 12 * k, fill=255)
    mask = ImageChops.multiply(mask, clip)
    # Twice the size it has on a screen of the design's own height, for sharp phones.
    g = shade.resize((w * 2, h * 2), Image.LANCZOS)
    out = Image.merge("RGBA", (g, g, g, mask.resize((w * 2, h * 2), Image.LANCZOS)))
    out.quantize(64).convert("RGBA").save(f"{A}/ui/{name}.png", optimize=True)


def play(d):
    d.polygon(pts((19, 11), (53, 32), (19, 53)), fill=255)


def down(d):
    line(d, 7, (16, 25), (32, 41), (48, 25))


# The sizes a tile can have: see TRAY in lab.ts. What lies in it depends on the tab.
for w, h, forms in ((117, 62, "liquid"), (112, 86, "liquid"), (117, 97, "powder"), (172, 86, "powder"), (201, 62, "powder brick"), (112, 148, "powder brick"),
                    (201, 97, ""), (172, 148, ""), (306, 97, "gas flame"), (352, 109, "gas flame"), (84, 74, ""), (82, 74, "")):
    plate(f"plate-{w}x{h}", w, h, 12)
    frame(f"frame-{w}x{h}", w, h, 12, 3)
    for form in forms.split():
        sample(f"{form}-{w}x{h}", w, h, form)
plate("bar-250", 250, 56, 12)
plate("bar-90", 90, 56, 12)
plate("bar-60", 60, 56, 12)
plate("tab-128", 128, 64, 12)
plate("tab-74", 74, 56, 12)
plate("card", 200, 190, 12)
frame("card-frame", 200, 190, 12, 4)
for f in (flame, flake, stir, wall, burner, chiller, tap, drain, erase, swap, gauge, ring, pause, metal, fuse, play, down):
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

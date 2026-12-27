"""Draws the screen's plates (white, tinted in play) and writes the small sounds."""
import math, os, random, struct, wave
from PIL import Image, ImageDraw
A = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../assets")
def plate(name, w, h, r, k=4):
    im = Image.new("L", (w * k, h * k), 0); ImageDraw.Draw(im).rounded_rectangle((0, 0, w * k - 1, h * k - 1), r * k, fill=255)
    out = Image.new("RGBA", (w, h), (255, 255, 255, 0)); out.putalpha(im.resize((w, h), Image.LANCZOS)); out.save(f"{A}/ui/{name}.png")
plate("button", 296, 148, 34); plate("panel", 1000, 620, 44); plate("bar", 920, 36, 18); plate("dot", 64, 64, 32)
R = 32000
def wav(name, n, f):
    s = [f(i / R) for i in range(int(n * R))]; top = max(map(abs, s)); 
    with wave.open(f"{A}/sfx/{name}.wav", "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(R); w.writeframes(b"".join(struct.pack("<h", int(v / top * 24000)) for v in s))
bar = lambda t, f, d: (math.sin(2 * math.pi * f * t) + .35 * math.sin(2 * math.pi * f * 3.93 * t) * math.exp(-t * 18)) * math.exp(-t * d) * min(1, t * 400) if t > 0 else 0
wav("home", 1.6, lambda t: sum(bar(t - i * .13, f, 3.2) for i, f in enumerate((392, 523.3, 659.3))))
wav("won", 3.0, lambda t: sum(bar(t - i * .14, f, 2.0) for i, f in enumerate((261.6, 392, 523.3, 659.3, 784, 1046.5))))
rnd = random.Random(1); lp = [0.0]
def dig(t):
    lp[0] += (rnd.uniform(-1, 1) - lp[0]) * .22; return lp[0] * math.exp(-t * 22) * min(1, t * 150) + .5 * math.sin(2 * math.pi * 90 * t) * math.exp(-t * 30)
wav("dig", .22, dig)
h = [0.0]
def hiss(t):
    v = rnd.uniform(-1, 1); h[0] += (v - h[0]) * .35; return (v - h[0]) * math.exp(-t * 5) * min(1, t * 60)
wav("steam", .9, hiss)

# Two loops, whole turns only, so that they join without a click: running water, and a slow tune.
import subprocess
def loop(name, seconds, samples, q):
    top = max(map(abs, samples)); path = f"{A}/sfx/{name}"
    with wave.open(path + ".wav", "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(R); w.writeframes(b"".join(struct.pack("<h", int(v / top * 22000)) for v in samples))
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", path + ".wav", "-c:a", "libvorbis", "-q:a", str(q), "-fflags", "+bitexact", "-flags", "+bitexact", path + ".ogg"], check=True)
    os.remove(path + ".wav")
def ring(seconds, notes):
    n = int(seconds * R); out = [0.0] * n
    for at, f, gain, fade in notes:
        first = int(at * R)
        for i in range(int(min(seconds, 5 / fade) * R)):
            t = i / R; out[(first + i) % n] += gain * (math.sin(2 * math.pi * f * t) + .2 * math.sin(2 * math.pi * f * 3.0 * t) * math.exp(-t * 9)) * math.exp(-t * fade) * min(1, t * 250)
    return out
# Water: hundreds of short bubbles, each a falling sine, over filtered noise.
n = 6 * R; low = high = 0.0; hiss = [0.0] * n
for i in range(-R, n):
    v = rnd.uniform(-1, 1); low += (v - low) * .12; high += (low - high) * .02; hiss[i % n] = (low - high) if i >= 0 else 0
for i in range(R // 2): k = i / (R // 2); hiss[i] = hiss[i] * k + hiss[n - 1 - i] * (1 - k)
drops = ring(6, [(rnd.uniform(0, 6), rnd.uniform(420, 1500), rnd.uniform(.02, .1), rnd.uniform(28, 60)) for _ in range(330)])
loop("stream", 6, [a * .5 + b for a, b in zip(hiss, drops)], 1)
C = {"c": 261.63, "d": 293.66, "e": 329.63, "g": 392.0, "a": 440.0, "C": 523.25, "D": 587.33, "E": 659.26}
line = "e...g.C.D.C.g...a.g.e.d.g.......c.e.g.a.C...D.C.a.g.e...d.g.c..."
loop("tune", 24, ring(24, [(i * .375, C[ch], .5, 1.5) for i, ch in enumerate(line) if ch != "."] + [(i * 6, f / 2, .45, .7) for i, f in enumerate((261.63, 220.0, 174.61, 196.0))]), 1)
# A pour, half a second that overlaps the next one: soft noise and a few bubbles.
q = [0.0, 0.0]; bub = [(rnd.uniform(.02, .5), rnd.uniform(500, 1300)) for _ in range(11)]
def pour(t):
    v = rnd.uniform(-1, 1); q[0] += (v - q[0]) * .2; q[1] += (q[0] - q[1]) * .03
    s = (q[0] - q[1]) * .5 + sum(.3 * math.sin(2 * math.pi * f * (t - a) * (1 + 2 * (t - a))) * math.exp(-(t - a) * 45) for a, f in bub if t > a)
    return s * min(1, t * 9, (.62 - t) * 9)
wav("pour", .62, pour)

"""Cuts the pictures of the tank menu from screenshots: tanks.py <folder with th1.png .. th12.png>,
each 1280 by 720, taken with `observe_screenshot` a few seconds after its tank was opened."""
import os, sys
from PIL import Image, ImageDraw
A = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../assets/ui")
for i in range(12):
    im = Image.open(f"{sys.argv[1]}/th{i + 1}.png").convert("RGB").crop((414, 84, 1238, 702)).resize((400, 300), Image.LANCZOS)
    im = im.quantize(96, dither=Image.Dither.NONE).convert("RGBA")
    # Round at the top, where it lies in the corners of its card.
    mask = Image.new("L", (1600, 1300), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, 1599, 1299), 96, fill=255)
    im.putalpha(mask.crop((0, 0, 1600, 1200)).resize((400, 300), Image.LANCZOS))
    im.save(f"{A}/tank-{i}.png", optimize=True)

#!/usr/bin/env python3
"""Makes the sample mod's keeper sprite (SHP-7, decision 0619):
examples/modded-lantern/mods/night-garden/assets/generated/keeper.png.

It replaces the Lantern Keeper variant's player sprite of the same name, so it is drawn on the
same 256 x 256 canvas with the figure inside the region the scene crops (x 69, y 68, 106 by
122): a hooded keeper in green with a pale face and a small lantern, from the shapes below and
nothing else (CC0).
Run: python3 tools/make_night_keeper_png.py
"""
from PIL import Image, ImageDraw

OUT = "examples/modded-lantern/mods/night-garden/assets/generated/keeper.png"
ROBE = (46, 140, 84, 255)
ROBE_DARK = (30, 96, 58, 255)
FACE = (236, 220, 196, 255)
EYE = (24, 28, 36, 255)
LAMP = (255, 214, 92, 255)

img = Image.new("RGBA", (256, 256), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
# Robe: a wide triangle from the shoulders to the hem, with a darker fold down the middle.
d.polygon([(122, 104), (78, 186), (166, 186)], fill=ROBE)
d.polygon([(122, 112), (112, 186), (132, 186)], fill=ROBE_DARK)
# Hood and face.
d.ellipse((96, 70, 148, 122), fill=ROBE)
d.ellipse((106, 82, 138, 114), fill=FACE)
d.ellipse((113, 94, 119, 100), fill=EYE)
d.ellipse((125, 94, 131, 100), fill=EYE)
# A lantern held out to one side.
d.line((150, 140, 160, 152), fill=ROBE_DARK, width=4)
d.rectangle((154, 152, 170, 172), fill=LAMP)
img.save(OUT, optimize=False)
print(OUT)

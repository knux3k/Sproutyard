#!/usr/bin/env python3
"""Prints the engine's start card (decision 0940) as an SVG for web/index.html.

The same shapes, letters and colours as crates/engine-assets/src/card_image.rs, in its units:
pixels of a card 720 tall, from the centre. Needs fonttools."""
from pathlib import Path

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

FONT = Path(__file__).resolve().parents[3] / "crates/engine-assets/fonts/sans.otf"


def line(font, text, size, y, color):
    glyphs, names, k = font.getGlyphSet(), font.getBestCmap(), size / font["head"].unitsPerEm
    x = -sum(glyphs[names[ord(c)]].width for c in text) * k / 2
    pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.1f}".rstrip("0").rstrip("."))
    for c in text:
        glyph = glyphs[names[ord(c)]]
        glyph.draw(TransformPen(pen, (k, 0, 0, -k, x, y)))
        x += glyph.width * k
    return f'<path fill="{color}" d="{pen.getCommands()}"/>'


def bar(x, y, w, h, turn, color):
    s, base = 1.6, -25
    x, y, w, h = x * s, base + y * s, w * s, h * s
    around = f' transform="rotate({-turn} {x:g} {y:g})"' if turn else ""
    return f'<rect x="{x - w / 2:g}" y="{y - h / 2:g}" width="{w:g}" height="{h:g}" fill="{color}"{around}/>'


font = TTFont(FONT)
print('<svg viewBox="-190 -140 380 290" role="img" aria-label="Made with Sproutyard">' + "".join([
    bar(0, -23, 6, 46, 0, "#5fbf6a"), bar(0, 2, 44, 4, 0, "#5fbf6a"),
    bar(-13, -50, 26, 12, -28, "#8ee08f"), bar(13, -58, 26, 12, 28, "#8ee08f"),
    line(font, "Made with", 28, 47, "#8a948e"), line(font, "Sproutyard", 72, 125, "#f2f5f0"),
]) + "</svg>")

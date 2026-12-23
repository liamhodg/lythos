#!/usr/bin/env python3
"""Draws the banner at the top of the README (docs/banner.png). Needs Pillow.

    python3 tools/make_banner.py"""
import pathlib
from PIL import Image, ImageDraw, ImageFont

ROOT = pathlib.Path(__file__).resolve().parent.parent
W, H = 1800, 520
top, bottom = (36, 24, 22), (20, 15, 15)
img = Image.new("RGB", (W, H))
draw = ImageDraw.Draw(img)
for y in range(H):
    draw.line([(0, y), (W, y)], fill=tuple(round(a + (b - a) * y / H) for a, b in zip(top, bottom)))

icon = Image.open(ROOT / "assets/icon/lythos-1024.png").convert("RGBA").resize((430, 430), Image.LANCZOS)
img.paste(icon, (120, 45), icon)

def font(name, size):
    return ImageFont.truetype(str(ROOT / "crates/chrome/fonts" / name), size)

draw.text((620, 150), "Lythos", font=font("Inter-Bold.ttf", 190), fill=(252, 248, 236))
img.save(ROOT / "docs/banner.png", optimize=True)

#!/usr/bin/env python3
"""Draws the Lythos icons: the app's (assets/icon/lythos-1024.png, lythos.icns) and the one
`.lys` files show in Finder (lythos-doc.icns).

    python3 tools/make_icon.py

A stack of slides on the deck's red, with an L on the front slide. Everything is drawn here."""
import colorsys, math, pathlib, shutil, subprocess
import numpy as np
from PIL import Image, ImageDraw, ImageFilter

OUT = pathlib.Path(__file__).resolve().parent.parent / "assets" / "icon"
SS = 3
W = 1024 * SS
ART = 824 * SS


def squircle_mask(size, art, n=5.0):
    yy, xx = np.mgrid[0:size, 0:size].astype(np.float64)
    c = size / 2
    x, y = np.abs(xx - c) / (art / 2), np.abs(yy - c) / (art / 2)
    d = (x ** n + y ** n) ** (1 / n)
    return Image.fromarray((np.clip((1 - d) * art / 2 / SS * 0.9 + 0.5, 0, 1) * 255).astype(np.uint8))


def vgrad(size, top, bottom):
    t = np.linspace(0, 1, size)[:, None, None]
    top, bottom = np.array(top, float), np.array(bottom, float)
    return np.broadcast_to(top + (bottom - top) * t, (size, size, 3))


def rrect(w, h, r, fill):
    im = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    ImageDraw.Draw(im).rounded_rectangle([0, 0, w - 1, h - 1], r, fill=fill)
    return im


def shadow_of(layer, blur, dy, alpha):
    a = layer.getchannel("A").filter(ImageFilter.GaussianBlur(blur))
    sh = Image.new("RGBA", layer.size, (30, 8, 4, 0))
    sh.putalpha(a.point(lambda v: int(v * alpha)))
    out = Image.new("RGBA", layer.size, (0, 0, 0, 0))
    out.alpha_composite(sh, (0, dy))
    return out


# --- the ground: the deck's red
bg = vgrad(W, (0xD2, 0x4A, 0x2E), (0x8A, 0x1D, 0x0E))
yy, xx = np.mgrid[0:W, 0:W].astype(np.float64)
glow = np.exp(-(((xx - W / 2) / (ART * 0.5)) ** 2 + ((yy - W * 0.36) / (ART * 0.34)) ** 2))
bg = bg + glow[..., None] * np.array([0xFF, 0x9A, 0x6A]) * 0.20
art = Image.fromarray(np.clip(bg, 0, 255).astype(np.uint8), "RGB").convert("RGBA")

CW, CH = int(ART * 0.70), int(ART * 0.394)
R = int(ART * 0.034)
cx, cy = W // 2, int(W * 0.525)


def place(card, angle, dx, dy):
    m = 70 * SS
    padded = Image.new("RGBA", (card.width + 2 * m, card.height + 2 * m), (0, 0, 0, 0))
    padded.alpha_composite(card, (m, m))
    rot = padded.rotate(angle, resample=Image.BICUBIC, expand=True)
    sh = shadow_of(rot, 22 * SS, int(12 * SS), 0.40)
    pos = (cx + dx - rot.width // 2, cy + dy - rot.height // 2)
    layer = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    layer.alpha_composite(sh, pos)
    layer.alpha_composite(rot, pos)
    art.alpha_composite(layer)


# the slides behind: the deck
place(rrect(CW, CH, R, (0xF1, 0xDC, 0xC0, 255)), 6.0, int(ART * 0.06), -int(ART * 0.098))
place(rrect(CW, CH, R, (0xF7, 0xE8, 0xD0, 255)), -3.5, -int(ART * 0.035), -int(ART * 0.05))

# the front slide
card = rrect(CW, CH, R, (0xFD, 0xF8, 0xEC, 255))
d = ImageDraw.Draw(card)
pad = int(CW * 0.065)
# a big L, in Inter Bold, on the left of the slide
from PIL import ImageFont
font_path = pathlib.Path(__file__).resolve().parent.parent / "crates" / "chrome" / "fonts" / "Inter-Bold.ttf"
size = int(CH * 0.98)
font = ImageFont.truetype(str(font_path), size)
bbox = d.textbbox((0, 0), "L", font=font)
lw, lh = bbox[2] - bbox[0], bbox[3] - bbox[1]
lx = int(CW * 0.075) - bbox[0]
ly0 = (CH - lh) // 2 - bbox[1]
d.text((lx, ly0), "L", font=font, fill=(0xA3, 0x26, 0x10, 255))
# beside it: a tag, two title bars, two lines of text
x0 = int(CW * 0.075) + lw + int(CW * 0.075)
tag_w, tag_h = int(CW * 0.15), int(CH * 0.095)
top = (CH - lh) // 2
d.rounded_rectangle([x0, top, x0 + tag_w, top + tag_h], int(tag_h * 0.22), fill=(0x8E, 0x1F, 0x0E, 255))
bh = int(CH * 0.105)
ty = top + tag_h + int(CH * 0.07)
right = CW - int(CW * 0.075)
d.rounded_rectangle([x0, ty, right, ty + bh], bh // 2, fill=(0x2A, 0x22, 0x1E, 255))
d.rounded_rectangle([x0, ty + int(bh * 1.55), x0 + int((right - x0) * 0.66), ty + int(bh * 2.55)], bh // 2, fill=(0x2A, 0x22, 0x1E, 255))
ly = ty + int(bh * 3.6)
for frac in (0.9, 0.62):
    d.rounded_rectangle([x0, ly, x0 + int((right - x0) * frac), ly + int(bh * 0.42)], int(bh * 0.21), fill=(0xA4, 0x99, 0x8A, 255))
    ly += int(bh * 0.95)
# the front slide, with a little tilt toward us
place(card, 0.0, 0, int(ART * 0.045))

# --- squircle, sheen, and the 1024 canvas with its drop shadow
mask = squircle_mask(W, ART)
sheen = np.clip(1 - (yy - (W / 2 - ART / 2)) / (ART * 0.4), 0, 1) ** 2.2
arr = np.asarray(art).astype(np.float64)
arr[..., :3] = np.clip(arr[..., :3] + sheen[..., None] * 22, 0, 255)
art = Image.fromarray(arr.astype(np.uint8), "RGBA")
art.putalpha(mask)
icon = art.resize((1024, 1024), Image.LANCZOS)
sha = icon.getchannel("A").filter(ImageFilter.GaussianBlur(14)).point(lambda v: int(v * 0.42))
shadow = Image.new("RGBA", (1024, 1024), (0, 0, 0, 255))
shadow.putalpha(sha)
canvas = Image.new("RGBA", (1024, 1024), (0, 0, 0, 0))
canvas.alpha_composite(shadow, (0, 10))
canvas.alpha_composite(icon)
OUT.mkdir(parents=True, exist_ok=True)
canvas.save(OUT / "lythos-1024.png")
canvas.resize((512, 512), Image.LANCZOS).save(OUT / "lythos-512.png")

iconset = OUT / "lythos.iconset"
if iconset.exists():
    shutil.rmtree(iconset)
iconset.mkdir()
for s in (16, 32, 128, 256, 512):
    canvas.resize((s, s), Image.LANCZOS).save(iconset / f"icon_{s}x{s}.png")
    canvas.resize((s * 2, s * 2), Image.LANCZOS).save(iconset / f"icon_{s}x{s}@2x.png")
subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(OUT / "lythos.icns")], check=True)
shutil.rmtree(iconset)
print("wrote", OUT / "lythos-1024.png", "and", OUT / "lythos.icns")


# --- the document icon: a white page with a turned corner and a stack of three layers, an L on top
def page(small):
    """The page at 1024. `small` is for 16 and 32 points: a heavier L, so it survives."""
    k = SS

    def pts(*p):
        return [(x * k, y * k) for x, y in p]

    x0, y0, x1, y1, fold, r = 192, 64, 832, 960, 176, 40
    mask = Image.new("L", (W, W), 0)
    md = ImageDraw.Draw(mask)
    md.rounded_rectangle([x0 * k, y0 * k, x1 * k, y1 * k], r * k, fill=255)
    md.polygon(pts((x1 - fold, y0 - 2), (x1 + 2, y0 - 2), (x1 + 2, y0 + fold)), fill=0)
    paper = Image.fromarray(vgrad(W, (0xFF, 0xFF, 0xFF), (0xF2, 0xEE, 0xE9)).astype(np.uint8), "RGB").convert("RGBA")

    cx, hw, hh = 512, 276, 158
    for cy, col in ((690, (232, 183, 160, 255)), (556, (214, 104, 74, 255)), (422, (165, 38, 18, 255))):
        layer = Image.new("RGBA", (W, W), (0, 0, 0, 0))
        ImageDraw.Draw(layer).polygon(pts((cx, cy - hh), (cx + hw, cy), (cx, cy + hh), (cx - hw, cy)), fill=col)
        paper.alpha_composite(shadow_of(layer, 12 * k, 16 * k, 0.24))
        paper.alpha_composite(layer)
    # the L lies flat on the top layer: u runs down to the right, v down to the left
    grow = 1.12 if small else 1.0
    thick = 0.34 if small else 0.27
    left, right, top, bottom = -0.34 * grow, 0.42 * grow, -0.56 * grow, 0.50 * grow
    outline = ((left, top), (left + thick, top), (left + thick, bottom - thick), (right, bottom - thick), (right, bottom), (left, bottom))
    ImageDraw.Draw(paper).polygon(pts(*[(cx + (u - v) * hw / 2, 422 + (u + v) * hh / 2) for u, v in outline]), fill=(0xFD, 0xF8, 0xEC, 255))

    paper.putalpha(mask)
    out = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    out.alpha_composite(shadow_of(paper, 18 * k, 12 * k, 0.32))
    out.alpha_composite(paper)
    # a hairline, so the page keeps its edge on a white window
    edge = Image.new("RGBA", (W, W), (0x5A, 0x3C, 0x2D, 0))
    inner = mask.filter(ImageFilter.MinFilter(2 * k + 1))
    edge.putalpha(Image.fromarray((np.clip(np.asarray(mask, float) - np.asarray(inner, float), 0, 255) * 0.3).astype(np.uint8)))
    out.alpha_composite(edge)
    # the turned corner
    flap = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    ImageDraw.Draw(flap).polygon(pts((x1 - fold, y0), (x1, y0 + fold), (x1 - fold + 28, y0 + fold), (x1 - fold, y0 + fold - 28)), fill=(222, 214, 206, 255))
    under = shadow_of(flap, 14 * k, 8 * k, 0.35)
    under.putalpha(Image.fromarray(np.minimum(np.asarray(under.getchannel("A")), np.asarray(mask))))
    out.alpha_composite(under)
    out.alpha_composite(flap)
    return out.resize((1024, 1024), Image.LANCZOS)


big, little = page(False), page(True)
big.save(OUT / "lythos-doc-1024.png")
iconset = OUT / "lythos-doc.iconset"
if iconset.exists():
    shutil.rmtree(iconset)
iconset.mkdir()
for s in (16, 32, 128, 256, 512):
    for px, name in ((s, f"icon_{s}x{s}.png"), (s * 2, f"icon_{s}x{s}@2x.png")):
        (little if s <= 32 else big).resize((px, px), Image.LANCZOS).save(iconset / name)
subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(OUT / "lythos-doc.icns")], check=True)
shutil.rmtree(iconset)
print("wrote", OUT / "lythos-doc.icns")

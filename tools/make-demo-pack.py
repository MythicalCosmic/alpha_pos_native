#!/usr/bin/env python3
"""Draws «Demo Kafe», the fictional restaurant of the example brand pack
(assets/brand-packs/examples/demo-kafe/, docs/BRANDING.md): a café in
Tashkent with a steaming bowl for a mark. Every picture here is made up for
the example; real restaurants' packs use their own logos.

    python3 tools/make-demo-pack.py

Writes mark.png (1024 px, transparent), wordmark.png and wordmark-dark.png
(for light and dark grounds), receipt.png (1-bit, 576 dots across) and, with
tools/make-ico.py, app.ico. brand.json is kept by hand next to them. Needs
Pillow.
"""

import math
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "brand-packs" / "examples" / "demo-kafe"
FONTS = ROOT / "assets" / "fonts" / "onest"

TEAL = (31, 111, 120, 255)  # primary #1F6F78
AMBER = (232, 163, 61, 255)  # accent #E8A33D
CREAM = (251, 246, 236, 255)
WHITE = (255, 255, 255, 255)
INK = (20, 34, 38, 255)


def font(weight: str, size: int) -> ImageFont.FreeTypeFont:
    return ImageFont.truetype(str(FONTS / f"Onest-{weight}.ttf"), size)


def bowl(draw: ImageDraw.ImageDraw, cx: float, cy: float, r: float, body, steam, width_scale=1.0) -> None:
    """A bowl (a half disc with a rim and a foot) and three wisps of steam
    above it, centred on (cx, cy), `r` its radius."""
    w = max(2, round(r * 0.13 * width_scale))
    # The bowl: the lower half of a disc, a rim across, a foot under it.
    top = cy - r * 0.05
    draw.chord((cx - r, top - r * 0.95, cx + r, top + r * 0.95), 0, 180, fill=body)
    draw.rounded_rectangle((cx - r * 1.08, top - w * 0.6, cx + r * 1.08, top + w * 0.6), radius=w * 0.6, fill=body)
    draw.rounded_rectangle((cx - r * 0.34, top + r * 0.86, cx + r * 0.34, top + r * 1.02), radius=w * 0.5, fill=body)
    # Steam: three soft waves rising from it, the middle one tallest.
    for dx in (-0.4, 0.0, 0.4):
        x0 = cx + dx * r
        h = r * (0.5 if dx else 0.66)
        y0 = top - r * 0.2
        points = [(x0 + r * 0.07 * math.sin(t / 24 * 2 * math.pi), y0 - h * t / 24) for t in range(25)]
        draw.line(points, fill=steam, width=w, joint="curve")
        for px, py in (points[0], points[-1]):
            draw.ellipse((px - w / 2, py - w / 2, px + w / 2, py + w / 2), fill=steam)


def mark(size: int = 1024) -> Image.Image:
    """The teal disc with a cream bowl and amber steam; transparent corners."""
    big = size * 4
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    pad = big * 0.02
    d.ellipse((pad, pad, big - pad, big - pad), fill=TEAL)
    bowl(d, big / 2, big * 0.58, big * 0.27, CREAM, AMBER)
    return img.resize((size, size), Image.LANCZOS)


def wordmark(dark: bool) -> Image.Image:
    """The mark, then "Demo Kafe" and the tagline, on transparency."""
    h = 480
    m = mark(h)
    name_font, tag_font = font("ExtraBold", 210), font("SemiBold", 74)
    probe = ImageDraw.Draw(Image.new("RGBA", (1, 1)))
    name, tag = "Demo Kafe", "Har kuni yangi non"
    nb, tb = probe.textbbox((0, 0), name, font=name_font), probe.textbbox((0, 0), tag, font=tag_font)
    text_w = max(nb[2] - nb[0], tb[2] - tb[0])
    w = h + 56 + text_w + 24
    img = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    img.alpha_composite(m, (0, 0))
    d = ImageDraw.Draw(img)
    x = h + 56
    name_h, tag_h, gap = nb[3] - nb[1], tb[3] - tb[1], 34
    y = (h - (name_h + gap + tag_h)) / 2
    d.text((x - nb[0], y - nb[1]), name, font=name_font, fill=WHITE if dark else TEAL)
    d.text((x - tb[0], y + name_h + gap - tb[1]), tag, font=tag_font, fill=AMBER if dark else (176, 112, 22, 255))
    return img


def receipt() -> Image.Image:
    """1-bit, 576 dots: the bowl in black, the name, the place."""
    w, h = 576, 236
    img = Image.new("L", (w, h), 255)
    d = ImageDraw.Draw(img)
    bowl(d, w / 2, 70, 44, 0, 0)
    name_font, place_font = font("ExtraBold", 64), font("SemiBold", 24)
    for text, f, y in (("DEMO KAFE", name_font, 128), ("TOSHKENT · CHILONZOR", place_font, 202)):
        b = d.textbbox((0, 0), text, font=f)
        d.text(((w - (b[2] - b[0])) / 2 - b[0], y - b[1]), text, font=f, fill=0)
    return img.point(lambda v: 255 if v >= 128 else 0).convert("1")


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    mark().save(OUT / "mark.png", optimize=True)
    wordmark(False).save(OUT / "wordmark.png", optimize=True)
    wordmark(True).save(OUT / "wordmark-dark.png", optimize=True)
    receipt().save(OUT / "receipt.png", optimize=True)
    subprocess.run([sys.executable, str(ROOT / "tools" / "make-ico.py"), str(OUT / "mark.png"), str(OUT / "app.ico")], check=True)
    for p in sorted(OUT.iterdir()):
        print(p.relative_to(ROOT), p.stat().st_size)


if __name__ == "__main__":
    main()

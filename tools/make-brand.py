#!/usr/bin/env python3
"""Draws the till's own icon so it is never mistaken for the desktop server app.

The desktop app (alpha_pos_local) shows the brand mark (navy alpha, green
receipt flag) on a porcelain tile. The till shows the same mark recoloured on
a solid orange tile: a white alpha and a navy flag whose receipt lines let the
orange through. Needs Pillow; writes assets/brand/alpha-pos.png (512 px), then
run tools/make-ico.py for the .ico:

    python tools/make-brand.py <path to AlphaPOS-mark.png>
    python tools/make-ico.py assets/brand/alpha-pos.png assets/brand/alpha-pos.ico
"""

import sys
from pathlib import Path

from PIL import Image, ImageDraw

SIZE = 512
TILE = (211, 84, 0, 255)  # Smart Food orange
ALPHA = (255, 255, 255)  # the alpha stroke
FLAG = (15, 27, 51)  # navy ink for the receipt flag
OUT = Path(__file__).resolve().parent.parent / "assets" / "brand" / "alpha-pos.png"


def recolour(mark):
    """White alpha, navy flag; transparency (the receipt lines) is kept."""
    out = Image.new("RGBA", mark.size)
    src, dst = mark.load(), out.load()
    for y in range(mark.height):
        for x in range(mark.width):
            r, g, b, a = src[x, y]
            if a == 0:
                continue
            green = g > r + 40 and g > b
            dst[x, y] = (*(FLAG if green else ALPHA), a)
    return out


def render(mark_path, size=SIZE):
    mark = Image.open(mark_path).convert("RGBA")
    mark = mark.crop(mark.getchannel("A").getbbox())
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle((1, 1, size - 2, size - 2), radius=round(size * 0.215), fill=255)
    tile = Image.new("RGBA", (size, size), TILE)
    tile.putalpha(mask)
    scale = min(size * 0.79 / mark.width, size * 0.66 / mark.height)
    mark = mark.resize((round(mark.width * scale), round(mark.height * scale)), Image.Resampling.LANCZOS)
    tile.alpha_composite(recolour(mark), ((size - mark.width) // 2, (size - mark.height) // 2))
    return tile


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    render(sys.argv[1]).save(OUT, format="PNG", optimize=True)
    print(f"wrote {OUT}")

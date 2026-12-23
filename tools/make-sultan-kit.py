#!/usr/bin/env python3
"""Makes Sultan Tandir's brand kit (ALPHA_POS_BRAND_KIT=sultan) in
assets/brand/sultan/ from their logo (a full-colour round badge):

    uv run --with pillow tools/make-sultan-kit.py <path to their logo.png>

- badge-640.png, badge-128.png: the badge, cut round (the corners clear),
  for the screens (the big one for the sign-in panel and the customer
  display, the small one for the top bar, About and Status);
- app-icon.png (256 px) and sultan.ico (16-256 px, tools/make-ico.py): the
  window and the installer;
- receipt-logo.png: their name in a bold serif, 1-bit, 576 dots across (a
  photo-like badge does not print on a thermal printer).
"""

import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "brand" / "sultan"
SERIF_BOLD = ["/usr/share/fonts/TTF/DejaVuSerif-Bold.ttf", "/usr/share/fonts/noto/NotoSerif-Bold.ttf"]


def round_badge(src: Image.Image) -> Image.Image:
    """The badge with everything outside its outer ring transparent."""
    size = src.width
    big = size * 4
    mask = Image.new("L", (big, big), 0)
    inset = round(big * 0.004)
    ImageDraw.Draw(mask).ellipse((inset, inset, big - inset, big - inset), fill=255)
    mask = mask.resize((size, size), Image.LANCZOS)
    out = src.convert("RGBA")
    out.putalpha(mask)
    return out


def font(size: int) -> ImageFont.FreeTypeFont:
    for path in SERIF_BOLD:
        if Path(path).exists():
            return ImageFont.truetype(path, size)
    sys.exit("no bold serif font found")


def spaced_width(draw, text, f, spacing):
    return sum(draw.textlength(c, font=f) for c in text) + spacing * (len(text) - 1)


def draw_spaced(draw, x, y, text, f, spacing):
    for c in text:
        draw.text((x, y), c, font=f, fill=0)
        x += draw.textlength(c, font=f) + spacing


def receipt_logo() -> Image.Image:
    w = 576
    img = Image.new("L", (w, 170), 255)
    d = ImageDraw.Draw(img)
    # Their name, as wide as the paper allows.
    name = "SULTAN TANDIR"
    size = 40
    while spaced_width(d, name, font(size + 1), 4) <= 532:
        size += 1
    f = font(size)
    nw = spaced_width(d, name, f, 4)
    top = 14
    bbox = d.textbbox((0, 0), name, font=f)
    draw_spaced(d, (w - nw) / 2, top - bbox[1], name, f, 4)
    name_bottom = top + (bbox[3] - bbox[1])
    # The line under it, between two short rules.
    sub = "NON & SAMSA · İSTANBUL"
    sf = font(22)
    sw = spaced_width(d, sub, sf, 3)
    sb = d.textbbox((0, 0), sub, font=sf)
    sy = name_bottom + 20
    draw_spaced(d, (w - sw) / 2, sy - sb[1], sub, sf, 3)
    mid = sy + (sb[3] - sb[1]) / 2
    gap = 14
    left_end = (w - sw) / 2 - gap
    right_start = (w + sw) / 2 + gap
    d.rectangle((max(22, left_end - 70), mid - 1, left_end, mid + 1), fill=0)
    d.rectangle((right_start, mid - 1, min(w - 22, right_start + 70), mid + 1), fill=0)
    bottom = sy + (sb[3] - sb[1]) + 14
    img = img.crop((0, 0, w, int(bottom)))
    return img.point(lambda v: 255 if v >= 128 else 0).convert("1")


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    src = Image.open(sys.argv[1]).convert("RGB")
    if src.width != src.height:
        sys.exit("the logo must be square")
    OUT.mkdir(parents=True, exist_ok=True)
    badge = round_badge(src)
    for px in (640, 128):
        badge.resize((px, px), Image.LANCZOS).save(OUT / f"badge-{px}.png", optimize=True)
    icon = badge.resize((256, 256), Image.LANCZOS)
    icon.save(OUT / "app-icon.png", optimize=True)
    subprocess.run([sys.executable, str(ROOT / "tools" / "make-ico.py"), str(OUT / "app-icon.png"), str(OUT / "sultan.ico")], check=True)
    receipt_logo().save(OUT / "receipt-logo.png", optimize=True)
    for p in sorted(OUT.iterdir()):
        print(p.relative_to(ROOT), p.stat().st_size)


if __name__ == "__main__":
    main()

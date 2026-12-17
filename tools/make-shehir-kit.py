#!/usr/bin/env python3
"""Copies Şehir Cafe's brand kit into assets/brand/shehir/ for the till's
Şehir edition (ALPHA_POS_BRAND_KIT=shehir), and cuts the pieces the splash
animates out of the traced logo:

    python3 tools/make-shehir-kit.py <path to shehir-brand>

The kit (an exact vector trace of their logo, see shehir-brand/svg) draws the
vertical lockup in one coordinate system: the mark, the wordmark and the
tagline keep their own viewBoxes in it, so the screens can place them exactly
as the logo has them. Cut here:
  - mark-window.svg: the lit window of the house in the skyline (a hole in
    the mark), on the mark's own viewBox;
  - brace-left.svg, tagline-text.svg, brace-right.svg: the tagline in three,
    each on the tagline's height, so the braces can move on their own.
"""

import re
import shutil
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "assets" / "brand" / "shehir"

COPY = {
    "svg/shehir-mark-gold.svg": "mark.svg",
    "svg/shehir-wordmark-white.svg": "wordmark.svg",
    "svg/shehir-tagline-gold.svg": "tagline.svg",
    "svg/shehir-logo-horizontal-on-light.svg": "logo-horizontal-on-light.svg",
    "svg/shehir-logo-horizontal-on-green.svg": "logo-horizontal-on-green.svg",
    "svg/shehir-wordtag-on-green.svg": "wordtag-on-green.svg",
    "png/app-icon-512.png": "app-icon.png",
    "png/shehir.ico": "shehir.ico",
    "png/receipt-logo-576.png": "receipt-logo.png",
}


def path_of(svg: str) -> tuple[str, str, str]:
    """(viewBox, fill, d) of a one-path SVG."""
    view = re.search(r'viewBox="([^"]+)"', svg).group(1)
    fill = re.search(r'fill="(#[0-9A-Fa-f]{6})"', svg).group(1)
    d = re.search(r' d="([^"]+)"', svg).group(1)
    return view, fill, d


def subpaths(d: str) -> list[str]:
    return [s for s in re.split(r"(?=M)", d) if s.strip()]


def x_range(sub: str) -> tuple[float, float]:
    nums = [float(n) for n in re.findall(r"-?\d+\.?\d*", sub)]
    xs = nums[0::2]
    return min(xs), max(xs)


def write(name: str, view: str, fill: str, d: str) -> None:
    svg = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view}"><path fill="{fill}" fill-rule="evenodd" d="{d}"/></svg>\n'
    (OUT / name).write_text(svg, encoding="utf-8")
    print("wrote", OUT / name)


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    kit = Path(sys.argv[1])
    OUT.mkdir(parents=True, exist_ok=True)
    for src, dst in COPY.items():
        shutil.copyfile(kit / src, OUT / dst)
        print("copied", OUT / dst)

    # The window: the mark's second subpath (a hole in the house), filled.
    view, _, d = path_of((kit / "svg/shehir-mark-gold.svg").read_text(encoding="utf-8"))
    parts = subpaths(d)
    window = [p for p in parts[1:] if 1200 < x_range(p)[0] < 1300]
    if len(window) != 1:
        sys.exit("the window of the house was not found in the mark")
    write("mark-window.svg", view, "#FFE9B4", window[0])

    # The tagline: the outermost subpaths are the braces.
    view, fill, d = path_of((kit / "svg/shehir-tagline-gold.svg").read_text(encoding="utf-8"))
    vx, vy, vw, vh = (float(v) for v in view.split())
    parts = subpaths(d)
    left = min(parts, key=lambda p: x_range(p)[0])
    right = max(parts, key=lambda p: x_range(p)[1])
    text = [p for p in parts if p is not left and p is not right]
    lx, rx = x_range(left), x_range(right)
    tx0 = min(x_range(p)[0] for p in text)
    tx1 = max(x_range(p)[1] for p in text)
    write("brace-left.svg", f"{lx[0]:.1f} {vy:.1f} {lx[1] - lx[0]:.1f} {vh:.1f}", fill, left)
    write("brace-right.svg", f"{rx[0]:.1f} {vy:.1f} {rx[1] - rx[0]:.1f} {vh:.1f}", fill, right)
    write("tagline-text.svg", f"{tx0:.1f} {vy:.1f} {tx1 - tx0:.1f} {vh:.1f}", fill, "".join(text))
    print(f"tagline pieces: brace-left x {lx[0]:.1f}+{lx[1] - lx[0]:.1f}, text x {tx0:.1f}+{tx1 - tx0:.1f}, brace-right x {rx[0]:.1f}+{rx[1] - rx[0]:.1f}")


main()

#!/usr/bin/env python3
"""Compares two folders of `alpha-pos --snapshot` pictures, picture by
picture, and says which are identical to the pixel:

    python3 tools/snapshot-diff.py before/ after/
    python3 tools/snapshot-diff.py before/ after/ --diffs diffs/        # changed pixels in red
    python3 tools/snapshot-diff.py kit/ pack/ --side-by-side shots/ \\
        --labels "Kit build" "Universal build + pack" --only login-staff-day order-day

The first form is the "no regressions" check (a change that must not move a
pixel without a brand pack): it exits 1 when any picture in both folders
differs, or when one folder lacks a picture of the other. --side-by-side
writes each pair next to each other under a label (the docs' comparisons);
--only keeps the pictures whose names start with one of the given words.
Needs Pillow.
"""

import argparse
import sys
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFont

FONT = Path(__file__).resolve().parent.parent / "assets" / "fonts" / "onest" / "Onest-SemiBold.ttf"


def changed(a: Image.Image, b: Image.Image, tolerance: int):
    """(changed pixel count, bounding box) between two pictures of one size."""
    diff = ImageChops.difference(a, b)
    if tolerance:
        diff = diff.point(lambda v: 255 if v > tolerance else 0)
    mask = diff.convert("L").point(lambda v: 255 if v else 0)
    box = mask.getbbox()
    if box is None:
        return 0, None
    return mask.histogram()[255], box


def red_overlay(a: Image.Image, b: Image.Image) -> Image.Image:
    """The new picture dimmed, its changed pixels red."""
    mask = ImageChops.difference(a, b).convert("L").point(lambda v: 255 if v else 0)
    base = Image.blend(b.convert("RGB"), Image.new("RGB", b.size, (255, 255, 255)), 0.6)
    base.paste((230, 0, 0), mask=mask)
    return base


def side_by_side(a: Image.Image, b: Image.Image, labels, width: int) -> Image.Image:
    """Two pictures next to each other, each under its label, scaled to `width` each."""
    scale = width / a.width
    size = (width, round(a.height * scale))
    a, b = a.convert("RGB").resize(size, Image.LANCZOS), b.convert("RGB").resize(size, Image.LANCZOS)
    head, gap = 44, 16
    out = Image.new("RGB", (width * 2 + gap * 3, size[1] + head + gap), (236, 236, 232))
    draw = ImageDraw.Draw(out)
    font = ImageFont.truetype(str(FONT), 22) if FONT.exists() else ImageFont.load_default()
    for i, (img, label) in enumerate(zip((a, b), labels)):
        x = gap + i * (width + gap)
        draw.text((x, 12), label, fill=(30, 30, 30), font=font)
        out.paste(img, (x, head))
    return out


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("before", type=Path)
    p.add_argument("after", type=Path)
    p.add_argument("--tolerance", type=int, default=0, help="per-channel difference still counted as equal (0: exact)")
    p.add_argument("--diffs", type=Path, help="write a red-marked picture of every changed one here")
    p.add_argument("--side-by-side", type=Path, help="write every pair side by side here")
    p.add_argument("--labels", nargs=2, default=["Before", "After"], help="the two sides' labels")
    p.add_argument("--only", nargs="*", help="only pictures whose names start with these")
    p.add_argument("--width", type=int, default=960, help="each side's width in a side-by-side")
    args = p.parse_args()

    def names(folder: Path):
        found = {f.name for f in folder.glob("*.png")}
        return {n for n in found if not args.only or any(n.startswith(o) for o in args.only)}

    a_names, b_names = names(args.before), names(args.after)
    common = sorted(a_names & b_names)
    only_a, only_b = sorted(a_names - b_names), sorted(b_names - a_names)
    for folder in (args.diffs, args.side_by_side):
        if folder:
            folder.mkdir(parents=True, exist_ok=True)
    same, differ = [], []
    for name in common:
        a = Image.open(args.before / name).convert("RGBA")
        b = Image.open(args.after / name).convert("RGBA")
        if a.size != b.size:
            differ.append((name, f"size {a.size} -> {b.size}"))
            continue
        count, box = changed(a, b, args.tolerance)
        if count == 0:
            same.append(name)
        else:
            share = 100.0 * count / (a.width * a.height)
            differ.append((name, f"{count} px ({share:.2f} %) in {box}"))
            if args.diffs:
                red_overlay(a, b).save(args.diffs / name)
        if args.side_by_side:
            side_by_side(a, b, args.labels, args.width).save(args.side_by_side / name.replace(".png", ".jpg"), quality=88)

    print(f"{len(same)} identical, {len(differ)} different, {len(only_a)} only in {args.before}, {len(only_b)} only in {args.after}")
    for name, why in differ:
        print(f"  DIFFERENT  {name}: {why}")
    for name in only_a:
        print(f"  MISSING    {name} (only in {args.before})")
    for name in only_b:
        print(f"  NEW        {name} (only in {args.after})")
    return 1 if differ or only_a else 0


if __name__ == "__main__":
    sys.exit(main())

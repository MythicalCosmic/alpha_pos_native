#!/usr/bin/env python3
"""Exports the till's built-in brand kits (ALPHA_POS_BRAND_KIT=smartfood,
shehir, sultan) as brand packs (BRAND_PACK.md, docs/BRANDING.md), so any
build of the till, and the control center's Brand Studio, can use them:

    python3 tools/kit-to-pack.py                 # every kit, into dist/brand-packs/
    python3 tools/kit-to-pack.py sultan --out /tmp/packs

Each kit becomes a folder <out>/<id>/ and an archive <out>/<id>.alphabrand
with the same files. Only the kit's own pictures from assets/brand/ are used
(nothing is drawn for a real restaurant here):
  - mark.png: Smart Food's till icon, Şehir Cafe's app icon (their gold Ş on
    green), Sultan Tandir's round badge;
  - wordmark.png / wordmark-dark.png: Şehir Cafe's horizontal logos (the SVGs
    drawn to PNG with rsvg-convert);
  - receipt.png: the kit's receipt logo (made 1-bit when it was stored in
    colour; Smart Food's is black and white already);
  - app.ico: the kit's exe icon.
The colours are the kit's own looks: primary = the main action (Theme.accent),
accent = what is chosen on the frame (Theme.highlight), paper = the canvas.
The ids (smart-food, shehir-cafe, sultan-tandir) are the ones the till knows
the kits by (crates/app/src/brand.rs, `flavour`). Needs Pillow and, for
Şehir's wordmarks, rsvg-convert (librsvg).
"""

import argparse
import io
import json
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
BRAND = ROOT / "assets" / "brand"

UZBEKISTAN = {
    "country": "UZ",
    "time_zone": "Asia/Tashkent",
    "utc_offset_minutes": 300,
    "currency": {"code": "UZS", "symbol": "so'm", "decimals": 0, "symbol_after": True},
    "language": "uz",
    "keyboard": "uz",
    # The restaurant in Marhamat (Andijan region), where the kits' map opens.
    "map_center": [40.4986, 72.3330],
}

TURKEY = {
    "country": "TR",
    "time_zone": "Europe/Istanbul",
    "utc_offset_minutes": 180,
    "currency": {"code": "TRY", "symbol": "TL", "decimals": 2, "symbol_after": True},
    "language": "tr",
    "keyboard": "tr",
    # Istanbul's old city.
    "map_center": [41.0082, 28.9784],
}

KITS = {
    "smartfood": {
        "brand": {
            "id": "smart-food",
            "name": "Smart Food",
            "powered_by": True,
            "colors": {"primary": "#C94C00", "on_primary": "#FFFFFF", "accent": "#C94C00", "paper": "#F4F6F8"},
            "look": "light",
            "region": UZBEKISTAN,
            "payments": {"mode": "server", "methods": []},
            "receipt": {"title": "Smart Food", "thanks": "XARIDINGIZ UCHUN RAHMAT!", "footer": "FIKR BILDIRISH UCHUN TEL: +998 90 205 50 80"},
            "features": {"smart_coin": True, "ready_voice": False},
            "updates": {"manifest_url": "https://pos.smartfood.work/alpha-pos/updates/manifest.json"},
            "installer": {"product_name": "Alpha POS", "shortcut_name": "Alpha POS"},
        },
        "mark": BRAND / "alpha-pos.png",
        "receipt": BRAND / "receipt-logo.png",
        "ico": BRAND / "alpha-pos.ico",
    },
    "shehir": {
        "brand": {
            "id": "shehir-cafe",
            "name": "Şehir Cafe",
            "powered_by": True,
            "colors": {"primary": "#00493B", "on_primary": "#FFFFFF", "accent": "#FFCF78", "paper": "#F5F1E8"},
            "look": "light",
            "region": UZBEKISTAN,
            "payments": {"mode": "server", "methods": []},
            "receipt": {"title": "Şehir Cafe", "thanks": "XARIDINGIZ UCHUN RAHMAT!", "footer": ""},
            "features": {"smart_coin": False, "ready_voice": True},
            "updates": {"manifest_url": ""},
            "installer": {"product_name": "Şehir Cafe", "shortcut_name": "Şehir Cafe"},
        },
        "mark": BRAND / "shehir" / "app-icon.png",
        "wordmark": BRAND / "shehir" / "logo-horizontal-on-light.svg",
        "wordmark-dark": BRAND / "shehir" / "logo-horizontal-on-green.svg",
        "receipt": BRAND / "shehir" / "receipt-logo.png",
        "ico": BRAND / "shehir" / "shehir.ico",
    },
    "sultan": {
        "brand": {
            "id": "sultan-tandir",
            "name": "Sultan Tandir",
            "powered_by": True,
            "colors": {"primary": "#6B3F1D", "on_primary": "#FFFFFF", "accent": "#D9A441", "paper": "#F7F0E4"},
            "look": "light",
            "region": TURKEY,
            "payments": {"mode": "fixed", "methods": [{"code": "CASH", "label": "Nakit"}, {"code": "CARD", "label": "Kart"}]},
            "receipt": {"title": "Sultan Tandir", "thanks": "TEŞEKKÜR EDERİZ!", "footer": ""},
            "features": {"smart_coin": False, "ready_voice": False},
            "updates": {"manifest_url": ""},
            "installer": {"product_name": "Sultan Tandir", "shortcut_name": "Sultan Tandir"},
        },
        "mark": BRAND / "sultan" / "badge-640.png",
        "receipt": BRAND / "sultan" / "receipt-logo.png",
        "ico": BRAND / "sultan" / "sultan.ico",
    },
}


def svg_to_png(svg: Path, width: int) -> bytes:
    """An SVG drawn to a transparent PNG `width` pixels across."""
    if not shutil.which("rsvg-convert"):
        sys.exit("rsvg-convert (librsvg) is needed for Şehir Cafe's wordmarks")
    return subprocess.run(["rsvg-convert", "-w", str(width), "-b", "none", "-f", "png", str(svg)], check=True, capture_output=True).stdout


def one_bit(path: Path) -> bytes:
    """A receipt logo as a 1-bit PNG (as printers take it); already 1-bit: as it is."""
    img = Image.open(path)
    if img.mode == "1":
        return path.read_bytes()
    gray = img.convert("L")
    out = io.BytesIO()
    gray.point(lambda v: 255 if v >= 128 else 0).convert("1").save(out, format="PNG", optimize=True)
    return out.getvalue()


def export(kit: str, out: Path, version: int) -> Path:
    spec = KITS[kit]
    brand = {"schema": 1, **spec["brand"], "version": version}
    order = ["schema", "id", "version", "name", "tagline", "powered_by", "colors", "look", "region", "payments", "receipt", "features", "updates", "installer"]
    brand = {k: brand[k] for k in order if k in brand}
    files = {"brand.json": (json.dumps(brand, ensure_ascii=False, indent=2) + "\n").encode("utf-8")}
    files["mark.png"] = spec["mark"].read_bytes()
    for name in ("wordmark", "wordmark-dark"):
        if name in spec:
            files[f"{name}.png"] = svg_to_png(spec[name], 1400)
    files["receipt.png"] = one_bit(spec["receipt"])
    files["app.ico"] = spec["ico"].read_bytes()

    folder = out / brand["id"]
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    for name, data in files.items():
        (folder / name).write_bytes(data)
    archive = out / f"{brand['id']}.alphabrand"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in files.items():
            z.writestr(name, data)
    size = archive.stat().st_size
    if size > 8 * 1024 * 1024:
        sys.exit(f"{archive} is {size} bytes, more than a pack may be (8 MiB)")
    print(f"{kit:10} -> {folder.relative_to(ROOT) if folder.is_relative_to(ROOT) else folder}/ and {archive.name} ({size // 1024} KiB)")
    return folder


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("kits", nargs="*", help=f"kits to export: {', '.join(KITS)} (default: all)")
    p.add_argument("--out", type=Path, default=ROOT / "dist" / "brand-packs", help="where the packs go")
    p.add_argument("--version", type=int, default=1, help="the packs' version number")
    args = p.parse_args()
    unknown = [k for k in args.kits if k not in KITS]
    if unknown:
        sys.exit(f"not a brand kit: {', '.join(unknown)} (the kits are {', '.join(KITS)})")
    args.out.mkdir(parents=True, exist_ok=True)
    for kit in args.kits or KITS:
        export(kit, args.out, args.version)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Makes a branded installer from the universal one, with no compiling
(BRAND_PACK.md §3): the setup exe, then a ZIP with what it should carry,
then the 32-byte footer that says where the ZIP is.

    python3 tools/pack-overlay.py dist/windows/AlphaPOS-Setup-1.0.26.exe \\
        --brand path/to/brand-folder-or.alphabrand \\
        [--engine AlphaPOS-Server-Setup.exe] \\
        [--role main|terminal] [--install-code K7QD-2MHX-9TPA] [--server-url http://192.168.1.20:8000] \\
        -o dist/windows/SultanTandir-Setup-1.0.26.exe

The control center's Brand Studio does the same for each restaurant; this
is for a technician (or a test) on a PC. The brand pack is checked the way
the setup checks it (brand.json schema 1, an id, a name, a square mark.png).
An installer that was signed must be signed again after packing.
"""

import argparse
import hashlib
import io
import json
import re
import struct
import sys
import zipfile
from pathlib import Path

MAGIC = b"ALPHAPOS-OVERLAY"
FILES = ("brand.json", "mark.png", "wordmark.png", "wordmark-dark.png", "receipt.png", "app.ico", "splash.png")


def read_pack(path: Path) -> dict:
    """The pack's files: a folder, or an .alphabrand (a ZIP, maybe one folder deep)."""
    files = {}
    if path.is_dir():
        for name in FILES:
            if (path / name).is_file():
                files[name] = (path / name).read_bytes()
    else:
        with zipfile.ZipFile(path) as z:
            names = z.namelist()
            prefix = ""
            if "brand.json" not in names:
                inner = [n for n in names if n.endswith("/brand.json") and n.count("/") == 1]
                if not inner:
                    sys.exit(f"{path}: no brand.json")
                prefix = inner[0][: -len("brand.json")]
            for name in FILES:
                if prefix + name in names:
                    files[name] = z.read(prefix + name)
    return files


def check_pack(files: dict):
    if "brand.json" not in files:
        sys.exit("the brand pack has no brand.json")
    b = json.loads(files["brand.json"].decode("utf-8-sig"))
    if b.get("schema") != 1:
        sys.exit(f"brand.json schema {b.get('schema')} is not 1")
    if not re.fullmatch(r"[a-z0-9-]{2,40}", str(b.get("id", ""))):
        sys.exit("brand.json id must be 2 to 40 of a-z, 0-9 and -")
    if not 1 <= len(str(b.get("name", "")).strip()) <= 40:
        sys.exit("brand.json name must be 1 to 40 characters")
    mark = files.get("mark.png", b"")
    if mark[:8] != b"\x89PNG\r\n\x1a\n":
        sys.exit("the brand pack has no mark.png (a PNG)")
    w, h = struct.unpack(">II", mark[16:24])
    if w != h:
        print(f"warning: mark.png is {w}x{h}, not square")
    total = sum(len(v) for v in files.values())
    if total > 8 * 1024 * 1024:
        sys.exit(f"the brand pack is {total} bytes, more than 8 MiB")
    return b


def main():
    ap = argparse.ArgumentParser(description="Append a brand / server / presets overlay to the universal Alpha POS setup")
    ap.add_argument("setup", type=Path, help="the universal AlphaPOS-Setup-<version>.exe")
    ap.add_argument("-o", "--out", type=Path, required=True)
    ap.add_argument("--brand", type=Path, help="a brand pack folder or .alphabrand")
    ap.add_argument("--engine", type=Path, help="AlphaPOS-Server-Setup.exe (the till server's installer, for main tills)")
    ap.add_argument("--role", choices=("main", "terminal"))
    ap.add_argument("--install-code")
    ap.add_argument("--server-url")
    a = ap.parse_args()

    exe = a.setup.read_bytes()
    if exe[:2] != b"MZ":
        sys.exit(f"{a.setup} is not a Windows exe")
    if len(exe) >= 32 and exe[-32:-16] == MAGIC:
        sys.exit(f"{a.setup} already has an overlay: start from the universal setup")
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        if a.brand:
            files = read_pack(a.brand)
            b = check_pack(files)
            for name, data in files.items():
                # PNGs are compressed already.
                z.writestr("brand/" + name, data, zipfile.ZIP_STORED if name.endswith(".png") else zipfile.ZIP_DEFLATED)
            print(f"brand: {b['id']} v{b.get('version', 0)} «{b['name']}», {len(files)} files")
        if a.engine:
            data = a.engine.read_bytes()
            if data[:2] != b"MZ":
                sys.exit(f"{a.engine} is not a Windows exe")
            z.writestr("engine/AlphaPOS-Server-Setup.exe", data, zipfile.ZIP_STORED)
            print(f"till server installer: {len(data)} bytes")
        presets = {k: v for k, v in (("role", a.role), ("install_code", a.install_code), ("server_url", a.server_url)) if v}
        if presets:
            z.writestr("install.json", json.dumps(presets), zipfile.ZIP_DEFLATED)
            print(f"presets: {presets}")
    zip_bytes = buf.getvalue()
    if not zip_bytes or len(zip_bytes) <= 22:
        sys.exit("nothing to pack: give --brand, --engine or a preset")
    out = exe + zip_bytes + MAGIC + struct.pack("<QQ", len(exe), len(zip_bytes))
    a.out.write_bytes(out)
    print(f"{a.out}  {len(out)} bytes  sha256 {hashlib.sha256(out).hexdigest()}")


if __name__ == "__main__":
    main()

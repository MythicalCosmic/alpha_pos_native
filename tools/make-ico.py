#!/usr/bin/env python3
"""Builds a multi-size Windows .ico from a square PNG, with the standard library only.

    python3 tools/make-ico.py assets/brand/alpha-pos.png assets/brand/alpha-pos.ico

Sizes 16-48 are stored as 32-bit BMP entries (what every Windows component
reads), 64-256 as PNG entries (Vista+). Downscaling is Lanczos-3 in
premultiplied alpha, so edges stay clean on any background.
"""

import math
import struct
import sys
import zlib

SIZES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)
PNG_FROM = 64  # entries this size and up are PNG, smaller ones BMP
PNG_SIG = b"\x89PNG\r\n\x1a\n"


# ---------------------------------------------------------------- PNG decode

def read_png(path):
    """Returns (width, height, rows) with rows as lists of floats, RGBA 0..1."""
    data = open(path, "rb").read()
    if data[:8] != PNG_SIG:
        sys.exit(f"{path}: not a PNG file")
    pos, idat, palette, trns = 8, [], None, None
    width = height = depth = ctype = interlace = None
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos:pos + 4])
        kind = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            palette = [tuple(body[i:i + 3]) for i in range(0, len(body), 3)]
        elif kind == b"tRNS":
            trns = body
        elif kind == b"IDAT":
            idat.append(body)
        elif kind == b"IEND":
            break
    if depth != 8 or interlace != 0 or ctype not in (0, 2, 3, 4, 6):
        sys.exit(f"{path}: only 8-bit non-interlaced PNGs are supported")
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype]
    raw = zlib.decompress(b"".join(idat))
    stride = width * channels
    prev = bytearray(stride)
    rows, i = [], 0
    for _ in range(height):
        ftype = raw[i]
        line = bytearray(raw[i + 1:i + 1 + stride])
        i += 1 + stride
        for x in range(stride):
            a = line[x - channels] if x >= channels else 0
            b = prev[x]
            c = prev[x - channels] if x >= channels else 0
            if ftype == 1:
                line[x] = (line[x] + a) & 255
            elif ftype == 2:
                line[x] = (line[x] + b) & 255
            elif ftype == 3:
                line[x] = (line[x] + ((a + b) >> 1)) & 255
            elif ftype == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else (b if pb <= pc else c))) & 255
        prev = line
        out = []
        for x in range(width):
            px = line[x * channels:(x + 1) * channels]
            if ctype == 6:
                r, g, b_, al = px
            elif ctype == 2:
                r, g, b_ = px
                al = 255
            elif ctype == 4:
                r = g = b_ = px[0]
                al = px[1]
            elif ctype == 0:
                r = g = b_ = px[0]
                al = 255
            else:  # palette
                r, g, b_ = palette[px[0]]
                al = trns[px[0]] if trns and px[0] < len(trns) else 255
            a = al / 255.0
            # premultiplied, so averaging never bleeds colour out of transparent pixels
            out.extend((r / 255.0 * a, g / 255.0 * a, b_ / 255.0 * a, a))
        rows.append(out)
    return width, height, rows


# ---------------------------------------------------------------- resampling

def lanczos3(x):
    if x == 0.0:
        return 1.0
    if -3.0 < x < 3.0:
        px = math.pi * x
        return 3.0 * math.sin(px) * math.sin(px / 3.0) / (px * px)
    return 0.0


def weights(src, dst):
    """Per output pixel: (first source index, normalised weights)."""
    scale = src / dst
    support = 3.0 * max(scale, 1.0)
    table = []
    for i in range(dst):
        center = (i + 0.5) * scale
        lo = max(0, int(math.floor(center - support)))
        hi = min(src, int(math.ceil(center + support)))
        ws = [lanczos3((j + 0.5 - center) / max(scale, 1.0)) for j in range(lo, hi)]
        total = sum(ws)
        table.append((lo, [w / total for w in ws]))
    return table


def resize(width, height, rows, size):
    """Separable Lanczos-3 resize of premultiplied RGBA float rows."""
    wx = weights(width, size)
    tmp = []
    for row in rows:
        out = []
        for lo, ws in wx:
            acc = [0.0, 0.0, 0.0, 0.0]
            for k, w in enumerate(ws):
                p = (lo + k) * 4
                acc[0] += row[p] * w
                acc[1] += row[p + 1] * w
                acc[2] += row[p + 2] * w
                acc[3] += row[p + 3] * w
            out.extend(acc)
        tmp.append(out)
    wy = weights(height, size)
    result = []
    for lo, ws in wy:
        out = [0.0] * (size * 4)
        for k, w in enumerate(ws):
            src = tmp[lo + k]
            for c in range(size * 4):
                out[c] += src[c] * w
        result.append(out)
    return result


def to_rgba8(rows):
    """Premultiplied floats -> straight RGBA bytes, one bytes object per row."""
    out = []
    for row in rows:
        line = bytearray()
        for p in range(0, len(row), 4):
            a = min(max(row[p + 3], 0.0), 1.0)
            if a <= 1.0 / 510.0:
                line.extend((0, 0, 0, 0))
                continue
            line.extend(min(max(int(row[p + c] / a * 255.0 + 0.5), 0), 255) for c in range(3))
            line.append(int(a * 255.0 + 0.5))
        out.append(bytes(line))
    return out


# ---------------------------------------------------------------- encoders

def png_bytes(size, rgba_rows):
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)

    raw = b"".join(b"\x00" + r for r in rgba_rows)
    return (PNG_SIG
            + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9))
            + chunk(b"IEND", b""))


def bmp_bytes(size, rgba_rows):
    """ICO-style DIB: BITMAPINFOHEADER, BGRA bottom-up, then an all-zero AND mask."""
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    pixels = bytearray()
    for r in reversed(rgba_rows):
        for p in range(0, len(r), 4):
            pixels.extend((r[p + 2], r[p + 1], r[p], r[p + 3]))
    mask_stride = ((size + 31) // 32) * 4
    return header + bytes(pixels) + bytes(mask_stride * size)


def main():
    if len(sys.argv) != 3:
        sys.exit("usage: make-ico.py <square.png> <out.ico>")
    src, dst = sys.argv[1], sys.argv[2]
    width, height, rows = read_png(src)
    if width != height:
        sys.exit(f"{src}: must be square, is {width}x{height}")
    images = []
    for size in SIZES:
        scaled = rows if size == width else resize(width, height, rows, size)
        rgba = to_rgba8(scaled)
        images.append((size, png_bytes(size, rgba) if size >= PNG_FROM else bmp_bytes(size, rgba)))
    out = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    for size, blob in images:
        dim = 0 if size >= 256 else size
        out += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    out += b"".join(blob for _, blob in images)
    with open(dst, "wb") as f:
        f.write(out)
    print(f"{dst}: {len(out)} bytes, sizes {', '.join(str(s) for s in SIZES)}")


if __name__ == "__main__":
    main()

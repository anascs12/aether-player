#!/usr/bin/env python3
"""Renders the Aether Player app icon as PNGs (standard library only).

Usage: scripts/render-icons.py OUT_DIR

Writes OUT_DIR/hicolor/<N>x<N>/apps/io.github.anascs12.Aether.png for
N in 16, 24, 32, 48, 64, 128, 256 and 512. The geometry matches
assets/icons/io.github.anascs12.Aether.svg and app_icon() in
crates/aether-ui/src/lib.rs: a rounded square (x 6..122, radius 28) with a
vertical #0A84FF -> #6448EB gradient and a white play triangle
(46,36)-(46,92)-(94,64), on a 128-unit canvas. Each pixel is sampled 4x4
times for anti-aliasing.

Raster sizes exist because some docks and launchers ignore SVG app icons,
and SVG rendering depends on optional loaders. Run by
packaging/linux/package.sh.
"""

import os
import struct
import sys
import zlib

APP_ID = "io.github.anascs12.Aether"
SIZES = (16, 24, 32, 48, 64, 128, 256, 512)
TOP = (0x0A, 0x84, 0xFF)
BOTTOM = (0x64, 0x48, 0xEB)


def inside_rounded_square(x: float, y: float) -> bool:
    lo, hi, r = 6.0, 122.0, 28.0
    if x < lo or x > hi or y < lo or y > hi:
        return False
    cx = min(max(x, lo + r), hi - r)
    cy = min(max(y, lo + r), hi - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def inside_triangle(x: float, y: float) -> bool:
    if x < 46.0:
        return False
    k = (x - 46.0) * 28.0 / 48.0
    return y - 36.0 >= k and 92.0 - y >= k


def render(size: int) -> bytes:
    scale = 128.0 / size
    sub = 4
    rows = []
    for py in range(size):
        row = bytearray([0])  # PNG filter type 0
        for px in range(size):
            acc = [0.0, 0.0, 0.0, 0.0]
            for sy in range(sub):
                for sx in range(sub):
                    x = (px + (sx + 0.5) / sub) * scale
                    y = (py + (sy + 0.5) / sub) * scale
                    if not inside_rounded_square(x, y):
                        continue
                    if inside_triangle(x, y):
                        c = (255, 255, 255)
                    else:
                        t = y / 128.0
                        c = tuple(a + (b - a) * t for a, b in zip(TOP, BOTTOM))
                    for i in range(3):
                        acc[i] += c[i]
                    acc[3] += 1
            n = acc[3]
            if n == 0:
                row += b"\0\0\0\0"
            else:
                row += bytes(round(acc[i] / n) for i in range(3))
                row.append(round(255 * n / (sub * sub)))
        rows.append(bytes(row))
    raw = b"".join(rows)

    def chunk(tag: bytes, data: bytes) -> bytes:
        body = tag + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)  # 8-bit RGBA
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 1
    for size in SIZES:
        d = os.path.join(sys.argv[1], "hicolor", f"{size}x{size}", "apps")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, f"{APP_ID}.png"), "wb") as f:
            f.write(render(size))
    print(f"wrote {len(SIZES)} icon sizes under {sys.argv[1]}/hicolor")
    return 0


if __name__ == "__main__":
    sys.exit(main())

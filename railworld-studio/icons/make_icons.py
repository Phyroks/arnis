"""Draws the app icon as 32 × 32 pixel art and writes it in every size the app needs: PNGs, icon.ico and icon.icns.

    python3 make_icons.py

Only the standard library: the PNGs are written by hand, and .ico and .icns hold PNGs too. The look is the app's:
a dark block with a hard edge and a red glow, a piece of track with red sleepers, a lit redstone lamp.
"""
import math
import struct
import zlib
from pathlib import Path

N = 32
OUT = Path(__file__).parent

BLACK = (0, 0, 0, 255)
EDGE = (44, 44, 51, 255)
PANEL = (24, 24, 28)
GLOW = (120, 14, 18)
RAIL = (216, 216, 222, 255)
RAIL_SHADE = (138, 138, 148, 255)
SLEEPER = (179, 22, 27, 255)
SLEEPER_SHADE = (92, 11, 14, 255)
LAMP_FRAME = (58, 36, 14, 255)
LAMP = (255, 176, 58, 255)
LAMP_HOT = (255, 226, 150, 255)


def mix(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def draw():
    px = [[(0, 0, 0, 0)] * N for _ in range(N)]
    lo, hi = 3, 28
    # The block: a red glow behind the track on dark stone.
    for y in range(lo, hi + 1):
        for x in range(lo, hi + 1):
            glow = max(0.0, 1 - math.hypot(x - 13, y - 17) / 15) ** 1.4
            px[y][x] = mix(PANEL, GLOW, glow) + (255,)
    # Its edge: black outside, one pixel of lighter stone inside, the corners cut.
    for i in range(lo, hi + 1):
        for x, y in ((i, lo), (i, hi), (lo, i), (hi, i)):
            px[y][x] = BLACK
    for i in range(lo + 1, hi):
        for x, y in ((i, lo + 1), (i, hi - 1), (lo + 1, i), (hi - 1, i)):
            px[y][x] = EDGE
    for x, y in ((lo, lo), (hi, lo), (lo, hi), (hi, hi)):
        px[y][x] = (0, 0, 0, 0)
    # The hard step of a shadow below it.
    for x in range(lo + 1, hi):
        px[hi + 1][x] = BLACK
    # Sleepers, then the rails over them.
    for top in (7, 12, 17, 22):
        for x in range(6, 21):
            px[top][x] = SLEEPER
            px[top + 1][x] = SLEEPER_SHADE
    for left in (9, 16):
        for y in range(5, 27):
            px[y][left] = RAIL
            px[y][left + 1] = RAIL_SHADE
    # A redstone lamp, lit: a dark frame, the warm light inside, a bright spot.
    for y in range(6, 12):
        for x in range(21, 27):
            edge = x in (21, 26) or y in (6, 11)
            px[y][x] = LAMP_FRAME if edge else LAMP
    for x, y in ((23, 8), (24, 8), (23, 9)):
        px[y][x] = LAMP_HOT
    return px


def png(px, size):
    """The pixels scaled up (or down) to size × size, nearest pixel, as a PNG."""
    rows = b""
    for y in range(size):
        row = px[y * N // size]
        rows += b"\0" + b"".join(bytes(row[x * N // size]) for x in range(size))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def main():
    px = draw()
    for name, size in (("32x32.png", 32), ("128x128.png", 128), ("128x128@2x.png", 256), ("icon.png", 512)):
        (OUT / name).write_bytes(png(px, size))
    # Windows: an .ico of PNG images.
    sizes = [16, 32, 48, 64, 128, 256]
    images = [png(px, s) for s in sizes]
    header = struct.pack("<HHH", 0, 1, len(sizes))
    offset = 6 + 16 * len(sizes)
    entries = b""
    for s, data in zip(sizes, images):
        entries += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    (OUT / "icon.ico").write_bytes(header + entries + b"".join(images))
    # macOS: an .icns of PNG images.
    body = b""
    for kind, s in ((b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024)):
        data = png(px, s)
        body += kind + struct.pack(">I", len(data) + 8) + data
    (OUT / "icon.icns").write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)
    print("icons written to", OUT)


main()

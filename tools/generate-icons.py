#!/usr/bin/env python3
"""Draw the original Desk Critter icon and pack it for both native launchers."""

import argparse
import math
import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def draw(size, app_icon):
    shapes = [
        (0.50, 0.62, 0.27, 0.29, (47, 119, 122, 255)),
        (0.50, 0.70, 0.19, 0.17, (255, 230, 164, 255)),
        (0.35, 0.39, 0.14, 0.13, (47, 119, 122, 255)),
        (0.65, 0.39, 0.14, 0.13, (47, 119, 122, 255)),
        (0.35, 0.39, 0.092, 0.088, (255, 248, 226, 255)),
        (0.65, 0.39, 0.092, 0.088, (255, 248, 226, 255)),
        (0.36, 0.40, 0.039, 0.046, (23, 49, 54, 255)),
        (0.64, 0.40, 0.039, 0.046, (23, 49, 54, 255)),
    ]
    pixels = bytearray()
    for row in range(size):
        for column in range(size):
            samples = []
            for dy in (0.125, 0.375, 0.625, 0.875):
                for dx in (0.125, 0.375, 0.625, 0.875):
                    x, y = (column + dx) / size, (row + dy) / size
                    color = (0, 0, 0, 0)
                    if app_icon and math.hypot(max(abs(x - 0.5) - 0.29, 0), max(abs(y - 0.5) - 0.29, 0)) <= 0.16:
                        color = (232, 244, 230, 255)
                    for cx, cy, rx, ry, fill in shapes:
                        if ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2 <= 1:
                            color = fill
                    if color[3]:
                        samples.append(color)
            if samples:
                pixels.extend(round(sum(p[i] for p in samples) / len(samples)) for i in range(3))
                pixels.append(round(len(samples) * 255 / 16))
            else:
                pixels.extend((0, 0, 0, 0))
    return bytes(pixels)


def png(size):
    pixels = draw(size, True)
    row = size * 4
    scanlines = b"".join(b"\0" + pixels[start:start + row] for start in range(0, len(pixels), row))

    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">2I5B", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(scanlines, 9)) + chunk(b"IEND", b""))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--tray", action="store_true")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    if args.tray:
        (ROOT / "assets/icon/tray.rgba").write_bytes(draw(32, False))
    icons = {size: png(size) for size in (16, 32, 48, 128, 256)}
    icns = b""
    for size, name in ((16, b"icp4"), (32, b"icp5"), (128, b"ic07"), (256, b"ic08")):
        data = icons[size]
        icns += name + struct.pack(">I", 8 + len(data)) + data
    (args.output / "DeskCritter.icns").write_bytes(b"icns" + struct.pack(">I", len(icns) + 8) + icns)
    ico = struct.pack("<3H", 0, 1, len(icons))
    offset = 6 + 16 * len(icons)
    for size, data in icons.items():
        ico += struct.pack("<4B2H2I", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    (args.output / "DeskCritter.ico").write_bytes(ico + b"".join(icons.values()))


if __name__ == "__main__":
    main()

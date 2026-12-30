"""Two folders of 8-bit PNGs compared pixel by pixel: pngdiff.py <a> <b>."""
import os
import struct
import sys
import zlib


def read_png(path):
    data = open(path, "rb").read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    at, idat = 8, b""
    while at < len(data):
        length = struct.unpack(">I", data[at:at + 4])[0]
        kind = data[at + 4:at + 8]
        body = data[at + 8:at + 8 + length]
        if kind == b"IHDR":
            width, height, depth, colour, _, _, interlace = struct.unpack(">IIBBBBB", body)
            assert depth == 8 and interlace == 0, (path, depth, interlace)
            channels = {0: 1, 2: 3, 4: 2, 6: 4}[colour]
        elif kind == b"IDAT":
            idat += body
        at += 12 + length
    raw = zlib.decompress(idat)
    stride = width * channels
    rows, previous, at = [], bytearray(stride), 0
    for _ in range(height):
        kind = raw[at]
        row = bytearray(raw[at + 1:at + 1 + stride])
        at += 1 + stride
        for i in range(stride):
            left = row[i - channels] if i >= channels else 0
            up = previous[i]
            corner = previous[i - channels] if i >= channels else 0
            if kind == 1:
                row[i] = (row[i] + left) & 255
            elif kind == 2:
                row[i] = (row[i] + up) & 255
            elif kind == 3:
                row[i] = (row[i] + (left + up) // 2) & 255
            elif kind == 4:
                p = left + up - corner
                pa, pb, pc = abs(p - left), abs(p - up), abs(p - corner)
                row[i] = (row[i] + (left if pa <= pb and pa <= pc else up if pb <= pc else corner)) & 255
        rows.append(row)
        previous = row
    # All as RGBA.
    pixels = []
    for row in rows:
        for x in range(width):
            p = row[x * channels:(x + 1) * channels]
            if channels == 4:
                pixels.append(tuple(p))
            elif channels == 3:
                pixels.append((p[0], p[1], p[2], 255))
            else:
                pixels.append((p[0], p[0], p[0], 255 if channels == 1 else p[1]))
    return width, height, pixels


def main(a, b):
    names = sorted(n for n in os.listdir(a) if n.endswith(".png"))
    same = 0
    for name in names:
        other = os.path.join(b, name)
        if not os.path.exists(other):
            print(f"{name}: missing in {b}")
            continue
        wa, ha, pa = read_png(os.path.join(a, name))
        wb, hb, pb = read_png(other)
        if (wa, ha) != (wb, hb):
            print(f"{name}: sizes {wa}x{ha} and {wb}x{hb}")
            continue
        off, most = 0, 0
        for p, q in zip(pa, pb):
            # Colour under no alpha is not seen.
            if p[3] == 0 and q[3] == 0:
                continue
            d = max(abs(x - y) for x, y in zip(p, q))
            if d:
                off += 1
                most = max(most, d)
        if off:
            print(f"{name}: {off} of {wa * ha} pixels differ, most {most}")
        else:
            same += 1
    print(f"{same} of {len(names)} identical")


main(sys.argv[1], sys.argv[2])

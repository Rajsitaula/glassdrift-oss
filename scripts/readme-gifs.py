"""Build the README's GIFs from frames the tests render with synthetic data.

    $env:GLASSDRIFT_PREVIEWS = "$PWD\\target\\previews"
    cargo test render_readme -- --ignored --test-threads=1
    python scripts/readme-gifs.py

Only the standard library is needed.
"""

import struct
import zlib
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FRAMES = ROOT / "target" / "previews"
OUT = ROOT / "docs" / "previews"


def read_png(path):
    """An 8-bit RGB PNG as (width, height, bytearray)."""
    data = path.read_bytes()
    at, idat = 8, b""
    width = height = 0
    while at < len(data):
        length, kind = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + length]
        if kind == b"IHDR":
            width, height, depth, colour = struct.unpack(">IIBB", body[:10])
            assert depth == 8 and colour in (2, 6), f"{path}: unsupported PNG"
            channels = 3 if colour == 2 else 4
        elif kind == b"IDAT":
            idat += body
        at += 12 + length
    raw = zlib.decompress(idat)
    stride = width * channels
    rows, previous = bytearray(), bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        kind, line = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        for i in range(stride):
            left = line[i - channels] if i >= channels else 0
            up = previous[i]
            corner = previous[i - channels] if i >= channels else 0
            if kind == 1:
                line[i] = (line[i] + left) & 255
            elif kind == 2:
                line[i] = (line[i] + up) & 255
            elif kind == 3:
                line[i] = (line[i] + (left + up) // 2) & 255
            elif kind == 4:
                p = left + up - corner
                a, b, c = abs(p - left), abs(p - up), abs(p - corner)
                near = left if a <= b and a <= c else up if b <= c else corner
                line[i] = (line[i] + near) & 255
        rows += line
        previous = line
    if channels == 4:
        del rows[3::4]
    return width, height, rows


def on_backdrop(width, height, pixels, size=(460, 620), radius=28, top=None):
    """Stands a flyout on a wallpaper-like gradient, bottom aligned."""
    cw, ch = size
    canvas = bytearray()
    for y in range(ch):
        for x in range(cw):
            u, v = x / cw, y / ch
            canvas += bytes(
                (int(38 + 46 * u), int(30 + 26 * (1 - v)), int(72 + 58 * (1 - u * v)))
            )
    left = (cw - width) // 2
    top = ch - height - 30 if top is None else top
    for y in range(height):
        for x in range(width):
            dx = max(radius - x, x - (width - 1 - radius), 0)
            dy = max(radius - y, y - (height - 1 - radius), 0)
            if dx * dx + dy * dy <= radius * radius:
                at, src = ((top + y) * cw + left + x) * 3, (y * width + x) * 3
                canvas[at : at + 3] = pixels[src : src + 3]
    return cw, ch, canvas


def palette_for(frames):
    """256 colours by median cut over every frame."""
    counts = Counter()
    for _, _, p in frames:
        counts.update(zip(p[0::3], p[1::3], p[2::3]))
    boxes = [list(counts.items())]

    def spread(box):
        if len(box) < 2:
            return 0, 0
        ranges = [max(c[i] for c, _ in box) - min(c[i] for c, _ in box) for i in range(3)]
        widest = max(range(3), key=ranges.__getitem__)
        return ranges[widest] * sum(n for _, n in box) ** 0.5, widest

    scores = [spread(boxes[0])]
    while len(boxes) < 256:
        i = max(range(len(boxes)), key=lambda k: scores[k][0])
        if scores[i][0] == 0:
            break
        axis = scores[i][1]
        box = sorted(boxes[i], key=lambda item: item[0][axis])
        half, seen, cut = sum(n for _, n in box) / 2, 0, 1
        for cut, (_, n) in enumerate(box, 1):
            seen += n
            if seen >= half:
                break
        cut = min(max(cut, 1), len(box) - 1)
        boxes[i], new = box[:cut], box[cut:]
        boxes.append(new)
        scores[i] = spread(boxes[i])
        scores.append(spread(new))
    colours, lookup = [], {}
    for index, box in enumerate(boxes):
        total = sum(n for _, n in box)
        colours.append(tuple(round(sum(c[i] * n for c, n in box) / total) for i in range(3)))
        for colour, _ in box:
            lookup[colour] = index
    return colours, lookup


def lzw(indices):
    clear, end = 256, 257
    out, bits, held = bytearray(), 0, 0
    table, next_code, size = {}, 258, 9

    def emit(code):
        nonlocal bits, held
        held |= code << bits
        bits += size
        while bits >= 8:
            out.append(held & 255)
            held >>= 8
            bits -= 8

    emit(clear)
    prefix = indices[0]
    for value in indices[1:]:
        key = (prefix, value)
        if key in table:
            prefix = table[key]
            continue
        emit(prefix)
        if next_code < 4096:
            table[key] = next_code
            if next_code == 1 << size and size < 12:
                size += 1
            next_code += 1
        else:
            emit(clear)
            table, next_code, size = {}, 258, 9
        prefix = value
    emit(prefix)
    emit(end)
    if bits:
        out.append(held & 255)
    return out


def write_gif(path, frames, delay):
    width, height, _ = frames[0]
    colours, lookup = palette_for(frames)
    data = bytearray(b"GIF89a" + struct.pack("<HHBBB", width, height, 0xF7, 0, 0))
    for i in range(256):
        data += bytes(colours[i] if i < len(colours) else (0, 0, 0))
    data += b"!\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00"
    for w, h, p in frames:
        assert (w, h) == (width, height)
        indices = [lookup[c] for c in zip(p[0::3], p[1::3], p[2::3])]
        data += b"!\xf9\x04\x04" + struct.pack("<H", delay) + b"\x00\x00"
        data += b"," + struct.pack("<HHHHB", 0, 0, width, height, 0) + b"\x08"
        stream = lzw(indices)
        for at in range(0, len(stream), 255):
            block = stream[at : at + 255]
            data.append(len(block))
            data += block
        data += b"\x00"
    data += b";"
    path.write_bytes(data)
    print(f"{path.relative_to(ROOT)}: {len(frames)} frames, {len(data) // 1024} KB")


def main():
    quick = [on_backdrop(*read_png(FRAMES / f"readme-quick-{i}.png")) for i in range(5)]
    write_gif(OUT / "quick-settings.gif", quick, 180)
    # The bar stays where it is while the results open below it.
    search = [
        on_backdrop(*read_png(FRAMES / f"readme-search-{i}.png"), (660, 478), 30, 30)
        for i in range(4)
    ]
    write_gif(OUT / "search.gif", search, 140)
    themes = [read_png(FRAMES / f"readme-theme-{i}.png") for i in range(6)]
    write_gif(OUT / "themes.gif", themes, 150)
    gallery = [read_png(FRAMES / f"readme-gallery-{i}.png") for i in range(5)]
    write_gif(OUT / "widget-library.gif", gallery, 180)
    lists = [on_backdrop(*read_png(FRAMES / f"readme-list-{i}.png")) for i in range(6)]
    write_gif(OUT / "todos-notes.gif", lists, 110)
    # Only the band the dock sits in; the rest of the frame is empty backdrop.
    dock = [
        (w, 150, p[225 * w * 3 : 375 * w * 3])
        for w, _, p in map(read_png, sorted((FRAMES / "dock").glob("*.png")))
    ]
    if dock:
        write_gif(OUT / "dock-complete-in-motion.gif", dock, 120)


if __name__ == "__main__":
    main()

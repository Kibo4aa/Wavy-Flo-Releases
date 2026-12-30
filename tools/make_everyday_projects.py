"""Projects like those people make, for measuring what an ordinary computer has to do for them
(--render-benchmark <project> --lanes; make_heavy_projects.py has the heavy ones).

python -I tools/make_everyday_projects.py <out folder>
writes five of 1920 x 1080, 30 fps, 150 frames, motion blur on:
  lirik       a lyric video: a noise for the background, five lines with glow and shadow coming in, vignette, grain
  slideshow   four photographs slowly closing in, blurred into one another, under a look of colours, a caption
  judul       a title in three parts with a glow, a sweep of light and a displacement
  infografis  thirty stroked and filled shapes growing, twelve numbers
  edit        pictures shaken, zoomed and split in colours to a beat, a bloom over all, an outlined text
"""
import json
import math
import os
import random
import struct
import sys
import zlib

random.seed(11)
OUT = [0.16, 1, 0.3, 1]


def keys(*points):
    """(frame, value) each; between two of them it slows down."""
    return [{"time": t, "value": v, "easing": "custom", "bezier": OUT, "continuous": True, "absoluteHandles": False} for t, v in points]


def prop(v, *points):
    return {"value": v, "keyframes": keys(*points)}


def layer(name, kind, start=0, length=150, effects=None, curves=None, props=None, **more):
    """effects: name -> settings. curves: "Effect/setting" -> (frame, value) points."""
    effects = effects or {}
    l = {
        "id": name, "name": name, "type": kind, "startFrame": start, "duration": length, "motionBlur": True,
        "appliedEffects": {e: True for e in effects}, "surfaceEffects": effects, "effectOrder": [],
        "extraCurves": [{"id": k, "curve": {"value": points[0][1], "keyframes": keys(*points)}} for k, points in (curves or {}).items()],
        "properties": {"positionX": prop(960), "positionY": prop(540), **(props or {})},
    }
    l.update(more)
    return l


def main(layers):
    return {"format": "wavy-flo", "version": 1, "composition": {"width": 1920, "height": 1080, "fps": 30, "duration": 150}, "background": "#101018", "motionBlur": True, "layers": layers}


def photograph(w, h, seed):
    """A picture with slopes, soft discs and grain, as PNG: compresses about as badly as a photograph."""
    r = random.Random(seed)
    discs = [(r.uniform(0, w), r.uniform(0, h), r.uniform(80, 420), [r.uniform(-70, 110) for _ in range(3)]) for _ in range(9)]
    tone = [r.uniform(30, 120) for _ in range(3)]
    noise = [r.randint(-7, 7) for _ in range(4099)]
    rows, step = [], 4
    for y in range(0, h, step):
        coarse = []
        for x in range(0, w + step, step):
            c = [tone[0] + 60 * x / w, tone[1] + 50 * y / h, tone[2] + 40 * (1 - y / h)]
            for dx, dy, size, by in discs:
                near = 1 - math.hypot(x - dx, y - dy) / size
                if near > 0:
                    near *= near * (3 - 2 * near)
                    c = [a + b * near for a, b in zip(c, by)]
            coarse.append(c)
        for k in range(step):
            if len(rows) == h:
                break
            line = bytearray(b"\0")
            for x in range(w):
                c = coarse[x // step]
                n = noise[(x * 7 + (y + k) * 131) % 4099]
                line += bytes(max(0, min(255, int(v + n))) for v in c)
            rows.append(bytes(line))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    import base64
    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(b"".join(rows), 6)) + chunk(b"IEND", b"")
    return "data:image/png;base64," + base64.b64encode(data).decode("ascii")


def text(name, words, size, x, y, start=0, length=150, colour="#ffffff", **more):
    props = more.pop("props", {})
    props = {"positionX": prop(x), "positionY": prop(y), **props}
    return layer(name, "text", start, length, props=props, text=words, fontSize=size, fontFamily="Arial", textColor=colour, fillColor=colour, **more)


def lyrics():
    lines = ["AKU BERDIRI DI SINI", "MENATAP LANGIT PAGI", "SAMPAI LAGU INI HABIS", "KITA TERBANG LAGI", "TANPA TAKUT JATUH"]
    layers = [layer("Suasana", "effect", effects={"Vignette": {"amount": 35, "size": 70, "softness": 80}, "Film Grain": {"amount": 6, "size": 1.4, "animated": 1, "rate": 24}})]
    for i, words in enumerate(lines):
        t = i * 28
        props = {"scaleX": prop(1, (0, 1.4), (14, 1)), "scaleY": prop(1, (0, 1.4), (14, 1)), "opacity": prop(1, (0, 0), (8, 1), (30, 1), (38, 0)), "positionY": prop(540, (0, 620), (16, 540))}
        layers.append(text(f"Lirik {i + 1}", words, 110, 960, 540, t, 39, glow=22, shadow=10, props=props))
    layers.append(text("Judul lagu", "Wavy Flo - Langit Pagi", 34, 960, 980, props={"opacity": prop(0.8)}))
    layers.append(layer("Kabut", "fill", effects={"Fractal Noise": {"scale": 220, "contrast": 120, "speed": 0.4}, "Duotone": {"dark": "#140c2e", "light": "#5b6fc4"}}, fillColor="#ff202040"))
    return layers


def slideshow(pictures):
    layers = [
        text("Keterangan", "Liburan 2026", 72, 960, 940, shadow=12, props={"positionX": prop(960, (0, 700), (24, 960))}),
        layer("Warna", "effect", effects={"Cinematic Bars": {"aspect": 0}, "Duotone": {"amount": 30}, "Vignette": {"amount": 30, "size": 76, "softness": 70}}),
    ]
    for i, data in enumerate(pictures):
        t = i * 36
        props = {"positionX": prop(960), "positionY": prop(540), "scaleX": prop(1, (0, 1.05), (54, 1.18)), "scaleY": prop(1, (0, 1.05), (54, 1.18)), "opacity": prop(1, (0, 0), (12, 1))}
        layers.append(layer(f"Foto {4 - i}", "image", t, 54, effects={"Gaussian Blur": {"radius": 0, "repeatEdge": 1}}, curves={"Gaussian Blur/radius": [(0, 30), (12, 0), (42, 0), (54, 30)]}, props=props, imageData=data))
    return layers


def title():
    glow = {"Advanced Glow": {"radius": 40, "threshold": 30, "intensity": 0.9}}
    return [
        text("Kecil", "SEBUAH FILM PENDEK", 40, 960, 380, glow=10, props={"opacity": prop(1, (0, 0), (20, 1))}),
        text("Besar", "WAVY FLO", 260, 960, 560, effects={**glow, "Light Sweep": {}, "RGB Split": {"amount": 6, "angle": 20}}, props={"scaleX": prop(1, (0, 1.8), (30, 1)), "scaleY": prop(1, (0, 1.8), (30, 1)), "rotation": prop(0, (0, -8), (30, 0))}, bold=True),
        text("Bawah", "segera tayang", 64, 960, 760, effects={"Turbulent Displace": {"amount": 40, "size": 60}}, curves={"Turbulent Displace/amount": [(0, 160), (60, 0)]}, props={"positionY": prop(760, (0, 860), (30, 760))}),
        layer("Latar", "fill", effects={"Gradient Ramp": {}}, fillColor="#ff101028"),
    ]


def chart():
    layers = []
    for i in range(12):
        layers.append(text(f"Angka {i + 1}", str(random.randint(12, 98)) + "%", 44, 190 + 140 * i, 900, props={"opacity": prop(1, (i * 3, 0), (i * 3 + 14, 1))}))
    for i in range(30):
        kind = ("rect", "circle", "star")[i % 3]
        w = random.uniform(60, 190)
        x, y = 150 + (i % 10) * 180, 220 + (i // 10) * 210
        props = {"positionX": prop(x), "positionY": prop(y, (0, y + 300), (12 + i, y)), "shapeWidth": prop(w), "shapeHeight": prop(w, (0, 4), (20 + i, w)), "rotation": prop(0, (0, -40), (30 + i, 0))}
        layers.append(layer(f"Bentuk {i + 1}", "shape", props=props, shapeKind=kind, fillColor="#ff%02x%02x%02x" % tuple(random.randint(70, 250) for _ in range(3)), strokeWidth=5.0 if i % 2 else 0.0, strokeColor="#ffffff"))
    return layers


def edit(pictures):
    layers = [
        text("Teks", "NEVER STOP", 190, 960, 540, bold=True, strokeWidth=6.0, strokeColor="#000000", effects={"RGB Split": {"amount": 10, "angle": 0}}, props={"scaleX": prop(1, (0, 2.4), (10, 1)), "scaleY": prop(1, (0, 2.4), (10, 1))}),
        layer("Cahaya", "effect", effects={"Soft Bloom": {"threshold": 55, "radius": 30, "intensity": 80}}),
        layer("Guncang", "effect", effects={"Shake": {"mirror": 1}, "Zoom Blur": {"amount": 0}}, curves={"Zoom Blur/amount": [(0, 60), (12, 0), (49, 0), (50, 60), (62, 0), (99, 0), (100, 60), (112, 0)]}),
    ]
    for i, data in enumerate(pictures):
        props = {"positionX": prop(960), "positionY": prop(540), "scaleX": prop(1, (0, 1.5), (18, 1.1)), "scaleY": prop(1, (0, 1.5), (18, 1.1)), "rotation": prop(0, (0, 9), (18, 0))}
        layers.append(layer(f"Klip {i + 1}", "image", i * 50, 50, props=props, imageData=data))
    return layers


out = sys.argv[1] if len(sys.argv) > 1 else "."
os.makedirs(out, exist_ok=True)
photographs = [photograph(1920, 1080, seed) for seed in (1, 2, 3, 4)]
for name, layers in (("lirik", lyrics()), ("slideshow", slideshow(photographs)), ("judul", title()), ("infografis", chart()), ("edit", edit(photographs[1:]))):
    json.dump(main(layers), open(os.path.join(out, name + ".wavyflo"), "w", encoding="utf-8"))
print("written to", out)

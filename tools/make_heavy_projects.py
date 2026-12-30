"""Heavy projects for --render-benchmark: many layers and stacked effects.

python -I tools/make_heavy_projects.py <out folder>
writes many-1000 (500 texts and 500 shapes, a third with glow, blur or shadow), many-1000-plain
(the same without), many-1000-stroked (the shapes stroked inside, outside and centred), stack-1 and
stack-6 (a title with thirteen effects, once and six times), stack-and-300, pictures-60 (plain pictures
moving, a shape over each: what a slideshow or a video costs) and big-shapes-200 (shapes too large to be
drawn apart, half of them in a gradient).
"""
import base64
import json
import os
import random
import struct
import sys
import zlib

random.seed(7)


def prop(v, keys=None):
    return {"value": v, "keyframes": keys or []}


def moving(a, b, t1=0, t2=150):
    return [{"time": t1, "value": a, "easing": "linear"}, {"time": t2, "value": b, "easing": "linear"}]


def colour():
    return "#%02x%02x%02x" % (random.randint(40, 255), random.randint(40, 255), random.randint(40, 255))


def main(layers, frames=150):
    return {"format": "wavy-flo", "composition": {"width": 1920, "height": 1080, "fps": 30, "duration": frames}, "background": "#101018", "layers": layers}


def many(n, effects=True):
    layers = []
    for i in range(n):
        x, y = random.uniform(40, 1880), random.uniform(40, 1040)
        props = {"positionX": prop(x), "positionY": prop(y)}
        if random.random() < 0.25:
            props["positionX"] = prop(x, moving(x, x + random.uniform(-200, 200)))
        if random.random() < 0.1:
            props["rotation"] = prop(0, moving(0, random.uniform(-180, 180)))
        if i % 2 == 0:
            l = {"id": f"L{i}", "name": f"Text {i}", "type": "text", "duration": 150, "text": random.choice(["WAVY", "FLO", "MV", "LOVE", "STAR"]),
                 "fontSize": random.randint(30, 80), "fontFamily": "Arial", "textColor": colour()}
        else:
            kind = random.choice(["rect", "circle", "star"])
            w = random.uniform(30, 120)
            l = {"id": f"L{i}", "name": f"Shape {i}", "type": kind, "duration": 150, "color": colour()}
            props["shapeWidth"] = prop(w)
            props["shapeHeight"] = prop(w * random.uniform(0.6, 1.4))
        l.update({"appliedEffects": {}, "surfaceEffects": {}, "effectOrder": [], "properties": props})
        if effects:
            r = random.random()
            if r < 0.3:
                l["glow"] = random.uniform(8, 30)
            elif r < 0.5:
                l["blur"] = random.uniform(2, 8)
            elif r < 0.6:
                l["shadow"] = random.uniform(5, 15)
        layers.append(l)
    return layers


STACK = ["Tint", "RGB Split", "Inner Glow", "Bevel Edges", "Satin", "Light Sweep", "Noise", "Turbulent Noise", "Vignette", "Scanlines"]


def stacked(count_layers=1, effects=STACK, built_in=True):
    layers = []
    for i in range(count_layers):
        props = {"positionX": prop(960, moving(860, 1060)), "positionY": prop(540 + (i - count_layers / 2) * 120)}
        l = {"id": f"S{i}", "name": f"Stacked {i}", "type": "text", "duration": 150, "text": "WAVY FLO", "fontSize": 160, "fontFamily": "Arial",
             "textColor": "#ffd060", "appliedEffects": {e: True for e in effects}, "surfaceEffects": {e: {} for e in effects}, "effectOrder": [], "properties": props}
        if built_in:
            l.update({"glow": 25, "shadow": 12, "blur": 1.5})
        layers.append(l)
    return layers


out = sys.argv[1] if len(sys.argv) > 1 else "."
os.makedirs(out, exist_ok=True)


def write(name, project):
    json.dump(project, open(os.path.join(out, name + ".wavyflo"), "w", encoding="utf-8"))


def stroked(layers):
    n = 0
    for l in layers:
        if l.get("type") in ("rect", "circle", "star"):
            l.update({"strokeWidth": 4.0, "strokeMode": n % 3, "strokeColor": "#ffffff"})
            n += 1
    return layers


write("many-1000", main(many(1000)))
plain = many(1000, effects=False)
write("many-1000-plain", main(plain))
write("many-1000-stroked", main(stroked(json.loads(json.dumps(plain)))))
write("stack-1", main(stacked(1)))
write("stack-6", main(stacked(6)))
write("stack-and-300", main(stacked(1) + many(300)))


def png(w, h, tone):
    """A picture w x h: two slopes of colour, opaque."""
    rows = b"".join(b"\0" + b"".join(bytes(((x * 255 // w + tone) % 256, y * 255 // h, tone)) for x in range(w)) for y in range(h))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b"")
    return "data:image/png;base64," + base64.b64encode(data).decode("ascii")


def layer(i, name, kind, props, **more):
    l = {"id": f"P{i}", "name": f"{name} {i}", "type": kind, "duration": 150, "appliedEffects": {}, "surfaceEffects": {}, "effectOrder": [], "properties": props}
    l.update(more)
    return l


def pictures(n):
    made = [png(1280, 720, 40), png(640, 360, 120), png(1920, 1080, 200)]
    layers = []
    for i in range(n):
        x, y = random.uniform(300, 1620), random.uniform(200, 880)
        layers.append(layer(2 * i, "Shape", random.choice(["rect", "circle", "star"]), {"positionX": prop(x), "positionY": prop(y), "shapeWidth": prop(90), "shapeHeight": prop(90)}, fillColor=colour()))
        layers.append(layer(2 * i + 1, "Picture", "image", {"positionX": prop(x, moving(x, x + random.uniform(-200, 200))), "positionY": prop(y)}, imageData=made[i % 3]))
    return layers


def big_shapes(n):
    layers = []
    for i in range(n):
        x, y, w = random.uniform(300, 1620), random.uniform(200, 880), random.uniform(350, 900)
        props = {"positionX": prop(x, moving(x, x + random.uniform(-200, 200))), "positionY": prop(y), "shapeWidth": prop(w), "shapeHeight": prop(w * random.uniform(0.6, 1.2))}
        l = layer(i, "Shape", random.choice(["rect", "circle", "star"]), props, fillColor=colour())
        if i % 2:
            l["appliedEffects"] = {"Gradient": True}
            l["surfaceEffects"] = {"Gradient": {"start": colour(), "end": colour(), "angle": random.uniform(0, 360)}}
        layers.append(l)
    return layers


write("pictures-60", main(pictures(60)))
write("big-shapes-200", main(big_shapes(200)))
print("written to", out)

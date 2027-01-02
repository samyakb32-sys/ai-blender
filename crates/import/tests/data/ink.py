"""Grease pencil drawings, and what Blender says of their strokes.

blender -b --factory-startup -P ink.py -- ink4      then, with the module bpy of 5.3:
python ink.py ink4 tell                             python ink.py ink5

The numbers for the older file are what Blender 5.3 makes of it.
"""

import json
import math
import os
import sys

import bpy

HERE = os.path.dirname(os.path.abspath(__file__))
OLD = bpy.app.version < (4, 3)


def material(name, line=None, fill=None):
    m = bpy.data.materials.new(name)
    if not m.grease_pencil:
        bpy.data.materials.create_gpencil_data(m)
    g = m.grease_pencil
    g.show_stroke, g.show_fill = line is not None, fill is not None
    g.color = line or (0, 0, 0, 1)
    g.fill_color = fill or (0, 0, 0, 1)
    return m


def drawing(name, at, *mats):
    if OLD:
        d = bpy.data.grease_pencils.new(name)
    else:
        d = bpy.data.grease_pencils.new(name)
    o = bpy.data.objects.new(name, d)
    bpy.context.scene.collection.objects.link(o)
    o.location = at
    for m in mats:
        d.materials.append(m)
    return o


def layer(o, name):
    new = o.data.layers.new(name, set_active=True)
    return new


def draw(
    frame,
    points,
    wide=0.05,
    material=0,
    closed=False,
    fill=False,
    press=None,
    color=None,
):
    """A stroke; `wide` is half its width."""
    press = press or [1] * len(points)
    if OLD:
        s = frame.strokes.new()
        s.display_mode = "3DSPACE"
        s.points.add(len(points))
        s.line_width = round(wide * 2000)
        s.use_cyclic = closed
        for p, q, k in zip(s.points, points, press, strict=True):
            p.co, p.pressure, p.strength = q, k, 1
            if color:
                p.vertex_color = color
    else:
        frame.drawing.add_strokes([len(points)])
        s = frame.drawing.strokes[-1]
        s.cyclic = closed
        if fill:
            s.fill_id = len(frame.drawing.strokes)
            s.hide_stroke = fill == "only"
        for p, q, k in zip(s.points, points, press, strict=True):
            p.position, p.radius, p.opacity = q, wide * k, 1
            if color:
                p.vertex_color = color
    s.material_index = material
    return s


def circle(r, x=0, z=0, n=32):
    return [
        (x + r * math.cos(i * math.tau / n), 0, z + r * math.sin(i * math.tau / n))
        for i in range(n)
    ]


def make():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    black = material("Pen", (0, 0, 0, 1))
    red = material("Red", (0.8, 0.05, 0.03, 1))
    sun = material("Sun", None, (1, 0.7, 0.1, 1))
    both = material("Both", (0.1, 0.1, 0.5, 1), (0.3, 0.6, 1, 0.5))

    o = drawing("waves", (0, 0, 0), black, red)
    f = layer(o, "Lines").frames.new(1)
    for k in range(3):
        line = [(i * 0.1 - 1, 0, 0.5 * k + 0.2 * math.sin(i * 0.6)) for i in range(21)]
        draw(
            f,
            line,
            0.04,
            k % 2,
            press=[0.3 + 0.7 * math.sin(i * math.pi / 20) for i in range(21)],
        )

    o = drawing("disc", (4, 0, 0), sun, both)
    f = layer(o, "Fills").frames.new(1)
    draw(f, circle(1), 0.03, 0, True, "only")
    draw(f, circle(0.5, 0.4, 0.3), 0.03, 1, True, True)

    o = drawing("turned", (8, 0, 0), black)
    o.rotation_euler = (0.3, 0.2, 1.0)
    o.scale = (1.5, 1.5, 1.5)
    top = layer(o, "Moved")
    setattr(top, "location" if OLD else "translation", (0.2, 0, 0.5))
    top.rotation = (0, 0.5, 0)
    draw(top.frames.new(1), [(-1, 0, 0), (1, 0, 0), (1, 0, 1)], 0.1)
    under = layer(o, "Hidden")
    draw(under.frames.new(1), circle(3), 0.1)
    under.hide = True

    o = drawing("spring", (12, 0, 0), red)
    f = layer(o, "Lines").frames.new(1)
    draw(f, [(math.cos(i * 0.4), math.sin(i * 0.4), i * 0.02) for i in range(60)], 0.05)

    o = drawing("moving", (16, 0, 0), black, sun)
    a = layer(o, "Ball")
    for k in range(4):
        draw(a.frames.new(1 + k * 5), circle(0.4, k * 0.5, k * 0.2), 0.03, 0, True)
    b = layer(o, "Floor")
    draw(b.frames.new(6), [(-1, 0, -0.5), (2, 0, -0.5)], 0.02)

    o = drawing("tinted", (20, 0, 0), black)
    top = layer(o, "Lines")
    top.opacity = 0.5
    draw(top.frames.new(1), [(-1, 0, 0), (1, 0, 0)], 0.1, color=(0, 1, 0, 1))
    bpy.context.scene.frame_end = 20


def tell(name):
    out = {}
    for o in bpy.data.objects:
        frames = sorted({f.frame_number for x in o.data.layers for f in x.frames} | {1})
        m = o.matrix_world
        grow = abs(m.determinant()) ** (1 / 3)
        rows = []
        for at in frames:
            strokes = []
            for x in o.data.layers:
                if x.hide:
                    continue
                now = [f for f in x.frames if f.frame_number <= at]
                if not now:
                    continue
                for s in max(now, key=lambda f: f.frame_number).drawing.strokes:
                    to = m @ x.matrix_local
                    strokes.append(
                        {
                            "line": not s.hide_stroke,
                            "fill": s.fill_id != 0,
                            "p": [
                                [round(v, 5) for v in to @ p.position]
                                + [round(p.radius * grow, 5)]
                                for p in s.points
                            ],
                        }
                    )
            rows.append([at, strokes])
        out[o.name] = rows
    with open(os.path.join(HERE, name + ".json"), "w") as f:
        json.dump(out, f, separators=(",", ":"))


name = [a for a in sys.argv if a.startswith("ink") and not a.endswith(".py")][-1]
path = os.path.join(HERE, name + ".blend")
if sys.argv[-1] == "tell":
    bpy.ops.wm.open_mainfile(filepath=path)
else:
    make()
    bpy.context.view_layer.update()
    bpy.ops.wm.save_as_mainfile(filepath=path, compress=True)
if not OLD:
    bpy.context.view_layer.update()
    tell(name)

"""A shelf with a vase of curved surfaces, slime that drips, and a cat drawn with a pen.

The vase is a NURBS surface, the slime is metaballs that melt together as they move, and the
drawing is grease pencil: areas of colour, lines with pressure, and a tail that is drawn anew.

blender -b --factory-startup -P sketch_shelf.py         (Blender 4.0)
"""

import math
import os

import bpy

bpy.ops.wm.read_factory_settings(use_empty=True)
HERE = os.path.dirname(os.path.abspath(__file__))
scene = bpy.context.scene
scene.render.fps = 24
scene.frame_start, scene.frame_end = 1, 48
scene.render.resolution_x, scene.render.resolution_y = 960, 720


def paint(name, color, rough=0.5):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*color, 1)
    b.inputs["Roughness"].default_value = rough
    return m


def add(name, data, at, mat=None):
    o = bpy.data.objects.new(name, data)
    scene.collection.objects.link(o)
    o.location = at
    if mat:
        data.materials.append(mat)
    return o


def box(name, size, at, mat):
    bpy.ops.mesh.primitive_cube_add(size=1, location=at)
    o = bpy.context.object
    o.name, o.scale = name, size
    o.data.materials.append(mat)


box("shelf", (3.4, 1.2, 0.1), (0, 0, -0.05), paint("wood", (0.35, 0.17, 0.07)))
box("wall", (6, 0.1, 4), (0, 0.7, 1), paint("plaster", (0.55, 0.62, 0.6), 0.9))
box(
    "paper",
    (1.3, 0.02, 1.3),
    (0.72, 0.6, 0.95),
    paint("paper", (0.85, 0.82, 0.74), 0.9),
)

# The vase: rings of eight points, as a surface.
rings = [
    (0.16, 0),
    (0.3, 0.06),
    (0.36, 0.3),
    (0.2, 0.6),
    (0.1, 0.8),
    (0.13, 0.95),
    (0.22, 1.05),
]
c = bpy.data.curves.new("vase", "SURFACE")
c.dimensions = "3D"
c.resolution_u = c.resolution_v = 8
for r, z in rings:
    s = c.splines.new("NURBS")
    s.points.add(7)
    for i, p in enumerate(s.points):
        a = i * math.tau / 8
        p.co = (r * math.cos(a), r * math.sin(a), z, 1)
vase = add("vase", c, (-1.15, 0, 0), paint("glaze", (0.05, 0.2, 0.42), 0.15))
bpy.context.view_layer.objects.active = vase
vase.select_set(True)
bpy.ops.object.mode_set(mode="EDIT")
bpy.ops.curve.select_all(action="SELECT")
bpy.ops.curve.make_segment()
bpy.ops.object.mode_set(mode="OBJECT")
s = c.splines[0]
# The side with eight points goes round.
if s.point_count_u == 8:
    s.use_cyclic_u, s.use_endpoint_v = True, True
else:
    s.use_cyclic_v, s.use_endpoint_u = True, True
s.order_u, s.order_v = 4, 4
for p in c.splines:
    p.use_smooth = True

# Slime that drips from a hook onto a heap.
slime = paint("slime", (0.12, 0.6, 0.08), 0.12)
m = bpy.data.metaballs.new("slime")
m.resolution, m.render_resolution, m.threshold = 0.05, 0.05, 0.5
for x, y, z, r in (
    (0, 0, 0.1, 0.34),
    (0.2, 0.05, 0.05, 0.25),
    (-0.2, -0.05, 0.05, 0.28),
):
    e = m.elements.new()
    e.co, e.radius = (x, y, z), r
add("slime", m, (-0.33, -0.1, 0), slime)
for i, (x, start) in enumerate(((0.02, 1), (-0.1, 13), (0.12, 25))):
    d = bpy.data.metaballs.new("slime")
    d.elements.new().radius = 0.17
    o = add(f"slime.{i + 1:03}", d, (-0.33 + x, -0.1, 1.5), slime)
    for f, z in ((start, 1.5), (start + 8, 1.1), (start + 20, 0.15)):
        o.location.z = z
        o.keyframe_insert("location", index=2, frame=f)


def ink(name, line=None, fill=None):
    m = bpy.data.materials.new(name)
    bpy.data.materials.create_gpencil_data(m)
    g = m.grease_pencil
    g.show_stroke, g.show_fill = line is not None, fill is not None
    g.color, g.fill_color = line or (0, 0, 0, 1), fill or (0, 0, 0, 1)
    return m


d = bpy.data.grease_pencils.new("cat")
cat = add("cat", d, (0.72, 0.57, 0.9))
cat.use_grease_pencil_lights = False
for x in (
    ink("pen", (0.02, 0.015, 0.03, 1)),
    ink("fur", None, (0.85, 0.3, 0.05, 1)),
    ink("sun", None, (1, 0.72, 0.15, 1)),
    ink("grass", (0.1, 0.4, 0.12, 1)),
    ink("pink", None, (0.9, 0.3, 0.35, 1)),
):
    d.materials.append(x)


def draw(frame, points, wide, mat, closed=False, thin=False):
    s = frame.strokes.new()
    s.display_mode, s.material_index, s.use_cyclic = "3DSPACE", mat, closed
    s.line_width = round(wide * 2000)
    s.points.add(len(points))
    n = len(points) - 1
    for i, (p, (x, z)) in enumerate(zip(s.points, points, strict=True)):
        p.co, p.strength = (x, 0, z), 1
        p.pressure = 0.25 + 0.75 * math.sin(math.pi * i / n) if thin else 1


def blob(x, z, a, b, turn=0, n=40):
    out = []
    for i in range(n):
        u, v = a * math.cos(i * math.tau / n), b * math.sin(i * math.tau / n)
        c, s = math.cos(turn), math.sin(turn)
        out.append((x + u * c - v * s, z + u * s + v * c))
    return out


def layer(name, lit=False):
    new = d.layers.new(name, set_active=True)
    new.use_lights = lit
    return new


back = layer("back").frames.new(1)
draw(back, blob(0.38, 0.42, 0.12, 0.12), 0.01, 2, True)
for i in range(8):
    a = i * math.tau / 8
    ray = [
        (0.38 + r * math.cos(a), 0.42 + r * math.sin(a))
        for r in (0.15, 0.17, 0.19, 0.21)
    ]
    draw(back, ray, 0.009, 0, thin=True)
for i in range(30):
    x = -0.55 + i * 0.037
    blade = [
        (x, -0.5),
        (x + 0.008, -0.42),
        (x + 0.03 * math.sin(i * 2.4), -0.36 - 0.03 * (i % 3)),
    ]
    draw(back, blade, 0.008, 3, thin=True)

tail = layer("tail")
for k in range(8):
    swing = 0.13 * math.sin(k * math.tau / 8)
    line = [
        (0.16 + 0.2 * math.sin(t * 1.5) + swing * t * t, -0.38 + 0.5 * t)
        for t in (i / 14 for i in range(15))
    ]
    f = tail.frames.new(1 + k * 6)
    draw(f, line, 0.035, 0)
    draw(f, line[:-1], 0.022, 4)
    s = f.strokes[-1]
    s.material_index = 0
    for p in s.points:
        p.vertex_color = (0.85, 0.3, 0.05, 1)

body = layer("body").frames.new(1)
for shape in (
    blob(-0.05, -0.22, 0.2, 0.25),
    [(-0.24, 0.12), (-0.25, 0.37), (-0.1, 0.24)],
    [(0.14, 0.12), (0.15, 0.37), (0.0, 0.24)],
    blob(-0.05, 0.12, 0.2, 0.16),
):
    draw(body, shape, 0.01, 1, True)
    draw(body, shape, 0.011, 0, True)
for x in (-0.12, 0.02):
    draw(body, blob(x, 0.14, 0.018, 0.034, n=16), 0.012, 0, True)
draw(body, [(-0.075, 0.085), (-0.025, 0.085), (-0.05, 0.06)], 0.005, 4, True)
draw(
    body,
    [(-0.1, 0.03), (-0.075, 0.02), (-0.05, 0.055), (-0.025, 0.02), (0, 0.03)],
    0.006,
    0,
)
for side in (-1, 1):
    for k in range(3):
        x, z = -0.05 + side * 0.1, 0.07 - k * 0.022
        line = [
            (x + side * t * 0.19, z + (0.03 - k * 0.03) * t) for t in (0, 0.3, 0.6, 1)
        ]
        draw(body, line, 0.005, 0, thin=True)
for x in (-0.14, 0.04):
    draw(body, blob(x, -0.43, 0.075, 0.045), 0.01, 1, True)
    draw(body, blob(x, -0.43, 0.075, 0.045), 0.01, 0, True)

lamp = bpy.data.lights.new("lamp", "AREA")
lamp.energy, lamp.size = 110, 1.5
o = add("lamp", lamp, (-1.8, -2.6, 3.2))
o.rotation_euler = (math.radians(42), 0, math.radians(-32))
cam = bpy.data.cameras.new("Camera")
cam.lens = 42
o = add("Camera", cam, (0.0, -4.3, 1.15))
o.rotation_euler = (math.radians(86), 0, 0)
scene.camera = o
world = bpy.data.worlds.new("world")
world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (0.35, 0.38, 0.42, 1)
scene.world = world

bpy.context.view_layer.update()
bpy.ops.wm.save_as_mainfile(
    filepath=os.path.join(HERE, "sketch_shelf.blend"), compress=True
)

"""Metaballs and curved surfaces (NURBS), and what Blender makes of them.

blender -b --factory-startup -P blobs.py -- blobs4      (or python with the module bpy)
"""

import json
import os
import sys

import bpy

bpy.ops.wm.read_factory_settings(use_empty=True)
HERE = os.path.dirname(os.path.abspath(__file__))
KINDS = []
at = 0


def placed(o, name):
    global at
    o.name = name
    o.location = (at * 7, 0, 0)
    at += 1
    KINDS.append(name)
    return o


def blob(name, *parts, threshold=0.6, fine=0.12):
    m = bpy.data.metaballs.new(name)
    m.resolution = m.render_resolution = fine
    m.threshold = threshold
    o = bpy.data.objects.new(name, m)
    bpy.context.scene.collection.objects.link(o)
    for kind, co, k in parts:
        e = m.elements.new(type=kind)
        e.co = co
        for a, b in k.items():
            setattr(e, a, b)
    return placed(o, name)


o = (0, 0, 0)
blob("ball", ("BALL", o, {}))
blob("firm", ("BALL", o, {"stiffness": 5}), threshold=0.3)
blob("soft", ("BALL", o, {"stiffness": 1, "radius": 1.5}), threshold=0.2)
blob("capsule", ("CAPSULE", o, {"size_x": 1.2, "radius": 1}))
blob("plane", ("PLANE", o, {"size_x": 1.2, "size_y": 0.7, "radius": 1}))
blob(
    "ellipsoid",
    ("ELLIPSOID", o, {"size_x": 1.2, "size_y": 0.7, "size_z": 0.5, "radius": 1.5}),
)
blob("cube", ("CUBE", o, {"size_x": 0.6, "size_y": 0.7, "size_z": 0.5, "radius": 1}))
blob("pair", ("BALL", (-0.8, 0, 0), {}), ("BALL", (0.9, 0.2, 0.1), {"radius": 1.6}))
blob(
    "bite",
    ("BALL", o, {}),
    ("BALL", (0.9, 0, 0), {"radius": 1.3, "use_negative": True}),
)
blob(
    "turned",
    ("CAPSULE", o, {"size_x": 1.2, "radius": 1, "rotation": (0.8, 0.2, 0.5, 0.3)}),
)
blob("hidden", ("BALL", o, {}), ("BALL", (1, 0, 0), {"hide": True}))
blob(
    "apart", ("BALL", (-1.4, 0, 0), {"radius": 1}), ("BALL", (1.4, 0, 0), {"radius": 1})
)
a = blob("drop", ("BALL", o, {}), threshold=0.5)
b = blob("drop.001", ("BALL", o, {"radius": 1.5}), threshold=0.1)
b.location = (a.location.x + 1.2, 0.3, 0.2)
b.scale = (1, 1, 1.5)
b.rotation_euler = (0.5, 0, 0)
KINDS.remove("drop.001")
at -= 1


def surface(name, make, change=None, u=6, v=6):
    getattr(bpy.ops.surface, f"primitive_nurbs_surface_{make}_add")()
    o = bpy.context.object
    for s in o.data.splines:
        s.resolution_u, s.resolution_v = u, v
        if change:
            change(s)
    return placed(o, name)


def bump(s):
    for i, p in enumerate(s.points):
        x, y, z, w = p.co
        p.co = (x, y, z + 0.15 * (i % 3), w * (1 + 0.3 * (i % 2)))


def low(s):
    s.order_u, s.order_v = 3, 2


def ends(s):
    s.use_endpoint_u = s.use_endpoint_v = True


def ring(s):
    s.use_cyclic_u = True


def flat(s):
    s.use_smooth = False


def bent(s):
    s.use_bezier_u = s.use_endpoint_u = True


def both(s):
    bump(s)
    s.use_endpoint_v = True
    s.order_v = 3


surface("patch", "surface")
surface("bumpy", "surface", bump)
surface("low", "surface", low)
surface("ends", "surface", ends)
surface("ring", "surface", ring)
surface("flat", "surface", flat, 3, 5)
surface("bent", "surface", bent)
surface("both", "surface", both, 4, 7)
surface("sphere", "sphere")
surface("torus", "torus")
surface("tube", "cylinder")


def numbers(o):
    dg = bpy.context.evaluated_depsgraph_get()
    e = o.evaluated_get(dg)
    m = e.to_mesh()
    w = [v.co.copy() for v in m.vertices]
    area = volume = 0
    for p in m.polygons:
        q = [w[i] for i in p.vertices]
        for k in range(1, len(q) - 1):
            n = (q[k] - q[0]).cross(q[k + 1] - q[0])
            area += n.length / 2
            volume += q[0].dot(n) / 6
    out = {
        "points": len(w),
        "area": area,
        "volume": volume,
        "low": [min(v[k] for v in w) for k in range(3)],
        "high": [max(v[k] for v in w) for k in range(3)],
        "smooth": any(p.use_smooth for p in m.polygons),
    }
    e.to_mesh_clear()
    return out


bpy.context.view_layer.update()
out = {name: numbers(bpy.data.objects[name]) for name in KINDS}
name = sys.argv[-1]
with open(os.path.join(HERE, name + ".json"), "w") as f:
    json.dump(out, f, indent=None, separators=(",", ":"))
bpy.ops.wm.save_as_mainfile(filepath=os.path.join(HERE, name + ".blend"), compress=True)

"""Hair that was combed by hand, hair of the newer kind, and lines made by nodes.

blender -b --factory-startup -P comb.py -- comb4      (or python with the module bpy)
"""

import ctypes
import json
import os
import random
import sys

import bpy

bpy.ops.wm.read_factory_settings(use_empty=True)
HERE = os.path.dirname(os.path.abspath(__file__))
chance = random.Random(1)
STEPS = 8


def combed_by_hand(p):
    """Says so of a system, as its brushes do: there is no setting for it."""
    now = (ctypes.c_int * 120).from_address(p.as_pointer())
    was = list(now)
    p.use_hair_dynamics = True
    at = next(i for i, (a, b) in enumerate(zip(was, now)) if b - a == 4)
    p.use_hair_dynamics = False
    now[at] |= 1 << 11


def ball(name, at, kind):
    bpy.ops.mesh.primitive_uv_sphere_add(
        segments=8, ring_count=6, location=at, rotation=(0.3, 0.2, 0.1)
    )
    o = bpy.context.object
    o.name = name
    o.scale = (1, 1.2, 0.8)
    if kind == "bare":
        o.data.uv_layers.remove(o.data.uv_layers[0])
    if kind == "finer":
        m = o.modifiers.new("s", "SUBSURF")
        m.levels = m.render_levels = 1
    bpy.ops.object.particle_system_add()
    p = o.particle_systems[0]
    s = p.settings
    s.type = "HAIR"
    s.count = 12
    s.hair_length = 0.5
    s.hair_step = 3
    s.display_step = s.render_step = 3
    s.use_hair_bspline = False
    bpy.context.view_layer.update()
    bpy.ops.particle.particle_edit_toggle()
    bpy.ops.particle.particle_edit_toggle()
    e = o.evaluated_get(bpy.context.evaluated_depsgraph_get())
    edit = p.particles if len(p.particles) else e.particle_systems[0].particles
    for q in edit:
        for i, k in enumerate(q.hair_keys):
            t = i / 3
            k.co_local = (
                chance.uniform(-0.2, 0.2) * t,
                chance.uniform(-0.2, 0.2) * t,
                0.4 * t,
            )
    combed_by_hand(p)
    return o


out = {}
combed = [ball("plain", (1, 2, 3), ""), ball("bare", (5, 2, 3), "bare")]
combed.append(ball("finer", (9, 2, 3), "finer"))

c = bpy.data.hair_curves.new("grass")
c.add_curves([2, 4, 3])
points = [(0, 0, 0), (0, 0, 1), (1, 0, 0), (1, 0, 0.5), (1, 0.2, 1), (1, 0.5, 1.2)]
points += [(2, 0, 0), (2, 0.3, 0.4), (2, 0.9, 0.5)]
c.position_data.foreach_set("vector", [x for p in points for x in p])
r = c.attributes.new("radius", "FLOAT", "POINT")
r.data.foreach_set("value", [0.02, 0.01, 0.03, 0.03, 0.02, 0.0, 0.01, 0.01, 0.01])
o = bpy.data.objects.new("grass", c)
o.location = (0, -4, 0)
o.rotation_euler = (0, 0, 0.5)
bpy.context.collection.objects.link(o)

t = bpy.data.node_groups.new("lines", "GeometryNodeTree")
t.interface.new_socket("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
line = t.nodes.new("GeometryNodeCurvePrimitiveLine")
wide = t.nodes.new("GeometryNodeSetCurveRadius")
wide.inputs["Radius"].default_value = 0.05
end = t.nodes.new("NodeGroupOutput")
t.links.new(line.outputs[0], wide.inputs[0])
t.links.new(wide.outputs[0], end.inputs[0])
me = bpy.data.meshes.new("wire")
o = bpy.data.objects.new("wire", me)
o.location = (4, -4, 0)
bpy.context.collection.objects.link(o)
o.modifiers.new("n", "NODES").node_group = t

name = sys.argv[-1]
path = os.path.join(HERE, name + ".blend")
bpy.ops.wm.save_as_mainfile(filepath=path, compress=True)
bpy.ops.wm.open_mainfile(filepath=path)
dg = bpy.context.evaluated_depsgraph_get()
for k in ("plain", "bare", "finer"):
    e = bpy.data.objects[k].evaluated_get(dg)
    p = e.particle_systems[0]
    at = range(STEPS + 1)
    hairs = [[p.co_hair(e, particle_no=i, step=s) for s in at] for i in range(12)]
    out[k] = [[[round(x, 4) for x in v] for v in h] for h in hairs]
with open(os.path.join(HERE, name + ".json"), "w") as f:
    json.dump(out, f, separators=(",", ":"))

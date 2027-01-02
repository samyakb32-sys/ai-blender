"""Things that hairs and flying particles show, and where Blender has them.

blender -b --factory-startup -P parts.py -- parts4      (or python with the module bpy)
"""

import json
import os
import sys

import bpy

bpy.ops.wm.read_factory_settings(use_empty=True)
HERE = os.path.dirname(os.path.abspath(__file__))
scene = bpy.context.scene
scene.frame_start, scene.frame_end = 1, 40
scene.render.fps = 25
KINDS = {}

things = bpy.data.collections.new("things")
scene.collection.children.link(things)
for i, x in enumerate((1, 2, 4)):
    me = bpy.data.meshes.new("leaf%d" % i)
    corners = [(0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1)]
    me.from_pydata(corners, [], [(0, 2, 1), (0, 1, 3), (0, 3, 2), (1, 2, 3)])
    o = bpy.data.objects.new("leaf%d" % i, me)
    o.location = (x, 10, 0)
    o.scale = (1 + i / 4,) * 3
    o.rotation_euler = (0.2 * i, 0.3, 0.1)
    things.objects.link(o)
LEAF = things.objects[2]


def grow(name, n=200, own=None, hair=True, **k):
    bpy.ops.mesh.primitive_plane_add(size=2, location=(len(KINDS) * 4, 0, 0))
    o = bpy.context.object
    o.name = name
    KINDS[name] = o
    if own:
        own(o)
    bpy.ops.object.particle_system_add()
    s = o.particle_systems[0].settings
    s.count = n
    if hair:
        s.type = "HAIR"
        s.hair_length = 2
    else:
        s.frame_start = s.frame_end = 1
        s.lifetime = 100
    s.particle_size = 0.2
    s.render_type = "OBJECT"
    s.instance_object = LEAF
    for a, b in k.items():
        if a == "along":
            s.object_align_factor = b
        else:
            setattr(s, a, b)
    return o


def turned(o):
    o.scale = (2, 1, 1)
    o.rotation_euler = (0.3, 0.2, 0.5)


def even(o):
    o.scale = (2, 2, 2)
    o.rotation_euler = (0.3, 0.2, 0.5)


group = {"render_type": "COLLECTION", "instance_collection": things}
spin = {"use_rotations": True, "phase_factor": 0.0}
grow("object")
grow("object_turned", own=turned)
grow("object_even", own=even)
grow("object_own", use_rotation_instance=True)
grow("object_whole", use_rotation_instance=True, use_global_instance=True)
grow("object_kids", n=20, child_type="SIMPLE", child_percent=5, rendered_child_count=5)
grow("group", n=201, **group)
grow("group_whole", use_whole_collection=True, **group)
grow("sizes", size_random=0.5)
for mode in ("NOR", "VEL", "GLOB_X", "GLOB_Z", "OB_Y"):
    grow("adv_" + mode, use_advanced_hair=True, rotation_mode=mode, **spin)
    grow("fly_" + mode, hair=False, rotation_mode=mode, along=(0.5, 0, 0), **spin)
grow("plain_rot", rotation_mode="GLOB_X", **spin)
grow("phase", hair=False, rotation_mode="GLOB_X", use_rotations=True, phase_factor=0.5)
grow("still", hair=False, physics_type="NO")
grow("fly", hair=False)
grow("fly_turned", hair=False, own=turned)
grow("fly_slow", hair=False, timestep=0.02, normal_factor=3)
grow("fly_drag", hair=False, drag_factor=0.5, normal_factor=3)
grow("fly_damp", hair=False, damping=0.05, normal_factor=3)
grow("fly_wild", n=800, hair=False, factor_random=1)
grow("fly_late", hair=False, frame_start=10, frame_end=10, lifetime=12)
grow("fly_stream", n=390, hair=False, frame_end=40, lifetime=10)
k = {"frame_end": 40, "lifetime": 32, "lifetime_random": 0.3, "normal_factor": 4.2}
grow("fountain", n=1000, hair=False, factor_random=0.75, size_random=0.6, **k)
grow("fly_light", hair=False, normal_factor=2).particle_systems[
    0
].settings.effector_weights.gravity = 0.2
for how, axis in (
    ("v", "VELOCITY"),
    ("x", "GLOBAL_X"),
    ("z", "GLOBAL_Z"),
    ("h", "HORIZONTAL"),
    ("u", "VERTICAL"),
):
    k = {"angular_velocity_mode": axis, "angular_velocity_factor": 2}
    k["use_dynamic_rotation"] = True
    grow(
        "spin_" + how,
        hair=False,
        rotation_mode="GLOB_X",
        along=(0.5, 0, 0),
        **spin,
        **k,
    )


def both(v):
    m = sum(v) / len(v)
    return [m, max(0.0, sum((x - m) ** 2 for x in v) / len(v)) ** 0.5]


def look():
    dg = bpy.context.evaluated_depsgraph_get()
    found = {}
    for i in dg.object_instances:
        if i.is_instance and i.parent:
            m = [list(r) for r in i.matrix_world]
            found.setdefault(i.parent.original.name, []).append(m)
    out = {}
    for name, all in found.items():
        out[name] = {
            "n": len(all),
            "m": [[both([m[r][c] for m in all]) for c in range(4)] for r in range(3)],
        }
    return out


bpy.context.view_layer.update()
frames = {}
for f in range(1, 41):
    scene.frame_set(f)
    if f in (1, 9, 15, 30):
        frames[f] = look()
scene.frame_set(1)
name = sys.argv[-1]
with open(os.path.join(HERE, name + ".json"), "w") as f:
    short = json.loads(json.dumps(frames), parse_float=lambda x: round(float(x), 4))
    json.dump(short, f, separators=(",", ":"))
bpy.ops.wm.save_as_mainfile(filepath=os.path.join(HERE, name + ".blend"), compress=True)

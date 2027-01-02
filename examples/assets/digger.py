"""A digger whose arm is led by two small handles: chains that reach, pistons that look at each
other, drums that turn as far as the digger drives. Made with Blender 5:

    python digger.py digger.blend      (with the bpy module), or
    blender -b --factory-startup --python digger.py -- digger.blend
"""

import math
import os
import sys

import bpy
from mathutils import Vector

bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.context.preferences.filepaths.use_scripts_auto_execute = True
scene = bpy.context.scene
scene.render.fps = 24
scene.frame_start, scene.frame_end = 1, 96
scene.render.resolution_x, scene.render.resolution_y = 900, 600


def paint(name, color, rough=0.45, metal=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    p = m.node_tree.nodes["Principled BSDF"].inputs
    p["Base Color"].default_value = (*color, 1)
    p["Roughness"].default_value = rough
    p["Metallic"].default_value = metal
    return m


YELLOW = paint("yellow", (0.85, 0.42, 0.03))
DARK = paint("dark", (0.035, 0.037, 0.04), 0.6)
STEEL = paint("steel", (0.62, 0.64, 0.66), 0.25, 1.0)
GLASS = paint("window", (0.05, 0.09, 0.12), 0.08)
EARTH = paint("earth", (0.24, 0.13, 0.07), 0.95)
SAND = paint("sand", (0.55, 0.42, 0.28), 0.95)


def add(name, data, parent=None, at=(0, 0, 0), bone=None):
    o = bpy.data.objects.new(name, data)
    scene.collection.objects.link(o)
    o.location, o.parent = at, parent
    if bone:
        o.parent_type, o.parent_bone = "BONE", bone
    return o


def keys(thing, path, *steps):
    for frame, value in steps:
        setattr(thing, path, value)
        thing.keyframe_insert(path, frame=frame)


def solid(name, outline, wide, material, **where):
    """An outline in Y and Z, as thick as `wide`, with soft edges."""
    n = len(outline)
    points = [(x * wide / 2, y, z) for x in (-1, 1) for y, z in outline]
    faces = [tuple(range(n))[::-1], tuple(range(n, 2 * n))]
    faces += [(i, (i + 1) % n, n + (i + 1) % n, n + i) for i in range(n)]
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(points, [], faces)
    mesh.materials.append(material)
    o = add(name, mesh, **where)
    if wide > 0.1:
        soft = o.modifiers.new("soft", "BEVEL")
        soft.width, soft.segments = 0.03, 2
    return o


def box(name, size, material, **where):
    x, y, z = (s / 2 for s in size)
    return solid(name, [(-y, -z), (y, -z), (y, z), (-y, z)], 2 * x, material, **where)


def rod(name, thick, long, material, way="Y", sides=24, **where):
    """A round bar from its own middle along +Y, or across along X."""
    ring = [
        (
            thick * math.cos(2 * math.pi * i / sides),
            thick * math.sin(2 * math.pi * i / sides),
        )
        for i in range(sides)
    ]
    if way == "Y":
        points = [(a, y, b) for y in (0, long) for a, b in ring]
    else:
        points = [(x, a, b) for x in (-long / 2, long / 2) for a, b in ring]
    n = sides
    faces = [tuple(range(n)), tuple(range(n, 2 * n))[::-1]]
    faces += [(n + i, n + (i + 1) % n, (i + 1) % n, i) for i in range(n)]
    if way == "X":
        faces = [f[::-1] for f in faces]
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(points, [], faces)
    mesh.materials.append(material)
    for f in mesh.polygons:
        f.use_smooth = len(f.vertices) == 4
    return add(name, mesh, **where)


# It drives a little, then digs.
base = add("digger", None)
keys(base, "location", (1, (0, 1.4, 0)), (30, (0, 0, 0)))

# Two tracks. Their drums turn by a driver: as far as the digger went, over their radius.
for side in (-1, 1):
    x = side * 0.95
    bow = [(math.cos(a), math.sin(a)) for a in (i * math.pi / 8 for i in range(-4, 5))]
    line = [(1.2 + 0.36 * c, 0.38 + 0.36 * s) for c, s in bow]
    line += [(-1.2 - 0.36 * c, 0.38 - 0.36 * s) for c, s in bow]
    solid(f"track {side}", line, 0.42, DARK, parent=base, at=(x, 0, 0))
    for k, y in enumerate((-1.2, -0.4, 0.4, 1.2)):
        drum = rod(
            f"drum {side} {k}", 0.27, 0.5, YELLOW, "X", 8, parent=base, at=(x, y, 0.38)
        )
        d = drum.driver_add("rotation_euler", 0).driver
        v = d.variables.new()
        v.name, v.type = "way", "TRANSFORMS"
        v.targets[0].id, v.targets[0].transform_type = base, "LOC_Y"
        d.type, d.expression = "SCRIPTED", "-way / 0.27"

# The house turns on the tracks.
house = add("house", None, base, (0, 0, 0.8))
keys(
    house,
    "rotation_euler",
    (30, (0, 0, 0.15)),
    (62, (0, 0, 0.15)),
    (80, (0, 0, -0.85)),
    (96, (0, 0, -0.85)),
)
rod("ring", 0.6, 1.2, DARK, "X", 24, parent=house, at=(0, 0, 0)).rotation_euler.y = (
    math.pi / 2
)
box("deck", (1.9, 2.3, 0.22), YELLOW, parent=house, at=(0, 0.35, 0.2))
solid(
    "engine",
    [(0.55, 0.3), (1.6, 0.3), (1.6, 0.95), (1.35, 1.1), (0.55, 1.1)],
    1.8,
    YELLOW,
    parent=house,
)
solid(
    "cab",
    [(-0.8, 0.3), (0.45, 0.3), (0.45, 1.75), (-0.45, 1.75), (-0.8, 1.05)],
    0.8,
    YELLOW,
    parent=house,
    at=(0.5, 0, 0),
)
solid(
    "window",
    [(-0.72, 0.62), (0.34, 0.62), (0.34, 1.64), (-0.4, 1.64), (-0.72, 1.04)],
    0.84,
    GLASS,
    parent=house,
    at=(0.5, 0, 0),
)
solid(
    "front",
    [
        (-0.84, 0.62),
        (-0.7, 0.62),
        (-0.7, 1.05),
        (-0.39, 1.68),
        (-0.49, 1.68),
        (-0.84, 1.05),
    ],
    0.62,
    GLASS,
    parent=house,
    at=(0.5, 0, 0),
)
rod("pipe", 0.06, 0.5, STEEL, parent=house, at=(-0.6, 1.2, 1.05)).rotation_euler.x = (
    math.pi / 2
)

# The arm: three bones, led by where the bucket should be and how it is held.
arm = add("arm", bpy.data.armatures.new("arm"), house, (-0.25, -0.75, 0.45))
bpy.context.view_layer.objects.active = arm
bpy.ops.object.mode_set(mode="EDIT")
POINTS = {
    "boom": ((0, 0, 0), (0, -1.9, 1.7)),
    "stick": ((0, -1.9, 1.7), (0, -3.1, 0.3)),
}
POINTS["bucket"] = (POINTS["stick"][1], (0, -3.1, -0.45))
POINTS["reach"] = (POINTS["stick"][1], (0, -3.5, 0.3))
up = None
for name, (a, b) in POINTS.items():
    bone = arm.data.edit_bones.new(name)
    bone.head, bone.tail = a, b
    bone.align_roll(Vector((1, 0, 0)))
    if name != "reach":
        bone.parent = up
        bone.use_connect = up is not None
        up = bone
bpy.ops.object.mode_set(mode="OBJECT")
bones = arm.pose.bones
for b in bones:
    b.rotation_mode = "XYZ"
ik = bones["stick"].constraints.new("IK")
ik.target, ik.subtarget, ik.chain_count = arm, "reach", 2
pole = add("elbow", None, arm, (0, -2, 6))
ik.pole_target, ik.pole_angle = pole, 0
hold = bones["bucket"].constraints.new("COPY_ROTATION")
hold.target, hold.subtarget = arm, "reach"
hold.mix_mode, hold.owner_space, hold.target_space = "AFTER", "LOCAL", "LOCAL"
reach = bones["reach"]


def goes(frame, back, high, curl):
    # Along the bone's own axes: Y forward, X or Z up as its roll has it.
    to = arm.data.bones["reach"].matrix_local.to_3x3().inverted() @ Vector(
        (0, back, high)
    )
    reach.location, reach.rotation_euler = to, (0, 0, curl)
    reach.keyframe_insert("location", frame=frame)
    reach.keyframe_insert("rotation_euler", frame=frame)


goes(1, 0.9, 0.9, -0.9)
goes(30, -0.3, 0.3, 0.5)
goes(42, -0.3, -0.2, 0.3)
goes(56, 0.95, -0.2, -0.9)
goes(64, 0.6, 1.1, -1.3)
goes(80, -0.2, 1.3, -1.2)
goes(90, -0.3, 1.2, 0.6)


def along(bone, outline, wide, name, material=YELLOW):
    """A part of a bone: how far along it, and how far beside."""
    o = solid(name, outline, wide, material, parent=arm, bone=bone)
    # A thing on a bone stands at its end, turned with it.
    b = arm.data.bones[bone]
    turn = b.matrix_local.to_3x3().inverted()
    side = turn @ Vector((1, 0, 0))
    front = side.cross(Vector((0, 1, 0)))
    for v in o.data.vertices:
        x, y, z = v.co
        v.co = side * x + Vector((0, y - b.length, 0)) + front * z
    return o


long = {n: (Vector(a) - Vector(b)).length for n, (a, b) in POINTS.items()}
n = long["boom"]
along(
    "boom",
    [
        (-0.1, -0.1),
        (n * 0.5, -0.42),
        (n + 0.08, -0.1),
        (n + 0.08, 0.1),
        (n * 0.5, -0.02),
        (-0.1, 0.14),
    ],
    0.3,
    "boom",
)
n = long["stick"]
along(
    "stick",
    [
        (-0.45, 0.0),
        (-0.1, -0.16),
        (n + 0.05, -0.07),
        (n + 0.05, 0.07),
        (0.1, 0.14),
        (-0.4, 0.14),
    ],
    0.22,
    "stick",
)
SHELL = [
    (-0.08, -0.1),
    (0.2, -0.3),
    (0.62, -0.28),
    (0.85, 0.12),
    (0.6, 0.05),
    (0.2, 0.32),
    (-0.08, 0.12),
]
along("bucket", SHELL, 0.72, "bucket", DARK)
for k in range(4):
    along(
        "bucket",
        [(0.78, 0.06), (1.02, 0.24), (0.84, 0.13)],
        0.08,
        f"tooth {k}",
        STEEL,
    )
for o in bpy.data.objects:
    if o.name.startswith("tooth"):
        k = int(o.name[-1])
        side = arm.data.bones["bucket"].matrix_local.to_3x3().inverted() @ Vector(
            (1, 0, 0)
        )
        for v in o.data.vertices:
            v.co += side * (k - 1.5) * 0.2
for bone, wide in (("boom", 0.42), ("stick", 0.36), ("bucket", 0.36)):
    pin = rod(f"pin {bone}", 0.07, wide, STEEL, "X", 16, parent=arm, bone=bone)
    b = arm.data.bones[bone]
    pin.rotation_mode = "QUATERNION"
    pin.rotation_quaternion = b.matrix_local.to_quaternion().inverted()
    pin.location = (0, -b.length, 0)


def piston(name, a, b, tube, long):
    """Two halves that look at each other, as on any digger."""
    ends = []
    for k, (holder, bone, at) in enumerate((a, b)):
        e = add(f"{name} {k}", None, holder, at, bone)
        ends.append(e)
    for k, (thick, stuff) in enumerate(((tube, YELLOW), (tube * 0.55, STEEL))):
        half = rod(f"{name} half {k}", thick, long[k], stuff)
        on = half.constraints.new("COPY_LOCATION")
        on.target = ends[k]
        look = half.constraints.new("DAMPED_TRACK")
        look.target, look.track_axis = ends[1 - k], "TRACK_Y"


def beside(bone, along_, front, x=0.0):
    b = arm.data.bones[bone]
    turn = b.matrix_local.to_3x3().inverted()
    side = turn @ Vector((1, 0, 0))
    return (
        Vector((0, along_ - b.length, 0))
        + side.cross(Vector((0, 1, 0))) * front
        + side * x
    )


for x in (-0.24, 0.24):
    piston(
        f"lift {x}",
        (house, None, (-0.25 + x, -1.0, 0.3)),
        (arm, "boom", beside("boom", 1.25, -0.25, x)),
        0.075,
        (0.8, 0.9),
    )
piston(
    "crowd",
    (arm, "boom", beside("boom", 1.2, 0.08)),
    (arm, "stick", beside("stick", -0.38, 0.06)),
    0.07,
    (0.75, 0.9),
)
piston(
    "curl",
    (arm, "stick", beside("stick", 0.15, 0.2)),
    (arm, "bucket", beside("bucket", 0.05, 0.25)),
    0.055,
    (0.9, 1.0),
)

# A lamp on the cab that is brighter the higher the arm is.
bulb = bpy.data.lights.new("lamp", "SPOT")
bulb.spot_size, bulb.color = math.radians(70), (1, 0.85, 0.6)
lamp = add("lamp", bulb, house, (0.5, -0.9, 1.75))
lamp.rotation_euler = (math.radians(-50), 0, 0)
d = bulb.driver_add("energy").driver
v = d.variables.new()
v.name, v.type = "high", "TRANSFORMS"
v.targets[0].id, v.targets[0].bone_target = arm, "stick"
v.targets[0].transform_type = "LOC_Z"
d.type, d.expression = "SCRIPTED", "60 + 200 * max(high - 1, 0)"

# Where it digs, and where the earth goes.
plane = bpy.data.meshes.new("ground")
plane.from_pydata(
    [(-30, -30, 0), (30, -30, 0), (30, 30, 0), (-30, 30, 0)], [], [(0, 1, 2, 3)]
)
plane.materials.append(SAND)
add("ground", plane)
for name, at, wide, high in (
    ("heap", (-3.3, -2.9, 0), 1.25, 0.75),
    ("edge", (1.5, -4.6, 0), 0.9, 0.3),
):
    points, faces = [(0, 0, high)], []
    for r in range(1, 9):
        for i in range(32):
            a, d_ = i * math.pi / 16, r / 8
            rough = 1 + 0.1 * math.sin(3 * a + r) + 0.05 * math.sin(7 * a - 2 * r)
            z = high * (1 - d_) ** 1.2 * (1 + 0.1 * math.sin(5 * a + 3 * r)) - (
                0.03 if r == 8 else 0
            )
            points.append(
                (wide * d_ * rough * math.cos(a), wide * d_ * rough * math.sin(a), z)
            )
    faces += [(0, 1 + i, 1 + (i + 1) % 32) for i in range(32)]
    for r in range(7):
        for i in range(32):
            a, b, j = 1 + r * 32, 33 + r * 32, (i + 1) % 32
            faces.append((a + i, b + i, b + j, a + j))
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(points, [], faces)
    mesh.materials.append(EARTH)
    add(name, mesh, at=at)

sun = add("sun", bpy.data.lights.new("sun", "SUN"))
sun.data.energy, sun.data.angle = 4.5, 0.02
sun.rotation_euler = (math.radians(48), math.radians(12), math.radians(35))
world = bpy.data.worlds.new("sky")
world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (0.55, 0.7, 0.9, 1)
world.node_tree.nodes["Background"].inputs[1].default_value = 0.45
scene.world = world
camera = add("Camera", bpy.data.cameras.new("Camera"), at=(6.2, -6.6, 2.9))
camera.data.lens = 38
aim = add("aim", None, at=(-0.3, -1.3, 1.25))
look = camera.constraints.new("TRACK_TO")
look.target, look.track_axis, look.up_axis = aim, "TRACK_NEGATIVE_Z", "UP_Y"
scene.camera = camera
scene.frame_set(1)
bpy.context.view_layer.update()
bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath(sys.argv[-1]), compress=True)

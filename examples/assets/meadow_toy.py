"""A furry toy lamb on a tuft of grass, with pebbles and sparks from a little fountain.

Everything that grows or flies is Blender's own: hair with children, clumps and curls, grass as
hair, pebbles shown by hair, and particles that carry things.

blender -b --factory-startup -P meadow_toy.py
"""

import os
import sys

import bpy

bpy.ops.wm.read_factory_settings(use_empty=True)
HERE = os.path.dirname(os.path.abspath(__file__))
scene = bpy.context.scene
scene.render.fps = 25
scene.frame_start, scene.frame_end = 1, 50
scene.render.resolution_x, scene.render.resolution_y = 960, 720


def paint(name, color, rough=0.5, metal=0.0, glow=None):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*color, 1)
    b.inputs["Roughness"].default_value = rough
    b.inputs["Metallic"].default_value = metal
    if glow:
        b.inputs["Emission Color"].default_value = (*glow, 1)
        b.inputs["Emission Strength"].default_value = 1.5
    return m


def strands(name, low, high, wild=0.0):
    """Hair whose colour goes from root to tip, and a little from hair to hair."""
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    t = m.node_tree
    b = t.nodes["Principled BSDF"]
    b.inputs["Roughness"].default_value = 0.6
    info = t.nodes.new("ShaderNodeHairInfo")
    ramp = t.nodes.new("ShaderNodeValToRGB")
    ramp.color_ramp.elements[0].color = (*low, 1)
    ramp.color_ramp.elements[1].color = (*high, 1)
    t.links.new(info.outputs["Intercept"], ramp.inputs["Fac"])
    tint = t.nodes.new("ShaderNodeHueSaturation")
    span = t.nodes.new("ShaderNodeMapRange")
    span.inputs["To Min"].default_value = 1 - wild
    span.inputs["To Max"].default_value = 1 + wild
    t.links.new(info.outputs["Random"], span.inputs["Value"])
    t.links.new(span.outputs["Result"], tint.inputs["Value"])
    t.links.new(ramp.outputs["Color"], tint.inputs["Color"])
    t.links.new(tint.outputs["Color"], b.inputs["Base Color"])
    return m


def ball(name, at, size, material, turn=(0, 0, 0), smooth=True):
    bpy.ops.mesh.primitive_uv_sphere_add(
        segments=24, ring_count=16, location=at, rotation=turn
    )
    o = bpy.context.object
    o.name = name
    o.scale = size
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if smooth:
        bpy.ops.object.shade_smooth()
    o.data.materials.append(material)
    return o


def hair(o, n, long, kids, width, material=None, **more):
    bpy.context.view_layer.objects.active = o
    bpy.ops.object.particle_system_add()
    p = o.particle_systems[-1]
    s = p.settings
    s.type = "HAIR"
    s.count = n
    s.hair_length = long
    s.render_step = 4
    if kids:
        s.child_type = "INTERPOLATED"
        s.rendered_child_count = kids
    s.root_radius, s.tip_radius, s.radius_scale = 1.0, 0.1, width
    if material:
        o.data.materials.append(material)
        s.material = len(o.data.materials)
    for k, v in more.items():
        setattr(s, k, v)
    return p


wool = strands("wool", (0.35, 0.25, 0.16), (0.93, 0.87, 0.76), 0.12)
grass = strands("grass", (0.03, 0.09, 0.015), (0.3, 0.5, 0.08), 0.35)
skin = paint("skin", (0.45, 0.32, 0.22), 0.7)
dark = paint("dark", (0.03, 0.025, 0.02), 0.25)
earth = paint("earth", (0.12, 0.08, 0.04), 0.95)
stone = paint("stone", (0.42, 0.4, 0.37), 0.8)
brass = paint("brass", (0.85, 0.6, 0.25), 0.3, 1.0)
spark = paint("spark", (1.0, 0.5, 0.1), 0.5, glow=(1.0, 0.45, 0.08))

# The mound, with its grass and pebbles.
mound = ball("mound", (0, 0, -0.42), (1.9, 1.9, 0.5), earth)
up = mound.vertex_groups.new(name="top")
for v in mound.data.vertices:
    up.add([v.index], max(0.0, min(1.0, (v.co.z - 0.1) * 4)), "REPLACE")
p = hair(
    mound,
    2600,
    0.24,
    9,
    0.007,
    grass,
    factor_random=0.05,
    roughness_2=0.06,
    brownian_factor=0.03,
)
p.vertex_group_length = "top"
p.settings.roughness_endpoint = 0.05

pebbles = bpy.data.collections.new("pebbles")
scene.collection.children.link(pebbles)
for i in range(3):
    o = ball(f"pebble{i}", (i * 0.5, 30, 0), (1, 0.8 - 0.1 * i, 0.5 + 0.1 * i), stone)
    scene.collection.objects.unlink(o)
    pebbles.objects.link(o)
p = hair(mound, 42, 1.0, 0, 0.01)
p.seed = 4
s = p.settings
s.render_type = "COLLECTION"
s.instance_collection = pebbles
s.particle_size, s.size_random = 0.055, 0.6
s.use_rotations = True
s.rotation_mode = "NOR"
s.phase_factor_random = 2.0
p.vertex_group_density = "top"

# The lamb.
body = ball("body", (0, 0, 0.62), (0.46, 0.34, 0.33), skin)
hair(
    body,
    1400,
    0.11,
    36,
    0.0035,
    wool,
    clump_factor=0.55,
    kink="CURL",
    kink_amplitude=0.014,
    kink_frequency=3.0,
    factor_random=0.02,
    roughness_2=0.01,
)
head = ball("head", (0.5, 0, 0.95), (0.21, 0.165, 0.17), skin, (0, 0.35, 0))
crown = head.vertex_groups.new(name="crown")
for v in head.data.vertices:
    crown.add([v.index], 1.0 if v.co.z > 0.05 and v.co.x < 0.1 else 0.0, "REPLACE")
p = hair(
    head,
    500,
    0.08,
    30,
    0.003,
    wool,
    clump_factor=0.5,
    kink="CURL",
    kink_amplitude=0.012,
    kink_frequency=3.0,
)
p.vertex_group_density = "crown"
p.vertex_group_length = "crown"
for side in (-1, 1):
    ball(f"eye{side}", (0.62, side * 0.115, 1.0), (0.028,) * 3, dark)
    ear = ball(
        f"ear{side}",
        (0.42, side * 0.22, 0.99),
        (0.05, 0.13, 0.025),
        skin,
        (side * -0.5, 0, 0),
    )
    for front in (-1, 1):
        bpy.ops.mesh.primitive_cylinder_add(
            vertices=20,
            radius=0.055,
            depth=0.42,
            location=(front * 0.24, side * 0.15, 0.25),
        )
        leg = bpy.context.object
        leg.name = f"leg{front}{side}"
        leg.data.materials.append(skin)
        bpy.ops.object.shade_smooth()
ball("nose", (0.69, 0, 0.9), (0.03, 0.045, 0.025), dark)

# A little fountain of stars.
bpy.ops.mesh.primitive_cone_add(
    vertices=32, radius1=0.16, radius2=0.07, depth=0.3, location=(-0.95, -0.55, 0.12)
)
cone = bpy.context.object
cone.name = "fountain"
cone.data.materials.append(brass)
bpy.ops.mesh.primitive_circle_add(
    vertices=12, radius=0.05, fill_type="NGON", location=(-0.95, -0.55, 0.28)
)
mouth = bpy.context.object
mouth.name = "mouth"
mouth.data.materials.append(brass)
bpy.ops.mesh.primitive_ico_sphere_add(subdivisions=1, radius=1, location=(0, 32, 0))
star = bpy.context.object
star.name = "star"
star.data.materials.append(spark)
bpy.context.view_layer.objects.active = mouth
bpy.ops.object.particle_system_add()
s = mouth.particle_systems[0].settings
s.count = 260
s.frame_start, s.frame_end, s.lifetime = -30, 50, 32
s.lifetime_random = 0.3
s.normal_factor = 4.2
s.factor_random = 0.75
s.render_type = "OBJECT"
s.instance_object = star
s.particle_size, s.size_random = 0.02, 0.6
s.use_rotations, s.use_dynamic_rotation = True, True
s.angular_velocity_mode, s.angular_velocity_factor = "VELOCITY", 8

bpy.ops.mesh.primitive_plane_add(size=40, location=(0, 0, -0.32))
bpy.context.object.name = "floor"
bpy.context.object.data.materials.append(paint("floor", (0.55, 0.6, 0.66), 0.9))

w = bpy.data.worlds.new("w")
scene.world = w
w.use_nodes = True
w.node_tree.nodes["Background"].inputs[0].default_value = (0.5, 0.6, 0.75, 1)
w.node_tree.nodes["Background"].inputs[1].default_value = 0.6
sun = bpy.data.objects.new("sun", bpy.data.lights.new("sun", "SUN"))
sun.data.energy, sun.data.angle = 3.2, 0.05
sun.rotation_euler = (0.75, 0.25, 0.9)
scene.collection.objects.link(sun)
cam = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
cam.location = (2.15, -3.4, 1.75)
cam.data.lens = 48
scene.collection.objects.link(cam)
look = cam.constraints.new("TRACK_TO")
aim = bpy.data.objects.new("aim", None)
aim.location = (-0.08, 0, 0.52)
scene.collection.objects.link(aim)
look.target = aim
scene.camera = cam
bpy.context.view_layer.update()

out = (
    sys.argv[-1]
    if sys.argv[-1].endswith(".blend")
    else os.path.join(HERE, "meadow_toy.blend")
)
bpy.ops.wm.save_as_mainfile(filepath=out, compress=True)

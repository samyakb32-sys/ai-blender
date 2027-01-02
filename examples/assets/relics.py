"""Writes relics.blend with Blender: a tree of the Skin modifier, a ground and a stone raised by
textures, an ape of blocks (Remesh), and a sign whose words the Geometry Nodes write.

    blender -b --factory-startup -P relics.py -- relics.blend
"""

import math
import random
import sys

import bpy

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
chance = random.Random(4)


def material(name, colour, rough=0.8, metal=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = next(n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
    b.inputs["Base Color"].default_value = (*colour, 1)
    b.inputs["Roughness"].default_value = rough
    b.inputs["Metallic"].default_value = metal
    return m


def thing(name, points, edges, faces, wears, at=(0, 0, 0)):
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(points, edges, faces)
    mesh.materials.append(wears)
    o = bpy.data.objects.new(name, mesh)
    scene.collection.objects.link(o)
    o.location = at
    return o


def smooth(o):
    for p in o.data.polygons:
        p.use_smooth = True


# The ground: flat, and raised by clouds.
n = 80
points = [
    ((i / n - 0.5) * 14, (j / n - 0.5) * 14, 0)
    for j in range(n + 1)
    for i in range(n + 1)
]
w = n + 1
faces = [
    (j * w + i, j * w + i + 1, j * w + w + i + 1, j * w + w + i)
    for j in range(n)
    for i in range(n)
]
ground = thing(
    "Ground",
    points,
    [],
    faces,
    material("Sand", (0.52, 0.36, 0.2), 0.95),
    (0, 0, -0.15),
)
smooth(ground)
clouds = bpy.data.textures.new("Dunes", "CLOUDS")
clouds.noise_scale = 1.6
m = ground.modifiers.new("Dunes", "DISPLACE")
m.texture, m.strength, m.mid_level = clouds, 0.5, 0.5

# The stone: a ball, dented by cells.
bpy.ops.mesh.primitive_ico_sphere_add(
    subdivisions=6, radius=0.62, location=(1.75, -0.9, 0.35)
)
stone = bpy.context.object
stone.name = "Stone"
stone.data.materials.append(material("Granite", (0.2, 0.22, 0.25), 0.7))
smooth(stone)
cells = bpy.data.textures.new("Cells", "VORONOI")
cells.noise_scale = 0.45
m = stone.modifiers.new("Cells", "DISPLACE")
m.texture, m.strength, m.mid_level = cells, -0.35, 0.5

# The ape, of blocks.
bpy.ops.mesh.primitive_monkey_add(
    size=1.5, location=(-1.75, -0.7, 0.42), rotation=(-0.35, 0, 0.35)
)
ape = bpy.context.object
ape.name = "Ape"
ape.data.materials.append(material("Brick", (0.6, 0.13, 0.06), 0.6))
m = ape.modifiers.new("Blocks", "REMESH")
m.mode, m.octree_depth, m.scale = "BLOCKS", 5, 0.9

# The tree: lines and how thick they are.
points, edges, thick = [(0, 0, -0.3)], [], [0.24]


def grow(start, way, long, wide, left):
    steps = 3
    at, last = points[start], start
    for k in range(1, steps + 1):
        way = [a + chance.uniform(-0.16, 0.16) for a in way]
        size = math.sqrt(sum(a * a for a in way))
        way = [a / size for a in way]
        at = tuple(p + a * long / steps for p, a in zip(at, way))
        points.append(at)
        thick.append(wide * (1 - 0.35 * k / steps))
        edges.append((last, len(points) - 1))
        last = len(points) - 1
    if not left:
        return
    turn = chance.uniform(0, 6.28)
    for k in range(2):
        a = turn + math.pi * k + chance.uniform(-0.3, 0.3)
        out = [way[0] + 0.85 * math.cos(a), way[1] + 0.85 * math.sin(a), way[2] + 0.15]
        grow(last, out, long * 0.74, wide * 0.55, left - 1)


grow(0, (0.05, 0, 1), 1.5, 0.2, 4)
tree = thing(
    "Tree", points, edges, [], material("Bark", (0.16, 0.1, 0.06), 0.9), (0.1, 1.0, 0)
)
m = tree.modifiers.new("Skin", "SKIN")
m.use_smooth_shade = True
for v, r in zip(tree.data.skin_vertices[0].data, thick):
    v.radius = (r, r)
tree.data.skin_vertices[0].data[0].use_root = True
m = tree.modifiers.new("Round", "SUBSURF")
m.levels = m.render_levels = 2

# The sign: a word and a number that the nodes count, set into thick letters.
group = bpy.data.node_groups.new("Words", "GeometryNodeTree")
group.interface.new_socket(
    "Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry"
)
new, link = group.nodes.new, group.links.new


def node(kind, **given):
    made = new(kind)
    for name, value in given.items():
        setattr(made, name, value)
    return made


count = node("FunctionNodeValueToString")
count.inputs[0].default_value = 1974
join = node("GeometryNodeStringJoin")
join.inputs["Delimiter"].default_value = " "
word = node("FunctionNodeInputString", string="EST.")
link(count.outputs[0], join.inputs["Strings"])
link(word.outputs[0], join.inputs["Strings"])
write = node("GeometryNodeStringToCurves")
write.inputs["Size"].default_value = 0.62
if "Align X" in write.inputs:
    write.inputs["Align X"].default_value = "Center"
else:
    write.align_x = "CENTER"
link(join.outputs[0], write.inputs["String"])
fill = new("GeometryNodeFillCurve")
link(write.outputs["Curve Instances"], fill.inputs["Curve"])
real = new("GeometryNodeRealizeInstances")
link(fill.outputs[0], real.inputs[0])
pull = new("GeometryNodeExtrudeMesh")
pull.inputs["Offset Scale"].default_value = 0.12
link(real.outputs[0], pull.inputs["Mesh"])
wear = new("GeometryNodeSetMaterial")
wear.inputs["Material"].default_value = material("Gold", (0.9, 0.55, 0.14), 0.3, 1.0)
link(pull.outputs["Mesh"], wear.inputs["Geometry"])
link(wear.outputs[0], new("NodeGroupOutput").inputs[0])
sign = thing("Sign", [(0, 0, 0)], [], [], bpy.data.materials["Gold"], (0, -1.9, 0.2))
sign.rotation_euler = (math.radians(80), 0, 0)
sign.modifiers.new("Words", "NODES").node_group = group

sun = bpy.data.objects.new("Sun", bpy.data.lights.new("Sun", "SUN"))
sun.data.energy, sun.data.angle, sun.data.color = 3.5, 0.03, (1, 0.86, 0.7)
sun.rotation_euler = (math.radians(52), 0, math.radians(38))
scene.collection.objects.link(sun)
world = bpy.data.worlds.new("World")
world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (0.42, 0.6, 0.85, 1)
world.node_tree.nodes["Background"].inputs[1].default_value = 0.7
scene.world = world
camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
camera.data.lens = 42
camera.location = (0, -8.6, 2.5)
camera.rotation_euler = (math.radians(82.5), 0, 0)
scene.collection.objects.link(camera)
scene.camera = camera
scene.render.resolution_x, scene.render.resolution_y = 900, 600

bpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1], compress=True)

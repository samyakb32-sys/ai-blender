"""A flag that waves, a vase in a cage, a train that follows its rails, a sticker laid onto a ball and a
plant that leans after a handle: modifiers of Blender that move points, for `bent.jsonl`.
Run: blender -b --python bent.py -- bent.blend"""

import bpy, math, sys
from mathutils import Vector

bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene
sc.render.fps = 24
sc.frame_end = 48
sc.render.resolution_x, sc.render.resolution_y = 900, 600


def mat(n, c, r=0.5, m=0.0):
    a = bpy.data.materials.new(n)
    a.use_nodes = True
    b = [x for x in a.node_tree.nodes if x.type == "BSDF_PRINCIPLED"][0]
    b.inputs["Base Color"].default_value = (*c, 1)
    b.inputs["Roughness"].default_value = r
    b.inputs["Metallic"].default_value = m
    return a


red, blue, white, wood, green, clay, steel = (
    mat("Red", (0.75, 0.05, 0.04)),
    mat("Blue", (0.03, 0.16, 0.5), 0.25),
    mat("White", (0.8, 0.8, 0.77)),
    mat("Wood", (0.45, 0.24, 0.1), 0.6),
    mat("Green", (0.07, 0.35, 0.08)),
    mat("Clay", (0.6, 0.22, 0.09), 0.7),
    mat("Steel", (0.6, 0.6, 0.62), 0.3, 1.0),
)


def prim(f, n, m, at, smooth=True, scale=(1, 1, 1), **k):
    getattr(bpy.ops.mesh, f)(location=at, **k)
    o = bpy.context.object
    o.name = n
    o.data.materials.append(m)
    for v in o.data.vertices:
        v.co = Vector(a * b for a, b in zip(v.co, scale))
    for p in o.data.polygons:
        p.use_smooth = smooth
    return o


def add(n, d, at=(0, 0, 0)):
    o = bpy.data.objects.new(n, d)
    sc.collection.objects.link(o)
    o.location = at
    return o


def mod(o, t, **k):
    m = o.modifiers.new(t.title(), t)
    for a, v in k.items():
        setattr(m, a, v)
    return m


prim("primitive_cube_add", "Table", wood, (0, 0, -0.05), False, (3.4, 2.2, 0.1), size=1)
# the flag: fast at the pole, free at the far end
prim(
    "primitive_cylinder_add", "Pole", steel, (-1.35, 0.5, 0.75), radius=0.02, depth=1.5
)
f = prim(
    "primitive_grid_add",
    "Flag",
    red,
    (-0.98, 0.5, 1.2),
    x_subdivisions=40,
    y_subdivisions=24,
    size=1,
    scale=(0.72, 0.46, 1),
)
f.rotation_euler = (math.pi / 2, 0, 0)
g = f.vertex_groups.new(name="free")
for v in f.data.vertices:
    g.add([v.index], min(1, (v.co.x + 0.36) / 0.5), "REPLACE")
mod(
    f,
    "WAVE",
    use_y=False,
    height=0.2,
    width=0.3,
    narrowness=5,
    speed=0.025,
    time_offset=-60,
    start_position_x=-0.5,
    vertex_group="free",
)
mod(f, "SOLIDIFY", thickness=0.006)
# the vase: a cylinder in a cage
v = prim(
    "primitive_cylinder_add",
    "Vase",
    blue,
    (-0.35, -0.25, 0.35),
    vertices=48,
    radius=0.2,
    depth=0.7,
    end_fill_type="NOTHING",
)
import bmesh

b = bmesh.new()
b.from_mesh(v.data)
bmesh.ops.subdivide_edges(
    b,
    edges=[e for e in b.edges if abs(e.verts[0].co.z - e.verts[1].co.z) > 0.1],
    cuts=24,
)
low = [e for e in b.edges if all(abs(x.co.z + 0.35) < 1e-5 for x in e.verts)]
bmesh.ops.contextual_create(b, geom=low)
b.to_mesh(v.data)
b.free()
for p in v.data.polygons:
    p.use_smooth = len(p.vertices) < 5
l = bpy.data.lattices.new("Cage")
l.points_u = l.points_v = 2
l.points_w = 5
l.interpolation_type_w = "KEY_CARDINAL"
l.interpolation_type_u = l.interpolation_type_v = "KEY_LINEAR"
c = add("Cage", l, v.location)
c.scale = (0.4, 0.4, 0.7)
c.hide_render = True
for i, p in enumerate(l.points):
    w = (0.7, 1.25, 0.95, 0.38, 0.8)[i // 4]
    p.co_deform = Vector((p.co.x * w, p.co.y * w, p.co.z))
mod(v, "LATTICE", object=c)
mod(v, "SOLIDIFY", thickness=0.018, offset=-1)
# the train: one straight row of waggons on a bent rail
r = bpy.data.curves.new("Rail", "CURVE")
r.dimensions = "3D"
r.bevel_depth = 0.008
s = r.splines.new("BEZIER")
s.bezier_points.add(3)
for p, x in zip(
    s.bezier_points,
    [(-1.5, -0.75, 0.02), (-0.2, -0.8, 0.02), (0.75, -0.55, 0.02), (1.45, 0.35, 0.02)],
):
    p.co = x
    p.handle_left_type = p.handle_right_type = "AUTO"
r = add("Rail", r)
r.data.materials.append(steel)
t = prim(
    "primitive_cube_add", "Train", green, (0, 0, 0), False, (0.3, 0.12, 0.13), size=1
)
for q in t.data.vertices:
    q.co += Vector((0.15, 0, 0.1))
bm = bmesh.new()
bm.from_mesh(t.data)
bmesh.ops.subdivide_edges(
    bm,
    edges=[e for e in bm.edges if abs(e.verts[0].co.x - e.verts[1].co.x) > 0.1],
    cuts=5,
)
bm.to_mesh(t.data)
bm.free()
mod(t, "BEVEL", width=0.012, segments=2, limit_method="ANGLE")
a = mod(t, "ARRAY", count=4, use_relative_offset=False, use_constant_offset=True)
a.constant_offset_displace = (0.34, 0, 0)
mod(t, "CURVE", object=r)
for k, x in ((1, 0.0), (48, 1.35)):
    t.location.x = x
    t.keyframe_insert("location", index=0, frame=k)
# a star laid onto a ball
ball = prim(
    "primitive_uv_sphere_add",
    "Ball",
    white,
    (0.35, 0.2, 0.3),
    segments=64,
    ring_count=32,
    radius=0.3,
)
P = [
    Vector(
        (
            math.sin(i * math.pi / 5) * (0.19 if i % 2 == 0 else 0.085),
            math.cos(i * math.pi / 5) * (0.19 if i % 2 == 0 else 0.085),
            0,
        )
    )
    for i in range(10)
]
bm = bmesh.new()
m = bm.verts.new((0, 0, 0))
R = [bm.verts.new(p) for p in P]
for i in range(10):
    bm.faces.new((m, R[(i + 1) % 10], R[i]))
bmesh.ops.subdivide_edges(bm, edges=bm.edges[:], cuts=7, use_grid_fill=True)
me = bpy.data.meshes.new("Star")
bm.to_mesh(me)
bm.free()
me.materials.append(red)
for p in me.polygons:
    p.use_smooth = True
st = add("Star", me, (0.33, -0.5, 0.36))
st.rotation_euler = (-math.pi / 2 + math.pi, 0, 0)
mod(
    st,
    "SHRINKWRAP",
    target=ball,
    wrap_method="PROJECT",
    use_project_z=True,
    use_negative_direction=True,
    offset=0.004,
)
# the plant leans after a handle
prim(
    "primitive_cone_add",
    "Pot",
    clay,
    (1.1, -0.2, 0.11),
    radius1=0.1,
    radius2=0.15,
    depth=0.22,
    vertices=40,
)
L = []
F = []
for i in range(9):
    a = i * 2.4
    h = 0.55 + 0.25 * ((i * 7) % 5) / 5
    q = Vector((math.cos(a), math.sin(a), 0))
    side = Vector((-q.y, q.x, 0))
    n = len(L)
    for k in range(13):
        u = k / 12
        w = 0.035 * math.sin(math.pi * min(1, u * 0.9 + 0.1)) + 0.001
        c = q * (0.03 + 0.3 * u * u) + Vector((0, 0, h * u * (1.25 - 0.35 * u)))
        L += [c - side * w, c + Vector((0, 0, -0.01)), c + side * w]
        if k:
            F += [
                (n + k * 3 - 3, n + k * 3 - 2, n + k * 3 + 1, n + k * 3),
                (n + k * 3 - 2, n + k * 3 - 1, n + k * 3 + 2, n + k * 3 + 1),
            ]
me = bpy.data.meshes.new("Plant")
me.from_pydata(L, [], F)
me.materials.append(green)
for p in me.polygons:
    p.use_smooth = True
pl = add("Plant", me, (1.1, -0.2, 0.2))
h = add("Handle", None, (1.1, -0.2, 0.9))
bpy.context.view_layer.update()
k = mod(pl, "HOOK", object=h, falloff_type="SMOOTH", falloff_radius=0.75, strength=1)
k.vertex_indices_set(list(range(len(L))))
k.center = (0, 0, 0.75)
k.matrix_inverse = h.matrix_world.inverted() @ pl.matrix_world
for f0, x in ((1, 0.0), (16, 0.28), (32, -0.28), (48, 0.0)):
    h.location.x = 1.1 + x
    h.keyframe_insert("location", frame=f0)


# light and camera
def lamp(n, at, e, size):
    d = bpy.data.lights.new(n, "AREA")
    d.energy = e
    d.size = size
    o = add(n, d, at)
    o.rotation_euler = (
        (Vector((0, 0, 0.4)) - o.location).to_track_quat("-Z", "Y").to_euler()
    )


lamp("Key", (-1.6, -2.6, 3.2), 110, 1.2)
lamp("Fill", (2.8, -1.6, 2.2), 45, 2.0)
w = bpy.data.worlds.new("World")
sc.world = w
w.use_nodes = True
w.node_tree.nodes["Background"].inputs[0].default_value = (0.45, 0.52, 0.6, 1)
w.node_tree.nodes["Background"].inputs[1].default_value = 0.5
d = bpy.data.cameras.new("Camera")
d.lens = 45
cam = add("Camera", d, (0.1, -4.9, 2.1))
cam.rotation_euler = (
    (Vector((0, 0, 0.5)) - cam.location).to_track_quat("-Z", "Y").to_euler()
)
sc.camera = cam
bpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1], compress=True)

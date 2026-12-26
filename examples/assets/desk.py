"""Makes desk.blend with Blender: a desk as people build one there, with modifiers, node
materials, a curve, text, a rig, lights, a camera and things that move.
Run: blender -b --python desk.py -- OUT.blend"""
import bpy, sys, math
from mathutils import Vector
out = sys.argv[sys.argv.index('--') + 1]
bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene
sc.frame_start, sc.frame_end, sc.render.fps = 1, 72, 24
link = sc.collection.objects.link

def mat(name, color, rough=.5, metal=0., **more):
    m = bpy.data.materials.new(name); m.use_nodes = True
    b = m.node_tree.nodes['Principled BSDF']
    b.inputs['Base Color'].default_value = (*color, 1)
    b.inputs['Roughness'].default_value = rough
    b.inputs['Metallic'].default_value = metal
    for k, v in more.items():
        b.inputs[k.replace('_', ' ')].default_value = v
    return m, m.node_tree, b

def put(ob, m, at=(0, 0, 0), smooth=True):
    ob.location = at
    ob.data.materials.append(m)
    if hasattr(ob.data, 'polygons'):
        for p in ob.data.polygons: p.use_smooth = smooth
    return ob

def box(name, size, at, m, bevel=.01):
    bpy.ops.mesh.primitive_cube_add(size=1); ob = bpy.context.object; ob.name = name
    ob.scale = size; bpy.ops.object.transform_apply(location=False, scale=True)
    put(ob, m, at, False)
    if bevel:
        b = ob.modifiers.new('Bevel', 'BEVEL'); b.width = bevel; b.segments = 3
    return ob

# Wood: a painted picture, packed into the file.
W = 128; img = bpy.data.images.new('grain', W, W)
px = []
for y in range(W):
    for x in range(W):
        u, v = x / W, y / W
        r = .5 + .5 * math.sin(40 * (v + .05 * math.sin(6.283 * u) + .02 * math.sin(12.566 * u + 9 * v)))
        r = .35 + .3 * r + .06 * math.sin(6.283 * 21 * v)
        px += [.62 * r + .16, .36 * r + .08, .17 * r + .03, 1]
img.pixels = px; img.pack()
wood, nt, b = mat('Wood', (1, 1, 1), .45)
t = nt.nodes.new('ShaderNodeTexImage'); t.image = img
mp = nt.nodes.new('ShaderNodeMapping'); mp.inputs['Scale'].default_value = (2, 2, 1)
co = nt.nodes.new('ShaderNodeTexCoord')
nt.links.new(co.outputs['UV'], mp.inputs['Vector']); nt.links.new(mp.outputs[0], t.inputs[0]); nt.links.new(t.outputs[0], b.inputs['Base Color'])
teal, *_ = mat('Teal', (.03, .22, .24), .35)
wall, *_ = mat('Wall', (.75, .69, .6), .9)
brass, *_ = mat('Brass', (.83, .58, .24), .25, 1.)
white, *_ = mat('China', (.85, .84, .8), .15)
coffee, *_ = mat('Coffee', (.05, .022, .01), .1)
leaf, *_ = mat('Leaf', (.06, .25, .05), .5)
clay, *_ = mat('Clay', (.55, .2, .1), .8)
paper, *_ = mat('Paper', (.8, .78, .72), .8)
red, *_ = mat('Red', (.6, .04, .03), .4)
cream, *_ = mat('Cream', (.8, .7, .5), .5)
glow, nt, b = mat('Bulb', (1, .8, .5), .5)
key = 'Emission Color' if 'Emission Color' in b.inputs else 'Emission'
b.inputs[key].default_value = (1, .62, .28, 1); b.inputs['Emission Strength'].default_value = 25

box('Table', (2.2, 1.1, .06), (0, 0, .72), wood, .015)
leg = box('Leg', (.07, .07, .7), (-1, -.45, .345), wood, .008)
a = leg.modifiers.new('Array', 'ARRAY'); a.count = 2; a.use_relative_offset = False; a.use_constant_offset = True; a.constant_offset_displace = (2, 0, 0)
a = leg.modifiers.new('Array2', 'ARRAY'); a.count = 2; a.use_relative_offset = False; a.use_constant_offset = True; a.constant_offset_displace = (0, .9, 0)
box('Wall', (6, .1, 3.4), (0, 1.1, 1.6), wall, 0)
floor, *_ = mat('Floor', (.26, .2, .17), .6)
box('Floor', (6, 5, .1), (0, -1.3, -.05), floor, 0)

# A cup: half an outline turned round, with a wall and a rounded handle from a curve.
def lathe(name, pts, m, at, steps=32, solid=0.):
    me = bpy.data.meshes.new(name)
    me.from_pydata([(x, 0, z) for x, z in pts], [(i, i + 1) for i in range(len(pts) - 1)], [])
    ob = bpy.data.objects.new(name, me); link(ob); put(ob, m, at)
    s = ob.modifiers.new('Screw', 'SCREW'); s.steps = s.render_steps = steps; s.use_merge_vertices = True; s.use_smooth_shade = True; s.use_normal_calculate = True
    if solid:
        k = ob.modifiers.new('Solidify', 'SOLIDIFY'); k.thickness = solid; k.offset = 0
        d = ob.modifiers.new('Subdivision', 'SUBSURF'); d.levels = d.render_levels = 1
    return ob
cup = lathe('Cup', [(0, .006), (.035, .006), (.045, .03), (.05, .1)], white, (.28, -.28, .75), solid=.007)
cv = bpy.data.curves.new('Handle', 'CURVE'); cv.dimensions = '3D'; cv.bevel_depth = .007; cv.bevel_resolution = 4
sp = cv.splines.new('BEZIER'); sp.bezier_points.add(2)
for p, x in zip(sp.bezier_points, [(.047, 0, .085), (.085, 0, .055), (.043, 0, .025)]):
    p.co = x; p.handle_left_type = p.handle_right_type = 'AUTO'
h = bpy.data.objects.new('Handle', cv); link(h); put(h, white); h.parent = cup
bpy.ops.mesh.primitive_cylinder_add(radius=.044, depth=.002, vertices=48); o = bpy.context.object; o.name = 'Coffee'; put(o, coffee, (0, 0, .078)); o.parent = cup
lathe('Saucer', [(0, .004), (.05, .004), (.085, .018)], white, (.28, -.28, .752), solid=.005)

# Lamp: joints under each other, a shade with a hole, a bulb, light.
foot = lathe('Foot', [(0, 0), (.1, 0), (.1, .012), (.02, .025), (0, .025)], brass, (-.7, .15, .75))
def rod(name, long, parent, at, turn):
    bpy.ops.mesh.primitive_cylinder_add(radius=.009, depth=long, vertices=20); o = bpy.context.object; o.name = name
    for v in o.data.vertices: v.co.z += long / 2
    put(o, brass, at); o.parent = parent; o.rotation_euler = turn; return o
low = rod('Lower arm', .38, foot, (0, 0, .02), (0, math.radians(-18), 0))
up = rod('Upper arm', .36, low, (0, 0, .38), (0, math.radians(75), 0))
shade = lathe('Shade', [(.025, .1), (.05, .085), (.1, -.03)], teal, (0, 0, .36), solid=.004)
shade.parent = up; shade.rotation_euler = (0, math.radians(-40), 0)
bpy.ops.mesh.primitive_uv_sphere_add(radius=.028, segments=24, ring_count=12); o = bpy.context.object; o.name = 'Bulb'; put(o, glow, (0, 0, .02)); o.parent = shade
la = bpy.data.lights.new('Lamp light', 'SPOT'); la.energy = 25; la.color = (1, .72, .42); la.spot_size = math.radians(125); la.spot_blend = .5; la.shadow_soft_size = .03
lo = bpy.data.objects.new('Lamp light', la); link(lo); lo.parent = shade; lo.location = (0, 0, -.02)
for f, v in [(1, -18), (36, -8), (72, -18)]:
    low.rotation_euler[1] = math.radians(v); low.keyframe_insert('rotation_euler', index=1, frame=f)

# A plant: one leaf, many times, in a pot.
pot = lathe('Pot', [(0, 0), (.07, 0), (.095, .15), (.085, .15), (.08, .13), (0, .13)], clay, (.8, .2, .75))
me = bpy.data.meshes.new('Leaf')
rows = [(0, .004), (.06, .03), (.14, .042), (.22, .03), (.3, .002)]
vs, fs = [], []
for i, (l, w) in enumerate(rows):
    z = .55 * l - 2.2 * l * l + .12 * l
    vs += [(l, -w, z + w * .35), (l, 0, z), (l, w, z + w * .35)]
for i in range(len(rows) - 1):
    k = i * 3; fs += [(k, k + 3, k + 4, k + 1), (k + 1, k + 4, k + 5, k + 2)]
me.from_pydata(vs, [], fs); me.materials.append(leaf)
for p in me.polygons: p.use_smooth = True
for i in range(22):
    o = bpy.data.objects.new('Leaf', me); link(o); o.parent = pot
    s = 1.15 - .028 * i
    o.location = (0, 0, .12 + .004 * i); o.scale = (s, s, s)
    o.rotation_euler = (0, math.radians(-12 - i * 3.0), i * 2.39996)
    if i == 0:
        m = o.modifiers.new('Subdivision', 'SUBSURF'); m.levels = m.render_levels = 1

# Books, one with letters on its back.
for i, (m, w, hh) in enumerate([(red, .05, .27), (teal, .035, .24), (cream, .045, .29), (red, .03, .25)]):
    x = -.28 + sum([.05, .035, .045, .03][:i]) + w / 2 + .003 * i
    bk = box('Book %d' % i, (w, .19, hh), (x, .38, .75 + hh / 2), m, .004)
    box('Pages %d' % i, (w - .012, .19, hh - .016), (x, .385, .75 + hh / 2), paper, 0)
tx = bpy.data.curves.new('Sign', 'FONT'); tx.body = 'hello'; tx.size = .2; tx.extrude = .02; tx.bevel_depth = .003; tx.align_x = 'CENTER'
o = bpy.data.objects.new('Sign', tx); link(o); put(o, brass, (.32, .3, .752)); o.rotation_euler = (math.radians(90), 0, math.radians(-6))

# A toy that hops and waves: one skin over three bones, a shape key for its squeeze.
ar = bpy.data.armatures.new('Rig'); rig = bpy.data.objects.new('Rig', ar); link(rig); bpy.context.view_layer.objects.active = rig
bpy.ops.object.mode_set(mode='EDIT')
last = None
for i in range(3):
    e = ar.edit_bones.new('spine%d' % i); e.head = (0, 0, .07 * i); e.tail = (0, 0, .07 * (i + 1)); e.parent = last; last = e
bpy.ops.object.mode_set(mode='OBJECT')
vs, fs = [], []; N, R = 24, [(0, .001), (0, .05), (.03, .062), (.07, .058), (.1, .045), (.12, .04), (.15, .055), (.18, .055), (.205, .035), (.213, .001)]
for z, r in R:
    for k in range(N): vs.append((r * math.cos(6.28318 * k / N), r * math.sin(6.28318 * k / N), z))
for i in range(len(R) - 1):
    for k in range(N): fs.append((i * N + k, i * N + (k + 1) % N, (i + 1) * N + (k + 1) % N, (i + 1) * N + k))
me = bpy.data.meshes.new('Toy'); me.from_pydata(vs, [], fs); toy = bpy.data.objects.new('Toy', me); link(toy); put(toy, cream)
me.materials.append(red)
for p in me.polygons:
    if vs[p.vertices[0]][2] < .1: p.material_index = 1
toy.shape_key_add(name='Basis'); sk = toy.shape_key_add(name='Squeeze')
for i, v in enumerate(vs): sk.data[i].co = (v[0] * 1.25, v[1] * 1.25, v[2] * .7)
for i in range(3):
    g = toy.vertex_groups.new(name='spine%d' % i)
    for k, v in enumerate(vs):
        w = max(0., 1 - abs(v[2] / .07 - .5 - i)) if .035 < v[2] < .175 else float(i == (0 if v[2] <= .035 else 2))
        if w > 0: g.add([k], w, 'REPLACE')
m = toy.modifiers.new('Armature', 'ARMATURE'); m.object = rig; toy.parent = rig
eye, *_ = mat('Eye', (.01, .01, .01), .1)
for s in (-1, 1):
    bpy.ops.mesh.primitive_uv_sphere_add(radius=.009, segments=16, ring_count=8); o = bpy.context.object; o.name = 'Eye'
    put(o, eye); o.parent = rig; o.parent_type = 'BONE'; o.parent_bone = 'spine2'; o.location = (.02 * s, -.026, -.049) if False else (.02 * s, -.027 + .0, -.0)
    o.location = (.02 * s, -.03, .052)
rig.location = (-.12, -.3, .75); rig.rotation_euler[2] = math.radians(-20)
for k in range(4):
    f = 1 + 18 * k
    for df, z, q in [(0, .75, .8), (4, .75, 0.), (9, .85, 0.), (14, .75, 0.)]:
        rig.location[2] = z; rig.keyframe_insert('location', index=2, frame=f + df)
        sk.value = q; sk.keyframe_insert('value', frame=f + df)
for f, x in [(1, 0), (18, .3), (36, 0), (54, -.3), (72, 0)]:
    for b in rig.pose.bones[1:]:
        b.rotation_mode = 'XYZ'; b.rotation_euler = (0, 0, 0); b.rotation_euler[2] = x; b.keyframe_insert('rotation_euler', frame=f)

ar = bpy.data.lights.new('Window', 'AREA'); ar.energy = 60; ar.size = 1.6; ar.color = (.75, .86, 1)
o = bpy.data.objects.new('Window', ar); link(o); o.location = (2.2, -1.8, 2.4)
aim = bpy.data.objects.new('Aim', None); link(aim); aim.location = (0, 0, .88)
c = o.constraints.new('TRACK_TO'); c.target = aim; c.track_axis = 'TRACK_NEGATIVE_Z'; c.up_axis = 'UP_Y'
cam = bpy.data.cameras.new('Camera'); cam.lens = 45; co = bpy.data.objects.new('Camera', cam); link(co); co.location = (.35, -2.35, 1.5)
c = co.constraints.new('TRACK_TO'); c.target = aim; c.track_axis = 'TRACK_NEGATIVE_Z'; c.up_axis = 'UP_Y'
sc.camera = co
w = bpy.data.worlds.new('World'); sc.world = w; w.use_nodes = True; w.node_tree.nodes['Background'].inputs[0].default_value = (.3, .36, .45, 1); w.node_tree.nodes['Background'].inputs[1].default_value = .35
sc.frame_set(1)
sc.render.resolution_x, sc.render.resolution_y = 1200, 800
sc.view_settings.view_transform = 'AgX'
try: bpy.ops.wm.save_as_mainfile(filepath=out, compress=True)
except RuntimeError as e: print(e)

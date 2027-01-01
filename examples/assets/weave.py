"""A brick wall, boards, a marble ball, a glazed bowl of cells, a rusty pipe and a planet: materials
of Blender made of nodes alone, without one picture, for `weave.jsonl`.
Run: blender -b --python weave.py -- weave.blend"""
import bpy, math, sys
from mathutils import Vector
bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene; sc.render.resolution_x, sc.render.resolution_y = 900, 600
class Mat:
    """`n` makes a node; a value that is a socket is linked."""
    def __init__(s, name, **fixed):
        s.m = bpy.data.materials.new(name); s.m.use_nodes = True; s.t = s.m.node_tree; s.b = [n for n in s.t.nodes if n.type == 'BSDF_PRINCIPLED'][0]; s.at = s.n('TexCoord', 'Object'); s.set(**fixed)
    def put(s, n, k, v):
        i = [q for q in n.inputs if q.identifier == k or q.name == k.replace('_', ' ')]; i = ([q for q in i if q.enabled] or i)[0]
        if isinstance(v, bpy.types.NodeSocket): s.t.links.new(v, i)
        else: i.default_value = v
    def n(s, kind, out=0, props={}, **ins):
        n = s.t.nodes.new('ShaderNode' + kind)
        for k, v in props.items(): setattr(n, k, v)
        for k, v in ins.items(): s.put(n, k, v)
        o = [q for q in n.outputs if q.enabled]; return o[out] if isinstance(out, int) else [q for q in o if q.name == out][0]
    def set(s, **ins):
        for k, v in ins.items(): s.put(s.b, k, v)
    def ramp(s, by, *stops, how='LINEAR'):
        r = s.n('ValToRGB', 0, Fac=by).node.color_ramp; r.interpolation = how
        while len(r.elements) < len(stops): r.elements.new(.5)
        for e, (p, c) in zip(r.elements, stops): e.position = p; e.color = (*c, 1)
        return [n for n in s.t.nodes if n.type == 'VALTORGB'][-1].outputs[0]
    def mix(s, by, a, b, how='MIX'): return s.n('Mix', -1, dict(data_type='RGBA', blend_type=how), Factor_Float=by, A_Color=a, B_Color=b)
    def scaled(s, x, y, z): return s.n('Mapping', 0, Vector=s.at, Scale=(x, y, z))
    def bump(s, h, far, by=1.): s.set(Normal=s.n('Bump', 0, Strength=by, Distance=far, Height=h))
def prim(f, n, m, at, smooth=True, scale=(1, 1, 1), **k):
    getattr(bpy.ops.mesh, f)(location=at, **k); o = bpy.context.object; o.name = n; o.data.materials.append(m.m)
    for v in o.data.vertices: v.co = Vector(a * b for a, b in zip(v.co, scale))
    for p in o.data.polygons: p.use_smooth = smooth
    return o
w = Mat('Bricks', Roughness=.85); q = w.n('Mapping', 0, Vector=w.at, Rotation=(-math.pi / 2, 0, 0))
b = w.n('TexBrick', 0, Vector=q, Color1=(.42, .1, .05, 1), Color2=(.23, .05, .035, 1), Mortar=(.42, .39, .35, 1), Scale=3., Mortar_Size=.018, Mortar_Smooth=.3)
w.set(Base_Color=w.mix(.5, b, w.n('TexNoise', 0, Vector=q, Scale=14., Detail=6.), 'OVERLAY'))
w.bump(w.n('Math', 0, dict(operation='MULTIPLY_ADD'), Value=b.node.outputs[1], Value_001=-1., Value_002=w.n('Math', 0, dict(operation='MULTIPLY'), Value=w.n('TexNoise', 0, Vector=q, Scale=40., Detail=4.), Value_001=.3)), .012)
prim('primitive_cube_add', 'Wall', w, (0, .9, .8), False, (3.6, .12, 1.7), size=1)
w = Mat('Boards', Roughness=.45); q = w.n('TexNoise', 0, Vector=w.scaled(1.2, 14, 14), Scale=2.2, Detail=5., Distortion=.6)
plank = w.n('TexBrick', 0, Vector=w.at, Color1=(.75, .75, .75, 1), Color2=(1, 1, 1, 1), Mortar=(.1, .1, .1, 1), Scale=1., Brick_Width=1.3, Row_Height=.22, Mortar_Size=.004)
w.set(Base_Color=w.mix(1., w.ramp(q, (.3, (.16, .065, .025)), (.7, (.48, .25, .11))), plank, 'MULTIPLY')); w.bump(q, .004, .6)
prim('primitive_cube_add', 'Floor', w, (0, -.1, -.05), False, (3.6, 2., .1), size=1)
w = Mat('Marble', Roughness=.12); v = w.n('TexWave', 1, dict(bands_direction='DIAGONAL'), Vector=w.at, Scale=1.3, Distortion=14., Detail=5., Detail_Scale=1.4)
w.set(Base_Color=w.ramp(v, (0., (.05, .055, .07)), (.12, (.5, .5, .52)), (.4, (.85, .84, .82))))
prim('primitive_uv_sphere_add', 'Marble ball', w, (-1.05, -.1, .36), segments=64, ring_count=32, radius=.36)
w = Mat('Glaze', Roughness=.18); c = w.n('TexVoronoi', 0, dict(feature='DISTANCE_TO_EDGE'), Vector=w.at, Scale=7.); one = w.n('TexVoronoi', 1, Vector=w.at, Scale=7.)
line = w.ramp(c, (.03, (0, 0, 0)), (.06, (1, 1, 1)))
w.set(Base_Color=w.mix(line, (.75, .62, .35, 1), w.mix(.75, one, (.01, .16, .3, 1)))); w.bump(line, .01)
import bmesh
o = prim('primitive_uv_sphere_add', 'Bowl', w, (-.2, -.35, .29), segments=64, ring_count=32, radius=.3); bm = bmesh.new(); bm.from_mesh(o.data); bmesh.ops.delete(bm, geom=[v for v in bm.verts if v.co.z > .12], context='VERTS'); bm.to_mesh(o.data); bm.free(); m = o.modifiers.new('Solidify', 'SOLIDIFY'); m.thickness = .025
w = Mat('Rust'); r = w.ramp(w.n('TexNoise', 0, Vector=w.at, Scale=4.5, Detail=8., Roughness=.62), (.47, (0, 0, 0)), (.56, (1, 1, 1)))
w.set(Base_Color=w.mix(r, (.55, .56, .58, 1), w.ramp(w.n('TexNoise', 0, Vector=w.at, Scale=22., Detail=5.), (.3, (.1, .025, .01)), (.7, (.42, .14, .035)))), Metallic=w.n('Invert', 0, Color=r), Roughness=w.n('MapRange', 0, Value=r, To_Min=.25, To_Max=.9)); w.bump(r, .006)
prim('primitive_cylinder_add', 'Pipe', w, (.55, .15, .55), vertices=64, radius=.17, depth=1.1).modifiers.new('Bevel', 'BEVEL').width = .02
w = Mat('Planet', Roughness=.55); h = w.n('TexNoise', 0, Vector=w.at, Scale=3.4, Detail=9., Roughness=.58)
w.set(Base_Color=w.ramp(h, (.0, (.005, .03, .12)), (.5, (.01, .12, .3)), (.515, (.55, .45, .25)), (.55, (.06, .2, .04)), (.64, (.2, .16, .1)), (.7, (.85, .87, .9)))); w.bump(w.n('Math', 0, dict(operation='MAXIMUM'), Value=h, Value_001=.51), .12)
prim('primitive_uv_sphere_add', 'Planet', w, (1.2, -.25, .33), segments=64, ring_count=32, radius=.33)
c = bpy.data.cameras.new('Camera'); c.lens = 42; cam = bpy.data.objects.new('Camera', c); sc.collection.objects.link(cam); sc.camera = cam; cam.location = (.15, -3.9, 1.25); cam.rotation_euler = (Vector((.02, 0, .47)) - cam.location).to_track_quat('-Z', 'Y').to_euler()
l = bpy.data.lights.new('Key', 'AREA'); l.energy = 170; l.size = 1.4; o = bpy.data.objects.new('Key', l); sc.collection.objects.link(o); o.location = (-2.2, -2.3, 2.9); o.rotation_euler = (Vector((0, 0, .3)) - o.location).to_track_quat('-Z', 'Y').to_euler()
sc.world = bpy.data.worlds.new('World'); sc.world.use_nodes = True; sc.world.node_tree.nodes['Background'].inputs[0].default_value = (.45, .52, .6, 1); sc.world.node_tree.nodes['Background'].inputs[1].default_value = .5
bpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1], compress=True)

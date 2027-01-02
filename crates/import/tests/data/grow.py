# Builds one object for each case, saves a file, and writes what Blender makes of them.
import bpy, sys, json, math, numpy as np
out = sys.argv[sys.argv.index('--')+1] if '--' in sys.argv else sys.argv[1]
V = bpy.app.version
bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene
CASES = {}
def case(f): CASES[f.__name__] = f; return f
class T:
    def __init__(s, name):
        s.t = bpy.data.node_groups.new(name, 'GeometryNodeTree')
        s.t.interface.new_socket('Geometry', in_out='INPUT', socket_type='NodeSocketGeometry')
        s.t.interface.new_socket('Geometry', in_out='OUTPUT', socket_type='NodeSocketGeometry')
        s.i = s.t.nodes.new('NodeGroupInput'); s.o = s.t.nodes.new('NodeGroupOutput')
        s.g = s.i.outputs[0]
    def n(s, kind, props=None, **inp):
        for p in ('GeometryNode', 'FunctionNode', 'ShaderNode', ''):
            try: n = s.t.nodes.new(p + kind); break
            except RuntimeError: n = None
        if n is None: raise Exception('no node ' + kind)
        for k, v in (props or {}).items():
            if hasattr(n, k) and not k.startswith('='): setattr(n, k, v)
            else:
                name = k.lstrip('=').replace('_', ' ').title()
                so = [x for x in n.inputs if x.name == name] or [x for x in n.inputs if x.type == 'MENU']
                so[0].default_value = v if '-' in v else v.replace('_', ' ').title()
        for k, v in inp.items(): s.set(n, k, v)
        return n
    def set(s, n, k, v):
        name = k.replace('_', ' ')
        if k.startswith('i') and k[1:].isdigit(): so = n.inputs[int(k[1:])]
        else:
            so = [x for x in n.inputs if x.name.lower() == name.lower() and x.enabled and not getattr(x,'is_unavailable',False)]
            if not so: raise Exception(f'{n.bl_idname} has no {name}: {[x.name for x in n.inputs if x.enabled]}')
            so = so[0]
        if isinstance(v, bpy.types.Node): v = first(v)
        if isinstance(v, bpy.types.NodeSocket): s.t.links.new(v, so)
        else: so.default_value = v
    def end(s, n):
        s.t.links.new(first(n) if isinstance(n, bpy.types.Node) else n, s.o.inputs[0])
def first(n): return [x for x in n.outputs if x.enabled and not getattr(x,'is_unavailable',False)][0]
def o_(n, name): return [x for x in n.outputs if x.name == name and x.enabled and not getattr(x,'is_unavailable',False)][0]
def base():
    bpy.ops.mesh.primitive_grid_add(x_subdivisions=4, y_subdivisions=3, size=2)
    return bpy.context.object
def cube():
    bpy.ops.mesh.primitive_cube_add(size=1); return bpy.context.object
def curve():
    bpy.ops.curve.primitive_bezier_curve_add(); return bpy.context.object
START = {}
def LEFT(t): return t.n('Compare', {'operation':'LESS_THAN'}, A=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0], B=-.3)
def start(f):
    def w(g): START[g.__name__] = f; return g
    return w

@case
def grid(t): t.end(t.n('MeshGrid', Size_X=2., Size_Y=1., Vertices_X=4, Vertices_Y=3))
@case
def cube_(t): t.end(t.n('MeshCube', Size=(1,2,3), Vertices_X=3, Vertices_Y=2, Vertices_Z=4))
@case
def circle_ngon(t): t.end(t.n('MeshCircle', {'fill_type':'NGON'}, Vertices=7, Radius=1.5))
@case
def circle_fan(t): t.end(t.n('MeshCircle', {'fill_type':'TRIANGLE_FAN'}, Vertices=7, Radius=1.5))
@case
def cyl(t): t.end(t.n('MeshCylinder', {'fill_type':'NGON'}, Vertices=9, Side_Segments=3, Radius=.7, Depth=1.5))
@case
def cyl_fan(t): t.end(t.n('MeshCylinder', {'fill_type':'TRIANGLE_FAN'}, Vertices=9, Side_Segments=2, Fill_Segments=3, Radius=.7, Depth=1.5))
@case
def cyl_open(t): t.end(t.n('MeshCylinder', {'fill_type':'NONE'}, Vertices=9, Side_Segments=2, Radius=.7, Depth=1.5))
@case
def cone(t): t.end(t.n('MeshCone', {'fill_type':'NGON'}, Vertices=8, Side_Segments=2, Radius_Top=0., Radius_Bottom=1., Depth=2.))
@case
def cone2(t): t.end(t.n('MeshCone', {'fill_type':'TRIANGLE_FAN'}, Vertices=8, Side_Segments=2, Fill_Segments=2, Radius_Top=.3, Radius_Bottom=1., Depth=2.))
@case
def uvs(t): t.end(t.n('MeshUVSphere', Segments=9, Rings=6, Radius=1.2))
@case
def ico(t): t.end(t.n('MeshIcoSphere', Subdivisions=3, Radius=1.2))
@case
def cyl_top(t):
    c = t.n('MeshCylinder', {'fill_type':'NGON'}, Vertices=9, Side_Segments=3, Radius=.7, Depth=1.5)
    t.end(t.n('ExtrudeMesh', Mesh=c, Selection=o_(c,'Top'), Offset_Scale=.6))
@case
def line_boxes(t):
    l = t.n('MeshLine', {'mode':'OFFSET'}, Count=5, Start_Location=(1,0,0), Offset=(0,.5,.3))
    t.end(t.n('InstanceOnPoints', Points=l, Instance=t.n('MeshCube', Size=(.2,.3,.1)), Rotation=(.3,.2,.1), Scale=(1,2,1)))
@case
def line_ends(t):
    l = t.n('MeshLine', {'mode':'END_POINTS','count_mode':'RESOLUTION'}, Resolution=.3, Start_Location=(1,0,0), Offset=(1,2,.3))
    t.end(t.n('InstanceOnPoints', Points=l, Instance=t.n('MeshCube', Size=(.2,.3,.1))))
@case
def setpos(t):
    p = t.n('InputPosition')
    w = t.n('Math', {'operation':'SINE'}, i0=t.n('SeparateXYZ', i0=p).outputs[0])
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', Z=w)))
@case
def noise(t):
    c = t.n('TexNoise', Scale=2.)
    t.end(t.n('SetPosition', Geometry=t.g, Offset=o_(c,'Color')))
@case
def index_rand(t):
    r = t.n('RandomValue', {'data_type':'FLOAT'}, Min=0., Max=1., Seed=3)
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', Z=r)))
@case
def rand_vec(t):
    r = t.n('RandomValue', {'data_type':'FLOAT_VECTOR'}, Min=(-.1,-.2,0), Max=(.1,.2,1), Seed=7)
    t.end(t.n('SetPosition', Geometry=t.g, Offset=r))
@case
def rand_int(t):
    r = t.n('RandomValue', {'data_type':'INT'}, Min=-3, Max=9, Seed=2)
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', Z=r)))
@case
def rand_bool(t):
    r = t.n('RandomValue', {'data_type':'BOOLEAN'}, Probability=.4, Seed=2)
    t.end(t.n('SetPosition', Geometry=t.g, Selection=r, Offset=(0,0,1)))
@case
def normal_extrude(t): t.end(t.n('ExtrudeMesh', Mesh=t.g, Offset_Scale=.3, Individual=True))
@case
def extrude_all(t): t.end(t.n('ExtrudeMesh', Mesh=t.g, Offset_Scale=.3, Individual=False))
@start(cube)
@case
def extrude_cube(t): t.end(t.n('ExtrudeMesh', Mesh=t.g, Offset_Scale=.3, Individual=True))
@start(cube)
@case
def extrude_cube_all(t):
    s = t.n('Compare', {'operation':'GREATER_THAN'}, A=t.n('SeparateXYZ', i0=t.n('InputNormal')).outputs[2], B=.5)
    e = t.n('ExtrudeMesh', Mesh=t.g, Selection=s, Offset_Scale=.3, Individual=False)
    e2 = t.n('ExtrudeMesh', Mesh=e, Selection=o_(e,'Side'), Offset_Scale=.2, Individual=True)
    t.end(t.n('ScaleElements', Geometry=e2, Selection=o_(e2,'Top'), Scale=.5))
@case
def extrude_edges(t): t.end(t.n('ExtrudeMesh', {'mode':'EDGES'}, Mesh=t.g, Offset=(0,0,1), Offset_Scale=.3))
@start(cube)
@case
def subdiv(t): t.end(t.n('SubdivideMesh', Mesh=t.g, Level=2))
@start(cube)
@case
def subsurf(t): t.end(t.n('SubdivisionSurface', Mesh=t.g, Level=2))
@start(cube)
@case
def flip(t): t.end(t.n('FlipFaces', Mesh=t.g))
@start(cube)
@case
def triang(t): t.end(t.n('Triangulate', Mesh=t.g))
@start(cube)
@case
def dual(t): t.end(t.n('DualMesh', Mesh=t.g))
@case
def dual_open(t): t.end(t.n('DualMesh', Mesh=t.g))
@case
def dual_keep(t): t.end(t.n('DualMesh', Mesh=t.g, Keep_Boundaries=True))
@start(cube)
@case
def split_edges(t):
    s = t.n('SplitEdges', Mesh=t.g)
    t.end(t.n('ScaleElements', Geometry=s, Scale=.7))
@case
def scale_edge(t): t.end(t.n('ScaleElements', {'domain':'EDGE'}, Geometry=t.g, Selection=t.n('Compare', {'data_type':'INT','operation':'LESS_THAN'}, A=t.n('InputIndex'), B=3), Scale=1.4))
@case
def merge(t): t.end(t.n('MergeByDistance', Geometry=t.g, Distance=.52))
@start(cube)
@case
def boolean(t):
    b = t.n('MeshBoolean', {'operation':'DIFFERENCE'})
    t.set(b, 'i0', t.g); t.set(b, 'i1', t.n('MeshUVSphere', Radius=.6))
    t.end(b)
@start(cube)
@case
def union(t):
    b = t.n('MeshBoolean', {'operation':'UNION'})
    t.set(b, 'i1', t.n('MeshUVSphere', Radius=.6)); t.t.links.new(t.g, b.inputs[1])
    t.end(b)
@case
def hull(t): t.end(t.n('ConvexHull', Geometry=t.n('SetPosition', Geometry=t.g, Offset=t.n('TexNoise').outputs[1])))
@case
def box(t): t.end(t.n('BoundBox', Geometry=t.n('SetPosition', Geometry=t.g, Offset=t.n('TexNoise').outputs[1])))
@case
def delete_points(t): t.end(t.n('DeleteGeometry', Geometry=t.g, Selection=t.n('Compare', {'data_type':'INT','operation':'LESS_THAN'}, A=t.n('InputIndex'), B=6)))
@case
def delete_faces(t): t.end(t.n('DeleteGeometry', {'domain':'FACE'}, Geometry=t.g, Selection=t.n('Compare', {'data_type':'INT','operation':'LESS_THAN'}, A=t.n('InputIndex'), B=3)))
@case
def delete_edges(t): t.end(t.n('DeleteGeometry', {'domain':'EDGE','mode':'EDGE_FACE'}, Geometry=t.g, Selection=LEFT(t)))
@case
def scale_faces(t): t.end(t.n('ScaleElements', Geometry=t.g, Selection=LEFT(t), Scale=.6))
@case
def scale_x(t): t.end(t.n('ScaleElements', {'scale_mode':'SINGLE_AXIS'}, Geometry=t.g, Selection=LEFT(t), Scale=.6, Axis=(1,0,0)))
@case
def merge_big(t): t.end(t.n('MergeByDistance', Geometry=t.g, Distance=.68))
@case
def merge_noise(t): t.end(t.n('MergeByDistance', Geometry=t.n('SetPosition', Geometry=t.g, Offset=t.n('TexNoise').outputs[1]), Distance=.5))
@case
def ico_order(t):
    for k in (4,): t.end(t.n('SetPosition', Geometry=t.n('MeshIcoSphere', Subdivisions=k), Offset=t.n('CombineXYZ', Z=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.01))))
@case
def uvs_order(t): t.end(t.n('SetPosition', Geometry=t.n('MeshUVSphere', Segments=9, Rings=6), Offset=t.n('CombineXYZ', Z=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.01))))
@case
def cube_order(t): t.end(t.n('SetPosition', Geometry=t.n('MeshCube', Vertices_X=3, Vertices_Y=4, Vertices_Z=5), Offset=t.n('CombineXYZ', Z=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.01))))
@case
def cyl_order(t): t.end(t.n('SetPosition', Geometry=t.n('MeshCylinder', {'fill_type':'TRIANGLE_FAN'}, Vertices=7, Side_Segments=3, Fill_Segments=3), Offset=t.n('CombineXYZ', Z=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.01))))
@case
def cube_faces(t): t.end(t.n('ExtrudeMesh', Mesh=t.n('MeshCube', Vertices_X=3, Vertices_Y=4, Vertices_Z=5), Offset_Scale=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.01)))
@case
def cyl_faces(t): t.end(t.n('ExtrudeMesh', Mesh=t.n('MeshCylinder', {'fill_type':'TRIANGLE_FAN'}, Vertices=7, Side_Segments=3, Fill_Segments=3), Offset_Scale=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.01)))
@case
def uvs_faces(t): t.end(t.n('ExtrudeMesh', Mesh=t.n('MeshUVSphere', Segments=9, Rings=6), Offset_Scale=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.01)))
@case
def ico_faces(t): t.end(t.n('ExtrudeMesh', Mesh=t.n('MeshIcoSphere', Subdivisions=3), Offset_Scale=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.002)))
@start(cube)
@case
def sub_order(t): t.end(t.n('SetPosition', Geometry=t.n('SubdivideMesh', Mesh=t.g, Level=2), Offset=t.n('CombineXYZ', Z=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.01))))
@case
def separate(t):
    s = t.n('SeparateGeometry', {'domain':'FACE'}, Geometry=t.g, Selection=t.n('Compare', {'data_type':'INT','operation':'LESS_THAN'}, A=t.n('InputIndex'), B=3))
    a = t.n('Transform', Geometry=s.outputs[1], Translation=(0,0,1))
    j = t.n('JoinGeometry'); t.t.links.new(s.outputs[0], j.inputs[0]); t.t.links.new(a.outputs[0], j.inputs[0]); t.end(j)
@case
def transform(t): t.end(t.n('Transform', Geometry=t.g, Translation=(1,2,3), Rotation=(.3,.4,.5), Scale=(1,2,-1)))
@case
def mirror_real(t):
    i = t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCube', Size=(.1,.2,.3)), Scale=(1,1,-1))
    t.end(t.n('RealizeInstances', Geometry=i))
@case
def mirror_inst(t):
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCube', Size=(.1,.2,.3)), Scale=(1,1,-1)))
@start(cube)
@case
def mirror_cube(t): t.end(t.n('Transform', Geometry=t.g, Scale=(1,1,-1)))
@case
def rot_inst(t):
    i = t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCone', Radius_Bottom=.1, Depth=.3))
    i = t.n('RotateInstances', Instances=i, Rotation=t.n('CombineXYZ', X=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('InputIndex'), i1=.2)))
    i = t.n('ScaleInstances', Instances=i, Scale=(1,2,1))
    i = t.n('TranslateInstances', Instances=i, Translation=(0,0,.5))
    t.end(t.n('RealizeInstances', Geometry=i))
@case
def pick(t):
    j = t.n('JoinGeometry')
    for k in (t.n('MeshCube', Size=(.1,.2,.3)), t.n('MeshIcoSphere', Radius=.1), t.n('MeshCone', Radius_Bottom=.1, Depth=.2)):
        t.t.links.new(t.n('GeometryToInstance', Geometry=k).outputs[0], j.inputs[0])
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=j, Pick_Instance=True, Instance_Index=t.n('InputIndex')))
@case
def to_points(t):
    p = t.n('MeshToPoints', {'mode':'FACES'}, Mesh=t.g)
    t.end(t.n('InstanceOnPoints', Points=p, Instance=t.n('MeshCube', Size=(.1,.2,.3))))
@case
def dup(t):
    d = t.n('DuplicateElements', {'domain':'FACE'}, Geometry=t.g, Amount=3)
    t.end(t.n('SetPosition', Geometry=d, Offset=t.n('CombineXYZ', Z=d.outputs[1])))
@case
def points(t):
    p = t.n('Points', Count=6, Position=t.n('CombineXYZ', X=t.n('InputIndex')))
    t.end(t.n('InstanceOnPoints', Points=p, Instance=t.n('MeshCube', Size=(.1,.2,.3))))
def tube(t, c, r=.1, k=6, caps=False, **kw): return t.n('CurveToMesh', Curve=c, Profile_Curve=t.n('CurvePrimitiveCircle', {'mode':'RADIUS'}, Resolution=k, Radius=r), Fill_Caps=caps, **kw)
@case
def c_line(t): t.end(tube(t, t.n('CurvePrimitiveLine', Start=(0,0,0), End=(1,2,3)), caps=True))
@case
def c_circle(t): t.end(tube(t, t.n('CurvePrimitiveCircle', {'mode':'RADIUS'}, Resolution=12, Radius=1.)))
@case
def c_arc(t): t.end(tube(t, t.n('CurveArc', {'mode':'RADIUS'}, Resolution=9, Radius=1., Start_Angle=.3, Sweep_Angle=4.)))
@case
def c_arc3(t): t.end(tube(t, t.n('CurveArc', {'mode':'POINTS'}, Resolution=9, Start=(-1,0,0), Middle=(0,2,1), End=(1,0,0))))
@case
def c_spiral(t): t.end(tube(t, t.n('CurveSpiral', Resolution=16, Rotations=2., Start_Radius=1., End_Radius=2., Height=2.)))
@case
def c_star(t): t.end(tube(t, t.n('CurveStar', Points=5, Inner_Radius=.5, Outer_Radius=1., Twist=.2), r=.05))
@case
def c_quad(t): t.end(tube(t, t.n('CurvePrimitiveQuadrilateral', {'mode':'TRAPEZOID'}, Height=2., Bottom_Width=3., Top_Width=1., Offset=.5), r=.05))
@case
def c_rect(t): t.end(tube(t, t.n('CurvePrimitiveQuadrilateral', {'mode':'RECTANGLE'}, Width=2., Height=1.), r=.05))
@case
def c_bez(t): t.end(tube(t, t.n('CurvePrimitiveBezierSegment', {'mode':'POSITION'}, Resolution=12)))
@case
def c_bezq(t): t.end(tube(t, t.n('CurveQuadraticBezier', Resolution=12)))
@start(curve)
@case
def c_obj(t): t.end(tube(t, t.g, caps=True))
@start(curve)
@case
def c_resample(t):
    r = t.n('ResampleCurve', {'mode':'COUNT'}, Curve=t.g, Count=7)
    t.end(t.n('InstanceOnPoints', Points=r, Instance=t.n('MeshCube', Size=(.1,.1,.1))))
@start(curve)
@case
def c_resample_l(t):
    r = t.n('ResampleCurve', {'mode':'LENGTH'}, Curve=t.g, Length=.3)
    t.end(t.n('InstanceOnPoints', Points=r, Instance=t.n('MeshCube', Size=(.1,.1,.1))))
@start(curve)
@case
def c_points(t):
    r = t.n('CurveToPoints', {'mode':'COUNT'}, Curve=t.g, Count=7)
    t.end(t.n('InstanceOnPoints', Points=r, Instance=t.n('MeshCone', Radius_Bottom=.05, Depth=.3), Rotation=o_(r,'Rotation')))
@start(curve)
@case
def c_trim(t): t.end(tube(t, t.n('TrimCurve', {'mode':'FACTOR'}, Curve=t.g, Start=.2, End=.7)))
@case
def c_fillet(t): t.end(tube(t, t.n('FilletCurve', {'mode':'POLY'}, Curve=t.n('CurvePrimitiveQuadrilateral', {'mode':'RECTANGLE'}, Width=2., Height=1.), Radius=.2, Count=4), r=.05))
@case
def c_fill(t): t.end(t.n('FillCurve', {'mode':'NGONS' if V[0]<5 else 'N-gons'}, Curve=t.n('CurveStar', Points=5, Inner_Radius=.5, Outer_Radius=1.)))
@case
def c_radius(t):
    l = t.n('ResampleCurve', {'mode':'COUNT'}, Curve=t.n('CurvePrimitiveLine', End=(0,0,2)), Count=5)
    f = t.n('SplineParameter')
    if V[0] < 5: t.end(tube(t, t.n('SetCurveRadius', Curve=l, Radius=f.outputs[0]), r=.3))
    else: t.end(tube(t, l, r=.3, Scale=f.outputs[0]))
@case
def c_mesh(t): t.end(tube(t, t.n('MeshToCurve', Mesh=t.g, Selection=t.n('Compare', {'data_type':'INT','operation':'EQUAL'}, A=o_(t.n('InputMeshEdgeNeighbors'),'Face Count'), B=1)), r=.05))
@case
def sample_near(t):
    p = t.n('Proximity', {'target_element':'FACES'})
    t.set(p, 'i0', t.n('MeshIcoSphere', Radius=.5, Subdivisions=3))
    t.end(t.n('SetPosition', Geometry=t.g, Position=p.outputs[0]))
@case
def raycast(t):
    r = t.n('Raycast'); t.set(r, 'i0', t.n('MeshIcoSphere', Radius=.8, Subdivisions=3))
    so = {x.name: x for x in r.inputs if x.enabled}
    t.t.links.new(t.n('VectorMath', {'operation':'ADD'}, i0=t.n('InputPosition'), i1=(0,0,5)).outputs[0], so['Source Position'])
    t.end(t.n('SetPosition', Geometry=t.g, Selection=r.outputs[0], Position=r.outputs[1]))
@case
def capture(t):
    if V[0] < 5: c = t.n('CaptureAttribute', {'data_type':'FLOAT_VECTOR'}, Geometry=t.g, Value=t.n('InputPosition')); v = o_(c, 'Attribute')
    else:
        c = t.n('CaptureAttribute', Geometry=t.g); c.capture_items.new('VECTOR', 'Value'); t.set(c, 'Value', t.n('InputPosition')); v = o_(c, 'Value')
    m = t.n('SetPosition', Geometry=c, Position=(0,0,0))
    t.end(t.n('SetPosition', Geometry=m, Position=t.n('VectorMath', {'operation':'MULTIPLY'}, i0=v, i1=(1,2,1))))
@case
def stored(t):
    s = t.n('StoreNamedAttribute', {'data_type':'FLOAT','domain':'FACE'}, Geometry=t.g, Name='w', Value=t.n('InputIndex'))
    t.end(t.n('SetPosition', Geometry=s, Offset=t.n('CombineXYZ', Z=t.n('InputNamedAttribute', {'data_type':'FLOAT'}, Name='w'))))
@case
def obj_info(t):
    o = bpy.data.objects['_other']
    i = t.n('ObjectInfo', {'transform_space':'RELATIVE'}, Object=o)
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=o_(i,'Geometry'), Scale=(.2,.2,.2)))
@case
def obj_rel(t): t.end(o_(t.n('ObjectInfo', {'transform_space':'RELATIVE'}, Object=bpy.data.objects['_other']), 'Geometry'))
@case
def coll(t): t.end(t.n('CollectionInfo', {'transform_space':'RELATIVE'}, Collection=bpy.data.collections['_set']))
@case
def coll_pick(t):
    c = t.n('CollectionInfo', {'transform_space':'ORIGINAL'}, Collection=bpy.data.collections['_set'], Separate_Children=True, Reset_Children=True)
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=c, Pick_Instance=True))
@case
def group(t):
    k = bpy.data.node_groups.new('inner', 'GeometryNodeTree')
    k.interface.new_socket('Geometry', in_out='INPUT', socket_type='NodeSocketGeometry'); h = k.interface.new_socket('High', in_out='INPUT', socket_type='NodeSocketFloat'); h.default_value=.4
    k.interface.new_socket('Geometry', in_out='OUTPUT', socket_type='NodeSocketGeometry')
    a, b = k.nodes.new('NodeGroupInput'), k.nodes.new('NodeGroupOutput'); c = k.nodes.new('ShaderNodeCombineXYZ'); p = k.nodes.new('GeometryNodeSetPosition')
    k.links.new(a.outputs[0], p.inputs[0]); k.links.new(a.outputs[1], c.inputs[2]); k.links.new(c.outputs[0], p.inputs['Offset']); k.links.new(p.outputs[0], b.inputs[0])
    g = t.t.nodes.new('GeometryNodeGroup'); g.node_tree = k; t.t.links.new(t.g, g.inputs[0])
    h = t.t.nodes.new('GeometryNodeGroup'); h.node_tree = k; t.t.links.new(g.outputs[0], h.inputs[0]); h.inputs[1].default_value = 1.
    t.end(h)
@case
def switch(t):
    s = t.n('Switch', {'input_type':'GEOMETRY'}, Switch=True); s.inputs['False']; t.set(s, 'False', t.g); t.set(s, 'True', t.n('MeshCube'))
    t.end(s)
@case
def neighbours(t):
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', Z=t.n('InputMeshVertexNeighbors').outputs[0])))
@case
def stats(t):
    s = t.n('AttributeStatistic', Geometry=t.g, Attribute=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0])
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', Z=o_(s,'Standard Deviation'))))
@case
def accumulate(t):
    s = t.n('AccumulateField', Value=.1)
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', Z=o_(s,'Leading'), X=o_(s,'Total'))))
@case
def blur(t):
    s = t.n('BlurAttribute', {'data_type':'FLOAT'}, Value=t.n('Compare', {'data_type':'INT','operation':'EQUAL'}, A=t.n('InputIndex'), B=6), Iterations=2)
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', Z=s)))
@case
def rotate_vec(t):
    t.end(t.n('SetPosition', Geometry=t.g, Position=t.n('VectorRotate', {'rotation_type':'EULER_XYZ'}, Vector=t.n('InputPosition'), Rotation=(.3,.5,.9))))
@case
def align(t):
    if V[0] < 5: a = t.n('AlignEulerToVector', {'axis':'Z'}, Vector=(1,.5,.3))
    else: a = t.n('AlignRotationToVector', {'axis':'Z'}, Vector=(1,.5,.3))
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCone', Radius_Bottom=.1, Depth=.4), Rotation=a))
@case
def maprange(t):
    m = t.n('MapRange', Value=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0], From_Min=-1., From_Max=.5, To_Min=0., To_Max=2.)
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', Z=m)))
@case
def voronoi(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', Z=t.n('TexVoronoi', Scale=3.).outputs[0])))
if V[0] >= 5:
    @case
    def repeat(t):
        a, b = t.t.nodes.new('GeometryNodeRepeatInput'), t.t.nodes.new('GeometryNodeRepeatOutput'); a.pair_with_output(b)
        b.repeat_items.clear(); b.repeat_items.new('GEOMETRY', 'Geometry')
        a.inputs['Iterations'].default_value = 4
        t.t.links.new(t.g, a.inputs['Geometry'])
        e = t.n('ExtrudeMesh', Mesh=a.outputs['Geometry'], Offset_Scale=.3, Individual=True)
        s = t.n('ScaleElements', Geometry=e, Selection=o_(e,'Top'), Scale=.7)
        t.t.links.new(s.outputs[0], b.inputs['Geometry']); t.end(b.outputs['Geometry'])

def put(m, s, v=None, name=None):
    if hasattr(m, 'properties'):
        k = getattr(m.properties.inputs, s.identifier)
        if name: k.type = 'ATTRIBUTE'; k.attribute_name = name
        else: k.value = v
    elif name: m[s.identifier + '_use_attribute'] = True; m[s.identifier + '_attribute_name'] = name
    else: m[s.identifier] = v
def mat(name, c):
    m = bpy.data.materials.get(name) or bpy.data.materials.new(name); m.use_nodes = True
    m.node_tree.nodes['Principled BSDF'].inputs[0].default_value = (*c, 1); return m
def less(t, k): return t.n('Compare', {'data_type':'INT','operation':'LESS_THAN'}, A=t.n('InputIndex'), B=k)
def up(t, v): return t.n('CombineXYZ', Z=v)
def strewn(t, **k): return t.n('InstanceOnPoints', Points=t.n('DistributePointsOnFaces', Mesh=t.g, **k), Instance=t.n('MeshCube', Size=(.01,.01,.01)))
@case
def strewn_even(t): t.end(strewn(t, Density=200., Seed=4))
@case
def strewn_part(t): t.end(strewn(t, Density=t.n('Math', {'operation':'MULTIPLY'}, i0=LEFT(t), i1=400.), Seed=1))
@case
def strewn_apart(t):
    t.end(t.n('InstanceOnPoints', Points=t.n('DistributePointsOnFaces', {'distribute_method':'POISSON'}, Mesh=t.g, Distance_Min=.08, Density_Max=500.), Instance=t.n('MeshCube', Size=(.01,.01,.01))))
@start(curve)
@case
def c_own_tilt(t):
    for p, v in zip(bpy.data.objects['c_own_tilt'].data.splines[0].bezier_points, (.4, 1.3)): p.tilt = v
    t.end(tube(t, t.g, k=3))
@start(curve)
@case
def c_own_radius(t):
    for p, v in zip(bpy.data.objects['c_own_radius'].data.splines[0].bezier_points, (.4, 1.3)): p.radius = v
    t.end(tube(t, t.g, k=3) if V[0] < 5 else t.n('CurveToMesh', Curve=t.g, Scale=t.n('InputRadius'), Profile_Curve=t.n('CurvePrimitiveCircle', {'mode':'RADIUS'}, Resolution=3, Radius=.1)))
def sides(name, c):
    def f(t): t.end(tube(t, c(t), k=3))
    f.__name__ = 'side_' + name; case(f)
for name, to in dict(x=(1,0,0), y=(0,1,0), up=(0,0,1), down=(0,0,-1), steep=(.1,.05,1), slant=(1,2,3)).items(): sides(name, lambda t, to=to: t.n('CurvePrimitiveLine', Start=(0,0,0), End=to))
sides('ring', lambda t: t.n('CurvePrimitiveCircle', {'mode':'RADIUS'}, Resolution=7, Radius=1.))
sides('spiral', lambda t: t.n('CurveSpiral', Resolution=8, Rotations=1.5, Start_Radius=1., End_Radius=.5, Height=1.))
sides('loop', lambda t: t.n('SetPosition', **{'Geometry':t.n('CurvePrimitiveCircle', {'mode':'RADIUS'}, Resolution=9, Radius=1.), 'Offset':t.n('CombineXYZ', Z=t.n('Math', {'operation':'SINE'}, i0=t.n('InputIndex')))}))
def bent(**k):
    def f():
        bpy.ops.curve.primitive_bezier_curve_add(); o = bpy.context.object; c = o.data; c.bevel_depth = .1; c.bevel_resolution = 1
        for p, v, h in zip(c.splines[0].bezier_points, (.4, 1.3), (0, .5)): p.tilt = v; p.co.z = h; p.radius = .6 + h
        for a, b in k.items(): setattr(c, a, b)
        return o
    return f
@start(bent())
@case
def own_round(t): t.end(t.g)
@start(bent(extrude=.2))
@case
def own_band(t): t.end(t.g)
@start(bent(extrude=.2, bevel_depth=0))
@case
def own_strip(t): t.end(t.g)
import os
FONT = bpy.data.fonts.load(os.path.join(os.path.dirname(os.path.abspath(__file__)), '../../../geometry/fonts/DejaVuSans-Bold.ttf')); FONT.pack()
def words(name, s, **k):
    def f(t):
        # The letters as they are, on a plate.
        more = {a: b for a, b in k.items() if V[0] >= 5 or a not in ('Align X', 'Align Y', 'Pivot Point')}
        how = {} if V[0] >= 5 else {{'Align X':'align_x', 'Align Y':'align_y', 'Pivot Point':'pivot_mode'}[a]: b.upper().replace(' ', '_') for a, b in k.items() if a in ('Align X', 'Align Y', 'Pivot Point')}
        n = t.n('StringToCurves', how, String=s(t) if callable(s) else s, **more)
        if V[0] >= 5: n.inputs['Font'].default_value = FONT
        else: n.font = FONT
        t.end(t.n('FillCurve', Curve=n))
    f.__name__ = 'words_' + name; case(f)
words('plain', 'Hi, gO 8%')
words('rows', 'To\nlong', Size=.5)
words('wide', 'a b\nc', **{'Character Spacing':1.5, 'Word Spacing':2., 'Line Spacing':1.5})
words('wider', 'ab', **{'Character Spacing':3.})
words('boxed', 'one two three four', **{'Text Box Width':2.})
for a in ('Left', 'Center', 'Right', 'Justify', 'Flush'):
    words('x_' + a, 'one two three\nfour', **{'Align X':a, 'Text Box Width':2.5})
for a in ('Top', 'Middle', 'Bottom', 'Bottom Baseline'): words('y_' + a.replace(' ', '_'), 'one\ntwo', **{'Align Y':a})
words('middle', 'one\ntwo', **{'Align X':'Center'})
if V[0] < 5: NUM = lambda t, v, **k: t.n('ValueToString', Value=v, **k)
else: NUM = lambda t, v, **k: t.n('ValueToString', Value=v, **k)
def joined(t, *s):
    n = t.n('StringJoin', Delimiter='-')
    for q in s: t.t.links.new(q.outputs[0] if hasattr(q, 'outputs') else q, n.inputs['Strings'])
    return n
def said(t, s):
    n = t.n('InputString'); n.string = s; return n
words('number', lambda t: joined(t, said(t, 'a'), NUM(t, 3.14159, Decimals=2), NUM(t, 7.6)))
words('cut', lambda t: t.n('SliceString', String=t.n('ReplaceString', String='one two one', Find='one', Replace='x'), Position=1, Length=5))
@case
def words_long(t): up(t, t.n('StringLength', String='seven77').outputs[0])
@case
def words_same(t):
    n = t.n('Compare', {'data_type':'STRING', 'operation':'EQUAL'}); so = [s for s in n.inputs if s.type == 'STRING']; so[0].default_value = so[1].default_value = 'ab'
    up(t, t.n('Switch', {'input_type':'FLOAT'}, Switch=n, true=.7, false=.2))
@case
def words_line(t):
    n = t.n('StringToCurves', String='ab\ncd')
    if V[0] >= 5: n.inputs['Font'].default_value = FONT
    else: n.font = FONT
    t.end(t.n('FillCurve', Curve=t.n('TranslateInstances', Instances=n, Translation=t.n('CombineXYZ', Z=n.outputs['Line']))))
def pivoted(name):
    def f(t):
        k = {} if V[0] >= 5 else {'pivot_mode': name.upper().replace(' ', '_')}
        n = t.n('StringToCurves', k, String='gT', **({'Pivot Point':name} if V[0] >= 5 else {}))
        if V[0] >= 5: n.inputs['Font'].default_value = FONT
        else: n.font = FONT
        t.end(t.n('FillCurve', Curve=t.n('ScaleInstances', Instances=n, Scale=(.5,.5,.5), Center=n.outputs['Pivot Point'])))
    f.__name__ = 'pivot_' + name.replace(' ', '_'); case(f)
for a in ('Midpoint', 'Top Left', 'Top Center', 'Top Right', 'Bottom Left', 'Bottom Center', 'Bottom Right'): pivoted(a)
if V[0] >= 5:
    words('form', lambda t: t.n('FormatString', Format='a{}b'))
    def form(s, *v):
        def f(t):
            n = t.n('FormatString', Format=s)
            for k, x in enumerate(v): n.format_items.new({float:'FLOAT', int:'INT', str:'STRING'}[type(x)], 'v%d' % k); n.inputs[k+1].default_value = x
            return n
        return f
    for k, a in enumerate((('{} {}', 7, 'ab'), ('{}', 2.5), ('{}', 3.), ('{:.2f}', 2.), ('{:04}', 42), ('{v1}{v0}', 1, 2), ('{1}{0}', 1, 2), ('{{{}}}', 1), ('{:6.1f}|', 2.), ('{:>4}|{:<4}|', 'a', 'b'), ('{}{}', 1), ('{:x}', 255), ('{} {', 1), ('{}', .1), ('{}', 123456.789))): words('form%d' % k, form(*a))
    words('upper', lambda t: t.n('SetStringCase', {}, String='Ab', Case='Uppercase'))
    words('lower', lambda t: t.n('SetStringCase', {}, String='Ab', Case='Lowercase'))
    words('turned', lambda t: t.n('ReverseString', String='Abc'))
    words('trimmed', lambda t: t.n('TrimString', String='  ab '))
    words('whole', lambda t: t.n('ValueToString', {'data_type':'INT'}, Value=29, Base=16, Padding=4))
    for k, (kind, which, i) in enumerate((('FindInString', 0, dict(String='abcabc', Search='c')), ('FindInString', 1, dict(String='abcabc', Search='c')), ('FindInString', 0, dict(String='abcabc', Search='c', Mode='From End')), ('FindInString', 0, dict(String='abc', Search='x')),
        ('MatchString', 0, dict(String='abc', Operation='Contains', Key='b')), ('MatchString', 0, dict(String='abc', Operation='Ends With', Key='b')), ('MatchString', 0, dict(String='abc', Operation='Starts With', Key='a')), ('StringToValue', 0, dict(String=' 12.5x')), ('StringToValue', 1, dict(String=' 12.5x')))):
        def f(t, kind=kind, which=which, i=i): up(t, t.n(kind, **i).outputs[which])
        f.__name__ = 'told_%d' % k; case(f)
    M4 = lambda t: t.n('CombineTransform', Translation=(.5,0,1), Rotation=(.3,.4,.5), Scale=(1,2,.5))
    def moved(name, g):
        def f(t): t.end(t.n('SetPosition', Geometry=t.g, Position=g(t)))
        f.__name__ = 'matrix_' + name; case(f)
    P = lambda t: t.n('InputPosition')
    moved('point', lambda t: t.n('TransformPoint', Vector=P(t), Transform=M4(t)))
    moved('way', lambda t: t.n('TransformDirection', Direction=P(t), Transform=M4(t)))
    moved('back', lambda t: t.n('TransformPoint', Vector=P(t), Transform=t.n('InvertMatrix', Matrix=M4(t))))
    moved('two', lambda t: t.n('TransformPoint', Vector=P(t), Transform=t.n('MatrixMultiply', i0=M4(t), i1=t.n('CombineTransform', Translation=(1,2,3), Rotation=(1,0,0)))))
    moved('over', lambda t: t.n('TransformPoint', Vector=P(t), Transform=t.n('TransposeMatrix', Matrix=M4(t))))
    moved('far', lambda t: t.n('ProjectPoint', Vector=P(t), Transform=t.n('CombineMatrix', **{'Column 1 Row 4':.2, 'Column 2 Row 1':.5})))
    moved('apart', lambda t: t.n('SeparateTransform', Transform=M4(t)).outputs['Scale'])
    moved('turned', lambda t: t.n('TransformPoint', Vector=P(t), Transform=t.n('SeparateTransform', Transform=M4(t)).outputs['Rotation']))
    moved('big', lambda t: t.n('CombineXYZ', X=t.n('SeparateXYZ', i0=P(t)).outputs[0], Y=t.n('SeparateXYZ', i0=P(t)).outputs[1], Z=t.n('MatrixDeterminant', Matrix=M4(t))))
    @case
    def matrix_copies(t):
        g = t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCube', Size=(.1,.1,.1)))
        t.end(t.n('SetInstanceTransform', Instances=g, Transform=t.n('MatrixMultiply', i0=M4(t), i1=t.n('InstanceTransform'))))
    @case
    def matrix_whole(t): t.end(t.n('Transform', Geometry=t.g, Mode='Matrix', Transform=M4(t)))
@case
def materials(t):
    a = t.n('SetMaterial', Geometry=t.g, Material=mat('red', (1,0,0)))
    b = t.n('SetMaterial', Geometry=a, Selection=less(t, 4), Material=mat('blue', (0,0,1)))
    t.end(b)
@case
def materials_inst(t):
    a = t.n('SetMaterial', Geometry=t.n('MeshCube', Size=(.1,.1,.3)), Material=mat('green', (0,1,0)))
    j = t.n('JoinGeometry'); i = t.n('InstanceOnPoints', Points=t.g, Instance=a)
    t.t.links.new(t.n('SetMaterial', Geometry=t.g, Material=mat('red', (1,0,0))).outputs[0], j.inputs[0]); t.t.links.new(i.outputs[0], j.inputs[0]); t.end(j)
@case
def inputs(t):
    s = t.t.interface.new_socket('High', in_out='INPUT', socket_type='NodeSocketFloat'); s.default_value = .25
    v = t.t.interface.new_socket('Push', in_out='INPUT', socket_type='NodeSocketVector'); v.default_value = (.1,0,0)
    t.later = lambda m: (put(m, s, .7), put(m, v, (.3,.2,.1)))
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('VectorMath', {'operation':'ADD'}, i0=up(t, t.i.outputs['High']), i1=t.i.outputs['Push'])))
@case
def by_name(t):
    s = t.t.interface.new_socket('W', in_out='INPUT', socket_type='NodeSocketFloat')
    def l(m):
        o = bpy.data.objects['by_name']; g = o.vertex_groups.new(name='paint'); g.add([0,1,2,7], .8, 'REPLACE'); g.add([8,9], .3, 'REPLACE')
        put(m, s, name='paint')
    t.later = l
    t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.i.outputs['W'])))
@case
def group_named(t):
    def l(m):
        o = bpy.data.objects['group_named']; g = o.vertex_groups.new(name='paint'); g.add([0,1,2,7], .8, 'REPLACE'); g.add([8,9], .3, 'REPLACE')
    t.later = l
    t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('InputNamedAttribute', {'data_type':'FLOAT'}, Name='paint'))))
@case
def face_index(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('FieldAtIndex', {'data_type':'FLOAT','domain':'POINT'}, Value=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0], Index=3))))
@case
def on_domain(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('FieldOnDomain', {'data_type':'FLOAT','domain':'FACE'}, Value=t.n('InputIndex')))))
@case
def sample_index(t):
    s = t.n('SampleIndex', {'data_type':'FLOAT_VECTOR','domain':'POINT'}, Geometry=t.n('MeshIcoSphere', Subdivisions=2), Value=t.n('InputPosition'), Index=t.n('InputIndex'))
    t.end(t.n('SetPosition', Geometry=t.g, Position=s))
@case
def sample_surface(t):
    s = t.n('SampleNearestSurface', {'data_type':'FLOAT_VECTOR'}); t.set(s, 'i0', t.n('MeshUVSphere', Radius=.7)); t.set(s, 'Value', t.n('InputPosition'))
    t.set(s, 'Sample Position', t.n('VectorMath', {'operation':'ADD'}, i0=t.n('InputPosition'), i1=(.03,.01,.2)))
    t.end(t.n('SetPosition', Geometry=t.g, Position=s))
@case
def sample_nearest(t):
    b = t.n('MeshIcoSphere', Subdivisions=3)
    k = t.n('SampleNearest', Geometry=b, Sample_Position=t.n('VectorMath', {'operation':'ADD'}, i0=t.n('InputPosition'), i1=(.03,.01,.2)))
    t.end(t.n('SetPosition', Geometry=t.g, Position=t.n('SampleIndex', {'data_type':'FLOAT_VECTOR'}, Geometry=b, Value=t.n('InputPosition'), Index=k)))
@case
def sample_curve(t):
    c = t.n('SampleCurve', {'mode':'FACTOR'}, Curves=t.n('CurvePrimitiveCircle', {'mode':'RADIUS'}, Resolution=20, Radius=1.), Factor=t.n('Math', {'operation':'DIVIDE'}, i0=t.n('InputIndex'), i1=20.))
    t.end(t.n('SetPosition', Geometry=t.g, Position=o_(c,'Position')))
@start(cube)
@case
def face_area(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('InputMeshFaceArea'))))
@start(cube)
@case
def edge_angle(t): t.end(t.n('ScaleElements', {'domain':'FACE'}, Geometry=t.n('SplitEdges', Mesh=t.g), Scale=t.n('InputMeshFaceArea')))
@start(cube)
@case
def edge_verts(t):
    e = t.n('InputMeshEdgeVertices')
    p = t.n('MeshToPoints', {'mode':'EDGES'}, Mesh=t.g)
    c = t.n('InstanceOnPoints', Points=p, Instance=t.n('MeshCube', Size=(.1,.1,.1)))
    t.end(c)
@start(cube)
@case
def face_islands(t):
    j = t.n('JoinGeometry'); t.t.links.new(t.g, j.inputs[0]); t.t.links.new(t.n('Transform', Geometry=t.g, Translation=(2,0,0)).outputs[0], j.inputs[0])
    t.end(t.n('SetPosition', Geometry=j, Offset=up(t, o_(t.n('InputMeshIsland'), 'Island Index'))))
@case
def color_ramp(t):
    r = t.n('ValToRGB', i0=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0]); r.color_ramp.elements[0].position = .2
    t.end(t.n('SetPosition', Geometry=t.g, Offset=o_(r,'Color')))
@case
def float_curve(t):
    c = t.n('FloatCurve', Value=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0]); c.mapping.curves[0].points.new(.3, .8); c.mapping.update()
    t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, c)))
@case
def mix(t):
    m = t.n('Mix', {'data_type':'VECTOR'}, Factor=.3, A=t.n('InputPosition'), B=(1,2,3))
    t.end(t.n('SetPosition', Geometry=t.g, Position=m))
@case
def clamp(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('Clamp', Value=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0], Min=-.3, Max=.4))))
@case
def boolmath(t):
    b = t.n('BooleanMath', {'operation':'XOR'}); t.set(b, 'i0', less(t, 7)); t.set(b, 'i1', LEFT(t))
    t.end(t.n('SetPosition', Geometry=t.g, Selection=b, Offset=(0,0,1)))
@case
def to_int(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('FloatToInt', {'rounding_mode':'FLOOR'}, Float=t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0], i1=3.3)))))
@case
def euler(t):
    if V[0] < 5: r = t.n('RotateEuler', {'type':'EULER','space':'OBJECT'}, Rotation=(.1,.2,.3), Rotate_By=(.5,.6,.7))
    else: r = t.n('RotateRotation', {'rotation_space':'GLOBAL'}, Rotation=(.1,.2,.3), Rotate_By=(.5,.6,.7))
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCone', Radius_Bottom=.1, Depth=.4), Rotation=r))
@case
def euler_local(t):
    if V[0] < 5: r = t.n('RotateEuler', {'type':'EULER','space':'LOCAL'}, Rotation=(.1,.2,.3), Rotate_By=(.5,.6,.7))
    else: r = t.n('RotateRotation', {'rotation_space':'LOCAL'}, Rotation=(.1,.2,.3), Rotate_By=(.5,.6,.7))
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCone', Radius_Bottom=.1, Depth=.4), Rotation=r))
@case
def align_pivot(t):
    k = 'AlignEulerToVector' if V[0] < 5 else 'AlignRotationToVector'
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCone', Radius_Bottom=.1, Depth=.4), Rotation=t.n(k, {'axis':'X','pivot_axis':'Z'}, Vector=(1,.5,.3))))
@case
def rot_inst_pivot(t):
    i = t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCone', Radius_Bottom=.1, Depth=.3), Rotation=(.1,.2,.3))
    i = t.n('RotateInstances', Instances=i, Rotation=(.5,.2,0), Pivot_Point=(.1,.2,.3), Local_Space=False)
    i = t.n('ScaleInstances', Instances=i, Scale=(1,2,.5), Center=(.1,0,.1), Local_Space=False)
    t.end(t.n('TranslateInstances', Instances=i, Translation=(0,.1,.5), Local_Space=False))
@case
def nested(t):
    a = t.n('InstanceOnPoints', Points=t.n('MeshCircle', Vertices=5, Radius=.15), Instance=t.n('MeshCube', Size=(.05,.05,.1)), Scale=(1,1,2))
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=a, Rotation=(.2,0,.3)))
@case
def squeezed(t):
    a = t.n('InstanceOnPoints', Points=t.n('MeshCircle', Vertices=5, Radius=.15), Instance=t.n('MeshCube', Size=(.05,.05,.1)), Rotation=(.5,.3,.2))
    t.end(t.n('InstanceOnPoints', Points=t.g, Instance=a, Scale=(1,3,1)))
@case
def many(t):
    i = t.n('InstanceOnPoints', Points=t.n('MeshGrid', Size_X=20., Size_Y=20., Vertices_X=60, Vertices_Y=60), Instance=t.n('MeshUVSphere', Radius=.1, Segments=8, Rings=6), Scale=(1,1,-1))
    t.end(i)
@start(curve)
@case
def c_bevel(t):
    def l(m): bpy.data.objects['c_bevel'].data.bevel_depth = .05
    t.later = l
    t.end(t.n('SetPosition', Geometry=t.g, Offset=(0,0,1)))
@start(curve)
@case
def c_reverse(t): t.end(t.n('FillCurve', {'mode':'TRIANGLES' if V[0]<5 else 'Triangles'}, Curve=t.n('CurvePrimitiveCircle', {'mode':'RADIUS'}, Resolution=9)))
@start(curve)
@case
def c_length(t): t.end(t.n('MeshCube', Size=t.n('CurveLength', Curve=t.g)))
@start(curve)
@case
def c_tilt(t): t.end(tube(t, t.n('SetCurveTilt', Curve=t.n('CurvePrimitiveBezierSegment', {'mode':'POSITION'}, Resolution=12), Tilt=.5), k=3))
@start(curve)
@case
def c_cyclic(t): t.end(tube(t, t.n('SetSplineCyclic', **{'Geometry' if V[0]<5 else 'Curve':t.n('ResampleCurve', {'mode':'COUNT'}, Curve=t.n('CurvePrimitiveBezierSegment', {'mode':'POSITION'}, Resolution=12), Count=8)}, Cyclic=True)))
@start(curve)
@case
def c_subdiv(t): t.end(tube(t, t.n('SubdivideCurve', Curve=t.n('CurvePrimitiveQuadrilateral', {'mode':'RECTANGLE'}, Width=2., Height=1.), Cuts=2), k=4))
@start(curve)
@case
def c_grow(t):
    c = t.n('CurveStar', Points=8, Inner_Radius=.5, Outer_Radius=1.)
    t.end(t.n('ExtrudeMesh', Mesh=t.n('FillCurve', {'mode':'NGONS' if V[0]<5 else 'N-gons'}, Curve=c), Offset_Scale=.4))
@case
def extrude_keep(t):
    e = t.n('ExtrudeMesh', Mesh=t.g, Offset_Scale=.2, Individual=False, Selection=less(t, 5))
    t.end(t.n('FlipFaces', Mesh=e, Selection=o_(e,'Side')))
@case
def extrude_verts(t):
    e = t.n('ExtrudeMesh', {'mode':'VERTICES'}, Mesh=t.g, Offset=(0,0,1), Offset_Scale=.4)
    t.end(tube(t, t.n('MeshToCurve', Mesh=e, Selection=o_(e,'Side')), r=.03))
@case
def crease(t): t.end(t.n('SubdivisionSurface', Mesh=t.n('ExtrudeMesh', Mesh=t.g, Offset_Scale=.5, Individual=False), Level=2))
@case
def corners(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('CornersOfFace', Face_Index=t.n('InputIndex')).outputs[0])))
@case
def of_vertex(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('EdgesOfVertex', Vertex_Index=t.n('InputIndex')).outputs[1])))
@case
def tri_modes(t): t.end(t.n('SetShadeSmooth', **{'Geometry' if V[0]<5 else 'Mesh':t.n('SetMaterialIndex', Geometry=t.g, Material_Index=1)}, Shade_Smooth=False))
@case
def bounds(t):
    b = t.n('BoundBox', Geometry=t.n('MeshIcoSphere', Radius=.7)); t.end(t.n('SetPosition', Geometry=t.g, Offset=b.outputs[2]))
@case
def sizes(t):
    d = t.n('AttributeDomainSize', Geometry=t.g); t.end(t.n('MeshCube', Size=t.n('CombineXYZ', X=d.outputs[0], Y=d.outputs[1], Z=d.outputs[2])))
@case
def self_obj(t): t.end(t.n('Transform', Geometry=t.g, Translation=t.n('ObjectInfo', Object=t.n('SelfObject')).outputs['Location']))
@case
def after(t):
    def l(m):
        o = bpy.data.objects['after']; s = o.modifiers.new('S', 'SOLIDIFY'); s.thickness = .2; a = o.modifiers.new('A', 'ARRAY'); a.count = 3
    t.later = l
    t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0], i1=.5))))
@case
def musgrave(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('TexNoise', Scale=3., Detail=4., Roughness=.7).outputs[0])))
@case
def white(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('TexWhiteNoise').outputs[0])))
@case
def wave(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('TexWave', Scale=.7).outputs[1])))
@case
def seconds(t):
    s = t.n('InputSceneTime'); t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', X=s.outputs[0], Y=s.outputs[1])))
@case
def endless(t): t.end(t.n('SetPosition', Geometry=t.g, Selection=t.n('InputNamedAttribute', {'data_type':'BOOLEAN'}, Name='nothing')))
@case
def nothing(t): t.end(t.n('DeleteGeometry', Geometry=t.g))
@case
def prox_edges(t):
    p = t.n('Proximity', {'target_element':'EDGES'}); t.set(p, 'i0', t.n('MeshCube', Size=(.5,.6,.7)))
    t.set(p, 'Source Position' if V[0] < 5 else 'Sample Position', t.n('VectorMath', {'operation':'ADD'}, i0=t.n('InputPosition'), i1=(.03,.01,.2)))
    t.end(t.n('SetPosition', Geometry=t.g, Position=p.outputs[0], Offset=up(t, p.outputs[1])))
@case
def topo(t):
    i = t.n('InputIndex'); k = t.n('CornersOfVertex', Vertex_Index=i, Sort_Index=1, Weights=t.n('Math', {'operation':'MULTIPLY'}, i0=i, i1=-1.)).outputs[0]
    f = t.n('FaceOfCorner', Corner_Index=k); v = t.n('VertexOfCorner', Corner_Index=t.n('OffsetCornerInFace', Corner_Index=k, Offset=-1))
    t.end(t.n('SetPosition', Geometry=t.g, Offset=t.n('CombineXYZ', X=f.outputs[0], Y=f.outputs[1], Z=v)))
if V[0] >= 5:
    @case
    def menu(t):
        s = t.t.nodes.new('GeometryNodeMenuSwitch'); s.data_type = 'GEOMETRY'; s.enum_items.clear()
        for k in 'AB': s.enum_items.new(k)
        t.t.links.new(t.g, s.inputs['A']); t.t.links.new(t.n('MeshCube').outputs[0], s.inputs['B']); s.inputs[0].default_value = 'B'; t.end(s.outputs[0])
    @case
    def index_switch(t):
        s = t.n('IndexSwitch', {'data_type':'GEOMETRY'}, Index=1); t.t.links.new(t.g, s.inputs[1]); t.t.links.new(t.n('MeshCube').outputs[0], s.inputs[2]); t.end(s)
    @case
    def sort(t): t.end(t.n('SetPosition', Geometry=t.n('SortElements', Geometry=t.g, Sort_Weight=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[1]), Offset=up(t, t.n('InputIndex'))))
    @case
    def set_geo_norm(t): t.end(t.n('SetPosition', Geometry=t.g, Offset=up(t, t.n('Math', {'operation':'MULTIPLY'}, i0=t.n('HashValue', {'data_type':'INT'}, Value=t.n('InputIndex')).outputs[0], i1=1e-9))))
    @case
    def dial(t):
        r = t.n('AxisAngleToRotation', Axis=(1,1,0), Angle=.7); t.end(t.n('Transform', Geometry=t.g, Rotation=r))
    @case
    def to_rot(t):
        r = t.n('AxesToRotation', {'primary_axis':'Z','secondary_axis':'X'}, Primary_Axis=(0,1,1), Secondary_Axis=(1,0,.2)); t.end(t.n('Transform', Geometry=t.g, Rotation=r))
    def zone(t, on, geo=None):
        a, b = t.t.nodes.new('GeometryNodeForeachGeometryElementInput'), t.t.nodes.new('GeometryNodeForeachGeometryElementOutput'); a.pair_with_output(b); b.domain = on
        t.t.links.new(geo or t.g, a.inputs['Geometry']); return a, b
    def id_(all, s): return [x for x in all if x.identifier.startswith(s)][0]
    @case
    def foreach(t):
        a, b = zone(t, 'FACE'); b.input_items.new('VECTOR', 'At')
        t.t.links.new(t.n('InputPosition').outputs[0], id_(a.inputs, 'Input_'))
        k = t.n('MeshCone', Radius_Bottom=.1, Depth=.3, Vertices=5); t.t.links.new(t.n('Math', {'operation':'ADD'}, i0=a.outputs['Index'], i1=3.).outputs[0], k.inputs['Vertices'])
        t.t.links.new(t.n('Transform', Geometry=k, Translation=id_(a.outputs, 'Input_')).outputs[0], b.inputs['Geometry']); t.end(id_(b.outputs, 'Generation_'))
    @case
    def foreach_up(t):
        a, b = zone(t, 'FACE')
        e = t.n('ExtrudeMesh', Mesh=a.outputs['Element'], Offset_Scale=t.n('RandomValue', Min=.1, Max=.8, ID=a.outputs['Index'], Seed=3), Individual=False)
        t.t.links.new(t.n('ScaleElements', Geometry=e, Selection=o_(e,'Top'), Scale=.6).outputs[0], b.inputs['Geometry']); t.end(id_(b.outputs, 'Generation_'))
    @case
    def foreach_main(t):
        a, b = zone(t, 'POINT'); b.main_items.new('FLOAT', 'High'); s = t.n('AttributeStatistic', {'data_type':'FLOAT'}, Geometry=a.outputs['Element'], Attribute=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[0])
        t.t.links.new(t.n('Math', {'operation':'MULTIPLY'}, i0=o_(s, 'Max'), i1=a.outputs['Index']).outputs[0], id_(b.inputs, 'Main_'))
        t.end(t.n('SetPosition', Geometry=b.outputs['Geometry'], Offset=up(t, id_(b.outputs, 'Main_'))))
    @case
    def foreach_inst(t):
        a, b = zone(t, 'INSTANCE', t.n('InstanceOnPoints', Points=t.g, Instance=t.n('MeshCube', Size=(.1,.1,.2))).outputs[0])
        t.t.links.new(t.n('Transform', Geometry=a.outputs['Element'], Translation=up(t, t.n('Math', {'operation':'MULTIPLY'}, i0=a.outputs['Index'], i1=.1))).outputs[0], b.inputs['Geometry']); t.end(id_(b.outputs, 'Generation_'))
    @case
    def sort_face(t): t.end(t.n('InstanceOnPoints', Points=t.n('MeshToPoints', {'mode':'FACES'}, Mesh=t.n('SortElements', {'domain':'FACE'}, Geometry=t.g, Sort_Weight=t.n('SeparateXYZ', i0=t.n('InputPosition')).outputs[1])), Instance=t.n('MeshCube', Size=(.1,.1,.1)), Scale=t.n('CombineXYZ', X=1., Y=1., Z=t.n('InputIndex'))))
def world(o):
    dg = bpy.context.evaluated_depsgraph_get(); tri = []; lines = []
    for i in dg.object_instances:
        own = i.parent.original if i.is_instance else i.object.original
        if own != o or i.object.type not in ('MESH','CURVE','POINTCLOUD'): continue
        if i.object.type == 'POINTCLOUD': continue
        m = i.object.data
        if not isinstance(m, bpy.types.Mesh):
            if i.is_instance: continue
            try: m = bpy.data.meshes.new_from_object(i.object, depsgraph=dg)
            except RuntimeError: continue
            if m is None: continue
        m.calc_loop_triangles()
        M = np.array(i.matrix_world); v = np.array([p.co[:] for p in m.vertices]).reshape(-1,3)
        if len(v) == 0: continue
        v = v @ M[:3,:3].T + M[:3,3]
        f = np.array([t.vertices[:] for t in m.loop_triangles]).reshape(-1,3).astype(int)
        t = v[f]
        if np.linalg.det(M[:3,:3]) < 0: t = t[:, ::-1]
        (tri if isinstance(i.object.data, bpy.types.Mesh) else lines).append(t)
    tri = tri or lines
    return np.concatenate(tri) if tri else np.zeros((0,3,3))
bpy.ops.mesh.primitive_monkey_add(location=(0,0,3), rotation=(.3,.2,.1)); bpy.context.object.name = '_other'
S_ = bpy.data.collections.new('_set'); sc.collection.children.link(S_)
for k, f in enumerate((bpy.ops.mesh.primitive_cube_add, bpy.ops.mesh.primitive_cone_add, bpy.ops.mesh.primitive_uv_sphere_add)):
    f(location=(k, 1, 0)); ob = bpy.context.object; ob.scale = (.1,.1,.2); ob.name = '_s%d' % k
    for c in ob.users_collection: c.objects.unlink(ob)
    S_.objects.link(ob)
want, bad = {}, {}
only = next((a[5:].split(',') for a in sys.argv if a.startswith('only=')), None)
for name, f in CASES.items():
    if only and name not in only: continue
    o = START.get(name, base)(); o.name = name
    t = T('nodes_' + name); m = o.modifiers.new('GN', 'NODES'); m.node_group = t.t
    try:
        f(t)
        if hasattr(t, 'later'): t.later(m)
    except Exception as e: bad[name] = str(e)[:300]; bpy.data.objects.remove(o); continue
bpy.context.view_layer.update()
for name in CASES:
    if name in bpy.data.objects: want[name] = world(bpy.data.objects[name])
def sums(t):
    """Of its triangles: how many, their area, their volume, the sum of where they face, some of the points."""
    c = np.cross(t[:,1]-t[:,0], t[:,2]-t[:,0]) if len(t) else np.zeros((0,3)); p = np.unique(t.reshape(-1,3).round(5), axis=0); p = p[::max(1, len(p)//24)]
    r = lambda v: [float('%.7g' % x) for x in np.ravel(v)]
    return [len(t), r(np.linalg.norm(c, axis=1).sum()/2)[0], r(np.einsum('ij,ij->i', t[:,0], np.cross(t[:,1], t[:,2])).sum()/6)[0] if len(t) else 0., r(c.sum(0)/2), [r(q) for q in p]]
if 'sums' in sys.argv: json.dump({k: sums(v) for k, v in want.items()}, open(out + '.blend.json', 'w'), separators=(',', ':'))
else: np.savez(out + '.npz', **want)
bpy.ops.wm.save_as_mainfile(filepath=out + '.blend', compress=True)
print('BAD', json.dumps(bad, indent=0))

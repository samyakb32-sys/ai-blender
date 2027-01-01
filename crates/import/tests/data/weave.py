"""Materials whose nodes make patterns, one to a small bent sheet, and the colours Cycles gives at
each of its points. Run: blender -b --python weave.py -- OUT.blend"""
import bpy, json, math, sys
out = sys.argv[-1]
bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene
V5 = bpy.app.version >= (5,)
N = 9
def sheet(name):
    me = bpy.data.meshes.new(name)
    at = lambda i, k: (i / (N - 1) * 1.3 - .41 + .013 * ((k * 7) % 3), k / (N - 1) * .9 - .27 + .011 * ((i * 5) % 4), .25 * math.sin(i * .5) + .03 * k)
    me.from_pydata([at(i, k) for k in range(N) for i in range(N)], [], [(k * N + i, k * N + i + 1, k * N + N + i + 1, k * N + N + i) for k in range(N - 1) for i in range(N - 1)])
    uv = me.uv_layers.new(name='UV')
    for l in me.loops:
        k, i = divmod(l.vertex_index, N); uv.data[l.index].uv = (i / (N - 1) * 1.6 - .2, k / (N - 1) * .9 + .05)
    return me
img = bpy.data.images.new('Small', 8, 8, alpha=True); img.pixels = [v for y in range(8) for x in range(8) for v in (x / 7, y / 7, (x ^ y) / 7, 1. if (x + y) % 3 else .2)]; img.pack()
class T:
    """One material: `n` makes a node; a value that is a socket is linked."""
    def __init__(s, name): s.m = bpy.data.materials.new(name); s.m.use_nodes = True; s.t = s.m.node_tree; s.b = [n for n in s.t.nodes if n.type == 'BSDF_PRINCIPLED'][0]
    def n(s, kind, out=0, props={}, **ins):
        n = s.t.nodes.new('ShaderNode' + kind)
        for k, v in props.items(): setattr(n, k, v)
        for k, v in ins.items():
            i = [q for q in n.inputs if q.identifier == k or q.name == k.replace('_', ' ')]
            i = ([q for q in i if q.enabled] or i)[0]
            if isinstance(v, bpy.types.NodeSocket): s.t.links.new(v, i)
            else: i.default_value = v
        o = [q for q in n.outputs if q.enabled]
        return o[out] if isinstance(out, int) else [q for q in o if q.name == out or q.identifier == out][0]
cases = []
def case(name, slot='Base Color'):
    def add(f): cases.append((name, slot, f)); return f
    return add
obj = lambda t: t.n('TexCoord', 'Object')
half = lambda t, v, a=.5, b=.5: t.n('Math', 0, dict(operation='MULTIPLY_ADD'), Value=v, Value_001=a, Value_002=b)
for d in '1D', '2D', '3D', '4D':
    for o in 0, 1: case(f'noise{d}{o}')(lambda t, d=d, o=o: t.n('TexNoise', o, dict(noise_dimensions=d), **({} if d == '1D' else dict(Vector=obj(t))), **(dict(W=t.n('SeparateXYZ', 0, Vector=obj(t))) if d in '1D4D' else {}), Scale=3.1, Detail=2.6, Roughness=.6, Lacunarity=2.3, Distortion=.7))
case('noise_raw')(lambda t: half(t, t.n('TexNoise', 0, dict(normalize=False), Vector=obj(t), Scale=2., Detail=1.3)))
case('within')(lambda t: t.n('TexNoise', 1, Scale=4.))
for k in 'MULTIFRACTAL', 'RIDGED_MULTIFRACTAL', 'HYBRID_MULTIFRACTAL', 'FBM', 'HETERO_TERRAIN':
    if V5: case('m' + k)(lambda t, k=k: half(t, t.n('TexNoise', 0, dict(noise_type=k, normalize=False), Vector=obj(t), Scale=3., Detail=2.4, Roughness=.55, Lacunarity=2.1, **({} if k in ('FBM', 'MULTIFRACTAL') else dict(Offset=.3)), **(dict(Gain=1.7) if k[0] in 'RH' and k[1] != 'E' else {})), .4, .3))
    else: case('m' + k)(lambda t, k=k: half(t, t.n('TexMusgrave', 0, dict(musgrave_type=k), Vector=obj(t), Scale=3., Detail=3.4, Dimension=.8, Lacunarity=2.1, **({} if k in ('FBM', 'MULTIFRACTAL') else dict(Offset=.3)), **(dict(Gain=1.7) if k[0] in 'RH' and k[1] != 'E' else {})), .4, .3))
for d in '1D', '2D', '3D', '4D':
    for f in 'F1', 'F2', 'SMOOTH_F1', 'DISTANCE_TO_EDGE', 'N_SPHERE_RADIUS':
        for o in ('Distance', 'Color', 'Position') if d in '2D3D' and f[0] in 'FS' else ('Distance',) if f[0] != 'N' else ('Radius',):
            case(f'cells{d}{f}{o}')(lambda t, d=d, f=f, o=o: t.n('TexVoronoi', o, dict(voronoi_dimensions=d, feature=f), **({} if d == '1D' else dict(Vector=obj(t))), **(dict(W=t.n('SeparateXYZ', 0, Vector=obj(t))) if d in '1D4D' else {}), Scale=2.7, Randomness=.85, **(dict(Smoothness=.6) if f[0] == 'S' else {})))
for m in 'MANHATTAN', 'CHEBYCHEV', 'MINKOWSKI':
    case('cells' + m)(lambda t, m=m: t.n('TexVoronoi', 0, dict(distance=m), Vector=obj(t), Scale=2., **(dict(Exponent=1.5) if m == 'MINKOWSKI' else {})))
for f in 'F1', 'F2', 'DISTANCE_TO_EDGE':
    for norm in False, True: case(f'layers{f}{norm}')(lambda t, f=f, norm=norm: t.n('TexVoronoi', 0, dict(feature=f, normalize=norm), Vector=obj(t), Scale=2., Detail=1.4, Roughness=.5, Lacunarity=2.2))
for d in '1D', '2D', '3D', '4D':
    for o in 0, 1: case(f'white{d}{o}')(lambda t, d=d, o=o: t.n('TexWhiteNoise', o, dict(noise_dimensions=d), **({} if d == '1D' else dict(Vector=t.n('VectorMath', 0, dict(operation='SNAP'), Vector=obj(t), Vector_001=(.25, .25, .25)))), **(dict(W=3.5) if d in '1D4D' else {})))
for k, p in (('bx', dict()), ('bd', dict(bands_direction='DIAGONAL', wave_profile='SAW')), ('rz', dict(wave_type='RINGS', rings_direction='Z', wave_profile='TRI')), ('rs', dict(wave_type='RINGS', rings_direction='SPHERICAL'))):
    case('wave' + k)(lambda t, p=p, k=k: t.n('TexWave', 1, p, Vector=obj(t), Scale=.8, Distortion=0. if k == 'bx' else 2.5, Detail=1.5, Detail_Scale=1.3, Phase_Offset=.6))
for k in 'LINEAR', 'QUADRATIC', 'EASING', 'DIAGONAL', 'SPHERICAL', 'QUADRATIC_SPHERE', 'RADIAL': case('grad' + k)(lambda t, k=k: t.n('TexGradient', 1, dict(gradient_type=k), Vector=obj(t)))
case('checker')(lambda t: t.n('TexChecker', 0, Vector=obj(t), Color1=(.9, .2, .1, 1), Color2=(.1, .3, .6, 1), Scale=3.))
case('brick')(lambda t: t.n('TexBrick', 0, Vector=obj(t), Color1=(.9, .2, .1, 1), Color2=(.1, .3, .6, 1), Mortar=(.5, .6, .1, 1), Scale=3., Mortar_Size=.06, Mortar_Smooth=.4, Bias=.1))
case('bricks')(lambda t: t.n('TexBrick', 0, dict(offset_frequency=3, offset=.3, squash=.6, squash_frequency=2), Vector=obj(t), Scale=4., Mortar_Size=.03))
for k in 'POINT', 'TEXTURE', 'VECTOR', 'NORMAL': case('map' + k)(lambda t, k=k: t.n('VectorMath', 0, dict(operation='MULTIPLY_ADD'), Vector=t.n('Mapping', 0, dict(vector_type=k), Vector=obj(t), Rotation=(.3, .7, 1.1), Scale=(1.5, .7, 2.), **({} if k in ('VECTOR', 'NORMAL') else dict(Location=(.2, -.3, .1)))), Vector_001=(.2, .2, .2), Vector_002=(.5, .5, .5)))
case('turned')(lambda t: t.n('VectorMath', 0, dict(operation='MULTIPLY_ADD'), Vector=t.n('VectorRotate', 0, Vector=obj(t), Center=(.1, .2, 0), Axis=(1, 2, 3), Angle=.8), Vector_001=(.3, .3, .3), Vector_002=(.5, .5, .5)))
case('turnedE')(lambda t: t.n('VectorMath', 0, dict(operation='MULTIPLY_ADD'), Vector=t.n('VectorRotate', 0, dict(rotation_type='EULER_XYZ', invert=True), Vector=obj(t), Center=(.1, .2, 0), Rotation=(.4, .5, .6)), Vector_001=(.3, .3, .3), Vector_002=(.5, .5, .5)))
def ramp(t, how):
    n = t.n('ValToRGB', 0, Fac=t.n('SeparateXYZ', 0, Vector=t.n('TexCoord', 'Generated'))).node; r = n.color_ramp; r.interpolation = how
    r.elements[0].position = .15; r.elements[0].color = (.1, .8, .2, 1); r.elements[1].position = .9; r.elements[1].color = (.9, .1, .7, 1); e = r.elements.new(.4); e.color = (.2, .1, 1, 1); e = r.elements.new(.6); e.color = (1, .9, .1, 1); return n.outputs[0]
for k in 'LINEAR', 'EASE', 'CONSTANT', 'B_SPLINE', 'CARDINAL': case('ramp' + k)(lambda t, k=k: ramp(t, k))
gen = lambda t: t.n('TexCoord', 'Generated')
MIX = ['MIX', 'DARKEN', 'MULTIPLY', 'BURN', 'LIGHTEN', 'SCREEN', 'DODGE', 'ADD', 'OVERLAY', 'SOFT_LIGHT', 'LINEAR_LIGHT', 'DIFFERENCE', 'EXCLUSION', 'SUBTRACT', 'DIVIDE', 'HUE', 'SATURATION', 'COLOR', 'VALUE']
for k in MIX: case('mix' + k)(lambda t, k=k: t.n('Mix', 'Result_Color', dict(data_type='RGBA', blend_type=k), Factor_Float=.7, A_Color=gen(t), B_Color=(.7, .3, .5, 1)))
case('mixby')(lambda t: t.n('Mix', 'Result_Color', dict(data_type='RGBA'), Factor_Float=t.n('TexImage', 1, dict(image=img)), A_Color=(.9, .1, .1, 1), B_Color=(.1, .2, .8, 1)))
case('hue')(lambda t: t.n('HueSaturation', 0, Hue=.65, Saturation=1.3, Value=.8, Fac=.9, Color=gen(t)))
case('bright')(lambda t: t.n('BrightContrast', 0, Color=gen(t), Bright=.1, Contrast=.4))
case('gamma')(lambda t: t.n('Gamma', 0, Color=gen(t), Gamma=1.8))
case('invert')(lambda t: t.n('Invert', 0, Color=gen(t), Fac=.8))
case('split')(lambda t: t.n('CombineColor', 0, dict(mode='HSV'), Red=t.n('SeparateColor', 2, Color=gen(t)), Green=t.n('SeparateColor', 1, dict(mode='HSL'), Color=gen(t)), Blue=t.n('RGBToBW', 0, Color=gen(t))))
def curve(t):
    n = t.n('RGBCurve', 0, Color=gen(t)).node; c = n.mapping.curves; c[3].points.new(.3, .6); c[0].points.new(.5, .2); c[1].points[0].location = (0, .4); n.mapping.update(); return n.outputs[0]
case('curve')(curve)
for k in 'LINEAR', 'STEPPED', 'SMOOTHSTEP', 'SMOOTHERSTEP': case('range' + k)(lambda t, k=k: t.n('MapRange', 0, dict(interpolation_type=k), Value=t.n('SeparateXYZ', 1, Vector=obj(t)), From_Min=-.1, From_Max=.5, To_Min=.9, To_Max=.2, **(dict(Steps=3.) if k == 'STEPPED' else {})))
for i, k in enumerate(['DIVIDE', 'POWER', 'LOGARITHM', 'SMOOTH_MIN', 'SMOOTH_MAX', 'MODULO', 'FLOORED_MODULO', 'WRAP', 'SNAP', 'PINGPONG', 'SINE', 'ARCTAN2', 'COMPARE', 'ROUND']): case('math' + k)(lambda t, k=k: half(t, t.n('Math', 0, dict(operation=k), Value=t.n('SeparateXYZ', 0, Vector=obj(t)), Value_001=.37, Value_002=.21), .3, .4))
case('image')(lambda t: t.n('HueSaturation', 0, Hue=.6, Color=t.n('TexImage', 0, dict(image=img))))
for k in 'CLIP', 'EXTEND', 'MIRROR': case('image' + k)(lambda t, k=k: t.n('Gamma', 0, Gamma=1.5, Color=t.n('TexImage', 0, dict(image=img, extension=k, interpolation='Closest' if k == 'CLIP' else 'Linear'), Vector=t.n('Mapping', 0, Vector=t.n('TexCoord', 'UV'), Scale=(2, 2, 2)))))
case('box')(lambda t: t.n('TexImage', 0, dict(image=img, projection='BOX', projection_blend=.3), Vector=obj(t)))
case('position')(lambda t: t.n('TexChecker', 0, Vector=t.n('NewGeometry', 'Position'), Scale=2.1))
case('rough', 'Roughness')(lambda t: t.n('TexNoise', 0, Scale=3.))
case('metal', 'Metallic')(lambda t: t.n('TexChecker', 1, Scale=3.))
case('bump', 'Normal')(lambda t: t.n('Bump', 0, Strength=.7, Distance=.2, Height=t.n('TexWave', 1, Vector=obj(t), Scale=.35)))
def dents():
    import numpy as np
    n = 64; x, y = np.meshgrid((np.arange(n) + .5) / n, (np.arange(n) + .5) / n); a = .5 * np.sin(x * 12.566); b = .4 * np.cos(y * 6.283); c = np.sqrt(1 - a * a - b * b)
    i = bpy.data.images.new('Dents', n, n); i.colorspace_settings.name = 'Non-Color'; i.pixels = np.stack([a * .5 + .5, b * .5 + .5, c * .5 + .5, c * 0 + 1], 2).ravel().tolist(); i.pack(); return i
case('dents', 'Normal')(lambda t: t.n('NormalMap', 0, Strength=.8, Color=t.n('TexImage', 0, dict(image=dents()), Vector=t.n('Mapping', 0, Vector=t.n('TexCoord', 'UV'), Scale=(.8, .8, 1)))))
def group(t):
    g = bpy.data.node_groups.new('Spots', 'ShaderNodeTree'); g.interface.new_socket('How many', in_out='INPUT', socket_type='NodeSocketFloat'); g.interface.new_socket('Spots', in_out='OUTPUT', socket_type='NodeSocketColor')
    a, b, v = g.nodes.new('NodeGroupInput'), g.nodes.new('NodeGroupOutput'), g.nodes.new('ShaderNodeTexVoronoi'); g.links.new(a.outputs[0], v.inputs['Scale']); g.links.new(v.outputs['Distance'], b.inputs[0])
    n = t.t.nodes.new('ShaderNodeGroup'); n.node_tree = g; n.inputs[0].default_value = 3.3; return n.outputs[0]
case('group')(group)
def two(t):
    a = t.n('BsdfDiffuse', 0, Color=(.9, .1, .1, 1)); b = t.n('BsdfDiffuse', 0, Color=(.1, .2, .9, 1)); return t.n('MixShader', 0, Fac=t.n('TexNoise', 0, Vector=obj(t), Scale=2.), Shader=a, Shader_001=b)
case('two', 'Surface')(two)
made = []
for i, (name, slot, f) in enumerate(cases):
    t = T(name); s = f(t); end = [n for n in t.t.nodes if n.type == 'OUTPUT_MATERIAL'][0]
    t.t.links.new(s, end.inputs[0] if slot == 'Surface' else t.b.inputs[slot])
    if slot == 'Normal': t.t.links.new(t.n('TexNoise', 1), t.b.inputs['Base Color'])
    me = sheet(name); me.materials.append(t.m); o = bpy.data.objects.new(name, me); sc.collection.objects.link(o); o.location = ((i % 12) * 1.5, (i // 12) * 1.2, 0)
    made.append((name, s.node.name, s.identifier, slot))
bpy.ops.wm.save_as_mainfile(filepath=out, compress=True)
bpy.ops.wm.open_mainfile(filepath=out); sc = bpy.context.scene  # as anyone else gets it
sc.render.engine = 'CYCLES'; sc.cycles.samples = 1; sc.cycles.device = 'CPU'; sc.cycles.use_denoising = False
truth = {}
for name, node, which, slot in made:
    o = bpy.data.objects[name]; tree = o.data.materials[0].node_tree; end = [n for n in tree.nodes if n.type == 'OUTPUT_MATERIAL'][0]
    me = o.data; c = me.color_attributes.new('c', 'FLOAT_COLOR', 'POINT'); me.color_attributes.active_color = c
    if slot == 'Normal':
        # Bumps are only there when a picture is baked.
        uv = me.uv_layers.new(name='flat'); W = 9 * (N - 1); i = bpy.data.images.new('to', W, W, float_buffer=True); i.colorspace_settings.name = 'Non-Color'; x = tree.nodes.new('ShaderNodeTexImage'); x.image = i; tree.nodes.active = x
        for l in me.loops: k, j = divmod(l.vertex_index, N); uv.data[l.index].uv = (j / (N - 1), k / (N - 1))
        for o2 in bpy.data.objects: o2.select_set(False)
        o.select_set(True); bpy.context.view_layer.objects.active = o
        bpy.ops.object.bake(type='NORMAL', uv_layer='flat', normal_space='OBJECT', margin=0)
        p = list(i.pixels); at = lambda a, b: p[(min(max(b, 0), W - 1) * W + min(max(a, 0), W - 1)) * 4:][:3]
        truth[name] = [[round(sum(q) / 4, 4) for q in zip(*(at(j * 9 - a, k * 9 - b) for a in (0, 1) for b in (0, 1)))] for k in range(N) for j in range(N)]
        continue
    bpy.ops.object.select_all(action='DESELECT'); o.select_set(True); bpy.context.view_layer.objects.active = o
    kind = 'EMIT'
    if slot == 'Surface': kind = 'DIFFUSE'
    else:
        s = [q for q in tree.nodes[node].outputs if q.identifier == which][0]; e = tree.nodes.new('ShaderNodeEmission'); tree.links.new(s, e.inputs[0]); tree.links.new(e.outputs[0], end.inputs[0])
    bpy.ops.object.bake(type=kind, target='VERTEX_COLORS', **(dict(pass_filter={'COLOR'}) if kind == 'DIFFUSE' else {}))
    truth[o.name] = [[round(v, 4) for v in x.color[:3]] for x in me.color_attributes['c'].data]
json.dump(truth, open(out + '.json', 'w'), separators=(',', ':'))

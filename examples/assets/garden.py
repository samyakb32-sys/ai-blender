"""A hill with trees, stones, a fence, winding stairs and a windmill: everything but two small trees is
made by Geometry Nodes, for `garden.jsonl`.
Run: blender -b --python garden.py -- garden.blend"""

import bpy, math, sys
from mathutils import Vector

bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene
sc.render.resolution_x, sc.render.resolution_y = 900, 600
sc.frame_end = 48


def paint(name, c, rough=0.7, own=False, **k):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    t = m.node_tree
    b = [n for n in t.nodes if n.type == "BSDF_PRINCIPLED"][0]
    b.inputs["Base Color"].default_value = (*c, 1)
    b.inputs["Roughness"].default_value = rough
    if own:
        a = t.nodes.new("ShaderNodeAttribute")
        a.attribute_name = own
        t.links.new(a.outputs["Color"], b.inputs["Base Color"])
    return m


GRASS, BARK, LEAF, PINE, STONE, WOOD, WHITE, SAIL = (
    paint(*a)
    for a in (
        ("Grass", (0.09, 0.2, 0.03), 0.9),
        ("Bark", (0.12, 0.06, 0.03), 0.9),
        ("Leaf", (0.16, 0.32, 0.04)),
        ("Pine", (0.03, 0.13, 0.05)),
        ("Stone", (0.3, 0.29, 0.27), 0.8),
        ("Wood", (0.33, 0.17, 0.07)),
        ("White", (0.75, 0.72, 0.66), 0.6),
        ("Sail", (0.7, 0.12, 0.06), 0.6),
    )
)
STEPS = paint("Steps", (1, 1, 1), 0.4, own="tint")


class Tree:
    """`n` makes a node and gives one of its outputs; a value that is a socket is linked."""

    def __init__(s, name):
        s.t = bpy.data.node_groups.new(name, "GeometryNodeTree")
        f = s.t.interface.new_socket
        f("Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
        f("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
        s.g = s.t.nodes.new("NodeGroupInput").outputs[0]
        s.o = s.t.nodes.new("NodeGroupOutput")
        s.all = []

    def n(s, kind, out=0, props={}, **ins):
        for p in ("GeometryNode", "FunctionNode", "ShaderNode"):
            try:
                n = s.t.nodes.new(p + kind)
                break
            except RuntimeError:
                pass
        for k, v in props.items():
            if hasattr(n, k):
                setattr(n, k, v)
            else:
                n.inputs[k.title()].default_value = v.replace("_", " ").title()
        for k, v in ins.items():
            i = [
                q
                for q in n.inputs
                if q.enabled and (q.name == k.replace("_", " ") or q.identifier == k)
            ]
            if not i:
                raise KeyError(
                    kind, k, [(q.name, q.identifier) for q in n.inputs if q.enabled]
                )
            i = i[0]
            if isinstance(v, bpy.types.NodeSocket):
                s.t.links.new(v, i)
            else:
                i.default_value = v
        o = [q for q in n.outputs if q.enabled]
        return o[out] if isinstance(out, int) else [q for q in o if q.name == out][0]

    def m(s, how, a, b, **k):
        return s.n("Math", 0, dict(operation=how), Value=a, Value_001=b, **k)

    def any(s, lo, hi, seed, **k):
        return s.n("RandomValue", 0, Min=lo, Max=hi, Seed=seed, **k)

    def xyz(s, x=0.0, y=0.0, z=0.0):
        return s.n("CombineXYZ", X=x, Y=y, Z=z)

    def made(s, g, m):
        return s.n("SetMaterial", Geometry=g, Material=m)

    def put(s, g):
        s.all.append(g)

    def on(s, name, at=(0, 0, 0), data=None):
        j = s.t.nodes.new("GeometryNodeJoinGeometry")
        for g in s.all:
            s.t.links.new(g, j.inputs[0])
        s.t.links.new(j.outputs[0], s.o.inputs[0])
        o = bpy.data.objects.new(name, data or bpy.data.meshes.new(name))
        sc.collection.objects.link(o)
        o.location = at
        o.modifiers.new("Nodes", "NODES").node_group = s.t
        return o


# Two small trees that are scattered, kept in a collection out of sight.
kinds = bpy.data.collections.new("Trees")


def kind(name, parts):
    v, f, k = [], [], []
    for r, z0, z1, r1, n, m in parts:
        b = len(v)
        v += [
            (rr * math.cos(i * math.tau / n), rr * math.sin(i * math.tau / n), z)
            for z, rr in ((z0, r), (z1, r1))
            for i in range(n)
        ]
        new = [
            (b + i, b + (i + 1) % n, b + n + (i + 1) % n, b + n + i) for i in range(n)
        ] + [tuple(range(b + n - 1, b - 1, -1)), tuple(range(b + n, b + 2 * n))]
        f += new
        k += [m] * len(new)
    d = bpy.data.meshes.new(name)
    d.from_pydata(v, [], f)
    o = bpy.data.objects.new(name, d)
    kinds.objects.link(o)
    for m in (BARK, LEAF, PINE):
        d.materials.append(m)
    for p, m in zip(d.polygons, k):
        p.material_index = m


kind(
    "Pine",
    [(0.05, 0, 0.3, 0.04, 8, 0)]
    + [
        (0.34 - 0.07 * i, 0.22 + 0.24 * i, 0.58 + 0.24 * i, 0.03, 9, 2)
        for i in range(4)
    ],
)
kind(
    "Round",
    [(0.05, 0, 0.5, 0.035, 8, 0)]
    + [
        (a, z, z + 0.17, b, 9, 1)
        for a, z, b in ((0.16, 0.36, 0.31), (0.31, 0.53, 0.31), (0.31, 0.7, 0.16))
    ],
)
# The hill: a grid that noise lifts, flat in the middle; trees and stones stand on it.
t = Tree("Hill")
p = t.n("InputPosition")
far = t.n("VectorMath", 0, dict(operation="LENGTH"), Vector=p)
rim = t.n(
    "MapRange",
    0,
    dict(interpolation_type="SMOOTHSTEP"),
    Value=far,
    From_Min=1.7,
    From_Max=4.5,
)
high = t.m(
    "MULTIPLY",
    rim,
    t.m("MULTIPLY", t.n("TexNoise", 0, Vector=p, Scale=0.45, Detail=3.0), 2.6),
)
land = t.n(
    "SetPosition",
    Geometry=t.n("MeshGrid", Size_X=12.0, Size_Y=12.0, Vertices_X=90, Vertices_Y=90),
    Offset=t.xyz(z=high),
)
land = t.n("SetShadeSmooth", **{"Geometry" if bpy.app.version[0] < 5 else "Mesh": land})
t.put(t.made(land, GRASS))


def scatter(density, seed, of, pick, lo, hi, tilt, room, front):
    far = t.n("VectorMath", 0, dict(operation="LENGTH"), Vector=p)
    at = t.n(
        "DistributePointsOnFaces",
        0,
        dict(distribute_method="POISSON"),
        Mesh=land,
        Distance_Min=room,
        Density_Max=density,
        Density_Factor=t.n(
            "BooleanMath",
            0,
            dict(operation="AND"),
            Boolean=t.n("Compare", 0, dict(operation="GREATER_THAN"), A=far, B=2.6),
            Boolean_001=t.n(
                "Compare",
                0,
                dict(operation="GREATER_THAN"),
                A=t.n("SeparateXYZ", 1, Vector=p),
                B=front,
            ),
        ),
        Seed=seed,
    )
    s = t.any(lo, hi, seed + 1)
    turn = t.xyz(
        t.any(-tilt, tilt, seed + 2),
        t.any(-tilt, tilt, seed + 3),
        t.any(0.0, 6.28, seed + 4),
    )
    t.put(
        t.n(
            "InstanceOnPoints",
            Points=at,
            Instance=of,
            Pick_Instance=pick,
            Rotation=turn,
            Scale=s,
        )
    )


c = t.t.nodes.new("GeometryNodeCollectionInfo")
c.inputs["Collection"].default_value = kinds
c.inputs["Separate Children"].default_value = True
c.inputs["Reset Children"].default_value = True
scatter(1.1, 3, c.outputs[0], True, 0.7, 1.5, 0.06, 0.6, -0.9)
rock = t.n("MeshIcoSphere", Radius=0.13, Subdivisions=3)
rock = t.n(
    "SetPosition",
    Geometry=rock,
    Offset=t.n(
        "VectorMath",
        0,
        dict(operation="SCALE"),
        Vector=t.n("InputNormal"),
        Scale=t.m("MULTIPLY_ADD", t.n("TexNoise", 0, Scale=9.0), 0.14, Value_002=-0.07),
    ),
)
scatter(1.3, 20, t.made(rock, STONE), False, 0.4, 1.6, 1.5, 0.25, -3.4)
t.on("Hill")
# A fence along a ring: posts where the line is cut, two rails that follow it.
t = Tree("Fence")
ring = t.n("CurvePrimitiveCircle", Resolution=64, Radius=2.15)
way = t.n(
    "DeleteGeometry",
    Geometry=t.n("ResampleCurve", Curve=ring, Count=37),
    Selection=t.n(
        "BooleanMath",
        0,
        dict(operation="AND"),
        Boolean=t.n(
            "Compare",
            0,
            dict(data_type="INT", operation="GREATER_THAN"),
            A=t.n("InputIndex"),
            B=25,
        ),
        Boolean_001=t.n(
            "Compare",
            0,
            dict(data_type="INT", operation="LESS_THAN"),
            A=t.n("InputIndex"),
            B=30,
        ),
    ),
)
post = t.n(
    "Transform",
    Geometry=t.n("MeshCube", Size=(0.06, 0.06, 0.5)),
    Translation=(0, 0, 0.25),
)
t.put(
    t.made(
        t.n(
            "InstanceOnPoints",
            Points=way,
            Instance=post,
            Rotation=t.n(
                "AlignEulerToVector"
                if bpy.app.version[0] < 5
                else "AlignRotationToVector",
                0,
                dict(axis="X"),
                Vector=t.n("InputTangent"),
            ),
        ),
        WOOD,
    )
)
for z in (0.2, 0.4):
    t.put(
        t.made(
            t.n(
                "Transform",
                Geometry=t.n(
                    "CurveToMesh",
                    Curve=way,
                    Profile_Curve=t.n(
                        "CurvePrimitiveQuadrilateral", Width=0.025, Height=0.07
                    ),
                ),
                Translation=(0, 0, z),
            ),
            WOOD,
        )
    )
t.on("Fence")
# Stairs that wind round a pole; every step is turned and lifted by its number, and has its own colour.
t = Tree("Stairs")
i = t.n("InputIndex")
N = 26
steps = t.n("MeshLine", Count=N, Start_Location=(0, 0, 0.08), Offset=(0, 0, 0.085))
step = t.n(
    "Transform",
    Geometry=t.n("MeshCube", Size=(0.62, 0.2, 0.04)),
    Translation=(0.36, 0, 0),
)
g = t.n(
    "InstanceOnPoints",
    Points=steps,
    Instance=step,
    Rotation=t.xyz(z=t.m("MULTIPLY", i, 0.33)),
)
hue = t.n("ValToRGB", 0, Fac=t.m("DIVIDE", i, N - 1.0))
r = hue.node.color_ramp
r.elements[0].color = (0.02, 0.2, 0.42, 1)
r.elements[1].color = (0.85, 0.3, 0.05, 1)
t.put(
    t.made(
        t.n(
            "RealizeInstances",
            Geometry=t.n(
                "StoreNamedAttribute",
                0,
                dict(data_type="FLOAT_COLOR", domain="INSTANCE"),
                Geometry=g,
                Name="tint",
                Value=hue,
            ),
        ),
        STEPS,
    )
)
t.put(
    t.made(
        t.n(
            "Transform",
            Geometry=t.n("MeshCylinder", Radius=0.06, Depth=2.5, Vertices=24),
            Translation=(0, 0, 1.25),
        ),
        WHITE,
    )
)
rail = t.n(
    "CurveSpiral",
    Resolution=48,
    Rotations=(N - 1) * 0.33 / math.tau,
    Start_Radius=0.64,
    End_Radius=0.64,
    Height=(N - 1) * 0.085,
)
t.put(
    t.made(
        t.n(
            "Transform",
            Geometry=t.n(
                "CurveToMesh",
                Curve=rail,
                Profile_Curve=t.n("CurvePrimitiveCircle", Resolution=8, Radius=0.022),
            ),
            Translation=(0, 0, 0.5),
        ),
        WHITE,
    )
)
t.put(
    t.made(
        t.n(
            "InstanceOnPoints",
            Points=t.n(
                "SetPosition",
                Geometry=steps,
                Position=t.n(
                    "VectorRotate",
                    0,
                    dict(rotation_type="Z_AXIS"),
                    Vector=t.n(
                        "VectorMath",
                        0,
                        dict(operation="ADD"),
                        Vector=t.n("InputPosition"),
                        Vector_001=(0.64, 0, 0.21),
                    ),
                    Angle=t.m("MULTIPLY", i, 0.33),
                ),
            ),
            Instance=t.n("MeshCylinder", Radius=0.012, Depth=0.42, Vertices=8),
        ),
        WHITE,
    )
)
t.on("Stairs", (0.95, 0.1, 0))
# A windmill whose sails turn with the time.
t = Tree("Windmill")
t.put(
    t.made(
        t.n(
            "Transform",
            Geometry=t.n(
                "MeshCone", Vertices=8, Radius_Top=0.26, Radius_Bottom=0.42, Depth=1.5
            ),
        ),
        WHITE,
    )
)
t.put(
    t.made(
        t.n(
            "Transform",
            Geometry=t.n("MeshCone", Vertices=8, Radius_Bottom=0.36, Depth=0.4),
            Translation=(0, 0, 1.5),
        ),
        SAIL,
    )
)
ring = t.n(
    "InstanceOnPoints",
    Points=t.n("MeshCircle", Vertices=4, Radius=0.01),
    Instance=t.n(
        "Transform",
        Geometry=t.n("MeshGrid", Size_X=0.75, Size_Y=0.2, Vertices_X=6, Vertices_Y=2),
        Translation=(0.5, 0.07, 0),
        Rotation=(0.2, 0, 0),
    ),
    Rotation=t.xyz(z=t.m("MULTIPLY", t.n("InputIndex"), math.pi / 2)),
)
t.put(
    t.made(
        t.n(
            "Transform",
            Geometry=ring,
            Rotation=t.xyz(
                math.pi / 2,
                t.m("MULTIPLY", t.n("InputSceneTime", "Seconds"), math.pi / 4),
            ),
            Translation=(0, -0.42, 1.35),
        ),
        SAIL,
    )
)
t.put(
    t.made(
        t.n(
            "Transform",
            Geometry=t.n("MeshCylinder", Radius=0.03, Depth=0.3, Vertices=12),
            Rotation=(math.pi / 2, 0, 0),
            Translation=(0, -0.32, 1.35),
        ),
        WOOD,
    )
)
t.on("Windmill", (-0.85, 0.35, 0))
c = bpy.data.cameras.new("Camera")
c.lens = 38
cam = bpy.data.objects.new("Camera", c)
sc.collection.objects.link(cam)
sc.camera = cam
cam.location = (0.5, -7.0, 3.1)
cam.rotation_euler = (
    (Vector((0, 0, 0.85)) - cam.location).to_track_quat("-Z", "Y").to_euler()
)
l = bpy.data.lights.new("Sun", "SUN")
l.energy = 3.5
l.angle = 0.05
o = bpy.data.objects.new("Sun", l)
sc.collection.objects.link(o)
o.rotation_euler = (0.75, 0.15, -0.6)
sc.world = bpy.data.worlds.new("World")
sc.world.use_nodes = True
sc.world.node_tree.nodes["Background"].inputs[0].default_value = (0.42, 0.6, 0.85, 1)
sc.world.node_tree.nodes["Background"].inputs[1].default_value = 0.8
bpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1], compress=True)

"""The same jobs inside Blender: blender -b --factory-startup -P in_blender.py -- '{"job": ...}'
or, with Blender as a Python module (pip install bpy): python in_blender.py -- '{"job": ...}'

Prints one line `RESULT {json}`. Uses only Blender's own documented Python interface.
"""

import json
import os
import sys
import time

import bpy

JOB = json.loads(sys.argv[sys.argv.index("--") + 1])


def fresh():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    return bpy.context.scene


def pictures():
    start = time.time()
    s = fresh()
    bpy.ops.import_scene.gltf(filepath=JOB["glb"])
    s.camera = next(o for o in s.objects if o.type == "CAMERA")
    s.render.resolution_x, s.render.resolution_y = JOB["size"]
    s.render.resolution_percentage = 100
    s.render.image_settings.file_format = "PNG"
    s.view_settings.view_transform = "AgX"
    s.view_settings.exposure = JOB.get("stops", 0)
    # Keeps what has not changed from one picture to the next.
    s.render.use_persistent_data = True
    if JOB["engine"] == "cycles":
        s.render.engine = "CYCLES"
        s.cycles.device = "CPU"
        s.cycles.samples = JOB["samples"]
        s.cycles.use_adaptive_sampling = False
        s.cycles.use_denoising = JOB["denoise"]
        if JOB["denoise"]:
            # Fails where this Blender was built without it.
            s.cycles.denoiser = "OPENIMAGEDENOISE"
    else:
        s.render.engine = "BLENDER_EEVEE"
        s.eevee.taa_render_samples = JOB["samples"]
        for name in ("use_gtao", "use_soft_shadows"):
            if hasattr(s.eevee, name):
                setattr(s.eevee, name, True)
    s.world = bpy.data.worlds.new("world")
    if JOB["scene"] == "many":
        s.world.use_nodes = True
        s.world.node_tree.nodes["Background"].inputs[0].default_value = (0.4, 0.6, 1, 1)
        for o in s.objects:
            if o.type == "LIGHT":
                o.data.energy = 4
    ready = time.time() - start
    times = []
    for i in range(JOB["count"]):
        t = time.time()
        if JOB["scene"] == "many":
            bpy.data.objects["n7"].location.x = i
        else:
            nodes = bpy.data.materials["table_wood_mat"].node_tree.nodes
            shader = next(n for n in nodes if n.type == "BSDF_PRINCIPLED")
            shader.inputs["Roughness"].default_value = 0.3 + 0.05 * i
        s.render.filepath = os.path.abspath(JOB["picture"])
        bpy.ops.render.render(write_still=True)
        times.append(time.time() - t)
    return {"ready": ready, "times": times, "version": bpy.app.version_string}


def new_box(name, size, at):
    x, y, z = [v / 2 for v in size]
    mesh = bpy.data.meshes.new(name)
    corners = [(a * x, b * y, c * z) for a in (-1, 1) for b in (-1, 1) for c in (-1, 1)]
    mesh.from_pydata(
        corners,
        [],
        [
            (0, 1, 3, 2),
            (4, 6, 7, 5),
            (0, 4, 5, 1),
            (2, 3, 7, 6),
            (0, 2, 6, 4),
            (1, 5, 7, 3),
        ],
    )
    o = bpy.data.objects.new(name, mesh)
    o.location = at
    bpy.context.scene.collection.objects.link(o)
    return o


def solid(o, kind, mass=1, shape="BOX"):
    bpy.context.view_layer.objects.active = o
    bpy.ops.rigidbody.object_add(type=kind)
    o.rigid_body.mass = mass
    o.rigid_body.collision_shape = shape
    o.rigid_body.friction = 0.5


def play(s):
    for f in range(1, 61):
        s.frame_set(f)


def curves(action):
    if hasattr(action, "fcurves"):
        return list(action.fcurves)
    # Since Blender 5.
    bags = [b for x in action.layers for t in x.strips for b in t.channelbags]
    return [c for b in bags for c in b.fcurves]


def tower():
    s = fresh()
    s.render.fps, s.frame_start, s.frame_end = 30, 1, 60
    bpy.ops.rigidbody.world_add()
    s.rigidbody_world.point_cache.frame_end = 60
    solid(new_box("floor", (20, 20, 1), (0, 0, -0.5)), "PASSIVE")
    blocks = []
    for row in range(13):
        for k in range(3):
            z, x = 0.075 + row * 0.15, (k - 1) * 0.25
            at, size = (
                ((0, x, z), (0.75, 0.24, 0.15))
                if row % 2
                else ((x, 0, z), (0.24, 0.75, 0.15))
            )
            blocks.append(new_box(f"b{row}_{k}", size, at))
            solid(blocks[-1], "ACTIVE")
    bpy.ops.mesh.primitive_uv_sphere_add(radius=0.3, location=(-3, 0, 1.2))
    ball = bpy.context.object
    solid(ball, "ACTIVE", 30, "SPHERE")
    ball.rigid_body.kinematic = True
    ball.keyframe_insert("location", frame=1)
    ball.location.x = 3
    ball.keyframe_insert("location", frame=31)
    for curve in curves(ball.animation_data.action):
        for k in curve.keyframe_points:
            k.interpolation = "LINEAR"
    play(s)
    return sum(o.matrix_world.translation.z < 0.5 for o in blocks)


def cloth():
    s = fresh()
    s.render.fps, s.frame_start, s.frame_end = 30, 1, 60
    bpy.ops.mesh.primitive_cylinder_add(
        radius=0.6, depth=0.05, vertices=64, location=(0, 0, 0.725)
    )
    bpy.context.object.modifiers.new("c", "COLLISION")
    bpy.ops.mesh.primitive_grid_add(
        x_subdivisions=60, y_subdivisions=60, size=1.8, location=(0, 0, 0.85)
    )
    o = bpy.context.object
    m = o.modifiers.new("cloth", "CLOTH")
    m.settings.quality = 5
    m.collision_settings.collision_quality = 2
    m.collision_settings.use_self_collision = JOB["self_collision"]
    m.point_cache.frame_end = 60
    play(s)
    done = o.evaluated_get(bpy.context.evaluated_depsgraph_get())
    return round(min(v.co.z for v in done.data.vertices) + 0.85, 3)


def simulation(what):
    times, ends = [], []
    for _ in range(JOB["count"]):
        t = time.time()
        ends.append(what())
        times.append(time.time() - t)
    return {"times": times, "ends": ends}


result = (
    pictures()
    if JOB["job"] == "pictures"
    else simulation({"tower": tower, "cloth": cloth}[JOB["job"]])
)
print("RESULT", json.dumps(result), flush=True)

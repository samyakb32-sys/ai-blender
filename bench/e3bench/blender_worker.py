"""Runs inside Blender: `blender -b --factory-startup --python blender_worker.py --`.

Reads one JSON task per stdin line ({"case": ..., "out": ...}), does it with direct
mesh-data APIs, exports GLB and prints `E3BENCH {json}`. Exits at end of input, so the
same script serves cold (one task) and warm (many tasks) runs.

The scene is reset before the first task and after each result is printed, so (as for
engine3d, whose warm runs close their scene after the timer) resets are outside the timer.
Verified with Blender 4.0.2 (Ubuntu package); every output goes through the same verifier.

Blender is Z-up; the glTF exporter converts to Y-up with (x, y, z)_gltf = (x, z, -y)_blender.
"""

import json
import math
import os
import sys

import bpy  # noqa: provided by Blender
import bmesh  # noqa: provided by Blender

GRID, SPACING, STEPS, STEP = 10, 2.0, 100, 0.01

# plate20 and skin120 constants, mirrored from cases.py (this script runs in Blender's
# Python, which cannot import the bench package's numpy-based module reliably).
PLATE = (1.0, 0.05, 0.8)  # glTF x, y (thickness), z
HOLE_R, HOLE_SEGS, PLATE_PITCH = 0.03, 32, 0.15
PLATE_HOLES = [(-0.3 + PLATE_PITCH * (i % 5), -0.225 + PLATE_PITCH * (i // 5)) for i in range(20)]
SKIN120_SIZE, SKIN120_FRAMES, SKIN120_SAMPLES = 512, 120, [0, 60, 119]
SKIN120_CAMERA = {"eye": [0.0, 1.2, 5.0], "target": [-0.3, 1.2, 0.0], "vertical_fov_deg": 40.0}


def reset():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def box_mesh(name, sx, sy, sz):
    hx, hy, hz = sx / 2, sy / 2, sz / 2
    verts = [(x, y, z) for z in (-hz, hz) for y in (-hy, hy) for x in (-hx, hx)]
    faces = [(0, 2, 3, 1), (4, 5, 7, 6), (0, 1, 5, 4), (2, 6, 7, 3), (0, 4, 6, 2), (1, 3, 7, 5)]
    me = bpy.data.meshes.new(name)
    me.from_pydata(verts, [], faces)
    me.update()
    return me


def link(name, mesh, loc=(0, 0, 0)):
    ob = bpy.data.objects.new(name, mesh)
    ob.location = loc
    bpy.context.scene.collection.objects.link(ob)
    return ob


def export(out):
    bpy.ops.export_scene.gltf(filepath=out, export_format="GLB", export_yup=True, export_apply=False)


def world_bounds_gltf(ob):
    from mathutils import Vector

    pts = [ob.matrix_world @ Vector(c) for c in ob.bound_box]
    xs, ys, zs = [p.x for p in pts], [p.y for p in pts], [p.z for p in pts]
    return ([min(xs), min(zs), -max(ys)], [max(xs), max(zs), -min(ys)])


def b(v):
    """glTF (Y-up) point to Blender (Z-up)."""
    return (v[0], -v[2], v[1])


def plate20(out):
    # Plate: glTF 1 x 0.05 x 0.8 is Blender 1 x 0.8 x 0.05. Holes along Blender Z.
    plate = link("part", box_mesh("drilled", PLATE[0], PLATE[2], PLATE[1]))
    bm = bmesh.new()
    for x, z in PLATE_HOLES:
        r = bmesh.ops.create_cone(bm, cap_ends=True, segments=HOLE_SEGS, radius1=HOLE_R, radius2=HOLE_R,
                                  depth=2 * PLATE[1])
        bmesh.ops.translate(bm, verts=r["verts"], vec=(x, -z, 0))
    me = bpy.data.meshes.new("holes")
    bm.to_mesh(me)
    bm.free()
    cutter = link("holes", me)
    mod = plate.modifiers.new("drill", "BOOLEAN")
    mod.operation, mod.solver, mod.object = "DIFFERENCE", "EXACT", cutter
    bpy.context.view_layer.objects.active = plate
    bpy.ops.object.modifier_apply(modifier=mod.name)
    bpy.data.objects.remove(cutter)
    # The exact solver can give cut faces another material index, which the exporter
    # splits into a second primitive; there are no materials here, so keep one.
    for poly in plate.data.polygons:
        poly.material_index = 0
    export(out)
    return {"ok": True}


def skin120(out):
    """Import the skinned tube, render 120 lit Workbench frames, three flat white-on-black
    masks (the object-ID stand-in: arm = 255) and the elbow's world pose at three frames."""
    from mathutils import Matrix, Vector

    sc = bpy.context.scene
    sc.render.fps, sc.render.fps_base = 30, 1.0  # before import, or keys land at 24 fps
    glb = os.path.join(os.path.dirname(out), "skin120.glb")
    bpy.ops.import_scene.gltf(filepath=glb, guess_original_bind_pose=False)
    floor = link("floor", box_mesh("slab", 6, 6, 0.1), (0, 0, -0.05))
    sun = bpy.data.objects.new("key", bpy.data.lights.new("key", "SUN"))
    sc.collection.objects.link(sun)
    sun.rotation_euler = Vector(b([-0.3, 1, 0.6])).to_track_quat("Z", "Y").to_euler()
    cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
    sc.collection.objects.link(cam)
    eye, target = Vector(b(SKIN120_CAMERA["eye"])), Vector(b(SKIN120_CAMERA["target"]))
    cam.location = eye
    cam.rotation_euler = (target - eye).to_track_quat("-Z", "Y").to_euler()
    cam.data.sensor_fit = "VERTICAL"
    cam.data.angle_y = math.radians(SKIN120_CAMERA["vertical_fov_deg"])
    cam.data.clip_start, cam.data.clip_end = 0.1, 100
    sc.camera = cam
    sc.world = bpy.data.worlds.new("w")
    r = sc.render
    r.engine = "BLENDER_WORKBENCH"
    r.resolution_x = r.resolution_y = SKIN120_SIZE
    r.resolution_percentage = 100
    r.image_settings.file_format = "PNG"
    sc.display.shading.show_shadows = True
    sc.frame_start, sc.frame_end = 0, SKIN120_FRAMES - 1
    r.filepath = out + "_####"
    bpy.ops.render.render(animation=True)
    color = [(f, f"{out}_{f:04d}.png") for f in range(SKIN120_FRAMES)]

    # Masks: arm only, flat white, no AA, standard view transform (255 stays 255).
    floor.hide_render = True
    sh = sc.display.shading
    sh.light, sh.color_type, sh.single_color = "FLAT", "SINGLE", (1, 1, 1)
    sh.show_shadows = sh.show_cavity = sh.show_object_outline = sh.show_specular_highlight = False
    sc.world.color = (0, 0, 0)
    sc.display.render_aa = "OFF"
    sc.view_settings.view_transform, sc.view_settings.look = "Standard", "None"
    sc.view_settings.exposure, sc.view_settings.gamma = 0.0, 1.0
    ids = []
    for f in SKIN120_SAMPLES:
        sc.frame_set(f)
        r.filepath = f"{out}_ids_{f:04d}.png"
        bpy.ops.render.render(write_still=True)
        ids.append((r.filepath, 255))

    # Elbow pose in glTF terms. Blender bones carry a constant axis correction C, so the
    # bone's world matrix is G(f) C with G the glTF node's world matrix (in Blender axes).
    # G(rest) has no rotation, hence rot G(f) = rot(W(f)) rot(W(rest))^-1.
    arm = next(o for o in sc.objects if o.type == "ARMATURE")
    pb = arm.pose.bones["elbow"]
    rest = (arm.matrix_world @ pb.bone.matrix_local).to_3x3()
    P = Matrix(((1, 0, 0), (0, 0, 1), (0, -1, 0)))  # Blender -> glTF axes
    elbow = []
    for f in SKIN120_SAMPLES:
        sc.frame_set(f)
        w = arm.matrix_world @ pb.matrix
        g = P @ (w.to_3x3() @ rest.inverted()) @ P.transposed()
        q = g.to_quaternion()
        t = w.translation
        elbow.append({"world_rotation": [q.x, q.y, q.z, q.w], "world_translation": [t.x, t.z, -t.y]})
    return {"ok": True, "steps": {"color": color, "ids": ids, "elbow": elbow}}


def run(task):
    case, out = task["case"], task["out"]
    if case == "box_glb":
        link("box", box_mesh("box", 2.0, 0.7, 1.0))  # glTF 2 x 1 x 0.7
        export(out)
        return {"ok": True}
    if case == "edit100":
        mesh = box_mesh("cube", 1, 1, 1)
        obs = [link(f"c{i}", mesh, (SPACING * (i % GRID), -SPACING * (i // GRID), 0)) for i in range(GRID * GRID)]
        steps = []
        layer = bpy.context.view_layer
        for _ in range(STEPS):
            obs[0].location.z += STEP
            layer.update()
            steps.append(world_bounds_gltf(obs[0]))
        export(out)
        return {"ok": True, "steps": steps}
    if case == "plate20":
        return plate20(out)
    if case == "skin120":
        return skin120(out)
    return {"ok": False, "error": f"unsupported case {case}"}


def main():
    reset()  # --factory-startup has a cube, camera and light
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            result = run(json.loads(line))
        except Exception as e:  # report, keep serving
            result = {"ok": False, "error": repr(e)}
        print("E3BENCH " + json.dumps(result), flush=True)
        reset()  # after the timer stops (it stops on the E3BENCH line)


main()

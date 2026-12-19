"""Runs inside Blender: `blender -b --factory-startup --python blender_worker.py --`.

Reads one JSON task per stdin line ({"case": ..., "out": ...}), does it with direct
mesh-data APIs, exports GLB and prints `E3BENCH {json}`. Exits at end of input, so the
same script serves cold (one task) and warm (many tasks) runs.

STATUS: written against the bpy API but NOT yet run — Blender is not installed on the
machine where this harness was built. Results from it must be checked before use.

Blender is Z-up; the glTF exporter converts to Y-up with (x, y, z)_gltf = (x, z, -y)_blender.
"""

import json
import sys

import bpy  # noqa: provided by Blender

GRID, SPACING, STEPS, STEP = 10, 2.0, 100, 0.01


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
    return {"ok": False, "error": f"unsupported case {case}"}


def main():
    for line in sys.stdin:
        if not line.strip():
            continue
        reset()
        try:
            result = run(json.loads(line))
        except Exception as e:  # report, keep serving
            result = {"ok": False, "error": repr(e)}
        print("E3BENCH " + json.dumps(result), flush=True)


main()

"""Build the bridge test scene natively in Blender, then export it through the bridge.

    blender -b --factory-startup --python native_scene.py -- OUT.glb REPORT.json

The scene: a transformed parent empty, a textured child cube, and a two-bone arm (a
skinned cylinder with weights blended over the elbow) whose elbow bends 90 degrees over
frames 0-30 at 30 fps. Coordinates here are Blender's (Z up).
"""

import json
import math
import os
import sys

import bpy

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import engine3d_bridge as e3  # noqa: E402

out, report_path = sys.argv[sys.argv.index("--") + 1:][:2]
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.fps, scene.render.fps_base = 30, 1.0
scene.frame_start, scene.frame_end = 0, 30

# Transformed parent and textured child.
base = bpy.data.objects.new("base", None)
scene.collection.objects.link(base)
base.location = (1.0, 2.0, 0.5)
base.rotation_euler = (0.0, 0.0, math.radians(30))
base.scale = (2.0, 2.0, 2.0)
bpy.ops.mesh.primitive_cube_add(size=0.5)
lid = bpy.context.active_object
lid.name = "lid"
lid.parent = base
lid.location = (0.0, 0.0, 0.5)
img = bpy.data.images.new("checker", 8, 8)
img.pixels = [c for y in range(8) for x in range(8)
              for c in ((0.9, 0.8, 0.2, 1.0) if (x // 2 + y // 2) % 2 == 0 else (0.1, 0.2, 0.6, 1.0))]
img.pack()
mat = bpy.data.materials.new("painted")
mat.use_nodes = True
tex = mat.node_tree.nodes.new("ShaderNodeTexImage")
tex.image = img
bsdf = mat.node_tree.nodes["Principled BSDF"]
mat.node_tree.links.new(tex.outputs["Color"], bsdf.inputs["Base Color"])
bsdf.inputs["Roughness"].default_value = 0.6
lid.data.materials.append(mat)

# Two-bone arm at x = -1.
arm_data = bpy.data.armatures.new("rig")
rig = bpy.data.objects.new("rig", arm_data)
scene.collection.objects.link(rig)
rig.location = (-1.0, 0.0, 0.0)
bpy.context.view_layer.objects.active = rig
bpy.ops.object.mode_set(mode="EDIT")
sh = arm_data.edit_bones.new("shoulder")
sh.head, sh.tail = (0, 0, 0), (0, 0, 1)
el = arm_data.edit_bones.new("elbow")
el.head, el.tail = (0, 0, 1), (0, 0, 2)
el.parent = sh
el.use_connect = True
bpy.ops.object.mode_set(mode="OBJECT")

bpy.ops.mesh.primitive_cylinder_add(vertices=12, radius=0.1, depth=2.0, location=(-1.0, 0.0, 1.0))
arm = bpy.context.active_object
arm.name = "arm"
bpy.ops.object.mode_set(mode="EDIT")
bpy.ops.mesh.select_all(action="SELECT")
bpy.ops.mesh.subdivide(number_cuts=9)  # rings along the length
bpy.ops.object.mode_set(mode="OBJECT")
g_sh, g_el = arm.vertex_groups.new(name="shoulder"), arm.vertex_groups.new(name="elbow")
for v in arm.data.vertices:
    z = (arm.matrix_world @ v.co).z
    w = min(1.0, max(0.0, (z - 0.9) / 0.2))
    g_sh.add([v.index], 1.0 - w, "REPLACE")
    g_el.add([v.index], w, "REPLACE")
arm.parent = rig
arm.matrix_parent_inverse = rig.matrix_world.inverted()
mod = arm.modifiers.new("Armature", "ARMATURE")
mod.object = rig

# Elbow bends 90 degrees about the armature's -Y (towards -X) over frames 0-30.
pb = rig.pose.bones["elbow"]
pb.rotation_mode = "QUATERNION"
for frame, ang in ((0, 0.0), (30, 90.0)):
    a = math.radians(ang) / 2
    pb.rotation_quaternion = (math.cos(a), 0.0, 0.0, math.sin(a))  # about the bone's Z
    pb.keyframe_insert("rotation_quaternion", frame=frame)
for fc in rig.animation_data.action.fcurves:
    for k in fc.keyframe_points:
        k.interpolation = "LINEAR"

side = e3.export_glb(out)
with open(report_path, "w") as f:
    json.dump({"result": side, "report": e3.report((0, 15, 30))}, f, indent=1)
print("ENGINE3D_BRIDGE_OK")

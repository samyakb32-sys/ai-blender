"""Render glass.glb (engine3d's export with its sidecar) in Blender Cycles with the same camera, area light and exposure.

Usage: blender -b --factory-startup -noaudio -P blender_glass.py -- GLASS.glb OUT.png|OUT.exr SAMPLES EV100 [CLAMP] [SIZE]

An OUT that ends in .exr gets linear light instead of the AgX picture. CLAMP limits single
indirect samples (Blender's default is 10); 0 is unbiased.
"""
import json
import os
import sys
import time

import bpy

here = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(here, "../../../bridge/blender"))
import engine3d_bridge as e3  # noqa: E402

argv = sys.argv[sys.argv.index("--") + 1:]
glb, out, samples, ev100 = argv[0], argv[1], int(argv[2]), float(argv[3])
clamp = float(argv[4]) if len(argv) > 4 else 10
size = int(argv[5]) if len(argv) > 5 else 640

bpy.ops.wm.read_factory_settings(use_empty=True)
e3.import_glb(glb)  # puts the real area light back
scene = bpy.context.scene
scene.camera = next(o for o in scene.objects if o.type == "CAMERA")
scene.render.resolution_x = scene.render.resolution_y = size
for o in scene.objects:
    if o.type == "LIGHT":
        # engine3d shows L cd/m2 as L / (1.2 * 2^EV100); the importer divided lumens by 683.
        o.data.energy *= 683 / (1.2 * 2**ev100)
        o.visible_camera = False
        print("LIGHT", o.data.type, o.data.energy, o.matrix_world.translation[:])

scene.world = bpy.data.worlds.new("dark")
scene.world.use_nodes = True
scene.world.node_tree.nodes["Background"].inputs["Strength"].default_value = 0
scene.view_settings.view_transform = "AgX"
scene.render.engine = "CYCLES"
scene.cycles.device = "CPU"
scene.cycles.samples = samples
scene.cycles.use_denoising = False  # this Blender build has no OpenImageDenoise
scene.cycles.max_bounces = scene.cycles.transmission_bounces = scene.cycles.glossy_bounces = 16
scene.cycles.sample_clamp_indirect = clamp
scene.cycles.blur_glossy = 0  # its default of 1 darkens what is lit through glass
if out.endswith(".exr"):
    scene.render.image_settings.file_format = "OPEN_EXR"
    scene.render.image_settings.color_depth = "32"
scene.render.filepath = os.path.abspath(out)
t = time.perf_counter()
bpy.ops.render.render(write_still=True)
print("RESULT " + json.dumps({"samples": samples, "render_s": round(time.perf_counter() - t, 1)}))

"""Render reading_corner.glb in Blender Cycles with engine3d's camera, lamps and exposure.

Usage: blender -b --factory-startup -noaudio -P blender_room.py -- ROOM.glb OUT.png [SAMPLES]
"""
import json
import sys
import time

import bpy

argv = sys.argv[sys.argv.index("--") + 1:]
glb, out = argv[0], argv[1]
samples = int(argv[2]) if len(argv) > 2 else 256

bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=glb)
scene = bpy.context.scene
scene.camera = next(o for o in scene.objects if o.type == "CAMERA" and o.name == "wide")
scene.render.resolution_x, scene.render.resolution_y = 900, 600

# engine3d shows a luminance of L cd/m2 as L / (1.2 * 2^EV100). The importer divides lumens by
# 683 lm/W, so Blender's radiance is L / 683: the rest of the factor goes into the lamps.
EV100 = 3.9
scale = 683 / (1.2 * 2**EV100)
for o in scene.objects:
    if o.type == "LIGHT":
        o.data.energy *= scale
        # engine3d's default bulb radius; glTF has no field for it.
        o.data.shadow_soft_size = 0.03
        # Three lamps stand in for bounced light in engine3d and cast no shadows there.
        # Cycles computes that light itself, so only the real lamp and the dusk stay.
        o.hide_render = o.name in ("shade_glow", "room_fill")
# Emission is relative to display white in both, so it needs no scaling.

world = bpy.data.worlds.new("dark")
scene.world = world
world.use_nodes = True
world.node_tree.nodes["Background"].inputs["Strength"].default_value = 0
scene.view_settings.view_transform = "AgX"

scene.render.engine = "CYCLES"
scene.cycles.device = "CPU"
scene.cycles.samples = samples
scene.cycles.use_denoising = False  # this Blender build has no OpenImageDenoise
scene.cycles.max_bounces = 8
scene.render.filepath = out
t = time.perf_counter()
bpy.ops.render.render(write_still=True)
print("RESULT " + json.dumps({"samples": samples, "render_s": round(time.perf_counter() - t, 1),
      "lights": {o.name: round(o.data.energy, 1) for o in scene.objects if o.type == "LIGHT"}}))

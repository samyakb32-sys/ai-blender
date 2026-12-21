"""Render still.glb in Blender with the same camera, sun and floor as engine3d.

Usage: blender -b --factory-startup -noaudio -P blender_render.py -- ENGINE OUT.png [SAMPLES]
"""
import sys, time, json, math
import bpy

argv = sys.argv[sys.argv.index("--") + 1:]
engine, out = argv[0], argv[1]
samples = int(argv[2]) if len(argv) > 2 else 64

bpy.ops.wm.read_factory_settings(use_empty=True)
t0 = time.perf_counter()
bpy.ops.import_scene.gltf(filepath="still.glb")
t_import = time.perf_counter() - t0
scene = bpy.context.scene

cams = [o for o in scene.objects if o.type == "CAMERA"]
scene.camera = cams[0]
scene.render.resolution_x, scene.render.resolution_y = 960, 480
scene.render.resolution_percentage = 100

# Sun: normalise to strength 3 W/m2 (the importer's lux conversion differs by mode);
# engine3d auto-exposes so white facing the key light reads 0.9 - matched below.
for o in scene.objects:
    if o.type == "LIGHT":
        o.data.energy = 3.0
        o.data.angle = math.radians(2.0)  # small soft sun, like a PCF-filtered shadow map

# Floor: same grey and roughness as engine3d's ground, at y = 0 (Blender z = 0).
bpy.ops.mesh.primitive_plane_add(size=20, location=(0, 0, 0))
floor = bpy.context.object
mat = bpy.data.materials.new("floor")
mat.use_nodes = True
bsdf = mat.node_tree.nodes["Principled BSDF"]
bsdf.inputs["Base Color"].default_value = (0.42, 0.42, 0.43, 1)
bsdf.inputs["Roughness"].default_value = 0.85
floor.data.materials.append(mat)

# World: even grey sky, about a quarter of the sun, like engine3d's studio fill.
world = bpy.data.worlds.new("w")
scene.world = world
world.use_nodes = True
bg = world.node_tree.nodes["Background"]
bg.inputs["Color"].default_value = (0.5, 0.52, 0.55, 1)
bg.inputs["Strength"].default_value = 1.2

scene.view_settings.view_transform = "AgX"
scene.view_settings.exposure = -1.2

if engine == "eevee":
    scene.render.engine = "BLENDER_EEVEE"
    e = scene.eevee
    e.taa_render_samples = samples
    e.use_gtao = True
    e.gtao_distance = 0.3
    e.use_soft_shadows = True
    e.shadow_cascade_size = "2048"
    e.use_ssr = True
else:
    scene.render.engine = "CYCLES"
    c = scene.cycles
    c.device = "CPU"
    c.samples = samples
    c.use_denoising = False  # this Blender build has no OpenImageDenoise
    c.max_bounces = 6

scene.render.filepath = out
t1 = time.perf_counter()
bpy.ops.render.render(write_still=True)
t_render = time.perf_counter() - t1
print("RESULT " + json.dumps({"engine": engine, "samples": samples,
      "import_s": round(t_import, 3), "render_s": round(t_render, 3)}))

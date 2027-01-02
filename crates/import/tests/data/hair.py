"""Hair, fur and things on hairs, and what Blender makes of them.

blender -b --factory-startup -P hair.py -- hair4      (or python with the module bpy)

Where each hair stands is left to chance, so the numbers are those of all of them together.
"""

import json
import math
import os
import sys

import bpy

bpy.ops.wm.read_factory_settings(use_empty=True)
HERE = os.path.dirname(os.path.abspath(__file__))
KINDS = {}


def base(name, at, kind="plane"):
    if kind == "plane":
        bpy.ops.mesh.primitive_plane_add(size=2)
    elif kind == "ball":
        bpy.ops.mesh.primitive_uv_sphere_add(segments=12, ring_count=8)
        bpy.ops.object.shade_smooth()
    else:
        bpy.ops.mesh.primitive_cube_add(size=1)
    o = bpy.context.object
    o.name = name
    o.location = (at * 4, 0, 0)
    return o


def grow(name, kind="plane", n=600, own=None, **k):
    o = base(name, len(KINDS), kind)
    KINDS[name] = o
    if own:
        own(o)
    bpy.context.view_layer.objects.active = o
    bpy.ops.object.particle_system_add()
    p = o.particle_systems[0]
    s = p.settings
    s.type = "HAIR"
    s.count = n
    s.hair_length = 1
    s.display_step = s.render_step = 4
    s.root_radius, s.tip_radius, s.radius_scale = 1, 0.5, 0.02
    s.use_close_tip = False
    for a, b in k.items():
        if a == "kids":
            s.child_percent = s.rendered_child_count = b
        elif a.startswith("g_"):
            setattr(p, "vertex_group_" + a[2:], b)
        elif a == "along":
            s.object_align_factor = b
        else:
            setattr(s, a, b)
    return o


def group(o):
    g = o.vertex_groups.new(name="part")
    g.add([0, 2], 1.0, "REPLACE")


def turned(o):
    o.scale = (2, 1, 1)
    o.rotation_euler = (0.3, 0.2, 0.5)


def finer(o):
    m = o.modifiers.new("s", "SUBSURF")
    m.levels = m.render_levels = 2


one = {"n": 1, "child_type": "SIMPLE", "kids": 800, "child_radius": 0.2}
grow("plain")
grow("wild", factor_random=0.1)
grow("along", along=(0.1, 0.0, 0.05))
grow("ball", "ball")
grow("cube", "cube")
grow("turned", own=turned)
grow("longer", own=group, g_length="part")
grow("finer", "cube", own=finer)
grow("kids", **one)
grow("round", child_roundness=1, **one)
grow("clump", clump_factor=1, **one)
grow("clump_late", clump_factor=1, clump_shape=0.5, **one)
grow("clump_soon", clump_factor=0.8, clump_shape=-0.5, **one)
grow("fan", clump_factor=-1, **one)
grow("messy", roughness_2=0.1, **one)
grow("frayed", roughness_endpoint=0.1, **one)
grow("curl", kink="CURL", kink_amplitude=0.1, **one)
grow("wave", kink="WAVE", kink_amplitude=0.1, **one)
grow("twist", twist=0.5, **one)
grow("coat", n=60, child_type="INTERPOLATED", kids=20, factor_random=0.05)
grow("coat_clump", n=60, child_type="INTERPOLATED", kids=20, clump_factor=1)
grow("drift", brownian_factor=0.1)
grow("drift_long", brownian_factor=0.1, hair_step=10)
coat = {"child_type": "INTERPOLATED", "kids": 20}
curl = {"kink": "CURL", "kink_amplitude": 0.1, "child_type": "INTERPOLATED", "kids": 20}
grow("coat_curl", n=60, **curl)
grow("coat_curl_clump", n=60, clump_factor=0.55, **curl)
grow("coat_wave_clump", n=60, clump_factor=0.55, **{**curl, "kink": "WAVE"})
grow("curl_clump", kink="CURL", kink_amplitude=0.1, clump_factor=0.5, **one)
grow("coat_curl_wild", n=60, clump_factor=0.55, factor_random=0.05, **curl)
grow("coat_rough_wide", n=200, roughness_1=0.1, **coat)
grow("coat_rough", n=200, roughness_1=0.1, roughness_1_size=0.1, **coat)
grow("coat_longer", n=400, own=group, g_length="part", roughness_2=0.1, **coat)
grow("coat_random", n=60, length_random=0.5, **coat)
grow("kids_half", child_length=0.5, **one)


def cut(h):
    """What is beyond the end of a hair that was cut is left at nought: put on 17 even steps."""
    n = 16
    while n and h[n].length < 1e-9:
        n -= 1
    spots = [k * n / 16 for k in range(17)]
    return [h[int(x)].lerp(h[min(n, int(x) + 1)], x % 1) for x in spots]


def numbers(o):
    dg = bpy.context.evaluated_depsgraph_get()
    e = o.evaluated_get(dg)
    p = e.particle_systems[0]
    n, kids = len(p.particles), len(p.child_particles)
    which = range(n, n + kids) if kids else range(n)
    hairs = [
        cut([p.co_hair(e, particle_no=i, step=k) for k in range(17)]) for i in which
    ]
    return stats(hairs)


def stats(hairs):
    def mean(v):
        return sum(v) / len(v)

    def both(v):
        m = mean(v)
        return [m, math.sqrt(max(0.0, mean([(x - m) ** 2 for x in v])))]

    length = [sum((a - b).length for a, b in zip(h, h[1:])) for h in hairs]
    out = {"n": len(hairs), "length": both(length)}
    for name, k in (("root", 0), ("mid", 8), ("tip", 16)):
        out[name] = [both([h[k][c] for h in hairs]) for c in range(3)]
    return out


out = {name: numbers(o) for name, o in KINDS.items()}
name = sys.argv[-1]
with open(os.path.join(HERE, name + ".json"), "w") as f:
    json.dump(out, f, indent=None, separators=(",", ":"))
bpy.ops.wm.save_as_mainfile(filepath=os.path.join(HERE, name + ".blend"), compress=True)

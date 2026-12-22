#!/usr/bin/env python3
"""A cosy reading corner at dusk, built in one request and rendered at high quality.

    pip install numpy pillow target/wheels/engine3d-*.whl
    python examples/reading_corner.py [OUT_DIR] [--draft]

Everything is made here: furniture from engine primitives, bevels and booleans; cloth,
leaves and tubes as small generated OBJ meshes; textures with numpy. The books stand on
their shelves by constraints (`line` and `align`), and the things on the table rest on it,
so moving a shelf or the table carries them along. Writes four views and a GLB.
"""

import base64
import io
import math
import random
import sys

import engine3d
import numpy as np
from PIL import Image

rng = random.Random(7)
noise = np.random.default_rng(7)
ops = []


def op(name, **fields):
    ops.append({"op": name, **fields})


# ---------------------------------------------------------------- textures


def texture(name, rgb):
    f = io.BytesIO()
    Image.fromarray((np.clip(rgb, 0, 1) * 255).astype(np.uint8)).save(f, "PNG", optimize=True)
    op("texture.create", id=name, data_base64=base64.b64encode(f.getvalue()).decode())


def smooth(h, w, cells_y, cells_x):
    """Smooth random field in 0..1."""
    small = Image.fromarray(noise.random((cells_y, cells_x)).astype(np.float32))
    return np.clip(np.asarray(small.resize((w, h), Image.BICUBIC)), 0, 1)


def normal_map(height, strength):
    dy, dx = np.gradient(height)
    n = np.dstack([-dx * strength, dy * strength, np.ones_like(height)])
    return n / np.linalg.norm(n, axis=2, keepdims=True) / 2 + 0.5


def mix(a, b, t):
    return np.array(a) * (1 - t[..., None]) + np.array(b) * t[..., None]


def textures():
    grain = 0.55 * smooth(256, 512, 40, 5) + 0.3 * smooth(256, 512, 120, 8) + 0.15 * smooth(256, 512, 9, 3)
    texture("t_wood", mix([0.62, 0.55, 0.5], [1, 0.98, 0.95], grain))
    y, x = np.mgrid[0:512, 0:512] / 512
    texture("t_weave", normal_map(smooth(512, 512, 170, 170), 0.75))
    cable = np.abs(np.sin(x * math.pi * 26)) * (0.7 + 0.3 * np.sin(y * 2 * math.pi * 40 + 6 * np.abs(x * 26 % 1 - 0.5)))
    texture("t_knit", normal_map(cable, 6))
    # Rug: a faded border and a lattice of diamonds.
    y, x = np.mgrid[0:768, 0:1024]
    edge = np.minimum(np.minimum(x, 1023 - x), np.minimum(y, 767 - y))
    u, v = (x - 512) / 128, (y - 384) / 128
    diamond = np.abs((u % 1) - 0.5) + np.abs((v % 1) - 0.5)
    rug = np.empty((768, 1024, 3))
    rug[:] = [0.50, 0.13, 0.09]
    rug[diamond < 0.34] = [0.80, 0.62, 0.40]
    rug[diamond < 0.22] = [0.13, 0.20, 0.27]
    rug[diamond < 0.08] = [0.86, 0.72, 0.5]
    rug[edge < 84] = [0.80, 0.66, 0.46]
    rug[edge < 72] = [0.13, 0.19, 0.26]
    rug[(edge < 72) & (edge > 22) & ((x // 24 + y // 24) % 3 == 0)] = [0.70, 0.33, 0.17]
    rug[edge < 14] = [0.82, 0.70, 0.52]
    rug *= (0.72 + 0.28 * smooth(768, 1024, 9, 12) + 0.16 * (noise.random((768, 1024)) - 0.5))[..., None]
    texture("t_rug", rug)
    # Evening sky outside: deep blue down to a last orange line, a few stars, treetops.
    # The panel runs from floor to ceiling; the window shows the part mapped to y 0..1.
    y, x = np.mgrid[0:1024, 0:640] / 1024
    y = (y - 0.2) / 0.45
    low = np.clip((y - 0.45) * 2.4, 0, 1)
    sky = mix([0.10, 0.17, 0.40], [0.38, 0.40, 0.55], np.clip(y * 1.5, 0, 1))
    sky = sky * (1 - low[..., None]) + np.array([0.98, 0.52, 0.25]) * low[..., None]
    for _ in range(30):
        a, b = noise.integers(200, 420), noise.integers(0, 638)
        sky[a:a + 2, b:b + 2] = [0.8, 0.85, 1]
    trees = 0.86 - 0.16 * smooth(1024, 640, 2, 9)[:1] - 0.05 * smooth(1024, 640, 2, 60)[:1]
    edge = np.clip((y - trees) * 300, 0, 1)[..., None]
    sky = sky * (1 - edge) + np.array([0.03, 0.045, 0.07]) * edge
    texture("t_sky", sky)
    # Tabby fur: soft dark bands over the back, broken up.
    y, x = np.mgrid[0:256, 0:512] / 256
    bands = 0.5 + 0.5 * np.sin(y * 2 * math.pi * 8 + np.sin(x * 2 * math.pi) + 0.6 * np.sin(x * 5 * math.pi + 1 + 5 * y))
    fur = mix([1, 0.94, 0.84], [0.66, 0.5, 0.4], np.clip(bands * 2 - 0.9, 0, 1) * (0.75 + 0.25 * np.sin(x * 3 * math.pi + 9 * y)))
    texture("t_fur", fur * (0.86 + 0.14 * noise.random((256, 512)))[..., None])
    # Print over the chair: hills under a low sun.
    y, x = np.mgrid[0:400, 0:300] / 400
    art = mix([0.95, 0.72, 0.42], [0.98, 0.9, 0.76], np.clip(1 - y * 1.6, 0, 1))
    art[(x - 0.45) ** 2 + (y - 0.36) ** 2 < 0.011] = [0.86, 0.36, 0.16]
    for base, amp, f, col in [(0.5, 0.05, 9, [0.72, 0.45, 0.32]), (0.62, 0.06, 7, [0.42, 0.36, 0.34]),
                              (0.77, 0.05, 11, [0.18, 0.25, 0.26])]:
        art[y > base + amp * np.sin(x * f + base * 20)] = col
    texture("t_art", art)


# ---------------------------------------------------------------- generated meshes


def grid_mesh(name, point, nu, nv, flat_uv=False):
    """A sheet of (nu x nv) quads from point(u, v); flat_uv lays the texture on from the front."""
    out = []
    for j in range(nv + 1):
        for i in range(nu + 1):
            out.append("v %.5f %.5f %.5f" % tuple(point(i / nu, j / nv)))
    for j in range(nv + 1):
        for i in range(nu + 1):
            u, v = point(i / nu, j / nv)[:2] if flat_uv else (i / nu, j / nv)
            out.append(f"vt {u:.4f} {v:.4f}")
    for j in range(nv):
        for i in range(nu):
            a = j * (nu + 1) + i + 1
            q = (a, a + 1, a + nu + 2, a + nu + 1)
            out.append("f " + " ".join(f"{k}/{k}" for k in q))
    op("mesh.import", id=name, format="obj", data_base64=base64.b64encode("\n".join(out).encode()).decode())


def tube(name, path, radius, n=60, sides=10):
    """A round tube along path(t), t in 0..1; radius may be a function of t."""
    def point(u, v):
        p, q = np.array(path(v)), np.array(path(min(v + 1e-3, 1) if v < 1 else v))
        d = q - p if v < 1 else p - np.array(path(v - 1e-3))
        d = d / np.linalg.norm(d)
        a = np.cross(d, [0.0, 0.0, 1.0] if abs(d[2]) < 0.9 else [1.0, 0.0, 0.0])
        a /= np.linalg.norm(a)
        r = radius(v) if callable(radius) else radius
        ang = -2 * math.pi * u
        return p + r * (math.cos(ang) * a + math.sin(ang) * np.cross(d, a))
    grid_mesh(name, point, sides, n)


def cushion(name, w, h, d):
    """A stuffed square cushion: thick in the middle, thin at the seam, corners pulled out."""
    def point(u, v):
        th, ph = 2 * math.pi * u, math.pi * (v - 0.5)
        def sg(c, e):
            return math.copysign(abs(c) ** e, c)
        x, y = sg(math.cos(ph), 0.55) * sg(math.cos(th), 0.45), sg(math.cos(ph), 0.55) * sg(math.sin(th), 0.45)
        z = math.sin(ph) * (1 - 0.55 * max(abs(x), abs(y)) ** 3)
        pinch = 1 + 0.07 * abs(x * y)
        return x * w / 2 * pinch, y * h / 2 * pinch, z * d / 2
    grid_mesh(name, point, 48, 24, flat_uv=True)


# ---------------------------------------------------------------- helpers


def mat(name, color, rough=0.7, **kw):
    op("material.create", id=f"m_{name}", base_color=[*color, 1], roughness=rough, **kw)


def node(name, mesh, material, at=(0, 0, 0), rot=None, parent=None, scale=None):
    f = {"id": name, "mesh": mesh, "material": f"m_{material}", "translation": list(at)}
    if rot:
        f["rotation_euler_deg"] = list(rot)
    if parent:
        f["parent"] = parent
    if scale:
        f["scale"] = list(scale)
    op("node.create", **f)


def group(name, at, turn=0.0, parent=None):
    f = {"id": name, "translation": list(at), "rotation_euler_deg": [0, turn, 0]}
    if parent:
        f["parent"] = parent
    op("node.create", **f)


def soft(name, size, r, seg=14):
    op("mesh.box", id=f"{name}_raw", size=list(size))
    op("mesh.bevel", id=name, source=f"{name}_raw", edges="all", width=r, segments=seg)


def materials():
    for i, c in enumerate([(0.36, 0.19, 0.095), (0.30, 0.155, 0.075), (0.42, 0.235, 0.12), (0.33, 0.18, 0.10)]):
        mat(f"floor_{i}", c, 0.42, base_color_texture="t_wood")
    mat("wall", (0.40, 0.40, 0.29), 0.95)
    mat("trim", (0.72, 0.68, 0.58), 0.6)
    mat("walnut", (0.27, 0.135, 0.065), 0.45, base_color_texture="t_wood")
    mat("oak", (0.55, 0.34, 0.17), 0.45, base_color_texture="t_wood")
    mat("sofa", (0.62, 0.24, 0.10), 0.95, normal_texture="t_weave")
    mat("cream", (0.78, 0.72, 0.58), 0.95, normal_texture="t_weave", double_sided=True)
    mat("curtain", (0.62, 0.50, 0.36), 0.95, double_sided=True)
    mat("knit", (0.78, 0.70, 0.56), 0.98, normal_texture="t_knit", double_sided=True)
    mat("teal", (0.06, 0.20, 0.22), 0.95, normal_texture="t_weave", double_sided=True)
    mat("rug", (1, 1, 1), 1.0, base_color_texture="t_rug")
    mat("fringe", (0.75, 0.65, 0.48), 1.0)
    mat("brass", (0.88, 0.62, 0.28), 0.32, metallic=0.75)
    mat("shade", (0.80, 0.62, 0.40), 0.95, emissive=[7.5, 3.7, 1.25], double_sided=True)
    mat("fairy", (1, 0.8, 0.5), 0.5, emissive=[26, 11, 2.6])
    mat("wire", (0.05, 0.06, 0.05), 0.7)
    mat("flame", (1, 0.6, 0.2), 0.5, emissive=[34, 14, 2.6])
    mat("wax", (0.88, 0.80, 0.64), 0.5, emissive=[1.2, 0.55, 0.16])
    mat("dusk", (0.02, 0.03, 0.05), 0.9, emissive=[8, 8, 8], emissive_texture="t_sky")
    mat("ceramic", (0.80, 0.76, 0.68), 0.25)
    mat("tea", (0.20, 0.07, 0.02), 0.1)
    mat("terracotta", (0.55, 0.23, 0.12), 0.85)
    mat("soil", (0.05, 0.03, 0.02), 1)
    mat("leaf", (0.07, 0.20, 0.06), 0.5, double_sided=True)
    mat("leaf_light", (0.13, 0.28, 0.08), 0.5, double_sided=True)
    mat("paper", (0.86, 0.80, 0.68), 0.9)
    mat("art", (1, 1, 1), 0.7, base_color_texture="t_art")
    mat("cat", (0.70, 0.36, 0.14), 1.0)
    mat("tabby", (0.74, 0.39, 0.16), 1.0, base_color_texture="t_fur")
    mat("cat_pale", (0.80, 0.66, 0.48), 1.0)
    mat("pink", (0.62, 0.30, 0.24), 0.8)
    mat("dark", (0.03, 0.02, 0.02), 0.5)
    for i, c in enumerate(BOOK_COLORS):
        mat(f"book_{i}", c, 0.7)


BOOK_COLORS = [(0.42, 0.08, 0.06), (0.09, 0.17, 0.26), (0.13, 0.24, 0.15), (0.62, 0.42, 0.15), (0.68, 0.60, 0.46),
               (0.30, 0.13, 0.18), (0.55, 0.24, 0.10), (0.16, 0.13, 0.12)]

# ---------------------------------------------------------------- room

LEFT, BACK, RIGHT, FRONT, TOP = -1.9, -1.5, 2.6, 3.0, 2.6
WIN = (-0.95, 0.15, 0.95, 2.05)  # z0, z1, y0, y1 on the left wall


def room():
    width, z, i = 0.15, BACK, 0
    op("mesh.box", id="plank_raw", size=[1.5, 0.03, width - 0.003])
    op("mesh.bevel", id="plank", source="plank_raw", edges="top", width=0.003)
    while z < FRONT:
        x = LEFT - rng.uniform(0, 1.4)
        while x < RIGHT:
            node(f"plank_{i}", "plank", f"floor_{rng.randrange(4)}", (x + 0.75, -0.015, z + width / 2))
            x += 1.503
            i += 1
        z += width
    op("mesh.box", id="back_wall", size=[RIGHT - LEFT + 0.2, TOP, 0.1])
    node("wall_back", "back_wall", "wall", ((LEFT + RIGHT) / 2, TOP / 2, BACK - 0.05))
    op("mesh.box", id="left_solid", size=[0.12, TOP, FRONT - BACK])
    z0, z1, y0, y1 = WIN
    op("mesh.box", id="hole", size=[0.5, y1 - y0, z1 - z0])
    cz = (BACK + FRONT) / 2
    op("mesh.boolean", id="left_wall", operation="difference", base={"mesh": "left_solid"},
       tools=[{"mesh": "hole", "translation": [0, (y0 + y1) / 2 - TOP / 2, (z0 + z1) / 2 - cz]}])
    node("wall_left", "left_wall", "wall", (LEFT - 0.06, TOP / 2, cz))
    op("mesh.box", id="ceiling_mesh", size=[RIGHT - LEFT + 0.3, 0.1, FRONT - BACK + 0.2])
    node("ceiling", "ceiling_mesh", "trim", ((LEFT + RIGHT) / 2, TOP + 0.05, cz))
    op("mesh.box", id="crown_b", size=[RIGHT - LEFT, 0.07, 0.05])
    node("crown_back", "crown_b", "trim", ((LEFT + RIGHT) / 2, TOP - 0.035, BACK + 0.025))
    op("mesh.box", id="crown_l", size=[0.05, 0.07, FRONT - BACK])
    node("crown_left", "crown_l", "trim", (LEFT + 0.025, TOP - 0.035, cz))
    op("mesh.box", id="skirt_b", size=[RIGHT - LEFT, 0.11, 0.018])
    node("skirting_back", "skirt_b", "trim", ((LEFT + RIGHT) / 2, 0.055, BACK + 0.009))
    op("mesh.box", id="skirt_l", size=[0.018, 0.11, FRONT - BACK])
    node("skirting_left", "skirt_l", "trim", (LEFT + 0.009, 0.055, cz))


def window():
    z0, z1, y0, y1 = WIN
    cz, cy, w, h = (z0 + z1) / 2, (y0 + y1) / 2, z1 - z0, y1 - y0
    op("mesh.plane", id="sky", size=[w + 0.6, TOP])
    group("outside", (LEFT - 0.25, TOP / 2, cz), 90)
    node("evening_sky", "sky", "dusk", rot=(90, 0, 0), parent="outside")
    op("mesh.box", id="bar_v", size=[0.05, h, 0.045])
    op("mesh.box", id="bar_h", size=[0.05, 0.045, w])
    op("mesh.box", id="sill", size=[0.2, 0.035, w + 0.16])
    for n, z in (("a", z0), ("b", cz), ("c", z1)):
        node(f"win_v_{n}", "bar_v", "trim", (LEFT - 0.03, cy, z))
    for n, y in (("a", y0), ("b", cy + 0.12), ("c", y1)):
        node(f"win_h_{n}", "bar_h", "trim", (LEFT - 0.03, y, cz))
    node("win_sill", "sill", "trim", (LEFT + 0.05, y0 - 0.03, cz))
    op("mesh.cylinder", id="rod", radius=0.012, height=w + 0.75, axis="z")
    node("curtain_rod", "rod", "brass", (LEFT + 0.09, y1 + 0.13, cz))

    def drape(u, v):
        fold = 0.032 * math.sin(u * 2 * math.pi * 5) * (0.55 + 0.45 * v) + 0.01 * math.sin(u * 23 + v * 3)
        return fold, -v * (y1 + 0.10), (u - 0.5) * 0.36 * (1 - 0.12 * math.sin(v * math.pi))
    grid_mesh("curtain_mesh", drape, 70, 14)
    node("curtain_l", "curtain_mesh", "curtain", (LEFT + 0.09, y1 + 0.13, z0 - 0.13))
    node("curtain_r", "curtain_mesh", "curtain", (LEFT + 0.09, y1 + 0.13, z1 + 0.15))


def rug():
    op("mesh.box", id="rug_mesh", size=[2.3, 0.014, 1.6])
    group("rug_set", (0.05, 0.007, 0.35), 6)
    node("rug_top", "rug_mesh", "rug", parent="rug_set")
    op("mesh.box", id="tassel", size=[0.05, 0.006, 0.012])
    for s in (-1, 1):
        for i in range(44):
            node(f"tassel_{'l' if s < 0 else 'r'}{i}", "tassel", "fringe",
                 (s * 1.17, -0.003, -0.785 + i * 1.57 / 43), (0, rng.uniform(-14, 14), 0), "rug_set")


# ---------------------------------------------------------------- furniture


def armchair():
    group("armchair", (-0.82, 0, -0.52), 32)
    p = "armchair"
    soft("chair_base", (0.84, 0.17, 0.76), 0.04)
    node("chair_frame", "chair_base", "sofa", (0, 0.235, 0), parent=p)
    soft("seat_mesh", (0.58, 0.17, 0.66), 0.065)
    node("chair_seat", "seat_mesh", "sofa", (0, 0.40, 0.055), parent=p)
    soft("back_mesh", (0.80, 0.80, 0.17), 0.075)
    node("chair_back", "back_mesh", "sofa", (0, 0.62, -0.335), (-9, 0, 0), p)
    cushion("back_pad", 0.60, 0.54, 0.22)
    node("chair_back_pad", "back_pad", "sofa", (0, 0.72, -0.215), (-11, 0, 0), p)
    soft("arm_mesh", (0.17, 0.44, 0.74), 0.075)
    for n, s in (("l", -1), ("r", 1)):
        node(f"chair_arm_{n}", "arm_mesh", "sofa", (s * 0.365, 0.41, 0.02), parent=p)
    op("mesh.cylinder", id="chair_leg", radius=0.017, top_radius=0.028, height=0.16)
    for i, (x, z) in enumerate([(-0.34, 0.3), (0.34, 0.3), (-0.34, -0.3), (0.34, -0.3)]):
        node(f"chair_leg_{i}", "chair_leg", "walnut", (x, 0.08, z), parent=p)
    cushion("cushion_mesh", 0.42, 0.40, 0.17)
    node("chair_cushion", "cushion_mesh", "teal", (-0.09, 0.665, -0.055), (-20, 8, 7), p)

    # A knitted throw over the right arm: up the inside, over the top, down the outside.
    prof = [(-0.095, 0.47), (-0.097, 0.56), (-0.075, 0.625), (-0.03, 0.643), (0.03, 0.643), (0.075, 0.625),
            (0.097, 0.56), (0.10, 0.44), (0.105, 0.30), (0.112, 0.17)]
    seg = [math.dist(a, b) for a, b in zip(prof, prof[1:])]
    cum = np.concatenate([[0], np.cumsum(seg)]) / sum(seg)

    def throw(u, v):
        x, y = np.interp(v, cum, [q[0] for q in prof]), np.interp(v, cum, [q[1] for q in prof])
        loose = max(0, v - 0.55)
        ripple = 0.022 * loose * 2 * (1 + math.sin(u * 15)) + 0.003 * math.sin(u * 40)
        return x + (ripple if v > 0.5 else 0), y + 0.004 + 0.02 * loose * math.sin(u * 7), (u - 0.5) * 0.42 + 0.03 * v
    grid_mesh("throw_mesh", throw, 60, 60)
    node("throw", "throw_mesh", "knit", (0.365, 0, 0.09), parent=p)
    op("mesh.cylinder", id="strand", radius=0.0035, height=0.06, segments=8)
    for i in range(22):
        u = (i + 0.5) / 22
        x, y, z = throw(u, 1)
        node(f"throw_fringe_{i}", "strand", "knit", (0.365 + x, y - 0.028, z + 0.09),
             (rng.uniform(-9, 9), 0, rng.uniform(-6, 6)), p)


def ottoman_and_cat():
    group("ottoman", (0.12, 0.014, 0.62), 20)
    op("mesh.cylinder", id="pouf_raw", radius=0.27, height=0.25, segments=56)
    op("mesh.bevel", id="pouf", source="pouf_raw", edges=["top", "bottom"], width=0.07, segments=6)
    node("ottoman_seat", "pouf", "cream", (0, 0.215, 0), parent="ottoman")
    op("mesh.cylinder", id="pouf_leg", radius=0.014, top_radius=0.022, height=0.10)
    for i in range(4):
        a = math.radians(45 + 90 * i)
        node(f"ottoman_leg_{i}", "pouf_leg", "walnut", (0.17 * math.cos(a), 0.05, 0.17 * math.sin(a)), parent="ottoman")
    # The cat, curled up asleep.
    group("cat", (0, 0.335, 0), -45, "ottoman")
    op("mesh.sphere", id="ball", radius=1)
    node("cat_body", "ball", "tabby", (0, 0.07, -0.02), (0, 0, 90), "cat", (0.078, 0.19, 0.135))
    node("cat_haunch", "ball", "tabby", (-0.105, 0.062, 0.03), (0, 25, 90), "cat", (0.072, 0.088, 0.095))
    node("cat_shoulder", "ball", "cat", (0.10, 0.06, 0.03), (0, -20, 0), "cat", (0.085, 0.066, 0.085))
    group("cat_head", (0.075, 0.062, 0.135), 12, "cat")
    node("cat_skull", "ball", "cat", parent="cat_head", scale=(0.066, 0.055, 0.058))
    node("cat_muzzle", "ball", "cat_pale", (0, -0.016, 0.046), parent="cat_head", scale=(0.03, 0.02, 0.022))
    node("cat_nose", "ball", "pink", (0, -0.004, 0.066), parent="cat_head", scale=(0.007, 0.005, 0.005))
    op("mesh.cylinder", id="ear", radius=0.024, top_radius=0.003, height=0.046, segments=20)
    op("mesh.cylinder", id="lid", radius=0.0022, height=0.021, axis="x", segments=8)
    for n, k in (("a", -1), ("b", 1)):
        node(f"cat_ear_{n}", "ear", "cat", (k * 0.04, 0.056, -0.004), (-8, 0, -k * 16), "cat_head", (1, 1, 0.5))
        node(f"cat_ear_in_{n}", "ear", "pink", (k * 0.040, 0.053, 0.005), (-8, 0, -k * 16), "cat_head", (0.62, 0.75, 0.4))
        node(f"cat_eye_{n}", "lid", "dark", (k * 0.027, 0.006, 0.0525), (0, k * 24, k * 12), "cat_head")
    node("cat_paw", "ball", "cat_pale", (0.0, 0.022, 0.150), (0, -10, 0), "cat", (0.04, 0.02, 0.022))
    tube("tail", lambda t: (-0.19 * math.cos(2.5 * t - 0.6), 0.026, 0.03 + 0.135 * math.sin(2.5 * t - 0.6)),
         lambda t: 0.024 * (1 - 0.35 * t) * min(1, (1.001 - t) * 14) + 1e-4)
    node("cat_tail", "tail", "tabby", parent="cat")


def side_table():
    group("table", (0.10, 0, -0.42))
    op("mesh.cylinder", id="top_raw", radius=0.25, height=0.028, segments=72)
    op("mesh.bevel", id="table_top_mesh", source="top_raw", edges=["top", "bottom"], width=0.008, segments=3)
    node("table_top", "table_top_mesh", "oak", (0, 0.536, 0), parent="table")
    op("mesh.cylinder", id="table_leg", radius=0.013, top_radius=0.019, height=0.54)
    for i in range(3):
        a = 90 + 120 * i
        r = math.radians(a)
        node(f"table_leg_{i}", "table_leg", "walnut", (0.165 * math.cos(r), 0.271, -0.165 * math.sin(r)),
             parent="table", rot=(9 * math.sin(r) * 1.0, 0, 9 * math.cos(r)))
    # Mug: a hollowed cylinder, a handle and the tea in it.
    op("mesh.cylinder", id="mug_out", radius=0.041, height=0.09)
    op("mesh.cylinder", id="mug_in", radius=0.036, height=0.09)
    op("mesh.boolean", id="mug_mesh", operation="difference", base={"mesh": "mug_out"},
       tools=[{"mesh": "mug_in", "translation": [0, 0.008, 0]}])
    op("mesh.torus", id="handle", radius=0.026, tube=0.006, axis="z")
    op("mesh.cylinder", id="tea_mesh", radius=0.0362, height=0.004)
    node("mug", "mug_mesh", "ceramic", (0, 0.65, 0), (0, 25, 0))
    node("mug_handle", "handle", "ceramic", (0.045, 0, 0), parent="mug")
    node("mug_tea", "tea_mesh", "tea", (0, 0.027, 0), parent="mug")
    op("constraint.rest", id="mug_on_table", node="mug", target="table_top", offset=[0.12, 0.10])
    # Candle in a brass dish.
    op("mesh.cylinder", id="dish", radius=0.045, top_radius=0.052, height=0.012)
    op("mesh.cylinder", id="candle_mesh", radius=0.026, height=0.075)
    node("candle_dish", "dish", "brass", (0, 0.6, 0))
    op("constraint.rest", id="dish_on_table", node="candle_dish", target="table_top", offset=[0.08, -0.12])
    node("candle", "candle_mesh", "wax", (0, 0.7, 0))
    op("constraint.rest", id="candle_on_dish", node="candle", target="candle_dish")
    node("candle_flame", "ball", "flame", (0, 0.054, 0), parent="candle", scale=(0.0055, 0.014, 0.0055))
    # Two books and reading glasses.
    prev = "table_top"
    for i, (w, h, d, c, turn) in enumerate([(0.20, 0.032, 0.14, 1, 12), (0.18, 0.026, 0.125, 3, 27)]):
        book(f"table_book_{i}", w, h, d, c)
        op("node.create", id=f"table_book_{i}", mesh=f"table_book_{i}_cover", material=f"m_book_{c}",
           translation=[0, 0.7, 0], rotation_euler_deg=[0, turn, 0])
        node(f"table_book_{i}_pages", f"table_book_{i}_block", "paper", (0.004, 0, 0.004), parent=f"table_book_{i}")
        op("constraint.rest", id=f"table_book_{i}_rest", node=f"table_book_{i}", target=prev,
           offset=[-0.09, 0.03] if i == 0 else [0, 0])
        prev = f"table_book_{i}"


def book(name, w, h, d, _):
    """A cover (two boards and a spine) and a page block, lying flat."""
    op("mesh.box", id=f"{name}_solid", size=[w, h, d])
    op("mesh.box", id=f"{name}_cut", size=[w, h - 0.007, d + 0.02])
    op("mesh.boolean", id=f"{name}_cover", operation="difference", base={"mesh": f"{name}_solid"},
       tools=[{"mesh": f"{name}_cut", "translation": [0.005, 0, 0]}])
    op("mesh.box", id=f"{name}_block", size=[w - 0.014, h - 0.0072, d - 0.010])


def lamp():
    x, z = -0.10, -1.12
    group("lamp", (x, 0, z))
    op("mesh.cylinder", id="lamp_base_raw", radius=0.14, height=0.025, segments=64)
    op("mesh.bevel", id="lamp_base", source="lamp_base_raw", edges="top", width=0.01, segments=4)
    node("lamp_foot", "lamp_base", "brass", (0, 0.0125, 0), parent="lamp")
    op("mesh.cylinder", id="lamp_pole", radius=0.010, height=1.50)
    node("lamp_stem", "lamp_pole", "brass", (0, 0.77, 0), parent="lamp")
    op("mesh.cylinder", id="shade_out", radius=0.215, top_radius=0.145, height=0.27, segments=72)
    op("mesh.cylinder", id="shade_in", radius=0.2145, top_radius=0.1405, height=0.29, segments=72)
    op("mesh.boolean", id="shade_mesh", operation="difference", base={"mesh": "shade_out"}, tools=[{"mesh": "shade_in"}])
    node("lamp_shade", "shade_mesh", "shade", (0, 1.60, 0), parent="lamp")
    return x, z


def bookcase():
    group("bookcase", (0.98, 0, BACK + 0.16))
    w, h, d, t = 1.05, 2.02, 0.28, 0.026
    op("mesh.box", id="case_side", size=[t, h, d])
    op("mesh.box", id="case_board", size=[w - 2 * t, t, d - 0.01])
    op("mesh.box", id="case_panel", size=[w - 0.01, h - 0.01, 0.01])
    for n, s in (("l", -1), ("r", 1)):
        node(f"case_side_{n}", "case_side", "walnut", (s * (w - t) / 2, h / 2, 0), parent="bookcase")
    node("case_back", "case_panel", "walnut", (0, h / 2, -d / 2 + 0.006), parent="bookcase")
    ys = [0.08, 0.47, 0.86, 1.25, 1.64, h - t / 2]
    for i, y in enumerate(ys):
        node(f"case_shelf_{i}", "case_board", "walnut", (0, y, 0), parent="bookcase")
    for s in range(5):
        # Books fill part of the shelf; an ornament takes the rest on some shelves.
        room_w = [0.94, 0.94, 0.64, 0.94, 0.60][s]
        ids, used = [], 0.0
        while True:
            bw = rng.uniform(0.018, 0.052)
            if used + bw + 0.002 > room_w:
                break
            bh, bd = rng.uniform(0.21, 0.315), rng.uniform(0.15, 0.20)
            b = f"shelf{s}_book{len(ids)}"
            op("mesh.box", id=f"{b}_raw", size=[bw, bh, bd])
            op("mesh.bevel", id=f"{b}_mesh", source=f"{b}_raw", edges={"parallel": "y"}, width=0.004, segments=2)
            node(b, f"{b}_mesh", f"book_{rng.randrange(8)}", (0, 1, 0))
            if rng.random() < 0.5:
                op("mesh.box", id=f"{b}_band_mesh", size=[bw * 0.985, 0.012, 0.002])
                node(f"{b}_band", f"{b}_band_mesh", "brass", (0, bh * 0.32, bd / 2), parent=b)
            ids.append(b)
            used += bw + 0.002
        mark = f"shelf{s}_middle"  # what the row is centred on
        shift = [0, 0, -0.15, 0, 0.17][s]
        op("node.create", id=mark, parent=f"case_shelf_{s}", translation=[shift, 0, 0])
        op("constraint.line", id=f"row{s}", nodes=ids, target=mark, axis="x", gap=0.002)
        for b in ids:
            op("constraint.align", id=f"{b}_y", node=b, target=f"case_shelf_{s}", axis="y", face="min", to="max")
            op("constraint.align", id=f"{b}_z", node=b, target=f"case_shelf_{s}", axis="z", face="max", offset=-0.035)
    # A vase on one shelf, a brass globe on another.
    op("mesh.sphere", id="vase_ball", radius=0.085)
    op("mesh.cylinder", id="vase_neck", radius=0.03, top_radius=0.04, height=0.09)
    node("vase", "vase_ball", "ceramic", (0.33, ys[2] + 0.095, 0.02), parent="bookcase")
    node("vase_top", "vase_neck", "ceramic", (0, 0.11, 0), parent="vase")
    for i in range(7):
        a, lean = i * 2.4, rng.uniform(10, 28)
        op("mesh.cylinder", id=f"stem_{i}", radius=0.0016, height=0.16, segments=6)
        r = math.radians(lean)
        dx, dz = math.sin(r) * math.cos(a), math.sin(r) * math.sin(a)
        node(f"sprig_{i}", f"stem_{i}", "leaf_light", (dx * 0.08, 0.14 + 0.075 * math.cos(r), dz * 0.08),
             (math.degrees(math.asin(dz)), 0, -math.degrees(math.asin(dx))), "vase")
        node(f"sprig_head_{i}", "ball", "book_3", (dx * 0.17, 0.14 + 0.16 * math.cos(r), dz * 0.17), parent="vase",
             scale=(0.011, 0.014, 0.011))
    node("globe", "vase_ball", "brass", (-0.34, ys[4] + 0.11, 0.02), parent="bookcase")
    op("mesh.cylinder", id="globe_foot", radius=0.05, top_radius=0.018, height=0.03)
    node("globe_stand", "globe_foot", "walnut", (0, -0.082, 0), parent="globe")


def plant():
    group("plant", (-1.60, 0, 0.62))
    op("mesh.cylinder", id="pot_out", radius=0.12, top_radius=0.16, height=0.27, segments=56)
    op("mesh.cylinder", id="pot_in", radius=0.105, top_radius=0.147, height=0.27, segments=56)
    op("mesh.boolean", id="pot_mesh", operation="difference", base={"mesh": "pot_out"},
       tools=[{"mesh": "pot_in", "translation": [0, 0.02, 0]}])
    node("pot", "pot_mesh", "terracotta", (0, 0.135, 0), parent="plant")
    op("mesh.cylinder", id="soil_mesh", radius=0.138, height=0.02)
    node("pot_soil", "soil_mesh", "soil", (0, 0.225, 0), parent="plant")
    # Arching strap leaves: a folded blade that bends over with its length.
    for k in range(4):
        length, bend = [0.62, 0.78, 0.9, 0.5][k], [1.5, 1.15, 0.8, 1.9][k]

        def blade(u, v, length=length, bend=bend):
            s, w = v, 0.036 * math.sin(math.pi * min(1, 0.12 + v * 0.88)) ** 0.7 + 0.0005
            ang = bend * s * s
            r = length * (s - 0.18 * bend * s**3 / 3)
            y = length * s * math.cos(ang * 0.55)
            return (u - 0.5) * 2 * w, y - 0.25 * abs(u - 0.5) * w, r * math.sin(ang * 0.75)
        grid_mesh(f"blade_{k}", blade, 4, 18)
    for i in range(26):
        k = [3, 0, 0, 1, 1, 2][i % 6]
        a = i * 137.5
        node(f"leaf_{i}", f"blade_{k}", "leaf" if i % 3 else "leaf_light",
             (0.04 * math.sin(math.radians(a)), 0.23, 0.04 * math.cos(math.radians(a))),
             (0, a, 0), "plant", [rng.uniform(0.85, 1.12)] * 3)


def wall_things():
    group("picture", (-0.88, 1.62, BACK + 0.014))
    w, h, b = 0.46, 0.60, 0.028
    op("mesh.box", id="frame_solid", size=[w, h, 0.026])
    op("mesh.box", id="frame_cut", size=[w - 2 * b, h - 2 * b, 0.1])
    op("mesh.boolean", id="frame_mesh", operation="difference", base={"mesh": "frame_solid"}, tools=[{"mesh": "frame_cut"}])
    node("picture_frame", "frame_mesh", "oak", parent="picture")
    op("mesh.box", id="mount", size=[w - 2 * b, h - 2 * b, 0.006])
    node("picture_mount", "mount", "paper", (0, 0, -0.006), parent="picture")
    op("mesh.plane", id="print", size=[0.27, 0.36])
    node("picture_print", "print", "art", (0, 0.01, -0.0015), (90, 0, 0), "picture")

    # Fairy lights in two swags along the back wall.
    def swag(t):
        x = LEFT + 0.04 + t * 2.28
        s = (t * 2) % 1 if t < 1 else 1
        return x, 2.42 - 0.20 * 4 * s * (1 - s), BACK + 0.004
    tube("fairy_wire", swag, 0.003, 90, 6)
    node("fairy_string", "fairy_wire", "wire")
    for i in range(23):
        x, y, z = swag((i + 0.5) / 23)
        node(f"fairy_{i}", "ball", "fairy", (x, y - 0.014, z + 0.007), scale=(0.0085, 0.012, 0.0085))


def lights(x, z):
    op("light.point", id="lamp_light", position=[x, 1.57, z], lumens=1300, color=[1, 0.56, 0.25])
    # What the fabric shade lets through, and the warm light the room sends back.
    op("light.point", id="shade_glow", position=[x + 0.05, 1.5, z + 0.35], lumens=420, color=[1, 0.55, 0.24], shadows=False)
    op("light.point", id="room_fill", position=[1.6, 2.2, 2.4], lumens=1050, color=[1, 0.66, 0.40], shadows=False)
    op("light.spot", id="dusk_light", position=[LEFT - 0.5, 2.2, -0.4], target=[-0.6, 0.2, 0.2], angle_deg=75, blend=0.8,
       lumens=320, color=[0.36, 0.55, 1], shadows=False)


def cameras():
    op("camera.look_at", id="wide", eye=[1.75, 1.42, 3.15], target=[-0.22, 0.92, -0.6], vertical_fov_deg=39)
    op("camera.look_at", id="chair", eye=[0.85, 1.12, 1.85], target=[-0.42, 0.58, -0.35], vertical_fov_deg=40)
    op("camera.look_at", id="cat_view", eye=[0.24, 0.78, 1.62], target=[0.09, 0.36, 0.62], vertical_fov_deg=30)
    op("camera.look_at", id="table_view", eye=[0.62, 0.92, 0.42], target=[0.08, 0.57, -0.44], vertical_fov_deg=34)


def main():
    args = [a for a in sys.argv[1:] if a != "--draft"]
    draft = "--draft" in sys.argv
    out = args[0] if args else "out/reading_corner"
    textures()
    materials()
    room(), window(), rug(), armchair(), ottoman_and_cat(), side_table(), bookcase(), plant(), wall_things()
    lights(*lamp())
    cameras()
    look = {"preset": "none", "tonemap": "agx", "quality": "standard" if draft else "high", "exposure_ev100": 3.9}
    size = [720, 480] if draft else [1500, 1000]
    r = engine3d.Engine(out=out).apply({"version": 1, "scene": "corner", "ops": ops, "outputs": [
        {"kind": "check"},
        *({"kind": "render", "camera": c, "size": size, "path": c, **look} for c in ("wide", "chair", "table_view", "cat_view")),
        {"kind": "export", "format": "glb", "path": "reading_corner.glb"},
    ]})
    if not r["ok"]:
        sys.exit(str(r["error"]))
    for o in r["outputs"]:
        if not o["ok"]:
            sys.exit(str(o["error"]))
    # Legs in seats, tassels in the rug, leaves in leaves: joints overlap on purpose here.
    issues = [i for i in r["outputs"][0]["check"]["issues"] if i["severity"] != "info"]
    joints = [i for i in issues if i["code"] == "INTERSECTING"]
    print(f"{len(ops)} ops; check: {len(joints)} overlapping joints, {len(issues) - len(joints)} other warnings")
    for i in issues:
        if i not in joints:
            print(" ", i["code"], i["message"][:160], i["nodes"][:3])
    sys.exit(len(issues) > len(joints))


if __name__ == "__main__":
    main()

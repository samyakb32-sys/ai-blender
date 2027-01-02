#!/usr/bin/env python3
"""Random and hostile requests against `engine3d serve` (no GPU).

    python3 scripts/fuzz.py [--seconds 20] [--seed 1] [--exe target/debug/engine3d]

Use a debug build: it stops on integer overflow. Three parts share the time:

- ops: random edits drawn from the request schema, some with extreme numbers. After each,
  a refused request must leave the scene hash alone and name a path; an accepted one must
  undo and redo to the same hashes and be reported; inspect must hold no null (a
  non-finite number); a GLB export must import again.
- files: a valid GLB, OBJ, STL, PLY and 3MF with random damage, imported and inspected.
- films: random cards, titles and sounds from the schema, joined to a small video.

A crash, a reply slower than 15 s (60 s in an unoptimised build) or more than 6 GB of memory is a failure too. Exits 1
and prints the request behind each distinct finding. Same seed, same requests.
"""

import argparse
import base64
import copy
import gzip
import io
import json
import os
import random
import re
import select
import struct
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFS = json.loads((ROOT / "schemas/request.v1.json").read_text())["$defs"]
# Exercised on their own: files below, undo and redo after every edit.
SKIP = {"mesh.import", "scene.import", "texture.create", "history.undo", "history.redo"}
OPS = [o for o in DEFS["Op"]["oneOf"] if o["properties"]["op"]["const"] not in SKIP]

NUMBERS = [0, -0.0, 5e-324, 1e-300, 1e-12, 1e12, 1e30, 1e39, 1e154, 1e200, 1e308, -1e308, -1, 90, 360, 2**53]
INTEGERS = [0, 1, -1, 10**5, 10**6, 2**31, 2**32 - 1, 2**53, -(2**53), 2**63 - 1, -(2**63)]
JUNK = [*NUMBERS, *INTEGERS, 2**63, 2**64 - 1, None, True, "", "x" * 300, "a\nb", [], {}, "SCALAR", "MAT4", "CUBICSPLINE", 5121, 5125]
TAGS = ["all", "top", "bottom", "side", "left", "right", "surface"]

SVG = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 60"><defs><clipPath id="c"><circle cx="30" cy="30" r="20"/></clipPath>
<linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
<rect width="80" height="60" fill="#fff"/><g clip-path="url(#c)" transform="rotate(10)"><path id="p" d="M5 5C20 0 40 60 60 10Q70 30 50 50A9 9 0 1 1 20 40Z" fill="url(#g)"/></g>
<use href="#p" x="9" fill="none" stroke="#0a0" stroke-width="3" stroke-dasharray="4 2"/><text x="9" y="50" font-size="14">Ab</text></svg>"""

# Three pictures of 4 x 4.
GIF = (
    "R0lGODlhBAAEAIEAAP8A//8AAAAA/wAAACH/C05FVFNDQVBFMi4wAwEAAAAh+QQACgAAACwAAAAABAAEAAAIEAADDBgQAIAAAQAEEjSIMCAAIfkEAQUABAAsAAAAAAQABACB/zz//zwA"
    "ADz/ADwACBAABQgAIGDAgAADBBI0iDAgACH5BAEUAAQALAAAAAAEAAQAgf94//94AAB4/wB4AAgQAAcEGDBAAAABAgQSNIgwIAA7"
)

START = [
    {"op": "mesh.box", "id": "m_b"},
    {"op": "mesh.cylinder", "id": "m_c", "rings": 3},
    {"op": "mesh.sphere", "id": "m_s", "segments": 8, "rings": 4},
    {"op": "mesh.cushion", "id": "m_o", "size": [0.5, 0.15, 0.4], "square": 0.6},
    {"op": "mesh.lathe", "id": "m_l", "profile": [[0, 0], [0.3, 0.1], [0.2, 0.5]], "wall": 0.02, "segments": 6},
    {"op": "mesh.tube", "id": "m_t", "path": [[0, 0, 0], [1, 0, 0], [1, 1, 0]], "radius": 0.1, "sides": 6},
    {"op": "mesh.sculpt", "id": "m_u", "parts": [{"at": [0, 0, 0], "radius": 0.3}], "detail": 8},
    {"op": "mesh.subdivide", "id": "m_d", "source": "m_b", "levels": 1},
    {"op": "mesh.extrude", "id": "m_e", "outline": [[0, 0], [1, 0], [1, 1], [0, 1]], "holes": [[[0.3, 0.3], [0.6, 0.3], [0.5, 0.6]]], "depth": 0.2},
    {"op": "mesh.text", "id": "m_w", "text": "Ab", "steps": 2},
    {"op": "mesh.polygons", "id": "m_p", "vertices": [[0, 0, 0], [1, 0, 0], [0, 1, 0], [0, 0, 1]], "faces": [[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]},
    {"op": "mesh.displace", "id": "m_n", "source": "m_s", "height": 0.1},
    {"op": "mesh.plane", "id": "m_f", "divisions": 6},
    *({"op": "node.create", "id": f"n_{i}", "mesh": ["m_b", "m_c", "m_s"][i % 3], "translation": [i * 1.5, i % 2, 0]} for i in range(5)),
    {"op": "node.create", "id": "drive", "mesh": "m_b"}, {"op": "node.create", "id": "wheel", "mesh": "m_c", "parent": "drive"},
    {"op": "node.fade", "node": "n_0", "keys": [[0, 0], [6, 1]], "interpolation": "linear"},
    {"op": "light.spot", "id": "l_v", "position": [0, 4, 3], "direction": [0, -1, -0.5], "lumens": 500, "angle_deg": 50},
    {"op": "value.animate", "id": "l_v", "keys": {"lumens": [[0, 0], [8, 900]], "color": [[0, 1], [8, [1, 0.5, 0.2]]], "direction": [[2, [0, -1, 0]], [9, [1, -1, 0]]]}, "interpolation": "bounce", "repeat": 2},
    {"op": "track.set", "node": "n_1", "path": "rotation_euler_deg", "keys": [[0, [0, 0, 0]], [12, [0, 90, 0]], [20, [0, 200, 0]]], "interpolation": "smooth", "repeat": 2},
    {"op": "node.move", "id": "drive", "path": [[0, 0, 5], [4, 0, 6], [6, 1, 9]], "speed": 8, "from": 2, "on": ["n_0"], "lean": 1, "offset": -1, "wheels": ["wheel"], "steers": ["wheel"]},
    {"op": "node.create", "id": "bead", "mesh": "m_s"}, {"op": "node.pattern", "id": "bead", "pattern": {"kind": "path", "path": [[0, 3, 5], [2, 3, 6], [5, 4, 5], [0, 3, 5]], "count": 5, "turn": "full"}},
    {"op": "node.create", "id": "pair", "children": ["bead_1", "bead_2"]},
    {"op": "node.copy", "id": "pair", "to": "pair_b", "by": [1, 0, 0], "rotation_euler_deg": [0, 20, 0], "scale": [0.5, 0.5, 0.5]},
    {"op": "node.copy", "id": "pair", "to": "pair_c", "mirror": "x", "plane": 0.5},
    {"op": "node.create", "id": "bee", "mesh": "m_s"}, {"op": "node.pattern", "id": "bee", "pattern": {"kind": "formula", "count": 4, "at": "vec3(i, sin(t*3+i), random(i))", "turn": "vec3(0, 90*u, 0)", "scale": "1-u*0.5", "to": 5}},
    {"op": "node.create", "id": "sheet", "mesh": "m_f", "translation": [0, 2, 0]},
    {"op": "node.create", "id": "stands", "mesh": "m_b", "translation": [1.5, 0.1, 0], "on": ["n_1", "n_0"]},
    {"op": "light.moon", "id": "l_moon", "elevation_deg": 30, "azimuth_deg": 200, "lit": -0.4, "size": 6, "lux": 2},
    {"op": "light.sun", "id": "l_sun", "elevation_deg": 12, "azimuth_deg": 200},
    {"op": "node.create", "id": "cork", "mesh": "m_b", "translation": [0, 6.4, 0], "scale": [0.4, 0.4, 0.4]},
    {"op": "node.create", "id": "pudding", "mesh": "m_c", "translation": [-3, 2, 0]},
    {"op": "mesh.drape", "id": "m_h", "node": "sheet", "seconds": 0.2},
    {"op": "node.create", "id": "sheet2", "mesh": "m_f", "parent": "n_1", "translation": [0, 3, 0]},
    {"op": "mesh.drape", "id": "m_g", "node": "sheet2", "pin_side": "+x", "wind": [3, 0, 1], "to": 5, "tear": 0.05},
    {"op": "mesh.liquid", "id": "m_q", "fill": [{"at": [0, 3, 0], "radius": 0.3}], "pour": [{"at": [1, 3, 0], "radius": 0.1}], "within": {"min": [-0.5, 2, -0.5], "max": [1.5, 3.6, 0.5]}, "to": 3, "detail": 16},
    {"op": "mesh.liquid", "id": "m_qf", "fill": [{"at": [0, 6, 0], "size": [1, 0.5, 1]}], "within": {"min": [-0.6, 5.6, -0.6], "max": [0.6, 7, 0.6]}, "walls": True, "foam": 2, "floats": [{"node": "cork", "density": 300}], "to": 3, "detail": 16},
    {"op": "mesh.hair", "id": "m_y2", "source": "m_s", "count": 30, "length": 0.2, "feathers": "round"},
    {"op": "mesh.hair", "id": "m_y", "source": "m_s", "count": 30, "length": 0.2, "wind": [2, 0, 0], "to": 6},
    {"op": "mesh.loft", "id": "m_lo", "sections": [{"at": [0, 0, 0], "size": [1, 0.5], "round": 0.4, "turn_deg": 20}, {"at": [0, 1, 0], "size": 0.5, "sharp": True}, {"at": [0.5, 2, 0], "size": 0}], "steps": 4, "sides": 16, "start": "round"},
    {"op": "mesh.loft", "id": "m_lp", "sections": [{"at": [0, 0, 0], "outline": [[1, 0], [0, 1], [-1, 0]]}, {"at": [0, 0, 2], "outline": [[1, 0], [0, 2], [-1, 0], [0, -1]], "facing": [0, 0, 1]}, {"at": [2, 0, 3], "size": [1, 2]}], "closed": True, "smooth_outline": True, "up": [0, 1, 0]},
    {"op": "mesh.loft", "id": "m_lq", "sections": [{"at": [0, 0, 0], "outline": [[-1, 1], [0, 0], [1, 1]]}, {"at": [0, 0, 3], "outline": [[-1, 1], [1, 1]]}], "sheet": True, "smooth": False},
    {"op": "mesh.sweep", "id": "m_sw", "outline": [[-1, 0], [1, 0], [1, 0.2]], "path": [[0, 0, 0], [3, 0, 1], [6, 1, 0]], "sizes": [1, 2, 1], "twist_deg": 20, "dash": [1, 0.5], "steps": 4},
    {"op": "mesh.tree", "id": "m_tr", "kind": "willow", "detail": 0.05, "wind": [3, 0, 1], "to": 6},
    {"op": "mesh.rope", "id": "m_ro", "a": [0, 3, 0], "b": {"node": "n_1", "at": [1, 1, 0]}, "length": 4, "wind": [2, 0, 0], "to": 4},
    {"op": "mesh.rope", "id": "m_rs", "look": "spring", "a": [0, 3, 0], "b": {"node": "n_1"}, "coils": 5, "coil_radius": 0.05},
    {"op": "mesh.rope", "id": "m_rc", "look": "chain", "a": {"node": "n_1"}, "length": 0.4, "radius": 0.01},
    {"op": "mesh.terrain", "id": "m_tn", "kind": "island", "size": [40, 30], "detail": 24, "level": [{"at": [2, 3], "radius": 4}],
     "lakes": [{"at": [-6, 2], "size": [9, 7]}], "rivers": [{"path": [[8, -9], [2, -3], [-5, 2]], "width": 4}],
     "roads": [{"path": [[-9, 0], [0, 4], [9, 0]], "width": 1, "lines": True}]},
    {"op": "node.create", "id": "tk_f", "mesh": "m_f", "translation": [0, 0, 40]},
    {"op": "node.create", "id": "tk_b", "mesh": "m_s", "translation": [-0.3, 0.1, 40], "scale": [0.2, 0.2, 0.2]},
    {"op": "track.set", "node": "tk_b", "path": "translation", "keys": [[0, [-0.3, 0.1, 40]], [4, [0.3, 0.1, 40]]]},
    {"op": "light.point", "id": "lp_n", "parent": "tk_b", "position": [0, 1, 0], "profile": "headlight",
     "direction": [0, -0.1, 1], "turn_deg": 10, "kelvin": 4000},
    {"op": "light.spot", "id": "lp_s", "parent": "tk_b", "position": [0, 1, 0], "target": [1, 0, 2],
     "kelvin": 2700},
    {"op": "ground.tracks", "id": "g_wt", "on": "tk_f", "by": "tk_b", "kind": "wet", "fine": 0.05},
    {"op": "flock.create", "id": "fk_a", "kind": "fish", "count": 4, "within": [3, 2, 3], "avoid": [], "flee": ["tk_b"], "to": 4},
    {"op": "flock.create", "id": "fk_c", "kind": "pigeon", "count": 3, "at": [0, 3, 30], "rest": {"at": [0, 0, 30], "spread": 4, "from": 1, "until": 3, "shy": 2}, "flee": ["tk_b"], "avoid": [], "to": 4},
    {"op": "flock.create", "id": "fk_b", "node": "tk_b", "count": 3, "path": [[0, 3, 40], [5, 3, 40]], "order": "v", "to": 4},
    {"op": "ground.tracks", "id": "g_tk", "on": "tk_f", "by": "tk_b", "kind": "mud", "fine": 0.05},
    {"op": "grass.create", "id": "g_gr", "on": "sheet", "at": [0, 0], "radius": 3, "count": 300, "flowers": 5, "height": 0.1, "color": [0.1, 0.2, 0.05], "avoid": ["cork"], "clear": 0.05, "wind": [2, 0, 1], "to": 6},
    {"op": "mesh.formula", "id": "m_fs", "solid": "smin(length(p)-0.4, box(p-0.3, vec3(0.2)), a)", "let": {"a": "0.1+t"}, "size": [1, 1.2, 1], "detail": 16, "to": 4},
    {"op": "mesh.formula", "id": "m_fu", "surface": "vec3(cos(u*6), v+t, sin(u*6))", "steps": [12, 4], "color": "vec3(u, v, 1)", "to": 4},
    {"op": "mesh.formula", "id": "m_fc", "curve": "vec3(cos(u*2*pi), 0, sin(u*2*pi))", "radius": "0.1+u", "steps": [12, 5]},
    {"op": "mesh.formula", "id": "m_fm", "source": "m_b", "move": "0.1*sin(p.x*9+t)", "to": 4},
    {"op": "mesh.gear", "id": "m_g1", "teeth": 12, "module": 0.1, "spokes": 3, "bore": 0.1},
    {"op": "mesh.gear", "id": "m_g2", "teeth": 10, "module": 0.1, "helix_deg": 0, "bore": 0},
    {"op": "mesh.gear", "id": "m_g3", "teeth": 5, "kind": "rack", "module": 0.1},
    {"op": "node.create", "id": "gear_a", "mesh": "m_g1", "translation": [9, 5, 0]},
    {"op": "node.create", "id": "gear_b", "mesh": "m_g2", "translation": [10.1, 5, 0]},
    {"op": "node.create", "id": "gear_c", "mesh": "m_g3", "translation": [9, 4.4, 0]},
    {"op": "node.create", "id": "gear_d", "mesh": "m_g1", "translation": [9, 9, 0]},
    {"op": "gears.turn", "id": "gear_a", "rpm": 20, "to": 4},
    {"op": "motion.formula", "id": ["gear_d"], "see": {"w": "gear_b"}, "turn": "vec3(0, w_turn.z, 0)", "at": "start+t", "to": 3},
    {"op": "mesh.ocean", "id": "m_oc", "wind": 9, "foam": 2, "to": 4, "repeat": True, "detail": 32, "reach": 60, "floats": ["cork"], "shore": ["sheet"], "wake": 1.5},
    {"op": "mesh.particles", "id": "m_zr", "kind": "rain", "source": {"at": [0, 3, 0], "size": [2, 0, 2]}, "rate": 300, "splash": 3, "to": 3},
    {"op": "mesh.particles", "id": "m_z", "kind": "sparks", "source": {"at": [0, 3, 0]}, "to": 3},
    {"op": "mesh.particles", "id": "m_zz", "kind": "confetti", "source": {"node": "sheet"}, "burst": 20, "mesh": "m_b", "to": 3},
    {"op": "volume.create", "id": "vc", "at": [0, 3, 0], "size": [1, 1, 1], "density": "noise(p * 3)", "detail": 16},
    {"op": "volume.smoke", "id": "vs", "sources": [{"at": [0, 0, -4], "radius": 0.2, "fire": 1}], "to": 3, "detail": 16, "lead_in": 0.1},
    {"op": "material.nodes", "id": "mn", "mesh": "m_c", "size": 64, "let": {"a": "noise(p * 3)"}, "base_color": "mix(#102030, #ffeedd, a)", "height": "a * 0.01"},
    {"op": "mesh.modify", "id": "m_cut", "source": "m_b", "steps": [{"kind": "cut", "keep": [1, 2, 0], "at": 0.1}, {"kind": "delete", "faces": "cut"}, {"kind": "fill"}, {"kind": "cut", "keep": "both", "at": [0, 0.1, 0]}, {"kind": "pull", "at": [0.5, 0, 0], "by": [0.1, 0, 0], "scale": 1.2, "reach": 2}, {"kind": "follow", "axis": "x", "path": [[0, 0, 0], [1, 1, 0], [2, 0, 1]]}]},
    {"op": "mesh.modify", "id": "m_brush", "source": "m_b", "steps": [{"kind": "brush", "brush": "crease", "points": [[0.2, 0.5, 0.5], [0.5, 0.1, 0.5]], "size": 0.2, "height": 0.05, "mirror": "x", "around": 2, "around_axis": "y", "taper": False, "fine": 0.08}, {"kind": "brush", "brush": "flatten", "points": [[[0, 0.5, 0]], [[0.5, 0, 0], [0.5, 0.2, 0.1]]], "strength": 0.8}, {"kind": "brush", "brush": "wrinkles", "grain": 0.2, "height": 0.02, "faces": "all", "seed": 3}]},
    {"op": "mesh.modify", "id": "m_tag", "source": "m_b", "steps": [{"kind": "cut", "keep": "both", "at": 0.1}, {"kind": "tag", "faces": {"where": "p.y - 0.1"}, "name": "cap"}, {"kind": "shade", "smooth_deg": 20}]},
    {"op": "mesh.modify", "id": "m_mod", "source": "m_b", "steps": [{"kind": "twist", "axis": "y", "deg": 40}, {"kind": "shell", "thickness": 0.05}, {"kind": "decimate", "ratio": 0.5}]},
    {"op": "node.create", "id": "whole", "mesh": "m_b"}, {"op": "node.create", "id": "whole_top", "mesh": "m_c", "parent": "whole", "translation": [0, 1, 0]},
    {"op": "node.deform", "node": "whole", "steps": [{"kind": "twist", "axis": "y", "deg": 20}, {"kind": "move", "by": "vec3(k, 0, 0)", "let": {"k": "p.y * 0.1"}}]},
    {"op": "part.create", "id": "part", "color": [0.5, 0.5, 0.5], "steps": [
        {"add": "box", "to": [0.06, 0.01, 0.04]},
        {"chamfer": 0.0005, "edges": {"parallel": "y"}},
        {"cut": "hole", "screw": "M4", "head": "countersink", "from": [0.01, 0.01, 0.02], "to": [0.01, 0, 0.02]},
        {"add": "thread", "screw": "M8", "from": [0.03, 0.009, 0.02], "to": [0.03, 0.02, 0.02]}]},
    {"op": "lightning.create", "id": "zap", "from": [0, 9, 0], "to": [1, 0, 0], "strikes": [3, 20], "forks": 4, "jag": 0.6},
    {"op": "mesh.modify", "id": "m_bri", "source": "m_b", "steps": [{"kind": "bridge", "between": ["top", {"where": "n.y < -0.9"}], "path": [[2, 1, 0]]}, {"kind": "bridge", "between": [{"at": [0.5, 0.2, 0], "radius": 0.1}, {"at": [0.5, -0.2, 0], "radius": 0.1}], "soft": 0.02, "middle": 0.8, "bow": 1.5}]},
    {"op": "mesh.modify", "id": "m_lat", "source": "m_b", "steps": [{"kind": "lattice", "grid": [3, 2, 4], "moves": [{"at": [1, None, 3], "by": [0, 0.3, 0]}, {"at": [None, 1, None], "scale": [0.5, 1, 1.5]}]}]},
    {"op": "mesh.modify", "id": "m_quads", "source": "m_b", "steps": [{"kind": "quads", "faces": 120, "crease_deg": 30, "symmetric": "x"}, {"kind": "smooth"}]},
    {"op": "mesh.unwrap", "id": "m_v", "source": "m_b"},
    {"op": "mesh.unwrap", "id": "m_i", "source": "m_b", "islands": True, "seams": {"parallel": "y"}, "angle_deg": 50, "stretch": 1.2},
    {"op": "mesh.box", "id": "spare"},
    {"op": "material.create", "id": "mm", "coat": 0.5, "sheen": [1, 0.5, 0.2], "subsurface": 0.05},
    {"op": "material.create", "id": "mg", "transmission": 1, "ior": 1.33, "roughness": 0, "attenuation_color": [0.9, 0.5, 0.1], "attenuation_distance": 0.2},
    {"op": "material.create", "id": "mf", "base_color": [0.2, 0.4, 0.9, 1], "opacity": 0.4},
    {"op": "value.animate", "id": "mm", "keys": {"base_color": [[0, [1, 0, 0]], [9, [0, 0, 1]]], "emissive": [[0, 0], [9, [4, 2, 1]]], "opacity": [[0, 1], [9, 0.3]], "transmission": [[4, 0], [9, 1]]}, "flicker": None},
    {"op": "texture.create", "id": "reel", "data_base64": GIF, "from": 2},
    {"op": "material.create", "id": "mt", "base_color_texture": "reel", "texture_scale": [3, -2], "texture_offset": [0.2, 0], "texture_turn_deg": 30},
    {"op": "value.animate", "id": "mt", "keys": {"texture_offset": [[0, [0, 0]], [9, [4, 0]]], "texture_turn_deg": [[0, 0], [9, 90]]}},
    {"op": "value.animate", "id": "l_sun", "keys": {"elevation_deg": [[0, 12], [10, 190]]}, "interpolation": "smooth"},
    {"op": "value.animate", "id": "l_v", "flicker": {"to": 20, "amount": 0.5}},
    {"op": "node.create", "id": "many", "mesh": "m_tag", "material": "mm", "materials": {"cap": "mg", "bottom": "mf"}, "translation": [2, 0, -2]},
    {"op": "node.update", "id": "many", "materials": {"cap": "mf", "bottom": None}},
    {"op": "material.nodes", "id": "ms", "size": 64, "alpha": "atan2(uv.x, uv.y)", "alpha_blend": True},
    {"op": "physics.simulate", "nodes": ["n_1", {"node": "n_3", "velocity": [1, 0, 0]}], "to": 5, "joints": [{"kind": "hinge", "a": "n_1", "at": [1, 1, 0], "motor": {"speed": 90, "force": 5, "to": 3}}]},
    {"op": "physics.simulate", "nodes": ["n_1", "n_3"], "to": 5, "joints": [{"kind": "slide", "a": "n_1", "b": "n_3", "at": [1, 1, 0], "limits": [-0.1, 0.1], "spring": {"hertz": 2, "damping": 0.3}, "breaks": 50}, {"kind": "rope", "a": "n_3", "at": [3, 0, 0], "to": [3, 3, 0], "length": 4}, {"kind": "ball", "a": "n_3", "at": [3, 0, 0], "swing_deg": 30}, {"kind": "spring", "a": "n_1", "b": "n_3", "at": [1, 0, 0], "to": [3, 0, 0]}]},
    {"op": "physics.simulate", "nodes": [{"node": "pudding", "soft": "jelly", "detail": 4}], "to": 4},
    {"op": "node.create", "id": "pot", "mesh": "m_c", "translation": [3, 2, 0]},
    {"op": "node.break", "id": "pot", "pieces": 6, "around": [3, 2, 0], "grain": "y", "inside": "mm"},
    {"op": "physics.simulate", "nodes": [{"node": "pot", "strength": 1}], "to": 5, "bursts": [{"at": [3, 1, 0], "frame": 2}]},
    {"op": "mesh.shapes", "id": "m_k", "source": "m_s", "shapes": {"up": [{"at": [0, 0.5, 0], "radius": 0.4, "move": [0, 0.2, 0]}], "wide": [{"at": [0, 0, 0], "radius": 2, "scale": [1.5, 1, 1]}]}},
    {"op": "node.create", "id": "face", "mesh": "m_k", "translation": [0, 0, 4]},
    {"op": "shape.set", "node": "face", "weights": {"up": 0.5}, "keys": {"wide": [[0, 0], [10, 1]]}},
    {"op": "node.create", "id": "hip", "translation": [0, 3, 3]},
    {"op": "node.create", "id": "knee", "parent": "hip", "translation": [0, -1, 0]},
    {"op": "node.create", "id": "foot", "parent": "knee", "translation": [0, -1, 0]},
    {"op": "constraint.reach", "id": "leg", "node": "foot", "target": "n_0", "bend": [0, 0, 1]},
    {"op": "node.create", "id": "w_hips", "translation": [6, 1, 3]},
    *({"op": "node.create", "id": f"w_{j}_{s}", "parent": p + e, "translation": t} for s, x in (("l", 0.1), ("r", -0.1)) for j, p, e, t in (("hip", "w_hips", "", [x, 0, 0]), ("knee", "w_hip_", s, [0, -0.45, 0]), ("foot", "w_knee_", s, [0, -0.45, 0]))),
    {"op": "character.move", "character": "w_hips", "steps": [{"kind": "walk", "to": [6, 0, 4]}, {"kind": "stand", "look": "n_0"}, {"kind": "walk", "to": "pair"}]},
    {"op": "character.create", "id": "eve", "at": [9, 0, 0], "facing_deg": 30, "sex": "female", "age": 40, "height": 1.7, "weight": 0.2, "muscle": 0.1, "features": "mixed", "skin": 0.4, "hair": "short", "hair_color": [0.1, 0.05, 0.02], "beard": "none", "top": "shirt", "bottom": "skirt", "shoes": "boots", "face": {"smile": 0.5}, "seed": 3},
    {"op": "animal.create", "id": "rex", "kind": "dog", "at": [12, 0, 0], "facing_deg": 40, "height": 0.5, "weight": 0.3, "color": [0.4, 0.2, 0.1], "second_color": [1, 1, 1], "patches": 0.3, "stripes": 0.5, "eye_color": [0.1, 0.2, 0.1], "fur": 0.2, "horns": False, "seed": 4},
    {"op": "creature.create", "id": "smok", "kind": "dragon", "at": [24, 0, 0], "facing_deg": 30, "height": 1.5, "legs": 2, "arms": 2, "upright": 0.4, "leg_length": 1.2, "arm_length": 0.8, "body_length": 1.1, "bulk": 0.9, "rump": 1.2, "neck": 1.5, "neck_deg": 50, "tail": 1.2, "head": 0.9, "muzzle": 0.8, "brow": 0.5, "eyes": 3, "eye_size": 1.2, "pupil": "slit", "teeth": 0.5, "ears": 0.5, "horns": 2, "horn_length": 1.1, "spikes": 0.8, "claws": 0.5, "wings": 0.8, "wings_open": 0.5, "skin": "fur", "fur": 0.4, "color": [0.4, 0.1, 0.1], "belly_color": [0.6, 0.5, 0.3], "second_color": [0.1, 0, 0], "stripes": 0.3, "spots": 0.2, "eye_color": [0.8, 0.6, 0], "horn_color": [0.8, 0.8, 0.7], "wing_color": [0.5, 0.2, 0.1], "seed": 6, "limbs": [{"name": "feeler", "on": "head", "points": [[0.05, 0.1, 0, 0.03], [0.2, 0.4, 0, 0.02]], "mirror": True, "color": [0.1, 0.1, 0.1]}]},
    {"op": "character.move", "character": "smok", "steps": [{"kind": "walk", "seconds": 0.5}, {"kind": "fly", "to": [[24, 2, 4], [26, 0, 7]], "speed": 4, "look": [0, 0, 0]}, {"kind": "stand", "seconds": 0.5, "face": [0, 0, 0]}]},
    {"op": "city.create", "id": "town", "at": [0, 0, 200], "facing_deg": 20, "blocks": [1, 1], "block_size": [50, 40], "style": "town", "floors": 4, "parks": 0, "trees": True, "cars": 2, "parked": True, "people": 0, "lit": True, "drive_on": "left", "to": 20, "seed": 3},
    {"op": "creature.create", "id": "adler", "kind": "bird", "at": [27, 0, 0], "height": 0.8, "wing_kind": "feathers", "skin": "feathers", "fur": 0.8, "beak": 1.2, "tail_feathers": 1.1, "wings_open": 0.3, "head_color": [0.8, 0.8, 0.7], "beak_color": [0.7, 0.5, 0.1], "tail_color": [0.8, 0.8, 0.7], "leg_color": [0.7, 0.5, 0.1]},
    {"op": "creature.create", "id": "spin", "kind": "spider", "at": [30, 0, 0]},
    {"op": "character.move", "character": "smok", "from": 200, "steps": [{"kind": "perch", "seat": "pot", "seconds": 0.5, "look": [0, 0, 0]}, {"kind": "perch", "to": [24, 2, 4], "speed": 3}, {"kind": "walk", "seconds": 0.3}]},
    {"op": "character.move", "character": "spin", "steps": [{"kind": "run", "to": [30, 0, 1]}]},
    {"op": "creature.create", "id": "viper", "kind": "serpent", "at": [34, 0, 0]},
    {"op": "character.move", "character": "viper", "steps": [{"kind": "walk", "to": [34, 0, 1], "speed": 0.5}]},
    {"op": "model.svg", "id": "badge", "svg": SVG, "without": ["background"], "width": 0.5, "depth": 0.05, "raise": 0.01, "bevel": 0.004, "at": [0, 3, 0], "facing_deg": 20},
    {"op": "drawing.create", "id": "note", "at": [0, 4, 0], "facing_deg": 10, "tilt_deg": 20, "pen": "chalk", "color": [0.9, 0.8, 0.7], "line_width": 0.01, "shake": 0.5, "from": 0, "to": 10, "redraw": 8, "redraw_to": 12, "strokes": [
        {"text": "Hi", "size": 0.1, "align": "left", "at": [0.1, 0.2], "width": 0.01}, {"points": [[0, 0], [0.2, 0.1], [0.3, 0]], "smooth": True, "closed": False, "arrow": True, "color": [1, 0, 0], "erase": 9},
        {"circle": [0, 0, 0.1], "fill": [0, 0, 1], "from": 2, "to": 8}, {"box": [0.2, 0.2, 0.1, 0.1], "hatch": [0, 1, 0]}, {"points": [[0, 0, 0], [0, 0.1, 0.2]]}]},
    {"op": "drawing.create", "id": "doodle", "svg": SVG, "width": 0.5, "glow": 2, "pen": "marker"},
    {"op": "node.decal", "id": "mark", "node": "n_0", "svg": SVG, "width": 0.4, "height": 0.3, "from": "top", "shift": [0.1, 0.1], "turn_deg": 20, "reach": 0.5},
    {"op": "node.decal", "id": "belt", "node": "eve", "texture": "mark_picture", "height": 0.1, "wrap": True, "at": [9, 1, 0], "frame": 3},
    {"op": "texture.create", "id": "drawn", "svg": SVG, "pixels": 64},
    {"op": "model.create", "id": "taxi", "kind": "car", "at": [15, 0, 0], "facing_deg": 20, "size": [1.8, 1.4, 4.2], "color": [0.8, 0.4, 0.02], "second_color": [0.5, 0.5, 0.5], "lit": True, "seed": 5},
    {"op": "model.create", "id": "home", "kind": "house", "at": [30, 0, 0], "floors": 2, "lit": True},
    {"op": "model.create", "id": "box", "kind": "chest", "at": [33, 0, 3], "size": [0.8, 0.5, 0.5]},
    {"op": "model.create", "id": "fire", "kind": "fireplace", "at": [35, 0, 3], "lit": True},
    {"op": "model.create", "id": "drapes", "kind": "curtains", "at": [38, 0, 3], "size": [2.0, 2.3, 0.14]},
    {"op": "model.create", "id": "taxi", "kind": "van", "lit": False, "replace": True},
    {"op": "house.create", "id": "villa", "at": [60, 0, 0], "facing_deg": 15, "rooms": [{"name": "hall", "from": [0, 0], "to": [4, 6], "floor": "tiles"}, {"name": "den", "corners": [[4, 0], [8, 0], [8, 6], [4, 6]], "wall_color": [0.5, 0.4, 0.3]}, {"name": "loft", "from": [0, 0], "to": [8, 6], "storey": 1}], "doors": [{"between": ["hall", "outside"], "side": "front", "kind": "double", "wide": 1.6, "open_deg": 30}, {"name": "gap", "between": ["hall", "den"], "at": [4, 3], "kind": "open"}], "windows": [{"room": "den", "side": "front", "count": 2, "wide": 1.2, "high": 1.3, "sill": 0.9}], "stairs": [{"path": [[1, 5], [1, 1]], "wide": 0.9}], "room_height": 2.5, "outside": "boards", "roof": "gable", "roof_deg": 40, "lamps": True, "seed": 3},
    {"op": "node.move", "id": "taxi", "path": [[15, 0, 0], [15, 0, 9]], "to": 9, "wheels": ["taxi_wheel_*"], "steers": ["taxi_wheel_f*"]},
    {"op": "character.move", "character": "rex", "steps": [{"kind": "trot", "to": [[12, 0, 1], [13, 0, 1]]}, {"kind": "jump", "to": [13, 0, 2]}, {"kind": "lie", "seconds": 0.5}, {"kind": "gallop", "seconds": 0.5}]},
    {"op": "node.bake", "id": "taxi_low", "node": "taxi", "triangles": 500, "size": 64, "keep": True, "frame": 3},
    {"op": "node.paint", "node": "taxi", "size": 64, "let": {"far": "length(p - vec3(15, 0, 0))"}, "layers": [{"kind": "wear", "amount": 0.4, "color": "#b0b0b0"}, {"kind": "mud", "scale": 0.1, "where": "far < 2"}, {"kind": "band", "from": [15, 0.5, 0], "to": [15, 0.7, 0], "soft": 0.2, "color": "mix(old, #ff0000, 0.5)", "roughness": 0.3}, {"kind": "stroke", "points": [[14, 1, 0], [15, 1.4, 0.5], [16, 1, 0]], "width": 0.1, "soft": 0.5, "toward": [0, -1, 0], "emissive": "vec3(1)", "height": 0.001}]},
    {"op": "mesh.modify", "id": "eve_worn_shoes", "node": "eve_shoes", "steps": [{"kind": "decimate", "ratio": 0.6}, {"kind": "brush", "brush": "dents", "grain": 0.1, "height": 0.002, "fine": 0.03}]},
    {"op": "node.paint", "node": "eve", "size": 64, "frame": 2, "only": ["eve_shoes", "eve_bot*"], "layers": [{"kind": "splatter", "seed": 4, "opacity": 0.9}, {"kind": "scratches"}, {"kind": "streaks", "only": "eve_shoes"}]},
    {"op": "node.bake", "id": "eve_low", "node": "eve", "triangles": 2000, "size": 64, "occlusion": False},
    {"op": "character.speak", "character": "eve", "text": "Hello there, 42 birds! क्या हाल है?", "from": 3, "seconds": 2, "strength": 0.8, "still": False, "seed": 3},
    {"op": "character.speak", "character": "rex", "text": "Woof, Dr. Smith.", "from": 1},
    {"op": "character.play", "character": "eve", "source": "w_hips", "from": 2, "clip": [0, 1], "speed": 1.5, "times": 2},
    {"op": "mesh.plane", "id": "cape_s", "size": [0.5, 0.5], "divisions": 6},
    {"op": "node.create", "id": "cape", "mesh": "cape_s", "parent": "eve_upper_chest", "translation": [0, -0.2, -0.3], "rotation_euler_deg": [90, 0, 0]},
    {"op": "mesh.drape", "id": "cape_m", "node": "cape", "pin_side": "+y", "over": ["eve"], "to": 6},
    {"op": "joints.swing", "nodes": ["n_1"], "wind": [3, 0, 1], "gravity": 0.5, "to": 40},
    {"op": "character.hold", "character": "eve", "node": "pot", "hand": "both", "from": 5, "carry": "up"},
    {"op": "character.ride", "character": "eve", "on": "pot", "hands": "left", "from": 5, "to": 30},
    {"op": "character.ride", "character": "eve", "on": "pot", "seat": [0, 1, 0], "from": 80, "to": 90, "get_off": True,
     "grips": [[0.2, 1, 0.4], [-0.2, 1, 0.4]], "feet": [[0.2, 0.2, 0], [-0.2, 0.2, 0]], "lean_deg": 20},
    {"op": "character.hold", "character": "eve", "node": "pot", "from": 5, "bring": [{"at": "mouth", "from": 30, "to": 40, "tilt_deg": 45}]},
    {"op": "character.hold", "character": "eve", "node": "pot", "hand": "left", "from": 5, "carry": "ear"},
    {"op": "camera.look_at", "id": "cc", "eye": [3, 3, 5], "target": [0, 0, 0], "upright": True, "shift": [0.1, -0.2]},
    {"op": "camera.move", "camera": "cc", "keys": [{"frame": 0}, {"frame": 9, "eye": [1, 3, 5]}]},
    {"op": "camera.frame", "id": "cp", "view": "top", "cut": 0.5, "aspect": 2, "margin": 0.1, "ortho": True},
    {"op": "camera.look_at", "id": "co", "eye": [3, 3, 5], "target": [0, 0, 0], "ortho_height": 4, "near": 1},
    {"op": "camera.move", "camera": "co", "keys": [{"frame": 0}, {"frame": 9, "ortho_height": 1}]},
    {"op": "camera.move", "camera": "cc", "follow": {"node": "eve", "from": 1, "to": 20, "turn": True, "smooth": 0.2}},
    {"op": "camera.track", "id": "ct", "texture": "drawn", "rect": {"corners": [[0.3, 0.8], [0.7, 0.8], [0.6, 0.6], [0.4, 0.6]], "size": [2, 3], "upright": False}, "marks": {"mk": [0.5, 0.7]}},
    {"op": "camera.track", "id": "cu", "texture": "drawn", "vertical_fov_deg": 40, "horizon": [[0.1, 0.4], [0.9, 0.42]], "length": {"from": [0.3, 0.8], "to": [0.6, 0.9], "metres": 1}},
    {"op": "camera.track", "id": "cv", "texture": "drawn", "upright": [[[0.1, 0.2], [0.12, 0.9]], [[0.9, 0.2], [0.88, 0.9]]], "marks": {"ml": [0.5, 0.9]}},
    {"op": "camera.track", "id": "cw", "texture": "drawn", "frame": 0},
    {"op": "camera.track", "id": "cx", "texture": "drawn", "vertical_fov_deg": 40, "horizon": [[0.1, 0.3], [0.9, 0.3]], "marks": {"mk_on": [0.5, 0.9]}, "marks_on": "floor", "sun": {"id": "cl", "foot": [0.4, 0.8], "top": [0.4, 0.5], "tip": [0.6, 0.75]}},
    {"op": "light.spot", "id": "ll", "position": [0, 4, 0]},
    {"op": "light.area", "id": "la", "position": [2, 3, 1], "target": [0, 0, 0], "size": [1, 2], "roll_deg": 20},
    {"op": "animal.create", "id": "flop", "kind": "cat", "at": [14, 0.5, 0]},
    {"op": "physics.simulate", "nodes": ["flop"], "obstacles": ["n_3"], "to": 40, "result": "settle"},
    {"op": "physics.simulate", "nodes": [{"node": "eve", "release": 2, "firmness": 0.2, "velocity": [0, 1, 1]}, "n_1"], "obstacles": ["n_3"], "to": 6},
]  # fmt: skip


def without(ops, words):
    """The ops, less those that make or name one of these."""
    words = [json.dumps(w)[:-1] for w in words]
    return [o for o in ops if not any(w in json.dumps(o) for w in words)]


# People, animals and houses take seconds to write: most rounds go without them, so that there is
# time for more edits.
LIGHT = without(START, ["eve", "rex", "taxi", "home", "cape", "smok", "spin", "viper", "town"])
SOURCE = [
    {"op": "mesh.box", "id": "b"},
    {"op": "mesh.cylinder", "id": "c", "rings": 3, "segments": 6},
    {"op": "material.create", "id": "m", "emissive": [2, 3, 4], "transmission": 0.6, "ior": 1.4},
    {"op": "material.create", "id": "mc", "coat": 1, "coat_roughness": 0.1, "sheen": [1, 0.5, 0.2],
     "sheen_roughness": 0.4, "subsurface": 0.05, "subsurface_color": [1, 0.4, 0.2]},
    {"op": "texture.create", "id": "reel", "data_base64": GIF},
    {"op": "material.create", "id": "mt", "base_color_texture": "reel", "texture_scale": [3, 2], "texture_turn_deg": 90},
    {"op": "value.animate", "id": "mt", "keys": {"texture_offset": [[0, [0, 0]], [9, [4, 0]]], "texture_scale": [[0, 1], [9, 2]]}},
    {"op": "node.create", "id": "belt", "mesh": "b", "material": "mt", "translation": [3, 0, 0]},
    {"op": "node.create", "id": "n", "mesh": "b", "material": "m"},
    {"op": "node.create", "id": "j0"},
    {"op": "node.create", "id": "j1", "parent": "j0", "translation": [0, 0.5, 0]},
    {"op": "node.create", "id": "s", "mesh": "c"},
    {"op": "skin.create", "id": "sk", "node": "s", "joints": ["j0", "j1"]},
    {"op": "track.set", "node": "j1", "path": "rotation_euler_deg", "keys": [[0, [0, 0, 0]], [20, [90, 0, 0]]]},
    {"op": "track.set", "node": "n", "path": "translation", "keys": [[0, [0, 0, 0]], [20, [1, 0, 0]]]},
    {"op": "mesh.shapes", "id": "f", "source": "b", "shapes": {"up": [{"at": [0.5, 0.5, 0.5], "radius": 0.4, "move": [0, 0.2, 0]}], "all": [{"at": [0, 0, 0], "radius": 9, "scale": [2, 1, 1]}]}},
    {"op": "node.create", "id": "face", "mesh": "f"},
    {"op": "shape.set", "node": "face", "weights": {"up": 0.5}, "keys": {"all": [[0, 0], [10, 1]]}},
    {"op": "camera.look_at", "id": "eye", "eye": [2, 1, 3], "target": [0, 0, 0]},
    {"op": "camera.look_at", "id": "plan", "eye": [0, 5, 0], "target": [0, 0, 0], "up": [0, 0, -1], "ortho_height": 4},
    {"op": "light.spot", "id": "spot", "position": [0, 3, 0], "direction": [0, -1, 0], "lumens": 900},
    {"op": "light.area", "id": "panel", "position": [1, 3, 0], "direction": [0, -1, 0], "size": [1, 2], "lumens": 900},
    {"op": "light.point", "id": "own", "position": [0, 2, 1], "only": ["n", "s"], "except": "j1"},
    {"op": "node.update", "id": "s", "hide_from": ["camera", "shadows"]},
    {"op": "material.create", "id": "film", "transmission": 1, "iridescence": 1, "film_nm": [200, 500], "dispersion": 1},
]  # fmt: skip
OBJ = b"o a\nv 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nvt 0 0\nf 1/1 3/1 2/1\nf 1 2 4\nf -4 -1 -2\nf 2 3 4\n"
STL = bytes(80) + struct.pack("<I", 2) + (struct.pack("<12f", 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0) + b"\0\0") * 2
INSPECT = [{"kind": "inspect"}, {"kind": "inspect", "frame": 7}, {"kind": "inspect", "heights": {"on": "n_0", "at": [[0, 0], [0.2, 0.1], [90, 0]]}}]
GLB = {"kind": "export", "format": "glb", "inline": True}


class Dead(Exception):
    """The server crashed or did not answer."""


class Server:
    def __init__(self, exe, patience=None):
        self.exe, self.err = exe, tempfile.TemporaryFile()
        self.limit = patience or (60 if "/debug/" in str(exe) else 15)  # a city takes 16 s unoptimised
        self.assets = tempfile.TemporaryDirectory()
        self.start()

    def start(self):
        self.p = subprocess.Popen(
            ["bash", "-c", 'ulimit -v 6000000; exec "$0" serve --no-gpu --assets "$1"', self.exe, self.assets.name],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.err, bufsize=0,
        )  # fmt: skip

    def ask(self, request, limit=None):
        limit = max(limit or 0, self.limit)
        self.p.stdin.write(json.dumps(request).encode() + b"\n")
        reply, end = bytearray(), time.time() + limit
        while not reply.endswith(b"\n"):
            ready = select.select([self.p.stdout], [], [], max(0, end - time.time()))[0]
            chunk = os.read(self.p.stdout.fileno(), 1 << 20) if ready else b""
            if not chunk:
                self.p.kill()
                self.p.wait()
                self.err.seek(0)
                said = self.err.read().decode(errors="replace")[-300:]
                self.err.truncate(0)
                self.start()
                raise Dead(f"crash: {said}" if ready else f"no reply in {limit} s")
            reply += chunk
        return json.loads(reply)

    def apply(self, scene, ops, outputs=(), limit=None):
        return self.ask({"version": 1, "scene": scene, "ops": ops, "outputs": list(outputs)}, limit)

    def stop(self):
        self.p.stdin.close()
        self.p.wait()


class Gen:
    """Random ops from the schema, mostly naming things that exist."""

    def __init__(self, rng, extreme, start):
        self.r, self.extreme = rng, extreme
        self.ids = {}
        for op in start:
            if "id" in op:
                self.ids.setdefault(op["op"].split(".")[0], []).append(op["id"])

    def op(self):
        schema = self.r.choice(OPS)
        name = schema["properties"]["op"]["const"]
        op = self.value(schema, "", name)
        if name == "mesh.liquid":  # the default grid is slow in a debug build
            op.setdefault("detail", 16)
            op.setdefault("to", 4)
        if name == "physics.simulate" and any(isinstance(n, dict) and "soft" in n for n in op["nodes"]):
            op["to"] = self.r.randint(-1, 6)
            op.pop("from", None)
            for n in op["nodes"]:
                if isinstance(n, dict) and "soft" in n and self.r.random() < 0.9:
                    n["detail"] = self.r.randint(4, 6)
        if name in ("volume.smoke", "volume.create"):
            op["detail"] = 16
            if name == "volume.smoke":
                op["to"] = 3
                op.setdefault("lead_in", 0.1)
        if name == "mesh.terrain":
            op.setdefault("detail", 32)
        if name == "material.nodes":
            op["size"] = 64
        if name == "node.break":
            op["pieces"] = self.r.randint(1, 12)
        if name == "mesh.modify":
            for step in op["steps"]:
                if step.get("kind") == "remesh" and self.r.random() < 0.9:  # slow in a debug build
                    step["detail"] = self.r.randint(8, 24)
        if name == "mesh.formula":
            op.setdefault("detail", 16)
            op["steps"] = [self.r.randint(1, 20), self.r.randint(1, 12)] if self.r.random() < 0.9 else op.get("steps")
        if name in ("motion.formula", "gears.turn") and self.r.random() < 0.9:
            op["from"], op["to"] = 0, self.r.randint(1, 20)
        if name == "mesh.subdivide" and op.get("levels") in (4, 5):  # millions of triangles
            op["levels"] = 3
        if name == "mesh.particles":
            op.setdefault("to", 4)
        if name == "character.move" and self.r.random() < 0.8:
            op["character"] = "w_hips"
        if name == "camera.move" and self.r.random() < 0.9:
            (op.get("keys") or []).sort(key=lambda k: k["frame"])
        if name == "track.set":
            width = 4 if op["path"] in ("rotation", "rotation_axis_angle_deg") else 3
            frames = sorted({self.r.randint(-5, 80) for _ in op["keys"]})
            if self.r.random() < self.extreme:
                frames[-1] = self.r.choice(INTEGERS)
            op["keys"] = [[f, [self.number() for _ in range(width)]] for f in frames]
        if name == "shape.set" and self.r.random() < 0.9:
            for keys in (op.get("keys") or {}).values():
                keys.sort(key=lambda k: k[0])
        return op

    def note(self, ops):
        for op in ops:
            kind, verb = op["op"].split(".")
            ids = self.ids.setdefault(kind, [])
            if verb == "delete" and op.get("id") in ids:
                ids.remove(op["id"])
            elif verb != "delete" and "id" in op and op["id"] not in ids:
                ids.append(op["id"])

    def number(self):
        if self.r.random() < self.extreme:
            return self.r.choice(NUMBERS)
        return round(self.r.choice([self.r.uniform(-3, 3), self.r.uniform(0.05, 2), self.r.randint(1, 5)]), 3)

    def formula(self, depth=0):
        r = self.r
        if depth > 3 or r.random() < 0.3:
            return r.choice(["p", "n", "uv", "t", "start", "up", "up_turn.y", "i", "p.x", "n.y", "along", "strand", "up", "wide", "#a06030", "1", str(self.number())])
        a, b = self.formula(depth + 1), self.formula(depth + 1)
        return r.choice([f"({a} {r.choice('+-*/%^<>')} {b})", f"noise({a}, 3)", f"mix({a}, {b}, 0.3)", f"edge({a})", f"cavity(0.1)", f"bricks({a}, 3)",
                         f"cells({a}).x", f"length({a})", f"smoothstep(0, 1, {a})", f"blackbody({a})", f"({a} > 0 ? {b} : 1)", f"sqrt({a})", f"-{a}", f"vec3({a}, 1, 2)", f"{a} {b}"])

    def text(self, field, name):
        kind, verb = name.split(".")
        pick = lambda k: self.r.choice(self.ids.get(k) or ["none"])  # noqa: E731
        if name in ("material.nodes", "mesh.hair", "volume.create") and field not in ("id", "mesh", "source"):
            return self.formula()
        if name == "mesh.formula" and field not in ("id", "source"):
            return self.formula()
        if name == "node.pattern" and field in ("at", "turn", "scale"):
            return self.formula()
        if name == "mesh.modify" and field in ("by", "where"):
            return self.formula()
        if name == "mesh.modify" and field == "onto":
            return pick("mesh")
        if name == "mesh.modify" and field == "faces":
            return self.r.choice(TAGS)
        if name == "motion.formula":
            if field in ("up", "wide", "in", "out"):  # `see` names nodes, the others are formulas
                return self.r.choice([pick("node"), self.formula()])
            if field not in ("id", "forward"):
                return self.formula()
        if name in ("motion.formula", "gears.turn") and field == "id":
            return pick(self.r.choice(["node", "node", "node", "material", "light"]))
        if name == "gears.turn":
            return self.formula()
        if name == "mesh.particles" and field == "color":
            return self.formula()
        if field == "source":
            return pick("mesh")
        if field in ("mesh", "material", "skin", "camera", "light"):
            return pick(field)
        if field in ("node", "nodes", "target", "parent", "joints", "on", "a", "b", "over", "obstacles"):
            return pick("node")
        if field in ("tag", "between", "edges"):
            return self.r.choice(TAGS)
        if field == "id":
            if verb in ("update", "delete", "make_unique", "pattern", "scatter", "break"):
                return pick(kind)
            if kind in ("light", "camera", "constraint") and self.r.random() < 0.5:
                return pick(kind)
        if self.r.random() < 0.02:
            return self.r.choice(["", "a\n", "x" * 200, "../x"])
        return f"{kind}{self.r.randint(0, 99)}"

    def value(self, s, field, name, depth=0):
        if "$ref" in s:
            return self.value(DEFS[s["$ref"].split("/")[-1]], field, name, depth + 1)
        for k in ("oneOf", "anyOf"):
            if k in s:
                return self.value(self.r.choice(s[k][:1] if depth > 6 else s[k]), field, name, depth + 1)
        if "const" in s:
            return s["const"]
        if "enum" in s:
            return self.r.choice(s["enum"])
        t = s.get("type")
        if isinstance(t, list):
            t = "null" if self.r.random() < 0.05 else next(x for x in t if x != "null")
        if t == "object":
            if isinstance(s.get("additionalProperties"), dict):
                faces = field == "materials"
                names = self.r.sample(TAGS if faces else ["up", "wide", "in", "out"], self.r.randint(1, 2))
                return {k: self.value(s["additionalProperties"], "material" if faces else k, name, depth + 1) for k in names}
            need = s.get("required", [])
            return {
                k: self.value(v, k, name, depth + 1)
                for k, v in s.get("properties", {}).items()
                if k in need or (depth < 14 and self.r.random() < 0.35)
            }
        if t == "array":
            if "prefixItems" in s:
                return [self.value(x, field, name, depth + 1) for x in s["prefixItems"]]
            low = s.get("minItems", 0 if depth > 14 else 1)
            if depth > 14 and low == 0:
                return []
            n = self.r.randint(low, min(s.get("maxItems", 4), max(4, low)))
            return [self.value(s["items"], field, name, depth + 1) for _ in range(n)]
        if t == "number":
            return self.number()
        if t == "integer":
            if self.r.random() >= self.extreme:
                return self.r.randint(1, 16)
            v = self.r.choice(INTEGERS)
            return min(abs(v), 2**32 - 1) if s.get("format") == "uint32" else v
        if t == "boolean":
            return self.r.random() < 0.5
        return None if t == "null" else self.text(field, name)


FOUND = {}


def finding(kind, detail, request):
    key = f"{kind}: {detail[:140]}"
    if key not in FOUND:
        full = os.path.join(tempfile.gettempdir(), f"fuzz_found_{os.getpid()}_{len(FOUND)}.json")
        with open(full, "w") as f:
            json.dump(request, f)
        print(f"FOUND {key}\n  whole: {full}\n  {json.dumps(request)[:1500]}", flush=True)
    FOUND[key] = FOUND.get(key, 0) + 1


def nulls(v, at=""):
    if isinstance(v, dict):
        for k, x in v.items():
            yield from nulls(x, f"{at}/{k}")
    elif isinstance(v, list):
        for x in v:
            yield from nulls(x, f"{at}/-")
    elif v is None:
        yield at


def check_outputs(server, reply, request, scene):
    """Inspect holds no nulls, and the exported GLB (last output) imports again."""
    for out in reply["outputs"]:
        # No height is a right answer: nothing is there.
        for at in nulls({k: v for k, v in out.get("inspect", {}).items() if k != "heights"}):
            finding("null", at, request)
    glb = reply["outputs"][-1]
    if glb["ok"]:
        data = glb["artifacts"][0]["data_base64"]
        back = server.apply(f"{scene}-back", [{"op": "scene.import", "data_base64": data}], limit=60)  # over 100 MB, 18 s in a debug build
        # Constraints and patterns may add up to a place beyond the import limit.
        if not back["ok"] and "beyond 1e12" not in back["error"]["message"]:
            finding("reimport", back["error"]["message"], request)
        server.ask({"control": "close", "scene": f"{scene}-back"})


def fuzz_ops(server, rng, end):
    n = 0
    while time.time() < end:
        with_all = rng.random() < 0.2
        ops = START if with_all else LIGHT
        scene, gen, log = f"ops{n}", Gen(rng, rng.choice([0, 0.05, 0.15]), ops), []
        began = time.time()
        start = server.apply(scene, ops, limit=90)  # one of each: 10 s in a debug build
        end += time.time() - began  # or a slow machine would set up scenes and try nothing
        if not start["ok"]:  # else everything below would be tried on an empty scene
            raise SystemExit(f"the start scene is refused: {json.dumps(start['error'])}")
        before = start["scene_hash"]
        for _ in range(8 if with_all else 40):
            if time.time() > end:
                break
            n += 1
            ops = [gen.op() for _ in range(rng.choice([1, 1, 2, 3]))]
            request = {"earlier": log[-6:], "ops": ops}
            try:
                r = server.apply(scene, ops)
                if not r["ok"]:
                    if r["scene_hash"] != before:
                        finding("a refused request changed the scene", "", request)
                    if not r["error"].get("path") or r["error"]["code"] == "INTERNAL":
                        finding("error", json.dumps(r["error"]), request)
                    continue
                gen.note(ops)
                log.append(ops)
                after = r["scene_hash"]
                checks = {"kind": "check", "floor": rng.choice([True, False, 0.5])}
                check_outputs(server, server.apply(scene, [], [*INSPECT, checks, GLB]), request, scene)
                if rng.random() < 0.3:  # one part alone, its motion cut in two
                    part = {**GLB, "nodes": [gen.text("node", "node.update")]}
                    if rng.random() < 0.4:  # made ready for a game engine
                        part["game"] = rng.choice(["unity", "unreal", "godot", {"lods": [0.5, 0.1]},
                            {"engine": "unreal", "lods": [0.3]}, {"collision": rng.choice(["hull", "box", "mesh", "none"])}])
                    elif rng.random() < 0.15:  # its light kept in pictures
                        part["baked_light"] = rng.choice([True, {"size": 256, "samples": 4}, {"maps": 1, "samples": 4, "size": 512},
                            {"size": 256, "samples": 4, "frame": rng.randint(-3, 60), "preset": rng.choice(["sky", "studio", "none"])}])
                    if rng.random() < 0.5:
                        part["clips"] = {"a": [0, 12.5], "b": {"from": rng.randint(1, 60), "to": 61}}
                    r = server.apply(scene, [], [part])
                    if (r["outputs"][0].get("error") or {}).get("code") == "INTERNAL":
                        finding("part", json.dumps(r["outputs"][0]["error"]), {**request, "output": part})
                    check_outputs(server, r, request, scene)
                u = server.apply(scene, [{"op": "history.undo"}])
                if u["scene_hash"] != before:
                    finding("undo", "a different hash", request)
                # Render settings have no ID to report.
                named = any(o["op"] != "render.settings" for o in ops)
                if named and after != before and not (u["created"] or u["updated"] or u["deleted"]):
                    finding("undo", f"no change reported for {ops[-1]['op']}", request)
                if server.apply(scene, [{"op": "history.redo"}])["scene_hash"] != after:
                    finding("redo", "a different hash", request)
                before = after
            except Dead as e:
                finding("dead", str(e), request)
                break
        else:
            server.ask({"control": "close", "scene": scene})
    return n


def pack(doc, bin_chunk):
    text = json.dumps(doc).encode()
    text += b" " * (-len(text) % 4)
    bin_chunk += bytes(-len(bin_chunk) % 4)
    return (
        struct.pack("<4sII", b"glTF", 2, 28 + len(text) + len(bin_chunk))
        + struct.pack("<I4s", len(text), b"JSON") + text
        + struct.pack("<I4s", len(bin_chunk), b"BIN\0") + bin_chunk
    )  # fmt: skip


def slots(v):
    """Every (container, key) in a JSON document."""
    if isinstance(v, (dict, list)):
        for k in list(v) if isinstance(v, dict) else range(len(v)):
            yield v, k
            yield from slots(v[k])


def damage_json(rng, doc):
    doc = copy.deepcopy(doc)
    for _ in range(rng.randint(1, 3)):
        holder, key = rng.choice(list(slots(doc)))
        holder[key] = rng.choice(JUNK)
    return doc


def damage_bytes(rng, data):
    data = bytearray(data)
    for _ in range(rng.randint(1, 4)):
        i = rng.randrange(len(data))
        kind = rng.random()
        if kind < 0.6:
            data[i] = rng.choice([0, 127, 255, rng.randrange(256)])
        elif kind < 0.8:
            data[i:i] = rng.choice([b"1e308", b"-9223372036854775808", b"nan", b"/", b"\xff" * 4])
        else:
            del data[i : i + rng.randint(1, 8)]
        data = data or bytearray(b"\0")
    return bytes(data)


def damage_text(rng, text):
    """Numbers, words and lines of a text file out of place."""
    lines = text.split("\n")
    for _ in range(rng.randint(1, 4)):
        i = rng.randrange(len(lines))
        how = rng.random()
        if how < 0.5:
            odd = ["-1", "0", "1e39", "nan", "inf", "-7", "99999999999", "0.5", "[]", "()", "None"]
            hits = list(re.finditer(r"-?\d+(\.\d+)?|true|false", lines[i]))
            if hits:
                m = rng.choice(hits)
                lines[i] = lines[i][: m.start()] + rng.choice(odd) + lines[i][m.end() :]
        elif how < 0.7:
            del lines[i]
        elif how < 0.85:
            lines.insert(i, rng.choice(lines))
        else:
            words = lines[i].split(" ")
            words[rng.randrange(len(words))] = rng.choice(rng.choice(lines).split(" "))
            lines[i] = " ".join(words)
        if not lines:
            break
    return "\n".join(lines)


def fuzz_files(server, rng, end):
    made = server.apply("source", SOURCE, [GLB])
    glb = base64.b64decode(made["outputs"][0]["artifacts"][0]["data_base64"])
    size = struct.unpack("<I", glb[12:16])[0]
    doc, bin_chunk = json.loads(glb[20 : 20 + size]), glb[28 + size :]
    # The other formats, from the same scene. Text is damaged as text too.
    others, single = {}, {}
    for fmt in ("stl", "3mf", "obj", "ply"):
        out = {"kind": "export", "format": fmt, "frame": 10, "size_mm": 100, "inline": True}
        r = server.apply("source", [], [out, {**out, "solid": True, "detail": 40}])
        for o in r["outputs"]:
            if not o["ok"]:
                finding("export", json.dumps(o["error"]), SOURCE)
        if fmt in ("3mf", "ply"):
            single[fmt] = base64.b64decode(r["outputs"][0]["artifacts"][0]["data_base64"])
    for fmt in ("step", "drawing", "dxf", "stl"):
        out = {"kind": "export", "format": fmt, "frame": 10, "inline": True}
        r = server.apply("source", [], [{**out, "printer": {"turn": True}} if fmt == "stl" else out])
        for o in r["outputs"]:
            if not o["ok"]:
                finding("export", json.dumps(o["error"]), SOURCE)
    # What is inside the package, damaged as text.
    inside = {n: zipfile.ZipFile(io.BytesIO(single["3mf"])).read(n) for n in ("_rels/.rels", "3D/3dmodel.model")}

    def packed(files):
        out = io.BytesIO()
        with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
            for name, data in files.items():
                z.writestr(name, data)
        return out.getvalue()

    page = server.apply("source", [], [{"kind": "export", "format": "html", "inline": True, "page": {"title": "</title>\u0000 & <b>", "spin": True}}])
    if not page["outputs"][0]["ok"]:
        finding("export", json.dumps(page["outputs"][0]["error"]), SOURCE)
    for fmt in ("fbx", "usda", "usdz", "blend"):
        r = server.apply("source", [], [{"kind": "export", "format": fmt, "inline": True}])
        out = r["outputs"][0]
        if not out["ok"]:
            finding("export", json.dumps(out["error"]), SOURCE)
            continue
        others[fmt] = base64.b64decode(out["artifacts"][0]["data_base64"])
    if "usdz" in others:
        package = zipfile.ZipFile(io.BytesIO(others["usdz"]))
        others["usdc"] = package.read(package.namelist()[0])
    others["blend2"] = others.pop("blend", b"")
    others["blend"] = gzip.decompress((ROOT / "crates/import/tests/data/plain4.blend").read_bytes())
    text = others.get("usda", b"").decode()
    # A second of the recording is enough to break.
    lines = (ROOT / "examples/assets/dance.bvh").read_text().replace("Frames: 241", "Frames: 30").split("\n")
    others["bvh"] = "\n".join(lines[: lines.index("MOTION") + 33]).encode()
    out = [{"kind": "export", "format": "step", "nodes": ["part"], "inline": True}]
    part = {"op": "part.create", "id": "part", "steps": [{"add": "box", "size": [0.04, 0.01, 0.03], "round": 0.002}, {"cut": "hole", "screw": "M5", "from": [0, 0.005, 0], "to": [0, -0.005, 0]}]}
    r = server.apply("turned", [part], out)
    step = base64.b64decode(r["outputs"][0]["artifacts"][0]["data_base64"]).decode()
    steps = [step, (ROOT / "examples/assets/bearing.step").read_text()]
    plan = (ROOT / "examples/assets/motor_plate.dxf").read_text()
    n = 0
    while time.time() < end:
        n += 1
        kind = rng.choice(["dxf", "dxf", "dxf", "step", "step", "json", "json", "json", "bin", "glb", "obj", "stl", "text", "svg", "gif", "xml", *single, *others])
        if kind == "svg":
            op = {"op": "drawing.create", "id": "d", "svg": damage_text(rng, SVG), "pen": rng.choice(["pen", "chalk"])} if rng.random() < 0.3 else {"op": "model.svg", "id": "d", "svg": damage_text(rng, SVG), "raise": rng.choice([0, 0.01]), "bevel": rng.choice([None, 0.01])}
            try:
                r = server.apply("drawing", [{k: v for k, v in op.items() if v is not None}], [{"kind": "inspect"}])
                if not r["ok"] and (not r["error"].get("path") or r["error"]["code"] == "INTERNAL"):
                    finding("error", json.dumps(r["error"]), op)
                server.apply("drawing", [{"op": "history.undo"}])
            except Dead as e:
                finding("dead", str(e), op)
            continue
        if kind == "dxf":
            # Most of the file is a head; what is drawn comes after.
            at = plan.index("ENTITIES") if rng.random() < 0.6 else 0
            bad = plan[:at] + damage_text(rng, plan[at:])
            Path(server.assets.name, "d.dxf").write_bytes(bad.encode("utf-8", "replace"))
            step = {"add": "drawing", "file": "d.dxf", "height": 0.01, "layers": rng.choice([None, None, ["PLATE"], ["COVER"]])}
            op = {"op": "part.create", "id": "d", "steps": [{k: v for k, v in step.items() if v}]}
            try:
                r = server.apply("flat", [op], [{"kind": "inspect"}])
                if r["ok"]:
                    server.apply("flat", [{"op": "history.undo"}])
                elif not r["error"].get("path") or r["error"]["code"] == "INTERNAL":
                    finding("error", json.dumps(r["error"]), bad)
            except Dead as e:
                finding("dead", str(e), bad)
            continue
        if kind == "gif":
            data = base64.b64encode(damage_bytes(rng, base64.b64decode(GIF))).decode()
            clip = {"op": "texture.create", "id": "g", "data_base64": data, "from": rng.choice([0, 3]), "once": rng.random() < 0.5}
            ops = [clip, {"op": "material.create", "id": "m", "base_color_texture": "g"}]
            ops += [{"op": "mesh.box", "id": "b"}, {"op": "node.create", "id": "n", "mesh": "b", "material": "m"}]
            try:
                r = server.apply(f"reel{n}", ops, [*INSPECT, GLB])
                if r["ok"]:
                    check_outputs(server, r, ops, f"reel{n}")
                elif not r["error"].get("path") or r["error"]["code"] == "INTERNAL":
                    finding("error", json.dumps(r["error"]), ops)
                server.ask({"control": "close", "scene": f"reel{n}"})
            except Dead as e:
                finding("dead", str(e), ops)
            continue
        data = {
            "step": lambda: damage_bytes(rng, steps[0].encode()) if rng.random() < 0.3 else damage_text(rng, steps[rng.random() < 0.3]).encode(),
            "text": lambda: damage_text(rng, text).encode(),
            **{k: (lambda v=v: damage_bytes(rng, v)) for k, v in others.items()},
            "bvh": lambda: damage_text(rng, others["bvh"].decode()).encode(),
            "json": lambda: pack(damage_json(rng, doc), bin_chunk),
            "bin": lambda: pack(doc, damage_bytes(rng, bin_chunk)),
            "glb": lambda: damage_bytes(rng, glb),
            "obj": lambda: damage_bytes(rng, OBJ),
            "stl": lambda: damage_bytes(rng, STL),
            "xml": lambda: packed({k: damage_text(rng, v.decode()) for k, v in inside.items()}),
            **{k: (lambda v=v: damage_bytes(rng, v)) for k, v in single.items()},
        }[kind]()
        data = base64.b64encode(data).decode()
        fmt = {"text": "usda", "xml": "3mf", "blend2": "blend"}.get(kind, kind if kind in ("step", "obj", "stl", *single, *others) else "glb")
        if fmt not in ("obj", "stl", *single) and rng.random() < 0.7:
            views = rng.random() < 0.5
            ops = [{"op": "scene.import", "format": fmt, "data_base64": data, "lights_and_cameras": views}]
            if fmt == "bvh" and views:
                ops = [
                    {"op": "character.create", "id": "p", "hair": "bald"},
                    {"op": "character.play", "character": "p", "data_base64": data, "times": 2},
                ]
        else:
            scale = rng.choice([1, 0.001, 1e12])
            ops = [
                {"op": "mesh.import", "id": "i", "format": fmt, "scale": scale, "data_base64": data},
                {"op": "node.create", "id": "n", "mesh": "i"},
            ]
            if kind in ("obj", "stl", *single) and rng.random() < 0.5:
                ops = [{"op": "scene.import", "format": fmt, "scale": scale, "data_base64": data}]
        scene = f"file{n}"
        try:
            r = server.apply(scene, ops, [*INSPECT, {"kind": "check"}, GLB])
            if r["ok"]:
                check_outputs(server, r, ops, scene)
            elif not r["error"].get("path"):
                finding("error", json.dumps(r["error"]), ops)
            server.ask({"control": "close", "scene": scene})
        except Dead as e:
            finding("dead", str(e), ops)
    return n


def fuzz_films(server, rng, end):
    """Good films in which now and then one value comes from the schema."""
    n, gen = 0, Gen(rng, 0.1, START[:20])
    ops = START[:20]
    server.apply("film", ops)

    def bent(good, kind):
        good = {k: v for k, v in good.items() if k in ("text", "color", "make", "tune") or rng.random() < 0.4}
        if rng.random() < 0.15:
            field, schema = rng.choice(list(DEFS[kind]["properties"].items()))
            good[field] = gen.value(schema, field, "film.any")
        return good

    def bent_layer():
        """Something to show, and some of all that can be done to it."""
        share = lambda lo=0.0, hi=1.0: rng.uniform(lo, hi)
        rgb = lambda: [rng.random() for _ in "rgb"]
        drawing = {"colors": [rgb(), [*rgb(), 0.2]], "angle": share(0, 360), "round": rng.random() < 0.5}
        views = [{"camera": "cc"}, {"camera": "cc", "only": "*"}, {"camera": "cc", "transparent": True, "key": True}]
        words = {"text": "Hi a\nb", "letters": share(0.01, 1), "baseline": True, "one_line": rng.random() < 0.5, "line_spacing": share(0.3, 4)}
        inner = lambda: [bent_layer() for _ in range(rng.randint(0, 2))] if rng.random() < 0.6 else [words]
        shaded = {"camera": "cc", "transparent": True, "look": {"ground": True}, "ground_shadow": {"strength": share(0, 9), "color": rgb()}}
        what = rng.choice([*views, shaded, {"layers": inner()}, words, {"color": rgb()}, {"gradient": drawing}])
        more = {
            "at": [share(-0.5, 1.5), share()], "wide": share(0.01, 2), "high": share(0.01, 2), "crop": [0.1, 0, share(0, 0.8), 0.3],
            "scale": share(0.01, 3), "turn": share(-400, 400), "mirror": True, "opacity": share(), "corners": share(0, 0.5),
            "blend": rng.choice(["multiply", "screen", "soft_light", "overlay", "color", "add"]), "blur": share(0, 0.2),
            "mask": rng.choice([{"oval": True, "soft": 0.2}, {"soft": 0.4}, {"gradient": drawing, "invert": True}, {"layers": [words]}]),
            "outline": {"width": share(0, 0.1)}, "shadow": rng.choice([True, {"by": [0.1, -0.1], "blur": share(0, 0.2)}]),
            "from": rng.randint(-2, 3), "to": rng.randint(3, 9), "fade": rng.randint(0, 4), "ease": rng.choice(["smooth", "bounce", "elastic"]),
            "keys": [{"frame": 0, "scale": share(0, 2)}, {"frame": 5, "at": [share(), share()], "turn": 90, "opacity": share(), "ease": "bounce"}],
        }
        more = {k: v for k, v in more.items() if rng.random() < 0.25}
        if rng.random() < 0.15:
            field, schema = rng.choice(list(DEFS["Layer"]["properties"].items()))
            more[field] = gen.value(schema, field, "film.any")
        return {**what, **more}

    while time.time() < end:
        n += 1
        shots, sounds = [], []
        for _ in range(rng.randint(1, 3)):
            text = rng.choice(["Hi", "A b " * 30, "a\nb"])
            title = {"text": text, "place": "top", "size": rng.uniform(0.02, 0.4), "from": 0.02, "fade": 0.1}
            shot = {"seconds": rng.uniform(0.1, 0.5), "fade_in": 0.1, "fade_out": 0.05, "titles": [bent(title, "FilmTitle")]}
            shots.append({"color": [rng.random() for _ in "rgb"], **bent(shot, "Shot")})
            shots[-1].setdefault("seconds", 0.2)
        for _ in range(rng.randint(0, 2)):
            tune = " ".join(rng.choice(["C4", "E4+G4:2", "-", "kick", "A3:0.5"]) for _ in range(5))
            kind = rng.choice([{"make": rng.choice(["step", "wind", "bell", "rain"])}, {"tune": tune, "instrument": "piano", "bpm": 200}])
            more = {"at": 0.1, "volume": rng.uniform(0, 2), "fade_in": 0.1, "fade_out": 0.1, "pan": rng.uniform(-1, 1), "pitch": rng.uniform(0.5, 2)}
            sounds.append(bent({**kind, **more}, "Sound"))
        cut = {"kind": "render", "size": [32, 32], "camera": "cc", "transparent": True, "inline": True}
        cut["passes"] = rng.sample(["color", "object_id", "depth", "base_color", "normal", "surface", "exr"], rng.randint(1, 4))
        cut |= {k: v for k, v in {"ground": True, "quality": rng.choice(["draft", "high", "final"]), "samples": 4, "drawn": "cartoon", "grade": "noir"}.items() if rng.random() < 0.4}
        if rng.random() < 0.3:
            cut["stereo"] = rng.choice(["red_cyan", "side_by_side", {"mode": "top_bottom", "eyes": 10 ** rng.uniform(-4, 2)}, {"distance": 10 ** rng.uniform(-3, 4)}])
            if rng.random() < 0.8:
                del cut["passes"]
        if rng.random() < 0.3:
            cut["exposure_ev100"] = rng.choice([9, [[0, 12], [5, 8.5]], [[3, 8]], [], [[4, 1], [2, 3]], [[0, 1e9]]])
        if rng.random() < 0.3:
            clip = {"from": rng.randint(0, 3), "to": rng.randint(3, 9), "step": rng.randint(1, 4)}
            cut |= {rng.choice(["gif", "apng", "video"]): clip, "size": [64, 64]}
            cut.pop("passes", None)
        if rng.random() < 0.4:
            size = rng.choice([[32, 32], [96, 48], [40, 120]])
            good = {"text": "Hi", "at": [0, 0, 0], "side": "top", "from": 2, "to": 6}
            items = [bent({**good, "text": rng.choice(["A", "a\nb", "long words " * 9])}, "Label") for _ in range(rng.randint(1, 9))]
            for l in items:
                l.setdefault("at", [rng.uniform(-3, 3) for _ in "xyz"])
            look = {"size": 0.05, "card": rng.choice([False, [0, 0, 0]]), "color": [1, 0, 0]}
            cut |= {"size": size, "labels": rng.choice([items, {"items": items, **look}])}
        layers = [bent_layer() for _ in range(rng.randint(1, 5))]
        whole = {"kind": "compose", "size": rng.choice([[32, 32], [70, 30], [1, 9]]), "layers": layers, "inline": True}
        if rng.random() < 0.3:
            whole["frames"] = [0, rng.randint(1, 9)]
        elif rng.random() < 0.3:
            whole |= {rng.choice(["gif", "apng", "video"]): {"from": 0, "to": 6}, "size": [32, 24]}
        if rng.random() < 0.3:
            shots[0]["layers"] = [bent_layer() for _ in range(2)]
        film = {"kind": "film", "size": [32, 32], "inline": True, "wav": True, "shots": shots, "sound": sounds}
        try:
            r = server.apply("film", [], [film, cut, whole])
            for out in r["outputs"] or [r]:
                if out["ok"]:
                    for at in nulls(out.get("film", {})):
                        finding("null", at, film)
                elif not out["error"].get("path") or out["error"]["code"] == "INTERNAL":
                    finding("error", json.dumps(out["error"]), film)
        except Dead as e:
            finding("dead", str(e), film)
            server.apply("film", ops)
    return n


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--seconds", type=float, default=20)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--exe", default=str(ROOT / "target/debug/engine3d"))
    ap.add_argument("--patience", type=float, help="seconds a reply may take, on a busy machine")
    a = ap.parse_args()
    server = Server(a.exe, a.patience)
    edits = fuzz_ops(server, random.Random(a.seed), time.time() + a.seconds * 0.6)
    files = fuzz_files(server, random.Random(a.seed), time.time() + a.seconds * 0.25)
    films = fuzz_films(server, random.Random(a.seed), time.time() + a.seconds * 0.15)
    server.stop()
    print(f"fuzz: seed {a.seed}, {edits} edit requests, {files} damaged files, {films} films, {len(FOUND)} findings")
    if not edits:
        print("fuzz: not one edit was tried")
    return 1 if FOUND or not edits else 0


if __name__ == "__main__":
    sys.exit(main())

"""Blender bridge tests: a transformed parent, a textured child and a two-joint clip, in
both directions (design: "Test a transformed parent, textured child and two-joint clip in
both directions").

1. engine3d -> Blender: export GLB + sidecar, import with the bridge, compare Blender's
   evaluated scene with engine3d's inspect at frames 0, 15 and 30.
2. Blender -> engine3d: build the scene natively in bpy (tests/native_scene.py), export
   with the bridge, import into engine3d, compare with Blender's report.
3. engine3d -> Blender -> engine3d: IDs, hierarchy, material/texture and deformation
   survive.

Needs Blender (``BLENDER_BIN`` or ``blender`` on PATH; Debian/Ubuntu's package also
needs ``python3-numpy`` for its glTF add-on) and the engine3d Python module. Skips
without Blender unless ``E3_REQUIRE_BLENDER=1``.
"""

import base64
import json
import os
import shutil
import struct
import subprocess
import zlib
from pathlib import Path

import pytest

import engine3d

HERE = Path(__file__).resolve().parent
BRIDGE = HERE.parent / "engine3d_bridge.py"
BLENDER = os.environ.get("BLENDER_BIN") or shutil.which("blender")
FRAMES = (0, 15, 30)
TOL = 2e-4  # f32 in GLB plus Blender's per-frame animation sampling

if not BLENDER:
    if os.environ.get("E3_REQUIRE_BLENDER") == "1":
        raise RuntimeError("E3_REQUIRE_BLENDER=1 but Blender was not found")
    pytest.skip("Blender not installed (set BLENDER_BIN)", allow_module_level=True)


def blender(args, blend=None, script=BRIDGE, cwd=None):
    cmd = [BLENDER, "-b"] + ([str(blend)] if blend else ["--factory-startup"])
    cmd += ["--python", str(script), "--", *map(str, args)]
    p = subprocess.run(cmd, capture_output=True, text=True, cwd=cwd, timeout=600)
    assert "ENGINE3D_BRIDGE_OK" in p.stdout, p.stdout[-3000:] + p.stderr[-3000:]


def checker_png(n=16, cell=4):
    rows = b"".join(b"\x00" + bytes(c for x in range(n) for c in (
        (230, 200, 60) if ((x // cell) + (y // cell)) % 2 == 0 else (40, 60, 160))) for y in range(n))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


OPS = [
    {"op": "texture.create", "id": "checker", "data_base64": base64.b64encode(checker_png()).decode()},
    {"op": "material.create", "id": "painted", "base_color_texture": "checker", "roughness": 0.6},
    {"op": "node.create", "id": "base", "translation": [1, 0.5, -2], "rotation_euler_deg": [0, 30, 0],
     "scale": [2, 2, 2]},
    {"op": "mesh.box", "id": "crate", "size": [0.5, 0.5, 0.5]},
    {"op": "node.create", "id": "lid", "parent": "base", "mesh": "crate", "material": "painted",
     "translation": [0, 0.5, 0]},
    {"op": "mesh.cylinder", "id": "tube", "radius": 0.1, "height": 2, "segments": 12, "rings": 10},
    {"op": "node.create", "id": "shoulder", "translation": [-1, 0, 0]},
    {"op": "node.create", "id": "elbow", "parent": "shoulder", "translation": [0, 1, 0]},
    {"op": "node.create", "id": "arm", "mesh": "tube", "translation": [-1, 1, 0]},
    {"op": "skin.create", "id": "arm_skin", "node": "arm", "joints": ["shoulder", "elbow"]},
    {"op": "track.set", "node": "elbow", "path": "rotation_euler_deg", "keys": [[0, [0, 0, 0]], [30, [0, 0, 90]]]},
]


def close(a, b, tol=TOL):
    return all(abs(x - y) <= tol for x, y in zip(a, b))


def engine_bounds(scene, node, frame):
    b = scene.inspect([node], frame)["nodes"][0]["world_bounds"]
    return b["min"], b["max"]


def engine_scene(tmp):
    eng = engine3d.Engine(gpu=False, out=str(tmp), assets=str(tmp))
    s = eng.scene("bridge")
    s.apply(OPS)
    return eng, s


def test_engine_to_blender(tmp_path):
    _, s = engine_scene(tmp_path)
    s.apply(outputs=[{"kind": "export", "format": "glb", "sidecar": True, "path": "e3.glb"}])
    blender(["import", "e3.glb", "--save", "e3.blend", "--report", "r.json", "--frames", "0,15,30"], cwd=tmp_path)
    r = json.loads((tmp_path / "r.json").read_text())
    rep, objs = r["report"], r["report"]["objects"]
    assert r["result"]["warnings"] == []
    assert rep["fps"] == [30, 1.0] and rep["frame_range"] == [0, 30]
    # IDs and the original hierarchy (the importer had put `base` under the armature).
    assert objs["base"]["id"] == "base" and objs["base"]["parent"] is None
    assert objs["lid"]["parent"] == "base"
    assert close(objs["base"]["world_translation"], [1, 0.5, -2])
    assert close(objs["lid"]["world_translation"], [1, 1.5, -2])
    # Textured child.
    assert objs["lid"]["materials"] == [{"name": "painted", "images": ["checker"]}]
    # Two-joint clip: joints are bones with their engine IDs, the skin ID is on the armature.
    (arm_name, armature), = rep["armatures"].items()
    assert armature["skin_id"] == "arm_skin" and arm_name == "arm_skin_rig"
    assert {b["id"] for b in armature["bones"].values()} == {"shoulder", "elbow"}
    assert close(armature["bones"]["elbow"]["head"], [-1, 1, 0])
    for f in FRAMES:
        lo, hi = engine_bounds(s, "arm", f)
        got = objs["arm"]["bounds"][str(f)]
        assert close(got["min"], lo) and close(got["max"], hi), (f, got, lo, hi)
        lo, hi = engine_bounds(s, "lid", f)
        assert close(objs["lid"]["bounds"][str(f)]["min"], lo)


def test_blender_to_engine(tmp_path):
    blender(["native.glb", "native.json"], script=HERE / "native_scene.py", cwd=tmp_path)
    side = json.loads((tmp_path / "native.sidecar.json").read_text())
    assert side["fps"] == [30, 1] and side["skins"] == [{"gltf_skin": 0, "id": "rig_skin"}]
    rep = json.loads((tmp_path / "native.json").read_text())["report"]["objects"]
    eng = engine3d.Engine(gpu=False, assets=str(tmp_path))
    s = eng.scene("native")
    r = s.apply([{"op": "scene.import", "path": "native.glb", "sidecar_path": "native.sidecar.json"}])
    assert r["warnings"] == [], r["warnings"]
    assert {"base", "lid", "rig", "arm", "shoulder", "elbow", "rig_skin", "painted", "checker"} <= set(r["created"])
    ins = {n["id"]: n for n in s.inspect()["nodes"]}
    assert ins["lid"]["parent"] == "base" and ins["elbow"]["parent"] == "shoulder"
    assert ins["lid"]["material"] == "painted" and ins["arm"]["skin"] == "rig_skin"
    assert close(ins["base"]["world_translation"], rep["base"]["world_translation"])
    assert close(ins["lid"]["world_translation"], rep["lid"]["world_translation"])
    mat = s.apply(outputs=[{"kind": "export", "format": "glb"}])  # material still textured
    assert mat["warnings"] == []
    for f in FRAMES:
        for node in ("arm", "lid"):
            lo, hi = engine_bounds(s, node, f)
            got = rep[node]["bounds"][str(f)]
            assert close(got["min"], lo) and close(got["max"], hi), (node, f, got, lo, hi)
    # The elbow really bends: frame 30 reaches 1 m out along -X.
    assert engine_bounds(s, "arm", 30)[0][0] < -1.99


def test_engine_to_blender_to_engine(tmp_path):
    _, s = engine_scene(tmp_path)
    s.apply(outputs=[{"kind": "export", "format": "glb", "sidecar": True, "path": "e3.glb"}])
    blender(["import", "e3.glb", "--save", "e3.blend"], cwd=tmp_path)
    blender(["export", "back.glb"], blend=tmp_path / "e3.blend", cwd=tmp_path)
    eng = engine3d.Engine(gpu=False, assets=str(tmp_path))
    b = eng.scene("back")
    r = b.apply([{"op": "scene.import", "path": "back.glb", "sidecar_path": "back.sidecar.json"}])
    # Same IDs for everything the engine had; Blender adds the armature node.
    for i in ("base", "lid", "arm", "shoulder", "elbow", "arm_skin", "painted", "checker", "crate", "tube"):
        assert i in r["created"], (i, r["created"])
    assert "arm_skin_rig" in r["created"]
    nodes = {n["id"]: n for n in b.inspect()["nodes"]}
    assert nodes["lid"]["parent"] == "base" and nodes["base"].get("parent") is None
    assert nodes["lid"]["material"] == "painted"
    assert nodes["arm"]["skin"] == "arm_skin"
    for f in FRAMES:
        for node in ("arm", "lid"):
            a, c = engine_bounds(s, node, f), engine_bounds(b, node, f)
            assert close(a[0], c[0]) and close(a[1], c[1]), (node, f, a, c)


def test_lamps_shine_out_of_bulbs(tmp_path):
    """A glowing ball round a lamp throws no shadow in Blender; one beside it, or a dull one, does."""
    eng = engine3d.Engine(gpu=False, out=str(tmp_path), assets=str(tmp_path))
    ball = {"op": "mesh.sphere", "id": "ball", "radius": 0.05}
    glow = {"op": "material.create", "id": "glow", "emissive": [4, 3, 2]}
    dull = {"op": "material.create", "id": "dull"}
    at = {"bulb": ("glow", [0, 1, 0]), "near": ("glow", [0.2, 1, 0]), "shell": ("dull", [0, 1, 0])}
    nodes = [{"op": "node.create", "id": i, "mesh": "ball", "material": m, "translation": p}
             for i, (m, p) in at.items()]
    lamp = {"op": "light.point", "id": "lamp", "position": [0, 1, 0], "lumens": 900}
    r = eng.scene("bulb").apply([ball, glow, dull, *nodes, lamp],
                                outputs=[{"kind": "export", "format": "blend", "path": "bulb.blend"}])
    assert r["ok"], r
    look = tmp_path / "look.py"
    look.write_text("import bpy\nprint('SHADOWS', {o.name: o.visible_shadow for o in bpy.data.objects "
                    "if o.type == 'MESH'})\nprint('ENGINE3D_BRIDGE_OK')\n")
    p = subprocess.run([BLENDER, "-b", str(tmp_path / "bulb.blend"), "--python", str(look)],
                       capture_output=True, text=True, timeout=600)
    line = next(x for x in p.stdout.splitlines() if x.startswith("SHADOWS"))
    assert line == "SHADOWS {'bulb': False, 'near': True, 'shell': True}", line


def test_area_light(tmp_path):
    """glTF has no area lights: the sidecar brings one back, and the way out says it is lost."""
    eng = engine3d.Engine(gpu=False, out=str(tmp_path), assets=str(tmp_path))
    eng.scene("lit").apply(
        [{"op": "light.area", "id": "panel", "position": [1, 2, 3], "direction": [1, 0, 0],
          "size": [2, 0.5], "lumens": 1366, "color": [1, 0.5, 0.25]}],
        outputs=[{"kind": "export", "format": "glb", "sidecar": True, "path": "lit.glb"}])
    script = tmp_path / "look.py"
    script.write_text(f"""
import json, sys, bpy
sys.path.insert(0, {str(BRIDGE.parent)!r})
import engine3d_bridge as e3
bpy.ops.wm.read_factory_settings(use_empty=True)
e3.import_glb("lit.glb")
ob, = [o for o in bpy.data.objects if o.type == "LIGHT"]
l, m = ob.data, ob.matrix_world
json.dump({{"type": l.type, "shape": l.shape, "size": [l.size, l.size_y], "energy": l.energy,
           "color": list(l.color), "at": list(m.translation), "width": list(m.col[0])[:3],
           "back": list(m.col[2])[:3]}}, open("look.json", "w"))
e3.export_glb("back.glb")
print("ENGINE3D_BRIDGE_OK")
""")
    blender([], script=script, cwd=tmp_path)
    r = json.loads((tmp_path / "look.json").read_text())
    assert (r["type"], r["shape"]) == ("AREA", "RECTANGLE")
    assert close(r["size"], [2, 0.5]) and close(r["color"], [1, 0.5, 0.25])
    assert close([r["energy"]], [2.0])  # 683 lumens per watt, as for other glTF lights
    # Blender is Z up: engine (x, y, z) is Blender (x, -z, y).
    assert close(r["at"], [1, -3, 2]) and close(r["back"], [-1, 0, 0])
    assert close([abs(v) for v in r["width"]], [0, 1, 0])
    side = json.loads((tmp_path / "back.sidecar.json").read_text())
    assert any("light.area" in d for d in side["dropped"]), side["dropped"]

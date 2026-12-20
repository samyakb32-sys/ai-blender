"""Benchmark cases (from docs/design/benchmarks.json) and their engine-independent checks.

Every check reads the engine's exported GLB through verify.py, plus any per-step
values the adapter reported. Tolerances follow the design: bounds 1e-5 m, relative
volume 1e-4. A trial that fails a check is excluded from speed ratios.
"""

from __future__ import annotations

import os

import numpy as np

from . import verify

BOUNDS_TOL = 1e-5
VOLUME_REL_TOL = 1e-4

# edit100 geometry: 10 x 10 unit cubes at 2 m spacing on the XZ plane, cube 0 at the origin.
GRID = 10
SPACING = 2.0
STEPS = 100
STEP = 0.01


def grid_position(i: int) -> tuple[float, float, float]:
    return (SPACING * (i % GRID), 0.0, SPACING * (i // GRID))


def check_box_glb(glb: str, _steps) -> dict:
    r = verify.load(glb)
    lo, hi = r.bounds()
    vol = sum(verify.volume(m) for m in r.meshes)
    out = {
        "bounds": verify.close(lo, [-1, -0.5, -0.35], BOUNDS_TOL) and verify.close(hi, [1, 0.5, 0.35], BOUNDS_TOL),
        "volume": abs(vol - 1.4) / 1.4 <= VOLUME_REL_TOL,
        "watertight": all(verify.watertight(m) for m in r.meshes),
    }
    out["_measured"] = {"min": lo.tolist(), "max": hi.tolist(), "volume": vol}
    return out


def check_edit100(glb: str, steps) -> dict:
    r = verify.load(glb)
    lift = STEPS * STEP
    # Cube 0 is the mesh whose XZ centre is at the origin.
    cube0 = [m for m in r.meshes if np.allclose((m.bounds()[0] + m.bounds()[1])[[0, 2]] / 2, 0, atol=1e-3)]
    final_ok = len(cube0) == 1 and verify.close(cube0[0].bounds()[0], [-0.5, -0.5 + lift, -0.5], BOUNDS_TOL) and verify.close(
        cube0[0].bounds()[1], [0.5, 0.5 + lift, 0.5], BOUNDS_TOL
    )
    vol = sum(verify.volume(m) for m in r.meshes)
    lo, hi = r.bounds()
    world_ok = (
        len(r.meshes) == GRID * GRID
        and abs(vol - GRID * GRID) / (GRID * GRID) <= VOLUME_REL_TOL
        and verify.close(lo, [-0.5, -0.5, -0.5], BOUNDS_TOL)
        and verify.close(hi, [SPACING * (GRID - 1) + 0.5, 0.5 + lift, SPACING * (GRID - 1) + 0.5], BOUNDS_TOL)
    )
    steps_ok = steps is not None and len(steps) == STEPS
    if steps_ok:
        for k, (mn, mx) in enumerate(steps):
            dy = STEP * (k + 1)
            if not (verify.close(mn, [-0.5, -0.5 + dy, -0.5], BOUNDS_TOL) and verify.close(mx, [0.5, 0.5 + dy, 0.5], BOUNDS_TOL)):
                steps_ok = False
                break
    return {"final_bounds": final_ok, "world_geometry": world_ok, "step_bounds": steps_ok}


# views4: the box_glb box seen from four perspective cameras, 512 x 512 each. The design
# asks for one tiled 1024 x 1024 PNG; the engine does not tile yet, so it renders four
# images with the same total pixel count (recorded as a deviation in bench/README.md).
VIEWS4_SIZE = 512
VIEWS4_CAMERAS = {
    "front": {"eye": [0, 0, 6], "target": [0, 0, 0]},
    "top": {"eye": [0, 6, 0], "target": [0, 0, 0], "up": [0, 0, -1]},
    "right": {"eye": [6, 0, 0], "target": [0, 0, 0]},
    "iso": {"eye": [3.5, 3.5, 3.5], "target": [0, 0, 0]},
}
VIEWS4_FOV = 30.0


def png_size(path: str) -> tuple[int, int] | None:
    with open(path, "rb") as f:
        head = f.read(24)
    if head[:8] != b"\x89PNG\r\n\x1a\n" or head[12:16] != b"IHDR":
        return None
    return int.from_bytes(head[16:20], "big"), int.from_bytes(head[20:24], "big")


def check_views4(prefix: str, images) -> dict:
    """`images`: list of (path, objects) per camera, as the adapter collected them."""
    out = {"dimensions": False, "silhouette": False, "projection": False}
    if not images or len(images) != len(VIEWS4_CAMERAS):
        return out
    out["dimensions"] = all(os.path.exists(p) and png_size(p) == (VIEWS4_SIZE, VIEWS4_SIZE) for p, _ in images)
    sil, proj = True, True
    half_tan = np.tan(np.radians(VIEWS4_FOV / 2))
    for (path, objects), cam in zip(images, VIEWS4_CAMERAS):
        box = [o for o in objects if o["node"] == "box_node"]
        if len(box) != 1:
            return out
        b = box[0]
        x0, y0, x1, y1 = b["projected_bounds"]
        # Silhouette: the box is on screen, uncut, and fills most of its projected bounds.
        sil &= (not b["clipped"]) and b["visible_pixels"] >= 0.5 * (x1 - x0) * (y1 - y0)
        # Projection: the axis-aligned cameras look straight at the box centre, so its
        # bounds are centred (not so for iso: perspective of a non-cube along a diagonal).
        c = VIEWS4_SIZE / 2
        if cam != "iso":
            proj &= abs((x0 + x1) / 2 - c) < 1e-3 and abs((y0 + y1) / 2 - c) < 1e-3
        if cam == "front":
            # Front face (2 x 1 at z = 0.35) seen from 5.65 m: exact pinhole width in pixels.
            want = 2.0 / (2 * 5.65 * half_tan) * VIEWS4_SIZE
            proj &= abs((x1 - x0) - want) < 0.01
    out["silhouette"], out["projection"] = bool(sil), bool(proj)
    return out


# feedback: one session, 20 x (roughness edit + 512 x 512 colour render), alternating
# 0.2 and 0.8.
FEEDBACK_STEPS = 20
FEEDBACK_SIZE = 512
FEEDBACK_SETUP = [
    {"op": "material.create", "id": "paint", "base_color": [0.7, 0.1, 0.1, 1], "roughness": 0.5},
    {"op": "mesh.box", "id": "box", "size": [2, 1, 0.7]},
    {"op": "node.create", "id": "box_node", "mesh": "box", "material": "paint", "translation": [0, 0.5, 0]},
    {"op": "mesh.box", "id": "slab", "size": [8, 0.1, 8]},
    {"op": "node.create", "id": "floor", "mesh": "slab", "translation": [0, -0.05, 0]},
    {"op": "light.directional", "id": "key", "direction": [-1, -2, -1], "lux": 10000},
    {"op": "camera.look_at", "id": "cam", "eye": [3, 2, 4], "target": [0, 0.5, 0], "vertical_fov_deg": 34},
]


def feedback_roughness(k: int) -> float:
    return 0.2 if k % 2 == 0 else 0.8


def check_feedback(_prefix: str, info) -> dict:
    steps = info["steps"] if info else []
    out = {"image_changes": False, "unchanged_geometry": False, "revision_order": False}
    if len(steps) != FEEDBACK_STEPS:
        return out
    imgs = [open(s["file"], "rb").read() for s in steps]
    # Every edit changes the image; the same roughness gives the same image back.
    out["image_changes"] = all(imgs[k] != imgs[k + 1] for k in range(len(imgs) - 1)) and all(
        imgs[k] == imgs[k + 2] for k in range(len(imgs) - 2))
    # Only the material changes, and the renderer uploads no geometry after the first render.
    out["unchanged_geometry"] = all(s["updated"] == ["paint"] for s in steps) and all(
        s["render"].get("mesh_uploads") == 0 for s in steps[1:])
    revs = [info["setup_revision"]] + [s["revision"] for s in steps]
    out["revision_order"] = all(b == a + 1 for a, b in zip(revs, revs[1:]))
    return out


# studio24: a textured box on a floor from 24 azimuths at 1024 x 1024, one directional
# shadow, fixed exposure. Deviation from the design: the built-in studio environment
# stands in for an HDR environment file (HDR loading is not implemented yet).
STUDIO24_SIZE = 1024
STUDIO24_EV = 11.5
STUDIO24_TEXTURE = "studio24_checker.png"


def _checker_png(n: int = 64, cell: int = 8) -> bytes:
    import struct
    import zlib

    rows = b"".join(
        b"\x00" + bytes(c for x in range(n) for c in ((230, 200, 60) if ((x // cell) + (y // cell)) % 2 == 0 else (40, 60, 160)))
        for y in range(n))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def prepare(case: str, workdir: str) -> None:
    """Write any input files a case reads (outside the timer)."""
    if case == "skin120":
        path = os.path.join(workdir, SKIN120_GLB)
        if not os.path.exists(path):
            with open(path, "wb") as f:
                f.write(skin120_glb())
    if case == "studio24":
        path = os.path.join(workdir, STUDIO24_TEXTURE)
        if not os.path.exists(path):
            with open(path, "wb") as f:
                f.write(_checker_png())


def studio24_cameras() -> list[str]:
    return [f"az{i:02d}" for i in range(24)]


def studio24_ops() -> list[dict]:
    ops = [
        {"op": "texture.create", "id": "checker", "path": STUDIO24_TEXTURE},
        {"op": "material.create", "id": "tex", "base_color_texture": "checker", "roughness": 0.4},
        {"op": "mesh.box", "id": "box", "size": [1, 1, 1]},
        {"op": "node.create", "id": "box_node", "mesh": "box", "material": "tex", "translation": [0, 0.5, 0]},
        {"op": "mesh.box", "id": "slab", "size": [8, 0.1, 8]},
        {"op": "node.create", "id": "floor", "mesh": "slab", "translation": [0, -0.05, 0]},
        {"op": "light.directional", "id": "key", "direction": [-1, -2, -1], "lux": 10000, "shadows": True},
    ]
    for i, cam in enumerate(studio24_cameras()):
        a = 2 * np.pi * i / 24
        ops.append({"op": "camera.look_at", "id": cam, "eye": [4 * np.sin(a), 1.6, 4 * np.cos(a)],
                    "target": [0, 0.5, 0], "vertical_fov_deg": 35})
    return ops


def check_studio24(_prefix: str, info) -> dict:
    out = {"camera": False, "texture": False, "shadow": False, "dimensions": False}
    if not info:
        return out
    images, r = info["images"], info["render"]
    out["camera"] = [c for _, c, _ in images] == studio24_cameras() and all(
        any(o["node"] == "box_node" and o["visible_pixels"] > 0 and not o["clipped"] for o in objs)
        for _, _, objs in images)
    # One texture, uploaded on first use or served from the session's cache.
    out["texture"] = r.get("texture_uploads", 0) + r.get("texture_cache_hits", 0) == 1
    # One shadow map for the single frame, shared by all 24 cameras.
    out["shadow"] = r.get("shadow_maps_rendered", 0) + r.get("shadow_maps_reused", 0) == 1
    out["dimensions"] = len(images) == 24 and all(
        os.path.exists(p) and png_size(p) == (STUDIO24_SIZE, STUDIO24_SIZE) for p, _, _ in images)
    return out


# plate20: a 1 x 0.05 x 0.8 m plate (Y up) minus a centred 5 x 4 grid of vertical
# 32-sided through-holes, radius 0.03 m, pitch 0.15 m.
PLATE = (1.0, 0.05, 0.8)
HOLE_R = 0.03
HOLE_SEGS = 32
PLATE_PITCH = 0.15
PLATE_HOLES = [(-0.3 + PLATE_PITCH * (i % 5), -0.225 + PLATE_PITCH * (i // 5)) for i in range(20)]
SURFACE_TOL = 1e-5


def plate20_volume() -> float:
    ngon = 0.5 * HOLE_SEGS * HOLE_R**2 * np.sin(2 * np.pi / HOLE_SEGS)
    return float(PLATE[0] * PLATE[1] * PLATE[2] - len(PLATE_HOLES) * ngon * PLATE[1])


def plate20_on_surface(pts: np.ndarray) -> np.ndarray:
    """True where a point lies (within SURFACE_TOL) on the analytic plate-with-holes
    boundary. Hole walls are accepted anywhere between the 32-gon's inradius and its
    circumradius, so the polygon's rotation (phase) does not matter."""
    hx, hy, hz = (v / 2 for v in PLATE)
    x, y, z = pts[:, 0], pts[:, 1], pts[:, 2]
    tol = SURFACE_TOL
    inside = (np.abs(x) <= hx + tol) & (np.abs(y) <= hy + tol) & (np.abs(z) <= hz + tol)
    on_box = inside & ((np.abs(np.abs(x) - hx) <= tol) | (np.abs(np.abs(y) - hy) <= tol) | (np.abs(np.abs(z) - hz) <= tol))
    centres = np.array(PLATE_HOLES)
    rho = np.sqrt(((pts[:, None, [0, 2]] - centres[None]) ** 2).sum(axis=2)).min(axis=1)
    r_in = HOLE_R * np.cos(np.pi / HOLE_SEGS)
    outside_holes = rho >= r_in - tol
    on_wall = inside & (rho >= r_in - tol) & (rho <= HOLE_R + tol)
    return (on_box & outside_holes) | on_wall


def check_plate20(glb: str, _steps) -> dict:
    r = verify.load(glb)
    want = plate20_volume()
    vol = sum(verify.volume(m) for m in r.meshes)
    genus = [verify.genus(m) for m in r.meshes]
    on = np.concatenate([plate20_on_surface(verify.surface_points(m)) for m in r.meshes]) if r.meshes else np.array([False])
    out = {
        "genus_20": len(r.meshes) == 1 and genus == [20],
        "volume": bool(abs(vol - want) / want <= VOLUME_REL_TOL),
        "watertight": bool(r.meshes) and all(verify.watertight(m) for m in r.meshes),
        "surface_distance": bool(on.all()),
    }
    out["_measured"] = {"volume": vol, "want_volume": want, "genus": genus, "off_surface": int((~on).sum()),
                        "triangles": int(sum(len(m.triangles) for m in r.meshes))}
    return out


# skin120: a two-joint skinned tube GLB (written here, independently of the engine's
# exporter) whose elbow bends 0 -> 90 degrees about Z over frames 0..119 at 30 fps.
# The engine imports it, renders all 120 frames at 512 x 512, and reports the elbow pose
# and object-ID masks at three sampled frames. The checks deform the mesh on the CPU
# (linear blend skinning, numpy) and compare.
SKIN120_GLB = "skin120.glb"
SKIN120_SIZE = 512
SKIN120_FRAMES = 120
SKIN120_SAMPLES = [0, 60, 119]
SKIN120_R, SKIN120_SEGS, SKIN120_RINGS = 0.1, 16, 21  # rings every 0.1 m from y = 0 to 2
SKIN120_CAMERA = {"eye": [0.0, 1.2, 5.0], "target": [-0.3, 1.2, 0.0], "vertical_fov_deg": 40.0}
SKIN120_PIXEL_TOL = 1.5


def skin120_angle(frame: float) -> float:
    return np.radians(90.0 * frame / (SKIN120_FRAMES - 1))


def skin120_mesh():
    """(positions, triangles, joints, weights) of the tube in mesh space (= world at rest)."""
    pos, joints, weights = [], [], []
    for k in range(SKIN120_RINGS):
        y = 2.0 * k / (SKIN120_RINGS - 1)
        we = min(1.0, max(0.0, (y - 0.9) / 0.2))  # blend over the elbow, y in [0.9, 1.1]
        for i in range(SKIN120_SEGS):
            a = 2 * np.pi * i / SKIN120_SEGS
            pos.append((SKIN120_R * np.cos(a), y, -SKIN120_R * np.sin(a)))
            joints.append((0, 1, 0, 0))
            weights.append((1.0 - we, we, 0.0, 0.0))
    caps = []
    for y, k in ((0.0, 0), (2.0, SKIN120_RINGS - 1)):
        caps.append(len(pos))
        pos.append((0.0, y, 0.0))
        joints.append((0, 1, 0, 0))
        weights.append((1.0, 0.0, 0.0, 0.0) if k == 0 else (0.0, 1.0, 0.0, 0.0))
    tris = []
    n = SKIN120_SEGS
    for k in range(SKIN120_RINGS - 1):
        for i in range(n):
            a, b = k * n + i, k * n + (i + 1) % n
            tris += [(a, b, b + n), (a, b + n, a + n)]
    top = (SKIN120_RINGS - 1) * n
    for i in range(n):
        tris.append((caps[0], (i + 1) % n, i))
        tris.append((caps[1], top + i, top + (i + 1) % n))
    return (np.array(pos), np.array(tris, dtype=np.uint32), np.array(joints, dtype=np.uint16),
            np.array(weights, dtype=np.float32))


def skin120_deformed(frame: float) -> np.ndarray:
    pos, _, _, w = skin120_mesh()
    a = skin120_angle(frame)
    c, s = np.cos(a), np.sin(a)
    rot = np.array([[c, -s, 0], [s, c, 0], [0, 0, 1]])
    # Elbow: joint world T(0,1,0) R; inverse bind T(0,-1,0).
    elbow = (pos - [0, 1, 0]) @ rot.T + [0, 1, 0]
    return w[:, :1] * pos + w[:, 1:2] * elbow


def skin120_glb() -> bytes:
    import json as _json
    import struct

    pos, tris, joints, weights = skin120_mesh()
    t_end = (SKIN120_FRAMES - 1) / 30.0
    half = np.radians(45.0)
    blobs = [pos.astype(np.float32).tobytes(), tris.tobytes(), joints.tobytes(), weights.tobytes(),
             np.array([np.eye(4), np.eye(4) @ np.array([[1, 0, 0, 0], [0, 1, 0, -1], [0, 0, 1, 0], [0, 0, 0, 1]])],
                      dtype=np.float32).transpose(0, 2, 1).tobytes(),  # column-major
             np.array([0.0, t_end], dtype=np.float32).tobytes(),
             np.array([[0, 0, 0, 1], [0, 0, np.sin(half), np.cos(half)]], dtype=np.float32).tobytes()]
    views, bin_ = [], b""
    for blob in blobs:
        bin_ += b"\0" * (-len(bin_) % 4)
        views.append({"buffer": 0, "byteOffset": len(bin_), "byteLength": len(blob)})
        bin_ += blob
    nv = len(pos)
    acc = [
        {"bufferView": 0, "componentType": 5126, "count": nv, "type": "VEC3",
         "min": pos.min(axis=0).astype(np.float32).tolist(), "max": pos.max(axis=0).astype(np.float32).tolist()},
        {"bufferView": 1, "componentType": 5125, "count": tris.size, "type": "SCALAR"},
        {"bufferView": 2, "componentType": 5123, "count": nv, "type": "VEC4"},
        {"bufferView": 3, "componentType": 5126, "count": nv, "type": "VEC4"},
        {"bufferView": 4, "componentType": 5126, "count": 2, "type": "MAT4"},
        {"bufferView": 5, "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0.0], "max": [t_end]},
        {"bufferView": 6, "componentType": 5126, "count": 2, "type": "VEC4"},
    ]
    doc = {
        "asset": {"version": "2.0", "generator": "e3bench skin120"},
        "scene": 0, "scenes": [{"nodes": [0, 2]}],
        "nodes": [{"name": "shoulder", "children": [1]}, {"name": "elbow", "translation": [0, 1, 0]},
                  {"name": "arm", "mesh": 0, "skin": 0}],
        "meshes": [{"name": "tube", "primitives": [{"attributes": {"POSITION": 0, "JOINTS_0": 2, "WEIGHTS_0": 3},
                                                     "indices": 1}]}],
        "skins": [{"joints": [0, 1], "inverseBindMatrices": 4}],
        "animations": [{"name": "bend", "samplers": [{"input": 5, "output": 6, "interpolation": "LINEAR"}],
                        "channels": [{"sampler": 0, "target": {"node": 1, "path": "rotation"}}]}],
        "buffers": [{"byteLength": len(bin_)}], "bufferViews": views, "accessors": acc,
    }
    js = _json.dumps(doc).encode()
    js += b" " * (-len(js) % 4)
    bin_ += b"\0" * (-len(bin_) % 4)
    body = struct.pack("<II", len(js), 0x4E4F534A) + js + struct.pack("<II", len(bin_), 0x004E4942) + bin_
    return struct.pack("<III", 0x46546C67, 2, 12 + len(body)) + body


def skin120_ops() -> list[dict]:
    return [
        {"op": "scene.import", "path": SKIN120_GLB},
        {"op": "mesh.box", "id": "slab", "size": [6, 0.1, 6]},
        {"op": "node.create", "id": "floor", "mesh": "slab", "translation": [0, -0.05, 0]},
        {"op": "light.directional", "id": "key", "direction": [0.3, -1, -0.6], "lux": 20000, "shadows": True},
        {"op": "camera.look_at", "id": "cam", **SKIN120_CAMERA},
    ]


def skin120_project(pts: np.ndarray) -> np.ndarray:
    """Pinhole projection to pixel coordinates (x right, y down), square image."""
    eye, target = np.array(SKIN120_CAMERA["eye"]), np.array(SKIN120_CAMERA["target"])
    f = (target - eye) / np.linalg.norm(target - eye)
    s = np.cross(f, [0, 1, 0])
    s /= np.linalg.norm(s)
    u = np.cross(s, f)
    d = pts - eye
    x, y, z = d @ s, d @ u, d @ f
    k = 1 / np.tan(np.radians(SKIN120_CAMERA["vertical_fov_deg"] / 2))
    return np.stack([(x * k / z + 1) / 2 * SKIN120_SIZE, (1 - y * k / z) / 2 * SKIN120_SIZE], axis=1)


def check_skin120(_prefix: str, info) -> dict:
    out = {"joint_pose": False, "deformed_landmarks": False, "frame_count": False}
    if not info:
        return out
    out["frame_count"] = [f for f, _ in info["color"]] == list(range(SKIN120_FRAMES)) and all(
        os.path.exists(p) and png_size(p) == (SKIN120_SIZE, SKIN120_SIZE) for _, p in info["color"])
    pose_ok = len(info["elbow"]) == len(SKIN120_SAMPLES)
    for frame, n in zip(SKIN120_SAMPLES, info["elbow"]):
        h = skin120_angle(frame) / 2
        q = np.array(n["world_rotation"])
        pose_ok &= abs(abs(q @ [0, 0, np.sin(h), np.cos(h)]) - 1) < 1e-6
        pose_ok &= np.allclose(n["world_translation"], [0, 1, 0], atol=1e-9)
    out["joint_pose"] = bool(pose_ok)
    # Landmarks: the CPU-deformed silhouette's projected bounds match the object-ID mask,
    # and the forearm tip centre lands on the arm.
    marks = len(info["ids"]) == len(SKIN120_SAMPLES)
    measured = []
    for frame, (path, arm_id) in zip(SKIN120_SAMPLES, info["ids"]):
        ids = verify.read_png(path)[:, :, 0]
        ys, xs = np.nonzero(ids == arm_id)
        if len(xs) == 0:
            marks = False
            continue
        pts = skin120_project(skin120_deformed(frame))
        want = [pts[:, 0].min(), pts[:, 1].min(), pts[:, 0].max(), pts[:, 1].max()]
        got = [xs.min(), ys.min(), xs.max() + 1, ys.max() + 1]
        err = max(abs(a - b) for a, b in zip(want, got))
        # A forearm axis point 0.3 m below the tip, carried by the elbow alone.
        an = skin120_angle(frame)
        axis = np.array([[-0.7 * np.sin(an), 1 + 0.7 * np.cos(an), 0.0]])
        tip_px = np.clip(skin120_project(axis)[0].astype(int), 0, SKIN120_SIZE - 1)
        tip_ok = ids[tip_px[1], tip_px[0]] == arm_id
        measured.append({"frame": frame, "bounds_err_px": float(err), "tip_on_arm": bool(tip_ok)})
        marks &= err <= SKIN120_PIXEL_TOL and tip_ok
    out["deformed_landmarks"] = bool(marks)
    out["_measured"] = measured
    return out


CASES = {
    "box_glb": check_box_glb,
    "edit100": check_edit100,
    "views4": check_views4,
    "feedback": check_feedback,
    "studio24": check_studio24,
    "plate20": check_plate20,
    "skin120": check_skin120,
}

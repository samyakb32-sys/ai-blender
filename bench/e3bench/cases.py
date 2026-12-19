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


CASES = {
    "box_glb": check_box_glb,
    "edit100": check_edit100,
    "views4": check_views4,
}

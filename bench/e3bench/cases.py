"""Benchmark cases (from docs/design/benchmarks.json) and their engine-independent checks.

Every check reads the engine's exported GLB through verify.py, plus any per-step
values the adapter reported. Tolerances follow the design: bounds 1e-5 m, relative
volume 1e-4. A trial that fails a check is excluded from speed ratios.
"""

from __future__ import annotations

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


CASES = {
    "box_glb": check_box_glb,
    "edit100": check_edit100,
}

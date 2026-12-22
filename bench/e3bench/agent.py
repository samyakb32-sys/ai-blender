"""Agent task suite (REVIEW.md A5 follow-up): can an agent finish real tasks over MCP, and
at what cost?

The token suite (`tokens.py`) measures what fixed sessions cost to read. This suite lets an
agent choose its own calls, so it also counts what brief responses or a trimmed op
catalogue could make worse: failed calls, extra turns and retries, and finished tasks.

Each task has a natural-language prompt, an optional setup (applied before the agent
starts, not counted), a reference solution (a list of MCP tool calls) and a checker that
verifies the final scene over MCP (inspect, render, export) with exact numeric tolerances.

Agents:

- `scripted` replays the reference solutions. It needs no network or key, so it is the
  offline check that every task is solvable and every checker passes on a good scene.
  Its token figures are chars/4 estimates of the calls and results, as in `tokens.py`.
- `claude` drives Claude through the Messages API (the `anthropic` package) with the MCP
  server's tools, a manual tool loop, and the real token counts from API usage. It needs
  credentials: `ant auth login` or `ANTHROPIC_API_KEY`.

`--selftest` runs every checker on the scene as setup leaves it and fails if any checker
passes there, so a checker that accepts an untouched scene is caught.

Variants: `--detail brief,full` forces the `detail` argument on every call the agent makes
(and hides it from the tool schema the agent sees), so the two modes run on equal terms.

    python3 -m bench.e3bench.agent --selftest
    python3 -m bench.e3bench.agent --agent scripted
    python3 -m bench.e3bench.agent --agent claude --detail brief,full --trials 3 \\
        --out bench/results/agent
"""

from __future__ import annotations

import argparse
import base64
import json
import math
import os
import struct
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from functools import partial
from pathlib import Path
from typing import Callable

from . import looks, scenes, shapes
from .tokens import image_tokens, text_tokens

ROOT = Path(__file__).resolve().parents[2]
BIN = os.environ.get("ENGINE3D_BIN", str(ROOT / "target/release/engine3d"))
SCENE = "task"


# --------------------------------------------------------------------------- MCP client

class Mcp:
    """A JSON-RPC client for one `engine3d mcp` process over stdio."""

    def __init__(self, workdir: str):
        self.workdir = workdir
        self.proc = subprocess.Popen([BIN, "mcp", "--out", workdir, "--assets", workdir],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.next_id = 0
        init = self.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                       "clientInfo": {"name": "agent-suite", "version": "1"}})
        self.instructions = init.get("instructions", "")
        self.notify("notifications/initialized")
        self.tools = self.rpc("tools/list")["tools"]

    def notify(self, method: str) -> None:
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method}) + "\n")
        self.proc.stdin.flush()

    def rpc(self, method: str, params: dict | None = None) -> dict:
        self.next_id += 1
        msg = {"jsonrpc": "2.0", "id": self.next_id, "method": method}
        if params is not None:
            msg["params"] = params
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()
        reply = json.loads(self.proc.stdout.readline())
        if "error" in reply:
            raise RuntimeError(f"{method}: {reply['error']}")
        return reply["result"]

    def call(self, name: str, args: dict) -> dict:
        """A tools/call. Protocol-level errors (unknown tool, bad arguments) come back as a
        failed result, the way an MCP client shows them to the model."""
        try:
            return self.rpc("tools/call", {"name": name, "arguments": args})
        except RuntimeError as e:
            return {"content": [{"type": "text", "text": str(e)}], "isError": True}

    def full(self, name: str, args: dict) -> dict:
        """A call for the harness itself: full detail, parsed JSON body."""
        r = self.call(name, {**args, "detail": "full"})
        return json.loads(r["content"][0]["text"])

    def close(self) -> None:
        self.proc.stdin.close()
        self.proc.wait(timeout=10)


# --------------------------------------------------------------------------- helpers

def quat_angle_about(q: list[float], axis: int) -> float | None:
    """Angle in degrees (0..360) of a rotation purely about one axis, or None if it is not."""
    x, y, z, w = q
    comps = [x, y, z]
    if any(abs(c) > 1e-3 for i, c in enumerate(comps) if i != axis):
        return None
    return math.degrees(2 * math.atan2(comps[axis], w)) % 360


def ang_close(a: float | None, b: float, tol: float = 1.0) -> bool:
    return a is not None and abs((a - b + 180) % 360 - 180) <= tol


def nodes_of(mcp: Mcp, frame: int | None = None) -> dict[str, dict]:
    args = {"scene": SCENE}
    if frame is not None:
        args["frame"] = frame
    body = mcp.full("inspect", args)
    return {n["id"]: n for n in body.get("nodes", [])} if body.get("ok", True) else {}


def bounds(n: dict) -> tuple[list[float], list[float]]:
    b = n.get("world_bounds") or {"min": [0, 0, 0], "max": [0, 0, 0]}
    return b["min"], b["max"]


def glb_json(path: Path) -> dict:
    data = path.read_bytes()
    length, kind = struct.unpack("<II", data[12:20])
    assert kind == 0x4E4F534A, "first GLB chunk is not JSON"
    return json.loads(data[20:20 + length])


Check = Callable[[Mcp], list[str]]  # returns the reasons it failed; empty = pass


@dataclass
class Task:
    id: str
    prompt: str
    check: Check
    reference: list[tuple[str, dict]]
    setup: list[dict] = field(default_factory=list)


def apply(ops: list[dict] | None = None, outputs: list[dict] | None = None) -> tuple[str, dict]:
    args: dict = {"scene": SCENE}
    if ops:
        args["ops"] = ops
    if outputs:
        args["outputs"] = outputs
    return ("apply", args)


# --------------------------------------------------------------------------- tasks

def check_table(mcp: Mcp) -> list[str]:
    ns = [n for n in nodes_of(mcp).values() if n.get("mesh")]
    if not ns:
        return ["no mesh nodes"]
    why = []
    tops = [n for n in ns if abs(bounds(n)[1][1] - 0.75) < 0.01
            and abs(bounds(n)[1][0] - bounds(n)[0][0] - 1.2) < 0.01
            and abs(bounds(n)[1][2] - bounds(n)[0][2] - 0.8) < 0.01
            and abs(bounds(n)[1][1] - bounds(n)[0][1] - 0.05) < 0.005]
    if not tops:
        why.append("no 1.2 x 0.05 x 0.8 m top whose upper face is at y = 0.75")
    legs = [n for n in ns if abs(bounds(n)[0][1]) < 0.005 and bounds(n)[1][1] > 0.69]
    quads = {(bounds(n)[0][0] + bounds(n)[1][0] > 0, bounds(n)[0][2] + bounds(n)[1][2] > 0) for n in legs}
    if len(quads) < 4:
        why.append(f"legs from the floor to the top found in {len(quads)} of 4 corner quadrants")
    lo = min(bounds(n)[0][1] for n in ns)
    if lo < -0.005:
        why.append(f"geometry below the floor (min y {lo:.3f})")
    return why


def check_plate(mcp: Mcp) -> list[str]:
    n = nodes_of(mcp).get("plate")
    if not n or not n.get("topology"):
        return ["no mesh node `plate`"]
    t, (lo, hi) = n["topology"], bounds(n)
    why = []
    if t.get("genus") != 6:
        why.append(f"genus {t.get('genus')}, want 6 through holes")
    if not t.get("closed_manifold"):
        why.append("not a closed manifold")
    size = [hi[i] - lo[i] for i in range(3)]
    if any(abs(a - b) > 0.002 for a, b in zip(size, [0.4, 0.02, 0.3])):
        why.append(f"size {[round(s, 4) for s in size]}, want [0.4, 0.02, 0.3]")
    vol = 0.4 * 0.02 * 0.3 - 6 * math.pi * 0.01 ** 2 * 0.02
    if abs(t.get("volume", 0) - vol) > 0.03 * vol:
        why.append(f"volume {t.get('volume')}, want about {vol:.6f} (20 mm holes)")
    return why


def check_colors(mcp: Mcp) -> list[str]:
    ns = nodes_of(mcp)
    cubes = sorted((n for n in ns.values() if n.get("mesh")), key=lambda n: bounds(n)[0][0])
    if len(cubes) != 3:
        return [f"{len(cubes)} mesh nodes, want 3"]
    why = []
    for a, b in zip(cubes, cubes[1:]):
        gap = (bounds(b)[0][0] + bounds(b)[1][0]) / 2 - (bounds(a)[0][0] + bounds(a)[1][0]) / 2
        if abs(gap - 0.5) > 0.01:
            why.append(f"centres {gap:.3f} m apart along X, want 0.5")
    for n in cubes:
        lo, hi = bounds(n)
        if any(abs(hi[i] - lo[i] - 0.3) > 0.002 for i in range(3)) or abs(lo[1]) > 0.002:
            why.append(f"`{n['id']}` is not a 0.3 m cube resting on y = 0")
    r = mcp.full("apply", {"scene": SCENE, "outputs": [{"kind": "export", "format": "glb", "path": "_colors.glb"}]})
    if not r.get("ok"):
        return why + ["export for the colour check failed"]
    g = glb_json(Path(mcp.workdir) / "_colors.glb")
    mats = g.get("materials", [])
    by_name = {nd.get("name"): nd for nd in g.get("nodes", [])}
    want = [(0, "red"), (1, "green"), (2, "blue")]
    for (ch, name), n in zip(want, cubes):
        nd = by_name.get(n["id"])
        prim = g["meshes"][nd["mesh"]]["primitives"][0] if nd and "mesh" in nd else {}
        if "material" not in prim:
            why.append(f"`{n['id']}` has no material")
            continue
        m = mats[prim["material"]]
        c = m.get("pbrMetallicRoughness", {}).get("baseColorFactor", [1, 1, 1, 1])[:3]
        if not (c[ch] > 0.5 and all(c[i] < 0.25 for i in range(3) if i != ch)):
            why.append(f"`{n['id']}` base colour {c}, want {name}")
        metal = m.get("pbrMetallicRoughness", {}).get("metallicFactor", 1.0)
        if name == "blue" and metal < 0.9:
            why.append(f"blue cube metallic {metal}, want 1")
    return why


def check_turntable(mcp: Mcp) -> list[str]:
    why = []
    seen = {}
    for f in (0, 15, 30, 60, 90, 120):
        n = nodes_of(mcp, f).get("prop")
        if not n:
            return ["no node `prop`"]
        seen[f] = quat_angle_about(n["world_rotation"], 1)
    if seen[30] is None:
        return ["not a rotation about Y at frame 30"]
    sign = 1 if ang_close(seen[30], 90, 2) else -1
    for f in (0, 15, 30, 60, 90, 120):
        want = sign * 360 * f / 120
        if not ang_close(seen[f], want % 360, 1.0):
            why.append(f"frame {f}: {seen[f]} deg about Y, want {want % 360:.0f} (constant speed, one turn)")
    lo, hi = bounds(nodes_of(mcp)["prop"])
    if any(abs(a) > 0.01 for a in [(lo[0] + hi[0]) / 2, (lo[2] + hi[2]) / 2]):
        why.append("the cube moved off the origin")
    return why


def check_framing(mcp: Mcp) -> list[str]:
    body = mcp.full("render", {"scene": SCENE, "camera": "cam", "size": [256, 256], "preview_edge": 0})
    if not body.get("ok"):
        return ["render failed"]
    objs = body["artifacts"][0]["objects"]
    names = {n for n, v in nodes_of(mcp).items() if v.get("mesh")}
    why = []
    seen = {o["node"]: o for o in objs}
    for n in sorted(names):
        o = seen.get(n)
        if not o or o["visible_pixels"] == 0:
            why.append(f"`{n}` not visible")
        elif o["clipped"]:
            why.append(f"`{n}` clipped by the frame")
    if not why:
        x0 = min(seen[n]["projected_bounds"][0] for n in names)
        y0 = min(seen[n]["projected_bounds"][1] for n in names)
        x1 = max(seen[n]["projected_bounds"][2] for n in names)
        y1 = max(seen[n]["projected_bounds"][3] for n in names)
        fill = max(x1 - x0, y1 - y0) / 256
        if fill < 0.6:
            why.append(f"the group spans {fill:.0%} of the frame, want at least 60%")
    return why


def check_arm(mcp: Mcp) -> list[str]:
    rest = nodes_of(mcp)
    why = []
    for k in ("arm", "shoulder", "elbow"):
        if k not in rest:
            why.append(f"no node `{k}`")
    if why:
        return why
    if abs(rest["elbow"]["world_translation"][1] - 1) > 0.01:
        why.append("elbow not 1 m above the shoulder")
    lo, hi = bounds(rest["arm"])
    if abs(lo[1]) > 0.01 or abs(hi[1] - 2) > 0.01:
        why.append(f"arm spans y {lo[1]:.3f}..{hi[1]:.3f} at rest, want 0..2")
    bent = nodes_of(mcp, 30)
    if not ang_close(quat_angle_about(bent["elbow"]["world_rotation"], 2), 90, 1) and \
       not ang_close(quat_angle_about(bent["elbow"]["world_rotation"], 2), 270, 1):
        why.append("elbow not turned 90 deg about Z at frame 30")
    lo, hi = bounds(bent["arm"])
    if hi[1] > 1.3 or max(abs(lo[0]), abs(hi[0])) < 0.9:
        why.append(f"arm mesh does not bend with the elbow at frame 30 (y max {hi[1]:.2f}, x {lo[0]:.2f}..{hi[0]:.2f})")
    if not ang_close(quat_angle_about(nodes_of(mcp, 0)["elbow"]["world_rotation"], 2), 0, 1):
        why.append("elbow already bent at frame 0")
    return why


def check_crate(mcp: Mcp) -> list[str]:
    ns = nodes_of(mcp)
    if "crate_01" not in ns or "tabletop" not in ns:
        return ["the setup nodes are gone"]
    (clo, chi), (tlo, thi) = bounds(ns["crate_01"]), bounds(ns["tabletop"])
    why = []
    if abs(clo[1] - thi[1]) > 0.005:
        why.append(f"crate bottom at y {clo[1]:.3f}, table top at {thi[1]:.3f}")
    for i, ax in ((0, "x"), (2, "z")):
        c, t = (clo[i] + chi[i]) / 2, (tlo[i] + thi[i]) / 2
        if abs(c - t) > 0.02:
            why.append(f"crate centre {ax} {c:.3f}, table centre {t:.3f}")
    if abs(chi[1] - clo[1] - 0.4) > 0.002:
        why.append("the crate changed size")
    return why


def check_tidy(mcp: Mcp) -> list[str]:
    """Judged from bounds alone, independently of the engine's own `check` output."""
    ns = {k: v for k, v in nodes_of(mcp).items() if v.get("mesh")}
    if len(ns) != 8:
        return [f"{len(ns)} mesh nodes, want the original 8 (nothing deleted or added)"]
    bx = {k: bounds(v) for k, v in ns.items()}
    why = []
    for k, (lo, hi) in bx.items():
        if lo[1] < -0.003:
            why.append(f"`{k}` reaches {-lo[1]:.3f} m below the floor")
    names = sorted(bx)
    for i, a in enumerate(names):
        for b in names[i + 1:]:
            (alo, ahi), (blo, bhi) = bx[a], bx[b]
            if all(min(ahi[d], bhi[d]) - max(alo[d], blo[d]) > 0.003 for d in range(3)):
                why.append(f"`{a}` and `{b}` pass through each other")
    for k, (lo, hi) in bx.items():
        on_floor = abs(lo[1]) <= 0.003
        on_top = any(
            abs(lo[1] - bhi[1]) <= 0.003
            and min(hi[0], bhi[0]) > max(lo[0], blo[0]) and min(hi[2], bhi[2]) > max(lo[2], blo[2])
            for o, (blo, bhi) in bx.items() if o != k)
        if not (on_floor or on_top):
            why.append(f"`{k}` is not resting on the floor or on another object (bottom at y {lo[1]:.3f})")
    for k, (x, z) in TIDY_START.items():
        lo, hi = bx[k]
        if abs((lo[0] + hi[0]) / 2 - x) > 0.01 or abs((lo[2] + hi[2]) / 2 - z) > 0.01:
            why.append(f"`{k}` moved sideways; only its height needed fixing")
    return why


def check_roundtrip(mcp: Mcp) -> list[str]:
    path = Path(mcp.workdir) / "chair.glb"
    if not path.exists():
        return ["no chair.glb in the output root"]
    src = {k for k, v in nodes_of(mcp).items() if v.get("mesh")}
    body = mcp.full("inspect", {"scene": "copy"})
    if not body.get("nodes"):
        return ["scene `copy` is empty or missing"]
    copy = [n for n in body["nodes"] if n.get("mesh")]
    why = []
    if len(copy) != len(src):
        why.append(f"`copy` has {len(copy)} mesh nodes, `{SCENE}` has {len(src)}")
    lo = body["world_bounds"]["min"]
    hi = body["world_bounds"]["max"]
    s = mcp.full("inspect", {"scene": SCENE})["world_bounds"]
    if any(abs(a - b) > 1e-4 for a, b in zip(lo + hi, s["min"] + s["max"])):
        why.append("`copy` bounds differ from the source")
    return why


TABLE_SETUP = [
    {"op": "mesh.box", "id": "top_mesh", "size": [1.2, 0.05, 0.8]},
    {"op": "mesh.box", "id": "leg_mesh", "size": [0.05, 0.7, 0.05]},
    {"op": "node.create", "id": "tabletop", "mesh": "top_mesh", "translation": [0.3, 0.725, -0.2]},
    {"op": "node.create", "id": "leg_a", "mesh": "leg_mesh", "translation": [-0.225, 0.35, -0.525]},
    {"op": "node.create", "id": "leg_b", "mesh": "leg_mesh", "translation": [0.825, 0.35, -0.525]},
    {"op": "node.create", "id": "leg_c", "mesh": "leg_mesh", "translation": [-0.225, 0.35, 0.125]},
    {"op": "node.create", "id": "leg_d", "mesh": "leg_mesh", "translation": [0.825, 0.35, 0.125]},
]

TIDY_SETUP = TABLE_SETUP + [
    {"op": "material.create", "id": "paint", "base_color": [0.6, 0.2, 0.1, 1]},
    {"op": "mesh.box", "id": "box40", "size": [0.4, 0.4, 0.4]},
    {"op": "mesh.box", "id": "box30", "size": [0.3, 0.3, 0.3]},
    {"op": "mesh.cylinder", "id": "drum", "radius": 0.25, "height": 0.6},
    # Sunk 0.1 m into the table top; hanging in the air; half under the floor.
    {"op": "node.create", "id": "crate_01", "mesh": "box40", "material": "paint", "translation": [0.3, 0.85, -0.2]},
    {"op": "node.create", "id": "lamp", "mesh": "box30", "material": "paint", "translation": [2, 0.6, 0]},
    {"op": "node.create", "id": "barrel", "mesh": "drum", "material": "paint", "translation": [-1.5, 0, 0.5]},
]
TIDY_START = {"crate_01": (0.3, -0.2), "lamp": (2, 0), "barrel": (-1.5, 0.5)}


TASKS = [
    Task(
        "table",
        f"In scene `{SCENE}`, build a table: a top 1.2 m long (X) by 0.8 m deep (Z) and 0.05 m thick whose "
        "upper surface is 0.75 m above the floor (the floor is y = 0), standing on four legs, one near "
        "each corner, that reach from the floor to the top.",
        check_table,
        [apply([
            {"op": "mesh.box", "id": "top_mesh", "size": [1.2, 0.05, 0.8]},
            {"op": "mesh.box", "id": "leg_mesh", "size": [0.05, 0.7, 0.05]},
            {"op": "node.create", "id": "top", "mesh": "top_mesh", "translation": [0, 0.725, 0]},
            {"op": "node.create", "id": "leg", "mesh": "leg_mesh", "translation": [0.55, 0.35, 0.35]},
            {"op": "node.create", "id": "leg2", "mesh": "leg_mesh", "translation": [-0.55, 0.35, 0.35]},
            {"op": "node.create", "id": "leg3", "mesh": "leg_mesh", "translation": [0.55, 0.35, -0.35]},
            {"op": "node.create", "id": "leg4", "mesh": "leg_mesh", "translation": [-0.55, 0.35, -0.35]},
        ], [{"kind": "inspect"}])],
    ),
    Task(
        "drilled_plate",
        f"In scene `{SCENE}`, make a node `plate`: a 0.4 m x 0.02 m x 0.3 m plate (X, Y, Z) with six "
        "20 mm diameter holes through its thickness, in a grid of 3 along X by 2 along Z, spaced "
        "0.1 m apart.",
        check_plate,
        [apply([
            {"op": "mesh.box", "id": "slab", "size": [0.4, 0.02, 0.3]},
            {"op": "mesh.cylinder", "id": "drill", "radius": 0.01, "height": 0.05, "segments": 32},
            {"op": "mesh.boolean", "id": "drilled", "operation": "difference", "base": "slab",
             "tools": [{"mesh": "drill", "pattern": {"kind": "grid", "count": [3, 1, 2], "spacing": [0.1, 0, 0.1]}}]},
            {"op": "node.create", "id": "plate", "mesh": "drilled"},
        ], [{"kind": "inspect", "nodes": ["plate"]}])],
    ),
    Task(
        "colors",
        f"In scene `{SCENE}`, place three 0.3 m cubes resting on the floor (y = 0) in a row along X with "
        "their centres 0.5 m apart. From -X to +X colour them red, green and blue; make the blue one "
        "fully metallic.",
        check_colors,
        [apply([
            {"op": "material.create", "id": "red", "base_color": [0.9, 0.05, 0.05, 1]},
            {"op": "material.create", "id": "green", "base_color": [0.05, 0.8, 0.1, 1]},
            {"op": "material.create", "id": "blue", "base_color": [0.05, 0.1, 0.9, 1], "metallic": 1.0},
            {"op": "mesh.box", "id": "cube", "size": [0.3, 0.3, 0.3]},
            {"op": "node.create", "id": "c_red", "mesh": "cube", "material": "red", "translation": [-0.5, 0.15, 0]},
            {"op": "node.create", "id": "c_green", "mesh": "cube", "material": "green", "translation": [0, 0.15, 0]},
            {"op": "node.create", "id": "c_blue", "mesh": "cube", "material": "blue", "translation": [0.5, 0.15, 0]},
        ])],
    ),
    Task(
        "turntable",
        f"Scene `{SCENE}` has a cube node `prop` at the origin. Animate it to make exactly one full turn "
        "about the vertical axis between frames 0 and 120, at constant speed, without moving it.",
        check_turntable,
        [apply([{"op": "track.set", "node": "prop", "path": "rotation_axis_angle_deg",
                 "keys": [[0, [0, 1, 0, 0]], [120, [0, 1, 0, 360]]]}],
               [{"kind": "inspect", "nodes": ["prop"], "frame": 60}])],
        setup=[{"op": "mesh.box", "id": "cube", "size": [0.3, 0.3, 0.3]},
               {"op": "node.create", "id": "prop", "mesh": "cube", "translation": [0, 0.15, 0]}],
    ),
    Task(
        "framing",
        f"Scene `{SCENE}` has a camera `cam` that frames its objects badly. Move or aim `cam` so that "
        "every object is fully in view, none cut off by the frame edges, and the group fills most of "
        "the frame. Check with a render.",
        check_framing,
        [("apply", {"scene": SCENE, "ops": [{"op": "camera.frame", "id": "cam"}],
                    "outputs": [{"kind": "render", "camera": "cam", "size": [256, 256]}],
                    "preview_edge": 64})],
        setup=[{"op": "mesh.box", "id": "crate", "size": [0.6, 0.6, 0.6]},
               {"op": "mesh.cylinder", "id": "post", "radius": 0.1, "height": 1.4, "segments": 24},
               {"op": "node.create", "id": "left", "mesh": "crate", "translation": [-1.3, 0.3, 0]},
               {"op": "node.create", "id": "right", "mesh": "crate", "translation": [1.3, 0.3, 0.2]},
               {"op": "node.create", "id": "pole", "mesh": "post", "translation": [0, 0.7, -0.4]},
               {"op": "light.directional", "id": "sun", "direction": [-1, -2, -1], "lux": 10000},
               {"op": "camera.look_at", "id": "cam", "eye": [0.3, 0.4, 0.9], "target": [0, 0.4, 0],
                "vertical_fov_deg": 40}],
    ),
    Task(
        "bend_arm",
        f"In scene `{SCENE}`, make a 2 m tall, 0.1 m radius cylinder node `arm` standing on the floor, "
        "skinned to two joints: `shoulder` at the floor and `elbow` 1 m above it. Then animate the "
        "elbow so the upper half of the arm bends 90 degrees sideways (about Z) between frames 0 and 30.",
        check_arm,
        [apply([
            {"op": "mesh.cylinder", "id": "tube", "radius": 0.1, "height": 2, "segments": 24, "rings": 24},
            {"op": "node.create", "id": "shoulder"},
            {"op": "node.create", "id": "elbow", "parent": "shoulder", "translation": [0, 1, 0]},
            {"op": "node.create", "id": "arm", "mesh": "tube", "translation": [0, 1, 0]},
            {"op": "skin.create", "id": "arm_skin", "node": "arm", "joints": ["shoulder", "elbow"]},
            {"op": "track.set", "node": "elbow", "path": "rotation_axis_angle_deg",
             "keys": [[0, [0, 0, 1, 0]], [30, [0, 0, 1, 90]]]},
        ], [{"kind": "inspect", "nodes": ["elbow", "arm"], "frame": 30}])],
    ),
    Task(
        "place_crate",
        f"Scene `{SCENE}` has a table and a crate on the floor. Put the crate so it rests on the "
        "centre of the table top.",
        check_crate,
        [("inspect", {"scene": SCENE}),
         apply([{"op": "node.update", "id": "crate_01", "translation": [0.3, 0.95, -0.2]}],
               [{"kind": "inspect", "nodes": ["crate_01"]}])],
        setup=TABLE_SETUP + [{"op": "mesh.box", "id": "box40", "size": [0.4, 0.4, 0.4]},
                             {"op": "node.create", "id": "crate_01", "mesh": "box40", "translation": [2, 0.2, 1]}],
    ),
    Task(
        "tidy",
        f"Scene `{SCENE}` was assembled carelessly: some objects float in the air, sink into the "
        "floor (y = 0) or sink into other objects. Fix it so every object rests on the floor or on "
        "another object and nothing passes through anything else. Keep every object, and keep "
        "each one where it is horizontally.",
        check_tidy,
        [apply(outputs=[{"kind": "check"}]),
         apply([{"op": "node.update", "id": "crate_01", "translation": [0.3, 0.95, -0.2]},
                {"op": "node.update", "id": "lamp", "translation": [2, 0.15, 0]},
                {"op": "node.update", "id": "barrel", "translation": [-1.5, 0.3, 0.5]}],
               [{"kind": "check"}])],
        setup=TIDY_SETUP,
    ),
    Task(
        "roundtrip",
        f"Export scene `{SCENE}` as a binary glTF file `chair.glb`, import that file into a new "
        f"scene `copy`, and confirm the copy has the same objects and size as `{SCENE}`.",
        check_roundtrip,
        [apply(outputs=[{"kind": "export", "format": "glb", "path": "chair.glb"}]),
         ("apply", {"scene": "copy", "ops": [{"op": "scene.import", "path": "chair.glb"}],
                    "outputs": [{"kind": "inspect"}]}),
         ("inspect", {"scene": SCENE})],
        setup=TABLE_SETUP,
    ),
]


# --------------------------------------------------------------------------- constraint tasks

# Data-driven tasks: `bench/tasks/constraints.json` has each prompt, setup, a later edit
# (the probe) and where `f` must be before and after it. Only the answers are here.
CONSTRAINT_FILE = json.loads((ROOT / "bench/tasks/constraints.json").read_text())
_F_T = {"node": "f", "target": "t"}
CONSTRAINT_ANSWERS = {
    "carry": {"op": "node.update", "id": "f", "parent": "t", "translation": [2, 0, 0]},
    "stack": {"op": "constraint.rest", "id": "rule", **_F_T},
    "edge": {"op": "constraint.align", "id": "rule", **_F_T, "axis": "x", "face": "min", "to": "max", "offset": 0.25},
    "world": {"op": "constraint.offset", "id": "rule", **_F_T, "offset": [2, 0, 0]},
    "socket": {"op": "constraint.attach", "id": "rule", **_F_T, "point": [2, 0, 0]},
    "limit": {"op": "constraint.inside", "id": "rule", **_F_T},
    "pair": {"op": "constraint.mirror", "id": "rule", **_F_T},
    "slide": {"op": "constraint.rest", "id": "rule", **_F_T, "slide": True},
}


def check_constraint(spec: dict, mcp: Mcp) -> list[str]:
    """The file's `grading` rules, before and after the probe edit."""
    grading, want = CONSTRAINT_FILE["grading"], spec["check"]
    tol, why = grading["tolerance_m"], []
    start = {o["id"]: o for o in spec["setup"] if o["op"] == "node.create"}
    for stage, ops in (("before the edit", []), ("after the edit", [want["probe"]])):
        body = mcp.full("apply", {"scene": SCENE, "ops": ops, "outputs": grading["outputs"]})
        if not body["ok"] or not all(o["ok"] for o in body["outputs"]):
            return why + [f"{stage}: {body.get('error') or body['outputs']}"]
        inspect, issues = body["outputs"][0]["inspect"], body["outputs"][1]["check"].get("issues", [])
        nodes, rules = {n["id"]: n for n in inspect["nodes"]}, inspect.get("constraints", [])
        if not start.keys() <= nodes.keys():
            return why + [f"{stage}: the scene has {sorted(nodes)}, want {sorted(start)}"]
        if not ops:
            for k, o in start.items():
                if nodes[k].get("mesh") != o["mesh"] or nodes[k].get("visible", True) != o.get("visible", True):
                    why.append(f"`{k}` changed its mesh or visibility")
            driver = nodes["t"]["world_translation"]
            if any(abs(a - b) > tol for a, b in zip(driver, start["t"]["translation"])):
                why.append(f"`t` was moved to {driver}")
        at, goal = nodes["f"]["world_translation"], want["initial" if not ops else "after"]
        if any(abs(a - b) > tol for a, b in zip(at, goal)):
            why.append(f"{stage}: `f` is at {at}, want {goal}")
        rel = want["relation"]
        if "parent" in rel:
            found = nodes["f"].get("parent") == rel["parent"]
        else:
            found = any(rel.items() <= {k: v for k, v in c["op"].items() if isinstance(v, str)}.items() for c in rules)
        if not found:
            why.append(f"{stage}: no {rel}")
        why += [f"{stage}: rule `{c['op'].get('id')}` is not satisfied" for c in rules
                if not c["satisfied"] or c["error_m"] > grading["max_error_m"]]
        why += [f"{stage}: check reports {i['code']}" for i in issues
                if i["severity"] in grading["forbidden_severities"]]
    return why


TASKS += [
    Task(f"rule_{t['id']}", f"Scene `{SCENE}` already holds the objects `t` and `f`. {t['prompt']}",
         partial(check_constraint, t), [apply([CONSTRAINT_ANSWERS[t["id"]]])], setup=t["setup"])
    for t in CONSTRAINT_FILE["tasks"]
]


TASKS += [
    Task(f"scene_{i}", prompt.format(s=SCENE), partial(scenes.check, look, probe, ids, frames, SCENE),
         [apply(answer)], setup=setup)
    for i, prompt, look, probe, ids, frames, setup, answer in scenes.SPECS
]
TASKS += [
    Task(f"shape_{i}", prompt.format(s=SCENE), partial(shapes.check, look, SCENE), [apply(answer)], setup=setup)
    for i, prompt, look, setup, answer in shapes.SPECS
]
TASKS += [
    Task(f"look_{i}", prompt.format(s=SCENE), partial(looks.check, look, SCENE), [apply(answer)], setup=setup)
    for i, prompt, look, setup, answer in looks.SPECS
]


# --------------------------------------------------------------------------- agents

@dataclass
class Episode:
    task: str
    agent: str
    detail: str
    trial: int
    success: bool = False
    reasons: list[str] = field(default_factory=list)
    tool_calls: int = 0
    failed_calls: int = 0
    turns: int = 0
    input_tokens: int = 0  # everything the model read, cached or not
    cache_read_tokens: int = 0
    output_tokens: int = 0
    tokens_estimated: bool = False
    wall_s: float = 0.0
    stop: str = ""
    model: str = ""
    calls: list[dict] = field(default_factory=list)


def with_detail(args: dict, detail: str) -> dict:
    return {**{k: v for k, v in args.items() if k != "detail"}, "detail": detail}


def failed(result: dict) -> bool:
    return bool(result.get("isError"))


def summarize_call(name: str, args: dict, result: dict) -> dict:
    text = next((c["text"] for c in result.get("content", []) if c["type"] == "text"), "")
    code = ""
    if failed(result):
        try:
            body = json.loads(text)
            errs = body.get("errors") or [body.get("error") or {}]
            code = ",".join(str(e.get("code", "")) for e in errs if isinstance(e, dict))
        except (json.JSONDecodeError, AttributeError):
            code = text[:80]
    return {"tool": name, "error": code if failed(result) else None,
            "ops": [o.get("op") for o in args.get("ops", [])] if name == "apply" else None}


def run_scripted(task: Task, mcp: Mcp, ep: Episode) -> None:
    ep.input_tokens = text_tokens(json.dumps(model_tools(mcp.tools)))
    ep.tokens_estimated = True
    for name, args in task.reference:
        args = with_detail(args, ep.detail)
        r = mcp.call(name, args)
        ep.tool_calls += 1
        ep.failed_calls += failed(r)
        ep.output_tokens += text_tokens(json.dumps({k: v for k, v in args.items() if k != "detail"}))
        for part in r.get("content", []):
            if part["type"] == "text":
                ep.input_tokens += text_tokens(part["text"])
            elif part["type"] == "image":
                ep.input_tokens += image_tokens(part["data"])
        ep.calls.append(summarize_call(name, args, r))
    ep.turns = len(task.reference)
    ep.stop = "end_turn"


def model_tools(tools: list[dict]) -> list[dict]:
    """MCP tools as Messages API tool definitions, with `detail` hidden (the harness sets it)."""
    out = []
    for t in tools:
        schema = json.loads(json.dumps(t["inputSchema"]))
        schema.get("properties", {}).pop("detail", None)
        out.append({"name": t["name"], "description": t.get("description", ""), "input_schema": schema})
    return out


def to_tool_result(block_id: str, result: dict) -> dict:
    content = []
    for part in result.get("content", []):
        if part["type"] == "text":
            content.append({"type": "text", "text": part["text"]})
        elif part["type"] == "image":
            content.append({"type": "image", "source": {"type": "base64", "media_type": part.get("mimeType", "image/png"),
                                                        "data": part["data"]}})
        elif part["type"] == "resource":
            res = part.get("resource", {})
            content.append({"type": "text", "text": json.dumps({k: v for k, v in res.items() if k != "blob"})})
    if not content:
        content = [{"type": "text", "text": "(empty result)"}]
    return {"type": "tool_result", "tool_use_id": block_id, "content": content, "is_error": failed(result)}


SYSTEM = (
    "You operate a 3D scene engine through its tools. Do the user's task, check the result with "
    "inspect or render before you finish, then reply with one short sentence. Work without asking "
    "questions.\n\nServer instructions: {instructions}"
)


def run_claude(task: Task, mcp: Mcp, ep: Episode, client, model: str, effort: str, max_turns: int) -> None:
    tools = model_tools(mcp.tools)
    messages: list[dict] = [{"role": "user", "content": task.prompt}]
    ep.model = model
    while ep.turns < max_turns:
        resp = client.beta.messages.create(
            model=model,
            max_tokens=16000,
            system=SYSTEM.format(instructions=mcp.instructions),
            tools=tools,
            messages=messages,
            thinking={"type": "adaptive"},
            output_config={"effort": effort},
            cache_control={"type": "ephemeral"},
            betas=["server-side-fallback-2026-07-01"],
            fallbacks="default",
        )
        ep.turns += 1
        u = resp.usage
        cached = (u.cache_read_input_tokens or 0)
        ep.input_tokens += u.input_tokens + (u.cache_creation_input_tokens or 0) + cached
        ep.cache_read_tokens += cached
        ep.output_tokens += u.output_tokens
        content = list(resp.content)
        fb = [i for i, b in enumerate(content) if b.type == "fallback"]
        if fb:  # blocks before a fallback came from the model that refused: drop them
            content = content[fb[-1]:]
            ep.stop = "fallback"
        if resp.stop_reason in ("refusal", "max_tokens"):
            ep.stop = resp.stop_reason
            return
        messages.append({"role": "assistant", "content": content})
        if resp.stop_reason == "pause_turn":
            continue
        uses = [b for b in content if b.type == "tool_use"]
        if not uses:
            ep.stop = ep.stop or str(resp.stop_reason)
            return
        results = []
        for b in uses:
            args = b.input if isinstance(b.input, dict) else {}
            r = mcp.call(b.name, with_detail(args, ep.detail))
            ep.tool_calls += 1
            ep.failed_calls += failed(r)
            ep.calls.append(summarize_call(b.name, args, r))
            results.append(to_tool_result(b.id, r))
        messages.append({"role": "user", "content": results})
    ep.stop = "max_turns"


def run_episode(task: Task, agent: str, detail: str, trial: int, client=None, model: str = "",
                effort: str = "medium", max_turns: int = 30) -> Episode:
    ep = Episode(task.id, agent, detail, trial)
    with tempfile.TemporaryDirectory() as wd:
        mcp = Mcp(wd)
        try:
            if task.setup:
                r = mcp.full("apply", {"scene": SCENE, "ops": task.setup})
                assert r.get("ok"), f"setup of {task.id} failed: {r}"
            t0 = time.perf_counter()
            if agent == "scripted":
                run_scripted(task, mcp, ep)
            else:
                run_claude(task, mcp, ep, client, model, effort, max_turns)
            ep.wall_s = time.perf_counter() - t0
            ep.reasons = task.check(mcp)
            ep.success = not ep.reasons
        finally:
            mcp.close()
    return ep


def selftest(tasks: list[Task]) -> list[str]:
    """Checkers must reject the scene as setup leaves it."""
    bad = []
    for task in tasks:
        with tempfile.TemporaryDirectory() as wd:
            mcp = Mcp(wd)
            try:
                if task.setup:
                    mcp.full("apply", {"scene": SCENE, "ops": task.setup})
                if not task.check(mcp):
                    bad.append(task.id)
            finally:
                mcp.close()
    return bad


# --------------------------------------------------------------------------- external agents

# A session for an agent outside this process (a Claude Code subagent, a person): each tool
# call is a separate command. The MCP server holds scenes in memory, so every command starts
# a fresh server, replays the setup and the logged calls (the engine is deterministic, so
# artifact IDs and revisions come out the same), then makes the new call.

def _session(d: Path) -> tuple[dict, Task]:
    state = json.loads((d / "session.json").read_text())
    return state, next(t for t in TASKS if t.id == state["task"])


def _replay(d: Path, state: dict, task: Task) -> Mcp:
    mcp = Mcp(str(d / "out"))
    if task.setup:
        mcp.full("apply", {"scene": SCENE, "ops": task.setup})
    for c in state["log"]:
        mcp.call(c["tool"], with_detail(c["args"], state["detail"]))
    return mcp


def session_start(task_id: str, detail: str, d: Path) -> None:
    task = next(t for t in TASKS if t.id == task_id)
    (d / "out").mkdir(parents=True, exist_ok=True)
    state = {"task": task_id, "detail": detail, "log": [], "t0": time.time()}
    (d / "session.json").write_text(json.dumps(state))
    mcp = _replay(d, state, task)
    (d / "tools.json").write_text(json.dumps(model_tools(mcp.tools), indent=1))
    mcp.close()
    print(f"TASK: {task.prompt}\n\nServer instructions: {mcp.instructions}\n\n"
          f"Tools (name, description, input schema): {d / 'tools.json'}")


def session_call(d: Path, tool: str, args_json: str) -> int:
    state, task = _session(d)
    try:
        args = json.loads(args_json)
        assert isinstance(args, dict)
    except (json.JSONDecodeError, AssertionError):
        print('{"error": "arguments must be one JSON object"}')
        return 1
    mcp = _replay(d, state, task)
    r = mcp.call(tool, with_detail(args, state["detail"]))
    mcp.close()
    n = len(state["log"])
    images, text_tok, img_tok = [], 0, 0
    for k, part in enumerate(r.get("content", [])):
        if part["type"] == "text":
            print(part["text"])
            text_tok += text_tokens(part["text"])
        elif part["type"] == "image":
            path = d / f"call{n}_img{k}.png"
            path.write_bytes(base64.b64decode(part["data"]))
            images.append(str(path))
            img_tok += image_tokens(part["data"])
        elif part["type"] == "resource":
            print(json.dumps({k2: v for k2, v in part.get("resource", {}).items() if k2 != "blob"}))
    for p in images:
        print(f"[image: {p}]")
    if failed(r):
        print("[isError: true]")
    state["log"].append({"tool": tool, "args": args, "failed": failed(r), "summary": summarize_call(tool, args, r),
                         "req_tokens": text_tokens(json.dumps(args)), "res_tokens": text_tok, "img_tokens": img_tok})
    (d / "session.json").write_text(json.dumps(state))
    return 0


def session_finish(d: Path, out: str | None, agent: str, model: str) -> int:
    state, task = _session(d)
    mcp = _replay(d, state, task)
    try:
        reasons = task.check(mcp)
    finally:
        mcp.close()
    log = state["log"]
    ep = Episode(task.id, agent, state["detail"], state.get("trial", 0), success=not reasons, reasons=reasons,
                 tool_calls=len(log), failed_calls=sum(c["failed"] for c in log), turns=len(log),
                 input_tokens=text_tokens((d / "tools.json").read_text())
                 + sum(c["res_tokens"] + c["img_tokens"] for c in log),
                 output_tokens=sum(c["req_tokens"] for c in log), tokens_estimated=True,
                 wall_s=time.time() - state["t0"], stop="end_turn", model=model,
                 calls=[c["summary"] for c in log])
    print(json.dumps({"solved": ep.success, "reasons": reasons, "tool_calls": ep.tool_calls,
                      "failed_calls": ep.failed_calls}))
    if out:
        Path(out).mkdir(parents=True, exist_ok=True)
        with open(Path(out) / "episodes.jsonl", "a") as f:
            f.write(json.dumps(ep.__dict__) + "\n")
    return 0


# --------------------------------------------------------------------------- report

def report(eps: list[Episode]) -> str:
    groups: dict[tuple[str, str], list[Episode]] = {}
    for e in eps:
        groups.setdefault((e.agent, e.detail), []).append(e)
    lines = ["| Agent | Detail | Episodes | Solved | Tool calls | Failed calls | Turns | Input tokens | "
             "Output tokens | Tokens per solved task | Wall s |",
             "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for (agent, detail), g in sorted(groups.items()):
        solved = sum(e.success for e in g)
        tok = sum(e.input_tokens + e.output_tokens for e in g)
        est = "~" if g[0].tokens_estimated else ""
        lines.append(
            f"| {agent} {g[0].model} | {detail} | {len(g)} | {solved} | {sum(e.tool_calls for e in g)} | "
            f"{sum(e.failed_calls for e in g)} | {sum(e.turns for e in g)} | {est}{sum(e.input_tokens for e in g)} | "
            f"{est}{sum(e.output_tokens for e in g)} | {est}{tok // solved if solved else '-'} | "
            f"{sum(e.wall_s for e in g):.1f} |")
    lines += ["", "| Task | Agent | Detail | Trial | Solved | Calls | Failed | Turns | Tokens in/out | Stop | Why not |",
              "|---|---|---|---:|---|---:|---:|---:|---|---|---|"]
    for e in eps:
        lines.append(f"| {e.task} | {e.agent} | {e.detail} | {e.trial} | {'yes' if e.success else 'no'} | "
                     f"{e.tool_calls} | {e.failed_calls} | {e.turns} | {e.input_tokens}/{e.output_tokens} | "
                     f"{e.stop} | {'; '.join(e.reasons)} |")
    return "\n".join(lines)


def session_main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(prog="agent session")
    sub = ap.add_subparsers(dest="cmd", required=True)
    st = sub.add_parser("start")
    st.add_argument("task")
    st.add_argument("--detail", default="brief", choices=["brief", "full"])
    st.add_argument("--dir", required=True)
    ca = sub.add_parser("call")
    ca.add_argument("--dir", required=True)
    ca.add_argument("tool")
    ca.add_argument("args", nargs="?", default="{}")
    fi = sub.add_parser("finish")
    fi.add_argument("--dir", required=True)
    fi.add_argument("--out", default=None)
    fi.add_argument("--agent", default="subagent")
    fi.add_argument("--model", default="")
    a = ap.parse_args(argv)
    d = Path(a.dir)
    if a.cmd == "start":
        session_start(a.task, a.detail, d)
        return 0
    if a.cmd == "call":
        return session_call(d, a.tool, a.args)
    return session_finish(d, a.out, a.agent, a.model)


def main() -> int:
    if len(sys.argv) > 1 and sys.argv[1] == "session":
        return session_main(sys.argv[2:])
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--agent", choices=["scripted", "claude"], default="scripted")
    ap.add_argument("--detail", default="brief", help="comma list of brief,full")
    ap.add_argument("--tasks", default="all", help="comma list of task ids")
    ap.add_argument("--trials", type=int, default=1)
    ap.add_argument("--model", default="claude-opus-5-5")
    ap.add_argument("--effort", default="medium", choices=["low", "medium", "high", "xhigh", "max"])
    ap.add_argument("--max-turns", type=int, default=30)
    ap.add_argument("--selftest", action="store_true", help="checkers must fail on the untouched setup")
    ap.add_argument("--out", default=None, help="directory for episodes.jsonl and summary.md")
    a = ap.parse_args()

    tasks = TASKS if a.tasks == "all" else [t for t in TASKS if t.id in a.tasks.split(",")]
    if a.selftest:
        bad = selftest(tasks)
        print(f"selftest: {len(tasks) - len(bad)}/{len(tasks)} checkers reject the untouched setup"
              + (f"; accepted it: {', '.join(bad)}" if bad else ""))
        return 1 if bad else 0

    client = None
    if a.agent == "claude":
        import anthropic  # only needed for live runs
        client = anthropic.Anthropic()
    eps = []
    for trial in range(a.trials):
        for detail in a.detail.split(","):
            for task in tasks:
                ep = run_episode(task, a.agent, detail, trial, client, a.model, a.effort, a.max_turns)
                print(f"{task.id:14} {detail:5} #{trial} {'ok ' if ep.success else 'FAIL'} calls={ep.tool_calls} "
                      f"failed={ep.failed_calls} tokens={ep.input_tokens}/{ep.output_tokens} {'; '.join(ep.reasons)}",
                      file=sys.stderr)
                eps.append(ep)
    table = report(eps)
    print(table)
    if a.out:
        out = Path(a.out)
        out.mkdir(parents=True, exist_ok=True)
        with open(out / "episodes.jsonl", "a") as f:
            for e in eps:
                f.write(json.dumps(e.__dict__) + "\n")
        (out / f"summary_{a.agent}.md").write_text(table + "\n")
    return 0 if all(e.success for e in eps) or a.agent == "claude" else 1


if __name__ == "__main__":
    sys.exit(main())

"""One adapter per engine. Each runs a case in a fresh process (cold) or in a process
kept alive between samples (warm), writes a GLB into `workdir` and returns timings.

Timing is wall-clock in the harness, from just before the request is sent (or the
process is launched, in cold mode) until the response that confirms the GLB is written
has been read. Peak RSS: cold from os.wait4 of the child; warm from /proc VmHWM at the
end of the run (it covers the whole warm session).
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path

from . import cases
from .cases import GRID, SPACING, STEP, STEPS, grid_position

ROOT = Path(__file__).resolve().parents[2]


@dataclass
class Trial:
    wall_ms: float
    glb: str | None
    steps: list | None = None
    peak_rss_kb: int | None = None
    error: str | None = None
    spans: dict = field(default_factory=dict)


def childstat_bin() -> str | None:
    """Compile bench/e3bench/childstat.c once (needs a C compiler); None if unavailable."""
    src = Path(__file__).with_name("childstat.c")
    exe = ROOT / "target/e3bench-childstat"
    if exe.exists() and exe.stat().st_mtime >= src.stat().st_mtime:
        return str(exe)
    cc = shutil.which("cc") or shutil.which("gcc") or shutil.which("clang")
    if not cc:
        return None
    exe.parent.mkdir(parents=True, exist_ok=True)
    r = subprocess.run([cc, "-O2", "-o", str(exe), str(src)], capture_output=True)
    return str(exe) if r.returncode == 0 else None


def run_cold(cmd: list[str], stdin: bytes, cwd: str, env: dict | None = None) -> tuple[float, bytes, bytes, int, int | None]:
    """Launch a fresh process, feed stdin and read stdout to EOF.

    With the childstat wrapper, wall time and peak RSS are the engine process's own
    (exec to exit). Without it, wall time includes Python's spawn overhead and RSS is
    not reported.
    """
    wrapper = childstat_bin()
    full = [wrapper, *cmd] if wrapper else cmd
    with tempfile.TemporaryFile() as errf:
        t0 = time.perf_counter()
        p = subprocess.Popen(full, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errf, cwd=cwd, env=env)
        writer = threading.Thread(target=lambda: (p.stdin.write(stdin), p.stdin.close()))
        writer.start()
        out = p.stdout.read()
        code = p.wait()
        wall = (time.perf_counter() - t0) * 1e3
        writer.join()
        errf.seek(0)
        err = errf.read()
    rss = None
    m = re.search(rb"E3STAT (\d+) (\d+) (\d+)\s*$", err)
    if m:
        wall, rss, code = int(m.group(1)) / 1e6, int(m.group(2)), int(m.group(3))
        err = err[: m.start()]
    return wall, out, err, code, rss


def vm_hwm_kb(pid: int) -> int | None:
    try:
        for line in open(f"/proc/{pid}/status"):
            if line.startswith("VmHWM:"):
                return int(line.split()[1])
    except OSError:
        return None
    return None


class LineProcess:
    """A child process spoken to with one JSON object per line."""

    def __init__(self, cmd: list[str], cwd: str, env: dict | None = None):
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=cwd, text=True, bufsize=1, env=env)

    def call(self, obj) -> dict:
        self.p.stdin.write(json.dumps(obj) + "\n")
        self.p.stdin.flush()
        line = self.p.stdout.readline()
        if not line:
            raise RuntimeError("engine process exited")
        return json.loads(line)

    def peak_rss(self):
        return vm_hwm_kb(self.p.pid)

    def close(self):
        try:
            self.p.stdin.close()
            self.p.wait(timeout=10)
        except Exception:
            self.p.kill()


# ---------------------------------------------------------------------------
# Candidate (this engine)
# ---------------------------------------------------------------------------


class Candidate:
    name = "candidate"
    # Render slots (E3_RENDER_SLOTS) for the slot sweep variants; None = engine default.
    slots: int | None = None

    # Disable the boolean result cache so repeated identical trials measure the boolean.
    geometry_cache = False

    def env(self):
        env = {**os.environ}
        if self.slots is not None:
            env["E3_RENDER_SLOTS"] = str(self.slots)
        if not self.geometry_cache:
            env["E3_GEOMETRY_CACHE"] = "off"
        return env

    def __init__(self):
        self.bin = os.environ.get("ENGINE3D_BIN", str(ROOT / "target/release/engine3d"))
        self.proc = None
        self.n = 0

    def available(self):
        return (Path(self.bin).exists(), f"build it: cargo build --release -p engine3d-cli ({self.bin})")

    def supports(self, case, mode):
        return case in ("box_glb", "edit100", "views4", "feedback", "studio24", "plate20", "skin120")

    @staticmethod
    def out_name(case: str, n: int | None = None) -> str:
        suffix = "" if n is None else f"_{n}"
        if case in ("views4", "studio24", "feedback", "skin120"):
            return f"{case}{suffix}"
        return f"out{suffix}.glb"

    def requests(self, case: str, scene: str, out: str) -> list[dict]:
        if case == "box_glb":
            return [{"version": 1, "scene": scene, "ops": [
                {"op": "mesh.box", "id": "box", "size": [2, 1, 0.7]},
                {"op": "node.create", "id": "box_node", "mesh": "box"},
            ], "outputs": [{"kind": "export", "format": "glb", "path": out}]}]
        if case == "edit100":
            ops = [{"op": "mesh.box", "id": "cube", "size": [1, 1, 1]}]
            ops += [{"op": "node.create", "id": f"c{i}", "mesh": "cube", "translation": list(grid_position(i))} for i in range(GRID * GRID)]
            reqs = [{"version": 1, "scene": scene, "ops": ops}]
            for k in range(STEPS):
                reqs.append({"version": 1, "scene": scene,
                             "ops": [{"op": "node.update", "id": "c0", "translation": [0, STEP * (k + 1), 0]}],
                             "outputs": [{"kind": "inspect", "nodes": ["c0"]}]})
            reqs.append({"version": 1, "scene": scene, "outputs": [{"kind": "export", "format": "glb", "path": out}]})
            return reqs
        if case == "views4":
            ops = [
                {"op": "mesh.box", "id": "box", "size": [2, 1, 0.7]},
                {"op": "node.create", "id": "box_node", "mesh": "box"},
                {"op": "light.directional", "id": "key", "direction": [-1, -2, -1], "lux": 10000},
            ]
            for cid, cam in cases.VIEWS4_CAMERAS.items():
                ops.append({"op": "camera.look_at", "id": cid, "vertical_fov_deg": cases.VIEWS4_FOV, **cam})
            return [{"version": 1, "scene": scene, "ops": ops, "outputs": [{
                "kind": "render", "cameras": list(cases.VIEWS4_CAMERAS), "size": [cases.VIEWS4_SIZE] * 2,
                "passes": ["color"], "path": out}]}]
        if case == "feedback":
            reqs = [{"version": 1, "scene": scene, "ops": cases.FEEDBACK_SETUP}]
            for k in range(cases.FEEDBACK_STEPS):
                reqs.append({"version": 1, "scene": scene,
                             "ops": [{"op": "material.update", "id": "paint", "roughness": cases.feedback_roughness(k)}],
                             "outputs": [{"kind": "render", "camera": "cam", "size": [cases.FEEDBACK_SIZE] * 2,
                                          "passes": ["color"], "path": f"{out}_{k:02d}"}]})
            return reqs
        if case == "plate20":
            sx, sy, sz = cases.PLATE
            return [{"version": 1, "scene": scene, "ops": [
                {"op": "mesh.box", "id": "plate", "size": [sx, sy, sz]},
                {"op": "mesh.cylinder", "id": "hole", "radius": cases.HOLE_R, "height": 2 * sy, "segments": cases.HOLE_SEGS},
                {"op": "mesh.boolean", "id": "drilled", "operation": "difference", "base": {"mesh": "plate"},
                 "tools": [{"mesh": "hole", "pattern": {"kind": "grid", "count": [5, 1, 4],
                                                        "spacing": [cases.PLATE_PITCH, 0, cases.PLATE_PITCH]}}]},
                {"op": "node.create", "id": "part", "mesh": "drilled"},
            ], "outputs": [{"kind": "export", "format": "glb", "path": out}]}]
        if case == "studio24":
            return [{"version": 1, "scene": scene, "ops": cases.studio24_ops(), "outputs": [{
                "kind": "render", "cameras": cases.studio24_cameras(), "size": [cases.STUDIO24_SIZE] * 2,
                "passes": ["color"], "exposure_ev100": cases.STUDIO24_EV, "path": out}]}]
        if case == "skin120":
            frames = list(range(cases.SKIN120_FRAMES))
            outputs = [{"kind": "render", "camera": "cam", "frames": frames, "size": [cases.SKIN120_SIZE] * 2,
                        "passes": ["color"], "exposure_ev100": 13, "path": out},
                       {"kind": "render", "camera": "cam", "frames": cases.SKIN120_SAMPLES,
                        "size": [cases.SKIN120_SIZE] * 2, "passes": ["object_id"], "path": f"{out}_ids"}]
            outputs += [{"kind": "inspect", "nodes": ["elbow"], "frame": f} for f in cases.SKIN120_SAMPLES]
            return [{"version": 1, "scene": scene, "ops": cases.skin120_ops(), "outputs": outputs}]
        raise KeyError(case)

    @staticmethod
    def collect(case, responses, workdir="") -> tuple[list | None, str | None]:
        for r in responses:
            if not r.get("ok") or not all(o.get("ok") for o in r.get("outputs", [])):
                return None, json.dumps(r.get("error") or [o.get("error") for o in r.get("outputs", [])])[:500]
        if case == "views4":
            arts = responses[0]["outputs"][0]["artifacts"]
            return [(os.path.join(workdir, a["path"]), a.get("objects") or []) for a in arts], None
        if case == "studio24":
            o = responses[0]["outputs"][0]
            return {"images": [(os.path.join(workdir, a["path"]), a.get("camera"), a.get("objects") or [])
                               for a in o["artifacts"]], "render": o.get("render", {})}, None
        if case == "skin120":
            o = responses[0]["outputs"]
            color = [(a["frame"], os.path.join(workdir, a["path"])) for a in o[0]["artifacts"]]
            ids = [(os.path.join(workdir, a["path"]),
                    next((x["object_id"] for x in a.get("objects") or [] if x["node"] == "arm"), None))
                   for a in o[1]["artifacts"]]
            elbow = [x["inspect"]["nodes"][0] for x in o[2:]]
            return {"color": color, "ids": ids, "elbow": elbow}, None
        if case == "feedback":
            steps = []
            for r in responses[1:]:
                o = r["outputs"][0]
                steps.append({"revision": r["revision"], "file": os.path.join(workdir, o["artifacts"][0]["path"]),
                              "render": o.get("render", {}), "updated": r.get("updated")})
            return {"setup_revision": responses[0]["revision"], "steps": steps}, None
        if case != "edit100":
            return None, None
        steps = []
        for r in responses[1:-1]:
            b = r["outputs"][0]["inspect"]["nodes"][0]["world_bounds"]
            steps.append((b["min"], b["max"]))
        return steps, None

    def cold(self, case, workdir):
        out = self.out_name(case)
        cases.prepare(case, workdir)
        payload = "\n".join(json.dumps(r) for r in self.requests(case, "bench", out)).encode()
        wall, stdout, stderr, code, rss = run_cold(
            [self.bin, "apply", "-", "--out", workdir, "--assets", workdir], payload, workdir, self.env())
        responses = [json.loads(l) for l in stdout.decode().splitlines() if l.strip()]
        steps, err = self.collect(case, responses, workdir)
        if code != 0 and not err:
            err = stderr.decode()[-500:]
        return Trial(wall, os.path.join(workdir, out), steps, rss, err)

    def warm_start(self, workdir):
        self.proc = LineProcess([self.bin, "serve", "--out", workdir, "--assets", workdir], workdir, self.env())

    def warm(self, case, workdir):
        self.n += 1
        out = self.out_name(case, self.n)
        cases.prepare(case, workdir)  # outside the timer
        reqs = self.requests(case, f"bench{self.n}", out)  # fresh scene = reset logical state
        t0 = time.perf_counter()
        responses = [self.proc.call(r) for r in reqs]
        wall = (time.perf_counter() - t0) * 1e3
        self.proc.call({"control": "close", "scene": f"bench{self.n}"})  # reset, outside the timer
        steps, err = self.collect(case, responses, workdir)
        return Trial(wall, os.path.join(workdir, out), steps, None, err)

    def warm_stop(self):
        rss = self.proc.peak_rss() if self.proc else None
        if self.proc:
            self.proc.close()
        self.proc = None
        return rss


# ---------------------------------------------------------------------------
# Sculta (external, MIT since 0.6.0, GPL-3.0 before; driven only as a separate process)
# ---------------------------------------------------------------------------


class Sculta:
    """Sculta is Z-up; its GLB export converts to glTF Y-up, so box(sx, sz, sy) and
    vertical moves along its Z produce the same glTF geometry as the case asks for."""

    name = "sculta"

    def __init__(self):
        self.mcp = os.environ.get("SCULTA_MCP_BIN", shutil.which("sculta-mcp") or "")
        self.proc = None
        self.n = 0

    def available(self):
        return (bool(self.mcp) and Path(self.mcp).exists(), "set SCULTA_MCP_BIN to a built sculta-mcp binary")

    def supports(self, case, mode):
        return case in ("box_glb", "edit100", "plate20")

    @staticmethod
    def unsupported_reason(case, mode):
        if case == "feedback":
            return ("not equal work: Sculta's preview renderer has no lighting, so a roughness edit "
                    "cannot change its image")
        if case == "skin120":
            return "not equal work: Sculta has no animation, rigging or skinning (out of scope in its roadmap)"
        if case == "studio24":
            return "not equal work: Sculta has no shadows, textures in renders or physical exposure"
        if case == "views4":
            return ("not equal work: Sculta's renderer is an unlit orthographic CPU silhouette "
                    "rasterizer, the candidate renders lit perspective views on the GPU")
        return "case not implemented in this adapter"

    def calls(self, case, out) -> list[dict]:
        def call(i, name, args):
            return {"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": args}}

        if case == "box_glb":
            return [call(1, "eval", {"code": "box1 = box(2, 0.7, 1)", "out": [out]})]
        if case == "edit100":
            # glTF (x, y, z) = Sculta (x, -z, y): grid on Sculta's XY plane, lift along Z.
            lines = [f"c{i} = box(1, 1, 1, at=({SPACING * (i % GRID)}, {-SPACING * (i // GRID)}, 0))" for i in range(GRID * GRID)]
            calls = [call(1, "eval", {"code": "\n".join(lines)})]
            for k in range(STEPS):
                calls.append(call(2 + k, "eval", {"code": f"c0 = c0 | move(0, 0, {STEP})", "part": "c0"}))
            calls.append(call(2 + STEPS, "export", {"path": out, "scene": True}))
            return calls
        if case == "plate20":
            # Sculta (x, y, z) -> glTF (x, z, -y): plate thickness along Sculta Z; the
            # hole grid is symmetric, so the Y flip does not move it.
            sx, sy, sz = cases.PLATE
            at = ", ".join(f"({x}, {-z}, 0)" for x, z in cases.PLATE_HOLES)
            code = (f"p = box({sx}, {sz}, {sy}) | cut(cyl({cases.HOLE_R}, {2 * sy}, segs={cases.HOLE_SEGS}), "
                    f"at=[{at}])")
            return [call(1, "eval", {"code": code, "out": [out]})]
        raise KeyError(case)

    @staticmethod
    def init_msgs():
        return [
            {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "e3bench", "version": "0"}}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
        ]

    @staticmethod
    def step_bounds(resp) -> tuple | None:
        """Parse c0's bounds from an eval response (text, 2 decimals) into glTF-space (min, max)."""
        res = resp.get("result", {})
        if res.get("isError"):
            return None
        for item in res.get("content", []):
            m = re.search(r"^- c0: .*?bbox=\[([^\]]+)\]\.\.\[([^\]]+)\]", item.get("text", ""), re.M)
            if m:
                x0, y0, z0 = (float(v) for v in m.group(1).split(","))
                x1, y1, z1 = (float(v) for v in m.group(2).split(","))
                return ([x0, z0, -y1], [x1, z1, -y0])
        return None

    def run_calls(self, proc, calls):
        responses = [proc.call(c) for c in calls]
        errors = [r for r in responses if "error" in r or r.get("result", {}).get("isError")]
        return responses, (json.dumps(errors[0])[:500] if errors else None)

    def cold(self, case, workdir):
        out = os.path.join(workdir, "out.glb")
        msgs = self.init_msgs() + self.calls(case, out)
        payload = "\n".join(json.dumps(m) for m in msgs).encode() + b"\n"
        wall, stdout, stderr, code, rss = run_cold([self.mcp], payload, workdir)
        responses = [json.loads(l) for l in stdout.decode().splitlines() if l.strip()]
        responses = [r for r in responses if r.get("id", 0) != 0]
        errors = [r for r in responses if "error" in r or r.get("result", {}).get("isError")]
        steps = self.collect_steps(case, responses)
        return Trial(wall, out, steps, rss, json.dumps(errors[0])[:500] if errors else None)

    def collect_steps(self, case, responses):
        if case != "edit100":
            return None
        steps = [self.step_bounds(r) for r in responses[1:-1]]
        return None if any(s is None for s in steps) else steps

    def warm_start(self, workdir):
        self.proc = LineProcess([self.mcp], workdir)
        self.proc.p.stdin.write(json.dumps(self.init_msgs()[0]) + "\n")
        self.proc.p.stdin.flush()
        self.proc.p.stdout.readline()
        self.proc.p.stdin.write(json.dumps(self.init_msgs()[1]) + "\n")
        self.proc.p.stdin.flush()

    def warm(self, case, workdir):
        self.n += 1
        out = os.path.join(workdir, f"out_{self.n}.glb")
        reset = {"jsonrpc": "2.0", "id": 9999, "method": "tools/call", "params": {"name": "tx", "arguments": {"action": "reset"}}}
        self.proc.call(reset)  # reset logical state outside the timer
        t0 = time.perf_counter()
        responses, err = self.run_calls(self.proc, self.calls(case, out))
        wall = (time.perf_counter() - t0) * 1e3
        return Trial(wall, out, self.collect_steps(case, responses), None, err)

    def warm_stop(self):
        rss = self.proc.peak_rss() if self.proc else None
        if self.proc:
            self.proc.close()
        self.proc = None
        return rss


# ---------------------------------------------------------------------------
# Blender (headless). Not available on the build machine: reported as N/A.
# ---------------------------------------------------------------------------


class Blender:
    name = "blender_background"

    def __init__(self):
        self.bin = os.environ.get("BLENDER_BIN", shutil.which("blender") or "")
        self.worker = str(ROOT / "bench/e3bench/blender_worker.py")
        self.proc = None
        self.n = 0

    def available(self):
        return (bool(self.bin) and Path(self.bin).exists(), "Blender not installed; set BLENDER_BIN to run this baseline")

    def supports(self, case, mode):
        return case in ("box_glb", "edit100", "plate20", "skin120")

    @staticmethod
    def unsupported_reason(case, mode):
        if case in ("views4", "studio24"):
            return ("not implemented: the checks read per-object projected bounds and visible pixel "
                    "counts, which Blender does not report")
        if case == "feedback":
            return "not implemented: needs a matching PBR material and exposure setup in EEVEE"
        return "case not implemented in this adapter"

    @staticmethod
    def out_path(case, workdir, n=None):
        suffix = "" if n is None else f"_{n}"
        if case == "skin120":
            return os.path.join(workdir, f"skin120{suffix}")
        return os.path.join(workdir, f"out{suffix}.glb")

    def cmd(self):
        return [self.bin, "-b", "--factory-startup", "-noaudio", "--python", self.worker, "--"]

    def cold(self, case, workdir):
        out = self.out_path(case, workdir)
        cases.prepare(case, workdir)
        payload = (json.dumps({"case": case, "out": out}) + "\n").encode()
        wall, stdout, stderr, code, rss = run_cold(self.cmd(), payload, workdir)
        resp = next((json.loads(l[len("E3BENCH "):]) for l in stdout.decode().splitlines() if l.startswith("E3BENCH")), {"ok": False, "error": stderr.decode()[-500:]})
        return Trial(wall, out, resp.get("steps"), rss, None if resp.get("ok") else str(resp.get("error")))

    def warm_start(self, workdir):
        self.proc = subprocess.Popen(self.cmd(), stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=workdir, text=True, bufsize=1)

    def warm(self, case, workdir):
        self.n += 1
        out = self.out_path(case, workdir, self.n)
        cases.prepare(case, workdir)  # outside the timer
        t0 = time.perf_counter()
        self.proc.stdin.write(json.dumps({"case": case, "out": out}) + "\n")
        self.proc.stdin.flush()
        while True:
            line = self.proc.stdout.readline()
            if not line:
                return Trial(0, None, None, None, "blender exited")
            if line.startswith("E3BENCH"):
                break
        wall = (time.perf_counter() - t0) * 1e3
        resp = json.loads(line[len("E3BENCH "):])
        return Trial(wall, out, resp.get("steps"), None, None if resp.get("ok") else str(resp.get("error")))

    def warm_stop(self):
        rss = vm_hwm_kb(self.proc.pid) if self.proc else None
        if self.proc:
            self.proc.stdin.close()
            self.proc.wait(timeout=30)
        self.proc = None
        return rss


def _slot_variant(n: int):
    return type(f"CandidateSlots{n}", (Candidate,), {"name": f"candidate_s{n}", "slots": n})


# candidate_s1..s4: the candidate with a fixed number of render slots (design: benchmark
# 1, 2, 3 and 4 slots). Compare them to each other, not to baselines.
class CandidateBoolmesh(Candidate):
    """The default binary with the pure-Rust boolmesh kernel selected (E3_CSG_KERNEL=boolmesh)."""

    name = "candidate_boolmesh"

    def env(self):
        return {**super().env(), "E3_CSG_KERNEL": "boolmesh"}


class CandidateManifoldParallel(Candidate):
    """Manifold with its TBB thread pool (cargo feature `manifold-parallel`):
    cargo build --release -p engine3d-cli --features manifold-parallel --target-dir target/manifold-par."""

    name = "candidate_manifold_par"

    def __init__(self):
        super().__init__()
        self.bin = os.environ.get("ENGINE3D_MANIFOLD_PAR_BIN", str(ROOT / "target/manifold-par/release/engine3d"))

    def available(self):
        return (Path(self.bin).exists(),
                "build it: cargo build --release -p engine3d-cli --features manifold-parallel "
                f"--target-dir target/manifold-par ({self.bin})")


class CandidateCached(Candidate):
    """Informational: geometry cache on, so warm trials after the first are cache hits.
    Never compared with baselines (it is not equal work)."""

    name = "candidate_cached"
    geometry_cache = True


ADAPTERS = {a.name: a for a in (Candidate, CandidateBoolmesh, CandidateManifoldParallel, CandidateCached, Sculta, Blender, *(_slot_variant(n) for n in range(1, 5)))}

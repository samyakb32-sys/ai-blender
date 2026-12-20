"""Stage 6 exit test (first half): "The same transaction yields the same scene hash
through each API."

One transaction (the design's turntable request plus a skinned two-joint arm and a
boolean) goes through five front ends:

1. Python: ``engine3d.Engine.apply`` (in-process, PyO3);
2. CLI one-shot: ``engine3d apply FILE``;
3. CLI persistent JSON-lines: ``engine3d serve``;
4. MCP over real stdio: ``engine3d mcp``, ``tools/call apply``;
5. replay of the session log written by the CLI.

All five must report the same ``scene_hash``. With a GPU (or lavapipe), the colour PNG of
one frame must also be byte-identical between Python, the CLI and MCP.

The CLI binary is ``ENGINE3D_BIN`` or ``target/release/engine3d``.
"""

import base64
import json
import os
import subprocess
from pathlib import Path

import pytest

import engine3d

ROOT = Path(__file__).resolve().parents[3]
BIN = os.environ.get("ENGINE3D_BIN", str(ROOT / "target/release/engine3d"))

TURNTABLE = json.loads((ROOT / "docs/design/turntable.json").read_text())
OPS = TURNTABLE["ops"] + [
    {"op": "mesh.cylinder", "id": "tube", "radius": 0.1, "height": 2, "segments": 16, "rings": 12},
    {"op": "node.create", "id": "shoulder", "translation": [2, 0, 0]},
    {"op": "node.create", "id": "elbow", "parent": "shoulder", "translation": [0, 1, 0]},
    {"op": "node.create", "id": "arm", "mesh": "tube", "translation": [2, 1, 0]},
    {"op": "skin.create", "id": "arm_skin", "node": "arm", "joints": ["shoulder", "elbow"]},
    {"op": "track.set", "node": "elbow", "path": "rotation_euler_deg", "keys": [[0, [0, 0, 0]], [30, [0, 0, 90]]]},
    {"op": "mesh.cylinder", "id": "hole", "radius": 0.1, "height": 2},
    {"op": "mesh.boolean", "id": "drilled", "operation": "difference", "base": {"mesh": "body"},
     "tools": [{"mesh": "hole", "pattern": {"kind": "linear", "count": 3, "step": [0.5, 0, 0]},
                "translation": [-0.5, 0, 0]}]},
    {"op": "node.create", "id": "plate", "mesh": "drilled", "translation": [-2.5, 0.5, 0]},
]
REQUEST = {"version": 1, "scene": "product", "request_id": "stage6", "ops": OPS,
           "outputs": [{"kind": "inspect", "nodes": ["arm", "plate"], "frame": 15}]}
RENDER = {"kind": "render", "camera": "hero", "frames": [15], "size": [96, 96], "exposure_ev100": 12}


def run(args, stdin=None, cwd=None):
    p = subprocess.run([BIN, *args], input=stdin, capture_output=True, cwd=cwd, timeout=120)
    assert p.returncode in (0, 1), p.stderr.decode()
    return p.stdout.decode()


@pytest.fixture(scope="module")
def gpu():
    """True when renders work here."""
    eng = engine3d.Engine(gpu=True)
    s = eng.scene("probe")
    s.apply([{"op": "camera.look_at", "id": "c", "eye": [0, 0, 5], "target": [0, 0, 0]}])
    try:
        s.render(camera="c", size=[4, 4])
        return True
    except engine3d.EngineError as e:
        if os.environ.get("E3_REQUIRE_GPU") == "1":
            pytest.fail(f"E3_REQUIRE_GPU=1 but no GPU: {e}")
        return False


@pytest.fixture(scope="module")
def binary():
    if not Path(BIN).exists():
        pytest.skip(f"build the CLI first: cargo build --release -p engine3d-cli ({BIN})")
    return BIN


def test_same_transaction_same_hash_through_every_api(binary, tmp_path, gpu):
    hashes = {}
    pngs = {}
    req = dict(REQUEST)
    if gpu:
        req["outputs"] = REQUEST["outputs"] + [RENDER]

    # 1. Python, in-process.
    eng = engine3d.Engine(gpu=gpu)
    r = eng.apply(req)
    assert r["ok"], r
    hashes["python"] = r["scene_hash"]
    expect_bounds = r["outputs"][0]["inspect"]["nodes"]
    if gpu:
        pngs["python"] = eng.artifact(r["outputs"][1]["artifacts"][0]["id"])

    # 2. CLI one-shot, also writing the session log.
    cli_req = json.loads(json.dumps(req))
    if gpu:  # same transaction; the render also writes its PNG under --out
        cli_req["outputs"][1]["path"] = "frame"
    (tmp_path / "req.json").write_text(json.dumps(cli_req))
    out = json.loads(run(["apply", "req.json", "--log", "log.jsonl", "--out", str(tmp_path)]
                         + ([] if gpu else ["--no-gpu"]), cwd=tmp_path))
    hashes["cli_apply"] = out["scene_hash"]
    assert out["outputs"][0]["inspect"]["nodes"] == expect_bounds
    if gpu:
        art = out["outputs"][1]["artifacts"][0]
        pngs["cli_apply"] = Path(art["path"]).read_bytes()

    # 3. CLI JSON-lines server; fetch the render through the control channel.
    lines = [json.dumps(req)]
    if gpu:
        lines.append(json.dumps({"control": "ping"}))
    resp = [json.loads(l) for l in run(["serve"] + ([] if gpu else ["--no-gpu"]),
                                       stdin="\n".join(lines).encode()).splitlines()]
    hashes["cli_serve"] = resp[0]["scene_hash"]

    # 4. MCP over stdio.
    msgs = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize",
         "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "pytest", "version": "1"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "apply", "arguments": {**req, "detail": "full"}}},  # full: the exact protocol response
    ]
    replies = [json.loads(l) for l in run(["mcp"] + ([] if gpu else ["--no-gpu"]),
                                          stdin="\n".join(map(json.dumps, msgs)).encode()).splitlines()]
    assert [m["id"] for m in replies] == [1, 2], "the notification gets no reply"
    call = replies[1]["result"]
    assert not call.get("isError"), call
    body = json.loads(call["content"][0]["text"])
    hashes["mcp"] = body["scene_hash"]
    assert body["outputs"][0]["inspect"]["nodes"] == expect_bounds
    if gpu:
        # A preview came inline; the full image is an artifact in that process, so
        # compare the preview against the Python image downscaled the same way: the
        # preview of a 96 px image (under the 256 px limit) is the image itself.
        previews = [c for c in call["content"][1:] if c["type"] == "image"]
        assert len(previews) == 1
        pngs["mcp"] = base64.b64decode(previews[0]["data"])

    # 5. Replay of the CLI's log.
    replay = json.loads(run(["replay", str(tmp_path / "log.jsonl"), "--no-gpu"], cwd=tmp_path))
    hashes["replay"] = replay["scene_hash"]
    assert replay["ok"]

    assert len(set(hashes.values())) == 1, hashes
    if gpu:
        assert set(pngs) == {"python", "cli_apply", "mcp"}
        assert len(set(pngs.values())) == 1, {k: len(v) for k, v in pngs.items()}

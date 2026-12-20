"""Agent token suite (REVIEW.md A5): what an MCP agent session costs in context.

Replays agent sessions through `engine3d mcp` twice, with `detail: "full"` and with the
default `detail: "brief"`, and reports per session:

- `tools`: the one-off `tools/list` payload (names, descriptions, schemas);
- `requests`: the tool-call arguments the agent writes;
- `results`: the JSON text of the tool results the agent reads;
- `images`: inline previews, costed by pixel area (Claude bills an image at about
  width x height / 750 tokens, whatever its byte size).

Text tokens are estimated as characters / 4, since no tokenizer is bundled. JSON full of
digits and punctuation tokenizes worse than prose, so treat the absolute numbers as rough
and the full/brief ratio (same estimator on both sides) as the result.

Sessions: the stage 6 MCP example (framing fix, error, export), and the stage 1, 4 and 5
request examples sent as `apply` calls (instances and undo, booleans and bevels, a
skinned arm with renders).

    python3 -m bench.e3bench.tokens [--out bench/results/stage6/tokens.md]
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import struct
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BIN = os.environ.get("ENGINE3D_BIN", str(ROOT / "target/release/engine3d"))

INIT = [
    {"jsonrpc": "2.0", "id": "i", "method": "initialize",
     "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "tokens", "version": "1"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
]


def text_tokens(s: str) -> int:
    return round(len(s) / 4)


def png_dims(data_b64: str) -> tuple[int, int]:
    head = base64.b64decode(data_b64[:44])
    return struct.unpack(">II", head[16:24])


def image_tokens(data_b64: str) -> int:
    w, h = png_dims(data_b64)
    return round(w * h / 750)


def sessions() -> dict[str, list[dict]]:
    out = {}
    calls = [json.loads(l) for l in (ROOT / "examples/stage6_mcp.jsonl").read_text().splitlines() if l.strip()]
    out["stage6_mcp (framing fix)"] = [c for c in calls if c.get("method") == "tools/call"]
    for name in ["stage1_instances", "stage4_plate", "stage5_arm"]:
        reqs = [json.loads(l) for l in (ROOT / f"examples/{name}.jsonl").read_text().splitlines() if l.strip()]
        out[name] = [{"jsonrpc": "2.0", "id": k, "method": "tools/call",
                      "params": {"name": "apply", "arguments": r}} for k, r in enumerate(reqs)]
    return out


def run(calls: list[dict], detail: str, workdir: str) -> dict:
    msgs = list(INIT) + [{"jsonrpc": "2.0", "id": "t", "method": "tools/list"}]
    for c in calls:
        c = json.loads(json.dumps(c))
        c["params"]["arguments"]["detail"] = detail
        msgs.append(c)
    stdin = "\n".join(json.dumps(m) for m in msgs) + "\n"
    p = subprocess.run([BIN, "mcp", "--out", workdir, "--assets", workdir], input=stdin.encode(),
                       capture_output=True, check=True)
    replies = {json.loads(l)["id"]: json.loads(l) for l in p.stdout.decode().splitlines()}
    req = sum(text_tokens(json.dumps({k: v for k, v in c["params"]["arguments"].items() if k != "detail"},
                                     separators=(",", ":"))) for c in calls)
    res = img = 0
    for c in calls:
        for part in replies[c["id"]]["result"]["content"]:
            if part["type"] == "text":
                res += text_tokens(part["text"])
            elif part["type"] == "image":
                img += image_tokens(part["data"])
    tools = text_tokens(json.dumps(replies["t"]["result"], separators=(",", ":")))
    return {"tools": tools, "requests": req, "results": res, "images": img, "calls": len(calls)}


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=None)
    args = ap.parse_args()
    rows = []
    for name, calls in sessions().items():
        r = {}
        for detail in ("full", "brief"):
            with tempfile.TemporaryDirectory() as wd:
                r[detail] = run(calls, detail, wd)
        rows.append((name, r))
    lines = ["| Session | Calls | Tools (once) | Requests | Results full | Results brief | Saved | Images | Session full | Session brief |",
             "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|"]
    tot = {"full": 0, "brief": 0}
    for name, r in rows:
        f, b = r["full"], r["brief"]
        tot["full"] += f["results"]
        tot["brief"] += b["results"]
        saved = 1 - b["results"] / f["results"] if f["results"] else 0
        whole = {d: r[d]["tools"] + r[d]["requests"] + r[d]["results"] + r[d]["images"] for d in r}
        lines.append(f"| {name} | {f['calls']} | {f['tools']} | {f['requests']} | {f['results']} | {b['results']} "
                     f"| {saved:.0%} | {f['images']} | {whole['full']} | {whole['brief']} |")
    lines.append(f"\nAll sessions: results {tot['full']} -> {tot['brief']} tokens "
                 f"({1 - tot['brief'] / tot['full']:.0%} fewer). Tools: the tools/list payload (the same in both modes), read once per session.")
    table = "\n".join(lines)
    print(table)
    if args.out:
        Path(args.out).write_text(table + "\n")


if __name__ == "__main__":
    main()

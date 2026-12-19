"""Benchmark runner.

    python3 -m bench.e3bench.runner --cases box_glb,edit100 --samples 30 --warmups 5

Runs every (engine, case, mode) cell, interleaving engines in a seeded order, verifies
every output independently, writes one JSONL record per trial to bench/results/raw/ and
prints a summary. Speed ratios are computed only between cells whose trials all passed
verification; failures are reported separately and never hidden.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import random
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

from .adapters import ADAPTERS, ROOT
from .cases import CASES


def machine_info() -> dict:
    cpu = ""
    try:
        cpu = next(l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name"))
    except (OSError, StopIteration):
        pass
    mem = ""
    try:
        mem = next(l.split(":", 1)[1].strip() for l in open("/proc/meminfo") if l.startswith("MemTotal"))
    except (OSError, StopIteration):
        pass

    def git(*a):
        try:
            return subprocess.run(["git", *a], cwd=ROOT, capture_output=True, text=True).stdout.strip()
        except OSError:
            return ""

    return {
        "os": platform.platform(),
        "cpu": cpu,
        "cpus": os.cpu_count(),
        "mem": mem,
        "python": platform.python_version(),
        "candidate_commit": git("rev-parse", "--short", "HEAD"),
        "candidate_dirty": bool(git("status", "--porcelain")),
        "sculta_commit": os.environ.get("SCULTA_COMMIT", "unknown"),
    }


def pct(values, q):
    s = sorted(values)
    return s[min(len(s) - 1, int(round(q * (len(s) - 1))))]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--engines", default="candidate,sculta,blender_background")
    ap.add_argument("--cases", default=",".join(CASES))
    ap.add_argument("--modes", default="cold_process,warm_session")
    ap.add_argument("--samples", type=int, default=30)
    ap.add_argument("--warmups", type=int, default=5)
    ap.add_argument("--seed", type=int, default=42)
    ap.add_argument("--out", default=str(ROOT / "bench/results/raw"))
    args = ap.parse_args()

    rng = random.Random(args.seed)
    engines = {}
    na = []
    for name in args.engines.split(","):
        a = ADAPTERS[name]()
        ok, why = a.available()
        if ok:
            engines[name] = a
        else:
            na.append((name, why))
    cases = args.cases.split(",")
    modes = args.modes.split(",")
    Path(args.out).mkdir(parents=True, exist_ok=True)
    stamp = time.strftime("%Y%m%d-%H%M%S")
    raw_path = Path(args.out) / f"run-{stamp}.jsonl"
    info = machine_info()
    records = []

    with open(raw_path, "w") as raw, tempfile.TemporaryDirectory(prefix="e3bench-") as tmp:
        raw.write(json.dumps({"type": "header", "machine": info, "args": vars(args), "not_available": na}) + "\n")
        for case in cases:
            for mode in modes:
                cell_engines = [e for e in engines.values() if e.supports(case, mode)]
                for e in engines.values():
                    if e not in cell_engines:
                        why = getattr(e, "unsupported_reason", lambda c, m: "case not implemented in this adapter")(case, mode)
                        entry = (f"{e.name} / {case} / {mode}", why)
                        na.append(entry)
                        raw.write(json.dumps({"type": "not_available", "engine": e.name, "case": case, "mode": mode, "why": why}) + "\n")
                workdirs = {e.name: os.path.join(tmp, f"{case}-{mode}-{e.name}") for e in cell_engines}
                for d in workdirs.values():
                    os.makedirs(d, exist_ok=True)
                if mode == "warm_session":
                    for e in cell_engines:
                        e.warm_start(workdirs[e.name])
                for i in range(args.warmups + args.samples):
                    order = cell_engines[:]
                    rng.shuffle(order)
                    for e in order:
                        wd = workdirs[e.name]
                        if mode == "cold_process":
                            # fresh directory per launch so no output is reused
                            wd = os.path.join(wd, f"s{i}")
                            os.makedirs(wd, exist_ok=True)
                            t = e.cold(case, wd)
                        else:
                            t = e.warm(case, wd)
                        checks = {}
                        if t.error is None and t.glb:  # checks report a missing output as a failure
                            try:
                                checks = CASES[case](t.glb, t.steps)
                            except Exception as ex:  # verifier failure counts as a failed trial
                                checks = {"verifier_error": False, "_error": repr(ex)}
                        passed = t.error is None and bool(checks) and all(v for k, v in checks.items() if not k.startswith("_"))
                        rec = {
                            "type": "trial", "engine": e.name, "case": case, "mode": mode,
                            "sample": i - args.warmups, "warmup": i < args.warmups,
                            "wall_ms": t.wall_ms, "peak_rss_kb": t.peak_rss_kb,
                            "glb_bytes": os.path.getsize(t.glb) if t.glb and os.path.exists(t.glb) else None,
                            "checks": checks, "passed": passed, "error": t.error,
                        }
                        raw.write(json.dumps(rec) + "\n")
                        records.append(rec)
                if mode == "warm_session":
                    for e in cell_engines:
                        rss = e.warm_stop()
                        raw.write(json.dumps({"type": "session", "engine": e.name, "case": case, "peak_rss_kb": rss}) + "\n")
                        records.append({"type": "session", "engine": e.name, "case": case, "mode": mode, "peak_rss_kb": rss})

    summary = summarise(records, na, info)
    print(summary)
    (Path(args.out) / f"run-{stamp}.md").write_text(summary)
    print(f"\nraw trials: {raw_path}")


def summarise(records, na, info) -> str:
    lines = [f"Machine: {info['cpu']} x{info['cpus']}, {info['mem']}, {info['os']}",
             f"Candidate commit: {info['candidate_commit']}{' (dirty)' if info['candidate_dirty'] else ''}; Sculta: {info['sculta_commit']}", ""]
    lines.append("| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |")
    lines.append("|---|---|---|---:|---:|---:|---:|---:|")
    cells = {}
    for r in records:
        if r["type"] != "trial" or r["warmup"]:
            continue
        cells.setdefault((r["case"], r["mode"], r["engine"]), []).append(r)
    session_rss = {(r["case"], r["engine"]): r["peak_rss_kb"] for r in records if r["type"] == "session"}
    medians = {}
    for (case, mode, eng), rs in sorted(cells.items()):
        ok = [r for r in rs if r["passed"]]
        walls = [r["wall_ms"] for r in rs]
        rss = [r["peak_rss_kb"] for r in rs if r["peak_rss_kb"]] or ([session_rss.get((case, eng))] if mode == "warm_session" else [])
        rss_mb = f"{max(x for x in rss if x) / 1024:.1f}" if any(rss) else "n/a"
        med = statistics.median(walls)
        if len(ok) == len(rs):
            medians[(case, mode, eng)] = med
        lines.append(f"| {case} | {mode} | {eng} | {len(rs)} | {len(ok)}/{len(rs)} | {med:.2f} | {pct(walls, 0.95):.2f} | {rss_mb} |")
    lines += ["", "Speed ratio = baseline median / candidate median, only where every trial of both cells passed:", ""]
    any_ratio = False
    for (case, mode, eng), med in sorted(medians.items()):
        if eng == "candidate":
            continue
        cand = medians.get((case, mode, "candidate"))
        if cand:
            lines.append(f"- {case} / {mode}: {eng} {med:.2f} ms vs candidate {cand:.2f} ms -> **{med / cand:.1f}x**")
            any_ratio = True
    if not any_ratio:
        lines.append("- none")
    failures = [r for r in records if r["type"] == "trial" and not r["passed"] and not r["warmup"]]
    if failures:
        lines += ["", "Verification failures (excluded from ratios):", ""]
        seen = set()
        for r in failures:
            key = (r["engine"], r["case"], r["mode"])
            if key in seen:
                continue
            seen.add(key)
            n = sum(1 for f in failures if (f["engine"], f["case"], f["mode"]) == key)
            bad = [k for k, v in r["checks"].items() if not k.startswith("_") and not v]
            lines.append(f"- {r['engine']} {r['case']} {r['mode']}: {n} failed; checks failed {bad}; error {str(r['error'])[:200]}")
    if na:
        lines += ["", "Not available (N/A, no numbers):", ""] + [f"- {n}: {why}" for n, why in na]
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    main()

# Benchmarks

Harness for `docs/design/benchmarks.json`: one adapter per engine, an independent
verifier, raw JSONL per trial, and a summary that only compares cells whose trials all
passed verification.

## Run

```bash
cargo build --release -p engine3d-cli
python3 -m bench.e3bench.runner --samples 30 --warmups 5
```

Requirements: Python 3.10+ with `numpy`, and a C compiler (for `childstat.c`, which
measures each cold process's own wall time and peak RSS; without it cold RSS is not
reported).

Baselines are optional and found through environment variables:

| Engine | Variable | Notes |
|---|---|---|
| `candidate` | `ENGINE3D_BIN` | default `target/release/engine3d` |
| `sculta` | `SCULTA_MCP_BIN`, `SCULTA_COMMIT` | build Sculta yourself (`cargo build --release -p sculta-mcp`); driven over MCP stdio as a separate process |
| `blender_background` | `BLENDER_BIN` | `bench/e3bench/blender_worker.py` is written but **not yet run** (no Blender on the build machine) |

Missing engines are reported as N/A, never as numbers.

## Method

- **cold_process**: a new process per sample; time from exec to exit (includes building
  the scene, every step and writing the GLB).
- **warm_session**: one process per engine; each sample uses a fresh scene, which is
  closed/reset after the timer stops. Time is measured in the harness around the
  request/response round-trips, so it includes stdin/stdout transport.
- Engines are interleaved per sample in a seeded order (`--seed`, default 42).
- Every output GLB is loaded by `bench/e3bench/verify.py` (numpy only), transformed to
  world space and checked: bounds within 1e-5 m, relative volume within 1e-4,
  watertight after welding. `edit100` also checks all 100 reported step bounds.
- Ratios are baseline median / candidate median.

Cases implemented so far: `box_glb`, `edit100`. The render cases (`views4`, `studio24`,
`feedback`, `skin120`) and `plate20` land with stages 2–5.

## Results

- [Stage 1](results/stage1/summary.md): `box_glb`, `edit100` against Sculta `bdf8553`
  (raw trials in `results/stage1/trials.jsonl`).

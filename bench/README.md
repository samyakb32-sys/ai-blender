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

Cases implemented so far: `box_glb`, `edit100`, `views4`, `feedback`, `studio24`, `plate20`.
Sculta is N/A for the three render cases because its renderer does different work (unlit,
no shadows, textures or exposure). `views4` renders four 512 x 512 PNGs instead of the
design's one tiled 1024 x 1024 image (same pixel count). `studio24` uses the built-in
studio environment instead of an HDR file, and a 64² checker PNG that the harness writes
into the working directory (`cases.prepare`). `skin120` lands with stage 5.

`plate20` is a 1 x 0.05 x 0.8 m plate with a 5 x 4 grid of 32-segment holes (radius 0.03 m, pitch 0.15 m).
A trial passes only if it is watertight with genus 20 (union-find on the welded mesh), has the analytic volume
(within 1e-4 relative), and keeps every vertex on the plate or a hole wall within 1e-5 m. The check accepts
any rotation of the 32-gon, so engines with a different phase pass too.

Candidate variants:

| Engine | What |
|---|---|
| `candidate` | Default build (Manifold kernel, one thread) |
| `candidate_boolmesh` | The same binary with `E3_CSG_KERNEL=boolmesh` (pure-Rust kernel) |
| `candidate_manifold_par` | `--features manifold-parallel --target-dir target/manifold-par` (`ENGINE3D_MANIFOLD_PAR_BIN`) |
| `candidate_cached` | Boolean cache on: the warm session hits it. Information only, never a comparison |

Every other candidate runs with `E3_GEOMETRY_CACHE=off`.

`candidate_s1` … `candidate_s4` run the candidate with `E3_RENDER_SLOTS=1..4`, to size the
batch queue. They are only compared with each other.

An adapter can decline a case with a reason (`unsupported_reason`); the runner lists it
under N/A and writes a `not_available` record to the raw JSONL.

## Results

- [Stage 1](results/stage1/summary.md): `box_glb`, `edit100` against Sculta `bdf8553`
  (raw trials in `results/stage1/trials.jsonl`).
- [Stage 2](results/stage2/summary.md): the same plus `views4`, rendered on Mesa
  lavapipe (CPU software Vulkan; no GPU on the build machine).
- [Stage 3](results/stage3/summary.md): adds `feedback` and `studio24`, the slot sweep,
  and the stage 3 look (PBR, shadows, MSAA) on `views4`, which made it slower on lavapipe.
- [Stage 4](results/stage4/summary.md): adds `plate20` with both boolean kernels. Manifold (the default) is 2.2x
  faster than Sculta on one thread; boolmesh is slower (0.82x).

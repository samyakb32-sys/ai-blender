# Stage 4 benchmark results

Run with:

```bash
cargo build --release -p engine3d-cli
cargo build --release -p engine3d-cli --features manifold --target-dir target/manifold
cargo build --release -p engine3d-cli --features manifold-parallel --target-dir target/manifold-par
export SCULTA_MCP_BIN=... SCULTA_COMMIT=bdf8553
python3 -m bench.e3bench.runner --engines candidate,candidate_manifold,sculta,blender_background \
  --cases box_glb,edit100,plate20 --samples 30 --warmups 5
python3 -m bench.e3bench.runner --engines candidate,candidate_manifold_par --cases box_glb,plate20 \
  --samples 30 --warmups 5
python3 -m bench.e3bench.runner --engines candidate_cached --cases plate20 --samples 30 --warmups 5
python3 -m bench.e3bench.runner --engines candidate --cases views4,feedback,studio24 --samples 10 --warmups 2
```

All trials are in [`trials.jsonl`](trials.jsonl).

Notes on these runs:

- Candidate: the stage 4 tree, committed right after this run (hence "dirty" below).
  `candidate` is the default build (boolmesh kernel). `candidate_manifold` uses the Manifold
  kernel on one thread; `candidate_manifold_par` uses Manifold with its bundled TBB thread
  pool (4 cores here).
- **Every candidate trial runs with `E3_GEOMETRY_CACHE=off`.** Otherwise the warm session
  repeats an identical boolean and gets a cache hit. `candidate_cached` shows that cache-hit
  number, for information only. It is not a comparison.
- plate20 passes only if every trial is closed, has genus 20, has the exact analytic volume
  (within 1e-4 relative) and keeps every vertex on the plate or a hole wall (within 1e-5 m).
  Both kernels and Sculta passed 30/30.
- Blender is not installed on this machine, so every Blender cell is N/A.
- Render cases ran on Mesa lavapipe (a CPU software Vulkan driver). They are here only to show
  that Stage 4 changed nothing there; they match Stage 3.
- The runner prints ratios only against `candidate`, so a ratio below 1 means the
  `candidate` (boolmesh) cell was the slower one.

## Results

### Sculta comparison (30 samples, 5 warmups)

Machine: Intel(R) Xeon(R) Processor x4, 16473128 kB, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39
Candidate commit: f48758c (dirty); Sculta: bdf8553

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| box_glb | cold_process | candidate | 30 | 30/30 | 1.44 | 1.59 | 5.1 |
| box_glb | cold_process | candidate_manifold | 30 | 30/30 | 1.85 | 1.92 | 6.8 |
| box_glb | cold_process | sculta | 30 | 30/30 | 1.45 | 1.54 | 5.0 |
| box_glb | warm_session | candidate | 30 | 30/30 | 0.13 | 0.16 | 4.9 |
| box_glb | warm_session | candidate_manifold | 30 | 30/30 | 0.13 | 0.23 | 6.6 |
| box_glb | warm_session | sculta | 30 | 30/30 | 0.13 | 0.23 | 4.9 |
| edit100 | cold_process | candidate | 30 | 30/30 | 9.58 | 11.25 | 7.3 |
| edit100 | cold_process | candidate_manifold | 30 | 30/30 | 10.05 | 11.62 | 8.9 |
| edit100 | cold_process | sculta | 30 | 30/30 | 50.03 | 52.87 | 8.0 |
| edit100 | warm_session | candidate | 30 | 30/30 | 11.85 | 12.66 | 7.0 |
| edit100 | warm_session | candidate_manifold | 30 | 30/30 | 11.97 | 12.35 | 8.4 |
| edit100 | warm_session | sculta | 30 | 30/30 | 51.84 | 54.06 | 8.1 |
| plate20 | cold_process | candidate | 30 | 30/30 | 37.60 | 38.43 | 9.8 |
| plate20 | cold_process | candidate_manifold | 30 | 30/30 | 15.84 | 16.52 | 10.3 |
| plate20 | cold_process | sculta | 30 | 30/30 | 30.90 | 31.71 | 7.6 |
| plate20 | warm_session | candidate | 30 | 30/30 | 34.60 | 35.04 | 10.4 |
| plate20 | warm_session | candidate_manifold | 30 | 30/30 | 13.04 | 13.58 | 10.8 |
| plate20 | warm_session | sculta | 30 | 30/30 | 28.85 | 29.36 | 8.3 |

### Manifold with threads (separate run, 30 samples, 5 warmups)

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| box_glb | cold_process | candidate | 30 | 30/30 | 1.31 | 1.34 | 5.1 |
| box_glb | cold_process | candidate_manifold_par | 30 | 30/30 | 1.80 | 1.90 | 7.1 |
| plate20 | cold_process | candidate | 30 | 30/30 | 37.22 | 37.73 | 9.8 |
| plate20 | cold_process | candidate_manifold_par | 30 | 30/30 | 12.64 | 13.18 | 12.5 |
| plate20 | warm_session | candidate | 30 | 30/30 | 34.39 | 34.87 | 10.4 |
| plate20 | warm_session | candidate_manifold_par | 30 | 30/30 | 9.81 | 10.31 | 13.0 |

### Cache hit, for information only

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| plate20 | cold_process | candidate_cached | 30 | 30/30 | 37.46 | 39.16 | 9.8 |
| plate20 | warm_session | candidate_cached | 30 | 30/30 | 1.53 | 1.76 | 9.9 |

### Render cases, candidate only (10 samples, 2 warmups, lavapipe)

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| views4 | cold_process | candidate | 10 | 10/10 | 140.15 | 145.82 | 161.2 |
| views4 | warm_session | candidate | 10 | 10/10 | 26.50 | 29.24 | 161.2 |
| feedback | cold_process | candidate | 10 | 10/10 | 362.22 | 373.43 | 144.2 |
| feedback | warm_session | candidate | 10 | 10/10 | 283.68 | 291.31 | 144.4 |
| studio24 | cold_process | candidate | 10 | 10/10 | 1121.43 | 1152.48 | 280.0 |
| studio24 | warm_session | candidate | 10 | 10/10 | 937.08 | 950.75 | 291.8 |

## Speed ratios (Sculta median / candidate median; every trial of both cells passed)

| case / mode | candidate (boolmesh) | candidate_manifold | candidate_manifold_par |
|---|---:|---:|---:|
| box_glb / cold | 1.0x | 0.8x | — |
| box_glb / warm | 1.0x | 1.0x | — |
| edit100 / cold | 5.2x | 5.0x | — |
| edit100 / warm | 4.4x | 4.3x | — |
| plate20 / cold | **0.82x (slower)** | **1.95x** | 2.4x\* |
| plate20 / warm | **0.83x (slower)** | **2.21x** | 2.9x\* |

\* Manifold-with-threads was measured in a separate run, not side by side with Sculta.
Its ratio is computed from Sculta's median in the first run, so it is indicative only.

## What this shows

- With the default kernel (boolmesh, pure Rust), plate20 is **slower than Sculta**: 34.6 ms
  warm against 28.9 ms. The kernel takes 31 ms of that.
- With Manifold the candidate is about 2x faster than Sculta on plate20 (13.0 ms warm on one
  thread, 9.8 ms with threads). The Manifold binary starts about 0.4 ms slower (box_glb cold).
- The Manifold kernel takes 8.9 ms of the 13 ms on one thread. About 4 ms is engine overhead
  around the boolean: building the mesh asset, hashing, topology and draw-mesh build.
  That overhead has not been optimised yet.
- With threads, Manifold produced the same scene hash and the same GLB bytes in 40 out of 40
  runs, identical to the single-thread build. Determinism held on this machine; it is not
  proven in general.
- The two kernels give different, equally valid triangulations, so their scene hashes differ.
  A scene's hash is only stable for a fixed kernel.

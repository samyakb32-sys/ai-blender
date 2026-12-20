# Stage 4 benchmark results

Run with:

```bash
cargo build --release -p engine3d-cli        # Manifold (default) + boolmesh
cargo build --release -p engine3d-cli --features manifold-parallel --target-dir target/manifold-par
export SCULTA_MCP_BIN=... SCULTA_COMMIT=bdf8553
python3 -m bench.e3bench.runner \
  --engines candidate,candidate_boolmesh,candidate_manifold_par,sculta,blender_background \
  --cases box_glb,edit100,plate20 --samples 30 --warmups 5
python3 -m bench.e3bench.runner --engines candidate_cached --cases plate20 --samples 30 --warmups 5
python3 -m bench.e3bench.runner --engines candidate --cases views4,feedback,studio24 --samples 10 --warmups 2
```

All trials are in [`trials.jsonl`](trials.jsonl).

Notes on these runs:

- Manifold has been the default boolean kernel since decision A4. `candidate` is the default build:
  Manifold on one thread, with libstdc++ linked statically (see "Process start" below).
  `candidate_boolmesh` is the same binary with `E3_CSG_KERNEL=boolmesh`, the pure-Rust kernel.
  `candidate_manifold_par` is Manifold with its bundled TBB thread pool (4 cores here).
- **Every candidate trial runs with `E3_GEOMETRY_CACHE=off`.** Otherwise the warm session
  repeats an identical boolean and gets a cache hit. `candidate_cached` shows that cache-hit
  number, for information only. It is not a comparison.
- plate20 passes only if every trial is closed, has genus 20, has the exact analytic volume
  (within 1e-4 relative) and keeps every vertex on the plate or a hole wall (within 1e-5 m).
  Every engine passed 30/30.
- Blender is not installed on this machine, so every Blender cell is N/A.
- The render cases are from the run before the kernel change, which did not touch rendering.
  They ran on Mesa lavapipe (CPU software Vulkan) and match Stage 3.
- The runner prints ratios as other engine / `candidate`, so above 1 means `candidate` was faster.

## Results

### Main run (30 samples, 5 warmups, engines interleaved)

Machine: Intel(R) Xeon(R) Processor x4, 16473128 kB, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39
Candidate commit: dac1834 (dirty); Sculta: bdf8553

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| box_glb | cold_process | candidate | 30 | 30/30 | 1.49 | 1.69 | 5.8 |
| box_glb | cold_process | candidate_boolmesh | 30 | 30/30 | 1.48 | 1.63 | 5.9 |
| box_glb | cold_process | candidate_manifold_par | 30 | 30/30 | 1.75 | 1.97 | 6.2 |
| box_glb | cold_process | sculta | 30 | 30/30 | 1.51 | 1.67 | 5.1 |
| box_glb | warm_session | candidate | 30 | 30/30 | 0.13 | 0.18 | 5.6 |
| box_glb | warm_session | candidate_boolmesh | 30 | 30/30 | 0.17 | 0.25 | 5.7 |
| box_glb | warm_session | candidate_manifold_par | 30 | 30/30 | 0.14 | 0.23 | 6.0 |
| box_glb | warm_session | sculta | 30 | 30/30 | 0.13 | 0.19 | 4.9 |
| edit100 | cold_process | candidate | 30 | 30/30 | 9.94 | 10.67 | 7.8 |
| edit100 | cold_process | candidate_boolmesh | 30 | 30/30 | 10.06 | 10.73 | 7.8 |
| edit100 | cold_process | candidate_manifold_par | 30 | 30/30 | 10.16 | 10.93 | 8.4 |
| edit100 | cold_process | sculta | 30 | 30/30 | 47.33 | 49.18 | 8.0 |
| edit100 | warm_session | candidate | 30 | 30/30 | 11.92 | 12.28 | 7.9 |
| edit100 | warm_session | candidate_boolmesh | 30 | 30/30 | 11.90 | 12.83 | 7.6 |
| edit100 | warm_session | candidate_manifold_par | 30 | 30/30 | 12.11 | 12.49 | 8.1 |
| edit100 | warm_session | sculta | 30 | 30/30 | 48.79 | 51.16 | 8.0 |
| plate20 | cold_process | candidate | 30 | 30/30 | 15.75 | 17.06 | 9.5 |
| plate20 | cold_process | candidate_boolmesh | 30 | 30/30 | 38.05 | 38.97 | 10.3 |
| plate20 | cold_process | candidate_manifold_par | 30 | 30/30 | 13.05 | 13.99 | 11.6 |
| plate20 | cold_process | sculta | 30 | 30/30 | 31.46 | 32.24 | 7.6 |
| plate20 | warm_session | candidate | 30 | 30/30 | 13.50 | 14.63 | 10.1 |
| plate20 | warm_session | candidate_boolmesh | 30 | 30/30 | 35.52 | 37.47 | 10.9 |
| plate20 | warm_session | candidate_manifold_par | 30 | 30/30 | 10.45 | 11.62 | 12.3 |
| plate20 | warm_session | sculta | 30 | 30/30 | 29.22 | 30.04 | 8.2 |

### Cache hit, for information only

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| plate20 | cold_process | candidate_cached | 30 | 30/30 | 15.57 | 16.54 | 9.5 |
| plate20 | warm_session | candidate_cached | 30 | 30/30 | 1.77 | 2.10 | 9.3 |

### Render cases, candidate only (10 samples, 2 warmups, lavapipe)

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| views4 | cold_process | candidate | 10 | 10/10 | 140.15 | 145.82 | 161.2 |
| views4 | warm_session | candidate | 10 | 10/10 | 26.50 | 29.24 | 161.2 |
| feedback | cold_process | candidate | 10 | 10/10 | 362.22 | 373.43 | 144.2 |
| feedback | warm_session | candidate | 10 | 10/10 | 283.68 | 291.31 | 144.4 |
| studio24 | cold_process | candidate | 10 | 10/10 | 1121.43 | 1152.48 | 280.0 |
| studio24 | warm_session | candidate | 10 | 10/10 | 937.08 | 950.75 | 291.8 |

## Speed ratios against Sculta (Sculta median / engine median; every trial of both passed)

| case / mode | candidate (Manifold) | candidate_boolmesh | candidate_manifold_par |
|---|---:|---:|---:|
| box_glb / cold | 1.0x | 1.0x | 0.86x |
| box_glb / warm | 1.0x | 0.76x | 0.93x |
| edit100 / cold | 4.8x | 4.7x | 4.7x |
| edit100 / warm | 4.1x | 4.1x | 4.0x |
| plate20 / cold | **2.0x** | 0.83x (slower) | 2.4x |
| plate20 / warm | **2.2x** | 0.82x (slower) | 2.8x |

The box_glb warm cells are about 0.13 ms, where differences of 0.01 to 0.04 ms are noise-level.

## What this shows

- With Manifold, engine3d is 2.0x (cold) and 2.2x (warm) faster than Sculta on plate20. With
  boolmesh it is slower than Sculta (0.82x).
- Manifold's threads take plate20 from 13.5 to 10.5 ms warm, but add about 0.25 ms to every
  process start (box_glb cold 1.75 against 1.49 ms). They stay opt-in.
- About 4 ms of the 13.5 ms is engine overhead around the boolean: building the mesh asset,
  hashing, topology and the draw-mesh build. Manifold itself takes about 9 ms. That overhead has
  not been optimised yet.
- With threads, Manifold gave the same scene hash and the same GLB bytes in 40 of 40 runs,
  identical to one thread. That held on this machine; it is not proven in general.
- The two kernels give different, equally valid triangulations, so their scene hashes differ.
  A scene's hash is only stable for a fixed kernel.

## Process start

Linking Manifold first cost about 0.3 ms per process start, because it loaded the shared
libstdc++ (box_glb cold went from 1.44 to 1.70 ms, slower than Sculta's 1.41 ms in that run).
`crates/cli/build.rs` now links libstdc++ statically on Linux (GNU), and `engine3d version` went
from 1.57 ms back to 1.23 ms, the same as the pure-Rust build. Set `E3_DYNAMIC_LIBSTDCXX=1` at
build time to keep the shared library.

The run before decision A4 (boolmesh default, Manifold as a separate build) gave the same
picture: plate20 warm boolmesh 34.6 ms, Manifold 13.0 ms, Sculta 28.9 ms.

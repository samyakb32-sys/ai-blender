# Stage 2 benchmark results

Run with:

```bash
cargo build --release -p engine3d-cli
SCULTA_MCP_BIN=... python3 -m bench.e3bench.runner --cases box_glb,edit100,views4 --samples 30 --warmups 5
```

Notes on this run:

- Candidate: the stage 2 tree (committed right after this run, hence "dirty" below).
  Sculta: commit `bdf8553`, the same build as stage 1 (`SCULTA_COMMIT` was not set, so
  the table header says "unknown").
- **Rendering ran on Mesa lavapipe (llvmpipe, LLVM 20), a CPU software Vulkan driver.**
  The machine has no GPU. Render times on a real GPU will differ; they have not been
  measured. The 112 MB RSS of the render cells is mostly lavapipe's LLVM JIT.
- `views4` cold includes process start and creating the GPU device. Warm reuses both.
- `views4` deviates from the design: four 512 x 512 PNGs instead of one tiled
  1024 x 1024 image (same pixel count). Checks: PNG dimensions; silhouette (box on
  screen, not clipped, filling at least half its projected bounds); projection (exact
  pinhole width of the front face, centred bounds for the three axis views).
- No speed ratio for `views4`: Sculta's renderer is unlit orthographic CPU
  rasterization, which is not the same work. Blender was not available.

Machine: Intel(R) Xeon(R) Processor x4, 16473128 kB, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39
Candidate commit: 3ce645f (dirty); Sculta: unknown

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| box_glb | cold_process | candidate | 30 | 30/30 | 1.27 | 1.35 | 4.4 |
| box_glb | cold_process | sculta | 30 | 30/30 | 1.32 | 1.43 | 5.0 |
| box_glb | warm_session | candidate | 30 | 30/30 | 0.10 | 0.14 | 4.3 |
| box_glb | warm_session | sculta | 30 | 30/30 | 0.11 | 0.14 | 5.0 |
| edit100 | cold_process | candidate | 30 | 30/30 | 9.36 | 9.82 | 6.4 |
| edit100 | cold_process | sculta | 30 | 30/30 | 46.34 | 49.43 | 7.9 |
| edit100 | warm_session | candidate | 30 | 30/30 | 11.41 | 11.78 | 6.3 |
| edit100 | warm_session | sculta | 30 | 30/30 | 47.54 | 48.30 | 7.8 |
| views4 | cold_process | candidate | 30 | 30/30 | 62.55 | 65.59 | 112.2 |
| views4 | warm_session | candidate | 30 | 30/30 | 13.10 | 14.53 | 112.2 |

Speed ratio = baseline median / candidate median, only where every trial of both cells passed:

- box_glb / cold_process: sculta 1.32 ms vs candidate 1.27 ms -> **1.0x**
- box_glb / warm_session: sculta 0.11 ms vs candidate 0.10 ms -> **1.1x**
- edit100 / cold_process: sculta 46.34 ms vs candidate 9.36 ms -> **4.9x**
- edit100 / warm_session: sculta 47.54 ms vs candidate 11.41 ms -> **4.2x**

Not available (N/A, no numbers):

- blender_background: Blender not installed; set BLENDER_BIN to run this baseline
- sculta / views4 / cold_process: not equal work: Sculta's renderer is an unlit orthographic CPU silhouette rasterizer, the candidate renders lit perspective views on the GPU
- sculta / views4 / warm_session: not equal work: Sculta's renderer is an unlit orthographic CPU silhouette rasterizer, the candidate renders lit perspective views on the GPU

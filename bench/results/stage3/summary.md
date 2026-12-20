# Stage 3 benchmark results

Run with:

```bash
cargo build --release -p engine3d-cli
export SCULTA_MCP_BIN=... SCULTA_COMMIT=bdf8553
python3 -m bench.e3bench.runner --engines candidate,sculta,blender_background \
  --cases box_glb,edit100,views4,feedback --samples 30 --warmups 5
python3 -m bench.e3bench.runner --engines candidate,sculta --cases studio24 --samples 10 --warmups 2
python3 -m bench.e3bench.runner --engines candidate_s1,candidate_s2,candidate_s3,candidate_s4 \
  --cases studio24,feedback --modes warm_session --samples 10 --warmups 2
```

All trials are in [`trials.jsonl`](trials.jsonl).

Notes on these runs:

- Candidate: the stage 3 tree (committed right after this run, hence "dirty" below), with
  3 render slots, the default at the time. After the slot sweep below the default became 2.
- **Rendering ran on Mesa lavapipe (llvmpipe), a CPU software Vulkan driver.** The machine
  has no GPU. Render times on a real GPU have not been measured and will differ; lavapipe's
  LLVM JIT accounts for most of the render cells' memory.
- Blender is not installed on this machine, so every Blender cell is N/A.
- Sculta cells are N/A for every render case: its preview renderer is unlit and has no
  shadows, textures or exposure, so it cannot do the same work. Only `box_glb` and
  `edit100` have ratios.

## Results

### Sculta comparison cases and `views4`, `feedback` (30 samples, 5 warmups)

Machine: Intel(R) Xeon(R) Processor x4, 16473128 kB, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39
Candidate commit: 21db7e2 (dirty); Sculta: bdf8553

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| box_glb | cold_process | candidate | 30 | 30/30 | 1.32 | 1.40 | 4.6 |
| box_glb | cold_process | sculta | 30 | 30/30 | 1.35 | 1.43 | 4.9 |
| box_glb | warm_session | candidate | 30 | 30/30 | 0.11 | 0.14 | 4.6 |
| box_glb | warm_session | sculta | 30 | 30/30 | 0.11 | 0.16 | 4.8 |
| edit100 | cold_process | candidate | 30 | 30/30 | 9.46 | 9.87 | 6.6 |
| edit100 | cold_process | sculta | 30 | 30/30 | 49.45 | 51.23 | 7.9 |
| edit100 | warm_session | candidate | 30 | 30/30 | 11.58 | 11.87 | 6.5 |
| edit100 | warm_session | sculta | 30 | 30/30 | 51.12 | 52.60 | 7.9 |
| feedback | cold_process | candidate | 30 | 30/30 | 362.84 | 378.54 | 145.6 |
| feedback | warm_session | candidate | 30 | 30/30 | 281.89 | 296.61 | 146.4 |
| views4 | cold_process | candidate | 30 | 30/30 | 137.82 | 144.55 | 178.4 |
| views4 | warm_session | candidate | 30 | 30/30 | 23.45 | 26.58 | 180.3 |

Speed ratio = baseline median / candidate median, only where every trial of both cells passed:

- box_glb / cold_process: sculta 1.35 ms vs candidate 1.32 ms -> **1.0x**
- box_glb / warm_session: sculta 0.11 ms vs candidate 0.11 ms -> **1.1x**
- edit100 / cold_process: sculta 49.45 ms vs candidate 9.46 ms -> **5.2x**
- edit100 / warm_session: sculta 51.12 ms vs candidate 11.58 ms -> **4.4x**

Not available (N/A, no numbers):

- blender_background: Blender not installed; set BLENDER_BIN to run this baseline
- sculta / views4 / cold_process: not equal work: Sculta's renderer is an unlit orthographic CPU silhouette rasterizer, the candidate renders lit perspective views on the GPU
- sculta / views4 / warm_session: not equal work: Sculta's renderer is an unlit orthographic CPU silhouette rasterizer, the candidate renders lit perspective views on the GPU
- sculta / feedback / cold_process: not equal work: Sculta's preview renderer has no lighting, so a roughness edit cannot change its image
- sculta / feedback / warm_session: not equal work: Sculta's preview renderer has no lighting, so a roughness edit cannot change its image

**`views4` is slower than in stage 2** (cold 62.6 → 137.8 ms, warm 13.1 → 23.5 ms on
lavapipe). Each view now does more work: 4x MSAA colour plus a separate 1x ID/depth pass,
a 2048² shadow map, PBR shading with the studio environment, and more pipelines to compile
on a cold start. This is the expected cost of the stage 3 look on a CPU rasterizer; the
time has not been broken down per feature yet, and it has not been measured on a GPU.

`feedback` (design case): 20 sequential edit-then-render steps alternating roughness 0.2
and 0.8 on a 512² view. Checks: each image differs from the previous one and equals the one
two steps back; only the material changes (`updated == ["paint"]`, `mesh_uploads == 0` after
the first step); revisions are in order. 282 ms warm for 20 round trips is 14 ms per
edit + render + PNG on lavapipe.

### `studio24` (10 samples, 2 warmups)

Machine: Intel(R) Xeon(R) Processor x4, 16473128 kB, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39
Candidate commit: 21db7e2 (dirty); Sculta: bdf8553

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| studio24 | cold_process | candidate | 10 | 10/10 | 1200.83 | 1236.13 | 347.7 |
| studio24 | warm_session | candidate | 10 | 10/10 | 1027.51 | 1053.56 | 355.8 |

Speed ratio = baseline median / candidate median, only where every trial of both cells passed:

- none

Not available (N/A, no numbers):

- sculta / studio24 / cold_process: not equal work: Sculta has no shadows, textures in renders or physical exposure
- sculta / studio24 / warm_session: not equal work: Sculta has no shadows, textures in renders or physical exposure

`studio24`: 24 turntable cameras at 1024², a textured floor and product (64² checker PNG
generated by the harness), a shadowing key light, EV100 11.5. Checks: every camera present,
the texture uploaded or cache-hit exactly once per request, the shadow map drawn or reused
exactly once per request, image dimensions. **Deviation from the design:** the design asks
for an HDR environment; this uses the built-in analytic studio environment (REVIEW.md B15).
That is about 43 ms per 1024² view (cold) on lavapipe.

### Slot sweep (warm session, 10 samples, 2 warmups)

`candidate_s1..s4` are the candidate with `E3_RENDER_SLOTS=1..4`. They are compared only
with each other, never with another engine.

Machine: Intel(R) Xeon(R) Processor x4, 16473128 kB, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39
Candidate commit: 21db7e2 (dirty); Sculta: bdf8553

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| feedback | warm_session | candidate_s1 | 10 | 10/10 | 260.89 | 291.09 | 145.5 |
| feedback | warm_session | candidate_s2 | 10 | 10/10 | 273.14 | 282.61 | 146.3 |
| feedback | warm_session | candidate_s3 | 10 | 10/10 | 271.02 | 296.52 | 146.4 |
| feedback | warm_session | candidate_s4 | 10 | 10/10 | 271.57 | 321.67 | 146.3 |
| studio24 | warm_session | candidate_s1 | 10 | 10/10 | 1133.08 | 1142.98 | 226.2 |
| studio24 | warm_session | candidate_s2 | 10 | 10/10 | 969.69 | 1017.89 | 292.1 |
| studio24 | warm_session | candidate_s3 | 10 | 10/10 | 989.68 | 1007.68 | 360.6 |
| studio24 | warm_session | candidate_s4 | 10 | 10/10 | 999.27 | 1026.49 | 424.1 |

Speed ratio = baseline median / candidate median, only where every trial of both cells passed:

- none

- `studio24`: 2 slots are 14% faster than 1 (970 vs 1133 ms). 3 and 4 slots are no faster
  than 2 (within noise) and use 68 MB and 132 MB more memory. The default is now 2.
- `feedback` renders one view per request, so slots cannot overlap anything; the
  differences there are noise.

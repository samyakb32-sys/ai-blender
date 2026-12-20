# Stage 6 benchmark results: first Blender baseline

Run with:

```bash
cargo build --release -p engine3d-cli
python3 -m bench.e3bench.runner --engines candidate,blender_background \
  --cases box_glb,edit100,plate20,skin120 --samples 30 --warmups 5
```

All trials are in [`trials.jsonl`](trials.jsonl). Blender 4.0.2 (Ubuntu 24.04 package),
`blender -b --factory-startup -noaudio` running `bench/e3bench/blender_worker.py`.
Sculta was not part of this run: its binary was not set up in this session. Earlier Sculta
numbers are in the stage 1 to 4 results.

How to read the Blender numbers:

- **Cold process** is dominated by Blender's start-up (about 0.45 s to load and register
  add-ons before the task runs). It is the fair number for "launch a tool per edit", but
  it says little about Blender's modelling speed.
- **`edit100` warm is not equal work, and favours Blender.** Blender moves the object with a
  direct property write and a view-layer update. engine3d runs each step as a validated
  transaction with history, a new revision, a scene hash and an inspect response over
  JSON. Even so, engine3d is 1.8x faster. A direct-API comparison would need an engine3d
  path without the protocol, which this benchmark does not measure.
- **`plate20`**: Blender's boolean modifier with the EXACT solver against engine3d's
  Manifold kernel. Both outputs pass the same checks (genus 20, watertight, exact volume,
  every vertex on the analytic surface).
- **`skin120` has no ratio.** Blender renders the frames with Workbench on Mesa llvmpipe (OpenGL
  on the CPU), and engine3d with its own renderer on lavapipe (Vulkan on the CPU), so the
  renderers differ. Blender also fails `joint_pose` in every trial: at frame 60 its elbow quaternion is
  off by about 1.6e-4 (tolerance 1e-6). Its glTF importer interpolates quaternion components
  linearly instead of slerping, and stores float32. Frame count and deformed landmarks
  pass (0.44 px, the same as engine3d). The time is shown for information only.
- `views4`, `feedback` and `studio24` have no Blender adapter (see `bench/README.md`).
- Neither engine used a hardware GPU. The machine has none.

## Results (30 samples, 5 warmups)

Machine: Intel(R) Xeon(R) Processor x4, 16473128 kB, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39
Candidate commit: 509b5bc plus the uncommitted Stage 6 changes (committed next as the Stage 6 commit)

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| box_glb | cold_process | blender_background | 30 | 30/30 | 482.90 | 494.94 | 217.8 |
| box_glb | cold_process | candidate | 30 | 30/30 | 1.66 | 1.83 | 5.5 |
| box_glb | warm_session | blender_background | 30 | 30/30 | 29.87 | 30.78 | 214.4 |
| box_glb | warm_session | candidate | 30 | 30/30 | 0.27 | 0.34 | 5.3 |
| edit100 | cold_process | blender_background | 30 | 30/30 | 500.63 | 513.23 | 220.5 |
| edit100 | cold_process | candidate | 30 | 30/30 | 9.85 | 10.37 | 7.6 |
| edit100 | warm_session | blender_background | 30 | 30/30 | 22.18 | 43.03 | 220.0 |
| edit100 | warm_session | candidate | 30 | 30/30 | 12.18 | 12.55 | 7.5 |
| plate20 | cold_process | blender_background | 30 | 30/30 | 655.67 | 675.74 | 254.0 |
| plate20 | cold_process | candidate | 30 | 30/30 | 15.51 | 17.56 | 9.1 |
| plate20 | warm_session | blender_background | 30 | 30/30 | 170.18 | 184.79 | 301.2 |
| plate20 | warm_session | candidate | 30 | 30/30 | 12.99 | 13.57 | 9.9 |
| skin120 | cold_process | blender_background | 30 | 0/30 | 16326.40 | 16756.57 | 406.4 |
| skin120 | cold_process | candidate | 30 | 30/30 | 1401.15 | 1479.85 | 170.2 |
| skin120 | warm_session | blender_background | 30 | 0/30 | 15839.48 | 16060.82 | 408.1 |
| skin120 | warm_session | candidate | 30 | 30/30 | 1287.98 | 1328.46 | 174.3 |

Speed ratio = baseline median / candidate median, only where every trial of both cells passed:

- box_glb / cold_process: blender_background 482.90 ms vs candidate 1.66 ms -> **291.2x**
- box_glb / warm_session: blender_background 29.87 ms vs candidate 0.27 ms -> **108.8x**
- edit100 / cold_process: blender_background 500.63 ms vs candidate 9.85 ms -> **50.9x**
- edit100 / warm_session: blender_background 22.18 ms vs candidate 12.18 ms -> **1.8x**
- plate20 / cold_process: blender_background 655.67 ms vs candidate 15.51 ms -> **42.3x**
- plate20 / warm_session: blender_background 170.18 ms vs candidate 12.99 ms -> **13.1x**

Verification failures (excluded from ratios):

- blender_background skin120 cold_process: 30 failed; checks failed ['joint_pose']; error None
- blender_background skin120 warm_session: 30 failed; checks failed ['joint_pose']; error None

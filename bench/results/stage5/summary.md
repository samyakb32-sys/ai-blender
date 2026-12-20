# Stage 5 benchmark results

Run with:

```bash
cargo build --release -p engine3d-cli
python3 -m bench.e3bench.runner --engines candidate,sculta,blender_background \
  --cases skin120 --samples 30 --warmups 5
```

All trials are in [`trials.jsonl`](trials.jsonl).

Notes on this run:

- `skin120` is described in [`../../README.md`](../../README.md). Every trial passed all three
  checks (`frame_count`, `joint_pose`, `deformed_landmarks`). The CPU-deformed silhouette
  matched the object-ID mask within 0.44 px at frames 0, 60 and 119.
- The time covers: importing the GLB, 120 colour frames at 512² with one shadow map per
  frame, 3 object-ID frames, 3 inspects, and writing 123 PNGs. That is about 12 ms per
  frame.
- **Rendering ran on Mesa lavapipe** (software Vulkan on the CPU). The machine has no GPU.
  These numbers say nothing about GPU speed.
- Sculta has no animation, rigging or skinning (out of scope in its roadmap), so it cannot do
  this case. Its binary was also not set up in this session. Blender is not installed. So
  there is no ratio and no speed claim for this case.

## Results (30 samples, 5 warmups)

Machine: Intel(R) Xeon(R) Processor x4, 16473128 kB, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39
Candidate commit: 5c59532 plus the uncommitted Stage 5 changes (committed next as the Stage 5 commit)

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| skin120 | cold_process | candidate | 30 | 30/30 | 1552.75 | 1592.09 | 171.0 |
| skin120 | warm_session | candidate | 30 | 30/30 | 1422.20 | 1471.38 | 175.5 |

Not available (N/A, no numbers):

- sculta: no animation or skinning; `SCULTA_MCP_BIN` was not set in this session either
- blender_background: Blender not installed

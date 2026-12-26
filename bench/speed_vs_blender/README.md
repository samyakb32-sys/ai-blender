# Speed against Blender

The same jobs in both programs, on the same machine, one at a time, in one running session each: what an
agent waits for after it has asked for something.

```bash
python -m venv bpyenv && bpyenv/bin/pip install bpy     # Blender's own package; needs the Python it names
python bench/speed_vs_blender/run.py --engine target/release/engine3d --blender bpyenv/bin/python --out /tmp/speed --noise
```

Measured with Blender 5.3.1 (raw times in [`../results/speed_vs_blender`](../results/speed_vs_blender/results.json)):

| Job | engine3d | Blender | |
|---|---|---|---|
| kitchen: open the scene | 0.18 s | 0.18 s | about even |
| kitchen: first quick picture | 1.26 s | 4.71 s | 3.7x faster |
| kitchen: change one thing, quick picture | 0.10 s | 5.29 s | 55.6x faster |
| kitchen: the same with bounced light and traced shadows (`high`; Eevee as above) | 1.80 s | 5.29 s | 2.9x faster |
| kitchen: change one thing, path traced, 32 samples, noise removed | 5.87 s | 9.59 s | 1.6x faster |
| 2000 objects: open the scene | 0.01 s | 0.24 s | 18.3x faster |
| 2000 objects: first quick picture | 2.41 s | 13.35 s | 5.5x faster |
| 2000 objects: change one thing, quick picture | 1.08 s | 11.71 s | 10.8x faster |
| 2000 objects: the same with bounced light and traced shadows (`high`; Eevee as above) | 6.31 s | 11.71 s | 1.9x faster |
| 2000 objects: change one thing, path traced, 32 samples, noise removed | 9.20 s | 6.19 s | 1.5x slower |
| tower of 39 blocks, 60 frames | 0.09 s | 0.18 s | 2.0x faster |
| cloth 60 x 60, 60 frames, folds touch | 5.49 s | 12.67 s | 2.3x faster |
| cloth 60 x 60, 60 frames, folds pass through each other in Blender | 5.49 s | 4.07 s | 1.3x slower |

| Scene | Samples | engine3d | its error | Cycles | its error |
|---|---|---|---|---|---|
| kitchen | 4 | 1.2 s | 3.88 | 1.3 s | 2.83 |
| kitchen | 8 | 1.9 s | 2.92 | 2.6 s | 2.51 |
| kitchen | 16 | 3.2 s | 2.22 | 4.9 s | 2.31 |
| kitchen | 32 | 6.0 s | 1.71 | 9.7 s | 2.11 |
| kitchen | 64 |  |  | 19.0 s | 1.96 |
| kitchen | 128 |  |  | 37.7 s | 1.84 |
| 2000 objects | 4 | 2.7 s | 3.77 | 1.0 s | 2.96 |
| 2000 objects | 8 | 3.6 s | 2.62 | 1.8 s | 2.26 |
| 2000 objects | 16 | 5.5 s | 1.92 | 3.2 s | 1.74 |
| 2000 objects | 32 | 9.1 s | 1.41 | 6.1 s | 1.36 |
| 2000 objects | 64 |  |  | 11.8 s | 1.07 |
| 2000 objects | 128 |  |  | 23.2 s | 0.85 |

"Its error" is how settled a picture is: the root mean square distance, in levels of 255, from a very long
render by the same program (1024 samples), both made equally bright. It does not say which program is right.

## What this says

- An agent that changes something and looks again waits far less here: quick pictures are where the biggest gap is.
- Path traced, it depends. For a clean picture of the kitchen engine3d needs 6 s where Cycles is not there after 38 s
  (its noise remover also smooths what belongs in the picture, which more samples cure slowly). For a rough one Cycles is
  ahead: 4 samples and its noise remover, trained on many pictures, do better than 8 samples here.
- **With thousands of objects Cycles path traces one and a half times as fast** (it was more than twice before the ray tree
  here was made to test eight boxes at once): engine3d spends nearly 2 s before its first sample.
- Blender's cloth is faster as long as it may pass through itself, which is how Blender sets it up. engine3d's never may.

## What is the same, and what is not

- Machine: 4 cores, no graphics card. Both programs draw on the processor (llvmpipe, Cycles on CPU). **With a real
  graphics card all of these numbers change**, most of all Eevee's, which is made for one. That is not measured.
- Blender opens a GLB made by engine3d, so shapes, materials, lamps and camera are the same. Exposure, sky and sun are only
  roughly the same; for the errors Blender's exposure is set so that both pictures are equally bright.
- Quick pictures: `standard` against Eevee with 16 samples, both without bounced light. `high` has bounced light, traced
  shadows and reflections, so it does more than the Eevee beside it.
- Cycles has even sampling and OpenImageDenoise. engine3d spreads its samples to where the noise is, takes the noise out
  with a filter of its own, and lets paths end in stored light. The long renders of Cycles are without noise removal.
- Falling blocks and cloth: the same shapes, frames and frame rate, but other solvers, so the motion differs in detail.
- The time an agent spends writing the request is not in here: see
  [`../results/quality_vs_blender`](../results/quality_vs_blender/summary.md) for that.

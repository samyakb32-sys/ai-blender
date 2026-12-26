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
| kitchen: open the scene | 0.18 s | 0.17 s | about even |
| kitchen: first quick picture | 1.23 s | 4.55 s | 3.7x faster |
| kitchen: change one thing, quick picture | 0.10 s | 5.18 s | 53.6x faster |
| kitchen: the same with bounced light and traced shadows (`high`; Eevee as above) | 1.89 s | 5.18 s | 2.7x faster |
| kitchen: change one thing, path traced, 32 samples, noise removed | 7.62 s | 9.29 s | 1.2x faster |
| 2000 objects: open the scene | 0.01 s | 0.21 s | 17.6x faster |
| 2000 objects: first quick picture | 2.31 s | 12.92 s | 5.6x faster |
| 2000 objects: change one thing, quick picture | 1.04 s | 11.50 s | 11.1x faster |
| 2000 objects: the same with bounced light and traced shadows (`high`; Eevee as above) | 6.93 s | 11.50 s | 1.7x faster |
| 2000 objects: change one thing, path traced, 32 samples, noise removed | 13.50 s | 6.10 s | 2.2x slower |
| tower of 39 blocks, 60 frames | 0.09 s | 0.18 s | 1.9x faster |
| cloth 60 x 60, 60 frames, folds touch | 5.30 s | 12.38 s | 2.3x faster |
| cloth 60 x 60, 60 frames, folds pass through each other in Blender | 5.30 s | 3.97 s | 1.3x slower |

| Scene | Samples | engine3d | its error | Cycles | its error |
|---|---|---|---|---|---|
| kitchen | 4 | 1.8 s | 3.91 | 1.3 s | 2.83 |
| kitchen | 8 | 2.7 s | 2.93 | 2.5 s | 2.51 |
| kitchen | 16 | 4.3 s | 2.23 | 4.7 s | 2.31 |
| kitchen | 32 | 7.6 s | 1.71 | 9.3 s | 2.11 |
| kitchen | 64 |  |  | 18.4 s | 1.96 |
| kitchen | 128 |  |  | 36.1 s | 1.84 |
| 2000 objects | 4 | 5.3 s | 3.78 | 1.0 s | 2.96 |
| 2000 objects | 8 | 6.5 s | 2.62 | 1.7 s | 2.26 |
| 2000 objects | 16 | 8.7 s | 1.92 | 3.2 s | 1.74 |
| 2000 objects | 32 | 13.3 s | 1.41 | 6.1 s | 1.36 |
| 2000 objects | 64 |  |  | 11.7 s | 1.07 |
| 2000 objects | 128 |  |  | 22.9 s | 0.85 |

"Its error" is how settled a picture is: the root mean square distance, in levels of 255, from a very long
render by the same program (1024 samples), both made equally bright. It does not say which program is right.

## What this says

- An agent that changes something and looks again waits far less here: quick pictures are where the biggest gap is.
- Path traced, it depends. For a clean picture of the kitchen engine3d needs 8 s where Cycles is not there after 36 s.
  (its noise remover also smooths what belongs in the picture, which more samples cure slowly). For a rough one Cycles is about twice as fast: 4 samples and its noise remover, trained on many pictures, do better
  than 8 samples here.
- **With thousands of objects Cycles path traces more than twice as fast**: engine3d spends about 4 s before its first sample.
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

# Speed against Blender

The same jobs in both programs, on the same machine, one at a time, in one running session each: what an
agent waits for after it has asked for something.

```bash
python -m venv bpyenv && bpyenv/bin/pip install bpy     # Blender's own package; needs the Python it names
python scripts/build_fast.py                            # builds target/fast/engine3d as the released programs are, about 25 minutes
python bench/speed_vs_blender/run.py --engine target/fast/engine3d --blender bpyenv/bin/python --out /tmp/speed --noise
```

Measured with Blender 5.3.1 (raw times in [`../results/speed_vs_blender`](../results/speed_vs_blender/results.json)):

| Job | engine3d | Blender | |
|---|---|---|---|
| kitchen: open the scene | 0.17 s | 0.17 s | about even |
| kitchen: first quick picture | 1.19 s | 4.42 s | 3.7x faster |
| kitchen: change one thing, quick picture | 0.13 s | 5.07 s | 38.8x faster |
| kitchen: the same with bounced light and traced shadows (`high`; Eevee as above) | 2.05 s | 5.07 s | 2.5x faster |
| kitchen: change one thing, path traced, 32 samples, noise removed | 4.66 s | 9.38 s | 2.0x faster |
| 2000 objects: open the scene | 0.01 s | 0.21 s | 19.7x faster |
| 2000 objects: first quick picture | 2.23 s | 12.65 s | 5.7x faster |
| 2000 objects: change one thing, quick picture | 1.08 s | 11.28 s | 10.4x faster |
| 2000 objects: the same with bounced light and traced shadows (`high`; Eevee as above) | 7.41 s | 11.28 s | 1.5x faster |
| 2000 objects: change one thing, path traced, 32 samples, noise removed | 6.46 s | 6.10 s | about even |
| tower of 39 blocks, 60 frames | 0.08 s | 0.17 s | 2.1x faster |
| cloth 60 x 60, 60 frames, folds touch | 4.78 s | 12.47 s | 2.6x faster |
| cloth 60 x 60, 60 frames, folds pass through each other in Blender | 4.78 s | 4.05 s | 1.2x slower |

| Scene | Samples | engine3d | its error | Cycles | its error |
|---|---|---|---|---|---|
| kitchen | 4 | 1.0 s | 4.01 | 1.3 s | 2.96 |
| kitchen | 8 | 1.5 s | 3.02 | 2.4 s | 2.63 |
| kitchen | 16 | 2.6 s | 2.29 | 4.7 s | 2.42 |
| kitchen | 32 | 4.6 s | 1.76 | 9.2 s | 2.21 |
| kitchen | 64 |  |  | 18.3 s | 2.05 |
| kitchen | 128 |  |  | 36.2 s | 1.93 |
| 2000 objects | 4 | 1.7 s | 3.76 | 1.0 s | 2.96 |
| 2000 objects | 8 | 2.4 s | 2.61 | 1.8 s | 2.26 |
| 2000 objects | 16 | 3.8 s | 1.91 | 3.2 s | 1.74 |
| 2000 objects | 32 | 6.6 s | 1.41 | 6.1 s | 1.36 |
| 2000 objects | 64 |  |  | 11.9 s | 1.07 |
| 2000 objects | 128 |  |  | 23.1 s | 0.85 |

"Its error" is how settled a picture is: the root mean square distance, in levels of 255, from a very long
render by the same program (1024 samples), both made equally bright. It does not say which program is right.

## What this says

- An agent that changes something and looks again waits far less here: quick pictures are where the biggest gap is.
- Path traced, it depends. For a clean picture of the kitchen engine3d needs 5 s where Cycles is not there after 36 s
  (its noise remover also smooths what belongs in the picture, which more samples cure slowly). For a rough one Cycles is
  ahead: 4 samples and its noise remover, trained on many pictures, do better than 8 samples here.
- **With thousands of objects both path trace about as fast**, Cycles a little faster: 6.5 s against 6.1 s (it was
  1.5x faster before). For a rough picture of 4 samples it is still ahead, 1.0 s against 1.7 s.
- The numbers are of the program that `scripts/build_fast.py` makes, which is what is released: the compiler first watches
  it work and then builds it again for that. A plain `cargo build --release` is slower at path tracing.
- `high` with thousands of objects takes longer than when this was last measured (6.3 s then).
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

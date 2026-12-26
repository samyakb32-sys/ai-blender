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
| `blender_background` | `BLENDER_BIN` | `blender -b --factory-startup` running `bench/e3bench/blender_worker.py` (one task per stdin line). Verified with Blender 4.0.2; rendering needs `libegl1` (Workbench falls back to surfaceless EGL on Mesa llvmpipe) |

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

Cases implemented so far: `box_glb`, `edit100`, `views4`, `feedback`, `studio24`, `plate20`, `skin120`.
Sculta is N/A for the three render cases because its renderer does different work (unlit,
no shadows, textures or exposure). `views4` renders four 512 x 512 PNGs instead of the
design's one tiled 1024 x 1024 image (same pixel count). `studio24` uses the built-in
studio environment instead of an HDR file, and a 64² checker PNG that the harness writes
into the working directory (`cases.prepare`).

`skin120` imports a two-joint skinned tube GLB and renders frames 0 to 119 at 512 x 512 to
PNGs, with a floor and a shadowing light. The harness writes the GLB itself with numpy
(`cases.skin120_glb`), not with the engine's exporter: a 16 x 21-ring tube, weights blended
over the elbow, one LINEAR rotation channel bending the elbow 0 to 90 degrees about Z. The
checks: `frame_count` (120 PNGs of 512²), `joint_pose` (the elbow's world rotation at frames
0, 60 and 119, within 1e-6), `deformed_landmarks` (the mesh is deformed on the CPU with
linear blend skinning in numpy, projected through the same pinhole camera; its silhouette
bounds must match the object-ID mask within 1.5 px, and a forearm point must land on the
arm). The engine also renders the object-ID pass at those three frames and inspects the
elbow, in the same request and inside the timer. Sculta is N/A: animation and rigging are
out of its scope.

Blender runs `box_glb`, `edit100`, `plate20` and `skin120`:

- `edit100` moves the object with direct bpy property edits and reads bounds after a view-layer update. There are
  no transactions, history or inspect protocol, so Blender does less work per step than the engine.
- `plate20` uses Blender's boolean modifier with the EXACT solver (one cutter object holding the 20 cylinders),
  then applies it.
- `skin120` imports the same GLB with Blender's glTF importer (frame rate set first), renders 120 frames with
  Workbench (shadows on, default anti-aliasing, a floor and a sun), and renders three flat white-on-black masks
  as the object-ID stand-in. It reads the elbow pose from the pose bone with the bone-axis correction removed.
  Blender does not slerp imported quaternion keys and stores float32, so `joint_pose` fails at frame 60 by about
  1.6e-4 against the 1e-6 tolerance. No ratio is claimed, and the time is shown for information.
- `views4`, `feedback` and `studio24` are N/A for Blender. Their checks need per-object projected bounds or a
  matched PBR setup.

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

Agent tokens: `python3 -m bench.e3bench.tokens` replays MCP sessions with `detail: "full"`
and the default `"brief"`, and reports the tool listing, requests, results and image tokens
(text estimated at 4 characters per token; images by pixel area). See
[`results/stage6/tokens.md`](results/stage6/tokens.md).

Agent tasks: `python3 -m bench.e3bench.agent` runs eight tasks over MCP (a table, a drilled
plate, coloured cubes, a turntable, camera framing from renders, a skinned bending arm,
placing an object found by inspection, a GLB round trip). Each task has a prompt, a setup, a
reference solution and a checker that verifies the final scene with inspect, render or an
export, to millimetre or one-degree tolerances. It records per episode: solved or not, tool
calls, failed calls (`isError`), turns, tokens and wall time, for `--detail brief` and
`full` (the harness forces the mode and hides the argument from the agent).

- `--selftest`: every checker must reject the scene as setup leaves it.
- `--agent scripted` (default): replays the reference solutions. No network or key; token
  figures are chars/4 estimates, marked `~`. This is the offline check, also run by
  `python3 -m pytest bench/tests` (which drives the live loop with a fake API client too).
- `--agent claude`: Claude through the Messages API, real token counts from API usage.
  Needs `pip install anthropic` and credentials (`ant auth login`, or set
  `ANTHROPIC_API_KEY`). Defaults: model `claude-opus-5-5`, adaptive thinking, effort
  `medium` (`--model`, `--effort`), at most 30 turns per task, prompt caching on, and
  server-side refusal fallback (`fallbacks: "default"`; an episode that fell back is marked
  `fallback`). Each live run is billed to that account.

    python3 -m bench.e3bench.agent --agent claude --detail brief,full --trials 3 --out results/agent

- `session start|call|finish`: one command per tool call, for an agent outside this
  process (a Claude Code subagent, a person at a shell). Each command starts a fresh
  server and replays the setup and earlier calls (the engine is deterministic, so
  revisions and artifact IDs match), prints the result, saves previews as PNG files, and
  logs the call; `finish` runs the checker and appends the episode.

      python3 -m bench.e3bench.agent session start framing --detail brief --dir /tmp/s
      python3 -m bench.e3bench.agent session call --dir /tmp/s render '{"scene":"task","camera":"cam"}'
      python3 -m bench.e3bench.agent session finish --dir /tmp/s --out results/agent

Episodes append to `episodes.jsonl` (with each call's tool, ops and error code), and the
tables go to `summary_<agent>.md`. Results:
[scripted](results/agent/summary_scripted.md) and
[Claude Code subagents](results/agent/summary_subagent.md) (16 episodes, all solved, 6
failed calls, all from two op shapes the catalogue does not show). No Messages API run has
been recorded yet.

## Results

- [Stage 1](results/stage1/summary.md): `box_glb`, `edit100` against Sculta `bdf8553`
  (raw trials in `results/stage1/trials.jsonl`).
- [Stage 2](results/stage2/summary.md): the same plus `views4`, rendered on Mesa
  lavapipe (CPU software Vulkan; no GPU on the build machine).
- [Stage 3](results/stage3/summary.md): adds `feedback` and `studio24`, the slot sweep,
  and the stage 3 look (PBR, shadows, MSAA) on `views4`, which made it slower on lavapipe.
- [Stage 4](results/stage4/summary.md): adds `plate20` with both boolean kernels. Manifold (the default) is 2.2x
  faster than Sculta on one thread; boolmesh is slower (0.82x).
- [Stage 5](results/stage5/summary.md): adds `skin120`. No baseline can run it here, so there
  is no ratio.
- [Stage 6](results/stage6/summary.md): the first headless Blender (4.0.2) baseline, on `box_glb`, `edit100`,
  `plate20` and `skin120`.
- [Speed against Blender 5.3](speed_vs_blender/README.md): opening, quick pictures, path tracing, falling blocks and
  cloth in one running session each, where engine3d is faster and where it is not.

## Constraint tasks

`bench/tasks/constraints.json` holds eight agent tasks (carry, stack, edge, world, socket,
limit, pair, slide) with setup ops, a probe edit and expected positions before and after.
The agent suite above runs them as `rule_carry`, `rule_stack` and so on. Real agents solved
[8 of 8](results/agent3/summary.md), one trial each. The task data itself is also verified by `crates/runtime/tests/constraint_files.rs`, which solves each task
with a reference answer, applies the probe and requires satisfied constraints and no
`check` warning.

Five harder tasks (`scene_dining`, `scene_shelf`, `scene_chase`, `scene_ramp`, `scene_shrine`,
in `e3bench/scenes.py`) combine rules, stack rules on rules and use cameras and animation.
Their checkers judge the outcome, not the ops used, and reject the reference answer when any
one rule is left out. Real agents solved [5 of 5](results/agent4/summary.md), one trial each.

## Shape tasks

Five tasks for curved and organic things (`shape_mug`, `shape_cable`, `shape_pillow`,
`shape_lamp`, `shape_dog`, in `e3bench/shapes.py`). Prompts describe the thing, not the op;
checkers read the exported GLB and test the surface (closed, hollow, reaches, gap, symmetry,
light blocked above the shade). Real agents solved [5 of 5 twice](results/agent6/summary.md),
in 35 calls and, after their feedback was built in, 19.

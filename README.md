# engine3d: an AI-first 3D creation engine

A headless 3D engine that AI agents drive through JSON commands. One persistent session
covers modelling, materials, lights, cameras, animation and export. Every edit is
transactional, deterministic and undoable, and returns structured results.

Rust core with headless GPU rendering (wgpu). Python (PyO3) and MCP front ends arrive in
later stages.

- Design: [`docs/design/DESIGN.md`](docs/design/DESIGN.md) (ChatGPT), reviewed in
  [`docs/design/REVIEW.md`](docs/design/REVIEW.md) (open decisions are in section A).
- Baseline study: [`docs/design/SCULTA_NOTES.md`](docs/design/SCULTA_NOTES.md).
- Benchmarks: [`bench/README.md`](bench/README.md).

## Status

| Stage | Deliverable | State |
|---|---|---|
| 1 | Scene graph, box, transforms, inspect, JSON-lines, transaction history | **Done**: exit test in `crates/runtime/tests/stage1.rs` |
| 2 | Headless wgpu and camera | **Done**: exit test in `crates/render-wgpu/tests/stage2.rs` |
| 3 | Studio materials, lighting, shadows, ID pass, batch queue | Next (object-ID and depth passes landed early in stage 2) |
| 4 | Cylinder, bevel, patterns, selectors, booleans, static interchange | Planned |
| 5 | Keyframes, rigid rigs, skins, animated GLB | Keyframes and animated GLB export done early; rigs and skins planned |
| 6 | PyO3, MCP, Blender bridge | Planned |

## Build and run

```bash
cargo build --release
```

Apply a request file (one JSON object, or JSON lines) and print one response per request:

```bash
target/release/engine3d apply docs/design/turntable.json --out out/
```

Run as a persistent process (one request per stdin line, one response per stdout line):

```bash
target/release/engine3d serve --out out/
```

Other commands: `engine3d schema --write schemas` regenerates the JSON Schemas,
`engine3d replay session.log` rebuilds a session from its log and checks the scene hash
(`apply --log session.log` writes one), and `engine3d gpu` creates the GPU device and
prints which adapter it found.

`apply` and `serve` render on the GPU unless `--no-gpu` is given. The device is created
on the first render, so requests without a render output never touch the GPU.

## Rendering

A `render` output draws the committed revision offscreen and returns PNGs, one per
camera × frame × pass, in that order:

```json
{"kind":"render","cameras":["front","iso"],"frames":[0,30],"size":[512,512],
 "passes":["color","object_id","depth"],"path":"shots/turn"}
```

| Pass | Format | Content |
|---|---|---|
| `color` | 8-bit sRGB RGB | Up to 4 directional lights, sky/ground ambient with Fresnel reflection, Blinn-Phong specular, ACES tone mapping |
| `object_id` | 16-bit grey | 0 = background, `1..N` = drawn nodes in scene order |
| `depth` | 16-bit grey | distance along the view axis in mm, 0 = background, clamped at 65.535 m |

The first image of each view also lists every drawn node with its `object_id`,
`visible_pixels` (counted from the ID pass, so occlusion counts), `projected_bounds` in
pixels and `clipped` (crosses an image edge or the near plane). Off-screen nodes are
listed too, with 0 pixels, so an agent can see where a missing object went. With `path`
the files are written as `{path}_{camera}_f{frame:04}_{pass}.png` under `--out`; with
`"inline": true` the bytes come back as base64. Identical scenes give byte-identical
PNGs on the same machine.

Stage 2 limits, all planned for stage 3: no shadows, no textures (texture slots are
stored with a warning), no anti-aliasing, and exposure is automatic (the strongest light
sets the brightness, so `lux` only sets the ratio between lights).

## Protocol in one example

```json
{"version":1,"scene":"product","request_id":"gold-001","base_revision":0,
 "ops":[
   {"op":"mesh.box","id":"body","size":[2,1,0.7]},
   {"op":"material.create","id":"gold","base_color":[1,0.766,0.336,1],"metallic":1,"roughness":0.2},
   {"op":"node.create","id":"product","mesh":"body","material":"gold"},
   {"op":"track.set","node":"product","path":"rotation_euler_deg","keys":[[0,[0,0,0]],[120,[0,360,0]]]}
 ],
 "outputs":[{"kind":"inspect","nodes":["product"]},{"kind":"export","format":"glb","path":"product.glb"}]}
```

- Ops apply in order to a private copy, which is published as one new revision only if
  every op succeeds. Errors carry a stable `code`, the JSON pointer of the bad field
  (`/ops/2/mesh`), a `hint` and close-match `candidates`.
- `request_id` makes retries safe. `base_revision` turns stale writes into
  `REVISION_CONFLICT`.
- `{"op":"history.undo"}` and `history.redo` restore earlier state under a new revision.
  The `scene_hash` matches the restored state.
- Outputs (`inspect`, `export`, `render`) run on the committed revision and fail on
  their own without rolling back the edit.
- Ops: `mesh.box`, `material.create`, `material.update`, `node.create`, `node.update`,
  `node.delete`, `node.make_unique`, `light.directional`, `camera.look_at`, `track.set`,
  `track.delete`, `history.undo`, `history.redo`. The full contract is in
  [`schemas/request.v1.json`](schemas/request.v1.json); a test fails if it drifts from
  the code.

Conventions: metres, right-handed Y-up, XYZW quaternions (or `rotation_euler_deg`),
cameras look down -Z, 30 fps, linear RGB colours. IDs share one namespace across kinds.

## Workspace

| Crate | Role |
|---|---|
| `crates/protocol` | Request/response types, error codes, JSON Schema |
| `crates/geometry` | Editable f64 meshes, primitives, bounds, triangulation |
| `crates/scene` | Hierarchy + resources, op validation, tracks, evaluation, state hash (no GPU/Python/MCP deps) |
| `crates/formats` | GLB export (hierarchy, PBR factors, camera, `KHR_lights_punctual`, animation) |
| `crates/runtime` | Sessions, transactions, history, request IDs, outputs, artifacts, render backend trait |
| `crates/render-wgpu` | Headless wgpu renderer: lazy device, mesh cache by content hash, instanced draws, color/ID/depth readback, PNG |
| `crates/cli` | `engine3d` binary |
| `bench/` | Benchmark harness, verifier, results |

## Checks

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
```

## Benchmarks so far

Stage 1, 30 samples after 5 warmups, on a 4-vCPU Intel Xeon VM (Linux). All trials of
both engines passed independent verification. Full table and method:
[`bench/results/stage1/summary.md`](bench/results/stage1/summary.md).

| Case | Mode | Sculta `bdf8553` median | engine3d median | Ratio |
|---|---|---:|---:|---:|
| `box_glb` | cold process | 1.32 ms | 1.22 ms | 1.1x |
| `box_glb` | warm session | 0.10 ms | 0.10 ms | 1.1x |
| `edit100` | cold process | 46.19 ms | 9.35 ms | 4.9x |
| `edit100` | warm session | 48.26 ms | 11.68 ms | 4.1x |

Stage 2 repeated these with the renderer linked in: same ratios (4.9x and 4.2x on
`edit100`, about 1.0x on `box_glb`). It also added `views4`, four lit 512 x 512 views of a
box, rendered with Mesa lavapipe (software Vulkan on the CPU; the machine has no GPU):
**62.6 ms** median from a cold process, including GPU device creation, and **13.1 ms**
in a warm session. These have no ratio: Sculta's renderer is unlit orthographic
CPU rasterization, which is different work. See
[`bench/results/stage2/summary.md`](bench/results/stage2/summary.md).

Headless Blender has not been measured yet (not installed on the build machine).
There are no claims against Blender until it is.

## Requirements and licences

- Rust 1.85+ (developed on 1.97).
- Rendering needs a Vulkan, Metal or DX12 adapter. On machines without a GPU (and in CI)
  Mesa lavapipe works: `apt install mesa-vulkan-drivers`. Without any adapter, render
  outputs fail with `GPU_UNAVAILABLE` and everything else still works. The render tests
  print `SKIPPED` without an adapter; set `E3_REQUIRE_GPU=1` to make that a failure.
  wgpu's usual variables apply, e.g. `WGPU_BACKEND=vulkan`.
- Dependencies: serde, serde_json, schemars, glam, blake3, base64, wgpu, pollster, png,
  bytemuck and their transitive crates. All are permissive: MIT, Apache-2.0, Zlib, ISC,
  BSD-2-Clause, CC0, Unlicense, Unicode-3.0 (checked with `cargo metadata`).
  No GPL code: Sculta is only run as an external process by the benchmark harness.
- This project's own licence is not chosen yet (REVIEW.md, decision A1).

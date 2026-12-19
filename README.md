# engine3d: an AI-first 3D creation engine

A headless 3D engine that AI agents drive through JSON commands. One persistent session
covers modelling, materials, lights, cameras, animation and export. Every edit is
transactional, deterministic and undoable, and returns structured results.

Rust core. GPU rendering (wgpu), Python (PyO3) and MCP front ends arrive in later stages.

- Design: [`docs/design/DESIGN.md`](docs/design/DESIGN.md) (ChatGPT), reviewed in
  [`docs/design/REVIEW.md`](docs/design/REVIEW.md) (open decisions are in section A).
- Baseline study: [`docs/design/SCULTA_NOTES.md`](docs/design/SCULTA_NOTES.md).
- Benchmarks: [`bench/README.md`](bench/README.md).

## Status

| Stage | Deliverable | State |
|---|---|---|
| 1 | Scene graph, box, transforms, inspect, JSON-lines, transaction history | **Done**: exit test in `crates/runtime/tests/stage1.rs` |
| 2 | Headless wgpu and camera | Next |
| 3 | Studio materials, lighting, shadows, ID pass, batch queue | Planned |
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

Other commands: `engine3d schema --write schemas` regenerates the JSON Schemas, and
`engine3d replay session.log` rebuilds a session from its log and checks the scene hash
(`apply --log session.log` writes one).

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

Headless Blender has not been measured yet (not installed on the build machine).
There are no claims against Blender until it is.

## Requirements and licences

- Rust 1.85+ (developed on 1.97). No GPU is needed for stage 1.
- Stage 2+ rendering uses wgpu: any Vulkan, Metal or DX12 adapter, or Mesa lavapipe
  (`mesa-vulkan-drivers`) for CPU-only machines and CI.
- Dependencies today: serde, serde_json, schemars, glam, blake3, base64 and their
  transitive crates. All are permissive (MIT, Apache-2.0, CC0, Unlicense, Unicode-3.0).
  No GPL code: Sculta is only run as an external process by the benchmark harness.
- This project's own licence is not chosen yet (REVIEW.md, decision A1).

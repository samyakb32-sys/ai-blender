# An agent-native 3D engine

Design proposal • v1 • native, headless, local-first

**Build a new Rust scene runtime.** Optimize the time between an agent asking for an edit and seeing a verified image of that edit. The first product should handle hard-surface assets and simple animated assemblies. Exact CAD, sculpting, simulation, production character tools and path tracing can wait. Treat Sculta as a serious geometry baseline.

## 1. What the baseline actually does

Sculta's [workspace](https://github.com/wrong-nebula/sculta/blob/main/Cargo.toml) lists eight crates including optional CAD and print components. Its [architecture guide](https://github.com/wrong-nebula/sculta/blob/main/docs/explanation/architecture.md) describes a language front end, a shared geometry core and thin CLI, MCP, WASM and server adapters. Named parts share immutable mesh allocations across snapshots. Operations preserve semantic tags and validate geometry before committing. Keep these ideas, especially selectors like top rim, batch operations and concise observations.

| Evidence | Implication |
|---|---|
| The [README](https://github.com/wrong-nebula/sculta#readme) reports 15.3 ms for Sculta and 1,306.8 ms for Blender 5.3 in its eight-model cold evaluation and GLB comparison. | A fresh process magnifies startup differences. No conclusion follows about an already running Blender session or PBR throughput. |
| The [CSG suite](https://github.com/wrong-nebula/sculta/tree/main/bench) reports branch medians of 27.3 ms for plate20, 139.9 ms for flange72 and 184.8 ms for plate100 on Apple Silicon. Its authors identify subdivision and cleanup as major costs on batch cuts. | These are different fixtures. Profile intersection, splitting, cleanup and validation separately. Avoid recomputing all four on a transform or material edit. |
| The [software renderer](https://github.com/wrong-nebula/sculta/blob/main/crates/sculta-core/src/render.rs) rasterizes triangles on CPU. The README quotes about 2.8 ms for a studio preview. | A fresh GPU device may lose on a tiny preview. Keep the device warm and measure delivered PNG latency. |
| Sculta exposes material parameters and [texture types](https://github.com/wrong-nebula/sculta/blob/main/crates/sculta-core/src/lib.rs). Its [goal planner](https://github.com/wrong-nebula/sculta/tree/main/examples/goal-planner) can orchestrate BoneDry and Jolteon. | The opportunity is editable materials, poses and lighting evaluated against one live scene. Measure any cross-engine conversion cost before calling it a bottleneck. |

The [agent report](https://github.com/wrong-nebula/sculta/blob/main/docs/EXTENDED_BENCHMARK_REPORT.md) also measures correctness and retries. Track those separately from engine time. All baseline figures above are upstream reports, unreplicated here. Pin a commit before testing because main changes.

**Fork decision.** A fork is attractive when robust CSG and CAD compatibility are the first deliverables. The manifest declares GPL-3.0-or-later. A fresh implementation lets us choose a scene-first data model and licensing independently. Write original code, check dependency licenses and keep Sculta external to the benchmark runner. Budget explicitly for the biggest sacrifice, rebuilding reliable geometry operations. Evaluate an existing compatible manifold kernel behind a Rust trait before attempting a custom boolean solver.

## 2. Runtime and repository

```text
CLI / Python PyO3 / MCP stdio
           │ typed requests
           ▼
Session → validate → stage edits → check invariants → publish revision
           │                                            │
           └── history and replay              immutable snapshot
                                                        │
                                    evaluate geometry, pose, world bounds
                                          ├── inspect and validate
                                          ├── export and bridge
                                          └── wgpu → readback → PNG → agent
```

One owner serializes writes per scene. Readers pin immutable revisions. A native process can host multiple sessions with a shared device and asset cache. Support both embedded Rust and a persistent JSON-lines process. Keep model-only paths free of GPU initialization. The MCP server holds sessions across calls and the Python extension embeds the same runtime.

```text
Cargo.toml
crates/
  protocol/      serde request, response, errors, generated JSON Schema
  scene/         IDs, hierarchy, resources, revision history
  geometry/      primitive builders, topology, selectors, modifiers, CSG trait
  animation/     clips, interpolation, skeletons, skin palettes
  evaluate/      dependency tracking, parallel jobs, evaluated snapshots
  materials/     PBR definitions, texture slots, later graph validation
  render-wgpu/   device, resource caches, passes, WGSL, staging buffers
  formats/       glTF, GLB, OBJ, STL, coordinate conversion
  runtime/       transactions, sessions, jobs, quotas and artifacts
  cli/           one-shot and persistent JSON-lines modes
  python/        PyO3 bindings and Python type stubs
  mcp/           stdio tools, image results and resource handles
bridge/blender/  bpy import/export adapter
schemas/         generated versioned contracts
examples/        requests, Python scripts and expected observations
tests/           replay, malformed input, mesh fixtures, GPU image comparisons
bench/           cases, adapters, verifier, raw runs and reports
docs/            conventions, command reference and design decisions
```

Start with protocol, scene, runtime and CLI. Add crates as their milestones arrive. Scene never imports wgpu, PyO3 or MCP. Keep GPU handles outside saved files. Make schema drift a CI failure.

## 3. Model and command semantics

Keep two separate graphs. The **transform hierarchy** is a forest where each node has at most one parent. The **resource graph** is acyclic and describes how to build reusable assets. A hundred bolts can share one mesh and one material. An edit to the source changes every bolt. A make-unique command detaches one.

- Use stable caller-visible string IDs and internal generational handles. Reject duplicate IDs, cycles, broken references, nonfinite values and invalid dimensions. Use meters, a right-handed Y-up frame, local TRS, XYZW quaternions, cameras looking down local −Z and 30 fps by default. Normalize imported units explicitly.
- Keep editable geometry in f64 with face lineage, corner UVs and normals. Generate indexed f32 triangles and tangents for drawing. Store large buffers as shared immutable assets. Resolve semantic selectors against a specific input revision. Report empty or ambiguous matches with candidate IDs.
- Cache geometry by operator version, canonical parameters and ordered input hashes. Propagate dirty flags only to dependents. A parent move updates descendant matrices and bounds. A roughness edit updates material data. A changed cutter invalidates its boolean result and derived triangles.
- Use Rayon for independent geometry jobs above a measured size threshold. Preserve operand order for noncommutative operations. Merge outputs in stable ID order. Avoid global floating-point reductions with variable ordering.

See [turntable.json](turntable.json) for the target request. A scene starts at revision zero. Apply ops in array order against private staged state, then publish once. Failures discard the whole batch. A repeated request ID with identical payload returns its recorded result within the session. Reject reuse with different content. Check retries before checking base revision. Concurrent stale writes return REVISION_CONFLICT.

```json
{"ok":false,"revision":0,"error":{"code":"UNKNOWN_MESH","op_index":2,"path":"/ops/2/mesh","id":"body","hint":"Create the mesh before referencing it."}}
```

Each successful mutation adds one history entry. Undo and redo restore shared state under a **new monotonically increasing revision**. A new edit clears redo. Bound history by memory, checkpoint periodically and persist the canonical log with schema version, engine build, seeds and asset hashes. Replay tests compare canonical scene hashes on the same build. Compare GPU images with tolerances across devices.

Outputs run against the committed snapshot. A failed export or render returns its own error and leaves the edit committed. Retry only the failed output. Undo changes scene state, it cannot retract delivered images or external files. Use immutable artifact IDs and explicit destinations for file writes. Bound asset sizes, decoded pixels, mesh expansion, outstanding frames and job time. Restrict file access to configured roots.

## 4. Rendering and animation

**First GPU milestone.** Request a headless adapter, create one device and queue, draw an indexed box into offscreen color and depth targets, copy to a padded staging buffer, unpad rows and encode PNG. Return adapter details or GPU_UNAVAILABLE. Test odd widths, a partially occluded box and a camera behind the object.

**Studio pipeline.** Start with forward rasterization. Evaluate pose and cull, draw directional depth shadow maps, shade opaque and alpha-masked geometry into linear HDR, then tone map and encode sRGB. Add point and spot lights, filtered shadows, diffuse irradiance and prefiltered specular environment lighting. Cache static shadow maps by light, caster geometry, pose and transform. A camera-only move can reuse fixed light-space maps. Include the camera in the key for camera-dependent shadows.

**Material v1.** Use JSON metallic-roughness PBR with base color and emissive maps in sRGB, linear normal, occlusion and packed roughness/metallic maps, UV set, scale, offset, sampler and alpha cutoff. Use a neutral rough dielectric if no material is assigned. Provide a built-in studio environment so reflective objects have visible highlights. Later add typed acyclic nodes for UV, texture, multiply, mix, normal and surface output. Compile a bounded graph to cached WGSL variants. Keep numeric edits in uniform buffers. Bake or warn on unsupported exports.

**Batching.** Group draws by pipeline, material and mesh. Instance repeated meshes. Upload shared geometry once. Start with three in-flight slots, each owning frame uniforms, targets and readback buffers. Overlap CPU pose preparation, GPU work and PNG encoding. Bound slots by available memory and backpressure. Tag results by revision, frame and camera and restore request order. Benchmark 1, 2, 3 and 4 slots. Multiple queued frames do not guarantee simultaneous GPU execution.

**Animation.** Evaluate absolute time without mutating the authoring scene. Use integer ticks and rational frame rates, step or linear translation/scale and shortest-path quaternion slerp. Support rigid parent-child rigs first. Add joint hierarchies, inverse bind matrices, four normalized influences per vertex and vertex-shader skinning for both color and shadow passes. In mesh-local space the palette is inverse(mesh_world) × joint_world × inverse_bind. Validate bind-pose identity, halfway poses and export round trips. The sample uses quarter-turn keys to avoid interpolating a full revolution back to zero.

## 5. Agent feedback and interchange

Expose four MCP tools initially. **apply** accepts a transaction and optional outputs. **inspect** returns selected bounds, hierarchy, topology and revision differences. **render** targets a revision, camera list and frame range. **artifact** retrieves a saved image or export. Undo, redo and import are typed operations. Long jobs return a handle with status and cancellation through the runtime. Return a small inline PNG for the agent and handles for full resolution, depth and integer object IDs. Map ID pixels back to stable node IDs. Report projected bounds, visible pixel counts and clipping flags so an agent can identify an invisible or poorly framed part.

Python should support the same request directly, releasing the GIL during native work. Proposed usage:

```python
import json
from pathlib import Path
from engine3d import Session

scene = Session("product")
result = scene.apply(json.loads(Path("turntable.json").read_text()))
if result.ok:
    for output in result.outputs:
        if output.ok and output.kind == "render":
            Path("preview.png").write_bytes(output.images[0].png)
            break
```

Use glTF 2.0/GLB for meshes, hierarchy, PBR, skins and animation. OBJ/MTL carries static geometry and a limited material subset. STL carries triangles with explicit import scale. Return structured warnings for discarded data. Keep the native scene plus hashed assets as the editable master. Bridge Blender through a small bpy adapter exchanging GLB and a sidecar for stable IDs, unit conversions and unsupported properties. Test a transformed parent, textured child and two-joint clip in both directions. Keep Blender optional.

## 6. Delivery order and acceptance gates

| Stage | Deliverable | Exit test |
|---|---|---|
| 1 | Scene graph, box, transforms, inspect, JSON-lines and transaction history | Create two instances, move one, reject a parent cycle, undo, redo and replay with identical state hashes. Run the first CPU benchmark. |
| 2 | Headless wgpu and camera | Return a correctly framed, depth-tested PNG directly from the persistent process. Measure cold and warm latency. |
| 3 | Studio materials, lighting, shadows, ID pass and batch queue | A four-angle request reuses geometry. A roughness edit changes highlights without rebuilding meshes. |
| 4 | Cylinder, bevel, patterns, semantic selectors, booleans and static interchange | Verify the 20-hole plate independently and round-trip static fixtures. Report unsupported degeneracies. |
| 5 | Keyframes, rigid rigs, skins and animated GLB | Run the complete turntable example. Verify joint positions and shadow deformation at sampled frames. |
| 6 | PyO3, MCP and Blender bridge | The same transaction yields the same scene hash through each API. An MCP client receives a PNG and corrects framing. |

Build the benchmark runner alongside stage 1. Add cases as features land. Delay a custom shader graph and browser build until measurements and users justify them.

## 7. Performance experiment

[benchmarks.json](benchmarks.json) defines proposed workloads, not recorded measurements. Implement one adapter per engine and a separate verifier. Pin release builds, driver, hardware, power profile, OS, specific Blender renderer and Sculta commit. Save every trial as JSONL with case, mode, timings, peak RSS, available GPU memory metrics, result hash, verification outcome and errors.

1. Cold trials launch a process and time through completed output and exit. Warm trials reuse a process per engine, including a persistent bpy loop and Sculta MCP where supported. Reset logical scene state between samples. Keep setup outside the timer only for explicitly preloaded edit cases. Record setup separately.
2. Use the same input dimensions, tessellation, camera matrices, resolution, output format and artifact destination. For Blender use direct mesh data APIs and EEVEE for the studio comparison. For Sculta use native batch operations. Record unsupported tasks as N/A. A Sculta-plus-companions pipeline gets its own row. Never compare software silhouette previews to shadowed PBR as equal work.
3. Interleave engines in seeded order. Run five unmeasured warmups and 30 measured repetitions per supported cell. For cold mode each launch is new, with OS caches allowed. Report median, p95, failure rate, frames per second and cold first-image latency. Repeat close results with more samples. Time until actual readback and PNG delivery, not queue submission.
4. Verify world-space geometry independently. Start with bounds error ≤ 1e-5 m and relative volume error ≤ 1e-4 against the tessellated fixture, plus topology checks. For matched cameras start with silhouette IoU ≥ 0.99. Review shading separately with fixed reference crops. Fix tolerances before comparing performance. Exclude invalid results from speed ratios and publish failure counts.
5. Instrument parse, evaluation, triangulation, upload, GPU passes, readback, encoding and transport. Overlapping spans need not sum to elapsed time. Report baseline median divided by candidate median for each passing pair. Track agent turns, tokens and success on a separate fixed-model suite.

**Proposed decision gates.** Aim for at least 2× Sculta's warm throughput on edit100 and 5× Blender's on the same task, with all correctness checks passing. Aim for 24-view throughput at least 1.5× the candidate's own serial implementation. These are engineering targets. Publish misses, especially cold-start regressions, alongside wins.

# Sculta: where it is slow or limited

Studied at commit `bdf8553` (v0.4.8-dev) of https://github.com/wrong-nebula/sculta. Read only; no Sculta code is
copied into this repository (Sculta is GPL-3.0-or-later).

| Area | What the code does | Consequence for us |
|---|---|---|
| Threading | No thread pool. One `std::thread::scope` splits a boolean into 2 threads, only above 8,000 triangles (`boolean.rs`). Renders, exports and multi-view output run serially. | Batch renders and independent geometry jobs are free wins (Rayon + GPU). |
| Renderer | CPU rasterizer, orthographic preset views (front/back/top/iso/quad), SSAO-lite + silhouettes, custom PNG deflate. No lights, no shadows. | Fast for silhouettes (~3 ms) but not a shading check. Never compare it to shadowed PBR as equal work. |
| Mesh layout | `PolyMesh`: f64 verts, per-face `SmallVec` vertex lists, per-face `Vec` UVs and colours. | Great for editing, poor for GPU upload; must triangulate and convert on every render. |
| Materials | glTF factors + base-colour/emissive textures. No node graph. | Material v1 in the design already exceeds this. |
| Scene model | Flat `BTreeMap<String, Arc<part>>`, TRS instances, groups. No cameras/lights/time in the scene. | Our transform hierarchy + resource graph + tracks fills this. |
| Undo | Snapshot per `eval` (whole script). In-script rollback needs named checkpoints. | Per-request history in our design is finer-grained. |
| Animation / rigging | Explicitly out of scope (ROADMAP: companion apps). | Core gap we fill. |
| Interface | Text DSL (Sculta-Pipe) + 4 MCP tools. Very token-efficient. | Our JSON must watch token cost (REVIEW A5). |
| Benchmarks | Headline 77-89x vs Blender is dominated by Blender's ~1.3 s cold start. CSG suite measured on Apple Silicon. | We report cold and warm separately, on the same machine. |
| Contributions | Recent commit: issues-only contributions. | A fork could never merge upstream; supports building fresh. |

Strengths worth matching: hardened manifold booleans, semantic selectors (`top_rim`, `sides`), strict validation,
compact observations, tiny binary and memory footprint.

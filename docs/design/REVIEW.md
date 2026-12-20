# Engineering review of the v1 design

Reviewer: Claude (main engineer). Source: `DESIGN.md`, `HANDOFF.md`, `turntable.json`, `benchmarks.json` in this folder.

**Overall verdict: build it as designed.** The design is sound. The scene-first model, transactional batches, immutable
revisions, staged delivery gates and honest benchmark methodology are the right foundation. It also fixes the
main limits I found in Sculta (see `SCULTA_NOTES.md`). Below are gaps I am filling with recorded assumptions,
and a short list of decisions where I disagree or where the choice belongs to you.

## A. Decisions for you (both options, my default in **bold**)

The engine keeps building on my default until you choose otherwise. Each default is cheap to change later.

### A1. Project licence (not covered by the design)
| Option | Pros | Cons |
|---|---|---|
| **MIT OR Apache-2.0** | Standard Rust dual licence; any user can embed it; compatible with wgpu/glam/serde | Others can close-source forks |
| GPL-3.0 | Matches Sculta; could reuse Sculta code later | Embedding in closed tools blocked; Python wheel users inherit GPL |
| Proprietary | Full control | No community contributions |

Until you decide, the crates declare `publish = false` and no LICENSE file is added.

### A2. How agents author rotations
The design uses raw XYZW quaternion keys. A full turn needs five hand-written quaternions with matching signs
(see `turntable.json`). LLMs get signs and normalisation wrong often.
| Option | Pros | Cons |
|---|---|---|
| Quaternions only (design) | One canonical form; maps 1:1 to glTF | Error-prone for agents; more tokens |
| **Quaternions plus `rotation_euler_deg` / `axis_angle_deg` keys, converted on input** | Agents write `[0,[0,360,0]]`-style keys; engine splits spans >180° so slerp turns the right way | Two input forms to test; stored form is still quaternions |

### A3. MCP transport
| Option | Pros | Cons |
|---|---|---|
| Rust MCP SDK + Tokio (design) | Spec coverage maintained upstream | Async runtime, bigger binary and slower cold start for a strictly sequential stdio loop |
| **Small synchronous JSON-RPC stdio loop (Sculta does this)** | Few deps, fast start, trivially testable | We track MCP spec changes ourselves |

### A4. Boolean kernel (stage 4): measured, your call
Both kernels sit behind the `CsgKernel` trait and pass the same tests: the 20-hole plate (genus 20, exact
volume), flush and coplanar cutters, cubes sharing a face, and overlapping holes. Face provenance (tags and UVs)
does not depend on the kernel. Numbers are plate20 medians over 30 trials, boolean cache off, on a 4-vCPU Xeon
([`bench/results/stage4/summary.md`](../../bench/results/stage4/summary.md)). Sculta takes 28.9 ms warm.

| Option | plate20 warm | Pros | Cons |
|---|---:|---|---|
| **boolmesh 0.2.3 (pure Rust, MPL-2.0): current default** | 34.6 ms (0.83x Sculta, slower) | `cargo build` just works offline, on any target (wheels, WASM); no C++ | Slower than Sculta; single maintainer, young crate; MPL-2.0 is file-level copyleft (fine to link, but not "permissive"); needs Rust 1.88 |
| Manifold 4.0 via `manifold3d` (C++ FFI, Apache-2.0), one thread | 13.0 ms (2.2x Sculta) | Fast and the most robust kernel available; used by OpenSCAD | cmake and a C++17 compiler in every build; its build script clones Manifold from GitHub (or set `MANIFOLD3D_LIB_DIR`); harder for wheels and WASM |
| Manifold with its TBB thread pool | 9.8 ms (2.9x Sculta, separate run) | Fastest | As above, plus TBB, which is bundled and statically linked (Apache-2.0), and threads in a process that agents may run many of. Gave the same hash in 40 of 40 runs here, but thread-count determinism is not guaranteed by Manifold |
| Sculta as a subprocess | — | — | GPL boundary; mesh round trip; ruled out |
| `csgrs` | — | — | Cannot be built: it depends on `core2 0.4`, which is yanked |

My recommendation: make Manifold (one thread) the default for release binaries and Python wheels, and keep boolmesh
as the fallback feature for pure-Rust builds. That is the only option that beats Sculta on booleans. I have not
switched the default, because it adds a C++ toolchain and a network fetch to every build. That trade-off is yours
to decide. Today: `cargo build` gives boolmesh; `--features manifold` or `manifold-parallel` gives Manifold;
`E3_CSG_KERNEL` picks between built-in kernels at run time. Scene hashes depend on the kernel.

### A5. Token cost of the JSON protocol
Sculta's README reports ~3.5x fewer agent tokens than `bpy`, largely thanks to its terse pipe language. Verbose JSON can
lose that. **Default:** keep JSON as the only canonical protocol but make every field except `op`/`id` optional
with documented defaults, and measure tokens in the agent suite before adding any shorthand syntax.

## B. Gaps I am filling (recorded assumptions)

1. **Scene hash excludes the revision number.** Undo produces a new revision but must give the *same* hash as the
   state it restores, otherwise the stage 1 exit test cannot pass. Hash = BLAKE3 of the canonical JSON of the
   authoring state (IDs sorted, f64 written round-trip exact).
2. **Undo/redo are whole requests.** `history.undo` / `history.redo` must be the only op in their request. Mixing them
   with edits makes "one request = one history entry" ambiguous.
3. **Request-ID cache is bounded** (last 1024 requests per session). The design does not bound it.
   The payload compared for "identical retry" is the canonical request JSON.
4. **`base_revision` is optional.** Omitted means "apply to whatever is current" (needed for simple CLI use).
   When given and stale, the response is `REVISION_CONFLICT` with the current revision.
5. **Outputs only run after a successful commit.** If the ops fail, no output runs. Output errors never roll back.
6. **Exposure is unspecified.** `lux` needs an exposure model to produce an image. Stage 2 used automatic
   exposure (the strongest light mapped to a fixed brightness). Stage 3 uses physical camera exposure:
   `exposure = 1 / (1.2 · 2^EV100)`. `exposure_ev100` on a render output pins it; when omitted it is chosen so a
   white surface facing the key light reaches 0.9 before tone mapping (rounded to 3 decimals, so it is
   reproducible). The value used is always reported in `render.exposure_ev100`.
7. **Artifacts.** The JSON-lines process keeps artifacts in a bounded in-memory store and returns IDs plus
   optional file paths under a configured output root; inline base64 only when `inline: true` (small previews).
   File writes are restricted to configured roots, as the design requires.
8. **Generational handles deferred.** Stage 1 keys everything by caller-visible string ID in ordered maps with
   `Arc`-shared values (copy-on-write). Internal handles come in only if profiling shows lookups matter.
9. **Undo memory.** Each revision is a cheap clone of maps of `Arc`s (O(entries), no geometry copies). For very
   large scenes (>100k nodes) this becomes the bottleneck; persistent maps are the planned fix.
10. **Rotation sign continuity.** `track.set` flips quaternion key signs so consecutive keys have a non-negative dot
    product (always the short way round), and warns when two keys are 180° apart, where the direction is
    ambiguous. Euler tracks are split into spans of 90° or less first, so a full turn works as written. (The
    first plan was to reject negative dot products; normalising is friendlier and loses nothing.)
11. **World bounds are exact**: computed from transformed vertices, not by transforming the local box, so the
    benchmark's 1e-5 m bounds check is meaningful under rotation.
12. **Object IDs are per render, dense and ordered.** IDs `1..N` go to the effectively visible mesh nodes in scene
    order (depth-first from the roots), so the same scene always gets the same IDs, but hiding a node renumbers
    those after it. The response maps IDs to node names for every view, so agents never need to cache them.
13. **Pass encodings.** `object_id` is 16-bit greyscale (so at most 65,535 drawn nodes per render, an
    `INVALID_VALUE` error beyond that); `depth` is 16-bit greyscale distance along the view axis in millimetres
    (65.5 m range). Both are lossless PNG so agents and tests can read exact values. A float EXR depth can come
    later if 1 mm steps or the range prove limiting.
14. **`projected_bounds` come from the node's exact world bounding box**, projected through the camera. They are
    a cheap framing signal, not a pixel-exact silhouette box; `visible_pixels` (from the ID pass) is the
    occlusion-aware measure.
15. **Render presets.** `preset` is validated: `studio` (default), `flat` or `none`. The design's "studio" look
    names no HDR file, so it is implemented analytically (a grey gradient plus four soft boxes, filtered with the
    split-sum approximation). This needs no asset, is identical on every machine, and costs nothing to load. HDR
    environment files can be added later as another preset.
16. **Textures are scene resources referenced by ID.** `texture.create` stores the PNG bytes in the scene,
    content-hashed (BLAKE3), so saved scenes and replay logs are self-contained and exact. Material slots hold
    texture IDs; deleting a texture that is in use is not possible yet (there is no `texture.delete`).
17. **PNG only for now**, up to 8192 px a side. JPEG and KTX2 can follow. Mips are box-filtered on the CPU in the
    stored (sRGB) encoding, which slightly darkens high-contrast detail at a distance; a linear-space filter is a
    small later fix.
18. **Normal maps need no tangents.** The shader builds a cotangent frame from screen-space derivatives (OpenGL,
    +Y up). This matches glTF for ordinary UVs; mirrored UV islands may differ from a tangent-based baker.
19. **Single-channel `roughness` slot** (R) is a convenience the design lists; glTF has no such slot, so GLB export
    leaves it out with a warning. `metallic_roughness` (glTF packing) exports as is.
20. **Shadows.** One directional shadow map (2048², 3x3 PCF), for the first light with `shadows` on. It is fitted to
    the drawn objects' bounds, drawn once per frame and shared by all cameras, and reused across requests while
    its key (light, casters and their transforms) is unchanged. Alpha-masked materials cast opaque shadows (a
    warning says so). No point or spot lights yet; at most 4 directional lights are used (warning beyond that).
21. **Culling is off.** Every triangle is drawn from both sides, so `double_sided` does not change the image yet.
    Generated meshes are closed, so this costs little; it will become a per-material switch when imported meshes
    arrive (stage 4).
22. **Environment intensity follows the key light** (`0.3 · lux / π`), so changing `lux` re-exposes the whole scene
    rather than making the environment relatively dimmer. Emissive is display-referred: it is added after
    exposure, so `emissive: [1,1,1]` shows as white at any exposure.
23. **Batch queue.** Views go through a ring of in-flight slots (default 2, `E3_RENDER_SLOTS`; 3 and 4 measured no faster), so GPU work and
    readback overlap; PNG encoding uses up to 4 threads. Output order and bytes do not depend on the slot count.

24. **Booleans are eager snapshots.** `mesh.boolean` stores its result as a new mesh. Editing an input later does not
    update it: there is no live modifier stack yet. Results are cached by a BLAKE3 key of the inputs, operation and
    kernel (process-wide, 64 entries; `E3_GEOMETRY_CACHE=off` disables it). A history of parametric ops can replace
    this without changing the protocol.
25. **Face provenance is geometric, not kernel-reported.** Each result triangle is matched to the source face whose
    plane holds its vertices and whose polygon contains its centroid. That face's tag and affine UV map are copied.
    Tool faces are flipped for `difference`. Any kernel gets tags and UVs this way. A triangle that matches no face
    (it does not happen in the tests) would get no tag.
26. **Bevel works on convex closed meshes only.** It clips the mesh by planes that are chords of the fillet arc, so
    neighbouring corners meet exactly. Concave meshes, open meshes and widths too large for a face fail with
    `UNSUPPORTED_GEOMETRY` and name the face. That means bevel after a boolean is refused for now. A general
    vertex-and-edge bevel is later work.
27. **Pattern composition.** A pattern copy is `P_i · M`: the operand's own transform first, then the pattern
    offset in the parent space. The grid order is X fastest, then Z, then Y. At most 10,000 copies. A patterned
    `base` is only allowed for `union`.
28. **glTF round trip goes through f32.** Exported positions are f32, so re-imported coordinates differ by up to
    about 1e-7 relative, and imported meshes are welded bit-exactly. Face tags travel as a run-length list in the
    primitive's `extras.engine3d_face_tags`; other tools ignore it, and re-import restores the tags.
29. **Import scope.** OBJ: positions, UVs, faces, and `o`/`g` names as tags. Materials (`mtllib`), normals and
    lines are skipped with warnings. STL: binary and ASCII, welded; `scale` is required because STL has no units.
    glTF: meshes, PNG textures, PBR materials (incl. alpha mask and emissive strength), node hierarchy. Skins,
    animations, cameras, lights, morph targets, JPEG images and sparse accessors are skipped or refused with a
    message. `scene.import` turns a mesh's second and later primitives into child nodes, because a node has one
    mesh and one material here.
30. **Genus** is reported per closed mesh as `(2·components − χ) / 2`, and `null` for open meshes. Volume is the
    signed divergence-theorem volume, also `null` for open meshes.

## C. Risks to watch

- **Software GPU in CI.** Headless servers often have no GPU. Tests run on Mesa lavapipe (`mesa-vulkan-drivers`);
  numbers from lavapipe are not representative of GPU speed and are labelled as such. So far every render
  number in this repository is from lavapipe; nothing has been measured on a hardware GPU.
- **Tiny-preview latency.** GPU readback can lose to Sculta's ~3 ms CPU preview for small images. The design already
  says to keep the device warm; we will measure, not assume.
- **Blender baseline.** Blender is not installed in the build machine. Blender cells stay N/A until an adapter runs
  on a machine with Blender; no speed claims against Blender until then.
- **Scope.** Six stages is a lot. Each stage ships with its exit test; later stages may land as follow-up PRs.

## D. Rattle (anthropics/rattle): use only if needed

Checked at commit `3237c1496`. Rattle is Anthropic's verified, Rust-like language (Apache-2.0). **Not used in the engine for now:**
it is a research preview ("not maintained"), targets x86-64 Linux only (no wgpu, PyO3, macOS or Windows), builds
through Bazel with no package registry, and bootstrapping the compiler takes 4-6 hours on 12 cores / 32 GiB.
Possible later use, as a separate tool and never a build dependency: its verified ray tracer as an independent
*reference renderer* for image-correctness tests, or a verified kernel for one small, stable hot spot.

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

### A4. Boolean kernel (stage 4)
| Option | Pros | Cons |
|---|---|---|
| Manifold (C++, Apache-2.0) via FFI | Very robust, fast, proven | C++ toolchain in every build; harder wheels/WASM |
| Pure-Rust crate (e.g. `csgrs`, MIT) | Pure Rust, simple builds | Less robust on coplanar/degenerate cases |
| Sculta as a subprocess | Strongest hard-surface ops today | GPL boundary must stay arm's-length; mesh round-trip cost |

No default yet: I will benchmark candidates behind the `CsgKernel` trait the design asks for, then bring numbers.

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

# Engineering review of the v1 design

Reviewer: Claude (main engineer). Source: `DESIGN.md`, `HANDOFF.md`, `turntable.json`, `benchmarks.json` in this folder.

**Overall verdict: build it as designed.** The design is sound. The scene-first model, transactional batches, immutable
revisions, staged delivery gates and honest benchmark methodology are the right foundation. It also fixes the
main limits I found in Sculta (see `SCULTA_NOTES.md`). Below are gaps I am filling with recorded assumptions,
and a short list of decisions where I disagree or where the choice belongs to you.

## A. Decisions for you (both options, my default in **bold**)

The engine keeps building on my default until you choose otherwise. Each default is cheap to change later.

### A1. Project licence (not covered by the design): decided, MIT OR Apache-2.0
| Option | Pros | Cons |
|---|---|---|
| **MIT OR Apache-2.0** | Standard Rust dual licence; any user can embed it; compatible with wgpu/glam/serde | Others can close-source forks |
| GPL-3.0 | Matches Sculta; could reuse Sculta code later | Embedding in closed tools blocked; Python wheel users inherit GPL |
| Proprietary | Full control | No community contributions |

**Decided (after stage 6): MIT OR Apache-2.0.** `LICENSE-MIT` and `LICENSE-APACHE` are at the root.
Every crate declares `license = "MIT OR Apache-2.0"`, and so does the Python package. The crates stay
`publish = false` until a release is planned. Sculta (GPL-3.0) stays an external benchmark process only, and
none of its code may be copied in.

### A2. How agents author rotations: decided, quaternions plus Euler and axis-angle input
The design uses raw XYZW quaternion keys. A full turn needs five hand-written quaternions with matching signs
(see `turntable.json`). LLMs get signs and normalisation wrong often.
| Option | Pros | Cons |
|---|---|---|
| Quaternions only (design) | One canonical form; maps 1:1 to glTF | Error-prone for agents; more tokens |
| **Quaternions plus `rotation_euler_deg` / `axis_angle_deg` keys, converted on input** | Agents write `[0,[0,360,0]]`-style keys; engine splits spans >180° so slerp turns the right way | Two input forms to test; stored form is still quaternions |

**Decided after stage 6 (your choice): the default, with axis-angle added.** Every rotation input takes exactly one of
three forms: `rotation` (XYZW, normalised), `rotation_euler_deg` (applied X, then Y, then Z) or
`rotation_axis_angle_deg` (`[axis_x, axis_y, axis_z, degrees]`, any non-zero axis length). This covers node create
and update, boolean operands and `track.set` paths. Everything is stored as quaternions, so the scene hash and glTF
export see one form. Euler keys, and axis-angle keys that share an axis, are split into spans of at most 90 degrees,
so multi-turn spins keep their direction. Axis-angle keys with different axes slerp. Giving two forms at once is
`INVALID_VALUE` at `/ops/i/rotation`.

### A3. MCP transport: decided, small synchronous stdio loop
| Option | Pros | Cons |
|---|---|---|
| Rust MCP SDK + Tokio (design) | Spec coverage maintained upstream | Async runtime, bigger binary and slower cold start for a strictly sequential stdio loop |
| **Small synchronous JSON-RPC stdio loop (Sculta does this)** | Few deps, fast start, trivially testable | We track MCP spec changes ourselves |

Stage 6 shipped the default (`crates/mcp`, serde_json only). It speaks protocol versions 2025-06-18,
2025-03-26 and 2024-11-05 over stdio, and starts, initialises and exits in 1.3 ms (median of 20). **Decided after
stage 6 (you left the choice to me): keep the loop, and add typed results.** Clients that negotiate 2025-06-18 get
`structuredContent` (the same object as the JSON text), and every tool declares an `outputSchema`. The schema
is deliberately minimal (`{"type": "object"}`), because tool listings cost tokens in every session; the
field-level contract is the response-schema resource. Not implemented: HTTP transport, server notifications,
progress, cancellation. Newer spec revisions are negotiated down to 2025-06-18.

### A4. Boolean kernel (stage 4): decided, Manifold
**Your decision: Manifold is the default.** Both kernels sit behind the `CsgKernel` trait and pass the same tests:
the 20-hole plate (genus 20, exact volume), flush and coplanar cutters, cubes sharing a face, and overlapping holes.
Face provenance (tags and UVs) does not depend on the kernel. Numbers are plate20 medians over 30 trials, boolean
cache off, on a 4-vCPU Xeon ([`bench/results/stage4/summary.md`](../../bench/results/stage4/summary.md)). Sculta
takes 29.2 ms warm.

| Option | plate20 warm | Where it stands now |
|---|---:|---|
| **Manifold 4.0 via `manifold3d` (C++ FFI, Apache-2.0), one thread** | 13.5 ms (2.2x faster than Sculta) | Default. Needs cmake, a C++17 compiler and a network fetch (or `MANIFOLD3D_LIB_DIR`). libstdc++ is linked statically on Linux, so process start is not slower |
| boolmesh 0.2.3 (pure Rust, MPL-2.0) | 35.5 ms (0.82x, slower than Sculta) | Built in as a fallback (`E3_CSG_KERNEL=boolmesh`). Pure-Rust builds: `--no-default-features --features boolmesh`, for wheels or WASM without C++ |
| Manifold with its TBB thread pool | 10.5 ms (2.8x) | Opt-in (`--features manifold-parallel`): adds about 0.25 ms to process start. Gave the same hash in 40 of 40 runs here, but Manifold does not promise this |
| Sculta as a subprocess | — | Ruled out: GPL boundary and mesh round trip |
| `csgrs` | — | Cannot be built: it depends on `core2 0.4`, which is yanked |

Scene hashes depend on the kernel, so changing the default changes the hashes of scenes with booleans.

### A5. Token cost of the JSON protocol: decided, brief agent results (measured)
Sculta's README reports ~3.5x fewer agent tokens than `bpy`, largely thanks to its terse pipe language. Verbose JSON can
lose that. **Default:** keep JSON as the only canonical protocol but make every field except `op`/`id` optional
with documented defaults, and measure tokens in the agent suite before adding any shorthand syntax.

**Decided after stage 6 (you asked for a custom approach): keep JSON as the only protocol, and shape what agents
read.** The measurements (`bench/results/stage6/tokens.md`) showed that requests were already small (20 to 160
tokens per call). The cost was in results: renderer diagnostics, timings, 32-hex IDs, empty lists, defaults and
echoes. So the MCP server now returns **brief** results by default (`crates/mcp`, `brief()`). It keeps everything
an agent decides with, and it shortens artifact handles to 12 hex digits, which the artifact store resolves as
unique prefixes. `detail: "full"` gives the raw response. Across four sessions, results are 37% smaller (33 to
41% per session). A shorthand input syntax was not added: requests are not where the tokens go. The remaining
large cost is the tool listing (about 1,240 tokens per session, about 420 of them the op catalogue). Trimming it
waits for an agent task suite that counts failed calls as well as tokens. The CLI and Python keep full responses.

**Follow-up: the agent task suite exists** (`bench/e3bench/agent.py`, eight checked tasks, scripted and live Claude
agents, brief and full modes). The scripted agent solves all eight in both modes, and every checker rejects the
untouched setup. Measured so far, scripted only (chars/4 estimates): brief results cut what the agent reads by
about 12% per task, smaller than the 37% of the token suite because these sessions are short and the tool listing
dominates.

**First agent run (Claude Code subagents, 2026-12-21, `bench/results/agent/summary_subagent.md`):** 16 of 16 episodes
solved (8 tasks x brief/full, 1 trial). Brief and full made the same 27 calls with the same 3 failures each; brief
read 16% fewer interface tokens. All 6 failed calls came from shapes the op catalogue does not show: `track.set`
keys (`[frame, value]`, 4 failures) and `mesh.boolean` operands (`{"mesh": ...}`, 2 failures); the error hints
point to the schema resource, which a tools-only client cannot read. So the evidence argues against trimming the
catalogue and for adding a few shape hints to it. Not changed yet: that needs your decision and a re-run.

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
    its key (light, casters and their transforms) is unchanged. Shadows of alpha-masked materials
    have their holes (a second pipeline that reads the picture; solid things keep the cheap one). Point and spot lights came later: each has its own 512² cube in one texture array
    that grows with the number of lamps, and keeps it while its key is unchanged (`radius` softens it at `high`).
    This needs cube array textures (Vulkan, Metal, DX12; not WebGL2), so an adapter without them is refused. At
    most 16 lights of any kind are used (warning beyond that), and only one sun casts shadows.
    Since `city.create`: 128 lights, 16 lamps and four suns with shadows.
21. **Culling is off.** Every triangle is drawn from both sides, so `double_sided` does not change the image yet.
    Generated meshes are closed, so this costs little; it will become a per-material switch when imported meshes
    arrive (stage 4).
22. **Environment intensity follows the key light** (`0.3 · lux / π`), so changing `lux` re-exposes the whole scene
    rather than making the environment relatively dimmer. Emissive is display-referred: it is added after
    exposure, so `emissive: [1,1,1]` shows as white at any exposure. `glow` therefore ignores exposure too: it
    compares the emission with the tone mapper's white.
    Bounced light (`bounce`, on with `high`) is traced on the CPU (`gi.rs`), not in screen space as first built: the
    screen-space version could not see surfaces outside the picture, had no shadows, and needed fill lamps in rooms.
    Hardware ray tracing was not used because the software adapters this must run on do not all have it.
    With it, the environment only lights what it can reach, so `high` can be darker than `standard` indoors.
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
26. **Bevel has two methods.** A convex mesh is clipped by planes that are chords of the fillet arc, so neighbouring
    corners meet exactly. Where three round bevels of equal radius meet, the creased corner the planes leave is
    replaced by a spherical patch of `segments`² triangles; with unequal radii or `segments: 1` the planes' own
    corner stays. All other meshes, and a convex one the planes fail on, go to item 45.
27. **Pattern composition.** A pattern copy is `P_i · M`: the operand's own transform first, then the pattern
    offset in the parent space. The grid order is X fastest, then Z, then Y. At most 10,000 copies. A patterned
    `base` is only allowed for `union`.
28. **glTF round trip goes through f32.** Exported positions are f32, so re-imported coordinates differ by up to
    about 1e-7 relative, and imported meshes are welded bit-exactly. Face tags travel as a run-length list in the
    primitive's `extras.engine3d_face_tags`; other tools ignore it, and re-import restores the tags.
29. **Import scope.** OBJ: positions, UVs, faces, and `o`/`g` names as tags. Materials (`mtllib`), normals and
    lines are skipped with warnings. STL: binary and ASCII, welded; `scale` is required because STL has no units.
    glTF: meshes, PNG textures, PBR materials (incl. alpha mask and emissive strength), node hierarchy, skins and
    animations (stage 5, see 35). Cameras, lights, morph targets, JPEG images and sparse accessors are skipped or
    refused with a message. `scene.import` turns a mesh's second and later primitives into child nodes, because a node has one
    mesh and one material here.
30. **Genus** is reported per closed mesh as `(2·components − χ) / 2`, and `null` for open meshes. Volume is the
    signed divergence-theorem volume, also `null` for open meshes.
31. **Skins follow glTF semantics** (stage 5). The design names the palette formula but not the API. `skin.create`
    binds one mesh node to a joint list; deformed position = Σ wₖ · joint_worldₖ · inverse_bindₖ · v. After binding,
    the skinned node's own transform no longer moves the mesh (as in glTF), so export and import need no
    conversion. Inverse bind matrices come from the rest pose at `skin.create`
    (inverse(joint_world) × mesh_world), so binding never moves the mesh. A skin stores the mesh's hash; pointing
    the node at another mesh without unbinding is refused.
32. **Automatic weights are bone envelopes.** The design does not say how weights are made. Each joint's bone runs
    from its head to its child joint (a leaf continues its parent's direction and length); weight = 1/distance⁴ to
    the bone segment, top four kept, normalised. Explicit per-vertex weights are accepted too. Heat-diffusion
    weights (Blender's default) are later work.
33. **At most 256 joints per skin.** The palette is a uniform buffer (16 KiB per skinned draw, dynamic offset),
    which works on downlevel and WebGPU-class adapters; a storage buffer would lift the limit but not run
    everywhere. Each skinned node is its own draw call (no instancing across skins).
34. **Joints are protected.** Deleting a node that is (or contains) a joint of a skin fails with `IN_USE`;
    `skin.delete` first. `node.pattern` refuses skinned nodes (copies would share joints and overlap exactly).
35. **Import of skins and animation.** glTF shares one skin across primitives and nodes; here a skin belongs to one
    mesh, so import creates one skin per skinned primitive. Only the first animation clip is imported (the scene has
    one timeline); the others are named in a warning. Key times are rounded to ticks (1/960 frame). Cubic-spline
    keys keep their values and drop tangents, with a warning. Morph-weight channels are skipped with a warning.
36. **Rest pose is the bind pose.** Inspect and renders at no frame show the rest pose, where a skinned mesh is
    undeformed. There is no separate "pose mode": animation is evaluated per frame and never written back.
37. **MCP tools are thin wrappers over the protocol** (stage 6). `apply` takes a whole transaction, so the agent
    learns one contract (the same JSON as the CLI and Python); the tool description lists every op and its fields,
    generated from the request schema so it cannot drift. Protocol errors are `isError` tool results carrying the
    structured error, not JSON-RPC errors, so the model sees them; JSON-RPC errors are for malformed calls only.
38. **Inline previews** (the design: "a small inline PNG"). Colour renders come back as PNG image content
    box-downscaled to 256 px on the longest edge (configurable, 0 for none, at most 8 per call). Images at or under
    the limit are passed through byte-for-byte. Object-ID and depth stay artifacts, because a downscaled ID image
    would mix IDs. `artifact` returns full-size images, or writes them under the output root.
39. **Python is a JSON boundary.** The extension passes JSON text across the FFI boundary. A thin pure-Python layer
    turns it into dicts. Converting the large response objects to Python objects directly would save little: one
    serde round trip per call against GPU work of milliseconds. It would also need a second copy of every type, and
    the JSON schema would stop being the only contract. The GIL is released for the whole call.
    `Engine.replay` uses a fresh scratch engine with the GPU off, so it never collides with live scenes.
40. **The Blender sidecar** (the design: "GLB and a sidecar for stable IDs, unit conversions and unsupported
    properties"). It is JSON, version 1, keyed by glTF node, skin and material index. It also records the original
    parents, frame rate and range, `rest_is_bind_pose`, and what the writer dropped. Unknown fields are ignored, so
    a newer writer stays readable. engine3d writes it on `export` with `sidecar: true` and reads it on
    `scene.import`. The bridge maps IDs onto Blender custom properties (`engine3d_id`), because Blender renames
    objects on collision.
41. **Blender importer quirks the bridge works around.** Key times are converted with the scene's current frame
    rate, so the bridge sets it from the sidecar first. With `guess_original_bind_pose=True` (the default),
    bones can sit away from the joints, so the bridge turns it off when the rest pose is the bind pose. Skinned
    scenes get their roots re-parented under the armature; the bridge restores the parents of plain nodes. A round
    trip adds one node, the armature object (`<skin>_rig`), which engine3d has no equivalent for. Quaternion keys
    are interpolated component-wise in Blender, not by slerp, so sparse keys differ slightly between the two.
42. **Smooth shapes** (not in the design). `mesh.lathe`, `mesh.tube`, `mesh.sculpt`, `mesh.cushion` and `mesh.subdivide` make closed
    meshes at once, like every other mesh op; there is no live modifier or brush. Curves use tangents that follow a
    circle through neighbouring points instead of Catmull-Rom, because agents give few points and four of them should
    make a round ring; beside a much longer span a short one takes all the bend, so a flat floor stays flat. Sculpt
    is a smooth union of distance fields, meshed with one vertex per surface sheet and cell; if the result is not
    closed the grid is shifted and tried again, and after six tries the op fails instead of returning a broken mesh.
    Cost grows with the cube of `detail` and with the parts, and is capped. A tube warns when it folds at a bend, but
    not when distant parts of it meet. Sculpt materials are per node, so eyes or a differently coloured tail are
    separate nodes.
43. **Traced reflections and glass** (not in the design). Replaces the cube-map probes of the `reflections` option,
    which showed every part of an object what only its middle sees (a lamp's arm glowed green from inside its shade).
    The CPU ray tracer behind `bounce` also follows mirrored and bent rays per rendered pixel; the GPU still draws
    everything and reads the result as a texture, so IDs, depth and stats do not change. Glass is traced at
    `standard` quality too, because there is no other way to draw it; without glass that costs a few
    percent at most (75-79 ms against 73-74 ms for one 1024x1024 view). A pane that
    bends nothing reproduces the picture behind it to within 3 of 255 levels, background and fading floor included.
    Not done: caustics, absorption by depth (`KHR_materials_volume`), transmission textures; import warns about the
    last two. The stat `reflection_probes` is now `traced_objects`. On the way: tangent-space normal maps leaned the
    wrong way along u; now they agree with Blender (tested directly and in a mirror).
44. **Area lights** (`light.area`) are shaded in closed form: the polygon formula for matte surfaces, linearly
    transformed cosines for highlights, with our own fitted table (`scripts/ltc_table.py`). GPU and CPU use the same
    formulas. Shadows at `high` are rays per pixel, more where neighbours disagree, then averaged over the
    surface; across a test soft edge they are within about 5 points of 100 of the exact share. Checked against
    Cycles through the bridge: brightness over a floor differs from a bulb's by less than 1% either way.
    Not done: discs, textures on the light, a visible panel. On the way: water that touched its glass closer than a
    ray's first step rendered as a black band; rays now remember what they just crossed.
45. **Bevel after a boolean.** Coplanar triangles with one tag and texture are joined into regions, each region's
    outline moves inwards, a strip joins the two sides of every bevelled edge and a patch closes each corner.
    Convex edges lose material and concave ones gain it by the same formulas. Where one inside edge meets two
    outside ones (or the reverse) the patch is the piece of torus a rolling ball leaves; a test agent had seen
    the fold that a general patch made there. Closed by construction; an outline that would turn round or cross itself is refused, and a bisection finds about the width that fits. Limits: one
    width for all edges; edges under 40 degrees stay (they shade smooth); the refusal is for the whole mesh, so one
    sliver from an oblique cut limits every edge; strips that only pass each other in space, without sharing a
    face, are not checked against each other. Corners of more than three edges, or of unequal
    angles, get a general patch: smooth where all edges are of one kind, and possibly creased where kinds mix.
46. **Sampling of area-light shadows.** The rays formed a grid, so a shadow edge along the light's own axis moved a
    whole row at once and left a hatch; two test agents' pictures showed it. They now form a rank-1 lattice (no two
    share a row or column), as do rays for rough mirrors and glass shadows, which are also averaged over the
    surface. What a mirror shows gets at least 9 rays per light, however dark (a third agent's picture had a
    hatch in a dark reflection). Traced images are one texel per output pixel (was 2x2), which removes dashed
    outlines.
47. **Samples where the picture needs them.** Glass and mirrors took 4 samples in every pixel. Now a calm pixel
    takes about half and shares them with its neighbours, and one on an outline gets up to 32 (64 at `high`)
    until their average settles. The ray tree has four children per node and tests four boxes or triangles at
    once. Of surfaces at the same distance glass comes first; for a glass standing on a table that had been
    left to chance. A glass of juice in window light, 640x640 on 4 CPU cores: 16.9 to 7.9 s at `standard`,
    18.2 to 11.7 s at `high`; other scenes gain 0 to 15%. Pixels more than 20 levels off a picture with 64
    samples: 606 to 182 at `standard`. Tried and dropped: following one random branch at faint surfaces
    (streaks, not faster), fewer shadow rays inside glass (streaks).
48. **Asked for by test agents.** `background` and `render.settings` for renders, `mesh.delete`, and
    `pixels_through_glass` beside `visible_pixels`, which keeps its meaning. The settings are part of the scene, so
    undo, replay and the hash cover them; a scene without any hashes as before. On the way: `neutral` tone mapping
    was wrong for near-black colours.
49. **Up to four suns cast shadows**, each with its own 2048² map in one array, cached per layer like the lamps'.
50. **Colours on a sculpt.** Parts are coloured, not faces: colours blend with the same distances as the shape, or a
    part only paints. They live on the mesh per position, multiply the base colour (as glTF's `COLOR_0`), and
    survive subdivision, GLB export and import. Edges are as sharp as the sculpt's grid. The GPU gets them as 8-bit
    sRGB in the unused fourth number of the normal, since all 16 vertex attributes are taken; a mesh without colours
    hashes as before. Not kept: bevels and booleans (warned about).
51. **`agx` fitted to Blender.** The widely used polynomial version was 7 of 255 levels off what Blender 4.0.2
    shows, on average, and made strong colours pale. Ours is two channel mixes and a sigmoid in log brightness, 19
    numbers fitted to 4,000 measured colours; on 12,000 others it is off by 0.7 on average and 19 at worst (the
    darkest channel of saturated colours). Existing `agx` renders change.

## C. Risks to watch

- **Software GPU in CI.** Headless servers often have no GPU. Tests run on Mesa lavapipe (`mesa-vulkan-drivers`);
  numbers from lavapipe are not representative of GPU speed and are labelled as such. So far every render
  number in this repository is from lavapipe; nothing has been measured on a hardware GPU.
- **Tiny-preview latency.** GPU readback can lose to Sculta's ~3 ms CPU preview for small images. The design already
  says to keep the device warm; we will measure, not assume.
- **Blender baseline.** Measured from stage 6 (Blender 4.0.2, headless). The comparison is not like-for-like
  in two ways. Blender's `edit100` uses direct bpy property edits, with no transactions, history or inspect
  protocol. Blender's `skin120` renders with Workbench on Mesa llvmpipe (OpenGL on the CPU) while engine3d
  uses lavapipe (Vulkan on the CPU). `views4`, `feedback` and `studio24` have no Blender adapter: their checks
  read per-object projected bounds that Blender does not report.
- **Scope.** Six stages is a lot. Each stage ships with its exit test; later stages may land as follow-up PRs.

## D. Rattle (anthropics/rattle): use only if needed

Checked at commit `3237c1496`. Rattle is Anthropic's verified, Rust-like language (Apache-2.0). **Not used in the engine for now:**
it is a research preview ("not maintained"), targets x86-64 Linux only (no wgpu, PyO3, macOS or Windows), builds
through Bazel with no package registry, and bootstrapping the compiler takes 4-6 hours on 12 cores / 32 GiB.
Possible later use, as a separate tool and never a build dependency: its verified ray tracer as an independent
*reference renderer* for image-correctness tests, or a verified kernel for one small, stable hot spot.

# engine3d: project brief

A self-contained description of the project as of December 2026, for someone joining
it cold (for example another AI assistant reviewing the design).

## What it is

engine3d is an **AI-first 3D creation engine**: in purpose like Blender, but built for AI
agents to drive rather than people. There is no GUI. An agent sends JSON requests ("make a
box, bevel its top edges, put a red material on it, aim a camera, render") and gets
structured JSON back: what changed, a scene hash, measurements, errors with the exact
field path and a hint, and rendered images with per-object pixel statistics.

Goals:
1. **Speed** against Sculta (a GPL-3.0 baseline, run only as an external process; no code
   copied) and headless Blender.
2. **Fewer agent calls and tokens**: one request can build, check and render.
3. **Good images**: GPU rendering with PBR materials, shadows, and opt-in quality options.
4. **Animation and rigging**: keyframes, rigid rigs, skinned meshes.
5. **Interchange**: one web page with its own viewer (export `html`), with the light of a path-traced render kept on the surfaces if asked (`baked_light`, also for GLB), glTF/GLB, FBX and USD import and export, STEP files from CAD programs (parts with names, places and colours, closed solids), DXF drawings as steps of a part, Blender's own .blend files read and written (without Blender; modifiers, Geometry Nodes, materials made of nodes, hair and particles, and rigs with constraints, inverse kinematics and drivers are worked out here), OBJ, STL, PLY and 3MF import, STL/3MF/OBJ/PLY of one moment (closed for 3D printers on request, and checked for what will go wrong on a given printer), STEP files with true round faces, measured drawings and DXF for workshops, plus a Blender bridge.
6. **A render feedback loop**: agents see what is on screen (pixel counts, bounds, IDs).

## Roles

- ChatGPT wrote the original design (`docs/design/DESIGN.md`).
- Claude (Claude Code) is the main engineer: it reviewed the design (`docs/design/REVIEW.md`,
  decisions A1 to A5), built every stage, and runs the tests and benchmarks.
- The owner makes the decisions where the two disagree; options are laid out with pros
  and cons.

Settled decisions: licence MIT OR Apache-2.0; Manifold as the default boolean kernel (with a
pure-Rust fallback, boolmesh); rotations accepted as quaternion, Euler degrees or axis-angle.

## Architecture

Rust workspace, one runtime shared by every front end, so the same transaction gives the
same scene hash through each.

| Crate | Role |
|---|---|
| `protocol` | Request and response types, JSON Schemas (`schemas/*.json`), op catalogue, parse hints |
| `geometry` | f64 polygon meshes with face tags, primitives, bevel, selectors, booleans (Manifold or boolmesh), topology (closed, genus, volume) |
| `import` | OBJ, STL, PLY, 3MF, glTF/GLB, FBX, USD, .blend readers |
| `sound` | Made noises, tunes from notes, WAV/MP3/Ogg reading, mixing, Opus |
| `scene` | Scene graph, transactional ops, undo/redo history, BLAKE3 scene hash, animation evaluation, inspect, scene check |
| `formats` | GLB, .blend, FBX and USD export, including animation and skins, on request ready for game engines; STL, 3MF, OBJ and PLY of one moment, checks for 3D printers, STEP, measured drawings and DXF |
| `runtime` | Applies requests, validates, dispatches outputs (inspect, check, render, film, export) |
| `render-wgpu` | Headless GPU renderer (wgpu): colour, object-ID and depth passes |
| `mcp` | MCP stdio server: tools `apply`, `inspect`, `render`, `artifact` |
| `python` | PyO3 module `engine3d` with type stubs |
| `cli` | `engine3d apply / serve / mcp / studio / schema / replay / gpu`; the studio is a window in the browser to see and change a scene, also while an agent works |

Also `bench/` (Python benchmark harness and an agent task suite) and `bridge/blender`
(GLB + sidecar JSON, tested both ways with Blender 4.0.2).

## The protocol

A request: `{"version":1, "scene":"s", "ops":[...], "outputs":[...]}`. Ops run as one
transaction: all apply or none do. Outputs run on the committed revision.

Ops: `mesh.box`, `mesh.cylinder` (with `top_radius` for cones and frustums),
`mesh.sphere`, `mesh.torus`, `mesh.plane`, `mesh.cushion`, `mesh.lathe`, `mesh.tube`, `mesh.rope` (ropes, chains, coil springs that hang and swing between moving things), `mesh.formula` (surfaces, tubes, solids and movement from a line of formula, like Geometry Nodes), `mesh.ocean` (open sea with wind waves, white caps, surf on beaches, wakes and boats that ride them), `mesh.terrain` (mountains, hills, valleys, islands, dunes and canyons worn by water, with lakes, rivers, level places and roads; whatever has `on` stands on it by itself, and `inspect` tells heights), `mesh.sweep` (an outline along a path: roads, rails, frames), `mesh.loft` (one smooth surface through several cross-sections: hulls, bottles, car bodies, handles), `mesh.sculpt`, `mesh.subdivide` (smooth and organic shapes), `mesh.modify` (a stack of changes: cut with a plane, close holes, pull like clay, sculpt with brushes that add detail where they go, follow a path, mirror, bend, twist, taper, shell, wire, extrude faces, repeat, name faces, formula, smooth, decimate, remesh, weld, wrap), `mesh.extrude`, `mesh.text`, `mesh.polygons`, `mesh.displace` (terrain, rocks), `mesh.unwrap`, `mesh.bevel`, `mesh.boolean`, `mesh.import`, `mesh.delete`, `render.settings` (defaults kept with the scene),
`scene.import`, `part.create` (a solid part from steps, with screw holes and real threads), `lightning.create`, `node.deform` (a whole object bent as one), `node.pattern` (rows, grids, rings, along a path), `motion.formula` (drivers: anything follows anything by a formula), `ground.tracks` (footprints, tyre tracks, wet prints), `flock.create` (birds, geese in a V, fish, butterflies, drones that keep together and go round things), `mesh.gear` and `gears.turn` (gears with real teeth that turn each other), `node.fade` (ghosts, things that appear and vanish), `value.animate` (lamps, sun, colours and glow over time, with easing and flicker), `node.move` (cars, trains and planes along a path, with rolling wheels, on terrain), `node.scatter`, `node.break` (cut into pieces), `physics.simulate` (falling, colliding, jointed (hinges, slides, ropes, springs, motors), breaking and soft bodies, explosions, stored as keyframes or as a settled heap), `mesh.drape` (cloth, at rest or in motion), `mesh.liquid` (water, honey: poured, splashing with spray and foam, at rest), `mesh.hair` (hair, fur, grass, in wind), `grass.create` (meadows with flowers before a camera, in wind), `mesh.tree` (oak, birch, pine, spruce, cypress, willow, palm, bush, in wind), `mesh.particles` (sparks, embers, rain, snow, dust, confetti), `volume.smoke` (smoke, fire), `volume.create` (clouds, fog), `volume.delete`, `node.create/update/delete/copy/make_unique` (one material, or several by face tag),
`material.create/update` (metal, glass that spreads colours, lacquer, velvet, wax, soap films), `material.nodes` (rust, moss, lava: formulas baked to textures, in place of a node graph), `texture.create`, `light.directional`, `light.sun`, `light.moon` (night with stars), `light.point`, `light.spot`, `light.area` (each for all things or for some only), `light.delete`, `camera.delete`, `camera.look_at`,
`house.create` (a floor plan becomes a house to walk through: walls, doors, windows, stairs, roof), `city.create` (a whole city with traffic, signals, trees and people), `node.decal` (labels, numbers and prints that stick to curved and moving things), `node.paint` (worn edges, rust, dirt, mud, moss, snow, stripes and sprayed strokes over finished things), `node.bake` (many parts, or a person who walks and talks, as one light mesh with one set of pictures), `camera.frame` (auto-fits nodes in view, or gives the isometric, front, side and top view without perspective, cut open for plans), `camera.move` (camera keys, orbits), `camera.track` (finds the camera of a real film or photo, so that things can stand in it), `track.set/delete` (keyframes), `character.create` (a clothed person with skeleton, face shapes, single hairs and skin with pores), `model.svg` (logos and drawings as coloured solids), `drawing.create` (sketches, handwriting, arrows and neon in marker, pen, pencil, chalk or brush that draw themselves, like Grease Pencil), `animal.create` (dog, cat, fox, horse, cow, deer with skeleton and fur), `creature.create` (dragons, aliens, trolls, giant spiders, snakes, birds and griffins with real feathers, and anything in between, with a skeleton, that walk, crawl, slither and fly), `model.create` (71 kinds of ready-made furniture, household things, vehicles, buildings and a room, with wheels, doors and lamps that work), `character.move` (characters that walk, run, jump, sit and wave; animals that walk, trot, gallop, jump, sit and lie), `character.play` (recorded movements from BVH, GLB, FBX or USD on any character), `character.ride` (people ride horses, bicycles, dragons: saddle, reins, pedals, getting on and off), `character.hold` (hands that take, carry and put down things, drink, eat and phone, and keep clear of tables), `character.speak` (lips, blinks and nods from words or a recording), `joints.swing` (hair, tails and chains that swing, with wind; people's hair and skirts by themselves), `skin.create/delete`, `mesh.shapes` and `shape.set` (shape keys),
`constraint.rest/align/offset/attach/inside/mirror/line/circle/look_at/upright/yaw/reach/frame/delete` (persistent one-way constraints, see below), `history.undo/redo`.

Constraints: `constraint.rest` keeps a node on top of another through moves, scaling,
animation, undo and export; `align`, `offset`, `attach`, `inside`, `mirror`, `line` and `circle` cover the other
translation rules, `look_at`, `upright` and `yaw` turn nodes, `reach` is IK for limbs, and `frame` and `look_at` also drive cameras and spot or area lights. One pass, no iterative solver, exact to 1e-6 m. They follow ChatGPT's
constraints design, with the owner-approved changes in
`docs/design/CONSTRAINTS.md`.

Outputs: `inspect` (nodes, world bounds, topology, cameras, lights), `check` (scene problems with
ready-to-apply fix ops), `render` (PNGs plus per-object `visible_pixels`, `pixels_through_glass`,
`projected_bounds`, `clipped`), `labels` on pictures and films (cards that name things, with lines that follow them), `compose` (views, photos, words and colours as layers, also grouped: cut-outs, stand-ins, masks, pictures inside letters, blending, green screens), `film` (shots joined to one .mp4 with dissolves, titles, slow
motion, music, noises and footsteps timed by the motion), `export` (GLB/BLEND/FBX/USDZ/USDA/STL/3MF/OBJ/PLY, optional Blender sidecar).

Conventions: metres, Y up, 30 fps, linear RGBA colours, primitives centred on their origin.
Meshes carry semantic face tags (`top`, `side`, ...) so edges are selected by meaning
(`{"between":["top","side"]}`), not by index.

## Agent-efficiency work

- Shorthands: a boolean operand can be just a mesh ID; keyframes are `[frame, [values]]`.
- `camera.frame` replaces manual camera maths.
- Errors carry the JSON path, close-match candidates, the op's field list and an example.
- MCP tool descriptions carry a compact conventions block; `detail: brief` responses by default.
- Measured with Claude subagents on four tasks (one trial each): tool calls 20 → 5,
  failed calls 3 → 1, interface output tokens about −59%. A fifth task (`tidy`, fix a
  messy scene using `check`) was solved in 2 calls with no failures.

## Rendering and quality

Forward PBR (glTF metal/roughness, GGX), analytic studio environment lighting, 2048² shadow
map, 4x MSAA, physical exposure, ACES tone mapping. Opt-in options keep the defaults fast:

| Option | Effect |
|---|---|
| `quality: "high"` | 2x2 supersampling and contact-hardening (PCSS) soft shadows, for the sun and for lamps (bulb `radius`) |
| `quality: "final"` | Whole light paths for each pixel, as Cycles makes its pictures, noise removed: soft shadows, all bounces, light gathered by glass and mirrors (caustics), a real lens. Slow: for the last picture |
| `tonemap: "neutral"` / `"agx"` | Khronos PBR Neutral keeps base colours as set; AgX is Blender's photographic look |
| `ground: true` | Shadow-catching floor that fades into the background |
| `ao` | Screen-space ambient occlusion (contact shadows); on with `high` when `bounce` is off |
| `bounce` | Bounced light traced on the CPU through the whole scene: many bounces, shadows, emissive materials as lamps, environment light only where it can reach; on by default with `high` |
| `grade` | Colours of the finished picture: `film`, `noir`, `vintage`, ... or exposure, contrast, saturation, warmth, vignette, grain |
| `drawn` | `cartoon`, `ink` or `pencil`: outlines, light in bands, hatching |
| `reflections` | Metal and glossy objects reflect the scene, traced per pixel; on by default with `high`. Glass (`transmission`, `ior`, colour by depth), see-through and fading things and light under the surface (`subsurface`) are traced at any quality; `coat` adds lacquer, `sheen` the edges of cloth |
| `glow` | Soft halo round bright emissive materials (flames, bulbs, neon); on by default with `high` |

The object-ID and depth passes and all stats are identical whatever the quality options.

Side by side with Blender 4.0.2 on the same two scenes
(`bench/results/quality_vs_blender/summary.md`): close to Eevee for matte, plastic and metal
objects in the sun, and close to Cycles in a lamp-lit room, bounced light included (patches
of the room are within about 8 sRGB levels of a converged Cycles render on average). A glass
of juice is within 7 levels on average.

Known gaps against Blender: caustics (light focused by glass or mirrors) only at `final` and only from lamps and glowing things, not from the sky, fades only in our own pictures and films, area lights
are rectangles only (at most 128 lights; 16 lamps and four suns casting shadows). Physics has rigid bodies, joints, cloth and
liquids that things float in, soft bodies, things that break, smoke and fire, but pieces do not break again, and soft bodies and cloth do not meet liquid. Loose hair strands sway in the wind; only the hair of ready-made characters swings. Particles do not push each other. Depth of field and motion blur work on the finished picture. Not started:
hand-made UV seams, and a user interface.

## Measured performance (software rendering, no hardware GPU on the build machine)

Against Blender 4.0.2 headless, median of 30:

| Case | engine3d | Blender |
|---|---:|---:|
| Box to GLB, warm session | 0.27 ms | 29.9 ms |
| 100 edits, warm session | 12.2 ms | 22.2 ms |
| 20-hole plate boolean, warm session | 13.0 ms | 170 ms |
| Same, cold process | 15.5 ms | 656 ms |

Against Sculta: 100 edits 4.1x faster (warm), 20-hole plate 2.2x faster with Manifold.
The 100-edit Blender comparison is not equal work (engine3d also validates, records
history and hashes on every step). Full method and caveats are in `bench/README.md`.

## Quality bar for every change

Each stage ships tests and a runnable example. `scripts/check_all.sh` runs 143 checks:
fmt, clippy (both kernels), release build, all tests, schemas up to date, every example,
the MCP and Python front ends, the Blender bridge, and the agent suite. Speedups are
only claimed from valid, same-work comparisons, and skipped checks are reported.

## Repository

`samyakb32-sys/ai-blender` on GitHub (branch `claude/blissful-sagan-d8qjx4`). Key docs:
`README.md`, `docs/design/DESIGN.md`, `docs/design/REVIEW.md`, `docs/design/HANDOFF.md`,
`bench/README.md`.

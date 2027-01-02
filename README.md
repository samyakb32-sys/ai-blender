# engine3d: an AI-first 3D creation engine

A headless 3D engine that AI agents drive through JSON commands. One persistent session
covers modelling, materials, lights, cameras, animation and export. Every edit is
transactional, deterministic and undoable, and returns structured results.

Rust core with headless GPU rendering (wgpu). Agents reach it through an MCP server, a
Python module (PyO3), a JSON-lines CLI, or Blender through a GLB bridge. Every front end runs
the same runtime, so one transaction gives the same scene hash through each.

- Design: [`docs/design/DESIGN.md`](docs/design/DESIGN.md) (ChatGPT), reviewed in
  [`docs/design/REVIEW.md`](docs/design/REVIEW.md) (decisions A1 to A5, all settled, are in section A).
- Baseline study: [`docs/design/SCULTA_NOTES.md`](docs/design/SCULTA_NOTES.md).
- Benchmarks: [`bench/README.md`](bench/README.md).

## Status

| Stage | Deliverable | State |
|---|---|---|
| 1 | Scene graph, box, transforms, inspect, JSON-lines, transaction history | **Done**: exit test in `crates/runtime/tests/stage1.rs` |
| 2 | Headless wgpu and camera | **Done**: exit test in `crates/render-wgpu/tests/stage2.rs` |
| 3 | Studio materials, lighting, shadows, ID pass, batch queue | **Done**: exit test in `crates/render-wgpu/tests/stage3.rs` |
| 4 | Cylinder, bevel, patterns, selectors, booleans, OBJ/STL/glTF import | **Done**: exit test in `crates/runtime/tests/stage4.rs` |
| 5 | Keyframes, rigid rigs, skins, animated GLB | **Done**: exit test in `crates/render-wgpu/tests/stage5.rs` |
| 6 | PyO3, MCP, Blender bridge | **Done**: exit tests in `crates/mcp/tests/framing.rs` and `crates/python/tests/test_stage6_same_hash.py`; bridge tests in `bridge/blender/tests` |

New here? [First steps](docs/GETTING_STARTED.md): get the program, look at it, and let an AI build with it.

## Build and run

```bash
cargo build --release
```

`python scripts/build_fast.py` takes about 25 minutes and builds the program as it is released, in `target/fast`: path
traced pictures take less time with it, and it is a quarter smaller than `cargo build --release` makes it.

This needs cmake, a C++17 compiler and network access the first time, for the Manifold
boolean kernel (see [Geometry](#geometry)). For a pure-Rust build with no C++:
`cargo build --release -p engine3d-cli --no-default-features --features boolmesh`.

Apply a request file (one JSON object, or JSON lines) and print one response per request:

```bash
target/release/engine3d apply docs/design/turntable.json --out out/
```

With `--out`, a picture or file without a `path` is saved under the name of its scene. `engine3d schema
mesh.box` prints the fields of one operation, `engine3d schema render` those of an output.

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

## The studio: see the scene and change it

![The studio: the list of objects, a park with a woman picked, her details, the commands and the timeline](docs/images/studio.jpg)

```bash
target/release/engine3d studio examples/cafe.jsonl --out out/
```

This prints an address, `http://127.0.0.1:7333/`, and opens it in your browser. Of a file only the
operations are done, not its renders and exports. Without one the scene starts empty.

- **To watch an agent work**, add `--studio` to `engine3d mcp` or `engine3d serve`. Everything it
  builds appears as it goes, and what you change there is in its scene too. The address is printed
  on standard error. The window lasts as long as that process.
- **Look around** by dragging, zoom with the wheel or two fingers, or look through a camera.
- **Pick** something in the picture or the list: the first click takes the whole thing (a person, a
  car), a second one the part under the pointer. Then move, lift, turn or scale it by dragging, or
  type numbers. Colours, roughness, lamps and cameras are changed on the right.
- **Add** people, animals, trees, furniture, vehicles and buildings. Undo and redo work for
  everything, an agent's steps included.
- **Render** makes the real picture from where you look (quick, high or final). **Save** gives the
  scene as commands (open it again with `engine3d studio FILE`), or as .blend, .glb, .fbx, .usdz, a
  web page or .stl.
- Every command, yours and the agent's, is listed below the picture; any can be typed there.
- On a phone-sized screen the panels sit under the picture, one at a time.

The picture in the middle is a quick one drawn by the browser (WebGL 2), as in the
[web page](#scenes-as-one-web-page) export: no bounced light or mirrored things, and smoke and liquids
as in GLB. Moving, hiding and recolouring show at once. Other changes make the view anew: about 4 s for the park above and 16 s for a city of 5,500 parts, on 4 cores without a graphics card. Meshes are not
edited point by point there, and keys are set by command.

An agent on `mcp --studio` is told the address, so it can pass it on. The server answers only to this machine, and refuses requests that another web page in the same
browser makes. `--port N` takes another port, `--port 0`
any free one; where 7333 is taken and no port was given, a free one is used. `studio` opens the browser by itself
when started from a terminal (`--no-open`: not).

## Rendering

A `render` output draws the committed revision offscreen and returns PNGs, one per
camera × frame × pass, in that order:

```json
{"kind":"render","cameras":["front","iso"],"frames":[0,30],"size":[512,512],
 "passes":["color","object_id","depth"],"path":"shots/turn"}
```

| Pass | Format | Content |
|---|---|---|
| `color` | 8-bit sRGB RGB | Metal/roughness PBR (GGX), up to 16 directional, point, spot or area lights, studio environment, shadows from the sun and every lamp, 4x MSAA, physical exposure, ACES tone mapping |
| `object_id` | 16-bit grey | 0 = background, `1..N` = drawn nodes in scene order |
| `depth` | 16-bit grey | distance along the view axis in mm, 0 = background, clamped at 65.535 m |

`"gif": {"from": 0, "to": 57, "step": 3}` in place of `frames` makes one looping moving
picture per camera, at the scene's speed (GIF, so at most 256 colours a frame). `"video"` with
the same fields writes an `.mp4` instead: every frame, full colour, a tenth of the size (AV1,
which current browsers, phones and VLC play; iPhones and Macs only from the A17 and M3 chip on;
no sound: see [Films](#films-several-shots-with-sound)). `"apng"` writes an animated PNG: full
colour, sharp, larger than a GIF, and with soft see-through edges; browsers and most chat programs
play it. 70 frames of 480 x 480 take 17 s here, drawing included.

![Two turning gears](docs/images/gears.gif)
*`examples/gears.jsonl`*

The first image of each view also lists every drawn node with its `object_id`,
`visible_pixels` (counted from the ID pass, so occlusion counts), `pixels_through_glass`
(where it shows through glass in front of it; left out when 0), `projected_bounds` in
pixels and `clipped` (crosses an image edge or the near plane). Off-screen nodes are
listed too, with 0 pixels, so an agent can see where a missing object went. With `path`
the files are written as `{path}_{camera}_f{frame:04}_{pass}.png` under `--out`; with
`"inline": true` the bytes come back as base64. Identical scenes give byte-identical
PNGs on the same machine.

### Shading, shadows and exposure

- **Materials**: glTF metal/roughness. Cook-Torrance with GGX, height-correlated Smith
  visibility and Schlick Fresnel. `alpha_cutoff` discards fragments below it (glTF `MASK`),
  and light falls through the holes.
- **Glass**: `transmission` (0..1) and `ior` (1.5 glass, 1.33 water), always traced; see
  [Glass and reflections](#glass-and-reflections).
- **Lacquer, cloth, skin and wax**: `coat`, `sheen` and `subsurface`; see
  [Lacquer, velvet and wax](#lacquer-velvet-and-wax).
- **Environment** (`preset`): `studio` (default) is a built-in analytic studio: a
  grey gradient plus four soft boxes, used for diffuse and specular image lighting
  (split-sum). `flat` is an even grey sky; `none` is black (direct light only). Its
  brightness follows the key light, so a scene stays balanced when `lux` changes.
- **Shadows**: each of the four strongest suns with `shadows` on (or the default key light,
  when a scene has no lights) gets a 2048² shadow map fitted to the drawn objects, with 3x3 PCF. It is
  drawn once per frame and shared by all cameras, and reused across requests while the
  light and the shadow casters are unchanged. The strongest sun gets a finer map per camera on top,
  round what it looks at (aim it at the subject), so that a small part on a table has smooth shadow
  edges. Where a scene is larger than 40 m there are two more, right before the camera and within a
  sixth of the scene, so that a car in a valley has the shadow of a car. In the
  valley test that made a small standard picture about 30 % slower. With `quality: "high"` a sun
  is as narrow as the real one under `preset: "sky"`, and like a large lamp elsewhere. Turn shadows
  off per light with `"shadows": false`.
- **Exposure**: physical, in EV100 (`exposure = 1 / (1.2 · 2^EV)`). Set
  `"exposure_ev100": 11.5` on the render output, or leave it out and it is chosen so that
  a white surface facing the key light comes out at 0.9 before tone mapping. The value
  used is reported, so an agent can pin it for a sequence.
  From there one more is half as bright. Sunny outdoors is 14 to 15, overcast 12 to 13, dusk 8
  to 10, a lit room at night 5 to 8, a street at night 3 to 6, moonlight -2 to 1.
  Indoors by day (a roof overhead, little sky in sight) it is measured, as a camera does: 7 to 11.
  So it is in rooms lit by lamps alone (`preset` `none`, or `sky` with `light.moon`): 2 to 7, darker
  without `bounce`. Lamps that change over time keep one exposure, by the brightest moment.
- **Anti-aliasing**: the colour pass uses 4x MSAA. The ID and depth passes are not
  multisampled, so every pixel holds one exact object ID.

### Picture layers

![A room as a picture, as plain paint, as directions and as finish](docs/images/layers.jpg)
*`examples/layers.jsonl`: one view as `color`, `base_color`, `normal` and `surface`*

`passes` gives one view several times, for compositing, relighting and picture programs:

| Pass | What a pixel says | PNG |
|---|---|---|
| `color` | The picture | 8-bit RGB |
| `base_color` | The paint of the surface, without any light (sRGB) | 8-bit RGB |
| `normal` | Which way it faces, with normal maps: red X, green Y (up), blue Z of the world, `value / 127.5 - 1` | 8-bit RGB |
| `surface` | Red occlusion, green roughness, blue metalness, as in glTF | 8-bit RGB |
| `depth` | Millimetres in front of the camera, 0 where nothing is, up to 65.5 m | 16-bit grey |
| `object_id` | The number of the object, as in `objects` of the answer | 16-bit grey |
| `exr` | All of these and more in one file, with the light as it is: [below](#exr-files-for-film-programs) | EXR |

- All but `color` tell of what stands nearest: of glass its own surface, nothing of smoke. They never mix
  two objects in a pixel, so their edges are stepped, with `quality: "high"` too.
- Light, tone mapping, grading and drawn looks change only `color`. The floor of `ground` is in the three
  surface layers (not with `transparent` or a photo around), but has no `object_id` and no `depth`.

### EXR files for film programs

![A table with a glowing ball: the light, the same much darker, plain colours, directions, distances and masks](docs/images/exr.jpg)
*[`examples/exr.jsonl`](examples/exr.jsonl): one file holds all of these. Six times darker (top right) the lamp is still as bright as it was, where a PNG would have turned grey*

With `quality: "final"`, `"passes": ["color", "exr"]` also writes `{path}_{camera}_f0000.exr`, one file a frame,
as Nuke, Fusion, Affinity, Photoshop and Blender's compositor read them:

| Layer | What it holds |
|---|---|
| `R G B A` | The light without its noise, before tone mapping: 1 is white at the exposure told in `comments`, lamps are far above. `A` is below 1 only with `transparent` (colours are multiplied by it) |
| `noisy` | The same before the noise was taken out |
| `albedo` | The paint of the surfaces; in mirrors and behind glass, of what is seen there |
| `normal` | Which way they face, -1 to 1 along the world's axes |
| `depth.Z` | Metres in front of the camera, 1e10 where nothing is |
| `position` | Where in the world that is |
| `CryptoObject`, `CryptoAsset`, `CryptoMaterial` | Cryptomatte: soft masks by name, for every node, every whole thing (a mug, a person, a car) and every material. The floor is called `ground` |

- To change only the blue ball afterwards: a Cryptomatte node, `blue_ball`, done. The masks Blender makes
  from these files are the same as ours, number for number.
- Glow, glare, grading, labels and motion blur belong to the finished picture and are not in the file (a
  warning says so). Depth of field is. Shadows that `transparent` leaves on the floor are only in the PNG.

### Lights

Four kinds, up to 128 lights in all. Of more, the suns stay and the lamps that shine brightest near
the cameras. Up to 16 lamps cast shadows (`shadows: false` leaves one out). A warning tells of both:

- `light.sun`: the sun at a height above the horizon (`elevation_deg`, `azimuth_deg`), with the
  strength and colour it has there. See [Sky](#sky).
- `light.moon`: moonlight, and in the sky its disc and stars. See [Night](#night).
- `light.directional`: a sun of your own. `direction`, `lux` (default 10000). Up to four suns
  cast shadows, the strongest ones with `shadows` on; more light without (with a warning).
- `light.point`: a bulb. `position`, `lumens` (default 800, a 60 W bulb), optional `range`
  in metres (glTF's smooth fade to zero). Light falls off with the square of the distance.
  Every point light with `shadows` on (the default) gets its own cube shadow map (six 512²
  faces, 6 MB, re-drawn only when that light or a caster moves). Each lamp adds about 65 ms
  to a 900x600 `high` frame on llvmpipe and about 3 ms at `standard`. `radius` is the size of the bulb in metres (default
  0.03): with `quality: "high"` its shadows are sharp where objects touch and widen with
  distance, more so for a bigger bulb, so a lamp shade fades out softly on the wall. 0 keeps
  hard edges, and `standard` ignores it. In a room lit by one lamp it takes a 900x600
  `high` frame from 1.08 to 1.43 s on llvmpipe (median of 7).
  Lamps cannot be seen themselves: put a small ball with an `emissive` material at the same
  place. A solid that glows lets the lamp inside it shine; a shade still casts its shadow.
- `light.spot`: a point light masked to a cone, aimed with `direction` (default straight
  down) or `target`. `angle_deg` is the full cone (default 45), `blend` the edge softness
  0..1 (default 0.15), as in Blender; `lumens`, `range`, `radius` and `shadows` as for points.
- `light.area`: a glowing rectangle, for windows, softboxes and ceiling panels; see
  [Area lights](#area-lights).

With no lights the renderer adds a default sun. The studio environment always adds soft
fill; render with `"preset": "none"` for a night or interior look lit by the scene's own
lights alone. Auto exposure ranks a point light by the illuminance it gives the centre of
the scene.

```json
{"op": "light.point", "id": "bulb", "position": [0, 1.6, 0.2], "lumens": 1600}
```

```json
{"op": "light.spot", "id": "key", "position": [2, 2.5, 1], "target": [0.4, 0, 0.2], "angle_deg": 40, "lumens": 6000}
```

| Point light (1600 lm) | Spot light (6000 lm, 40°) |
|---|---|
| ![A bulb over a box and a ball](docs/images/point_light.png) | ![A spot aimed at the ball](docs/images/spot_light.png) |

Both: `"preset": "none"`, `quality: "high"`, `tonemap: "agx"`. GLB export writes them as
`KHR_lights_punctual` point and spot lights (candela = lumens / 4π), which Blender imports
with the same cone, blend and aim. glTF has no field for the bulb's `radius`, so that is not exported.

`light.delete` takes lights away: `{"op":"light.delete","id":["key","lamp_*"]}`; `camera.delete` cameras.

### Lamps like real ones

![Warm downlights and a cool wall lamp; a car's headlights and a hand torch](docs/images/lamps.jpg)

*[`examples/lamps.jsonl`](examples/lamps.jsonl): kelvin, profiles, and lamps on a car and in a hand*

- `kelvin`, on every light but the sun and moon: candle 1900, bulb 2700, halogen 3200, neutral 4500,
  daylight 6500 (white), shade 9000. The lumens stay what they say; `color` still multiplies.
- `profile`, on `light.point`: which way how much of the light goes, as with a real fitting.
  Ready-made ones are `downlight`, `narrow`, `flat`, `wide` (street, office), `up_down` (on a wall),
  `shade` (a table lamp), `torch` and `headlight` (low beam: dark above its height). Or the path of a
  maker's `.ies` file (LM-63, type C), whose lumens count unless you give `lumens`. It points
  straight down unless `direction` or `target` says otherwise; `turn_deg` turns it about that way.
  Every quality uses it, bounced and traced light too.
- `parent`, on point, spot and area lights: a node the lamp goes along with. `position`, `direction`
  and `target` are then in that node's own space. It works on joints too. The lamp is copied and
  deleted with its node; give the light again without `parent` to let it go. Lamps of ready-made
  models that shine go along with their model.

```json
{"op": "light.point", "id": "beam", "parent": "car", "position": [0.66, 0.66, 2.3],
 "direction": [0, -0.02, 1], "profile": "headlight", "lumens": 1100, "kelvin": 4800}
```

```json
{"op": "light.point", "id": "torch", "parent": "tom_hand_r", "position": [0, -0.14, 0.02],
 "direction": [0, -0.75, 0.65], "profile": "torch", "lumens": 120}
```

In GLB, FBX and USD a lamp hangs on its node and moves with it. Those files cannot hold a profile,
so the lamp shines every way alike there (a warning says which).

### Lamps for one thing, and things that hide

![A cat with a red rim of light, lamps out of focus as hexagons, a chrome ball](docs/images/lens.jpg)
*[`examples/lens.jsonl`](examples/lens.jsonl): below, the red lamp is for the cat alone, and the ball mirrors a glowing card that the camera does not see*

```json
{"op": "light.spot", "id": "rim", "position": [-1.6, 1.3, -1.4], "target": [-0.1, 0.2, 0], "lumens": 5000, "color": [1, 0.12, 0.06], "only": "cat"}
{"op": "node.create", "id": "card", "mesh": "sheet", "material": "softbox", "hide_from": ["camera"]}
```

- `only` and `except` on any light name the nodes it is for, with all below them: Blender's light
  linking. Such a light still throws the shadows of everything. Up to 24 different lists. A lamp with
  `only` leaves smoke and the `ground` alone; the light that things send on (`bounce`) goes everywhere.
- `hide_from` takes a node, and all below it, out of what the `camera` sees, out of `reflections` (with
  glass and bounced light) or lets it throw no `shadows`, in any mix; `[]` brings it back.
- Copies are lit and hidden like the first. Files hold neither; the export says so. Tests: `crates/render-wgpu/tests/lens.rs`.

### Area lights

![A vase, a steel cloche, a copper ball, a glass of water and a lemon in window light](docs/images/area_lights.jpg)
*[`examples/area_lights.jsonl`](examples/area_lights.jsonl): a large window on the left and a
narrow blue strip on the right. Both show in the steel.*

```json
{"op": "light.area", "id": "window", "position": [-2, 1.5, 0], "target": [0, 0.5, 0], "size": [1.2, 1.5], "lumens": 4000}
```

`position` is the centre and the light shines from the front only, aimed with `direction`
(default straight down) or `target`. `size` is width and height in metres (default 1 x 1), the
width level; `roll_deg` turns it. A bigger light is softer, not brighter: `lumens` (default
800) is its whole output. `constraint.look_at` with `light` keeps it aimed at a node.

- The camera does not see the light itself, but mirrors and glossy surfaces show it in its
  true shape; `"reflections":false` leaves it out of them. For a panel that can be seen, put a plane with an `emissive` material just
  behind it.
- Unshadowed light is exact for matte surfaces and closely fitted for glossy ones (linearly
  transformed cosines). With a bulb as the yardstick, brightness over a floor
  matches Blender Cycles to within 1% (median).
- With `quality: "high"` shadows are traced to the whole rectangle and pick up the colour of
  glass. At `standard`, with `"bounce": false` or above 8 million triangles, they come from a
  shadow map that takes the light for a disc of the same area: soft, but a long strip
  softens its shadows evenly in all directions, and wide ones can look grainy.
- Rectangles only: no discs, no picture on the light.
- glTF has no area lights. GLB files get the nearest it has, a spot of 180 degrees; the
  Blender bridge restores the real area light from the sidecar.

On llvmpipe each one added about 0.35 s to a 900x600 `standard` frame and 0.65 s to a `high`
one, against about 0.02 s and 0.14 s for a bulb. Tests: `crates/render-wgpu/tests/area.rs`.

### A whole room

[`examples/reading_corner.py`](examples/reading_corner.py) builds this in one request
(about 1,200 ops, no downloaded assets) and renders it at `high` with `agx`:

![A reading corner at dusk: armchair, lamp, bookcase, and a cat asleep on the ottoman](docs/images/reading_corner.jpg)

### Quality options

Defaults favour speed for the check-and-fix loop. Eight per-render options buy image
quality for final pictures without slowing the defaults:

| Option | Default | Alternative |
|---|---|---|
| `quality` | `standard`: 4x MSAA, 3x3 shadow filter | `draft`: a look while building, see [below](#drafts-a-look-after-every-step); `high`: also 2x2 supersampling (box-filtered in linear light) and contact-hardening shadows (PCSS: crisp where an object touches a surface, softer further away); `final`: whole light paths, for the last picture, see [below](#final-quality-light-followed-path-by-path) |
| `tonemap` | `aces`: filmic, desaturates bright colours | `neutral` (Khronos PBR Neutral): base colours come out as set; `agx`: Blender's default view transform, photographic; `standard`: no curve, exactly the colours as they are, what is brighter than white is cut off |
| `background` | dark grey `[0.045, 0.05, 0.06]` | any linear RGB 0..1, shown as set whatever the exposure and tone mapper; `ground` fades into it. It gives no light and is not reflected |
| `transparent` | `false` | `true`: a PNG (also `apng`, `gif`) with alpha and nothing behind the objects: see [Cut-outs](#cut-outs-nothing-behind-the-objects) |
| `ground` | `false` | `true`: matte floor at y = 0 (or under the lowest object) that receives shadows and fades into the background |
| `ao` | on with `high` and `bounce: false`, else off | cheap stand-in for `bounce`: ambient occlusion: darkens creases, inside corners and the floor where objects touch it |
| `bounce` | on with `high` and indoors by day, else off | bounced light, traced through the whole scene: one lamp fills a room, a wooden table warms the bottom of a white cup, emissive materials light what is near them, and the environment lights only what it can reach. Details below |
| `reflections` | on with `high`, off with `standard` | metal (roughness up to 0.45) and glossy objects (up to 0.3) reflect the other objects and the floor, traced per pixel, mirrors in mirrors included. Glass is traced whatever this says |
| `glow` | on with `high`, off with `standard` | a soft halo round `emissive` materials that are brighter than the tone mapper's white: a peak above 2 for `aces`, 1 for `neutral`, 4 for `agx`. Flames, bulbs, neon and screens; about 30 ms at 900x600 |

`render.settings` keeps any of these, and `camera`, `size`, `preset` and `exposure_ev100`, with
the scene: a render uses them for what it leaves out. Sending it again replaces them all, and
undo restores them. `inspect` lists them under `render`. A scene with one camera needs no `camera` at all.

```json
{"op": "render.settings", "camera": "cam", "size": [900, 700], "background": [0.55, 0.72, 0.62], "ground": true, "tonemap": "agx"}
```

`projected_bounds` are identical at either setting, and `visible_pixels` match to within
edge pixels (an ID is chosen per pixel by majority of its samples), so an agent can frame
at `standard` and render the final image at `high`. The floor is never an object and never
written to the object-ID or depth pass. Measured on the CI software rasteriser (llvmpipe),
8 frames at 512x512: `standard` 160 ms, `high` 477 ms, `high` + `ground` + `neutral`
606 ms, `standard` + `ground` 178 ms (median of 3). Tests: `crates/render-wgpu/tests/quality.rs`.

| `standard` | `high`, `ground`, `neutral` |
|---|---|
| ![standard](docs/images/quality_standard.png) | ![high](docs/images/quality_high.png) |

### Drafts: a look after every step

`"quality": "draft"` draws with the processor alone. There is no graphics driver to start, so the
first picture of a fresh command does not wait for one, and it works with `--no-gpu` and on
machines that have none. It shows shapes, colours, textures, holes in leaves, simple glass and metal, and one
shadow from the strongest sun (or from over the viewer's left shoulder); `objects` reports
visible pixels and boxes as always. `ground`, `background`, `transparent`, `labels`, `gif`,
`apng`, `video`, `panorama` and films work.

![draft](docs/images/draft.jpg)

A mug of a few parts, 700 x 700: the whole command took 0.05 s on four cores, with the program's
start; a room with a person about 0.2 s, a city of millions of triangles about 2 s.

A render in a scene without any camera, of any quality, is taken by one that sees everything from the front, right and
above (`view`; it does not stay in the scene), so a first look needs no camera at all:
`{"kind":"render","quality":"draft"}`.

It leaves out lamps, exposure, photos around, mirrored things, smoke and fire, grading, focus and blur, and says so
in `warnings` where the scene or the request has them. Other passes than `color` are refused.
Example: `examples/draft.jsonl`. Tests: `crates/runtime/tests/draft.rs`.

### Final quality: light followed path by path

![A red goblet, a glass ball, a green vase and a gold ring on a table, fairy lights out of focus behind](docs/images/final.jpg)
*[`examples/final.jsonl`](examples/final.jsonl) with 128 samples: the bright spot in the ball's shadow and the red streak are light that went through the glass.*

```json
{"kind": "render", "camera": "cam", "size": [1080, 720], "quality": "final", "samples": 128, "tonemap": "agx", "focus": {"node": "ball", "f_stop": 1}}
```

`standard` and `high` draw the scene and add shadows, reflections and bounced light to it one by
one. `final` makes every pixel out of `samples` light paths (4 to 4096, default 64) that turn
at whatever they meet, as Blender's Cycles does, and then takes out the noise that is left.

- So everything that light does comes together: soft shadows of every lamp and glowing thing, rough
  reflections in rough reflections, coloured light between things, and light that glass and
  polished metal gather into bright spots and lines (caustics), in the shadow they really have.
- `focus` is a real lens: lamps out of focus become discs, and what is behind an edge shows.
- Draw with `standard` or `high` until the scene is right. `final` takes tens of seconds to
  minutes for a picture: the one above took 157 s on 4 processor cores (no graphics card).
  16 samples show how it will look; 128 to 400 make smooth glass and dim rooms.
- Everything else is as at `high`: sky, haze, clouds, smoke, fur, landscapes, people, `transparent`, 360 degree
  and flat cameras, films. IDs, depth and statistics are the same. `render.traced_paths` counts the paths.
- A box with a lamp, glass, gold and glossy blue, against 1024 samples of Cycles 4.0.2: 1.7 of 255
  levels apart on average with 256 samples, 6.8 at the worst hundredth of the pixels (`high`: 2.1 and 15.4).
- Limits: light is gathered only by glass and polished metal up to 24 m across, the 48 largest,
  and only from lamps, the sun and glowing things, not from the sky. Thin sheets (window panes)
  let light straight through. Smoke is lit as `high` lights it. Leaves of far trees are thinned to what the picture can show. After a
  few turns a path ends in the bounced light that `high` uses. `samples` needs `final`, and `drawn` looks
  have no paths.

### Glass and reflections

![Bottle, vase, a glass of juice, chrome, brass and glass balls, and a frosted pane](docs/images/glass.jpg)
*[`examples/glass.jsonl`](examples/glass.jsonl): every glass here is one material with `transmission: 1`.*

```json
{"op": "material.create", "id": "bottle_green", "base_color": [0.25, 0.65, 0.35, 1], "transmission": 1, "roughness": 0}
```

A ray per rendered pixel is mirrored off metal and gloss, and split at glass into a mirrored
and a bent part (exact Fresnel reflectance, total reflection inside, up to 32 surfaces). What
it meets is lit like everything else: lamps with shadows, bounced light, more mirrors and
glass. `roughness` spreads the rays: brushed metal, frosted glass.

- Closed meshes are solid glass and bend light; open ones (a `mesh.plane` as a window pane)
  are thin sheets that do not. `base_color` tints once per object or sheet; `attenuation_color` tints by thickness.
- A drink is its own closed mesh a hair smaller than the inside of its glass.
- Lamps shine through glass and pick up its colour. Their light is not focused: a glass ball
  casts a pale shadow with a dark rim, without the bright spot in the middle (caustics).
- IDs, depth and all stats treat glass like any other object; what lies behind it counts as
  hidden, and `pixels_through_glass` says how much of it can be seen.
- GLB files carry glass as `KHR_materials_transmission`, `KHR_materials_ior` and
  `KHR_materials_volume`.
- Above 3 million triangles (8 with bounced light) nothing is traced: the render warns, and reflections and glass
  show only the environment.

### Rainbows: prisms, soap bubbles, heated metal

```json
{"op": "material.create", "id": "crystal", "base_color": [1, 1, 1, 1], "transmission": 1, "ior": 1.6, "roughness": 0, "dispersion": 0.6}
{"op": "material.create", "id": "soap", "base_color": [1, 1, 1, 1], "transmission": 1, "ior": 1, "roughness": 0, "iridescence": 1}
{"op": "material.create", "id": "titanium", "base_color": [0.6, 0.58, 0.55, 1], "metallic": 1, "roughness": 0.25, "iridescence": 1, "film_ior": 2.4, "film_nm": [120, 330]}
```

*In the picture under [Lamps for one thing](#lamps-for-one-thing-and-things-that-hide): the prism, the bubbles and the cup.*

- `dispersion` is how much more glass bends blue than red, as 20 over the Abbe number: window glass
  0.33, crystal 0.6, diamond 0.36; more for show. Seen at `high` and `final`; at `final` the light of a
  lamp also leaves a prism as a spectrum. What only bounces off stays white.
- `iridescence` (0..1) lays a film as thin as light is long over a surface, `film_nm` thick: a number, or
  `[thin, thick]` (default `[200, 650]`), thin on top and thick below, with swirls. `film_ior` is what it
  is made of: soap 1.33, oil 1.5, oxides on heated metal 2.4. A film of the same `ior` as what is under
  it has no colours. At any quality.
- Beside Cycles (Blender 5.3.1), a film on glass or on something black has the same colours at every
  angle, to about 0.001 up to the outermost edge (one value of 24 was 0.02 off). On metals they are similar, not the same: Cycles
  knows more about how metals mirror.
- GLB holds both (`KHR_materials_iridescence`, `KHR_materials_dispersion`), FBX and .blend files are read
  with their films, USD and the web page do without. The swirls go by the way a surface faces, so
  a flat pane has one even colour.

### See-through things and fading

![A sheet ghost comes through a wall, drifts past a candle and fades away](docs/images/ghost.gif)

![A stepped block of sea-green glass, a glass of tea and a ruby, darker where they are thicker](docs/images/depth.jpg)
*`examples/see_through.jsonl`: the ghost is five nodes that fade as one; the glass is coloured only by its depth.*

```json
{"op":"node.fade","node":"ghost","keys":[[0,0],[24,0.6],[92,0.6],[118,0]]}
{"op":"material.create","id":"tea","transmission":1,"roughness":0,"ior":1.34,"base_color":[1,1,1,1],"attenuation_color":[0.88,0.34,0.05],"attenuation_distance":0.14}
{"op":"material.create","id":"film","base_color":[0.2,0.4,0.9,1],"opacity":0.4}
{"op":"material.nodes","id":"glow","alpha":"1-smoothstep(0.1, 0.5, length(uv-vec3(0.5,0.5,0)))","alpha_blend":true}
```

- `node.fade` makes a node and all below it see-through, for good (`opacity`) or over frames (`keys`).
  They fade as one picture: no insides, no far sides. Shadows fade along.
- `opacity` on a material is for foil and gauze: both sides show, and what is between them. It does
  not bend light; for glass use `transmission`.
- Holes of `alpha_cutoff` are there for light too, from the sun, lamps and in reflections: lace, fences,
  leaves on a card, or a lantern whose stars are one SVG (`examples/lantern.jsonl`):

![A lantern throws stars on the wall and floor](docs/images/lantern.jpg)

With `quality: "final"` light that only few paths find, such as what leaves a lantern through its
holes, is shared out over the surface it falls on. It is neither lost nor left as white dots:

![The lantern at final quality, before and now: the walls glow evenly](docs/images/lantern_final.jpg)

Beside Cycles, the faint glow that such a shut-in lamp leaves around its stars is right at `final`
and nearly twice as strong at `high`.

- `alpha_blend` takes the alpha of a picture or formula as it is, with soft edges; `alpha_cutoff`
  makes it holes instead.
- `attenuation_color` is what is left of white light after `attenuation_distance` metres of glass or
  liquid: thin parts stay pale, deep ones get strong. The object must be closed.
- Materials keep all this in GLB, foil and soft pictures also in FBX and USD (FBX: `opacity` only).
  No file format holds a fade: exports say which nodes are solid in them.

### Cut-outs: nothing behind the objects

![A dog and a glass bowl over a checkerboard, a poster and stripes](docs/images/cutout.jpg)
*`examples/cutout.jsonl`: two PNGs with alpha, laid over other pictures afterwards (the backgrounds are not from the engine)*

```json
{"kind":"render","camera":"cam","transparent":true,"ground":true,"quality":"high","path":"dog"}
```

- For web pages, slides, thumbnails, stickers and game icons. The colour picture gets an alpha
  channel (not premultiplied); the other passes stay as they are.
- `ground: true` leaves only the shadows of the floor, from the sun, lamps, area lights and glass.
- Edges, fur, glass, smoke, glow, blur, `fade` and shadows are as see-through as they should be when the
  picture is laid over another the way browsers, paint programs and `compose` do it (by the numbers in the
  files, not in linear light). In the tests it then differs from the picture with that `background` by
  0.2 of 255 levels on average, by up to 13 at single edge pixels, and more where edges are blurred.
  Coloured glass is see-through equally for all three colours, since a PNG has one alpha.
- The sky or photo gives light and reflections but does not show. The floor still shows in mirrors.
- It renders everything twice, so it takes twice as long. `grade` works on the objects alone.
- Moving: `apng` keeps the soft edges and shadows; in a `gif` a pixel is there or not, so its edges are
  hard and its shadows are dots. Or ask for `frames`: one PNG each.
- Not with `background`, `video`, films, or `drawn` ink and pencil (those are on paper; cartoon works).

### Cartoons, ink and pencil

![A woman and a dog walk through a cartoon meadow](docs/images/cartoon.gif)
![The same scene in ink and in pencil](docs/images/drawings.jpg)
*[`examples/cartoon.jsonl`](examples/cartoon.jsonl): one scene, three values of `drawn`.*

```json
{"kind": "render", "camera": "cam", "preset": "sky", "drawn": "cartoon", "gif": {"from": 0, "to": 78, "step": 3}}
{"kind": "render", "camera": "cam", "drawn": {"style": "cartoon", "bands": 2, "lines": 4, "line_color": [0.1, 0.01, 0.2]}}
```

- `drawn` works for pictures, GIFs, films (`look`) and `render.settings`: `cartoon`, `ink` or
  `pencil`, or an object with `style`, `lines` (pixels, default height / 320, 0 for none),
  `line_color` and, for cartoons, `bands` (1 to 8 steps of light, default 3).
- Lines go around objects, where one part passes in front of another, and along sharp edges.
  They are found in the finished picture and are equally wide near and far. Small things
  (eyes far away) get none, and lines that would fill a hand far away get thinner.
- Hair and fur are outlined as one with the body. Glass stays as it is, with an outline.
- Strokes keep their place in the picture while things move behind them.
- Pictures are rendered at twice the size, as with `quality: "high"`. IDs and depth do not
  change.

### Colour grading

![The café as it is, in black and white, faded, and with orange lights on teal shadows](docs/images/grade.jpg)
*[`examples/grade.jsonl`](examples/grade.jsonl): the same picture as it is, `noir`, `vintage` and `blockbuster`.*

```json
{"kind": "render", "camera": "cam", "quality": "high", "grade": "blockbuster"}
{"kind": "film", "path": "short.mp4", "look": {"grade": {"style": "film", "exposure": 0.3, "grain": 0.1}}, "shots": [{"camera": "cam", "from": 0, "to": 90}]}
```

- Styles: `film`, `warm`, `cold`, `vintage`, `noir`, `dream`, `blockbuster`. An object takes a
  `style` and changes to it, or starts from nothing.
- `exposure` (stops), `contrast`, `saturation`, `warmth` (blue -1 to orange 1), `tint` (green -1
  to magenta 1), `shadows` and `highlights` (colours the dark and bright parts lean to),
  `vignette`, `grain`, `sharpen` and `fringe` (0 to 1).
- It is the last step, on the picture as shown: light that was burnt out stays white. Set
  `exposure_ev100` for that. The grain is new in every frame and the same in every run.

### Lacquer, velvet and wax

![A lacquered toy car, a jade rabbit on a velvet cushion and a burning candle on a varnished table](docs/images/finishes.jpg)
*[`examples/finishes.jsonl`](examples/finishes.jsonl)*

```json
{"op": "material.create", "id": "car_paint", "base_color": [0.55, 0.015, 0.02, 1], "metallic": 0.5, "roughness": 0.45, "coat": 1}
{"op": "material.create", "id": "velvet", "base_color": [0.03, 0.02, 0.12, 1], "roughness": 1, "sheen": [0.35, 0.3, 0.95], "sheen_roughness": 0.3}
{"op": "material.create", "id": "wax", "base_color": [0.9, 0.72, 0.5, 1], "roughness": 0.45, "subsurface": 0.03, "subsurface_color": [1, 0.5, 0.22]}
```

- `coat` (0..1, `coat_roughness` default 0.03) lays clear lacquer over the material: car paint,
  varnish, glaze, wet things. It has its own highlights, and with `quality: "high"` it mirrors
  the scene.
- `sheen` is the colour of the light at the edges of cloth (velvet, satin, felt), and
  `sheen_roughness` how widely it spreads.
- `subsurface` is how far light travels under the surface, in metres: skin 0.008, marble 0.01,
  wax 0.02, leaves 0.002. Shadows get soft edges and thin parts glow with a light behind them.
  `subsurface_color` says how far each colour gets (skin `[1, 0.35, 0.2]`); without it, as the
  base colour. Rays probe the body around each pixel (Burley's diffusion), at any quality, so
  such objects take longer. Metal and glass ignore it. Light passes only through the object
  itself. In mirrors and through glass it shows too: juice or milk in a glass glows softly.
- GLB carries coat and sheen as `KHR_materials_clearcoat` and `KHR_materials_sheen`, USD the
  coat only. `subsurface` in GLB and all three in FBX are kept for this engine; other programs
  show the plain colour.

Tracing runs on the CPU. On the build machine (4 cores, llvmpipe), against the cube-map
probes it replaced, at `high`: the smooth shapes scene 1.4 s (was 1.5 s), the reading corner
3.1 s (3.1 s), a metal cube filling much of a 1024x1024 image 1.3 s (0.7 s). The picture
above takes 4 s at 1200x720. Tests: `crates/render-wgpu/tests/glass.rs`.

### Bounced light

Bounced light is traced on the CPU, so it is the same on every GPU. Each frame, all triangles
go into a bounding volume hierarchy; rays from a few thousand points in view (dense near
corners, sparse on open surfaces) find which surfaces light them, on screen or not; those
get their direct light with shadow rays, and up to eight further bounces follow between
coarse groups of surfaces that see each other (inside and outside of a lantern are two). Small bright things such as bulbs are sampled directly, like lamps.
In a closed sphere, where the exact answer is known, it is right to within 3%. It replaces the
unshadowed ambient light of `standard`, so a closed room is dark unless something lights it.
Cost on a 4-core machine with llvmpipe, median of 7: the reading corner at 900x600 takes 2.3 s,
or 1.3 s with `bounce` off and `ao` in its place; a table with four objects at 960x480 takes
0.40 s or 0.34 s; twelve spheres with 780,000 triangles in all take 0.9 s more than without.
Scenes over 8 million triangles skip it with a warning.

Ambient occlusion is screen-space, computed on the CPU from the read-back depth before
downsampling: 12 taps per pixel on a spiral within a world radius of a quarter of the
scene's bounding radius, turned and spaced differently for each pixel of an 8x8 block (768
distinct taps), then a depth-aware blur as wide as the block. It only darkens the colour
pass, and leaves surfaces that glow (`emissive`) bright: object IDs, depth and stats are
exact either way. It adds about 115 ms to one 800x400 `high` frame on a 4-core machine
(109 → 223 ms with llvmpipe, six objects, median of 9). Left without, right with:

![Contact shadows off (left) and on (right)](docs/images/ao_compare.png)

A side-by-side with Blender Eevee and Cycles on a still life and on the room above, with
colour measurements and the gaps that remain, is in
[`bench/results/quality_vs_blender`](bench/results/quality_vs_blender/summary.md).

### Scene check

Output `{"kind": "check"}` (optionally `nodes`, `frame`) reviews the scene for problems that
are easy to miss in a render: objects floating above or sunk into the floor (y = 0), objects
passing through each other (exact intersection volume for closed meshes; boxes need no
boolean kernel), duplicates in the same place, invisible (< 1 mm) nodes, open meshes and
default materials. Issues come most severe first (`error`, `warning`, `info`), and where the
remedy is unambiguous they carry `fix`: ops ready to send back to `apply`, e.g. lowering a
floating group together or lifting a crate sunk into a table top to rest on it. An
object whose height a constraint sets is listed as `info`: it hangs there on purpose. Animated
nodes are not judged for leaving the floor, and a flat slab or board whose top is at y = 0
counts as the floor itself. `"floor": 2.5` puts it at another height and `"floor": false` says there is
none, for islands and planes in the air. Parts of one object may cross each other (`info`), and of more than
ten alike only the first ten are listed, with a count of the rest. Agent suite task `tidy` measures it.

### Textures

Images become textures with `texture.create`, then go in material slots:

```json
{"op":"texture.create","id":"wood","path":"textures/wood.png"}
{"op":"texture.create","id":"dots","data_base64":"iVBORw0KGgo..."}
{"op":"texture.create","id":"sign","svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'>...</svg>","pixels":1024}
{"op":"texture.create","id":"brick","pattern":{"kind":"bricks","repeat":4}}
{"op":"texture.create","id":"brick_bumps","pattern":{"kind":"bricks","repeat":4,"map":"normal"}}
{"op":"material.create","id":"table","base_color_texture":"wood","roughness":0.6}
{"op":"material.update","id":"table","base_color_texture":null}
```

- `pattern` draws one without a file: `checker`, `stripes`, `dots`, `tiles`, `bricks`, `wood`,
  `planks`, `marble`, `noise` or `cells`, with `repeat`, `colors`, `seed` and `size` (1024). They
  tile without a seam. The same pattern with `map: "normal"` or `"roughness"` gives matching
  bumps and gloss.
- `svg`, or a `path` to an SVG file, is drawn as a picture, with gradients, masks and patterns; `pixels` is its
  longer side.
- Otherwise PNG (8 or 16 bit, any colour type) or GIF, up to 8192 px a side. The bytes are kept in the
  scene, content-hashed, so a scene file stays self-contained and replays are exact.
- `path` is read relative to the asset root, and may not leave it. `apply` and `replay`
  use the working directory as the root; `serve` has none unless given `--assets DIR`
  (then `path` fails with `PATH_NOT_ALLOWED`, and `data_base64` still works).
- Slots: `base_color` and `emissive` (sRGB), `metallic_roughness` (glTF packing: G =
  roughness, B = metallic), `roughness` (R), `normal` (tangent space, OpenGL +Y; no
  tangents needed) and `occlusion` (R). Textures used by materials are embedded in GLB
  exports.

### Pictures that repeat, turn, scroll and play

![A dog gallops on a TV, parcels ride on a belt, arrows run along a sign](docs/images/screens.gif)
*`examples/screens.jsonl`: the first request films a dog, the second hangs the clip on a wall*

```json
{"op":"material.create","id":"wall","base_color_texture":"brick","texture_scale":[6,3]}
{"op":"material.update","id":"floor","texture_scale":4,"texture_turn_deg":45}
{"op":"value.animate","id":"belt","keys":{"texture_offset":[[0,[0,0]],[120,[4,0]]]}}
{"op":"texture.create","id":"clip","path":"clip_cam.gif"}
{"op":"texture.create","id":"countdown","frames":["3.png","2.png","1.png"],"fps":1,"from":30,"once":true}
```

- `texture_scale` says how often the pictures of a material repeat (one number, or across and up; negative
  mirrors), `texture_turn_deg` turns them, `texture_offset` moves them to the right and up, in
  pictures. All three can change over time with `value.animate`.
- An animated GIF or PNG plays by itself, and so does a list of `frames` (up to 600) at `fps`. `from` is the
  frame it starts at, `once` stops it at its last picture.
- A clip rendered by one request can be the texture of the next, if `--assets` is the folder of `--out`.
- Place and motion of the pictures are in GLB (`KHR_texture_transform`, `KHR_animation_pointer`) and USD, and
  are read from both. FBX and OBJ have the place, not the motion. Blender takes the angle of a turned
  picture from FBX wrongly; a warning says so. A picture that plays goes out as its first one.

### Plans, isometric views and 360° pictures

![A room as an isometric picture, as a floor plan and all around, and the front of a house](docs/images/views.jpg)
*`examples/flat.jsonl`*

```json
{"op":"camera.frame","id":"iso","view":"isometric"}
{"op":"camera.frame","id":"plan","view":"top","cut":1.4}
{"op":"camera.look_at","id":"near_wall","eye":[0,1,5],"target":[0,1,0],"ortho_height":3}
{"kind":"render","camera":"middle","panorama":true,"size":[2048,1024]}
```

- `view` is `isometric`, `front`, `back`, `left`, `right`, `top` or `bottom`. It fits the nodes (default all) and
  has no perspective: near and far things come out in the same size. With `vertical_fov_deg` or
  `"ortho":false` it is the same view with perspective.
- `cut` opens things up: a plan from above shows only what is below that height, a section from the
  front only what is behind that z. Walls and other solids are open where they are cut, and what is
  wholly cut away, such as a roof, throws no shadow into the picture.
- `ortho_height` on `camera.look_at` is the height of the picture in metres; `camera.move` zooms with it. Where
  such a camera stands along its line of sight does not matter, unless `near` is given.
- Everything a picture can have works without perspective too: glass, mirrors, smoke, blur, outlines.
- `panorama` shows everything around the camera, level, with the way it looks in the middle (2:1,
  equirectangular). The PNG carries the note by which photo viewers know it as a 360° picture. It takes six
  renders, and shows colours only. `gif` and `video` work as well (a video does not carry the note).
- Cameras without perspective are written to and read from GLB, FBX and USD. A zoom is in none of these files.

### Straight walls and pictures in depth

![A street with leaning towers, and the same with upright ones](docs/images/upright.jpg)
![A table, a chair and a lamp for red and cyan glasses](docs/images/stereo.jpg)
*`examples/tear.jsonl`*

```json
{"op":"camera.look_at","id":"street","eye":[57.5,1.7,76],"target":[30,22,20],"upright":true}
{"kind":"render","camera":"street","stereo":"red_cyan"}
{"kind":"render","camera":"street","stereo":{"mode":"side_by_side","eyes":0.064}}
```

- `upright` keeps what is upright in the world upright in the picture, as architects photograph: the camera
  stays level and the lens is shifted. `shift` `[right, up]` does it by hand, in heights of the picture.
- Blender shows the same picture from our `.blend`, FBX and USD files. glTF has no word for a shifted lens; only
  engine3d and its web pages read it from a GLB (a warning says so). A file holds one shift, so an upright camera
  that moves up and down is not exact in it.
- `stereo` is `red_cyan`, `side_by_side` (headsets, phone viewers), `cross_eyed` or `top_bottom`; also as `gif`,
  `apng` and `video`. `size` is that of one eye. It takes two renders, and does not go with `panorama`, `labels`,
  other `passes` or cameras without perspective.

### Painting things all around

![A cereal box, a mug, a paper house and the sheet it is folded from](docs/images/unwrap.jpg)
*`examples/unwrap.jsonl`*

```json
{"op":"mesh.unwrap","id":"cereal_uv","source":"cereal","islands":true}
{"op":"texture.create","id":"art","svg":"<svg viewBox=\"0 0 1000 1000\">...</svg>"}
{"kind":"export","format":"svg","mesh":"cereal_uv","path":"layout.svg"}
```

- `islands` cuts a surface open and lays it out flat, each part upright and at the same scale. The
  response says where they are: `cereal_uv: 6 parts in a picture 0.516 m wide ... front 6 6 368 542; back 381 6 368 542; ...`
  (x, y, width, height in a drawing of 1000 x 1000). A texture drawn to these numbers fits.
- It cuts where the surface turns by more than `angle_deg` (66), at the `seams` you name (edges as in
  `mesh.bevel`), and again where something would come out more than `stretch` (1.5) times too large or small. A ball
  comes in two halves, a cone in a fan. With `"angle_deg":180` a box or house stays in one piece.
- The SVG export draws the layout, one named group per part, dashed where it folds. It is as wide in
  millimetres as the real thing (or `size_mm`): print it, cut it out and fold it.
- Seams of round things run up their back. Up to 200,000 faces; a tree becomes thousands of parts.
  For repeating pictures (bricks, wood) use `tile` as before.

### Materials by formula

![Rust on a pot, moss on a rock, glowing cracks, bricks](docs/images/materials.jpg)
*`examples/materials.jsonl`: four `material.nodes`, no picture files*

What Blender does with a graph of shader nodes takes one op with a few formulas here:

```json
{"op":"material.nodes","id":"rusty","mesh":"pot",
 "let":{"rust":"smoothstep(0.5, 0.62, noise(p * 7, 6) + edge(0.03) * 0.25)"},
 "base_color":"mix(#9aa3a8, #6b2f14, rust)","metallic":"1 - rust",
 "roughness":"mix(0.3, 0.9, rust)","height":"rust * 0.004"}
```

- Maps: `base_color`, `roughness`, `metallic`, `emissive` (any brightness), `height` (bumps, in
  metres) and `alpha` (holes). Each is a number, a colour or a formula. `let` names steps that
  the maps and other steps can use, in any order.
- Formulas know `p` (the place on the mesh, in metres), `n` (which way it faces: `n.y` is 1 on
  top) and `uv`; `edge(m)` is 1 on sharp edges, `cavity(m)` 1 deep in corners.
- Patterns: `noise` `ridged` `cracks` `cells` `random` of a place; `bricks` `tiles` `planks`
  `wood` `marble` `checker` `stripes` `dots` `pebbles` of `(uv, repeat)`, each giving `.x` tone,
  `.y` joint and `.z` height. Colours are written `#b5541c`, `rgb()`, `hsv()`, `blackbody(1900)`
  or `ramp(x, #.., #..)`. The rest is as in GLSL: `mix`, `smoothstep`, `a ? b : c`, `&&`, `||`, ...
- With `mesh` nothing repeats or stretches, and the mesh gets UVs to match. Without it the result
  is a picture that repeats, for any mesh with UVs; a warning says if a formula leaves a seam.
- The result is baked into textures (`size`, default 1024), so it shows in reflections, bounced
  light and GLB files. A map that is the same everywhere stays a plain number.
- The same `id` again replaces the maps named and keeps the others.
- A mistake is told with its place: `/ops/3/let/rust`, "no 'rusty' here", and what there is.

### Paint on finished things: rust, mud, moss, stripes

![A rusty muddy van, a car with stripes and a sprayed line, stone urns with moss and with snow](docs/images/paint.jpg)

*`examples/paint.jsonl`: a ready-made van left outside for years, a car with stripes, two copies of one stone urn.*

`node.paint` paints over anything that is there, and over all below it: what Blender does with Texture Paint and edge and
dirt masks. Each layer needs one word:

```json
{"op":"node.paint","node":"van","size":2048,"layers":[{"kind":"wear","amount":0.3},{"kind":"rust","amount":0.2},{"kind":"dirt"},{"kind":"mud"},{"kind":"dust"}]}
```

- Kinds that find their own place: `wear` (bare metal at the edges; for bare wood give `color` and `metallic` 0),
  `scratches`, `rust`, `dirt` (in corners, also where two parts meet), `dust` (on top), `mud` (from below), `moss`, `snow`,
  `streaks` (rain), `splatter`. `amount` 0 to 1 is how much of the surface, `scale` the size of the patches in metres,
  `seed` another pattern.
- Kinds for a drawing: `band` between two planes (`from`, `to`), a stripe right round; `stroke` along `points` of the world
  with a `width`, `soft` 0 for a brush and 1 for a spray can. With `toward` (the way the painter looks) the points may
  float in front and the stroke lands on what is behind them. `fill` is everywhere.
- Every layer can change `color`, `roughness`, `metallic`, `emissive` and `height` (metres), each a number, a colour or a
  formula as in [materials by formula](#materials-by-formula); `old` is the colour below, `p` the place in the world.
  `where` keeps a layer to a part of the thing (`"p.y < 0.6"`), `only` to some parts or materials.
- What was there stays below: pictures, bumps, several materials. Paint again to add on top. People go on walking, cars
  driving, and each part's pictures go along in every file format.
- Left as they are: glass, hair, leaves cut out by pictures, liquids, looks that change over time, and parts that no paint
  reaches. `wear` and `rust` leave out what is called glass, window, tyre or light unless the layer names it in `only`.

The largest part gets pictures of `size` texels a side (1024), smaller ones smaller. A van with five layers takes about 5 s
on four cores. Lacquer has no picture of its own: on painted parts it becomes the smoothness of the colour, a little less
glossy at flat angles. Moss and snow are colour and bumps, they do not make the thing thicker. A copy that is painted
gets pictures of its own.

### Sculpt with brushes

![A cracked clay pot, a lizard's head, a hammered copper bowl and a pumpkin, all worked with brushes](docs/images/sculpt.jpg)
*`examples/sculpt.jsonl`: the head and the pumpkin start as the same plain ball*

A `brush` step in `mesh.modify` works a surface as in Blender's Sculpt Mode. A stroke is a few points;
each is laid onto the nearest spot of the surface, so about right is enough:

```json
{"op":"mesh.modify","id":"pumpkin_mesh","source":"ball","steps":[
 {"kind":"brush","brush":"crease","points":[[0.13,0.48,0],[0.5,0,0],[0.13,-0.48,0]],"around":11,"size":0.1,"height":-0.07},
 {"kind":"brush","brush":"lumps","grain":0.12,"height":0.008}]}
```

- Along strokes: `clay` lays on (takes off with a `height` below 0), `crease` cuts a clean fold (or a ridge),
  `inflate`, `flatten`, `smooth`, `pinch`. One point is a dab, a list of lists several strokes.
- Along strokes or all over: `scales`, `pores`, `wrinkles`, `cracks`, `dents`, `lumps`, with `grain` for the size of one.
- `size` is half the width, `height` how far out in metres; `mirror:"x"` does both sides, `around:8` goes round.
  `faces` keeps the rest as it is.
- The mesh gets finer by itself where a brush goes, and only there; round things get rounder, flat faces stay flat.
  `fine` sets the size of the new triangles.

![The head of a dragon with scales](docs/images/sculpt_dragon.jpg)

With `node` instead of `source` a body that already moves gets the detail and moves on: creatures, people's clothes
and animals keep their joints, faces keep their shapes. The scales above are one step:

```json
{"op":"mesh.modify","id":"scaly","node":"smok_body","steps":[{"kind":"brush","brush":"scales","grain":0.05,"height":0.01}]}
```

Real detail makes many triangles: those scales are about 250,000, 15 MB in a GLB. For far things or games
use a bump map (`texture.create`, `material.nodes`), or `node.bake` it onto a light mesh. A mesh that changes shape
by itself (cloth) can take brushes only at rest; bodies on joints are fine.

### Render statistics

Each render output's result carries `render`: the adapter, image and view counts, mesh and
texture uploads versus cache hits, draw calls, instances, shadow maps drawn versus reused,
the exposure used, the number of in-flight slots and the time taken. These make the cache
behaviour checkable: editing only a material shows `mesh_uploads: 0`.

### Batch queue

Views are recorded into a ring of in-flight slots (default 2, set with
`E3_RENDER_SLOTS=1..8`) so the GPU draws one view while the previous one is read back,
and PNG encoding runs on up to 4 worker threads. Results come back in request order and
are byte-identical for any slot count (tested).

## Geometry

Meshes are editable f64 polygon meshes. Every face carries a semantic tag: a box has
`top`, `bottom`, `left`, `right`, `front`, `back`; a cylinder has `top`, `bottom`, `side`;
spheres and tori have `surface`; a plane has `top`.
Tags survive bevels, booleans and glTF round trips. Inspect reports, per mesh,
`closed_manifold`, `boundary_edges`, `genus`, `volume` and `tags`.

- `mesh.cylinder`: `radius`, `height`, `segments` (3 to 1024) and `axis` (`x`, `y` or `z`;
  default `y`). `rings` (default 1) splits the side into that many bands, so a skin has
  vertices to bend. `top_radius` makes a frustum, and `top_radius: 0` a cone (pointed,
  closed, no `top` tag).
- `mesh.sphere`: `radius` (0.5), `segments` (48) and `rings` (24): a closed UV sphere.
- `mesh.torus`: `radius` (0.5, to the tube's centre), `tube` (0.15), `segments` (48),
  `sides` (24) and `axis` (default `y`, lying flat).
- `mesh.plane`: `size` [x, z] (default [1, 1]) and `divisions` (1), facing +Y. It is
  one-sided and open, so it is not a boolean operand.

  Curved surfaces are shaded smooth where faces meet at under 40°, and edges sharper than
  that stay crisp, so the defaults look round without extra options:

  ![Sphere, cone, torus and frustum, rendered with quality high and the ground on](docs/images/primitives.png)

- **Outlines, letters, raw meshes.**

  ![A brick café with a glowing sign, windows, pots, hills and trees](docs/images/cafe.jpg)
  *`examples/cafe_front.jsonl`: one request. The front wall is one outline with two window holes; all
  textures are patterns; the trees are one mesh scattered 140 times. Quality high.*

  - `mesh.extrude`: pulls an `outline` (with `holes`) into a solid of `depth`. `axis` says which
    way: `z` stands facing you, `y` lies flat like a floor plan. `smooth` runs a curve through
    the points. `bevel` rounds the edges of both ends. Tags: `front`/`back`, `top`/`bottom` or
    `right`/`left`, and `side`, `hole`, `bevel`.
  - `mesh.text`: solid letters; `size` is the height of a capital. Also `depth`, `bevel`, `align`,
    `line_spacing`, and `font` for a TTF/OTF file under the asset root. The built-in fonts
    have Latin, Greek, Cyrillic, Arabic, Hebrew, Hindi (Devanagari), Bengali, Punjabi, Gujarati,
    Odia, Tamil, Telugu, Kannada and Malayalam, also mixed; they step in for letters that `font`
    does not have. Letters join and change shape as they should, and joined ones are one solid.
    Chinese, Japanese and Korean need a `font`. See [`examples/scripts.jsonl`](examples/scripts.jsonl):

![Hello world in Hindi, eight more Indian scripts, Arabic and Hebrew as solid letters](docs/images/scripts.jpg)

  - `mesh.polygons`: `vertices` and `faces` as numbers, for anything else.
- **Noise and texture layout.** (Whole landscapes: `mesh.terrain`.) `mesh.displace` moves a mesh's points by noise: terrain from
  a finely divided plane (`along: "up"`), rocks and bushes from a sphere (`kind: "ridged"`).
  `mesh.unwrap` lays textures flat at a real size, one picture per `tile` metres; without it a
  primitive stretches one picture over each face.
- **Smooth shapes.** Five ops for what boxes and cylinders cannot make. All give closed
  meshes, so they work in booleans, exports and skins:

  ![A sculpted cat on a cushion, a vase, a mug and a lamp](docs/images/smooth_shapes.jpg)
  *`examples/smooth_shapes.jsonl`: vase, mug and lamp shade are lathes, the lamp's neck, cable
  and the tail are tubes, the cushion is a subdivided box, and the cat is one sculpt of 10 parts.*

  - `mesh.cushion`: a pillow or seat pad of full `size`, thin at its seam; `square` goes from
    0 (round from above) to 1 (sharp corners).
  - `mesh.lathe`: spins a `profile` of `[radius, height]` points round an axis. `wall` makes it
    a hollow vessel of that thickness, open where the profile ends off the axis. It
    grows inwards from the profile, and rims are level with the profile's ends.
  - `mesh.tube`: a round tube along `path`, with one `radius` or one per point; `ends` are
    `round` (default, one radius past the path) or `flat`. Three or more points in a row at
    one height stay at it, so a cable on the floor does not dip. It warns when a bend is too tight for the radius.
  - `mesh.sculpt`: balls, ellipsoids (`radius: [x,y,z]`) and tapered limbs (`to`, `to_radius`)
    that melt into one skin. `blend` is how softly, in metres; `carve` removes a part;
    `mirror: "x"` adds the other side; `detail` (64) is the grid along the longest side. It
    joins limbs that follow each other without a bulge, and warns about parts too thin for the grid and pieces that do not touch.
    `color` on the op or a part colours it (linear RGB, times the material's `base_color`, so
    make that white); colours meet over the width of the join. A part with `paint: true` only
    colours the skin inside it: spots, socks, eyes. GLB files carry it as `COLOR_0`. Bevels and
    booleans drop the colours, with a warning.

    ![A fox with painted paws, belly and tail tip beside a glass jar of berries](docs/images/painted_fox.jpg)
    *`examples/painted_fox.jsonl`: one white material; every colour of the fox is in its sculpt.*
  - `mesh.subdivide`: Catmull-Clark, `levels` (2) and `sharp` edges (selectors as for bevels).
    Vertices agree with Blender 4.0.2's modifier to 1e-7 m on a box, creased and not.

  Curves pass through every point, and three or more points on a circle give that circle. A
  point given twice in a row is a sharp corner; a last point equal to the first closes the
  curve. In a tube or lathe, with `smooth: false` the points are joined straight.

- `mesh.bevel`: chamfer (`segments: 1`) or round (`segments > 1`) the selected edges by
  `width`. Edge selectors name edges by meaning, not by index:
  - `"top"`: every edge around the faces tagged `top`;
  - `{"between":["top","side"]}`: edges shared by the two tags;
  - `{"parallel":"y"}`: edges along an axis;
  - `"convex"` or `"concave"`: sharp edges that stick out, or those of inside corners;
  - `"all"`, or a list of selectors (their union). In a list, a pair of tags means between:
    `[["top","front"],["top","back"]]`.

  With `segments > 1`, a corner where three bevels of equal radius meet is part of a
  sphere, so `"edges": "all"` on a box gives a properly rounded box. Textures run on over
  the bevel from the face beside it.

  An unknown tag fails with `UNKNOWN_TAG` and lists the tags that do exist; a selector that
  matches nothing fails with `EMPTY_SELECTION`. Any closed mesh
  can be bevelled, also after a boolean: rims of holes, inside corners (filled), and
  corners where both kinds meet. A width there is no room for fails with
  `INVALID_DIMENSION`, naming about the largest that fits. On a mesh with holes or
  hollows, edges where the surface turns less than 40 degrees are left alone: they are
  shaded smooth.

  ![A drilled bracket with sharp edges, and the same one with every edge rounded](docs/images/bevel_after_boolean.jpg)
  *[`examples/bevel_after_boolean.jsonl`](examples/bevel_after_boolean.jsonl): two booleans,
  then one `mesh.bevel` with `"edges": "all"` on the right.*

- `mesh.boolean`: `union`, `difference` or `intersection` of a `base` with `tools`. Each
  operand is a mesh with an optional transform, an optional `tag` for the faces it creates,
  and an optional `pattern`. The 20-hole plate is one op:

  ```json
  {"op":"mesh.boolean","id":"drilled","operation":"difference","base":{"mesh":"plate"},
   "tools":[{"mesh":"hole","pattern":{"kind":"grid","count":[5,1,4],"spacing":[0.15,0,0.15]}}]}
  ```

  Inputs must be closed. An empty result fails with `EMPTY_RESULT`. Result faces keep the
  tags and UVs of the face they came from. Results are eager snapshots (there is no live
  modifier stack yet). They are cached by content hash; `E3_GEOMETRY_CACHE=off` disables the
  cache.
- Patterns: `linear` (`count`, `step`), `grid` (`count:[x,y,z]`, `spacing`, `centered`) and
  `radial` (`count`, `axis`, `center`, `total_deg`). They apply to boolean tools and to
  nodes: `node.pattern` replaces a node with copies named `{prefix}_{i}`.
- `node.copy`: a node with everything below it, once more: `{"id":"set","to":"set_l","translation":[-2.75,0,0]}`.
  Copies of its parts are named after it. Takes `by` (moved from where the first one is) or
  `translation`, a turn, `scale`, `on`, and `mirror:"x"` for the other side. Meshes, materials and movement
  come along; characters keep moving. To make a group of things that are there:
  `node.create` with `children:["table","chair_*"]`; they stay where they are.
- `node.scatter`, `node.break`: spreads up to 5000 copies at random `on` another node: `count`, `seed`,
  `scale` range, `min_distance`, `max_slope_deg` (60), `align` to the surface, `sink`.
- `mesh.import`: one mesh from OBJ, STL, PLY, 3MF or glTF/GLB (`path` under the asset root, or
  `data_base64`), with `scale` and `up` (`y` or `z`). STL has no units, so `scale` is
  required. PLY is what 3D scanners write: text or binary, the colours of its points are kept, and a
  cloud of points without faces is refused. 3MF is what printing programs write: it says itself how
  large it is, is turned to Y up, and parts made of parts are put together, with their colours. A
  closed OBJ, STL, PLY or 3MF that is inside out is turned, with a warning. FBX, USD and Blender files work too, flattened to one mesh. `scene.import` brings in a whole
  scene from glTF, FBX, USD, OBJ or Blender: see [Files for other programs](#files-for-other-programs-fbx-and-usd)
  and [Blender files](#blender-files-blend).
  Anything not imported is listed in `warnings`. Open meshes import with a warning, and a
  boolean then refuses them.

![A sea shell from a 3D scan and gears from a 3D printing file](docs/images/scans.jpg)
*`examples/scans.jsonl`: the shell is a PLY as a scanner writes it, the gears are one 3MF*

Boolean kernels (REVIEW.md, decision A4):

| Build | Kernel | Licence | plate20 warm |
|---|---|---|---:|
| default | Manifold, one thread (C++ via FFI); boolmesh also built in as a fallback | Apache-2.0 | 13.5 ms |
| `--no-default-features --features boolmesh` | boolmesh only (pure Rust) | MPL-2.0 | 35.5 ms |
| `--features manifold-parallel` | Manifold with its TBB thread pool | Apache-2.0 (TBB: Apache-2.0) | 10.5 ms |

Sculta takes 29.2 ms on the same case. Building Manifold needs cmake, a C++17 compiler and
network access: its build script clones Manifold, unless `MANIFOLD3D_LIB_DIR` points at a
prebuilt library. On Linux, libstdc++ is linked statically so process start stays as fast
as the pure-Rust build (`E3_DYNAMIC_LIBSTDCXX=1` at build time turns that off). The threaded
build adds about 0.25 ms to process start, so it is opt-in. `engine3d kernels` prints the
kernels built in. `E3_CSG_KERNEL=boolmesh` or `manifold` picks one at run time. The kernels triangulate differently, so a scene's hash
is only stable for a fixed kernel.

## Animation and skinning

Animation is evaluated at an absolute frame without changing the authoring scene. Time is
integer ticks (960 per frame) at a rational frame rate (30/1 by default).

- `track.set`: keys for one node's `translation`, `scale`, `rotation` (XYZW),
  `rotation_euler_deg` or `rotation_axis_angle_deg`, straight from key to key or
  [eased](#lights-colours-and-easing). Rotations take the shortest path, except that Euler and same-axis
  axis-angle keys are split into spans of at most 90 degrees. So
  `[[0,[0,1,0,0]],[120,[0,1,0,720]]]` spins twice. `track.delete` removes a track.
- Rigid rigs are plain parent-child nodes: animate the parent and the children follow.
- `skin.create` binds a mesh node to a list of joint nodes:

  ```json
  {"op":"skin.create","id":"arm_skin","node":"arm","joints":["shoulder","elbow"]}
  ```

  Inverse bind matrices are taken from the rest pose, so the mesh does not move when it is
  bound. `weights` is `"envelope"` (the default: inverse distance to each bone) or one
  explicit `[[joint_index, weight], ...]` list per mesh vertex. Each vertex keeps its four
  largest influences, normalised to sum 1. At most 256 joints per skin.
  The semantics are glTF's: once bound, the skinned node's own transform no longer moves
  the mesh; the joints do. Inspect reports the deformed `world_bounds`.
- A joint cannot be deleted while a skin uses it (`IN_USE`); `skin.delete` unbinds.
  `node.update` with `"skin": null` unbinds one node.
- The GPU skins vertices in the vertex shader for colour, object-ID and shadow passes. The
  joint palette is a uniform buffer (works on downlevel adapters).
- GLB export writes `JOINTS_0`/`WEIGHTS_0`, `skins` and animations. `scene.import` reads them
  back: one scene skin per skinned primitive. Cubic-spline keys are read as linear, with a
  warning.

### Lights, colours and easing

![Evening falls on a house: its windows light up, then the lamp at the door](docs/images/evening.gif)
![Four balls go to and fro in candlelight: evenly, smoothly, like a spring, bouncing](docs/images/easing.gif)
*`examples/animate.jsonl`: one key pair turns day into night; the same two keys with four easings*

```json
{"op":"value.animate","id":"sun","keys":{"elevation_deg":[[0,172],[90,193]]}}
{"op":"value.animate","id":"window_glass","keys":{"emissive":[[34,0],[40,[3.2,1.7,0.5]]]},"interpolation":"ease_in"}
{"op":"value.animate","id":"candle_light","flicker":{"to":90,"amount":0.45}}
{"op":"track.set","node":"ball","path":"translation","interpolation":"bounce","keys":[[6,[-3,0,0]],[42,[3,0,0]]]}
```

- `value.animate` changes a light or material over time. Lights: `lumens` (`lux` of a sun), `color`,
  `position`, `direction`, `range`, `radius`, `angle_deg`, `blend`, `size`, `roll_deg`. Materials:
  `base_color`, `opacity`, `metallic`, `roughness`, `emissive`, `transmission`, `ior`, `coat`,
  `coat_roughness`, `sheen`, `sheen_roughness`, `texture_offset`, `texture_scale`, `texture_turn_deg`.
- A sun also has `elevation_deg` and `azimuth_deg`: strength, colour and sky follow. Up to 90 it
  rises, past 90 it goes down on the other side, 180 is sunset and 196 night.
- `flicker` lets a light or the glow of a material waver. The same `seed` gives a flame and its
  light the same rhythm.
- `interpolation` (or `ease`), here and in `track.set`, `shape.set` and `node.fade`: `linear`, `step`,
  `smooth` (one flowing curve through all keys, never past them), `ease_in`, `ease_out`,
  `ease_in_out`, `bounce`, `elastic`, `overshoot`. `repeat` plays the keys several times.
- Exposure is set once for the whole clip, so a lamp that goes on is seen to go on. Only a sinking
  sun lets it follow in part, as eyes do. `exposure_ev100` fixes it, and keys change it on the way, as from
  a sunny street into a dark hall: `"exposure_ev100":[[0,14.5],[40,14.5],[70,8]]` (`[frame, value]`).
- `inspect` with a `frame` lists the numbers of that frame under `values`.
- Files: brightness, colour and place of lights and `base_color`, `emissive`, `metallic`, `roughness`,
  `opacity` and `transmission` of materials are in GLB (`KHR_animation_pointer`), USD and FBX, and come
  back from our GLB. Blender 4.0 shows only the moving lights and, from FBX, the colours in its solid
  view. Eased motion is in every format, as short straight pieces.

### Characters: hands and feet that reach (IK), faces (shape keys)

![A character waves, bends its knees, smiles, blinks and says oh](docs/images/character.gif)
*`examples/character.jsonl`: one request sculpts, rigs and animates it. Only the hips, spine, neck
and the waving hand's mark have keys; the knees and elbows follow.*

`constraint.reach` turns the joints above a node so that the node lands on a target:

```json
{"op":"constraint.reach","id":"left_leg","node":"foot_l","target":"mark_l","bend":[0,0,1],"turn":true}
```

- `bones` says how many joints turn (default 2: hip and knee, or shoulder and elbow; up to 64 for
  tails and tentacles). The bones keep their length.
- `bend` is where the middle of the limb points in the pose it was built in: knees `[0,0,1]`, the
  elbow of an outstretched arm `[0,0,-1]`. It swings along with the limb. Without it the limb bends
  the way its joints are bent already.
- `turn: true` also gives the node the target's rotation: a foot flat on a slope.
- A target too far away stretches the limb out towards it, and says by how much it falls short
  (`CONSTRAINT_OUT_OF_REACH`, `satisfied: false`).
- It is a constraint like the others: keys on the target or the hips move the limb at every frame,
  undo takes it back, and GLB gets the resulting joint rotations.

`mesh.shapes` gives a copy of a mesh named shapes, and `shape.set` turns them on, by a number or by
keyframes:

```json
{"op":"mesh.shapes","id":"face","source":"head","shapes":{
  "smile":[{"at":[0.1,0.11,0.17],"radius":0.1,"move":[0.01,0.045,0],"mirror":"x"}],
  "blink":[{"at":[0.08,0.25,0.22],"radius":[0.06,0.09,0.09],"scale":[1.1,0.06,1],"mirror":"x"}]}}
{"op":"shape.set","node":"girl","weights":{"smile":0.4},"keys":{"blink":[[18,0],[20,1],[22,0]]}}
```

- A shape is a list of pulls (`move`, `scale`, `rotation_euler_deg`) that fade out towards their
  `radius`, or the ID of a mesh with the same points.
- Shapes add up. A weight of 1 is the shape as made; -2 to 2 are allowed.
- Under a skin the shapes come first, then the joints. Make shapes last: after subdividing or
  cutting, before `skin.create`.
- GLB holds them as morph targets with their names, and `scene.import` reads them back, also from
  Blender's own files. Blender 4.0.2 plays the character above to within 0.01 mm of engine3d.

### Ready-made people

![Four people: a woman in a red dress, a bearded man, a waving boy and an old lady on a bench](docs/images/people.jpg)
*`examples/people.jsonl`: each person is one operation, each movement another.*

![Four portraits: long black hair, a full beard, curls, and grey hair pulled back](docs/images/portrait.jpg)

![A knitted sweater, a T-shirt with shorts, a shirt with collar and buttons, and a dress](docs/images/clothes.jpg)

![Red sneakers with white caps and laces, boots, brown leather shoes, and sandals](docs/images/shoes.jpg)
*[`examples/portrait.jsonl`](examples/portrait.jsonl): the same people from close by, at `quality: "high"`.*

```json
{"op":"character.create","id":"mia"}
{"op":"character.create","id":"tom","at":[1,0,0],"sex":"male","age":44,"hair":"short","beard":"full",
 "top":"shirt","top_color":[0.45,0.6,0.75],"face":{"smile":0.4}}
{"op":"character.move","character":"tom","steps":[{"kind":"walk","to":[1,0,4]}]}
{"op":"shape.set","node":"mia","keys":{"blink_l":[[30,0],[33,1],[36,0]],"blink_r":[[30,0],[33,1],[36,0]]}}
```

- Only `id` is needed. Whatever is left out is made up from the ID (or `seed`), so two people differ
  and the same request gives the same person again.
- Body: `sex` (a name, or 0 female to 1 male), `age` 3 to 95, `height` in metres (left out, it fits
  age and sex: women about 1.64 m, men 1.77 m, a child of eight 1.28 m), `weight` and `muscle` -1 to 1, `features` (`african`, `asian`, `european`, `mixed`), `skin` (0 light to 1 dark,
  or a colour), `eye_color`.
- `hair`: `bald`, `buzz`, `short`, `bob`, `long`, `ponytail`, `bun`, `curly`; `beard`: `none`, `stubble`, `full`.
- Clothes: `top` (`tshirt`, `shirt`, `sweater`, `jacket`, `dress`), `bottom` (`trousers`, `shorts`,
  `skirt`, `long_skirt`), `shoes` (`sneakers`, `boots`, `formal`, `sandals`, `barefoot`), each with a colour. People are
  always dressed, and the body under the clothes is not in the scene.
- `face` sets face shapes, `shape.set` on the person's ID changes or keys them for skin, brows and
  teeth at once: `blink_l`, `blink_r`, `wide`, `brows_up`, `brows_down`, `brows_worry`, `smile`,
  `frown`, `open`, `oo`, `press`, `sneer`.
- The result is ordinary scene content under the group `id`: 52 joints and a few more for hair and skirts (`mia_hips`, `mia_hand_l`,
  fingers), and nodes `mia_face`, `_skin`, `_eyes`, `_mouth`, `_brows`, `_hair`, `_top`, `_bottom`,
  `_shoes`, each with its own material `mia_top_mat` and so on. Change them like any other.
- They hold up from close by: hair, beard, brows and lashes are single hairs (locks with a picture
  that cuts the gaps between them), eyes have a drawn iris, skin has pores and light goes a
  little way into it (`subsurface`). The pictures are textures of the scene like any other:
  `mia_hair_color`, `mia_face_bump`, `mia_face_rough`, `mia_eyes_color`. For pictures of a
  crowd, `subsurface: 0` on `mia_face_mat` and `mia_skin_mat` saves time.
- Clothes hang from chest and hips and crease at elbows, wrists, knees and ankles. T-shirts and
  dresses are fine knit, sweaters thick knit, shirts and skirts woven (shirts have buttons),
  trousers twill, jackets smooth. The threads are textures in tiles of 2 to 5 cm
  (`mia_top_color`, `mia_top_bump`); `base_color` still colours the cloth. The creases are made
  once and bend with the body; they do not form anew with each pose.
- They stand at ease; `arms_out: true` gives the pose the skin was made in, for other programs.
- Not covered: likeness to a certain person, sleeves and jackets that swing (skirts do), glasses
  and hats (put a node under `mia_head`). A person is 9 to 19 MB in a GLB, mostly hair, face shapes and pictures of cloth.

### Ready-made animals

![A horse, a dog and a fox gallop past a cow, a deer and a cat](docs/images/animals.gif)
*`examples/animals.jsonl`: one `animal.create` and one `character.move` for each*

![Close portraits of the cat, dog, fox, horse, cow and deer](docs/images/animal_faces.jpg)
*The same file: eyes under lids, whiskers, fur or short hair, stripes and patches*

```json
{"op":"animal.create","id":"rex","kind":"dog"},
{"op":"character.move","character":"rex","steps":[
  {"kind":"run","to":[[0,0,3],[3,0,5]]},{"kind":"walk","to":[5,0,3]},{"kind":"sit","seconds":3}]}
```

- `kind`: `dog`, `cat`, `fox`, `horse`, `cow`, `deer`. Optional: `at`, `facing_deg`, `height` (metres
  at the shoulder), `weight` -1 to 1, `color`, `second_color` (belly, throat, paws, patches), `patches`
  0 to 1, `stripes` 0 to 1 (a tabby; cats have them unless they have a `color`), `eye_color`, `mane_color`, `fur` (1 as usual, 0 none), `horns`, `seed`.
- `character.move` gives them the gaits of their kind: `walk` with four beats, `trot` with diagonal
  pairs, `run` (or `gallop`) with a bending back and moments in the air. A horse goes 1.6, 3.9 and
  7.1 m/s, a dog 0.9, 2.3 and 4.2 unless `speed` is given. They `jump` over things and onto them,
  `stand`, `lie`, and dogs, cats and foxes `sit`. Feet that stand do not slide, `on` makes them go up
  hills, and a later `character.move` goes on from where the last one ended.
- Under the group `id` are 32 joints (`rex_hips`, `rex_chest`, `rex_head`, `rex_jaw`, `rex_ear_l`,
  `rex_tail_1` to `_5`, legs) and nodes `rex_body`, `_fur`, `_eyes`, `_horn`, each with a material.
  The skin has a picture of short hair, the eyes one of iris and pupil: upright slits, round, or lying bars.
  A collar or a saddle: give it a joint as parent.
- Not covered: likeness to a breed, face shapes, `character.play` and `character.hold`, and gaits for
  four-legged characters from elsewhere. An animal is 5 to 18 MB in a GLB, mostly fur.

### Creatures of your own

![A dragon takes off, flies over a snake and a giant spider and lands beside them](docs/images/creatures.gif)
*`examples/creatures.jsonl`: one `creature.create` and one `character.move` for each*

![A trunked animal, a yeti, a one-eyed alien, a four-armed goblin, a furry griffin and a beetle](docs/images/creature_zoo.jpg)
*The same file: six invented ones, each a single command*

```json
{"op":"creature.create","id":"smok","kind":"dragon","on":"land"},
{"op":"character.move","character":"smok","on":"land","steps":[
  {"kind":"walk","seconds":1},{"kind":"fly","to":[[-2,3,2],[6,0,4]]},{"kind":"stand"}]},
{"op":"creature.create","id":"yeti","kind":"troll","skin":"fur","color":"#dfe6ee","height":2.6},
{"op":"creature.create","id":"ele","kind":"troll","legs":4,"skin":"leather","ears":2,"limbs":[
  {"name":"trunk","on":"head","points":[[0,0,0.2,0.13],[0,-0.7,0.5,0.07],[0,-1,0.65,0.05]]}]}
```

- `kind` is only what it starts from: `dragon`, `wyvern`, `dinosaur`, `lizard`, `alien`, `troll`, `spider`,
  `serpent`, `bird`, `owl`, `griffin`. Everything can be changed: `height` in metres, `legs` (0, 2, 4, 6, 8), `arms` (0, 2, 4), `upright`;
  lengths and sizes against the usual 1: `leg_length`, `arm_length`, `body_length`, `bulk`, `rump`, `neck`, `neck_deg`,
  `tail`, `head`, `muzzle`, `brow`, `eyes` (0 to 8), `eye_size`, `pupil`, `teeth`, `ears`, `horns`, `horn_length`, `spikes`,
  `claws`, `wings`, `wings_open`; `skin` (`smooth`, `scales`, `leather`, `fur` with its length `fur`), `stripes`, `spots`, and a
  colour for each (`color` alone sets matching ones); `suit_color` dresses it.
- `limbs` adds what is missing: trunks, tusks, feelers, tentacles, crests. Each is a line of points
  `[x, y, z, radius]` measured from the joint it grows `on`; it melts into the body and gets joints.
  One that begins off the body is warned about.
- The body is one smooth skin over a skeleton. The mouth is cut open, with teeth and a tongue, and
  `character.speak` moves it (those with six or eight legs have none). Parts: `smok_body`, `_eyes`, `_horn`, `_wings`, `_fur`, `_mouth`.
- `character.move`: two and four legs `walk` and `run` like people and animals, and a tail swings along. Six and
  eight legs crawl, no legs slither along their own track. With wings they `fly` to points in the air,
  through several, or on the spot (`speed` 0); they take off, bank, glide and land where the way ends on the ground.
  With `on`, heights in `to` count from the ground there.
- Not covered: several heads, face shapes, hands that hold things, bodies that bump into each
  other. A creature takes a few seconds to make and is 7 to 9 MB
  in a GLB, one with fur about 22 (`fur` 0 leaves it a picture).

#### Birds and feathers

![An eagle, an owl, a red parrot and a raven on a log](docs/images/birds.jpg)
![A griffin with spread wings](docs/images/griffin.jpg)
*`examples/birds.jsonl`: one `creature.create` each*

```json
{"op":"creature.create","id":"eagle","kind":"bird","height":0.8,"head_color":[0.8,0.78,0.72],"tail_color":[0.8,0.78,0.72]},
{"op":"creature.create","id":"owl","kind":"owl","height":0.5,"at":[1,0,0]},
{"op":"character.move","character":"eagle","steps":[{"kind":"fly","to":[[0,2.5,5],[2,3,12]]}]}
```

- `kind` `bird`, `owl` and `griffin` come with feathers; `skin:"feathers"` covers any other creature, and
  `wing_kind:"feathers"` gives only its wings long ones.
- Every feather is one of its own, lying over the next. The long ones of the wings turn with the arm: they
  fold against the body at rest and spread in flight.
- `beak` is its length: about 1 is hooked like an eagle's, from 2 on straight like a stork's. `tail_feathers` is the
  length of the fan. `head_color`, `beak_color`, `tail_color` and `leg_color` make other birds of it.
- The feathers are the part `eagle_feathers`. `fur` 0 takes those of the body away and leaves wings and tail.
- Not covered: feathers that the wind moves, feathers on meshes of your own.

#### Birds and dragons that perch

![An eagle lands on a branch and closes its toes round it](docs/images/perching.jpg)

```json
{"op":"character.move","character":"eagle","steps":[
  {"kind":"perch","seat":"branch","seconds":3},
  {"kind":"fly","to":[[2,3,8]]},
  {"kind":"perch","seat":"house"}]}
```

- `perch` flies there, rears up with its feet ahead, lands on top, folds its wings and looks about. `seat` is
  any node: a branch, a fence, a roof, or a joint of a person (`mia_shoulder_l`). With `to` as well, that
  point tells which spot of it. The next `fly` or `perch` takes off again.
- The engine feels how thick the seat is there: a bird sits across a thin one and its toes close round it. On
  something flat they lie flat. Creatures on four legs lean with the slope.
- Something that moves, like the shoulder of a person who walks: give the step `"speed":0`, then the bird
  sits there from the start and goes along.
- Not covered: landing on something while it moves (a warning says how far off it is), hopping along a
  branch, and four paws that grip. A house in the way is flown over; other things in the way are not seen.

#### Riders

`character.ride` puts somebody on a horse, a bicycle, a dragon or any object, and takes them along.

![A horse, a bicycle and a dragon with their riders](docs/images/riders.jpg)
*[`examples/riders.jsonl`](examples/riders.jsonl)*

```json
{"op":"animal.create","id":"horse","kind":"horse"}
{"op":"character.move","character":"horse","from":76,"steps":[{"kind":"walk","to":[0,0,2]},{"kind":"run","to":[0,0,12]}]}
{"op":"character.create","id":"mia","at":[0.85,0,0.25],"facing_deg":-90,"bottom":"trousers"}
{"op":"character.ride","character":"mia","on":"horse","from":76,"get_on":true}
```

- Move the mount first: `character.move` for animals and creatures, `node.move` for a bicycle. Call
  `character.ride` again after changing that move.
- Animals and creatures get saddle, stirrups, bridle and reins that fit them (`tack:false` leaves them out). On
  a winged one the rider sits before the wings; spines under the saddle are taken off.
- On a bicycle the feet turn the pedals as fast as it goes, and the back bends until the hands reach the bar. The
  handlebar of a ready-made bicycle steers along with `node.move`.
- `get_on` climbs up in the 72 frames before `from` from whichever side the rider stands on; `get_off` climbs
  down after `to`.
- `hands:"left"` keeps the right one free for `character.hold`: a lance, a flag.
- For other objects give `seat`, and `grips` and `feet` if there is something to hold and stand on.
- Not covered: rising to the trot, two people on one mount with their own reins, a bicycle that is pushed or
  leans against something, sitting sideways. Getting on takes a fixed time.

### Ready-made furniture, vehicles and buildings

![A taxi drives past a house, a shop and flats with lit windows at dusk](docs/images/street.gif)
![A room with a bookcase, a sofa with a woman on it, an armchair and lamps](docs/images/room.jpg)
*`examples/models.jsonl`: everything but the road, the trees and the woman is one `model.create` each*

```json
{"op":"model.create","id":"taxi","kind":"car","color":[0.62,0.33,0.015],"lit":true},
{"op":"node.move","id":"taxi","path":[[-14,0,0],[15,0,0]],"to":78,
 "wheels":["taxi_wheel_*"],"steers":["taxi_wheel_f*"]}
```

![A café terrace: a woman walks to a chair and sits down](docs/images/terrace.jpg)
*`examples/terrace.jsonl`: one table is laid, grouped and copied twice; the guest is told `"seat":"chair_b"`*

- `kind`: `chair`, `armchair`, `sofa`, `stool`, `bench`, `table`, `round_table`, `desk`, `bed`,
  `bookcase`, `cabinet`, `wardrobe`, `table_lamp`, `floor_lamp`, `street_lamp`; `car`, `van`, `truck`,
  `bus`, `sailboat`; `house`, `apartments`, `office`, `shop`, `barn`, and `room` (a floor and three
  walls to furnish; `ceiling` and `front_wall` close it). For the household: `counter`, `kitchen`, `fridge`, `stove`,
  `washing_machine`, `washbasin`, `toilet`, `bathtub`, `television`, `laptop`, `phone`, `cup`, `glass`,
  `bottle`, `plate`, `bowl`, `tray`, `vase`, `potted_plant`, `book`, `picture`, `clock`, `rug`, `pillow`,
  `pendant_lamp`, `bin`, and outside `fence`, `traffic_light`, `parasol`. To make a place lived in: `curtains`,
  `blanket` (folded), `basket`, `backdrop` (a studio's paper sweep for product pictures), `wall_shelf`, `coat_rack` (with coats, scarf and hat), `boots`, `teddy`,
  `toy_blocks`, `fireplace`, `monitor`, `candle`, `crate`, `barrel`, `chest` (opens), `traffic_cone`, `ladder`.
  To travel and to play: `bicycle`, `airplane` (an airliner), `small_plane`, `helicopter`, `hot_air_balloon`,
  `rocket`, `tent`, `balloons`, `gift`, `cake`, `guitar`; wheels, propellers, rotors and lids are nodes of their own.
- Optional: `at` (the middle of its foot), `facing_deg`, `size` [width, height, depth], `color`,
  `second_color`, `floors`, `lit` (lamps, headlights, some of the windows), `seed` (which books, which
  windows). They stand on y = 0 and face +Z.
- What moves is a node of its own at its hinge or hub: wheels, doors, drawers, a sail. The notes in the
  answer give their names and how far they go, the size it came to, the materials to repaint with
  `material.update`. To sit on one: `character.move` with `{"kind":"sit","seat":"sofa"}`.
- `"replace":true` puts it in the place of the one with this ID: a lamp switched on (`"lit":true`), a car in
  another colour, a sofa instead of a chair. It stands where that stood, and keeps its movement, its parent and
  what hangs on it. Say all that is wanted anew.
- `check` takes each for one object, so its joints are no mistakes.
- Not covered: insides (windows are dark or lit panes, cars have no seats), makes and models, and
  curved streets of houses. In a GLB a chair is 0.4 MB, a car 1.2, a house 2.5.

![A meadow with a tent, a bicycle, a helicopter and a small plane; two hot-air balloons and an airliner in the sky](docs/images/travel.jpg)
*The first scene of `examples/travel.jsonl`: one `model.create` for each thing*

### Houses from a floor plan

![A brick house from the street, its ground floor from above with named rooms, the furnished living room, and a woman on the stairs](docs/images/house.jpg)
*`examples/floor_plan.jsonl`: one `house.create`, furnished with `model.create`; nothing in it is modelled by hand*

![A living room with a fire, a teddy bear in an armchair and toys on the rug; the plan of the house with the names of its rooms; a crate, a barrel, an open chest, a traffic cone and a ladder](docs/images/home_things.jpg)
*`examples/home_things.jsonl`: the same with things that make it lived in, and a plan with names*

```json
{"op":"house.create","id":"home","outside":"bricks","rooms":[
  {"name":"living","from":[0,0],"to":[5.2,7]},
  {"name":"hall","from":[5.2,0],"to":[7.6,7],"floor":"tiles"},
  {"name":"kitchen","from":[7.6,0],"to":[11.4,7],"floor":"tiles"},
  {"name":"bedroom","storey":1,"from":[0,0],"to":[5.2,7]},
  {"name":"landing","storey":1,"from":[5.2,0],"to":[11.4,7]}],
 "stairs":[{"path":[[5.75,5.6],[5.75,1.4]]}]}
```

- `rooms`: `from` one corner `to` the opposite one, `[x, z]` in metres, or `corners` for other shapes; rooms
  that touch share a wall. `storey` 1 lies on storey 0. +Z is the front. Each may have its own
  `wall_color`, `floor` (`wood`, `tiles`, `stone`, `concrete`, `carpet`) and `floor_color`.
- **Doors and windows come by themselves**: a front door, a door into every room (from the hall where there
  is one), windows in all outer walls, small high ones in a bath. Or say which: `doors` `{between:["hall",
  "outside"], at, side, wide, high, kind: panels|glass|double|open, open_deg}` and `windows` `{room, side, count,
  wide, high, sill}`; `[]` is none.
- `stairs`: a `path` up from the first point to the last, with turns; steps, landings, rails and the hole in
  the floor above follow. A path that is too short is refused with the length it needs.
- `roof` `gable`, `hip`, `flat` or `none`; `outside` `plaster`, `bricks`, `boards`, `concrete`; `lamps` hangs a lamp
  with a light in every room.
- It is a group of parts to hide when you look in: `home_roof`, `home_ceiling_1`, `home_floor_1`, `home_ceiling_0`
  (`node.update visible:false`). Walls are `home_living_wall`, floors `home_living_floor`, with materials of the
  same names. Doors turn about their hinges: `home_front_door`, `home_kitchen_door`.
- **Plans with names**: every room is an empty node on the floor in its middle, `home_living`: `parent` for its
  furniture, and a place for its name. What the plan cuts away throws no shadow into it:

  ```json
  {"op":"camera.frame","id":"plan","view":"top","cut":1.4}
  {"kind":"render","camera":"plan","preset":"sky","quality":"high","path":"plan","labels":{"size":0.02,"items":[{"node":"home_living","text":"Living room\n24.6 m²","side":"on"}]}}
  ```

- People walk in and climb: `character.move` with `"on":"home"`. Put furniture at its height: 2.85 m on
  the first floor.
- **Inside it is as bright as in a photo**: by day the camera measures its brightness indoors
  (`exposure_ev100` is in the answer, and yours is used if you give one), and `bounce` is on by itself there.
- **Films of rooms do not flicker**: in a clip, bounced light is carried on from picture to picture where nothing
  changed, and made anew where something did, such as a lamp switched on. Single pictures do not depend on
  what was rendered before. The first picture of a clip takes longer (18 s instead of 8 in a furnished room).
- **Sun through windows** draws the panes and their bars on the floor, at every quality.
- Not covered: round walls, balconies, dormers, sloping ceilings, pipes and sockets. At `standard` corners and
  door frames show soft blotches; `final` is cleaner (this living room at 900x600: about half a minute).

### A whole city

![Glass and stone towers, streets with traffic and trees, a park](docs/images/city.jpg)
![A street corner at dusk with lit windows and street lamps](docs/images/city_dusk.jpg)
*`examples/city.jsonl`: one `city.create` for each*

```json
{"op":"city.create","id":"town","people":8},
{"op":"city.create","id":"night","lit":true,"blocks":[4,2],"floors":60,"seed":7},
{"op":"city.create","id":"homes","style":"suburb","drive_on":"left"}
```

One command lays out streets with crossings, signs, lamps and signals, fills the blocks with
buildings, plants trees and sends cars and people through it.

- `style`: `downtown` (glass and stone towers, the tallest in the middle), `town` (houses in rows
  with shops) or `suburb` (houses with gardens). `floors` is the height of the tallest, `blocks` how
  many there are along x and z (1 to 8), `block_size` their size, `parks` how many are green.
- `cars` drive from frame 0 to `to` (default 240), on the side of `drive_on`. They keep
  their distance, stop at red and turn off; their wheels turn. `parked: false` empties the kerbs.
- `people` (0 to 60, default 0) walk round their block, each in their own clothes. Everyone costs
  about a second and 10 to 15 MB in files. They do not cross the roads.
- `lit: true` is for the evening: windows, headlights and a lamp above every stretch of street.
  With `light.sun` at `elevation_deg` -6 use `exposure_ev100` 5, as the automatic exposure makes a
  day of it. By day, deep streets look best with `bounce: true` and about 12.
- The answer tells how large it became, where the streets run and three good places for a camera.
  Parts are called `town_building_3`, `town_car_7`, `town_person_2`, so that they can be changed,
  followed or deleted like anything else. The same `seed` gives the same city.
- Things of a kind share their meshes: nine blocks take 1 to 2 s to make. A picture takes
  6 to 20 s without a graphics card, and longer with `bounce`, which then needs about 4 GB.
- The buildings are empty inside (see `house.create`), and beyond the last street the land ends:
  render with `ground: true` and a green `ground_color`, or make a `mesh.terrain`.

### Logos and drawings (SVG)

![A mountain badge, a gold gear and a red heart, made from SVG drawings](docs/images/logos.jpg)
*`examples/logos.jsonl`: a file and two drawings written in the request*

```json
{"op":"model.svg","id":"logo","path":"logo.svg","without":["background"],"height":1.6,"depth":0.08,"raise":0.03,"bevel":0.008}
{"op":"model.svg","id":"star","svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><path fill='gold' d='M5 0L6 4H10L7 6L8 10L5 7.500L2 10L3 6L0 4H4Z'/></svg>"}
```

- Makes a group with one solid for each colour: node `logo_ff9f1c`, material `logo_ff9f1c_mat` for
  `material.update`. Centred on `at`, readable from +Z, turned with `facing_deg`.
- What lies over something else is let into it, so nothing flickers and it can be printed or exported.
  `raise` lets each layer stand out over the one below.
- `width` or `height` is the size of what is drawn, not of the page. `without` leaves out the
  `"background"` rectangle or colours.
- Takes fills, strokes with their ends, dashes, holes, clips, `use`, transforms, CSS and text (in the built-in
  font). Not masks, filters, patterns and pictures; a gradient becomes its mean colour, and half
  transparent parts become solid. The answer warns of what was not taken over. Up to 4,000 shapes and 200 colours.

### Drawings that draw themselves

![A blackboard on which chalk writes "How rain is made" and draws a sun, the sea, an arrow, a cloud and rain](docs/images/drawing.gif)
![A pencil sketch, a marker face and a brush drawing on a desk under a pink and blue neon sign](docs/images/sketches.jpg)
*`examples/drawings.jsonl`: explainer films, sketches, handwriting and neon with `drawing.create`*

```json
{"op":"drawing.create","id":"rain","at":[0,1.5,0.02],"pen":"chalk","from":0,"to":170,"strokes":[
 {"text":"How rain is made","size":0.1,"at":[0,0.48]},
 {"circle":[0.8,0.3,0.12],"fill":[0.95,0.72,0.15]},
 {"points":[[0.45,-0.35],[0.62,-0.2],[0.4,0.18]],"arrow":true}]}
{"op":"drawing.create","id":"face","path":"face.svg","height":0.36,"pen":"marker","tilt_deg":90}
{"op":"drawing.create","id":"neon","glow":6,"color":[1,0.08,0.25],"strokes":[{"text":"open late","size":0.2}]}
```

- A stroke is `points` (smooth, or straight with `smooth:false`; `closed`, `arrow`), handwritten `text`, a
  `circle` or a `box`, each with its own `color`, `width`, `fill` and `hatch`. Metres from the middle of the
  drawing, x right, y up. Points with a third number make a round line in space.
- `pen`: `marker`, `pen`, `pencil`, `chalk` or `brush`. Pencil and chalk leave grain and shade what they fill
  with strokes. `shake` is how unsteady the hand is, 0 draws with a ruler.
- With `to` the strokes come one after the other; a stroke's `from` and `to` give it its own time, `erase` wipes
  it away. The node `rain_tip` goes where the pen is: parent a piece of chalk or a pencil to it.
  `redraw:8` draws every line anew eight times a second, as films drawn by hand do.
- An SVG (`path` or `svg`) is drawn outline by outline and then filled.
- `at` a hair in front of the wall; `tilt_deg:90` lays it on a table. `glow` makes neon.
- Handwriting has Latin letters without accents, digits, signs and a few arrows; other scripts, Hindi too,
  come in the built-in font, wiped in from the left. A drawing that draws itself is large in a GLB: the lesson
  takes 12 MB.

### Labels that point at things

![An orange torch comes apart into ten pieces; then every piece gets its name on a card with a line to it](docs/images/labels.gif)
*`examples/labels.jsonl`: an exploded view, named with `labels`*

```json
{"kind":"render","camera":"cam","labels":[{"text":"Spring","node":"coil"},{"text":"Lens","node":"lens"}]}
{"kind":"render","camera":"cam","gif":{"from":0,"to":84,"step":4},"labels":{"size":0.032,"items":[
 {"text":"Two batteries,\n1.5 volts each","node":"cell_1","from":50}]}}
```

- `labels` goes with pictures, GIFs, videos, `render.settings` and the `look` of a film or shot. No camera
  work, no text objects: the cards stand clear of the things and of each other, beside them or, for things in
  a line, above and below; `side` puts one `left`, `right`, `top` or `bottom`; `on` lays it right on its place, without a line.
- A label points at the middle of what the camera sees of `node`, or exactly `at` a place (in the node's own
  axes, or in the world without `node`). In moving pictures the words stand still and the line follows.
- `from` and `to` are the frames at which it is seen; it fades in and out.
- The look: `{"items":[...],"size":0.03,"card":[0.01,0.03,0.08],"color":[1,1,1],"line":[1,0.5,0]}`, or
  `"card":false` for words alone. All scripts of the built-in fonts work, Hindi too.
- They are drawn on the finished picture: always sharp and readable, but also over a thing that stands in
  front, and not part of exported files. When the camera goes all round something the lines may cross it.

### Pictures that stick to things

![A racing car with stripes and a number, a flag and a T-shirt with the same emblem, a stencilled crate and a labelled bottle](docs/images/decals.jpg)
*`examples/decals.jsonl`: every sign and stripe is a small drawing in the request, stuck on with `node.decal`*

```json
{"op":"node.decal","id":"number","node":"car","svg":"<svg ...>","width":0.6,"from":"right","shift":[0.32,-0.06]}
{"op":"node.decal","id":"label","node":"bottle","path":"label.png","width":0.42,"wrap":true}
{"op":"node.decal","id":"print","node":"mia","texture":"emblem","width":0.2,"shift":[0,0.36]}
```

- The picture is a PNG or SVG (`path`), a drawing in the request (`svg`), a `texture` or a whole
  `material`. What it leaves empty stays empty. `width` or `height` is enough; the other follows.
- Seen `from` the `front`, `back`, `left`, `right`, `top` or `bottom` of the node (its own sides, also when it
  is turned) or from a direction, it lands in the middle of what is seen there. `shift` moves it to the right
  and up, in metres; `at` aims at a point in the world; `turn_deg` turns it.
- `wrap` winds it round an upright thing, as a label round a bottle, with its true length.
- It follows the surface and stays on it: on clothes that walk, a flag that blows, a car that drives. It is a node
  under the part it is on, with that part's gloss, and goes along into GLB, FBX and USD files.
- `reach` is how far behind the first point met the surface may lie (half the picture). It lands on one
  part: a number across a gap between two nodes needs two. It does not follow the shapes of a face (a smile), and
  nothing sticks to liquids.

### One light mesh for games and the web

![A car of 37,954 triangles beside its baked double of 5,000, and a walking person of 151,000 beside one of 8,000](docs/images/bake.jpg)
*`examples/bake.jsonl`: left the full things, right what `node.bake` made of them. A car goes from 20 parts and 37,954
triangles to one mesh of 5,000, a person from 9 parts and 151,226 to one of 8,000 that still walks and talks*

```json
{"op":"node.bake","id":"mia_light","node":"mia","triangles":8000}
```

- Everything visible below `node` becomes one mesh with one material and pictures of its own: colour, normal,
  surface (shade of nooks, roughness, metal) and glow. UVs do not overlap. `size` is their side (64 to 2048, default 1024).
- It takes the parts' place: `character.move`, `character.speak`, `shape.set`, `node.move` with wheels and tracks go on
  working, before or after. With `keep` the parts stay too.
- Fur, eyebrows and pictures stuck on are painted onto what they lie on; a head of hair gets a shell of its own. Faces that
  no one can see from outside are left out, and faces that talk get more of the picture.
- Bumps smaller than the triangles are in the normal map, so only the outline is coarser.
- Glass is painted with what is behind it. Cloth, liquids and hair in the wind stay as they are at `frame`. Things
  of many loose bits, such as leaves, cannot get much lighter; the answer warns when `triangles` was not reached.
- The person as GLB with its movement is 2.2 MB.

### Characters that move by themselves

![A character gets up from a bench, runs, jumps over a crate, climbs a podium, cheers and waves](docs/images/walk.gif)
*`examples/walk.jsonl`: the whole performance is the one operation below. No key pose is set by hand.*

`character.move` makes a two-legged character act out a list of steps:

```json
{"op":"character.move","character":"body","on":["lawn","steps"],"steps":[
  {"kind":"sit","seat":[-3.2,0.42,0],"seconds":1},
  {"kind":"run","to":[-0.3,0,0]},
  {"kind":"jump","to":[1.3,0,0],"height":0.5},
  {"kind":"walk","to":[4.2,0.48,0]},
  {"kind":"stand","face":[4.2,0,9],"arms":"cheer","seconds":1.3},
  {"kind":"stand","arms":"wave","seconds":2,"look":[4.6,1.6,6]}]}
```

- `character` is the skinned mesh, its hips joint or a group around it. The skeleton is found by
  itself: by names (`foot_l`, `mixamorig:LeftFoot`, `foot.L` ...), else by its shape. Where that
  fails, `joints` names the feet and hands. It must stand upright along +Y in the pose it was built in.
- Kinds: `stand`, `walk`, `run`, `jump`, `sit`. `to` is a point on the ground, or a list of points
  to go through in a curve. Without `to`, `walk` and `run` go straight ahead for `seconds`.
- Things can be named instead of measured: `"seat":"chair"` walks round to the front of a chair, bench or
  sofa and sits down on it, `"to":"table"` goes up to it, `"look":"tom"` and `"face":"tom"` turn to his
  face. The names mean where those things are when the steps begin; someone who walks away is not followed.
- `arms`: `swing` (default), `wave`, `cheer`, `carry`. `look` turns the head to a point.
- A foot on the ground stays where it is. Step length, speed and the height of a jump follow from the
  length of the legs, so a small character takes small steps; `speed` and `height` change them.
- `on` names what to walk on (stairs, hills). Otherwise the ground is at the height of the points.
- The response's `notes` give the frames of each step and where it ends, to time a camera or a
  ball by: `walk 186-277`.
- It goes on from where the character is at frame `from`, and blends out of what it was doing.
  Keys of other joints (fingers, faces) stay. `in_place: true` walks on the spot, for games.
- The result is ordinary joint keyframes: undo takes them back, GLB carries them.
- Not covered: walking around obstacles by itself. Plan the way with the points in
  `to`.

### Hands that hold things

![A woman takes a cup from a table and carries it to another, a man lifts a box off the floor](docs/images/carry.gif)
*`examples/carry.jsonl`: two `character.hold` operations on top of two walks.*

```json
{"op":"character.hold","character":"mia","node":"cup","from":58,"to":236,"put":[2.45,0.75,-0.15]}
{"op":"character.hold","character":"tom","node":"box","hand":"both","from":78}
{"op":"character.hold","character":"leo","node":"torch","carry":"up","hand":"left","grip":[0,-0.2,0]}
```

- The arm reaches out in the 0.8 s before `from`, back and knees bend as far as is needed (down to the
  floor), and every finger closes until it touches the thing. Feet stay where they are.
- Then the thing goes along, upright, through whatever the character does: `carry` is `front`, `side`
  (the arm swings as before: a bag, a stick) or `up`. With `to` and `put` it is put down again.
- If the thing is out of reach at `from`, it is in the hand from then on, and a warning says where to
  walk to have it picked up instead. So one operation is enough to give somebody a prop.
- `bring` takes it to the mouth or ear on the way: sips, bites, phone calls (below).
- Call it after the `character.move` and `character.play` that cover these frames: those would write
  over the arms. A second hold can take over from the first, also in another character's hand.
- The thing goes over the edge of a table, not through it, and elbows move out to clear what stands
  there. This looks at the furniture as it is at `from`, so create it first.
- Not covered: things that bend, arms that avoid the own body, and ways around tall things.

### Drinking, eating, phoning

![A woman at a table reaches for her cup, sips twice and puts it back; a man walks in on the phone](docs/images/cafe.gif)
*`examples/cafe.jsonl`: one `character.move` and one `character.hold` each.*

```json
{"op":"character.hold","character":"eva","node":"cup","from":50,"to":190,"put":[-0.68,0.75,0],
 "bring":[{"at":"mouth","from":90,"to":105},{"at":"mouth","from":140,"to":150,"tilt_deg":45}]}
{"op":"character.hold","character":"ben","node":"phone","bring":[{"at":"ear","from":0,"to":170}]}
{"op":"character.hold","character":"kid","node":"apple","from":10,"bring":[{"at":"mouth","from":50,"to":60,"tilt_deg":0}]}
```

- From `from` to `to` the thing is at the lips or the ear; it gets there in the 0.7 s before and leaves
  in the 0.7 s after. The first can begin 0.7 s after it is taken.
- Cups and bottles tip by `tilt_deg` (default 30) with the rim at the lips, and the head goes back a
  little. With 0 it is something to bite: the hand brings it from below, its edge to the mouth.
- A phone lies flat at the ear, the hand on its back. `"carry":"mouth"` and `"carry":"ear"` keep a
  thing there all the time: a flute, a long call.
- Who sits down at a table (`character.move`, `sit`) has the hands on it instead of in it.
- Not covered: the drink does not get less, food keeps its shape, and the mouth opens only with
  `character.speak` or a shape of the face.

### Hair, skirts, tails and chains that swing

![Two women in a dress and a long skirt run past a lantern on a chain; hair and cloth fly and settle](docs/images/swing.gif)
*`examples/swing.jsonl`: hair and skirts need no operation of their own; the lantern has one.*

```json
{"op":"joints.swing","nodes":["tail_1"],"to":200}
{"op":"joints.swing","nodes":["chain_1"],"wind":[-7,0,3],"to":130}
{"op":"joints.swing","character":"mia","wind":[0,0,-5]}
```

- `nodes` names the first of each chain; everything below it lags behind, swings on and comes to rest.
  They can be joints of a skeleton (tail, ears) or plain nodes (links, a lamp, an earring).
- People with hair `long`, `bob` or `ponytail` have joints for it, and those with a skirt or dress for
  that (12 chains, `mia_skirt_1_1` ...). They go along by themselves after `character.move`, `.play`
  and `.hold`. With `character` you add wind or change how they swing.
- A skirt hangs over the legs: they push it out of the way, and on a chair it lies on the lap. If
  you turn the legs yourself with `track.set`, call `joints.swing` with `character` afterwards. It
  does not meet the chair, the arms or other people.
- `stiffness` and `damping` say how. The shape a chain has is how it hangs; `gravity: 1` lets one fall
  that was built sticking out. A 1 m pendulum takes 2.0 s, as it should.
- Hair slides over head, neck, chest and arms of its own skeleton. It is an approximation: a strand
  can still dip into a shoulder for a moment, and it does not meet other things.
- It writes ordinary rotation keys, so it is in the GLB, FBX and USD too. Call it last.

### Recorded movements (motion capture)

![A woman, a tall man and a boy do the same dance, each with steps of their own size](docs/images/dance.gif)
*`examples/dance.jsonl`: one recording, three `character.play` operations.*

```json
{"op":"character.play","character":"mia","path":"dance.bvh"}
{"op":"character.play","character":"tom","path":"kick.fbx","from":120,"clip":[1.5,4],"speed":0.8}
{"op":"character.play","character":"leo","source":"mia","times":2}
```

- The recording is a BVH file (what motion capture libraries offer), a GLB, FBX or USD file with a
  moving skeleton, or another character in the scene (`source`).
- Both skeletons are found by themselves, by names or by shape. They may be of any size, unit, joint
  names and pose they were built in. Where that fails, `joints` and `source_joints` name feet and hands.
- Hips, spine, head, arms, legs, feet and toes turn as recorded. Steps get the length that fits the
  legs, and a foot that stands in the recording stands here.
- It begins where the character is at frame `from`, looking the way it looks there, and blends out of
  what it was doing. So `character.move` and `character.play` can follow each other.
- `clip` takes a part of the recording in seconds, `speed` changes the pace, `times` repeats it, each
  round going on from where the last one ended, `in_place` keeps it on the spot.
- BVH files do not say their unit or which way is up. Both are worked out from the skeleton (Blender
  writes Z up, most others Y up); `scene.import` warns where it changed something.
- `scene.import` reads a BVH as a bare skeleton with its keyframes, if that is what you want.
- Not covered: fingers and wrists, hands that must touch something (their place follows from the
  length of the arms), and ground that is not level. Look at the licence of recordings you use.

### Characters that talk

![A woman and a dog talk, their lips and jaws moving with the words](docs/images/speak.gif)
*`examples/speak.jsonl`: three `character.speak` operations and the film's own voices (a GIF is
silent; the film is not).*

```json
{"op":"character.speak","character":"mia","text":"Hello Rex! Did you eat my sandwich?","from":12}
{"op":"character.speak","character":"rex","path":"rex.wav","text":"It was the cat."}
{"kind":"film","shots":[{"camera":"c","from":0,"to":120}],"sound":[
  {"say":"Hello Rex! Did you eat my sandwich?","voice":"woman","frame":12,"node":"mia"},
  {"file":"rex.wav","frame":104,"node":"rex"}]}
```

- Lips close on m, b and p, round on oo and w, and open as far as each vowel needs. The head nods on
  stressed words, brows go up in questions, and the eyes blink. `still: true` moves the mouth only.
- `text` is read by rules of English and Hindi, in Latin letters or Devanagari, numbers included.
  Rare names may come out wrong: write them as they sound. Other languages are read letter by letter.
- `path` is a recording (WAV, MP3 or Ogg). The lips then follow what is heard, in any language; with
  its `text` as well they are more exact.
- The answer's notes give the frame each word begins at, for gestures and cuts, and the line that
  makes it heard in a film.
- `say` in a film's `sound` speaks with a made voice: `man`, `woman`, `child`, `deep`, `robot`. It
  sounds like a talking machine of the 1980s; for a real voice bring a recording.
- Works on people of `character.create`, animals of `animal.create` (they open their jaws), and any
  face with shapes named `open`, `oo`, `press`, `smile`, or as ARKit, Oculus or VRM name them.
- It writes ordinary keys, so it is in GLB, FBX and USD too. Call it after `character.move`, which
  sets the head anew.

## Physics

![A wrecking ball goes through a brick wall](docs/images/wall.gif)
![A checked cloth hangs over a round table with a bowl of fruit](docs/images/tablecloth.jpg)
*`examples/physics.jsonl`: the wall is one `physics.simulate`; the cloth is one `mesh.drape`,
and the fruit fell into the bowl by itself.*

`physics.simulate` lets nodes fall, collide and come to rest:

```json
{"op":"physics.simulate","nodes":["brick*",{"node":"ball","velocity":[8,0,0],"density":7800}],"to":90}
```

- `nodes` names what falls; `"brick*"` takes every node with a mesh whose ID starts so. With
  settings: `mass` or `density` (500 kg/m³), `friction`, `bounce`, `velocity`, `spin_deg`,
  `release` (the frame it is let go at) and `shape`.
- Every other visible node with a mesh is in the way, or only the `obstacles` you name. Those
  with keyframes push what they meet. There is an endless `floor` at y = 0 unless you say
  otherwise.
- The result is ordinary keyframes: it renders, makes GIFs, exports to GLB and can be edited or
  undone like any animation. What rests costs no keys. Keys from `from` on are replaced.
- `"result":"settle"` stores only where things come to rest: heaps, scattered toys, fruit in a
  bowl, for a still picture.
- `joints` hold a falling node to another or to the world: see below.
- Hollow and bent meshes collide as they are: obstacles by their triangles, falling ones as up
  to 32 convex pieces.
- Things that start inside each other are reported, because they fly apart.

#### Joints: springs, motors and things that come apart

![A red buggy on springs drives over three logs, through swing doors that close behind it, and under a gate that lifts](docs/images/joints.gif)
*`examples/joints.jsonl`: four sprung hubs, four driven wheels, two doors and a gate in one
`physics.simulate`. Nothing here is animated by hand.*

```json
"joints":[
  {"kind":"slide","a":"buggy","b":"hub_fl","at":[0.48,0.24,-0.2],"limits":[-0.09,0.07],"spring":{"hertz":1.3,"damping":0.25}},
  {"kind":"hinge","a":"wheel_fl","b":"hub_fl","at":[0.48,0.24,-0.36],"motor":{"speed":-600,"force":45}},
  {"kind":"hinge","a":"door","b":"post","at":[5.6,0.75,0.91],"axis":[0,1,0],"limits_deg":[-115,115],"spring":{"hertz":0.7}}]
```

| `kind` | What it lets `a` do | Its fields |
|---|---|---|
| `fixed` | nothing | |
| `ball` | turn every way: chains, a wrecking ball | `swing_deg`: how far it bends |
| `hinge` | turn about `axis`: doors, wheels | `limits_deg`, `spring`, `motor` |
| `slide` | go along `axis`: drawers, lifts, suspension | `limits` in metres, `spring`, `motor` |
| `rope` | go no farther than `length` from `to` | `to`, `length` |
| `spring` | swing about `length` from `to`: bungee cords | `to`, `length`, `spring` |

- Leave out `b` to hold `a` to the world. `at` and `to` are world positions at the start.
- `spring` brings a hinge or slide back to where it started. `hertz` is how often `a` would swing
  in a second if `b` stood still, so make the heavier one `a`. Under a load of `a` alone it gives
  by 0.25 m at 1 Hz, 0.06 m at 2 Hz.
- `motor` has a `speed` (degrees or metres a second), a `force` it cannot exceed, and frames
  `from` and `to`. After that it runs free; a stop that holds needs limits.
- `breaks` is the pull in newtons at which any joint comes apart; 1 kg hangs with 9.8. The frame
  is told in the warnings.
- What a joint holds does not collide with each other, ropes and springs apart. Joints are not
  drawn: `mesh.rope` shows a rope, chain or coil.

#### Ropes, chains and coil springs

![A woman walks a dog on a red leash past a tyre that swings on a rope, a sign on two chains and a weight that bounces on a coil spring](docs/images/ropes.gif)
*`examples/ropes.jsonl`: joints hold the three things, five `mesh.rope` show what they hang on*

```json
{"op":"mesh.rope","id":"leash_m","a":{"node":"mia_hand_r"},"b":{"node":"rex_neck_2"},"length":1.65,"radius":0.008,"to":150}
{"op":"node.create","id":"leash","mesh":"leash_m","material":"red"}
```

- An end is a world position that stays, or a `node` it goes with; `at` says where on it, as a
  world position at the first frame. Without `b` the rope hangs free.
- It hangs by its weight at its exact `length`, swings when its ends move, blows in the `wind`,
  bends no tighter than a rope can and lies on the floor. It does not meet other things.
- `look` is `rope` (cables, strings, hoses), `chain` or `spring`, a coil of `coils` turns that is
  always straight between its ends.
- With `to` it moves, without it hangs still: washing lines, power lines, bunting.
- It holds nothing by itself. If its ends get farther apart than its length, it stretches and a
  warning tells by how much.

`mesh.drape` lets a sheet fall as cloth over what is under it and stores the shape it comes to
rest in: tablecloths, blankets, curtains (`"pin_side":"+y"`), flags (`"pin_side":"-x"` with
`wind`). Start from a `mesh.plane` with `divisions` 30 to 60. `stiffness` goes from silk (0) to
leather (1). A sheet of 1681 points takes 5 to 10 s here; at most 5000 points.

Name a last frame and the motion itself is kept:

![A ball pushes through a red curtain](docs/images/curtain.gif) ![A striped flag in the wind](docs/images/flag.gif)
*`examples/cloth.jsonl`*

```json
{"op":"mesh.drape","id":"flying","node":"flag","pin_side":"-x","wind":[7,0,1],"lead_in":2,"to":90}
```

- People and other skinned bodies are in the way as they move, joint by joint: a cape on
  `mia_upper_chest`, a blanket over someone who sits. The same goes for `physics.simulate`,
  rain, water and smoke. The body itself is not pushed back.
- What has keyframes pushes the cloth, falling things from `physics.simulate` too. Cloth does
  not push back.
- A held cloth goes where its node goes: a flag on a moving pole, a cape. `release` is the frame
  at which it is let go.
- `gusts` (0 to 1, default 0.5) make the wind swirl; `lead_in` runs the cloth for some seconds
  before the first frame, so that a flag already flies.
- The node keeps an ordinary mesh with a list of shapes. `mesh.subdivide` and `mesh.unwrap`
  keep the motion; other mesh ops take the shape at rest and say so. In GLB the shapes are
  morph targets, which Blender plays to within 0.1 mm.
- 90 frames of a 1681-point curtain take about 4 s here.

![A red ball breaks through a paper screen](docs/images/tear.gif)
*`examples/tear.jsonl`*

```json
{"op":"mesh.drape","id":"torn","node":"screen","pins":[[-1.2,0.25,0],[1.2,0.25,0]],"tear":0.12,"stiffness":0.7,"to":50}
```

- `tear` lets it rip where it is stretched by more than this share of its length: 0.05 for paper, 0.1 for old
  linen, 0.3 for a flag that only frays in a storm. The answer says when it tore and into how many pieces.
  It tears between its points, so the more `divisions`, the finer. A flat sheet gets its points a little
  out of line, which makes the edges ragged.
- It stays one mesh whose points are double where it will tear, so files with it play in other programs too.

Checked against the textbook in `crates/physics`: free fall, bounce height, sliding on a slope,
a pendulum's period, how far a hanging sheet leans in the wind. A second run of the same request
gives the same scene hash. A pile of 1000 mixed boxes, cans and letters over 200 frames takes
10 s on this 4-core machine, using one core. The solver is
[Rapier](https://rapier.rs) (Apache-2.0).

### One surface through several sections

![An open boat, a toy car, a green glass bottle, a clay jug with a handle and a bent steel duct](docs/images/loft.jpg)
*`examples/loft.jsonl`: every one of these is one `mesh.loft` through four to eight sections; the wheels are not*

```json
{"op":"mesh.loft","id":"bottle","sections":[
  {"at":[0,0,0],"size":[0.07,0.05],"round":0.5},
  {"at":[0,0.15,0],"size":[0.07,0.05],"round":0.5},
  {"at":[0,0.2,0],"size":0.028},
  {"at":[0,0.25,0],"size":0.028}]}
```

- `mesh.loft` lays one smooth skin over cross-sections in their order: hulls, bottles, car bodies, handles, ducts
  from square to round. It never swings beyond them, so straight parts stay straight. `smooth:false` joins them
  with straight pieces, `sharp:true` on a section lets an edge go round there.
- A section is a `size` (one number or `[width, height]`) with `round` from 0, a rectangle, to 1, an ellipse, or
  an `outline` of points `[right, up]` looking along the way. Outlines with as many points as each other are
  joined point to point, others by their length. `turn_deg` turns one in its plane.
- Each section faces along the way; `up` says how it stands. On the way up, outlines are `[x, z]`. Where the
  way turns back, as from the outside of a jug over the rim and down inside, give `facing:[0,1,0]`.
- The ends are `flat`, `round` or `open` (`start`, `end`); size 0 makes a tip. `closed:true` makes a ring.
- `sheet:true` takes outlines as open lines: a hull without a deck, a sail, a slide. `mesh.modify` with `shell`
  gives it a thickness.

### Roads, rails and things that drive

![A red car on a coast road with palms, lamps and a railing, seen from a camera that follows it](docs/images/along.gif)

![A toy train on a loop of rails](docs/images/train.jpg)
*`examples/along.jsonl`: the road, its markings, kerbs, railing, lamps and palms all take the same `path`.*

```json
{"op":"mesh.sweep","id":"road_m","outline":[[-3.4,-0.1],[3.4,-0.1],[3.4,0.05],[-3.4,0.05]],"path":[[-90,0,10],[-20,0,-6],[45,0,10]]}
{"op":"mesh.sweep","id":"line_m","outline":[[-0.07,0.04],[0.07,0.04],[0.07,0.058],[-0.07,0.058]],"path":[[-90,0,10],[-20,0,-6],[45,0,10]],"dash":[2,3]}
{"op":"node.pattern","id":"lamp","pattern":{"kind":"path","path":[[-90,0,10],[-20,0,-6],[45,0,10]],"spacing":18}}
{"op":"node.move","id":"car","path":[[-90,0,10],[-20,0,-6],[45,0,10]],"speed":14,"wheels":["fl","fr","rl","rr"],"steers":["fl","fr"]}
```

- `mesh.sweep` runs an `outline` (`[right, up]`, looking along) along a path: roads, kerbs, rails,
  mouldings, picture frames. `dash` cuts it into pieces, `sizes` and `twist_deg` change it on the way,
  `"smooth":false` mitres the corners. A path that climbs straight up needs another `up`.
- `node.pattern` with `"kind":"path"` spaces copies along one, by `count` or `spacing`. The node's own
  place is its distance from the path: `[2,0,0]` is 2 m to the left.
- `node.move` lets a node travel: by `speed` or arriving `to` a frame, setting off and braking gently.
  `wheels` roll as far as it goes and `steers` turn into the curve; `on` follows the height and tilt
  of terrain; `lean` 1 leans a motorbike or a plane into curves; `offset` keeps the carriages of a
  train behind each other; `laps` goes round a closed path. `camera.move` with `follow` goes along.
- Not covered: suspension, skids, traffic that avoids each other, a loop the loop (up stays up), and
  roads that lay themselves over hills: give their path the heights.

### Trees and bushes

![An autumn park in the wind: a woman in a long skirt walks between an orange and a yellow tree](docs/images/trees.gif)
*`examples/trees.jsonl`: each tree is one `mesh.tree`; the firs behind are two, spread by `node.scatter`.*

![Birch, oak, pine, bush, cypress, willow and palm](docs/images/tree_kinds.jpg)

```json
{"op":"mesh.tree","id":"oak_m","kind":"oak","height":8,"seed":7,"leaf_color":[0.5,0.13,0.012],"wind":[5,0,1.5],"to":90}
{"op":"material.create","id":"plant","base_color":[1,1,1,1],"roughness":0.75}
{"op":"node.create","id":"oak","mesh":"oak_m","material":"plant"}
```

- `kind`: `oak`, `birch`, `pine` (open whorls), `spruce` (dense, 16 m: mountain woods, a Christmas tree), `cypress`, `willow`, `palm`, `bush`. Each `seed` grows another one.
  `height` is met within a quarter. It stands on Y = 0.
- `leaves` 0 to 1: 0 is winter. `leaf_color` makes an oak a maple in autumn or a cherry in blossom.
- Bark and leaves have their own colours in the mesh, so give the node a white material. `only`
  (`wood` or `leaves`) with the same seed makes two meshes that fit, for two materials.
- Sunlight shines through the leaves in our pictures; other programs show them as plain surfaces.
- `wind` with `to` lets it sway: the crown bends, limbs swing and leaves flutter, each in its own time.
- About 100,000 to 200,000 corners and 4 to 8 MB each in a GLB. For a wood make two or three with
  `detail` 0.25 and spread them; what is far away is drawn and lit with fewer leaves by itself. Below `detail` 0.1 a
  pine, spruce or cypress is one ragged shape of about 600 triangles, for games and small files.
- Not covered: likeness to a certain species, flowers, fruit, falling leaves (use `mesh.particles`),
  and things that push the leaves.

### Hair, fur and grass

![A furry animal on a lawn in the wind](docs/images/hair.gif)
*`examples/hair.jsonl`: fur and lawn are one `mesh.hair` each*

```json
{"op":"mesh.hair","id":"fur","source":"body","count":26000,"length":"0.05 + 0.03 * noise(p * 6)",
 "comb":[0,-1.3,0],"clump":0.45,"color":"mix(#2c1509, #d9a566, along)","wind":[3.5,0,0.8],"to":48},
{"op":"node.create","id":"coat","mesh":"fur","material":"white","parent":"bear"}
```

- `length`, `density` (where it grows), `comb` and `color` take the formulas of `material.nodes`,
  with `along` (0 at the root, 1 at the tip) and `strand` (a number per strand).
- `droop` (hangs down, over the body and not through it), `curl` and `turns`, `clump` (locks and
  tufts), `frizz`, `vary`; `blades` makes flat ones. Lawns and meadows: [`grass.create`](#meadows).
- `wind` with `to` lets it sway in gusts. It is not simulated: this hair does not swing after
  what it grows on. People's own hair does, see `joints.swing`.
- Strands are real geometry with their colours in the mesh, so they cast shadows on each other and
  go into GLB files. Up to 100,000 a mesh. Bounced light and reflections see thick hair with fewer,
  wider strands.

#### Feathers on anything

![A carnival mask with a coat of small feathers and a plume of long ones](docs/images/feathers.jpg)
*`examples/feathers.jsonl`: the coat is one `mesh.hair`, the plume another*

```json
{"op":"mesh.hair","id":"coat","source":"mask","feathers":"round","count":9000,"length":0.02,
 "comb":"vec3(p.x*60, p.y*50, 0)","color":"mix(#0b3b6e, #0f8f86, along)"},
{"op":"node.create","id":"worn","mesh":"coat","material":"coat_mat","parent":"mask_node"}
```

- `round` ones lie flat on the surface like tiles, the way `comb` says (downwards unless told
  otherwise). `long` ones stand out of it, as in plumes, fans and arrows. They face the way the
  surface does.
- The material `<id>_mat`, with the shaft, the barbs and the cut-out edge, is made along with them.
- They keep a distance, so `count` is the most there can be: give plenty for a full coat, few for a
  few. A note says how many grew. `radius` is half their width; else it goes with their length.
- Everything else is as for hair: formulas, `vary`, `wind`, GLB files.
- Not covered: feathers on something that bends (they stay as they grew: for birds and winged
  creatures use `creature.create`), and fluffy ostrich plumes.

### Water and other liquids

![Water pours into a glass and comes to rest](docs/images/water.gif)
*`examples/water.jsonl`: the water is one `mesh.liquid`*

```json
{"op":"mesh.liquid","id":"water","pour":[{"at":[0,0.21,0],"radius":0.007,"velocity":[0,-0.7,0],"to":66}],"to":110},
{"op":"node.create","id":"water_n","mesh":"water","material":"water_mat"}
```

- `fill` is liquid that is there at the start: `{"in":"glass","level":0.6}` fills whatever that
  node can hold; or a box, a ball or a cylinder in the air. `pour` is a stream. Both take lists.
- Everything visible is in its way. What has keyframes pushes it, and a jug that tips pours out.
  It pushes back only at what is listed in `floats` (below).
- The mesh is another one at every frame, in world coordinates: show it with a node without a
  transform, and render `frames`, `gif` or `video`. `"result":"settle"` keeps only the shape at
  rest, for a still picture.
- `within` with `"walls":true` is a tank or a stretch of sea. Without `within` the space is
  chosen around the vessel or the fall; what leaves it is gone, and a warning says how much.
- `viscosity` in Pa s: water 0.001, syrup 3, honey 10. `detail` (default 64) is the number of
  grid cells along the longest side.
- Up to a cell and a half from a wall the surface is drawn onto it. Where walls are thinner than
  a cell, a poured glass therefore looks too full: the one above by 17 % with `detail` 80, by
  32 % with 40.
- GLB cannot hold it: the file gets the last shape, and a warning.

It is a particle and grid method (APIC). Checked
in `crates/physics`: a cup loses nothing, a tank fills to the right level within 12 %, and the
same request gives the same scene hash, on one core or four. 100 frames of the glass above take
about 20 s here with `detail` 80. No surface tension yet.

![A wave breaks on two rocks: spray flies, foam drifts](docs/images/wave.gif)
*`examples/wave.jsonl`: `foam` on the same `mesh.liquid`*

`"foam":1` adds white water where the liquid is fast and torn: spray that flies, foam that
drifts on top and bursts within seconds, bubbles that rise. It is a second mesh, `ID_foam`:

```json
{"op":"mesh.liquid","id":"sea","fill":[{"at":[-2,0.65,0],"size":[1.4,1.3,3]}],"within":{"min":[-2.7,0,-1.5],"max":[2.7,2.4,1.5]},"walls":true,"foam":1},
{"op":"node.create","id":"foam_n","mesh":"sea_foam","material":"white"}
```

It does not push back on the liquid, and it needs speed: from about 0.6 m/s. A gentle pour into
a glass has none. At most 80,000 flecks at once, fewer over many frames.

### Lightning and sparks

One command makes a forked bolt, its glow and the light it throws on everything around. With `strikes` it is there
only at those frames, flashing several times within a third of a second as real lightning does:

```json
{"op":"lightning.create","id":"bolt","from":[-16,48,-62],"to":[-9,6,-52],"strikes":[20,75]}
```

![A bolt of lightning behind a tree and a barn with one lit window, under a cloudy night sky with a moon](docs/images/lightning.jpg)
*The first scene of `examples/lightning.jsonl`; give the picture `glow: true`*

### Changing whole meshes

![Six objects made of plain boxes, balls and rings](docs/images/modify.jpg)
*`examples/modify.jsonl`: everything here is a box, ball, plane or ring with one `mesh.modify`*

`mesh.modify` makes a copy of a mesh with changes made one after the other, as Blender's modifiers do:

```json
{"op":"mesh.modify","id":"vase","source":"block","steps":[
 {"kind":"taper","axis":"y","scale":1.5},{"kind":"twist","axis":"y","deg":120},
 {"kind":"delete","faces":"top"},{"kind":"shell","thickness":0.035}]}
```

| Step | Does |
|---|---|
| `mirror` | Keeps the part on one side of a plane and adds its mirror image, joined |
| `cut` | Cuts with a plane and closes the cut; `keep` is `"+x"`, any direction, or `"both"` for new edges only |
| `fill` | Closes every opening |
| `pull` | Pulls at a place as at clay, less and less out to `reach` |
| `follow` | Lays a mesh along a path, stretched to it or as long as it was |
| `bend`, `twist`, `taper` | Between `from` and `to`, or all of it. A plain box is cut finely enough by itself |
| `bridge` | A smooth tube from one place to another, grown together with the mesh: handles, necks, tunnels |
| `quads` | A new skin of even four-sided faces that follow the form (retopology): for sculpts, scans, cut solids, creatures |
| `lattice` | A soft cage of points round the mesh: move some and it goes along, smoothly |
| `shell` | Gives a surface a thickness; makes a closed mesh hollow |
| `wire` | Only bars along the edges, as one closed solid |
| `extrude` | Draws faces in (`inset`) and pulls them out or in (`depth`), together or `each` on its own |
| `delete` | Leaves faces out |
| `repeat` | Copies in a row or round an axis, in one mesh |
| `move` | Moves points by a formula of `p` and `n`, as in `material.nodes` |
| `smooth` | Evens out bumps, keeping the size |
| `decimate` | Fewer triangles where they are missed least; tags, borders and textures stay |
| `remesh` | A new skin of even squares; parts that overlap become one |
| `weld` | Joins points that lie together |
| `shade` | `smooth_deg`: faces that meet at less are shaded as one round surface (0 every facet shows, 180 none) |
| `wrap` | Lays points onto another mesh |

`faces` is a tag (`"top"`), `"all"`, `{"facing":"+y"}`, `{"where":"p.y > 0.5"}` or a list. If the
source moves (cloth, water), the result moves too as long as it keeps its number of points.
`remesh` needs a closed mesh and loses tags and textures. `extrude`, `shell` and `bend` do not
check whether the result runs into itself.

![A box house and the same one leaning with a belly, a loaf made from a brick, and the word WOBBLY in waves](docs/images/lattice.jpg)
*The second scene of `examples/modify.jsonl`: box, brick and letters, each with one `lattice`*

`bridge` grows a tube between two places: `{"at","radius"}` cuts a round hole where the surface is nearest, `{"at"}`
alone takes the nearest opening, a choice of faces makes way. `soft` rounds the transition, `middle` is the
thickness halfway, `path` leads it through places, `bow` says how far out it swings. Ends that look away from each
other become a tunnel through the mesh:

```json
{"op":"mesh.modify","id":"mug","source":"cup","steps":[{"kind":"bridge","soft":0.006,
 "between":[{"at":[0.05,0.08,0],"radius":0.014},{"at":[0.05,0.03,0],"radius":0.014}]}]}
```

![A jug and a kettlebell with handles, a block with round tunnels and a loop over its edge, a golden dumbbell](docs/images/bridge.jpg)
*The third scene of `examples/modify.jsonl`: every handle, tunnel and neck is one `bridge` step*

`quads` lays a new skin of `faces` (4000 if not said) even four-sided faces over any mesh, like Blender's Quad Remesh:
loops run round legs, necks and holes, so a sculpt, a scan or a solid full of cuts can be edited, bent and smoothed
(`mesh.subdivide`) well. Edges sharper than `crease_deg` (40), borders and the borders of tags stay where they are;
`"symmetric":"x"` makes both sides alike. Colours painted on the mesh, tags, joints and named shapes carry over, so a
creature keeps walking; where pictures lay on the old mesh (UVs) is lost: bake or paint afterwards. Files to Blender (`.blend`, `.fbx`, `.obj`,
`.usda`) keep the four-sided faces.

```json
{"op":"mesh.modify","id":"tidy","source":"scan","steps":[{"kind":"quads","faces":2600,"symmetric":"x"}]}
```

![A clay cat as a scan of uneven triangles, and the same cat in even squares that run round legs, neck and tail](docs/images/retopo.jpg)
*`examples/retopo.jsonl`. On this scan Blender 5.3.1's own QuadriFlow gives corners 8.2° off square on average and
97.6 % regular points, this step 4.9° and 95.9 %; both take about a second*

`node.deform` does the same to everything below a node together: a bottle with its cap and label, a ready-made
model, an imported object. It knows `bend`, `twist`, `taper`, `lattice`, `pull`, `move` and `follow`:

```json
{"op":"model.create","id":"lamp","kind":"street_lamp"}
{"op":"node.deform","node":"lamp","steps":[{"kind":"bend","axis":"y","toward":"-x","deg":70}]}
```

![A yellow house that leans, windows, door and roof with it, a bowing street lamp and a toy-like red car on a paper backdrop](docs/images/deform.jpg)
*The fourth scene of `examples/modify.jsonl`: three ready-made models, one `node.deform` each, on `kind: "backdrop"`*

`lattice` reshapes anything by a few points: `grid` says how many along X, Y and Z, each of the `moves` names some
of them (`null`: all along that axis) and shifts them `by` metres or draws them apart or together by `scale`.
The mesh is exactly where the cage points are and smooth between them:

```json
{"op":"mesh.modify","id":"loaf","source":"brick","steps":[{"kind":"lattice","grid":[3,3,3],"moves":[
 {"at":[1,2,1],"by":[0,0.05,0]},{"at":[null,1,null],"scale":[1.1,1,1.1]}]}]}
```

![A bowl cut from a ball, letters round an arch, a bird pulled out of a ball and a coil that was a straight bar](docs/images/cuts.jpg)
*`examples/cuts.jsonl`: `cut`, `follow`, `pull` and `follow` again*

```json
{"op":"mesh.modify","id":"bird_m","source":"ball","steps":[
 {"kind":"pull","at":[-0.25,0,0],"by":[-0.34,0.2,0],"reach":0.34}]}
{"op":"mesh.modify","id":"arch_m","source":"word","steps":[
 {"kind":"follow","axis":"x","path":[[-0.6,0,0],[0,0.6,0],[0.6,0,0]]}]}
```

A lid is tagged `cut` or `fill`: `{"kind":"delete","faces":"cut"}` in one copy and the rest in
another give the inside a mesh of its own. `pull` needs points where it pulls: use a fine ball.

### Facets or smooth

![Low-poly hills and trees, and one ball with facets, with some edges and all smooth](docs/images/low_poly.jpg)
*`examples/low_poly.jsonl`: the three balls have the same 60 faces, with `smooth_deg` 0, 40 (not set) and 180*

```json
{"op":"mesh.modify","id":"hills","source":"land","steps":[{"kind":"shade","smooth_deg":0}]}
```

- Faces that meet at less than 40 degrees are shaded as one round surface unless a mesh says
  otherwise. The angle stays when the mesh is subdivided, cut, bevelled, broken or baked.
- `scene.import` and `mesh.import` find the angle from the normals in GLB, FBX, USD and OBJ, so a model that is
  smooth in Blender is smooth here. A mesh has one angle: where a file marks single edges sharp against it, the angle
  that fits most of them is taken.

### Several materials on one object

![A clay bowl with gold inside, a bottle with label and cap, a beach ball, letters with red sides and a pencil](docs/images/faces.jpg)
*`examples/faces.jsonl`: every thing here is one node with one mesh*

```json
{"op":"node.create","id":"bowl","mesh":"bowl_m","material":"clay",
 "materials":{"inside":"gold","cut":"cream"}}
{"op":"mesh.modify","id":"beach_m","source":"ball","steps":[
 {"kind":"tag","faces":{"where":"sin(atan2(p.z, p.x) * 3)"},"name":"slice"}]}
{"op":"node.create","id":"beach","mesh":"beach_m","material":"white","materials":{"slice":"red"}}
```

- `materials` gives faces with these tags another material; the rest keeps `material`. Boxes have
  the tags `top`, `front`, .., letters `front`, `back`, `side` and `hole`, and `shell`, `cut` and
  `extrude` name what they make. `inspect` lists the tags of a mesh.
- A `tag` step in `mesh.modify` names any faces: by where they are, the way they face, or a list.
  It takes whole faces, so for a straight edge across a smooth thing cut there first:
  `{"kind":"cut","keep":"both","at":0.16}` only adds edges.
- `node.update` with `{"materials":{"slice":"blue"}}` changes one of them, with `null` it takes one
  away, or all of them. Tags that are not named keep theirs.
- It stays one object for physics, breaking (the pieces keep their materials), baking, picking and
  the object list of a picture, and there is no seam in the shading where two materials meet.
- GLB has a primitive for each material and comes back as one node, FBX and OBJ have the material
  of every face, USD a `GeomSubset` for each, 3MF and PLY the colours.
- `scene.import` brings an object with several materials in as one node, whichever program wrote the
  file. If its faces have no tags, they get the names of their materials: `{"materials":{"Eyes":"green"}}` then
  changes one of them. Only pieces that move differently (other shapes or bones) stay nodes of their own.

### Shapes and movement by formula

![A lattice ball, a coloured knot, a sea shell, ripples, melting drops and a dish of 300 cubes](docs/images/formulas.jpg)
![The same moving](docs/images/formulas.gif)
*`examples/formulas.jsonl`: every shape here is one line of formula*

What Geometry Nodes, metaballs and wave modifiers do in Blender takes a line of text here, in the
same language as `material.nodes`, with `t` for the seconds that have passed:

```json
{"op":"mesh.formula","id":"lattice","size":[1.2,1.2,1.2],"detail":140,
 "solid":"max(length(p)-0.55, abs(dot(sin(p*15), cos(p.yzx*15)))/15 - 0.016)"}
{"op":"mesh.formula","id":"ripples","to":60,
 "surface":"vec3(u*2-1, 0.05*sin(26*length(vec2(u-0.5,v-0.5)) - 4*pi*t), v*2-1)"}
{"op":"node.pattern","id":"cube","pattern":{"kind":"formula","count":300,"to":60,
 "at":"vec3(0.03*sqrt(i)*cos(i*2.4), 0.1*sin(sqrt(i)-t*pi), 0.03*sqrt(i)*sin(i*2.4))","scale":"1-u*0.5"}}
```

- `solid` is there wherever the formula is below 0. `length(p)-r` is a ball, `box(p, half)`,
  `segment(p, a, b)-r` and `ring(p, R)-r` are other shapes; `min(a,b)` joins, `max(a,b)` keeps what
  they share, `max(a,-b)` cuts b out, and `smin(a,b,0.1)` melts them together. `turn_x`, `turn_y`
  and `turn_z(p, degrees)` turn. `size` and `at` say where to look and `detail` how finely; edges
  come out rounded by about a cell, so for sharp edges use `mesh.boolean`.
- `surface` gives a place for `u` and `v` from 0 to 1, `curve` a tube along `u` with a `radius` that
  may change. Edges that meet are joined, so a ball or a ring is closed and measures right.
- `source` with `move` moves the points of another mesh: a number goes along the normal, a `vec3`
  that way. `color` colours the points.
- With `to` it moves, a shape for every frame. Files carry that, except for a solid that changes:
  there its last shape is in the file.
- The pattern `formula` puts, turns and sizes copies of a node by `i` (which one), `u` (the same from
  0 to 1), `random(i)` and `t`. With `to` every copy gets tracks, which all file formats carry.
- `let` names steps, and a mistake is told with its place, as in `material.nodes`.

### Machines: gears, cranks and motion by formula

![Three gears, a rack and a crank that drives a copper piston in a glass cylinder](docs/images/machines.jpg)
![The machine running](docs/images/machines.gif)
*`examples/machines.jsonl`: one line says how fast the small gear turns; the rest follows from the teeth*

```json
{"op":"mesh.gear","id":"g16","teeth":16,"module":0.012}
{"op":"mesh.gear","id":"g48","teeth":48,"module":0.012,"spokes":6}
{"op":"node.create","id":"pinion","mesh":"g16","translation":[-0.384,0.5,0]}
{"op":"node.create","id":"wheel","mesh":"g48","translation":[0,0.5,0]}
{"op":"gears.turn","id":"pinion","rpm":90,"to":120}
{"op":"motion.formula","id":"piston","see":{"pin":"crank_pin"},"at":"vec3(pin.x + sqrt(0.42^2 - pin.y^2), 0, 0)","to":120}
{"op":"motion.formula","id":"rod","see":{"pin":"crank_pin","piston":"piston"},"at":"pin","toward":"piston","forward":"+x","to":120}
```

- `mesh.gear` makes a `wheel`, a `ring` with teeth inside or a straight `rack`, with teeth of the real
  shape (involutes): they run in each other without cutting in. All that meet need the same `module`,
  and two wheels stand `(teeth + teeth) * module / 2` apart. `spokes`, `bore`, `rim`, winding teeth
  (`helix_deg`), and `play` for printing them in 3D.
- `gears.turn` turns one gear and every gear that runs in it, on and on, each as fast and in the
  direction its teeth ask for; gears that are children of a gear share its axle. It turns the driven
  ones by less than a tooth first so that teeth meet gaps, and a warning says which gears stand too
  close, too far apart or have other teeth. Gears that block each other are an error.
- `motion.formula` is what Blender does with drivers: `at`, `turn`, `toward`, `scale`, `opacity`, shapes
  (`weights`) and anything of a lamp or material (`values`) by a formula. It sees other nodes by a short
  name: `car` is where it is, `car_turn` how many degrees it has turned (past 360 too), `car_gone` how
  many metres it has gone. `t` is the time in seconds, `i` counts when several things are named at once.
- Both are worked out once and kept as keys, so every file format has them. When something they look
  at changes later, send them again.

### Open sea

![A sailing boat, a buoy and another boat far away on a sea with white caps](docs/images/ocean.jpg)
![The same as a clip that starts again without a jump](docs/images/ocean.gif)
*`examples/ocean.jsonl`: one `mesh.ocean`; both boats and the buoy are in its `floats`*

```json
{"op":"mesh.ocean","id":"sea","wind":10,"heading_deg":65,"foam":1.5,"to":180,"repeat":true,"floats":["boat","buoy"]}
```

- `wind` (m/s) makes the waves, as long and high as in nature: 2 is a calm lake, 5 half a metre, 8 1.4 m with the
  first white caps, 12 three metres, 18 a storm. `height` changes only how high they are.
- It goes to the horizon (`reach`, 2000 m) and its net is finest at `at`: put that where the camera looks. It has no
  bottom; rocks stand in it.
- `"shore":["land"]` names the land that comes out of it. Within 250 m of `at` waves then turn towards the beach,
  steepen, break and run up the sand, and the ground shows through where it is shallow.
- `floats` ride on it: they heave, roll and drift, on top of the way they go with `node.move`. Place them as they lie in
  calm water. Those that move on leave a wake, as high as their speed and weight make it (`wake` changes that).
  A boat without a deck shows water inside.
- `foam` makes a second mesh, `ID_foam`: white caps, surf and the water that boats churn. `repeat` makes a clip without a jump.
- Its materials are made too: `ID_mat` for the water, with ripples, and `ID_foam_mat`, a net of bubbles. Nodes of the two
  meshes wear them if they name no material. `quality: "high"`
  mirrors what stands on it.
- In files it is heavy: with `detail` 64, `reach` 200 and without foam a GLB of six seconds has 9 MB instead of hundreds. Render with `"ground":false`.

The waves are a sum of 132, each at the speed of its length (spectrum of Pierson and Moskowitz, Gerstner's motion). Checked:
heights as the wind makes them within 12 %, things float where the water is. A wake adds up what every moment of the boat's
way starts in deep water (Kelvin's wedge of 19.5 degrees; checked: the wedge, and the length of its waves). Surf follows
the depth: its speed, where it breaks and how far it runs up (Hunt's rule) are as on real beaches, its shape is drawn, so
crests do not curl over, spray does not fly and people do not splash in it; `mesh.liquid` is for that.

![A beach with palms, surf and a sailing boat](docs/images/beach.jpg)
![Waves break and run up the sand](docs/images/beach.gif)
*`examples/beach.jsonl`: an island, palms, and `{"op":"mesh.ocean","id":"sea","wind":8,"foam":1,"to":180,"shore":["land_n"],"floats":["boat"]}`*

### Landscapes

![A valley with snow on the mountains, a forest, a house, and a car on a road](docs/images/valley.jpg)
![An island with palms, a wood and a beach, and a sailing boat before it](docs/images/island.jpg)
*`examples/landscape.jsonl`: two `mesh.terrain`, trees by `node.scatter`, the car by `node.move`, the sea by `mesh.ocean`*

![Dunes with ripples in the sand, and the cracked walls of a canyon, seen from the ground](docs/images/ground.jpg)
*Up close: a `mesh.terrain` of kind `dunes` and one of kind `canyon`, each shown by `{"op":"node.create","id":"ground","mesh":"land"}`*

```json
{"op":"mesh.terrain","id":"land","kind":"valley","size":[600,600],"height":150,"level":[{"at":[-24,120],"radius":13}],"roads":[{"path":[[10,290],[14,60],[0,-290]],"width":7,"lines":true}]},
{"op":"node.create","id":"ground","mesh":"land"},
{"op":"node.create","id":"road","mesh":"land_road"},
{"op":"model.create","id":"house","kind":"house","at":[-24,0,120],"on":"ground"},
{"op":"camera.look_at","id":"cam","eye":[-4,1.7,196],"target":[-3,8,60],"on":"ground"},
{"op":"node.scatter","id":"spruce","on":"ground","count":1500,"between_y":[3,80],"groves":90,"max_slope_deg":38,"avoid":["road","house"],"clear":3}
```

- `kind`: `mountains`, `hills`, `valley`, `island`, `dunes`, `canyon`. `size` in metres, `height` from the lowest ground
  to the highest, `seed` for another one, `detail` for cells along the longest side (256; 768 at most).
- The ground rises while rivers cut into it, then rain and slides wear it: `wear` 0 is fresh and sharp, 1 as in nature, 3 old.
- It has its own colours by height and slope: grass, woods, rock, sand, and snow from `snow` metres up, and materials with
  fine detail for close views: tufts, wind ripples in sand, cracked rock, pebbles by the water. A node of it that names no
  material wears them. `"colors":false` leaves both out. They cost about a second and some 3 MB of pictures each in files;
  a material of your own (white, roughness 0.95, keeps the colours) goes on all of it, or by `materials` on faces tagged
  `rock`, `sand`, `snow` and `pebbles`.
- `level` makes places flat for a house, `roads` cuts and fills the ground along a path and makes its surface as a
  second mesh, `ID_road`. The response notes the heights. Cars drive on it with `node.move` and `"on":"road"`.
- `lakes` and `rivers` sink into the ground, with shores of sand and pebbles, and share one mesh for their water, `ID_water`, dark
  where it is deep. A river cuts through what stands in its way, for water never runs uphill; one that ends in a lake
  comes to its level. Roads cross them on a dam. See [Lakes and rivers](#lakes-and-rivers).
- **`on`** stands things on the ground, whatever its height: `model.create`, `character.create`, `animal.create`,
  `node.create`, `node.update`, `node.pattern` (fence posts) and `camera.look_at` take it. The y given is then how far above
  the ground. Parked cars tilt with the slope; a house stands at the lowest place below it, with a warning if the ground
  there is too uneven. It works for tables too: `"on":"table"`. To ask for heights:
  `{"kind":"inspect","heights":{"on":"ground","at":[[0,0],[12,-40]]}}`.
- `"closed":true` puts mountains at the far end (-z) of a valley as well.
- `node.scatter` puts trees between two heights (`between_y`), in woods with clearings (`groves`, metres wide), and off
  roads and houses (`avoid`, `clear`). A camera in `avoid` keeps its view: nothing stands between it and what it looks at.
- An `island` has its beach at y = 0, where `mesh.ocean` lies (name it in its `shore`), and the sea floor beyond.
- `"lines":true` on a road paints white lines on its edges and dashes in the middle; `ID_road` then has its own colours, for a white material if not its own.

It is one surface of heights: no caves and no overhangs, and right before the camera the cells show: give it more `detail`, or grass
([`grass.create`](#meadows)).

#### Lakes and rivers

![A mountain lake that mirrors woods, clouds and a sailing boat](docs/images/lake.jpg)
*`examples/lake.jsonl`: the lake, its river and the road are part of one `mesh.terrain`*

```json
{"op":"mesh.terrain","id":"land","kind":"valley","closed":true,"size":[640,640],"lakes":[{"at":[-20,60],"size":[125,180]}],"rivers":[{"path":[[40,-215],[-14,-130],[16,-70],[-12,20]],"width":10}]},
{"op":"node.create","id":"water","mesh":"land_water"},
{"op":"model.create","id":"boat","kind":"sailboat","at":[6,-0.15,84],"on":"water"}
```

- `quality: "high"` mirrors mountains, trees and clouds; `standard` only the sky. Its material `land_water_mat` is that of a calm lake.
  For a breezy one that glitters: `{"op":"material.nodes","id":"windy","base_color":[1,1,1],"roughness":0.05,"tile":10,"height":"0.02*noise(uv*vec3(9,14,1)) + 0.008*noise(uv*vec3(26,34,1) + 3)"}`.
  The water runs down the river 15 m in ten seconds with
  `{"op":"value.animate","id":"land_water_mat","keys":{"texture_offset":[[0,[0,0]],[300,[0,1.5]]]}}`; ripples on the lake drift with it.
- `level` of a lake sets its height, else it takes that of the low ground round it; the note says it. `on: "water"` puts boats
  on it, `avoid: ["water"]` keeps trees out.
- Rivers are at least two cells wide (`detail` makes cells smaller). There are no waterfalls, no waves on the shore, and one
  cannot see to the bottom: the water is opaque and only coloured as if it were clear at its edge.

#### Meadows

![A meadow with flowers before a red barn, a cow and a path](docs/images/meadow.jpg)
*`examples/meadow.jsonl`: the meadow is one `grass.create`*

```json
{"op":"grass.create","id":"grass","on":"ground","view":"cam","height":0.25,"flowers":25,"avoid":["barn"],"wind":[3,0,1],"to":60}
```

- It makes node, mesh and material at once. Grass stands only where the camera `view` sees it (the only camera, if there is but
  one), along its whole way if it moves: thick before it, ever fewer and wider blades away from it, so that 80,000 (`count`)
  fill `radius` 50 m. Make the camera first, and the grass again if the camera changes. `at` instead of `view` spreads
  it evenly about a place, for more than one camera.
- It takes the colour of the ground and grows only where that is green: not on sand, rock, snow or steep ground, nor on
  the road and water of a `mesh.terrain`. `color` gives it another, and lets it grow on any ground.
- `flowers` a square metre in patches, in `flower_colors`. `avoid` keeps it out of houses. `wind` with `to` sways it.
- Nobody treads it down, and nothing pushes it aside.

**Many trees.** What a camera does not see is not drawn, and of trees so far away that a leaf is smaller than a pixel only
a part of the leaves is drawn, each larger, so that they cover as much. Checked: pictures of the valley above before and after
look alike; two frames of 480 x 300 with 1590 trees (pines then, not spruces) took 37 s before and 11 s after (one after the
other on four processor cores that were busy with other work too). Bounced light goes through a wood of any size: above
1.5 million triangles it meets fewer, larger leaves.

### Things that float

![Ice cubes drop into tea and come up again](docs/images/floating.gif)
*`examples/floating.jsonl`: tea and ice are one `mesh.liquid`*

```json
{"op":"mesh.liquid","id":"tea","fill":[{"in":"cup","level":0.62}],"to":60,
 "floats":[{"node":"ice*","density":917},{"node":"spoon","density":7800}]}
```

- `floats` takes nodes as `physics.simulate` does: with `density` or `mass`, `velocity`, `spin_deg`,
  `release` and the rest. They fall in, splash, bob, drift, turn and hit each other, the vessel
  and the floor. Below 1000 kg/m³ they float; the default is 500. They need closed meshes.
- They get keyframes; `"result":"settle"` only puts them where they come to rest.
- Water and floating things are worked out together, so that very light ones stay calm too.
  Checked in `crates/physics`: blocks of 300, 600 and 900 kg/m³ float within half a grid cell of
  the depth Archimedes gives; heavy ones sink and no water is lost; what lies on the ground rises.
- Give what floats some 6 grid cells across or more: a warning says when it has fewer than 4. In
  a tight glass the liquid rises less than it should: by 8 mm instead of 11 with three ice cubes.
- Soft things and cloth do not float yet.

### Soft bodies

![A jelly, a rubber ball and a steel ball on a cushion](docs/images/soft.gif)
*`examples/soft.jsonl`: all four fall in one `physics.simulate`*

```json
{"op":"physics.simulate","nodes":[{"node":"jelly","soft":"jelly"},{"node":"seat","soft":"cushion"},
 {"node":"ball","soft":"rubber","velocity":[1.1,0,0]},{"node":"shot","density":4000}],"to":75}
```

- `soft` is what it is made of: `jelly` wobbles, `rubber` bounces, `cushion` gives way and comes
  back slowly, `clay` keeps its dents. `firmness` 2 is twice as firm. The same name wobbles as
  much on a small thing as on a large one.
- Soft and hard things push each other. `pin_side` holds a side to the node while the rest
  wobbles, and follows its keyframes: a tail on a body, a jelly on a tray that is carried.
- The node gets a mesh `<node>_soft` that changes shape and keeps its place; long faces are split
  so that even a plain box bends. GLB files get it as morph targets.
- `detail` (4 to 24, default 10) is the number of cells along the longest side. Three seconds of
  one jelly take about 3 s here.
- Needs a closed mesh. It does not touch itself, cloth or liquid.

Not there yet: cloth that pushes other things.
A falling node cannot be driven by a constraint.

#### Footprints, paw prints and tyre tracks

![Footprints of a man and a dog in snow, and the trail of a lizard over a dune](docs/images/tracks.jpg)
*[`examples/tracks.jsonl`](examples/tracks.jsonl): `character.move`, then one `ground.tracks`*

`ground.tracks` makes ground that remembers what went over it. Have everything move first, then:

```json
{"op": "ground.tracks", "id": "snow", "on": "ground", "by": ["tom", "dog"], "kind": "snow"}
```

- `kind`: `snow`, `sand` and `mud` lie `depth` thick (0.07, 0.035, 0.05 m) on the node `on`, a
  plane, a floor or a `mesh.terrain`. Feet, paws, wheels, bellies, tails, balls and fallen things
  press it down to the firm ground, what they push away comes up beside (`rim`), and sand slides
  back where it is too steep. In deep snow (0.2) feet plough furrows.
- `wet` and `paint` leave prints on a dry floor: a node of its own, `id`.
- The tracks appear as they are made, so they are right in every frame of a film. `from` and `to`
  are found by themselves.
- Ground without a material gets the grain of its kind; `color` changes its colour.
- `fine` is the size of the triangles where something goes (0.015 m; paws on a floor 0.005).
  Elsewhere the ground stays as coarse as it is.
- Files have the tracks too. GLB, FBX and web pages keep only what changes from moment to moment:
  3 m of a lizard's trail over a large dune is 21 MB. USD has to keep the whole ground each time
  and gets large: 238 MB there (said in a warning).

Not done: prints of wheels have no tread pattern, prints do not dry or melt, and who walks
there later (made after the tracks) walks on top of the snow.

#### Flocks of birds, schools of fish, butterflies

![Gulls follow a sailing boat, geese fly over in a V; a school of fish opens before a hunter; butterflies over a meadow](docs/images/flock.jpg)
*[`examples/flock.jsonl`](examples/flock.jsonl)*

`flock.create` makes them and lets them go, as Blender's boids do: each keeps its distance from
the next, goes the way the others go, stays with them, and turns away before it meets something.

```json
{"op": "flock.create", "id": "gulls", "kind": "gull", "count": 26, "follow": "boat", "to": 150}
```

- `kind`: `bird`, `pigeon`, `crow`, `gull`, `goose`, `bat`, `butterfly`, `fish`, as large and as
  fast as in life, or `size`, `speed`, `colors`, `gap`. They beat their wings or tail, glide and lean into turns.
- Or `node`: a thing of your own that faces +Z (a drone, a paper plane), copied with its parts.
- Where: along `path`, with the node `follow`, or about `at`, in a box `within` (a tank).
- `flee` names what they keep away from, also while it moves: a shark, a hawk.
- They go round everything that is there when they start (`avoid` names less, `[]` nothing).
- `order`: `loose`, `v` (geese by themselves) or `line`.
- They are nodes `gulls_1`, `gulls_2` ... with keys, so cameras can follow one and every kind of
  file has them.

Not done: things that move are only avoided if `flee` names them.

**Coming down.** With `rest` they sit for a while, on a square, a roof, wires:

![Pigeons peck on a square and burst up as a dog runs in; birds come down to three wires and sit in rows](docs/images/landing.jpg)
*[`examples/landing.jsonl`](examples/landing.jsonl)*

```json
{"op": "flock.create", "id": "pigeons", "kind": "pigeon", "count": 50, "at": [0, 8, -8],
 "rest": {"on": ["ground", "bench"], "at": [0, 0, 0]}, "flee": ["dog"], "to": 150}
```

- `on`: what they sit on, by default the ground at y = 0. They look for free places that face up,
  with room above and between them, and sit across wires and ridges. `at` and `spread` say where.
- `from`: the frame they begin to come down; left out, they sit there from the start. The answer
  says by which frame all sit.
- `until`: the frame they fly up. Sooner if something they `flee` comes nearer than `shy` metres
  (six times their size): one goes, and the others follow like a wave.
- They brake with the wings, put the legs out, fold the wings, look about, and peck on flat ground.
- Birds and butterflies can, and things of your own (these stand as they are). Bats and fish not.

Not done: they do not walk about or sit on what moves, and where they sit is taken as it is when
the flock starts.

#### Going limp: people, animals and creatures that fall

![A man walks to the top of a flight of stairs, goes limp and tumbles down to the ground](docs/images/limp.gif)
*[`examples/limp.jsonl`](examples/limp.jsonl): `character.move`, then one `physics.simulate`*

Name a character, an animal, a creature or anything else with a skeleton in `nodes`, and it falls
as a rag doll:

```json
{"op":"physics.simulate","nodes":[{"node":"tom","release":44}],"to":170}
```

- Up to `release` it moves as before, then it goes on from that pose at that speed. `velocity`
  and `spin_deg` add a push, `mass` is that of the whole body.
- Knees, elbows, necks and tails bend only as far as they do in life. Fingers, toes, ears and
  other small parts go with the bone they hang on.
- `firmness` from 0 (limp, the default) to 1 (a stuffed toy) holds the pose it was let go in.
- It lands on stairs, furniture and land, is hit by whatever else falls, and takes along what it
  wears or carries. `joints` name its joints: `{"kind":"ball","a":"tom_hand_l","at":[0,2.4,0]}`
  hangs it up by a hand.
- The result is keyframes on its joints, so files carry it as any animation.
  `"result":"settle"` stores one pose for a still picture: a dragon asleep, a doll thrown on a bed.
- Hands do not reach out to break the fall, it does not get up again, and it does not float.

![A woman with a red cape runs through a wall of boxes](docs/images/hero.gif)
*`examples/hero.jsonl`: `character.move`, then `physics.simulate` for the boxes and `mesh.drape` for the cape*

People and everything else with a skeleton push what falls, joint by joint, wherever their
keyframes take them. They are not pushed back.

### Things that break

![An iron ball knocks a hole in a wall, a vase shatters, a stone flies through a window](docs/images/breaking.gif)
*`examples/breaking.jsonl`*

```json
{"op":"node.break","id":"wall","pieces":110,"around":[-1.75,0.85,-0.5],"inside":"brick"},
{"op":"physics.simulate","nodes":[{"node":"wall","strength":12,"anchored":true},
 {"node":"ball","density":5000,"velocity":[0,1.4,-11]}],"to":75}
```

- `node.break` cuts a solid into pieces that fit together, nodes `wall_1`, `wall_2`, .. below it.
  `around` makes them smaller near the blow, `grain:"y"` makes splinters, `inside` is the material
  of the broken faces, `seed` breaks it another way.
- `strength` holds them together until something hits them hard enough: 0.3 glass, 1 pottery,
  5 mortar, 20 concrete. A small blow makes a hole, a large one brings it all down. It also
  works for `"brick*"`. `anchored` sticks it to the floor and to still things it touches, as a
  pane in its frame.
- A blow brings energy, half of which may open cracks, from the blow outwards; a square metre
  takes 300 J at strength 1. Breaking never adds energy, which is tested.
- `bursts:[{"at":[0,0.1,0],"frame":10,"speed":9,"radius":2}]` are explosions.
- Until it breaks the uncut mesh is shown (`whole_wall`), so glass has no cracks and smooth
  things no seams. All of it is keyframes, also in GLB files.
- Pieces do not break again into smaller ones, and a wall does not give way under its own
  weight. Pieces collide as if wrapped tightly. There is no dust; add `mesh.particles`.

### Smoke, fire, clouds and fog

![A campfire at night](docs/images/fire.gif)
![Light falls through windows into a hazy hall; a cloud](docs/images/fog_cloud.jpg)
*`examples/fire.jsonl`: a campfire, a hall full of haze, a cloud*

```json
{"op":"volume.smoke","id":"fire","sources":[{"at":[0,0.16,0],"radius":0.22,"fire":1}],"to":60},
{"op":"volume.create","id":"haze","at":[0,2,0],"size":[7.6,3.6,5.6],"density":"0.12"}
```

- `volume.smoke` simulates hot air: it rises, swirls, burns, bends in the `wind` and goes round
  the visible meshes. A source is a ball, a box or a node (which then burns all over); `velocity`
  makes jets, `frames` puffs and explosions. `lead_in` seconds run before frame 0.
- `volume.create` fills a box by a formula, with `p` in metres and `u` from -1 to 1 across it.
- Both show without a node. They shade themselves and the scene, scenery casts shafts of shadow
  through them, and each fire is a flickering lamp with shadows.
- Flames and their light come out equally bright at any exposure; `fire` sets how strong they are.
- A scene without lights keeps its default light even with a fire in it: for a night, add a dim
  one and set `exposure_ev100` to about 7.
- With `quality: "high"` smoke and flames show in mirrors, on water and through glass.
- Not there yet: smoke in things too rough to mirror, and a volume format to export (glTF has none; the export says so).

### Particles: sparks, rain, snow, confetti

![Sparks fly from a grinding wheel](docs/images/sparks.gif)
![A cabin in falling snow](docs/images/snow.jpg)
*`examples/particles.jsonl`*

```json
{"op":"mesh.particles","id":"flakes","kind":"snow","source":{"at":[0,4,0],"size":[9,0.2,9]},"wind":[0.35,0,0],"to":45},
{"op":"node.create","id":"falling","mesh":"flakes","material":"white"}
```

- `kind` is `sparks`, `embers`, `rain`, `snow`, `dust` or `confetti`, and sets everything else:
  speed, weight, drag, size, colour, what happens on a hit. Any of it can be changed.
- They start at a point, in a ball or a box, or all over a node, which may move. `rate` is per
  second, `burst` all at once.
- They bounce off, stop at or stick to the visible meshes, also those with keyframes.
- The result is a mesh with another shape at every frame. Give sparks a material that is black
  with `emissive`; each particle's own colour multiplies it. `mesh` makes them copies of a mesh.
- At most 50,000 alive at once. Not there yet: particles that push each other or other things,
  trails that curve.
- `"splash":4` throws up that many droplets where each raindrop lands (`examples/wave.jsonl`).

## Camera blur and camera moves

![A camera follows a man between columns](docs/images/follow.gif)
*`examples/follow.jsonl`: one `character.move`, one `camera.move` with `follow`*

![The same cups, with the focus on the middle one and on the front one](docs/images/focus.jpg)
![A fan turns and a ball flies by](docs/images/motion_blur.jpg)
*`examples/camera.jsonl`*

```json
{"kind":"render","camera":"cam","focus":{"node":"cup","f_stop":1.8}},
{"kind":"render","camera":"cam","frames":[15],"motion_blur":0.5}
```

- `focus` blurs what is nearer or farther than a node, a point (`at`) or a `distance`. A smaller
  `f_stop` blurs more, as on a camera with a 24 mm high sensor: small things close by need
  1.4 to 4, a house needs less than 1.
- What is bright and out of focus takes the shape of the lens: `"blades": 6` in `focus` makes hexagons
  (3 to 12, `turn_deg` turns them), `"squeeze": 2` the upright ovals of cinema lenses.
- `glare` adds what bright lamps and the sun do in a lens: `"star"`, `"flare"` (a chain of ghosts across the picture) or
  `"anamorphic"` (a long blue streak), or `{"style":"star","rays":8,"length":0.4,"strength":1.5,"turn_deg":15}`.
- `motion_blur` is how much of a frame the shutter is open: 0.5 is what films use.
- `camera.move` gives a camera keys (`frame`, `eye`, `target`, `vertical_fov_deg`) which it passes
  smoothly, or an `orbit` round its target: `{"orbit":{"to":90}}` is a turntable. It goes into GLB
  files, and `constraint.look_at` can still aim it.
- `"follow":"ida"` takes the camera along with a node or a person as long as anything moves, `{"node":"ida","to":200}` up to a frame: point it
  with `camera.look_at` at where they are at frame `from` (default 0), and it keeps that view.
  `turn` stays behind their back as they turn; `smooth` (default 0.5 s) evens out steps and jolts,
  without lagging behind. Send it after the motion. It does not avoid walls.
- Both work on the finished picture and its depths, and never change the `object_id`
  and `depth` passes. A 1920 x 1080 picture took 7.5 s with `focus` and 5.6 s without (one run each). Hidden things that a real lens would see round an edge are
  guessed from their surroundings, glass is blurred as its front surface, and mirrors as the mirror.
- Liquids and smoke have no motion blur; bent paths within one frame count as straight.

## Layers: posters, photos, green screens

![A magazine cover whose title stands behind a red car; the same car as the only thing in colour in a grey picture; a waving woman cut out of a green screen before a blurred view, with her name on a red bar](docs/images/compose.jpg)
*`examples/compose.jsonl`: three `compose` outputs. Left, nine layers: the car hides part of its own title. Bottom right:
the woman was rendered before a green wall, which `key` takes out.*

![A street with a van, a car and a bus seen inside the letters ROADS; below, a tilted name plate](docs/images/letters.jpg)
*The same example: a view with a `mask` of letters, and a name plate made of `layers`*

`compose` lays layers over one another: what Blender's compositor and a picture editor do after the render.

```json
{"kind":"compose","path":"cover","size":[720,960],"layers":[
  {"camera":"low","look":{"preset":"sky","quality":"high"}},
  {"text":"VOLT","letters":0.2,"at":[0.5,0.3],"wide":0.94},
  {"camera":"low","look":{"preset":"sky","quality":"high"},"only":["car"]},
  {"gradient":{"colors":[[0,0,0,0],[0,0,0,0.85]]},"high":0.4,"at":[0.5,0.8]},
  {"camera":"close","wide":0.27,"high":0.2,"at":[0.82,0.85],"corners":0.5,"outline":{"width":0.006},"shadow":true}]}
```

- A layer shows one thing: the scene through a `camera`, a `picture` file (PNG, JPEG, TGA, BMP, SVG; GIFs move), a
  `texture` of the scene, `text`, a `gradient` or a plain `color`. The first is at the back.
- Places and sizes are shares of the picture: `at` (its middle), `wide`, `high`; also `scale`, `turn`, `crop`, `mirror`,
  `corners`. A view is rendered in just the size it is seen at, and only once if several layers use it.
- `only` cuts nodes out of a view, `without` leaves them out, both with soft edges. The same view again with
  `"only":["car"]` over words puts the words behind the car; over the view with `"grade":{"saturation":0}` it is
  the one thing in colour.
- Things in a photo: the photo, and over it a view with `"transparent":true` and `"ground":true` in its `look`:
  the thing with its shadow on the photo's floor. `camera.track` finds the camera (next section); choose the sun to
  match the shadows in the photo.
  Where its shadow falls on one that is already in the photo, that place gets darker than it would really be.
  `ground_shadow: {"strength":0.7,"color":[0.05,0.07,0.15]}` fits its shadows to those of the photo.
- `key` takes a colour out: green and blue screens, also unevenly lit ones, with their light on the edges; or white
  paper behind a product (only what hangs together with the rim, so white parts of the thing stay). `true` finds the
  colour by itself.
- `blend`: `multiply`, `screen`, `overlay`, `soft_light`, `hard_light`, `darken`, `lighten`, `add`, `difference`, `color`.
  `mask`: a picture, a gradient, an oval, or only `soft` edges. `blur`, `outline` (stickers), `shadow` (or a glow),
  `grade` per layer and for the whole.
- `layers` in a layer make a group: a picture of its own, `wide` and `high` its size, in which shares count from its own
  edges and which cuts off what reaches over them. It moves, turns, fades and throws its shadow as one: name plates, cards.
  As a `mask`, `{"layers":[{"text":"SEA","letters":0.8}]}` shows a view or a clip inside of letters.
- `text` breaks where it is too wide, or gets smaller with `one_line`; a warning says so. `baseline: true` puts the line on
  which letters stand at `at`, so that words beside each other line up; `line_spacing` moves lines apart.
- Layers move: `"keys":[{"frame":0,"at":[-0.3,0.8]},{"frame":14,"at":[0.3,0.8]}]` with `ease`, also per key; `from`, `to` and `fade` say
  when they are seen. With `gif`, `apng` or `video` that is a moving picture.
- The shots of a `film` take the same `layers`, under their titles: logos, a second view in the corner, a host in front
  of a green screen. There frames count from the start of the shot. For layers with sound make a film whose shot is
  `{"color":[0,0,0],"seconds":4,"layers":[...]}`.
- What no layer covers is see-through in a PNG. `only` does not know blur: with `focus` or `motion_blur` its edges stay
  sharp.

## Things in real films and photos

![A dog and golden letters stand on the paving of a filmed yard; a small picture shows the yard as it was filmed; below, a blue car parked in a photo of the yard](docs/images/track.jpg)
*`examples/track.jsonl`: a walking dog and letters that stay in their place while the camera goes past; small, the film as
it came. Below, a car in a single photo. (The yard was filmed in this engine too.)*

`camera.track` finds how the camera of a film moved, and its lens, from the pictures alone: what Blender's Movie Clip
Editor does, in one step. What stands in the scene then stays in its place in the film.

```json
{"op":"texture.create","id":"clip","path":"clip.mp4"},
{"op":"camera.track","id":"shot","texture":"clip","height":1.6,"marks":{"spot":[0.4,0.8]}},
{"op":"model.create","id":"car","kind":"car","parent":"spot"}
```

```json
{"kind":"compose","path":"out","size":[1280,720],"video":{"from":0,"to":89},"layers":[
  {"picture":"clip.mp4"},
  {"camera":"shot","transparent":true,"look":{"ground":true,"preset":"sky"}}]}
```

- Tracking looks at pictures of up to 1024 pixels, which is plenty; the `picture` layer shows the film in full size. A film
  as single pictures works too: `"frames":["clip/*.jpg"],"fps":30`.

- The floor is found by itself and becomes y = 0. Pictures do not say how large things are, so `height` (of the camera
  at first, default 1.5 m) does, or a `length` that is known.
- `rect`, four corners of something right-angled on the floor whose size is known (a tile, a carpet, a sheet of paper, a
  parking space), gives size, place and directions exactly: its middle is the origin, +X goes to its right, +Z towards
  you. `upright: true`: a door or a poster.
- One photo works too, with `rect`, or with `horizon` or `upright` lines and `vertical_fov_deg`. Without a hint it is
  taken as held level, with a warning.
- `marks` are places in the picture, as shares from its top left corner: each becomes an empty node there, on the floor
  or on what is seen (a wall, a table top). Put things on them with `parent`. With `"marks_on":"floor"` all are on the
  floor, whatever was found near them.
- `sun: {"foot":[0.31,0.7],"top":[0.31,0.4],"tip":[0.5,0.74]}`, a pole or a person and where the shadow of its upper end
  is, makes the light `sun` that throws shadows the same way.
- Without `rect` the origin is on the floor under what the camera looks at, so the camera itself starts a few metres off
  at +Z; `inspect` with `"nodes":["shot"]` and a `frame` says where it is.
- A camera on a tripod that only turns is recognised.
- The answer says the lens, how far the camera went, how many points were followed and by how many pixels they are off
  (0.1 is good, over 1.5 comes with a warning).
- In the tests, on films rendered here with known cameras (400 pixels wide), the lens must be found to 1.5 %, marked places
  to 2 cm on the floor and 6 cm on a wall, and the tilt of a tripod to 0.6 degrees; mostly it is far closer. Real films have blur, noise,
  lens distortion and moving people, and were not available to test with. Lens distortion is not corrected. One shot at
  a time, up to 600 pictures; most of what is seen must stand still.
- Things stand in front of all that is in the film. For something in front of them, such as a lamp post, put a plain box
  where it is and name it in `without`: it is not seen, but hides what is behind it and throws its shadow on new things
  (not on the floor, where the film has it already). Or cut it out with `mask` or `key`.
- Outdoors, bounced light costs more than it shows: `"look":{"bounce":false}` made three pictures of one clip in 25 s
  instead of 54 s.

## Videos of your own

![A running dog with a name plate; the clip in a frame over its own blurred grey copy; the clip plays on a television in a room](docs/images/videos.jpg)
*`examples/videos.jsonl`: a clip is cut, titled, framed and shown on a television, with its sound*

A video (.mp4, .mov, .webm, .mkv, .avi) goes wherever a picture or a sound goes:

| Where | How |
|---|---|
| on a screen, a wall, a sign | `texture.create` with `path`; `start` and `seconds` take a part, `fps` fewer pictures, `from` the scene's frame at which it begins, `once` stops it at its end |
| in a picture or film, under words, in a corner | a layer with `"picture":"clip.mp4"`, `"start":4.5` seconds into it; it begins when the layer is first seen. All that layers can do works: `key` for green screens, `crop`, `corners`, `grade`, `keys` |
| its sound in a `film` | `"sound":[{"file":"clip.mp4","skip":4.5}]` |
| to put things into it | `camera.track` (section above) |

To cut a video, make a film whose shots are a `color` with the clip as only layer, each with its `start` and `seconds`.

- The program [`ffmpeg`](https://ffmpeg.org) reads the files and has to be installed (`apt-get install ffmpeg`,
  `brew install ffmpeg`, `winget install ffmpeg`); it runs as a process of its own. Without it everything else works.
- Videos with more than 30 pictures a second are read with 30. A texture holds at most 600 pictures and 160 million
  pixels (20 s at 688 x 387, 9 s at 1024 x 576, which is the usual size); a layer 1800 pictures in the size it is seen at.
- Videos that phones film in HDR come out paler than on the phone: their brightness is not converted.

## Films: several shots with sound

![A title, a run, a slow-motion jump, feet on stairs, a cheer and an end card](docs/images/film.gif)
*`examples/film.jsonl`: six shots, 13 seconds, with music, birds and a step for every footfall (a
GIF is silent; the film is not).*

One `film` output joins shots into one `.mp4` (AV1 pictures, Opus sound):

```json
{"kind":"film","path":"walk","shots":[
  {"camera":"far","from":60,"seconds":2.4,"fade_in":0.8,"titles":[{"text":"A SMALL WALK","place":"top"}]},
  {"camera":"side","from":60,"to":104,"dissolve":0.5},
  {"camera":"front","from":105,"to":172,"seconds":3.4,"look":{"motion_blur":0.5}},
  {"color":[0,0,0],"seconds":2,"titles":[{"text":"The end"}]}],
 "sound":[
  {"tune":"C3+G3+E4:4 A2+E3+C4:4","instrument":"pad","loop":true,"volume":0.5,"fade_out":2},
  {"make":"birds","volume":0.4},
  {"make":"step","hits":["foot_*"]},
  {"make":"whoosh","frame":141},
  {"file":"voice.mp3","shot":3,"at":0.5}]}
```

- A shot shows frames `from` to `to` through its camera. `seconds` stretches it: longer than the
  frames take is slow motion (new pictures between the frames, not repeated ones), shorter is time
  lapse. Without `to` it is a still, with `color` a plain card. Shots may show the same frames
  again from another side.
- `dissolve` melts the shot before into this one, `fade_in` and `fade_out` go from and to black.
- `look` takes what `render.settings` takes (quality, preset, tonemap, focus...), for the film or
  one shot. Exposure is chosen once per shot, so it does not flicker.
- Titles have a soft shadow, break long lines by themselves and stay inside the picture. The
  built-in fonts have Latin, Greek, Cyrillic, Arabic, Hebrew and the main Indian scripts, but not
  e.g. Chinese. `at:[0.7,0.2]` puts one anywhere (shares of the width and height), with `align`.
- `"draft":true` makes a quick version to judge cuts and titles by: half the size, every third picture, `standard`. While a
  film is being made, a line about how far it is goes to stderr every five seconds.
- A sound is one of `make`, `tune` and `file` (.wav, .mp3, .ogg or a video under the asset root).
  - `make`, once: step, thud, knock, clang, glass, crash, pop, click, beep, bell, whoosh, splash,
    boom; going on: wind, rain, fire, water, engine, night, birds. They are worked out from
    filtered noise and dying tones: clear enough to tell what happens, but a recording sounds
    better. There are no voices.
  - `tune` is music as notes, for piano, guitar, strings, pad, flute, organ, bass and bells, and
    `kick snare hat tom clap`. Layers are several sounds.
- When: `at` seconds, the scene's `frame`, or `hits`: every time one of these nodes lands or hits
  something, found from how it moves, so it works for keyframes, characters and physics alike.
  Harder hits are louder. The answer lists the seconds. A thing that is only pushed while it
  stands still is not found: give it a `frame`. Hits are looked for in at most 36000 frames.
- `node` makes a sound come from a thing in the scene: from its side, and quieter with distance.
- The answer has the start, length and loudness of every shot, and a sheet of pictures
  (`walk_shots.png`), because agents cannot watch a video. `wav: true` gives the sound alone.
- At most 5 minutes. Drawing takes the time: the example's 403 pictures of 480 x 270 take 50 s on
  this machine without a graphics card.

## Sky

![The same hills with a low sun and at noon](docs/images/sky.jpg)
*`examples/sky.jsonl`: between the two pictures only `light.sun` changes*

```json
{"op":"light.sun","id":"sun","elevation_deg":8,"azimuth_deg":200}
{"kind":"render","camera":"cam","preset":"sky"}
```

- `preset: "sky"` puts a clear sky around the scene: seen behind everything, in reflections and
  through glass, and as the light that fills the shadows. With `bounce` it only reaches what it
  can see, so a room is lit through its window.
- The sky belongs to the strongest directional light: blue by day, orange when it is low, and as
  bright as that light is. Without one it brings the sun of a clear day along.
- `light.sun` gives the light its strength (about 100000 lux high up, a quarter of that 5
  degrees above the horizon) and colour. `azimuth_deg` 0 is +Z, behind a camera that looks along -Z; 180 is in front of it.
- It is computed from how air, haze and ozone scatter sunlight, more than once, not from a
  picture. The light of sun and sky at 60, 30 and 10 degrees is in the range typical for
  clear days (tests in `crates/scene/src/sky.rs`).
- Below the horizon there is grey land with the colour of the `ground: true` floor, which goes over into it.
  `"ground_color": [0.1, 0.16, 0.05]` colours both: grass, sea, or a pale blue for things that float in the sky.
- `"hdri":{"path":"place.hdr"}` puts a real place around the scene instead, see below.
- Clouds are `volume.create` (see [Smoke, fire, clouds and fog](#smoke-fire-clouds-and-fog)). GLB has no sky; sun
  and moon are exported as directional lights.

### Clouds and haze

```json
{"kind":"render","camera":"cam","preset":"sky","clouds":0.35,"haze":2200}
```

(The two pictures under [Landscapes](#landscapes) have both.)

- `clouds`: the share of the sky they cover. `0.2` a few white heaps, `0.5` half the sky, `1` closed and grey: then the
  sun is hidden and there are hardly any shadows. As an object: `kind` (`heaps`, or `wisps`: thin streaks high up),
  `cover`, `height` in metres, `seed` for another sky, `wind` (`[10, 0]`: metres a second along x and z) to let them drift
  in clips, and `shadows: true` to have the heaps shade the land. They are seen behind everything, in mirrors, water
  and glass, and they light the scene.
- `haze`: how far one sees, in metres. Far things pale into the colour of the horizon, which gives landscapes and
  streets their depth: `10000` a summer's day, `2000` mist, `300` fog. As an object: `visibility`, `top` for ground fog
  (metres of height at which it has thinned to a third, so that hills stand out of it) and `color` for dust, smoke or
  murky water. It works with every preset and with photos.

Shadows of real clouds are a kilometre wide and more. These are made to fit the land instead, and lie so that its middle
has sun at the start; no shadow belongs to one cloud in the sky. The clouds do not come nearer when the camera flies.
Haze has no beams of light in it (for those, `volume.create`). A sky with clouds takes a few seconds to work out, once
for all pictures that show it, but with `wind` for every picture.

### Night

![A house by full moon, and a crescent at dusk](docs/images/night.jpg)
*`examples/night.jsonl`: the same house by full moon, and at dusk with a crescent*

```json
{"op":"light.moon","id":"moon","elevation_deg":26,"azimuth_deg":205,"size":6}
{"kind":"render","camera":"cam","preset":"sky"}
```

- `light.moon` alone makes it night: moonlight with shadows, a deep blue sky, stars, the Milky Way
  and the moon's disc with its dark plains and a glow around it.
- `lit` is its phase: 1 full, 0.5 half, 0.1 a crescent, negative with the lit side to the left. It
  does not have to agree with where the sun is.
- `size` is its width beside the real one, which looks small in pictures; the default is 2.
  `lux` is its light: 1, four times that of a real full moon. The eye takes it for blue.
- With `light.sun` below the horizon as well it is dusk: the first stars show at -4 degrees, all
  of them at -13. By day the moon is a pale disc.
- Dim skies stay dim: a picture at dusk or by night comes out up to two stops darker than one by
  day, so that lit windows and lamps stand out. `exposure_ev100` sets it yourself.
- `value.animate` moves the moon with `elevation_deg` and `azimuth_deg`, as it does the sun.
- Stars are made up, not a map of the real ones. Stars and the disc are seen behind everything and,
  with `quality: "high"`, in mirrors, on water and through glass.

![A full moon and a fire on a raft, both mirrored in a lake](docs/images/moonlake.jpg)
*The same file: moonlight and flames on a lake*

### Photos of real places (HDRI)

![A mirror ball, a vase and a copper ball by the sea and in a street](docs/images/photo.jpg)
*`examples/photo.jsonl`: the same scene, with the photo turned by 180 degrees*

```json
{"kind":"render","camera":"cam","ground":true,"hdri":{"path":"assets/venice_sunset_1k.hdr","turn_deg":180}}
```

- A panorama (`.hdr` or `.exr`, twice as wide as high) under the asset root lights the scene, is
  seen behind it, in reflections and through glass. Poly Haven has hundreds, free (CC0).
- A sun in the photo is taken out of it and becomes a directional light, so that shadows are
  sharp and fall the right way. `"sun":false` leaves it in.
- With `ground: true` the floor takes on the colours of the photo and catches shadows.
- `lux` is the light on level ground; it only matters next to lamps, as exposure follows it.
- `"hdri":{"color":[0.1,0.12,0.16]}` instead of a photo: the same light from everywhere, as the plain world
  colour in Blender.
- The photo belongs to the picture, not to the scene: GLB files do not carry it.

## Constraints

A constraint is a persistent, one-way rule: a follower node takes part of its position from
a target node, every time the scene is evaluated. Moving, scaling or animating the target
carries the follower along, through undo and redo, and into renders and exports. There is
no iterative solver: each node is solved once, after its parent and its targets, so the
result is exact (to 1e-6 m), deterministic and costs one pass over the scene. Scenes
without constraints evaluate and hash exactly as before.

```json
{"op":"constraint.rest","id":"lamp_on_table","node":"lamp","target":"table","offset":[-0.25,-0.2]}
```

![rest constraints before and after the table moves and grows](docs/images/constraints_rest.png)

*`examples/constraints_dining.jsonl`: the lamp follows the table at its offset; the book
uses `slide` and keeps its own X and Z. Right: the table moved, widened and thickened in one
`node.update`, and both still sit on the top.*

- `constraint.rest`: the follower's bounding-box bottom sits `gap` (default 0) above the
  target's top. By default the follower's centre also follows the target's centre at
  `offset` `[x, z]` (it drives X, Y and Z). With `"slide": true` only the height is driven,
  so `node.update` can move the follower across the top. Either way the centre must stay over
  the target's top, or the edit fails with `CONSTRAINT_UNREACHABLE`.
- `bounds`: `"self"` measures the node's own mesh, `"subtree"` the node and its
  descendants, `"auto"` (default) the own mesh if there is one, else the subtree, so an
  imported model whose root has no mesh still rests on its real bottom.
- Sending `constraint.rest` with an existing ID replaces the whole definition;
  `constraint.delete` removes it and the node returns to its own translation. Constraint IDs
  share the namespace of every other ID.
- The authored translation is never overwritten. Editing a driven axis changes a stored
  base value and the response warns `CONSTRAINT_MASKED: lamp.xyz is driven by 'lamp_on_table'`.
  `inspect` lists each constraint as a re-sendable `op` with `writes`, `satisfied`,
  `error_m` and the measured `gap_m`, and gives driven nodes `base_translation` and the solved
  `local_translation`.
- Errors point at the field that caused them, wherever it is in the request:
  `CONSTRAINT_UNREACHABLE` (`/ops/0/offset/0`), `CONSTRAINT_BOUNDS` (no mesh to measure,
  e.g. `/ops/0/mesh` after clearing one with `bounds: "self"`; the default `auto` falls back to the
  node's subtree), `CONSTRAINT_CONFLICT` (two drivers of one axis,
  with both IDs and the `axes`), `CONSTRAINT_CYCLE` (with the `cycle` walk, such as
  `["a","b","a"]`, including loops closed by reparenting), `CONSTRAINT_SINGULAR`,
  `CONSTRAINT_UNSUPPORTED` (a skinned node; a turned row member; a turned node under an
  unevenly or negatively scaled parent; a subtree box that holds another driven node) and `UNKNOWN_CONSTRAINT`. Deleting a node
  a constraint names fails with `IN_USE` and a hint to delete the constraint first.
- The edit is checked at its rest pose. An animated frame that cannot be met fails only the
  output that asks for it (with `frame` and a path like `/outputs/0/frame`). Renders check
  every frame before drawing any.
- `check` uses the whole scene for support and contact even with a `nodes` filter (a lamp
  checked alone still stands on its table), and offers no `node.update` fix for a node that a
  constraint places or reads.
- GLB export writes the solved pose (`CONSTRAINT_BAKED`); with animation, each driven node
  gets a translation channel sampled at every frame of the key range (`CONSTRAINT_SAMPLED`,
  at most 10,000 frames and 1,000,000 channel samples (channels × frames, a camera counting
  two), else `CONSTRAINT_BAKE_LIMIT`).

The other translation rules work the same way (same IDs, replace, delete, errors and
reports). Rules that drive different axes of one node combine; two on the same axis are a
`CONSTRAINT_CONFLICT`.

| Op | Drives | Places the follower |
|---|---|---|
| `constraint.align` | its `axis` only | box `face` (`min`, `center`, `max`) on the target's `to` face, plus `offset` m |
| `constraint.offset` | X, Y, Z | origin at the target's origin plus a world `offset` (ignores the target's turn and scale) |
| `constraint.attach` | X, Y, Z | origin at a `point` in the target's local space, so it turns and scales with the target |
| `constraint.mirror` | X, Y, Z | the target's origin reflected in the plane `axis = plane` (default `x = 0`) |
| `constraint.inside` | X, Y, Z | its own position, pushed back only as far as needed to keep its box `margin` m inside the target's world-axis box (a turned target's box is larger than its shape); too big to fit is `CONSTRAINT_UNREACHABLE` at `margin` |
| `constraint.line` | its `axis` (default X), for every member | `nodes` face to face in the order given, `gap` m apart, the row centred on the target's origin |
| `constraint.circle` | X, Z of every member | origins evenly round the target's origin at `radius`, the first at `start_deg` (0 = +X, 90 = -Z) |
| `constraint.reach` | rotation of the joints above the node | IK: origin at the target's origin, see [characters](#characters-hands-and-feet-that-reach-ik-faces-shape-keys) |

![align, rest, mirror, inside and attach before and after the scene changes](docs/images/constraints_rules.png)

*`examples/constraints_rules.jsonl`: right, the cabinet is taller, the right lamp moved in,
and the crate and the hidden play area moved; the shelf, the mirrored lamp, the tag and the
marble followed.*

```json
{"op":"constraint.align","id":"shelf_level","node":"shelf","target":"cabinet","axis":"y","face":"max","to":"max"}
{"op":"constraint.attach","id":"cup_in_hand","node":"cup","target":"hand","point":[0,0.1,0]}
```

Three rules turn a node instead of moving it. Forward is local -Z and top is +Y (orient an
imported model with a child node if its axes differ).

| Op | Drives | Turns the follower |
|---|---|---|
| `constraint.look_at` | rotation | forward at the target's origin, top leaning to `up` (default world +Y) |
| `constraint.upright` | tilt | top along `normal` (default `[0,1,0]`) in the target's local space, so it follows the target's turns and scale; heading is kept |
| `constraint.yaw` | yaw | heading toward the target's origin, about world +Y (about the `upright` normal if the node has one); tilt is kept |

`upright` and `yaw` combine (a sign that stands square to a ramp and faces a mark);
`look_at` with either is a `CONSTRAINT_CONFLICT`. A node can be moved by `offset`, `attach`
or `mirror` and turned by any rotation rule. A rule that aims from the node's origin
(`look_at`, `yaw`) cannot share the node with a rule that places it from its turned box
(`rest`, `align`, `inside`): that is a `CONSTRAINT_CYCLE`, with one exception: `yaw` with
rules that move only Y, so a chair can rest on the floor (`slide`) and face a table. A
turned node's parents need equal positive scale (`CONSTRAINT_UNSUPPORTED` otherwise).
`inspect` adds `error_rad`, `base_rotation` and `local_rotation`; GLB export bakes rotation
channels with continuous quaternion signs.

![chairs, a lamp and a post turned by yaw, look_at and upright](docs/images/constraints_orientation.png)

*`examples/constraints_orientation.jsonl`: right, the table and ball moved and the ramp tipped
the other way; the chairs still face the table, the lamp still aims at the ball and the post
still stands square to the ramp.*

Two rules place a group at once. `constraint.line` stands `nodes` in a row along one axis
(face to face, with `gap` between neighbours, centred on the target), and keeps it even
when a member is resized or the list is reordered. `constraint.circle` puts their origins
evenly round the target at `radius`; with `constraint.yaw` on each, chairs face the table.

```json
{"op":"constraint.line","id":"row","nodes":["a","b","c"],"target":"shelf","gap":0.02}
{"op":"constraint.circle","id":"ring","nodes":["n","e","s","w"],"target":"table","radius":1.1}
```

![six chairs round a table and a row of books, before and after edits](docs/images/constraints_groups.png)

*`examples/constraints_groups.jsonl`: right, the table moved and grew with a larger ring,
the cabinet moved and one book doubled in width; the chairs still face the table and the
books still stand evenly spaced.*

Cameras and spot lights follow nodes too. `constraint.frame` keeps a node (or, by `bounds`,
its group) in view of a camera at every frame, using the camera's own lens and clips;
`constraint.look_at` with `"camera"` aims a camera, and with `"light"` aims a spot or area light
(point and directional lights are `WRONG_KIND`). Renders, `inspect` (`cameras`, `lights`)
and GLB export (baked camera and spot channels) all use the solved views. A render narrower
than a frame constraint's `aspect` warns `CONSTRAINT_ASPECT`. `camera.frame` uses the same
fit and takes `bounds` and fixed `near`/`far` too.

```json
{"op":"constraint.frame","id":"chase","camera":"cam","target":"car","direction":[0.4,0.5,1],"aspect":1.6}
{"op":"constraint.look_at","id":"spot_on_car","light":"spot","target":"car"}
```

![a framed chase camera and a follow spot on a moving toy car](docs/images/constraints_cameras.png)

*`examples/constraints_cameras.jsonl`: top, the chase camera at frames 0, 15 and 30 keeps
the car framed; bottom, a fixed wide camera at the same frames, with the spot's pool of
light following the car.*

Agents: `docs/agent_constraints_guide.md` maps intents to rules and each error code to its repair.
Not built yet (`docs/design/CONSTRAINTS.md`): constraints that target a camera or light, a
strict mode that fails instead of warning, and keeping the pose when a constraint is deleted.

## Agent front ends

### MCP

`engine3d mcp` is an MCP server on stdio: newline-delimited JSON-RPC 2.0, protocol versions
2025-06-18, 2025-03-26 and 2024-11-05. Point a client at it, for example:

```json
{"mcpServers": {"engine3d": {"command": "/path/to/engine3d", "args": ["mcp", "--out", "/path/to/out"]}}}
```

Options: `--out DIR` (output root for exports and `path` arguments), `--assets DIR` (where
imports are read from), `--no-gpu`, and `--studio` to
[watch and change the scene](#the-studio-see-the-scene-and-change-it) in a browser meanwhile.

| Tool | Does |
|---|---|
| `apply` | One transaction: `ops`, `outputs`, optional `request_id` and `base_revision`. The tool description lists every op with its fields. |
| `inspect` | Revision, scene hash, and per node the world transform, exact world bounds (deformed for skins) and topology; `frame` evaluates animation. |
| `render` | Cameras × frames × passes. Per image: `projected_bounds`, `visible_pixels` and `clipped` for each node, artifact IDs, and a small inline PNG of each colour image. |
| `artifact` | Fetches an image (PNG, optional `max_edge`) or export (embedded resource) by artifact ID, or writes it under `--out` with `path`. |

Inline previews are downscaled to `preview_edge` pixels on the longest side (default 256;
0 turns them off; at most 8 per call), so an agent sees the picture without paying for a
full-size image. Full-size colour, 16-bit object-ID and depth images stay behind artifact
IDs. Errors come back as `isError` tool results whose text is the structured protocol
error (code, JSON pointer, hint, candidates). Resources `engine3d://schema/request` and
`engine3d://schema/response` serve the JSON Schemas.

Results are **brief** by default, to save agent context. A brief result is the protocol response minus:
- renderer diagnostics, timings and byte counts;
- nulls, empty lists and documented defaults (identity transforms, `visible: true`, zero
  counts);
- echoes of what the agent sent (`request_id`, `scene`, repeated revision and hash);
- float noise beyond 6 decimals;
- copies one by one: `c_1`, `c_2`, ... are one entry `c_1..c_299` in `created` and in what a picture
  shows, with the pixels added up. The answer to a picture of 300 cubes is
  1.1 KB that way instead of 42;
- in pictures of more than 16 things, all but the twelve largest: of the others that can be seen the names
  are in `also_seen`, and how many cannot be seen is in `not_seen`.

On the command line, `engine3d apply --brief` answers the same.

Artifact handles and scene hashes are cut to 12 hex digits; `artifact` accepts any unique
prefix of 12 or more characters. `"detail": "full"` on `apply`, `inspect` or `render` returns
the raw protocol response. Across the four sessions in the
[token suite](bench/results/stage6/tokens.md), brief results are 37% smaller. Clients that
negotiate protocol 2025-06-18 also get each result as `structuredContent`, and every tool
declares an `outputSchema`.

Fewer calls per task: the `apply` description states the shapes agents otherwise guess
(centred primitives, RGBA colours, the three rotation forms, track key and boolean operand
shapes, output objects). Common shorthands are accepted and stored in canonical form:
`mesh.boolean` operands may be a bare mesh ID, and `track.set` keys may be
`{"frame": f, "value": [...]}`. An op that fails to parse gets its signature and a valid
example in the error hint. `camera.frame` aims a camera at some nodes (default: all) and
backs off until every one is in view, so framing is one call instead of render, inspect,
move, render; `inspect` without a node filter reports each camera's eye, target, up and field
of view, plus the authored `base` placement when a constraint drives it.

Whether an agent can finish real work this way is measured by the
[agent task suite](bench/README.md): eight tasks with checkers, run by a scripted agent
offline and by Claude through the Messages API when credentials are available.

`crates/mcp/tests/framing.rs` is the agent loop from the exit criterion: the camera starts
too close, the client reads `clipped` and `projected_bounds`, dollies out and renders again
until the subject is unclipped and fills 50 to 90 % of the frame, then fetches the full PNG.

### Python

```bash
pip install maturin
maturin build --release -m crates/python/Cargo.toml -o target/wheels
pip install target/wheels/engine3d-*.whl
```

(`maturin develop -m crates/python/Cargo.toml` installs into the active virtualenv
instead.) The wheel is abi3, built once for CPython 3.10 and newer.

```python
import engine3d
eng = engine3d.Engine(out="out")
s = eng.scene("demo")
s.apply([{"op": "mesh.box", "id": "body", "size": [2, 1, 0.7]},
         {"op": "node.create", "id": "case", "mesh": "body"}])
s.inspect(["case"])["nodes"][0]["world_bounds"]
imgs = s.render(camera="cam", size=[256, 256])  # needs a camera op first
```

`Engine.apply` takes the protocol's request as a dict (or JSON text) and returns the response
dict. `Scene` wraps one scene: `apply` (raises `EngineError` with `.code` and the structured
`.error`), `inspect`, `render`, `export`, `export_glb`, `undo` and `redo`. `Engine.log`, `Engine.replay`
and `Engine.artifact` cover history and outputs. The GIL is released while the
engine works, so threads can drive separate scenes. Tests: `pytest crates/python/tests`
(set `ENGINE3D_BIN` for the cross-front-end test, `E3_REQUIRE_GPU=1` to fail instead of
skip without a GPU).

`crates/python/tests/test_stage6_same_hash.py` is the other half of the exit criterion. It
runs one transaction (meshes, materials, an animated skinned arm and a boolean) through
Python, `engine3d apply`, `engine3d serve`, `engine3d mcp` and `engine3d replay`. All five
give the same scene hash, and the rendered frame is byte-identical between Python, the CLI
and the MCP preview.

### Scenes as one web page

![Three pages on a phone: a park with a dog that trots round, a machine that runs, a house seen from inside](docs/images/web_page.jpg)
*`examples/web_page.jsonl`: one line writes the page; the pictures are from a browser*

```json
{"kind":"export","format":"html","path":"park.html","page":{"title":"A small park","camera":"park"}}
```

Anyone opens the file in a browser, also on a phone, by a double click or sent as a message. Nothing
is installed, and nothing is fetched from a network: shapes, pictures, movement and the viewer are
all inside.

- One finger turns, two come closer and shift, a double tap goes to a thing, a tap says its name. With a mouse:
  drag, wheel, right button. Keys: arrows, `+`, `-`, space.
- Movement plays, with a slider; `clips` become a list to choose from. So do the scene's cameras.
- `page`: `title`, `camera` (where it starts), `preset` (`studio` or `sky`), `background`, `ground` (shadows under
  everything, default true), `spin` (turns slowly until someone touches it). What is left out comes from `render.settings`.
- The page is a fourth to a half of the same scene as `glb`: furniture is kept to a thousandth of a
  millimetre, things over 15 m across to a hundredth, the many points of people and trees to a quarter of one.
- It is drawn live, for phones: sun and sky with soft shadows, metals, clear coats, glass, glow, people that
  walk and talk. Not like `quality: "high"`: no mirrors of the scene itself, no light from wall to wall, up to
  eight lamps at once and shadows from the sun only. What a GLB cannot hold (smoke, moving liquids) is missing here
  too, and `warnings` says so.
- `node scripts/check_page.js park.html` opens pages on a pretend phone and looks whether they show something, move, and
  turn. Tested in Chromium, not yet in Safari or Firefox, nor on a real phone.

### Files for other programs: FBX and USD

![The same toy robot from three files](docs/images/exchange.jpg)
*`examples/exchange.jsonl`: one robot, written as `.fbx`, `.usdz` and `.usda`, and read back from each*

```json
{"kind":"export","format":"fbx","path":"robot.fbx"}
{"op":"scene.import","path":"robot.usdz","prefix":"r_","parent":"shelf","lights_and_cameras":true}
```

| Format | What it is for | Pictures |
|---|---|---|
| `glb` | The web, Godot, Blender | inside |
| `html` | People: a page to look at and turn, see above | inside |
| `blend` | Blender, to go on working there: see [below](#blender-files-blend) | inside |
| `fbx` | Unity, Unreal, Maya, 3ds Max (binary 7.4, centimetres, Y up) | inside |
| `usdz` | One file to pass on: Apple devices, Omniverse, Houdini | inside |
| `usda` | USD as text, to read or change by hand | beside it, in `<name>_textures/` |

- Export writes the tree of nodes, polygons as they are (not cut into triangles), corner normals,
  UVs, painted colours, materials with their pictures, skins, shape keys, keyframes, solved
  constraints, cameras and all four kinds of light. `"animation": false` leaves the motion out.
  Meshes that no visible node shows stay out of the file.
- `"nodes": ["chest"]` writes one part alone, with what is below it and the joints that bend it,
  without lights and cameras.
- `"clips"` cuts the timeline of a `glb` into animations with names, for games that start each by
  itself: `{"idle": [0, 120], "open": {"from": 130, "to": 160, "nodes": ["chest"]}}`, in frames. Each
  begins at second 0 and has only what moves in it. FBX and USD hold one timeline and refuse it.
- Import reads the same from FBX (binary and text, 6.1 and later) and USD (`.usda`, `.usdc`,
  `.usd`, `.usdz`), and from USD also references between files, variants as the file has them set,
  instances, boxes, balls, cylinders, cones and capsules. Any unit and up axis is turned into
  metres and Y up. Parts are read from under the asset root only.
- `lights_and_cameras: true` brings the file's cameras and lights along; otherwise a warning counts them,
  since a prop should not change how a scene is lit. Moving cameras and lights keep their way.
- Moving cloth: moving points in USD, one shape key for each kept shape in FBX and GLB. Moving
  liquids: only USD can hold them; on import they come as their first shape.
  Something as heavy as a whole coat of fur moving in every frame is refused with a hint; `"animation": false` writes it still.
- Glass in FBX is only see-through (other programs do not get the bending of light). The exact values are in
  the file too, and this engine reads them back. Skies, smoke, fire and physics settings are in no
  format; `warnings` says what a file lacks.
- Files with several animations: animations of different things run together; of several for the same
  thing the first is read.
- Tested against other programs: Blender 4.0.2 opens our FBX of 32 example scenes and Pixar's USD
  library (26.11, all 30 of its validators without a finding) our USD, with every mesh, camera and light within 0.2 mm of
  where it is here, at three frames (liquids in FBX aside). A scene Blender wrote as FBX is a test fixture. Not tested:
  Autodesk's own library, Unity, Unreal and Apple devices, none of which run here.
- FBX is read with ufbx (C code, compiled in) and USD with openusd (Rust). Both can be left out:
  see [Requirements and licences](#requirements-and-licences).

### Files for game engines

![The same table, chair and walking woman with all triangles, a fifth and a fourteenth of them, and the simple shapes a game collides with](docs/images/game.jpg)
*The table, chair and woman of `examples/game.jsonl`, one level at a time*

```json
{"kind":"export","format":"fbx","path":"yard.fbx","game":"unity"}
```

- `game` makes a `glb`, `fbx`, `blend`, `usda` or `usdz` ready for an engine: lighter copies of each mesh
  for far away, and simple shapes to collide with. The scene itself stays as it is. Or an object:
  `{"engine":"unreal","lods":[0.5,0.2],"collision":"hull"}`.

| `engine` | Lighter copies | Shapes to collide with |
|---|---|---|
| `unity` | `door_LOD0`, `door_LOD1` ...: names Unity makes an LOD Group of when it reads an FBX | `door_collider0`: give it a Mesh Collider, take its renderer away |
| `unreal` | none unless asked for, since it makes its own | `UCX_door_00`, which it takes as the collision of `door` |
| `godot` | none unless asked for, since it makes its own | `door_solid0-convcolonly`, which it makes into a static body |

- `lods` are shares of the triangles, `[0.5, 0.2, 0.07]` by default. People and animals keep their bones,
  walks and face shapes in every copy. Meshes under 120 triangles get none.
- `collision`: `pieces` (default) gives each part of a thing a rounded-out shape, at most 16 a mesh with about
  32 corners, so one can crawl under a table; `hull` and `box` give one a mesh, `mesh` the mesh itself with at most
  1000 triangles, `none` nothing. Land, open and more than 20 m wide, keeps its surface with at
  most 4000 triangles. What bends with a skeleton, what changes shape and small bits get none.
- `collision_of` gives some nodes, and all below them, another kind: `{"floor":"mesh","lamp":"box","leaf*":"none"}`;
  the longer name wins. Small bits named here get a shape too.
- Other programs show all copies and shapes on top of each other: use it for engines only.
- Names and shapes were checked in Blender, not inside the engines themselves.

### Light kept in the file (baked light)

![The same web page on a phone twice: a room with grey walls and no light from the floor, and with warm light bounced off the sunlit boards](docs/images/baked.jpg)
*The page of `examples/baked.jsonl` on a phone, without and with `baked_light`*

```json
{"kind":"export","format":"html","path":"room.html","baked_light":true}
```

- A phone or a game cannot follow light around a room. `baked_light` follows it once, as `quality:"final"`
  does, and keeps what arrives in pictures on the surfaces: sun, sky, lamps, soft shadows and light bounced from
  wall to wall. It goes with `html` and `glb`; the scene itself stays as it is.
- Or an object: `{"size":2048,"maps":4,"samples":24,"frame":0,"preset":"sky"}`. `size` is that of a picture (256 to
  4096), `maps` the most of them (1 to 8), `samples` the paths per spot (4 to 1024, more is cleaner and slower),
  `frame` the moment whose light is kept, `preset` what is around, by default that of the page.
- What moves, bends or changes its look, glass, hair and what glows keep their own materials and are lit by
  the viewer; the answer names them. In a web page they are lit and mirrored from views stored at up to 12 places in
  the scene, and throw a shadow on what is baked. Other viewers show no such shadow.
- The light is that of one moment: lamps that change later change only what is not baked.
- Lamps stay in a `glb` for what moves, dimmed so that an exposure of 1 looks right. In an engine, keep them
  away from the baked things or leave them out: these have a black base colour, so only their shine would change.
- Lamp shades let no light through here, unlike in a render.


### Blender files (.blend)

![The same desk rendered by Blender and here, and then changed here](docs/images/blend_file.jpg)
*`examples/blend_file.jsonl`: `desk.blend` made with Blender 4.0; rendered there with Cycles (96 samples), here with `quality: "final"`, and after five changes here*

```json
{"op":"scene.import","path":"desk.blend","lights_and_cameras":true}
{"op":"material.update","id":"Red","base_color":[0.85,0.42,0.03,1]}
{"kind":"render","camera":"Camera","hdri":{"color":[0.105,0.126,0.1575]},"exposure_ev100":9.15,"tonemap":"agx"}
```

- Opens the file itself; Blender need not be installed. Packed or not packed. Names stay as they are in Blender, as IDs. `mesh.import` takes one as one mesh.
- What comes along: meshes with materials for each face, UVs, corner and vertex colours, sharp edges; curves, pipes and text;
  shapes; rigs with weights; parents, copies of collections; lights, cameras and packed pictures or
  those beside the file.
- Modifiers are worked out here: Mirror, Array, Solidify, Bevel, Subdivision, Boolean, Screw,
  Wireframe, Decimate (collapse), Smooth, Triangulate, Weld, Mask, Remesh, Skin, Armature, and those that move points: Simple Deform (bend, twist,
  taper, stretch), Lattice, Curve, Hook, Shrinkwrap, Cast, Displace and Wave, also steered by textures, with their limits, vertex groups and
  falloffs. These also go on in time: a wave that runs, a bend with keys, a hook or a cage that is carried about
  (`examples/bent.jsonl`). One that is not known is left out and named in `warnings`.
  The textures of these are the old kinds: pictures, clouds, marble, wood, Voronoi, Musgrave, blends and so on. Patterns made of
  noise are as large and as strong as in Blender, but have their hills elsewhere. Remesh closes open shapes first and keeps all
  squares (no adaptivity); where many branches of a Skin meet, its faces can be cut otherwise (`examples/relics.jsonl`).
  Not read: cages with shape keys of their own; Shrinkwrap's
  "Target Normal Project" goes to the nearest spot instead; movement in time does not go together with shape keys.

![The same file in Blender and here: a waving flag, a vase in a cage, a train on a curve, a star laid onto a ball, a leaning plant](docs/images/bent.jpg)
*`examples/bent.jsonl`: `bent.blend` rendered by Blender 5.3.1 with Cycles (above) and here with `quality: "high"` (below), at the same moment*

- Materials made of nodes look as they do in Blender: noise (also as Musgrave), Voronoi, waves, bricks, checks, gradients
  and white noise in 1 to 4 dimensions, pictures laid on flat or from the sides, ramps, curves, mixes, maths, groups, bumps and
  normal maps. Each is painted onto the mesh that wears it, as pictures of 256 to 2048 dots a side, so that it also
  goes along into files and web pages (`examples/weave.jsonl`). 145 materials are compared with Blender 4.0.2 and 5.3.1 point by point.
  Not read: Magic and Gabor textures (one value, with a warning). What depends on the angle of view is taken from the front,
  patterns that change over time stand still, and displacement shows as bumps.

![Bricks, boards, marble, glaze, rust and a planet made of nodes alone, in Blender and here](docs/images/weave.jpg)
*`examples/weave.jsonl`: `weave.blend`, which holds no picture at all, rendered by Blender 5.3.1 with Cycles (above) and here with `quality: "high"` (below)*

- Geometry Nodes are worked out here as well, some 190 of the 223 kinds of node of Blender 4.0 and 240 of the 364 of 5.3: points spread over faces and copies on them (of objects,
  collections or what the nodes made), boxes, balls, grids and curves, curves into tubes, extruding, dividing, booleans,
  text and its letters, moving, turning, matrices, attributes and fields with their maths, noise and ramps, groups, repeat zones and "for each" zones, inputs set on the
  modifier, and the scene time, so that what it turns goes on turning. Copies stay copies: a forest is one tree and its places.
  199 small node trees are compared with Blender 4.0.2 and 252 with 5.3.1: areas, volumes and points are the same but for five
  that go by an order the file doesn't keep, or cut a line at other points. Points spread by chance are as dense as in Blender, but stand
  elsewhere. Not read: simulation zones (they stay at their start), pictures within the nodes, lists, volumes; text in a box doesn't shrink to its height.
  What is not known is named in `warnings`.

![A hill with trees, stones, a fence, winding stairs and a windmill, all made by nodes, in Blender and here](docs/images/garden.jpg)
*`examples/garden.jsonl`: `garden.blend` rendered by Blender 5.3.1 with Cycles (above) and here with `quality: "high"` (below). The trees stand elsewhere, as they are spread by chance*

![A bare tree, an ape of blocks, a dented stone and a golden sign on sand, in Blender and here](docs/images/relics.jpg)
*`examples/relics.jsonl`: `relics.blend` rendered by Blender 5.3.1 with Cycles (above) and here with `quality: "high"` (below): a tree of the Skin modifier, an ape of Remesh's blocks, a ground and a stone displaced by textures, and words written by nodes. The stone's dents lie elsewhere, and the letters have another font*

- Movement: keys of objects, bones, shapes, colours, lights and cameras with their easing, at the speed of the file.
  Only what the objects play now is read.
- Rigs work as they do in Blender, without baking: chains of bones that reach (inverse kinematics, with poles, limits,
  locks and stiffness, several at once, blended in and out), bones along a curve (Spline IK), and for things and bones alike the constraints
  Copy Location, Rotation, Scale and Transforms, the four Limits, Maintain Volume, Transformation, Damped, Locked and
  Track To, Stretch To, Child Of, Floor, Pivot, Armature, Action and Follow Path, each in any of its spaces. Drivers are worked
  out too, with their variables and the usual Python sums (`sin(frame/8)*2`, `a if b > 0 else c`), on places, bones, shapes, lamps,
  materials, modifiers and constraints; what else Python could do (functions of your own) is not run, and named in `warnings`.
  368 parts of such rigs are compared with Blender 4.0.2 and 5.3.1 at four moments: to 2 mm, but for chains without a pole, which
  have many ways to reach (up to 3 cm on chains of 2 m). Not read: Clamp To, Shrinkwrap and Camera Solver constraints, stretching IK.

![A digger with a long arm over the sand, its bucket swinging to a heap](docs/images/digger.jpg)
*`examples/digger.jsonl`: two moments of `digger.blend`, rendered here with `quality: "high"`. Two small handles lead the arm and bucket by inverse
kinematics, the halves of each piston look at each other, and drivers turn the drums as far as it drives and set the lamp*

- Hair, fur and particles are grown here from their settings, without what Blender keeps in its memory: hair of particle systems
  with its children (simple and between), clumps, curls, waves, twists, roughness, lengths and groups, combed hair where it was combed,
  the new hair curves and the lines that nodes leave, with their thickness from root to tip and the colours of Hair Info, Principled Hair and Hair BSDF. What hair
  or particles show (an object, a collection, with its turn and size) arrives as light copies, and what flies, falls, spins and dies moves with time
  (up to 3000 at once per system). 33 kinds of hair and some 37 particle systems are compared with Blender 4.0.2 and 5.3.1. Where each single hair or particle stands is chance and so differs; how many there are, how long,
  how curled and how wide they spread is the same, and combed hair lies the same. Not read: flocks, liquids and key to key,
  force fields and collisions; curves for clumps and roughness count as even; on a surface that changes its shape hair stays as at the first frame.

![A woolly toy lamb on a tuft of grass with pebbles and a fountain of sparks, in Blender and here](docs/images/meadow_toy.jpg)
*`examples/meadow_toy.jsonl`: `meadow_toy.blend` rendered by Blender 5.3.1 with Cycles (above) and here with `quality: "high"` (below): 50,000 curly hairs, grass, pebbles laid by hair, and sparks*

- Metaballs melt together as in Blender, also while they move (up to 90 shapes one after the other). NURBS surfaces keep their weights and
  knots. Drawings (grease pencil of Blender 4.0 and 5.3) keep their layers, pressure, filled areas, colours and see-through, and change from
  drawing to drawing: flat ones are ribbons one over the other, lines in space are round. 13 metaballs, 11 surfaces and 6 drawings are compared
  with both versions. Other than in Blender a drawing throws a shadow here; its modifiers (line art, build, noise), colour gradients and pictures
  on strokes, and lines as wide on every screen are not read, with a warning.

![A blue vase, green slime and a drawn cat on a shelf, in Blender and here](docs/images/sketch_shelf.jpg)
*`examples/sketch_shelf.jsonl`: `sketch_shelf.blend` rendered by Blender 4.0.2 with Cycles (above) and here with `quality: "high"` (below): the vase is a NURBS surface, the slime metaballs, the cat grease pencil*

- `notes` has the settings for a picture as Blender would show it: light from all around, exposure
  and tone mapping. In a picture they belong to the render here, not to the scene.
- Not read, with a warning: linked
  files, volumes, physics.
- Tested with files that Blender 4.0.2 and 5.3.1 wrote (other versions are read, but not tested): corners, areas, bones and cameras at several
  frames are where Blender's own evaluation has them. Letters have another font, in the same place
  and size. Under parents stretched unevenly things can stand slightly differently; a warning says so.
- The reader is written from what the files say of themselves and from experiments; it has no code of Blender.

![A park rendered here, and its file open in Blender](docs/images/to_blender.jpg)
*`examples/to_blender.jsonl`: rendered here, and the `.blend` it wrote, open in Blender 4.0.2 at the same frame*

```json
{"kind":"export","format":"blend","path":"park.blend"}
```

- **Saves one too**, without Blender: double-click it and go on working there. Objects with their names and parents, polygons as they
  are, UVs, sharp edges, painted colours, several materials on one mesh; materials as a Principled BSDF with pictures packed inside;
  rigs as real armatures with weights; shape keys; cameras, all four lamps; keys of everything that moves, also of colours, glow and lamps.
- Lamps keep their strength to each other and are set so that Blender's own view (AgX) shows them well; in a room by day the exposure is
  raised. A pale even sky stands in for ours. Things look alike there, not the same.
- Moving cloth and soft things are kept as one shape for each key. A mesh with too many points and keys for that stands
  still, and a liquid has its last shape; `warnings` says which. Use `usdz` for those.
- Not in it: smoke and fire, skies and photos around, lamps' light patterns and lists (`only`, `except`), soap-film and rainbow colours,
  physics settings, and the recipe: a character is its meshes and bones there, its walk is keys.
- Files over 4 MB are packed, as with Blender's own "Compress". `"animation": false` leaves the motion out.
- Tested in Blender 4.0.2 and 5.3.1 on our example scenes: every mesh, camera and light within 1 mm of where it is here at three frames (liquids
  and meshes that stand still for the reasons above aside), no faulty mesh, pictures rendered with Cycles; in 4.0.2 also opened in the window, edited, undone and saved again. What we wrote
  comes back here as it was. Other versions are not tested.

### Files for 3D printers, and plain shapes

![A person and a house, joined into one body each and read back from their STL files](docs/images/printing.jpg)
*Two STL files that this engine wrote with `solid`, read back and rendered. Files as in `examples/printing.jsonl`*

```json
{"kind":"export","format":"stl","path":"figure.stl","frame":40,"size_mm":120,"solid":true}
```

| Format | What is in it | Units |
|---|---|---|
| `stl` | Shape only | millimetres, Z up, standing in the middle of the plate |
| `3mf` | Shape, one object for each node, the plain colours of the materials | the same |
| `obj` | Shape, corner normals, UVs, `.mtl` and pictures (colour, normals, glow) beside it | metres, Y up, in its place |
| `ply` | Shape with colours of points | the same |
| `step` | True flat, round, conical and ring faces for engineers' programs, see [below](#parts-for-the-workshop-step-measured-drawings-dxf) | millimetres, Z up, in its place |

- `scene.import` reads all of them too. An OBJ comes in as one node for each `o`, with the materials of its `.mtl`
  (colours, roughness, metal, glass, glow, holes) and the pictures beside it, also those in a `textures` folder; grey
  bump pictures become normal maps. The others come in as one node. `scale` and `up` say what the file does not:
  `{"op":"scene.import","path":"chair.obj","scale":0.01,"up":"z"}`.
- They hold one moment: `frame` picks it, with bent skins, shape keys, cloth and liquids as they are then.
- `nodes` takes only these and what is below them. `size_mm` is the longest side; without it a
  house comes out life size, and a warning says so.
- **`solid: true` makes it printable.** Characters, trees and furniture consist of many parts that
  cross, with open edges at sleeves and leaves. This lays one closed skin round all of it: overlaps go,
  thin sheets become walls, hollows that cannot be reached from outside are filled. `detail` is the
  number of cells along the longest side (16 to 500, default 200): 120 mm at 300 gives 0.4 mm. Where every
  part is closed already, and you give no `detail`, they are joined exactly instead: a bolt keeps its size. Parts
  that touch nothing stay apart from each other. A joined body has one colour.
- The answer's `shape` tells `size_mm` (as it lies in the file: width, depth, height for a printer), `triangles`, `closed` and, for closed shapes, `volume_cm3`;
  open meshes are named in a warning.
- Tested: Blender 4.0.2 reads STL, OBJ and PLY at the right size, finds not one faulty edge in the joined
  figure, and measures the same volume. 3MF was only checked for its structure: no slicer runs here.

**Will it print?** Say which printer, and the answer's `shape.print` tells what will go wrong, where and what helps:

```json
{"kind":"export","format":"3mf","path":"part.3mf","printer":{"name":"bambu_a1","turn":true}}
```

| Code | Found when |
|---|---|
| `TOO_BIG` | it does not fit into the printer, lying as it does (turned a quarter is fine) |
| `THIN_WALL` | walls are thinner than two lines of the nozzle (resin 0.5 mm, powder 0.7 mm; `wall_mm` sets it) |
| `OVERHANG` | faces look down more than 45° from upright (resin 60°) and are no bridge of 10 mm or less |
| `STARTS_IN_AIR` | a part begins with nothing under it |
| `SMALL_FOOT` | little of it stands on the plate for its height |
| `TRAPPED` | resin or powder cannot get out of a closed hollow |

- `turn: true` lays it on the side with the least overhang where that helps; `turned` says what is up then.
- 16 printers are known by name; others by `{"process":"plastic"|"resin"|"powder","room_mm":[w,d,h],"nozzle_mm":0.4}`.
- Walls are measured at some 20,000 places straight through, so a tiny thin spot can be missed. Strength, warping and
  how well supports come off are not looked at, and nothing was printed for real to test this. `solid_g` is the weight
  if it is filled.

### Solid parts in one command

![A mug, a box for electronics, a bolt and its nut](docs/images/parts.jpg)
*`examples/parts.jsonl`: each of the four is one `part.create`*

`part.create` takes the steps of a part in order, and makes the node, its mesh and its material:

```json
{"op":"part.create","id":"mug","color":[0.02,0.12,0.35],"coat":1,"steps":[
  {"add":"cylinder","radius":0.04,"to":[0,0.09,0]},
  {"add":"tube","radius":0.005,"path":[[0.038,0.073,0],[0.063,0.045,0],[0.038,0.017,0]]},
  {"cut":"cylinder","radius":0.036,"from":[0,0.005,0],"to":[0,0.1,0]}]}
```

- A step is `add`, `cut`, `keep` (only what is inside), `round` or `chamfer` (with `edges` as in `mesh.bevel`).
- Shapes: `box` from corner to corner, `cylinder` and `hex` from end to end (or `size`/`height` round `at`), `sphere`, `torus`,
  `tube`, `extrude`, `lathe`, `text`, `hole`, `thread`, or the ID of any closed mesh. `pattern` repeats one.
- `{"cut":"hole","screw":"M4","head":"countersink",…}` knows the sizes of metric screws M2 to M24: `plain`,
  `counterbore`, `countersink`, `tap`, and `insert` for brass inserts.
- `thread` is a real helix with the 60 degree profile, outside (`add`) or in a hole (`cut`). `play` leaves room for printing.
  In the tests an M8 screw stands in its nut without touching it.
- `"replace": true` makes the part anew and keeps its place, material and what hangs on it. A mistake names its step: `/ops/0/steps/3/screw`.

The sizes are the usual ones (coarse pitch, medium clearance); thread tolerance classes, inch and pipe threads
are not there, and no printed bolt was tried. Threads end up in STEP as many small faces. Tests: `crates/runtime/tests/parts.rs`.

### Parts for the workshop: STEP, measured drawings, DXF

![A bracket, and the measured drawing made of it](docs/images/bracket.jpg)
*`examples/bracket.jsonl`: the part rendered, and its `drawing` as it comes out*

```json
{"kind":"export","format":"step","path":"bracket.step"}
{"kind":"export","format":"drawing","path":"bracket.svg"}
{"kind":"export","format":"dxf","path":"plate.dxf","drawing":{"views":["top"],"sizes":false}}
```

- **`step`** is what FreeCAD, Fusion, SolidWorks and machine shops read. A hole is a true cylinder there, not 64
  flat strips: flats, cylinders, cones, balls and rings are recognised in the mesh, edges between them are put where the
  true surfaces meet, and colours of materials go along. Freely shaped things (people, sculpts) stay made of triangles; over
  5000 faces comes a warning, over 150,000 an error.
- Round things need 12 sides or more; those with fewer stay flat-sided. So a nut is six-sided and a 32-sided column round.
- **`drawing`** is a sheet as SVG: front, top, right and an aslant view in third angle, hidden lines dashed,
  outer sizes, and every hole by kind: `4× Ø6.6 through, sink Ø13.6 × 90°`. The scale is the largest usual one that
  fits the `paper` (`a4` to `a1`, default `a3`).
- **`dxf`** holds the same lines in life size in millimetres, with true circles and arcs, on layers `VISIBLE`, `HIDDEN`,
  `CENTER`, `SIZES` and `FRAME`. With `sizes: false` it has nothing but the lines of the part, from 0,0 on: ready for a laser.
- The answer's `shape.holes` lists diameter, depth, sink and the places of the holes, `shape.surfaces` the kinds of faces.
- Tested: OpenCascade (what FreeCAD is built on) reads 18 test parts as valid solids, the plain ones with exactly the volume of the
  true shape; ezdxf finds no fault in the DXF. Not opened in Fusion or SolidWorks. Distances between holes,
  tolerances and threads are not drawn; a slanted hole is not named in any view. STEP files cannot be read yet.

### STEP files from CAD programs

![A bearing block from a STEP file, whole, taken apart, and cut open](docs/images/cad_file.jpg)
*`examples/cad_file.jsonl`: `bearing.step`, written by OpenCascade, as it comes in; moved apart; and cut through the middle*

```json
{"op":"scene.import","path":"bearing.step"}
```

- Parts keep their names, places and colours, also the colour of a single face (tag `color_1`, …). A part used
  four times is one mesh on four nodes. `mesh.import` makes one mesh of it all. The unit (mm, inch, …) is in the file.
- Every solid comes in closed, so it can be cut, drilled, measured and sent out as STEP again with true round faces.
- Flat, round, conical, ball and ring faces, free-form ones (B-splines, rational too), turned, pulled and offset ones
  become triangles fine enough that volumes are right to about half a percent: round edges get a step at least every 5 to 18 degrees.
- What could not be read is in the warnings: missing faces, solids with openings.

Checked with 28 shapes made by OpenCascade (volume and size known), one assembly, and our own STEP files read back. Not tried:
files saved by SolidWorks, Fusion, CATIA or Inventor themselves. Not read: sketches, dimensions and tolerances, hidden
layers, STEP with ready-made triangles only, compressed `.stpz`. Curved faces are triangles here, so a
changed part goes out with round faces found again, free-form ones as flat pieces.
Tests: `crates/runtime/tests/step_files.rs`.

### DXF drawings into solid parts

![A DXF drawing with its layers in colours, and the plate, pocket and cover made from it](docs/images/laser_cut.jpg)
*`examples/laser_cut.jsonl`: one file, three layers; above as drawn, below as made*

```json
{"op":"part.create","id":"plate","steps":[
  {"add":"drawing","file":"motor_plate.dxf","layers":["PLATE"],"height":0.008,"axis":"y"},
  {"cut":"drawing","file":"motor_plate.dxf","layers":["POCKET"],"height":0.008,"axis":"y","at":[0,0.005,0]}]}
```

- A `drawing` is a step like any other: add it, cut with it, round its edges, drill it, save it as STEP. An outline inside another
  is a hole, one inside the hole solid again. The drawing's zero stays on `at`, so its layers fit each other.
- Lines and arcs that only meet at their ends are joined, gaps up to a thousandth of the drawing closed (said in the warnings),
  lines drawn twice taken once. Lines, arcs, circles, polylines with bulges, ellipses, splines and blocks in blocks are read,
  from text and binary files.
- Without `layers`, hidden layers and dashed or centre lines are left out; texts and sizes always. The notes count them.
- Filled areas (hatches, solids) are left out where outlines are drawn; where there are none, their borders are taken, and a note says so.
- The unit comes from the file (`unit` overrules it); if it names none, millimetres are taken and a note says so.

Checked with 29 drawings of known area, written by ezdxf (releases 12 to 2018, text and binary) or by our own DXF export: area within 0.05 % with `segments` 360 (the usual 48 corners make a circle 0.3 % smaller). Not tried:
files saved by AutoCAD or other programs themselves. Not read: DWG, and things that stand
on edge. Where three lines meet in a point, which belong together is a guess (warned).
Tests: `crates/runtime/tests/dxf_files.rs` and `crates/import/src/dxf.rs`.

### Blender bridge

[`bridge/blender/engine3d_bridge.py`](bridge/blender/engine3d_bridge.py) is a small bpy
adapter (see [`bridge/blender/README.md`](bridge/blender/README.md)). It exchanges GLB plus a
JSON sidecar that keeps stable IDs, original parents, frame rate and range, unit scale and
a list of what each side dropped:

```bash
# engine3d -> Blender
engine3d apply scene.json --out out/   # with {"kind":"export","format":"glb","path":"s.glb","sidecar":true}
blender -b --factory-startup --python bridge/blender/engine3d_bridge.py -- import out/s.glb --save s.blend
# Blender -> engine3d (writes s2.glb and s2.sidecar.json)
blender -b s.blend --python bridge/blender/engine3d_bridge.py -- export s2.glb
```

and on the engine side `{"op":"scene.import","path":"s2.glb","sidecar_path":"s2.sidecar.json"}`
(or the sidecar inline as `sidecar`). With a sidecar, imported nodes and skins keep their
engine IDs. Without one, they are named from the glTF names. Blender is optional: nothing
in the Rust workspace needs it, and the bridge tests skip without it.

Tests (`bridge/blender/tests/test_bridge.py`, Blender 4.0.2) cover a transformed parent, a
textured child and a two-joint skinned clip in both directions. They compare the deformed
world bounds at frames 0, 15 and 30 within 2e-4 m. A round trip keeps every ID. Blender
adds one armature node, `<skin>_rig`.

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
- `request_id` makes retries safe: a request that succeeded is not run twice. One that
  failed changed nothing, so it can be corrected and sent again under the same ID. `base_revision` turns stale writes into
  `REVISION_CONFLICT`.
- `{"op":"history.undo"}` and `history.redo` restore earlier state under a new revision.
  The `scene_hash` matches the restored state.
- Outputs (`inspect`, `check`, `export`, `render`) run on the committed revision and fail on
  their own without rolling back the edit. `export` with `"sidecar": true` also writes
  `<stem>.sidecar.json` for the Blender bridge.
- Ops: `part.create`, `mesh.box`, `mesh.cylinder`, `mesh.sphere`, `mesh.torus`, `mesh.plane`, `mesh.cushion`, `mesh.lathe`, `mesh.tube`, `mesh.rope`, `mesh.formula`, `mesh.ocean`, `mesh.terrain`, `grass.create`, `ground.tracks`, `flock.create`, `lightning.create`, `node.deform`, `mesh.sweep`, `mesh.loft`, `mesh.sculpt`, `mesh.subdivide`, `mesh.extrude`, `mesh.text`, `model.svg`, `drawing.create`, `mesh.polygons`, `mesh.displace`, `mesh.unwrap`, `mesh.modify`, `mesh.bevel`, `mesh.boolean`, `mesh.import`, `mesh.delete`, `render.settings`,
  `scene.import`, `node.pattern`, `node.move`, `node.scatter`, `physics.simulate`, `mesh.drape`, `mesh.liquid`, `mesh.hair`, `mesh.tree`, `volume.smoke`, `volume.create`, `volume.delete`, `material.create`, `material.nodes`, `material.update`, `node.create`, `node.update`,
  `node.delete`, `light.delete`, `camera.delete`, `node.copy`, `node.make_unique`, `node.decal`, `node.bake`, `node.paint`, `texture.create`, `light.directional`, `light.sun`, `light.moon`, `light.point`, `light.spot`, `light.area`, `camera.look_at`, `camera.frame`, `track.set`,
  `track.delete`, `value.animate`, `skin.create`, `skin.delete`, `mesh.shapes`, `shape.set`, `constraint.rest`, `constraint.align`, `constraint.offset`, `constraint.attach`,
  `constraint.inside`, `constraint.mirror`, `constraint.look_at`, `constraint.upright`,
  `constraint.yaw`, `constraint.reach`, `constraint.frame`, `constraint.line`, `constraint.circle`, `constraint.delete`, `history.undo`, `history.redo`. The full contract is in
  [`schemas/request.v1.json`](schemas/request.v1.json); a test fails if it drifts from
  the code.

Conventions: metres, right-handed Y-up, XYZW quaternions (or `rotation_euler_deg`, applied
X then Y then Z, or `rotation_axis_angle_deg` as `[axis_x, axis_y, axis_z, degrees]`),
cameras look down -Z, 30 fps, colours as linear RGB, or as on web
pages: `"#d05a28"`. IDs share one namespace across kinds.

Limits: every number must be finite and at most 1e12 in size, key frames within ±1e10, a
pattern has at most 10,000 copies, and the operands of one boolean at most 5,000,000 faces
together. A turn between two rotation keys may need at most one 90-degree step per tick
(1/960 frame) and 100,000 steps per track. Imports refuse anything beyond these with an
error and never trust the sizes a file claims. In imported files, a name that cannot be an
ID is cleaned (control characters dropped, long names cut).

glTF time starts at 0, so an export leaves out keys before frame 0 (the pose at frame 0 is
kept) and says so in `warnings`.

## Workspace

| Crate | Role |
|---|---|
| `crates/protocol` | Request/response types, error codes, JSON Schema |
| `crates/geometry` | Editable f64 meshes, primitives, triangulation, edge selectors, bevel, boolean kernels with face provenance |
| `crates/physics` | Rigid bodies, joints and cloth on Rapier; plain types in and out (no scene types) |
| `crates/people` | Ready-made people: body data, clothes, hair, face shapes (no scene types) |
| `crates/sound` | Made noises, tunes, WAV/MP3/Ogg reading, mixing and Opus for films (no scene types) |
| `crates/import` | OBJ, STL, PLY, 3MF, glTF/GLB, FBX, USD, .blend and BVH readers (no scene types) |
| `crates/scene` | Hierarchy + resources, op validation, tracks, evaluation, state hash (no GPU/Python/MCP deps) |
| `crates/formats` | GLB export (hierarchy, PBR factors, camera, `KHR_lights_punctual`, animation, skins, face tags in `extras`), FBX and USD writers |
| `crates/runtime` | Sessions, transactions, history, request IDs, outputs, artifacts, render backend trait |
| `crates/render-wgpu` | Headless wgpu renderer: lazy device, mesh cache by content hash, instanced draws, color/ID/depth readback, PNG |
| `crates/mcp` | MCP stdio server: four tools, inline PNG previews, schema resources |
| `crates/python` | PyO3 extension (`engine3d._native`) and the `engine3d` Python package |
| `crates/cli` | `engine3d` binary (`apply`, `serve`, `mcp`, `replay`, `schema`, `gpu`) |
| `bridge/blender` | Optional bpy adapter: GLB + sidecar both ways |
| `bench/` | Benchmark harness, verifier, results |

## Checks

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
python3 scripts/fuzz.py               # random and damaged input; needs cargo build -p engine3d-cli
pytest crates/python/tests            # after installing the wheel
pytest bridge/blender/tests           # needs Blender; skips without it
```

`scripts/check_all.sh` runs all of these plus every stage example (checking that only the
documented rejections come back), the schema freshness check, the MCP session, and the
offline agent suite, one PASS/FAIL line each (`PYTHON=` an interpreter with the wheel;
`E3_REQUIRE_GPU=1` to fail rather than skip GPU tests; `CHECK_BENCH=1` adds a short
benchmark run).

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

Stage 2 repeated these with the renderer linked in (same ratios) and added `views4`, four
lit 512 x 512 views of a box. Stage 3 repeated everything again
([`bench/results/stage3/summary.md`](bench/results/stage3/summary.md)): `edit100` 5.2x cold
and 4.4x warm, `box_glb` about 1.0x. All render numbers below are from Mesa lavapipe
(software Vulkan on the CPU; the machine has no GPU) and have no ratio, because Sculta's
renderer is unlit CPU rasterization, which is different work.

| Case | What | Cold process | Warm session |
|---|---|---:|---:|
| `views4` | 4 views, 512², stage 2 look | 62.6 ms | 13.1 ms |
| `views4` | same, stage 3 look (PBR, shadow, 4x MSAA) | 137.8 ms | 23.5 ms |
| `feedback` | 20 × (roughness edit + 512² render) | 362.8 ms | 281.9 ms |
| `studio24` | 24 views, 1024², textures + shadow | 1200.8 ms | 1027.5 ms |

The stage 3 look roughly doubles `views4` time on lavapipe; it has not been measured on a GPU.

Stage 4 added `plate20`: a 1 m plate with 20 holes, each a 32-segment cylinder. Every
trial must be closed, have genus 20 and the exact volume, and keep every vertex on the
plate or a hole wall. Full table: [`bench/results/stage4/summary.md`](bench/results/stage4/summary.md).
The boolean cache was off for every trial.

| Case | Mode | Sculta median | engine3d (Manifold, default) | engine3d (boolmesh fallback) |
|---|---|---:|---:|---:|
| `plate20` | cold process | 31.5 ms | 15.8 ms (2.0x) | 38.1 ms (0.83x, slower) |
| `plate20` | warm session | 29.2 ms | 13.5 ms (2.2x) | 35.5 ms (0.82x, slower) |

The same run measured `edit100` at 4.8x (cold) and 4.1x (warm), and `box_glb` at 1.0x.
With the pure-Rust fallback kernel, engine3d is slower than Sculta on booleans.

Stage 5 added `skin120`: import a two-joint skinned GLB (written by the harness, not by
engine3d) and render frames 0 to 119 at 512² with a shadow. The harness deforms the mesh
itself and checks the joint pose and the deformed silhouette against the object-ID pass
(within 1.5 px; measured 0.44 px). Median 1.55 s cold and 1.42 s warm on lavapipe, about
12 ms per frame. Sculta cannot run it (no skinning), so there is no ratio
([`bench/results/stage5/summary.md`](bench/results/stage5/summary.md)).

Stage 6 added the first headless Blender baseline (Blender 4.0.2, `blender -b`). These are 30
samples after 5 warmups, and every listed trial passed the same verifier
([`bench/results/stage6/summary.md`](bench/results/stage6/summary.md)):

| Case | Mode | Blender median | engine3d median | Ratio |
|---|---|---:|---:|---:|
| `box_glb` | cold process | 482.9 ms | 1.66 ms | 291x |
| `box_glb` | warm session | 29.9 ms | 0.27 ms | 109x |
| `edit100` | cold process | 500.6 ms | 9.85 ms | 51x |
| `edit100` | warm session | 22.2 ms | 12.2 ms | 1.8x |
| `plate20` | cold process | 655.7 ms | 15.5 ms | 42x |
| `plate20` | warm session | 170.2 ms | 13.0 ms | 13x |

Caveats:

- Cold numbers are mostly Blender's start-up time, about 0.45 s.
- In `edit100`, Blender does less work per step: a direct bpy property write, with no
  transaction, history or inspect response.
- `plate20` compares Blender's EXACT boolean solver with Manifold.
- `skin120` gets no ratio. Blender took 16.3 s cold and 15.8 s warm, against engine3d's 1.40 s
  and 1.29 s. But Blender renders with Workbench on llvmpipe, a different renderer, and it fails the
  1e-6 joint-pose check: its importer does not slerp quaternion keys.

Against today's Blender (5.3.1, its own package from PyPI), each in one running session on 4 cores without a graphics
card ([method, caveats, all numbers](bench/speed_vs_blender/README.md)):

| Job | engine3d | Blender | |
|---|---:|---:|---|
| Kitchen: change one thing, quick picture (Eevee) | 0.13 s | 5.07 s | 38x faster |
| 2000 objects: change one thing, quick picture | 1.08 s | 11.3 s | 10x faster |
| Kitchen, path traced, 32 samples, noise removed (Cycles) | 4.7 s | 9.4 s | 2.0x faster |
| 2000 objects, the same | 6.5 s | 6.1 s | **1.06x slower** |
| 39 blocks falling, 60 frames | 0.08 s | 0.17 s | 2.0x faster |
| Cloth that never passes through itself, 60 frames | 4.8 s | 12.5 s | 2.6x faster |
| Cloth, where Blender's may pass through itself | 4.8 s | 4.1 s | **1.2x slower** |

With a graphics card these would look different, Eevee's most of all; that is not measured. For rough path traced
pictures of a few samples Cycles' trained noise remover does better than the filter here.

## Requirements and licences

- Rust 1.96+ (developed on 1.97), for USD. Without it 1.90 will do, which the physics solver needs:
  `cargo build --release -p engine3d-cli --no-default-features --features manifold,fbx`.
- Rendering needs a Vulkan, Metal or DX12 adapter. On machines without a GPU (and in CI)
  Mesa lavapipe works: `apt install mesa-vulkan-drivers`. Without any adapter, render
  outputs fail with `GPU_UNAVAILABLE` unless they ask for `"quality": "draft"`, and everything else still works. The render tests
  print `SKIPPED` without an adapter; set `E3_REQUIRE_GPU=1` to make that a failure.
  wgpu's usual variables apply, e.g. `WGPU_BACKEND=vulkan`.
- Dependencies: serde, serde_json, schemars, glam, blake3, base64, wgpu, pollster, png,
  bytemuck, boolmesh, manifold3d, rapier3d-f64, image (HDRI photos), rav1e and muxide (video), ropus,
  nanomp3 and lewton (sound), ufbx (reading FBX), openusd (reading USD and its binary
  kind), miniz_oxide
  and their transitive crates. All but one are permissive: MIT, Apache-2.0, Zlib, ISC,
  BSD-2-Clause, BSD-3-Clause, NCSA, CC0, Unlicense, Unicode-3.0 (checked with
  `cargo metadata`). boolmesh is MPL-2.0, a file-level weak copyleft: changes to its own
  files must stay MPL, but it does not affect the licence of our code. Manifold itself
  is Apache-2.0. `manifold-parallel` adds oneTBB (Apache-2.0). The static libstdc++ is
  allowed by the GCC Runtime Library Exception.
- A C++17 compiler, cmake and network access for the default build (Manifold; ufbx needs a C
  compiler); none of them for the pure-Rust build, which writes FBX and USD but reads neither.
  No GPL code: Sculta is only run as an external process by the benchmark harness.
- The bodies of `character.create` come from data of the MakeHuman community under CC0 1.0 (public
  domain); none of its program code is used. See [the data's note](crates/people/data/README.md).
- engine3d is licensed under either of [Apache License 2.0](LICENSE-APACHE) or
  [MIT](LICENSE-MIT), at your option (decision A1 in REVIEW.md). Unless you state otherwise,
  any contribution you submit for inclusion is dual-licensed the same way, with no added
  terms. The Blender bridge script uses Blender's Python API. Blender treats such
  scripts as covered by its GPL when they run together. MIT and Apache-2.0 are both
  GPL-compatible, so this is allowed, and no other part of engine3d depends on Blender.

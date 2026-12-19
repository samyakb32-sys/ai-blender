# AI-first 3D creation engine
**Claude Code implementation brief** · Rust / wgpu / PyO3 / MCP

Build a headless 3D engine that lets an agent model, light, animate and inspect an object in one persistent session. Start with a fresh Rust workspace. Use Sculta as an external reference and benchmark. Preserve existing project work. Inspect the repository and its instructions before editing.

**First working demo**

Create a box, assign a material and place it on a floor. Render four views. Return a color preview and object IDs. Let the agent adjust the framing, animate a full turn and export an animated GLB. Keep one scene alive from the first command through export.

**Implementation instructions**

1. Save the supplied design and two JSON files. Treat examples as proposed contracts. If a choice is ambiguous, record the assumption and keep the Rust, CLI, Python and MCP behavior consistent.

2. Follow the six stages in the design. Start by implementing the scene graph and JSON-lines process. Add a runnable example and tests for every stage. Keep building through the stages while checks pass. Record blockers and continue independent work.

3. Use cargo fmt --check, cargo test --workspace and cargo clippy --workspace --all-targets. Document setup, command examples, dependency licenses and any GPU requirements. Report skipped checks explicitly.

4. Start the benchmark harness with the first milestone. Optimize after profiling. Report measured results, machine details and verification failures separately from targets. Do not claim speedups without valid comparisons.

**Delivery**

Provide working source, tests, examples, a README and reproducible benchmark commands. Summarize implemented features, remaining gaps and the exact commands that ran. The supplied material is a design package. It contains no working engine or measured candidate timings.

# Engineering choices
**Suggested dependencies** | **Responsibility**
Rust, Cargo, glam | Workspace, vector math, matrices and quaternions
Serde, serde_json, schemars | Typed commands, versioned JSON and generated schemas
Rayon, BLAKE3 | Independent CPU jobs and content-addressed asset caches
wgpu, WGSL, image | Offscreen GPU passes, shaders and PNG encoding
PyO3, maturin | Native Python extension and packaging
Rust MCP SDK, Tokio | Agent tools and asynchronous transport where needed
Criterion, Python | Kernel microbenchmarks and end-to-end runner

**Example scene**

```text
Car
  Body         -> BodyMesh   + RedPaint
  Wheel_FL     -> WheelMesh  + Rubber
  Wheel_FR     -> WheelMesh  + Rubber
  Wheel_BL     -> WheelMesh  + Rubber
  Wheel_BR     -> WheelMesh  + Rubber
Camera
Sun
```

Four wheels share one geometry allocation. Editing a wheel transform should update its matrix and affected bounds. No unchanged geometry should be rebuilt or uploaded again.

**Agent review loop**

Submit a batch, inspect geometry, request an image and compare visible objects with the intent. If an object is clipped, use its projected bounds to adjust the camera. If an object is missing, inspect its ID mask and visibility before changing its mesh. Request only affected views again. Export the approved revision.

**Later extensions**

Add extrusion, subdivision and richer selectors as geometry coverage grows. Consider ambient occlusion, bloom, depth of field, motion blur, reflections and eventually path tracing after the raster pipeline is reliable. Profile and compare at every stage.

Sculta also reports about 6 to 14 MB peak memory and a roughly 1.7 MB native binary, versus 223 MB and a 953 MB Blender installation in its README. Track installed size, binary size, RAM and VRAM separately.

# Interface examples
**One request for a gold product preview** · Proposed v1 JSON

```json
{
  "version": 1, "scene": "product",
  "request_id": "gold-001", "base_revision": 0,
  "ops": [
    {"op":"mesh.box","id":"body","size":[2,1,0.7]},
    {"op":"material.create","id":"gold","base_color":[1,0.766,0.336,1],
     "metallic":1,"roughness":0.2},
    {"op":"node.create","id":"product","mesh":"body","material":"gold"},
    {"op":"light.directional","id":"sun","direction":[-1,-2,-1],
     "lux":12000,"shadows":true},
    {"op":"camera.look_at","id":"camera","eye":[3,2,4],
     "target":[0,0,0],"vertical_fov_deg":35}
  ],
  "outputs":[{"kind":"render","camera":"camera","size":[1024,1024],
              "preset":"studio"}]
}
```

**Illustrative response**

```json
{
  "ok":true, "revision":1,
  "created":["body","gold","product","sun","camera"],
  "outputs":[{"ok":true,"kind":"render","artifact":"preview.png"}],
  "warnings":[]
}
```

**Textured material** · Resolve paths under the configured asset root.

```json
{
  "op":"material.create", "id":"weathered_metal",
  "base_color_texture":"metal_color.png",
  "normal_texture":"metal_normal.png",
  "roughness_texture":"metal_roughness.png",
  "metallic":0.95, "roughness":0.4
}
```

A later graph could mix an image texture and procedural noise, pass the result into a PBR surface and connect normal and roughness inputs separately.

# Animation and Python
**Rotation track** · Apply to the product node in the gold preview.

```json
{
  "op":"track.set", "node":"product", "path":"rotation",
  "interpolation":"slerp",
  "keys":[
    [0,[0,0,0,1]],
    [30,[0,0.7071,0,0.7071]],
    [60,[0,1,0,0]]
  ]
}
```

**Proposed Python convenience API** · Build on the same typed commands.

```python
from engine3d import Scene

scene = Scene()
car = scene.box(name="car", size=(4, 1.5, 2))
car.material(color="#FF2020", metallic=0.8, roughness=0.2)
scene.sun(direction=(-1, -2, -1))
scene.camera(position=(7, 4, 7), target=car)
car.keyframe(0, position=(0, 0, 0))
car.keyframe(120, position=(10, 0, 0))
scene.render("preview.png")
scene.render_frames(0, 120, output="frames/")
scene.export("car.glb")
```

**Batch scheduling** · Example overlap for four frames

```text
             Step 1    Step 2    Step 3    Step 4    Step 5    Step 6
CPU prepare  Frame 1   Frame 2   Frame 3   Frame 4
GPU render             Frame 1   Frame 2   Frame 3   Frame 4
PNG encode                       Frame 1   Frame 2   Frame 3   Frame 4
```

**Using the fixtures**

Run turntable.json in a new product scene at revision zero. Its camera stays fixed while the case rotates. To inspect four angles of a stationary asset, place four separate cameras around it instead. benchmarks.json describes the runner configuration and test cases. Do not submit it to the scene command endpoint.

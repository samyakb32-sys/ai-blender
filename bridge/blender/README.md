# Blender bridge

`engine3d_bridge.py` moves scenes between engine3d and Blender as GLB plus a small JSON
sidecar. It runs inside Blender, uses only `bpy` and Blender's bundled glTF add-on, and does
not import engine3d. Blender is optional: nothing else in the repository needs it.

Tested with Blender 4.0.2 (the Ubuntu 24.04 package; its glTF importer also needs
`python3-numpy` there).

## Use

```bash
# engine3d -> Blender. Export with the sidecar:
#   {"kind":"export","format":"glb","path":"s.glb","sidecar":true}
# writes s.glb and s.sidecar.json under --out.
blender -b --factory-startup --python engine3d_bridge.py -- import out/s.glb --save s.blend

# Blender -> engine3d: writes s2.glb and s2.sidecar.json.
blender -b s.blend --python engine3d_bridge.py -- export s2.glb

# A JSON report (objects, parents, Y-up world positions, materials, evaluated
# world bounds per frame, bones, actions), for checks:
blender -b s.blend --python engine3d_bridge.py -- report r.json --frames 0,15,30
```

`import` and `export` also take `--report R`. `import` finds `<stem>.sidecar.json` next to
the GLB on its own, or takes `--sidecar PATH`. Each command prints `ENGINE3D_BRIDGE_OK` and
its warnings, and exits non-zero on failure. From another bpy script: `import
engine3d_bridge as e3; e3.import_glb(path)`, `e3.export_glb(path)`, `e3.report(frames)`.

Back in engine3d:

```json
{"op":"scene.import","path":"s2.glb","sidecar_path":"s2.sidecar.json"}
```

or pass the sidecar object inline as `"sidecar"`. Imported nodes and skins then keep their
engine IDs. engine3d warns if the sidecar's frame rate differs from the scene's or its unit
scale is not 1, and repeats the writer's `dropped` list as warnings.

## Sidecar

```json
{"engine3d_sidecar": 1, "generator": "engine3d 0.1.0", "units": "m", "unit_scale": 1.0,
 "fps": [30, 1], "frame_range": [0, 30], "rest_is_bind_pose": true,
 "nodes": [{"gltf_node": 0, "id": "base", "parent": null, "kind": "node"},
           {"gltf_node": 1, "id": "shoulder", "parent": "base", "kind": "node", "joint": true}],
 "skins": [{"gltf_skin": 0, "id": "arm_skin"}],
 "materials": [{"gltf_material": 0, "id": "painted"}],
 "dropped": [], "scene_hash": "..."}
```

It carries what the GLB cannot:

| Field | Why |
|---|---|
| `nodes[].id`, `skins[].id` | Stable IDs. Blender renames on collisions (`.001`) and caps names at 63 bytes; the bridge stores the ID in each object's or bone's `engine3d_id` custom property. |
| `nodes[].parent` | Blender's importer re-parents scene roots under the armature when a skin's joints include a root; the bridge restores the original parents of plain nodes. |
| `fps`, `frame_range` | Blender's importer converts key times with the scene's current frame rate (24 by default), so the bridge sets it first. |
| `unit_scale` | glTF is always metres; Blender's `scale_length` is recorded. |
| `rest_is_bind_pose` | True while the joints rest where they were when the mesh was bound. Then the importer's bind-pose mode is `guess_original_bind_pose = False`, so bones sit at the real joint positions; a rig posed since (moved joints, `constraint.reach`) is bound in its first pose. |
| `nodes[].area` | `size` and `lumens` of an area light, which glTF can only hold as a wide spot; the bridge turns it back into a Blender area light. |
| `dropped` | What the writer could not carry: Blender modifiers (applied), constraints (baked), shape keys, curves (converted). |

## Known differences

- A round trip through Blender adds one node: the armature object, named `<skin id>_rig`.
  engine3d has no armature object; its joints are plain nodes.
- Blender interpolates imported quaternion keys component by component, not by slerp.
  Between sparse keys the pose differs slightly from glTF's (about 1.6e-4 in the quaternion
  at the midpoint of a 90-degree, two-key bend). Dense keys hide this.
- Blender's bone axes differ from the glTF joint axes by a constant correction. It cancels
  out in world-space positions and bounds, which is what the tests compare.
- Area lights go to Blender but not back: Blender's exporter leaves them out, and the bridge
  lists them in `dropped`.

## Tests

```bash
pytest bridge/blender/tests          # set BLENDER_BIN if blender is not on PATH
```

Four tests: area lights, engine3d to Blender, Blender to engine3d (a scene built natively in bpy:
`tests/native_scene.py`), and engine3d to Blender to engine3d. The scene has a transformed
parent, a child with an image texture, and a two-joint skinned arm whose elbow bends 90
degrees. The tests compare hierarchy, IDs, the texture, and the deformed world bounds at
frames 0, 15 and 30 within 2e-4 m. They skip without Blender; with `E3_REQUIRE_BLENDER=1` a
missing Blender is a failure. They use `target/release/engine3d` or `ENGINE3D_BIN`.

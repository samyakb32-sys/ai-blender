# Examples

Run any file with `target/release/engine3d apply <file> --out out/`; one JSON response
is printed per request.

| File | Shows |
|---|---|
| `stage1_instances.jsonl` | Two instances of one mesh, a move, a rejected parent cycle (whole batch discarded, `PARENT_CYCLE` at `/ops/1/parent`), undo and redo with matching scene hashes, GLB export |
| `stage3_studio.jsonl` | Inline PNG texture on a floor, copper box, shadowing key light, four cameras with colour + object-ID passes; then a roughness-only edit (`mesh_uploads: 0`, shadow map reused) at a pinned `exposure_ev100`; then shadows off with the `flat` preset. Needs a GPU or lavapipe |
| `../docs/design/turntable.json` | The design's target request: material, floor, sun, camera, full-turn rotation track, inspect + export (add a `render` output to see it) |

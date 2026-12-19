# Examples

Run any file with `target/release/engine3d apply <file> --out out/`; one JSON response
is printed per request.

| File | Shows |
|---|---|
| `stage1_instances.jsonl` | Two instances of one mesh, a move, a rejected parent cycle (whole batch discarded, `PARENT_CYCLE` at `/ops/1/parent`), undo and redo with matching scene hashes, GLB export |
| `../docs/design/turntable.json` | The design's target request: material, floor, sun, camera, full-turn rotation track, inspect + export (render needs stage 2) |

# Examples

Run any file with `target/release/engine3d apply <file> --out out/`; one JSON response
is printed per request.

| File | Shows |
|---|---|
| `stage1_instances.jsonl` | Two instances of one mesh, a move, a rejected parent cycle (whole batch discarded, `PARENT_CYCLE` at `/ops/1/parent`), undo and redo with matching scene hashes, GLB export |
| `stage3_studio.jsonl` | Inline PNG texture on a floor, copper box, shadowing key light, four cameras with colour + object-ID passes; then a roughness-only edit (`mesh_uploads: 0`, shadow map reused) at a pinned `exposure_ev100`; then shadows off with the `flat` preset. Needs a GPU or lavapipe |
| `stage4_plate.jsonl` | The 20-hole plate (one `mesh.boolean` with a grid-patterned cylinder; inspect shows `genus: 20` and the exact volume), a box rounded along its `top` edges, a chamfered peg rim (`between: [top, side]`), a radial `node.pattern` of six knobs, a rejected selector (`UNKNOWN_TAG`, listing the tags that exist), an inline OBJ import at `scale: 0.1`, GLB export. No GPU needed |
| `stage5_arm.jsonl` | A two-joint arm: ringed cylinder, `skin.create` with envelope weights, elbow bend track, inspect at the halfway frame, a rejected joint delete (`IN_USE`), colour + object-ID renders at frames 0/15/30 (the shadow bends too), animated GLB export and re-import. Run with `--out out/ --assets out/` so the re-import finds `arm.glb`. Needs a GPU or lavapipe |
| `stage6_mcp.jsonl` | An MCP session, not a request file: run it with `target/release/engine3d mcp --out out/ < examples/stage6_mcp.jsonl`. Handshake, `tools/list`, a scene whose camera is too close (the `render` result reports the box `clipped`, with a 128 px inline preview), a dolly out and a clean re-render, `inspect`, a typo'd node ID returned as an `isError` result (`UNKNOWN_NODE`, with `bx` → `box` as a candidate), GLB export with the Blender sidecar, and the request schema as a resource. Needs a GPU or lavapipe |
| `constraints_dining.jsonl` | A lamp and a book kept on a table by `constraint.rest` (the book with `slide`), before and after one `node.update` moves, widens and thickens the table; inspect shows the solved positions and each constraint as `satisfied`; a rejected table delete (`IN_USE`, with the `constraint.delete` hint); an animated table and a GLB with the lamp's motion baked. Needs a GPU or lavapipe |
| `constraints_rules.jsonl` | The other translation rules in one shop scene: a shelf held 0.5 m above a cabinet (`align`), a lamp resting on it with `slide` and its `mirror` twin, a marble kept `inside` a hidden play area, and a tag `attach`ed to a crate's front. After the cabinet grows and the crate and area move, every rule still holds; a margin too big to fit is rejected (`CONSTRAINT_UNREACHABLE` at `/ops/0/margin`). Needs a GPU or lavapipe |
| `../docs/design/turntable.json` | The design's target request: material, floor, sun, camera, full-turn rotation track, inspect + export (add a `render` output to see it) |

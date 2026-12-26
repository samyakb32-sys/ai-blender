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
| `constraints_orientation.jsonl` | Rotation rules in a cafe: three chairs rest on the floor (`slide`) and `yaw` to face the table, a lamp head `look_at`s a ball, and a post is `attach`ed to a ramp and kept `upright` to it. After the table, ball and ramp move, every rule still holds (each constraint reports `satisfied`); adding a `rest` to the aimed lamp head is rejected (`CONSTRAINT_CYCLE`). Needs a GPU or lavapipe |
| `constraints_groups.jsonl` | Group rules: six chairs `circle` a table and each `yaw`s to face it; six books of different widths stand in a `line` on a cabinet shelf. After the table moves and grows (with a larger radius), the cabinet moves and one book doubles in width, the ring and row still hold and `check` is clean; a repeated row member is rejected (`INVALID_VALUE` at `/ops/0/nodes/2`). Needs a GPU or lavapipe |
| `constraints_cameras.jsonl` | A toy car drives across a stage; a chase camera keeps it framed (`constraint.frame`) and a spot light follows it (`constraint.look_at` with `light`). Renders frames 0, 15 and 30 from the chase and a fixed wide camera, inspects the solved views at frame 15, exports a GLB with baked camera and spot channels; a narrow render warns `CONSTRAINT_ASPECT`, and aiming the directional sun is rejected (`WRONG_KIND`). Needs a GPU or lavapipe |
| `area_lights.jsonl` | A still life lit by a window and a narrow strip (`light.area`), the strip aimed by `constraint.look_at`: soft shadows, both lights mirrored in steel, GLB with sidecar |
| `glass.jsonl` | Bottle, vase, a tumbler with a drink, frosted pane, glass, chrome and brass balls: traced glass and reflections, tinted shadows, GLB with glass |
| `painted_fox.jsonl` | A fox whose colours are part of its sculpt (`color` and `paint` on parts), two suns that both cast shadows, berries counted through a glass jar (`pixels_through_glass`), and `render.settings` that later renders use; then `mesh.delete`. Needs a GPU or lavapipe |
| `smooth_shapes.jsonl` | `mesh.lathe`, `mesh.tube`, `mesh.sculpt` and `mesh.subdivide`: vases, cables and an animal |
| `bevel_after_boolean.jsonl` | Round edges on a part after its holes are cut, the rims of the holes included |
| `cafe.jsonl` | A cafe front of extruded walls and letters, brick and plank patterns, terrain and scattered trees; one rejected request |
| `gears.jsonl` | Two meshing gears from `mesh.extrude`, as an animated GIF; one rejected request |
| `physics.jsonl` | A wrecking ball through a brick wall (`physics.simulate`), fruit that settles in a bowl, a tablecloth (`mesh.drape`) |
| `modify.jsonl` | Six objects made of plain boxes, balls, planes and rings with `mesh.modify`: twisted vase, tower with windows, cage, bent arch, stone, ring of rings; one rejected request |
| `cuts.jsonl` | `mesh.modify` with a plane, a hand and a path: a ball cut open, letters round an arch, a bird pulled out of a ball, a bar along a coil; a cut that leaves nothing is rejected |
| `formulas.jsonl` | `mesh.formula`: a lattice ball, a coloured knot, a sea shell, ripples and drops that melt together, and 300 cubes that move by `node.pattern` with `"kind":"formula"`; a solid that is nowhere is rejected |
| `animate.jsonl` | `value.animate`: evening falls, windows light up and a porch lamp flickers on; a candle wavers while four balls move with four easings; a light has no `brightness` |
| `night.jsonl` | `light.moon`: a house with lit windows by full moon, and at dusk with a crescent and the first stars; a full moon and a fire mirrored in a lake; a moon that is more than full is rejected |
| `screens.jsonl` | Pictures that move: a galloping dog is filmed as a GIF, which then plays on a TV over a brick wall; a conveyor belt scrolls under its parcels and arrows run along a sign; a picture that repeats 0 times is rejected. Its assets folder is its output folder. GIF, GLB |
| `flat.jsonl` | Views without perspective: a furnished room as a floor plan (walls cut at 1.4 m, drawn as a cartoon) and as an isometric picture with one wall taken away, the front and side of a house, and a 360° picture from the middle of the room; a cut beyond the house is rejected |
| `unwrap.jsonl` | Things painted all around: a cereal box, a mug and a paper house are laid out flat, painted with drawings made to their layout, and the sheet the house folds from lies beside it; the layouts are written as SVG; one picture per part and a repeating one at once is rejected |
| `landscape.jsonl` | Under drifting clouds that shade the land, and in haze: a mountain valley with a road, a driving car, a house and 1500 trees that keep off them, and an island in the sea; two pictures, one GIF, one refused place |
| `lake.jsonl` | A mountain lake that mirrors woods, clouds and a sailing boat, with a river running into it, a road that crosses the river, a house and a meadow with grass; one picture, one refused lake |
| `meadow.jsonl` | A meadow with flowers in the wind, thick before the camera and thin far away, that keeps off a path and a barn, with a cow and trees; one picture, one GIF, one refused number of blades |
| `beach.jsonl` | Waves break on the beach of an island with palms and run up the sand, a sailing boat goes past with its wake; one GIF, one picture, one land that is named by its mesh |
| `ocean.jsonl` | Two sailing boats and a buoy ride the waves of a fresh wind, with white caps; a clip that starts again without a jump, one picture, one refused height |
| `low_poly.jsonl` | A low-poly landscape whose every facet shows, and one ball shaded three ways; one picture, one refused angle |
| `faces.jsonl` | `materials` by face tag: a bowl with gold inside, a bottle with label and cap, a beach ball, letters with red sides, a pencil, each one node; a tag that no face has is rejected |
| `wave.jsonl` | A wave breaks on rocks with spray and foam (`mesh.liquid` with `foam`), as a GIF; rain that splashes on a table (`splash`); foam without motion is rejected |
| `water.jsonl` | Water poured into a glass (`mesh.liquid`), as a GIF |
| `floating.jsonl` | Ice cubes in a glass of tea, toys that float in a tank and a stone that sinks (`mesh.liquid` with `floats`); one rejected request |
| `breaking.jsonl` | A ball that knocks a hole in a wall, a vase that shatters on the floor and a window hit by a stone (`node.break`, `physics.simulate` with `strength`); one rejected request |
| `soft.jsonl` | A jelly, a rubber ball and a steel ball on a cushion (`physics.simulate` with `soft`); one rejected request |
| `materials.jsonl` | Rust on edges, moss on top of a rock, glowing cracks and a brick floor, all by formula (`material.nodes`), with a GLB |
| `hair.jsonl` | A furry animal on a lawn in the wind (`mesh.hair`), a still and a GIF; one rejected request |
| `fire.jsonl` | A campfire at night, still and GIF (`volume.smoke`), sun shafts in a hazy hall and a cloud (`volume.create`); one rejected request |
| `particles.jsonl` | Sparks from a grinder, a cabin in the snow, a burst of confetti (`mesh.particles`); one rejected request |
| `camera.jsonl` | Depth of field, motion blur and a camera that flies along keys (`camera.move`); one rejected render |
| `follow.jsonl` | A camera that goes along behind a man who walks between columns (`camera.move` with `follow`), as a GIF; `follow` together with `orbit` is rejected |
| `scripts.jsonl` | "Hello world" in Hindi as gold letters, eight more Indian scripts, Arabic and Hebrew, and a film with a Hindi title; Chinese without a font is rejected |
| `trees.jsonl` | An autumn park in the wind with a wood of firs behind it, and all seven kinds of `mesh.tree`; only the leaves of a bare tree are rejected. GIF, GLB |
| `see_through.jsonl` | A ghost that comes through a wall and fades (`node.fade`), as a GIF; glass, tea and a ruby that colour with depth (`attenuation_color`), a glowing card with soft edges; holes and blending at once are rejected |
| `along.jsonl` | A car on a coast road with a camera behind it and one coming towards it, a toy train on a loop; a picture frame without its own `up` is rejected. GIF, GLB |
| `grade.jsonl` | The café in black and white, faded, in orange and teal, and in a grade of its own (`grade`); too much contrast is rejected |
| `cartoon.jsonl` | A woman and a dog walk through a meadow, as a cartoon (GIF), in ink, in pencil and as a poster with thick violet lines (`drawn`); an unknown style is rejected |
| `finishes.jsonl` | A lacquered toy car, a velvet cushion, a jade rabbit and a burning wax candle on a varnished table (`coat`, `sheen`, `subsurface`), exported as GLB, FBX and USDZ; light travelling 3 m under a surface is rejected. PNG |
| `animals.jsonl` | Six ready-made animals (`animal.create`) gallop, trot, walk and sit in a meadow, as a GIF; a dog sits, a cat lies and a horse stands, exported as GLB; close portraits of all six; a horse that should sit is rejected |
| `models.jsonl` | `model.create`: a street at dusk (house, shop, flats, towers, lamps) with a taxi that drives by, as a GIF; a furnished room with someone on the sofa, exported as GLB and checked; a tower without floors is rejected |
| `logos.jsonl` | `model.svg`: a badge from an SVG file and two icons written in the request, as solids in their colours, also as a GLB; an empty drawing is rejected |
| `decals.jsonl` | `node.decal`: stripes and numbers on a car, an emblem on a T-shirt that walks and a flag that blows, a stencil on a crate, a label round a bottle; aiming past the crate is rejected |
| `bake.jsonl` | `node.bake`: a car and a walking, talking person, each beside its double baked into one light mesh with one set of pictures; the person as GLB; pictures too large are rejected |
| `scans.jsonl` | `mesh.import` of a coloured PLY scan and of a 3MF print file in inches with parts made of parts; a cloud of points without faces is rejected (needs `--assets examples/assets`) |
| `layers.jsonl` | One view as a picture and as `base_color`, `normal`, `surface`, `depth` and `object_id`, for work in other programs; an unknown pass is rejected |
| `speak.jsonl` | `character.speak`: a woman and a dog talk, in English and Hindi, as a film with made voices (`say`) and subtitles; saying nothing is rejected |
| `photo.jsonl` | Three objects by the sea and in a street, lit by a real photo (HDRI); a missing photo is rejected. Run with `--assets examples` |
| `cloth.jsonl` | Cloth in motion: a flag in the wind, a ball through a curtain |
| `hero.jsonl` | People push things: a woman in a cape runs through a wall of boxes, as a GIF; a blanket falls over someone who sits; a skinned mesh that should fall is rejected |
| `sky.jsonl` | The same hills under two suns: `light.sun` and `preset: "sky"` |
| `character.jsonl` | A character sculpted, rigged and animated in one request: feet planted and hands placed by `constraint.reach`, a smile, a blink and an open mouth from `mesh.shapes`; a misspelt shape name is rejected with the right one as candidate. GIF and GLB |
| `walk.jsonl` | The same character sits, runs, jumps over a crate, climbs a podium, cheers and waves: one `character.move` with six steps; a walk at running speed is rejected. GIF and GLB |
| `people.jsonl` | Four ready-made people, one `character.create` each: a woman in a dress, a bearded man, a waving boy and an old lady who sits on a bench, with smiles and a blink; trousers with a dress are rejected. Two pictures and a GLB |
| `portrait.jsonl` | Four people from close by at `quality: "high"`, each with two soft lamps: single hairs, a beard, drawn irises, skin that light goes into |
| `swing.jsonl` | Two women run and jump, their hair, dress and long skirt fly and settle by themselves; a lantern on a chain in the wind; a character without hair is rejected. GIF, animated GLB |
| `carry.jsonl` | A woman takes a cup from one table to another; a man lifts a box off the floor with both hands and sets it down further on; a place out of reach is rejected. GIF, animated GLB |
| `dance.jsonl` | One motion recording (`assets/dance.bvh`) danced by a woman, a tall man and a boy; a part of it that is not there is rejected. GIF |
| `film.jsonl` | The walk as a film of six shots: title, dissolve, slow-motion jump with motion blur, close-up of the feet on the stairs, subtitle and end card, with music from notes, birds, a whoosh and a step sound at every footfall. One `film` output; a dissolve in the first shot is rejected. MP4, WAV and a sheet of the shots; takes about a minute without a graphics card |
| `printing.jsonl` | A waving person as files for 3D printers and plain shapes: STL as one closed body 120 mm high, 3MF with colours, OBJ and PLY; a size of 0 is rejected |
| `cutout.jsonl` | A sitting dog and a glass bowl as PNGs with alpha: once with its shadow on nothing, once as a cartoon sticker; a galloping dog as a see-through animated PNG and GIF; a see-through video is rejected |
| `lantern.jsonl` | A tin lantern with stars cut out by an SVG throws them on the wall and floor at night; an animated PNG and a GIF in one output are rejected |
| `joints.jsonl` | A buggy with sprung hubs and driven wheels crosses logs, pushes through swing doors that close again and passes a gate that a motor lifts; a motor on a rope is rejected. GIF |
| `ropes.jsonl` | A woman walks a dog on a leash past a tyre swing on a rope, a sign on chains and a weight on a coil spring; a spring with a length of its own is rejected. GIF |
| `final.jsonl` | Coloured glass, a glass ball and a gold ring under a low lamp with fairy lights behind, at `quality: "final"`: light gathered by the glass, a real lens; `samples` without `final` is rejected |
| `exchange.jsonl` | A waving toy robot (skins, shape keys, glass, a baked texture) written as GLB, FBX, USDZ, USDA and OBJ, then read back from three of them side by side, and from the OBJ with its materials; a sidecar for FBX is rejected |
| `reading_corner.py` | A finished room from one Python script and one request: armchair, bookcase, lamp, rug, window, plant and a sleeping cat, made of primitives, round bevels, booleans, generated OBJ cloth and leaves, and numpy textures. Shelved books are placed by `line` and `align`, table items by `rest`. Night lighting (`preset: none`, 4 lights), four views and a GLB; fails if `check` warns about anything but joints that overlap on purpose. Needs the Python wheel, numpy, pillow and a GPU or lavapipe; `--draft` renders small and fast |
| `../docs/design/turntable.json` | The design's target request: material, floor, sun, camera, full-turn rotation track, inspect + export (add a `render` output to see it) |

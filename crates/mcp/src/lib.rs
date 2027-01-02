//! Model Context Protocol server for engine3d.
//!
//! A small synchronous JSON-RPC 2.0 loop over stdio (one message per line), as decided in
//! docs/design/REVIEW.md A3: the server is strictly sequential, so it needs no async
//! runtime. It hosts the same [`Runtime`] as the CLI and the Python module, so sessions
//! (scenes) persist across tool calls.
//!
//! Tools (the design's four):
//! - `apply`: one transaction (ops plus optional outputs), exactly the request protocol.
//! - `inspect`: bounds, hierarchy and topology of selected nodes at an optional frame.
//! - `render`: cameras x frames; returns the per-image framing report (projected bounds,
//!   visible pixels, clipping) as JSON, small inline PNG previews, and artifact IDs for
//!   the full-resolution colour, depth and object-ID images.
//! - `artifact`: fetch a stored image or export by ID (image content for PNGs, an
//!   embedded resource otherwise), optionally writing it under the output root.
//!
//! Resources: `engine3d://schema/request` and `engine3d://schema/response` (JSON Schema).
//!
//! Results are brief by default (`detail: "brief"`, REVIEW.md A5): the same JSON as the
//! protocol minus renderer diagnostics, timings, byte counts, empty fields and float
//! noise, with 12-hex-digit artifact handles and scene hashes. `detail: "full"` returns
//! the protocol response unchanged. Clients that negotiate 2025-06-18 also get the result
//! as `structuredContent`, matching each tool's `outputSchema` (REVIEW.md A3).

use base64::Engine as _;
use engine3d_runtime::Runtime;
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

/// MCP protocol revisions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// Default longest edge of inline previews, in pixels.
pub const PREVIEW_EDGE: u32 = 256;
/// At most this many previews per tool result.
pub const MAX_PREVIEWS: usize = 8;

const RPC_PARSE: i64 = -32700;
const RPC_INVALID: i64 = -32600;
const RPC_METHOD: i64 = -32601;
const RPC_PARAMS: i64 = -32602;

/// First protocol revision with `structuredContent` and `outputSchema`.
const STRUCTURED_SINCE: &str = "2025-06-18";

/// Hex digits kept in brief artifact handles and scene hashes.
const SHORT_HEX: usize = 12;

pub struct McpServer {
    rt: Arc<Runtime>,
    /// Negotiated protocol revision (the newest until `initialize`).
    version: Mutex<&'static str>,
    /// Where a person can watch, if anywhere.
    studio: Option<String>,
}

impl McpServer {
    /// For a runtime of its own, or one that others use too (`Arc`).
    pub fn new(rt: impl Into<Arc<Runtime>>) -> Self {
        Self {
            rt: rt.into(),
            version: Mutex::new(PROTOCOL_VERSIONS[0]),
            studio: None,
        }
    }

    /// Lets the agent know the address of the window its user can watch and change the scene in.
    pub fn with_studio(mut self, address: Option<String>) -> Self {
        self.studio = address;
        self
    }

    /// Whether results carry `structuredContent` (the client speaks 2025-06-18 or later).
    fn structured(&self) -> bool {
        *self.version.lock().unwrap_or_else(|e| e.into_inner()) >= STRUCTURED_SINCE
    }

    pub fn runtime(&self) -> &Runtime {
        &self.rt
    }

    /// Serve newline-delimited JSON-RPC until `input` ends.
    pub fn serve(&self, mut input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            if input.read_until(b'\n', &mut bytes)? == 0 {
                return Ok(());
            }
            // Bad UTF-8 becomes a parse or value error for that line, not the end of the server.
            let line = String::from_utf8_lossy(&bytes);
            if line.trim().is_empty() {
                continue;
            }
            if let Some(reply) = self.handle_line(&line) {
                writeln!(output, "{reply}")?;
                output.flush()?;
            }
        }
    }

    /// Handle one line; `None` for notifications (no reply).
    pub fn handle_line(&self, line: &str) -> Option<Value> {
        match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> =
                    batch.into_iter().filter_map(|m| self.handle(m)).collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            Ok(msg) => self.handle(msg),
            Err(e) => Some(rpc_error(
                Value::Null,
                RPC_PARSE,
                &format!("parse error: {e}"),
            )),
        }
    }

    /// Handle one JSON-RPC message; `None` for notifications and responses.
    pub fn handle(&self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            // A response to something we never send, or garbage.
            return id.map(|id| rpc_error(id, RPC_INVALID, "expected a request with `method`"));
        };
        let id = id?; // notification: no reply
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => self.call(&params),
            "resources/list" => Ok(json!({"resources": [
                {"uri": "engine3d://schema/request", "name": "request schema", "mimeType": "application/json",
                 "description": "JSON Schema of the transaction protocol (every op and output)."},
                {"uri": "engine3d://schema/response", "name": "response schema", "mimeType": "application/json",
                 "description": "JSON Schema of responses."}
            ]})),
            "resources/read" => read_resource(&params),
            _ => Err((RPC_METHOD, format!("method '{method}' not found"))),
        };
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, m)) => rpc_error(id, code, &m),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let asked = params["protocolVersion"].as_str().unwrap_or_default();
        let version = PROTOCOL_VERSIONS
            .iter()
            .find(|v| **v == asked)
            .unwrap_or(&PROTOCOL_VERSIONS[0]);
        *self.version.lock().unwrap_or_else(|e| e.into_inner()) = version;
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {}, "resources": {}},
            "serverInfo": {"name": "engine3d", "version": engine3d_runtime::ENGINE_VERSION},
            "instructions": match &self.studio {
                Some(at) => format!(
                    "{INSTRUCTIONS}\n\nThe user can watch the scene live and change it at {at}: give them \
                     that address once, when there is something to see. They may have changed the \
                     scene since your last call."
                ),
                None => INSTRUCTIONS.to_owned(),
            },
        })
    }

    fn call(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params["name"].as_str().unwrap_or_default();
        let args = match &params["arguments"] {
            Value::Null => Map::new(),
            Value::Object(m) => m.clone(),
            _ => return Err((RPC_PARAMS, "`arguments` must be an object".into())),
        };
        match name {
            "apply" => Ok(self.tool_apply(args)),
            "inspect" => Ok(self.tool_inspect(args)),
            "render" => Ok(self.tool_render(args)),
            "artifact" => Ok(self.tool_artifact(&args)),
            _ => Err((
                RPC_PARAMS,
                format!("unknown tool '{name}' (apply, inspect, render, artifact)"),
            )),
        }
    }

    fn run(&self, req: Value) -> Value {
        serde_json::to_value(self.rt.apply_value(req)).unwrap_or_default()
    }

    fn tool_apply(&self, mut args: Map<String, Value>) -> Value {
        args.entry("version").or_insert(json!(1));
        args.entry("scene").or_insert(json!("default"));
        let preview = take_preview(&mut args);
        let detail = match take_detail(&mut args) {
            Ok(d) => d,
            Err(e) => return self.error_result(&e),
        };
        let resp = self.run(Value::Object(args));
        let images = self.previews(&resp["outputs"], preview);
        self.result(&resp, is_failure(&resp), images, detail)
    }

    fn tool_inspect(&self, mut args: Map<String, Value>) -> Value {
        let scene = args.remove("scene").unwrap_or(json!("default"));
        let detail = match take_detail(&mut args) {
            Ok(d) => d,
            Err(e) => return self.error_result(&e),
        };
        let mut out = json!({"kind": "inspect"});
        for k in ["nodes", "frame", "heights"] {
            if let Some(v) = args.remove(k) {
                out[k] = v;
            }
        }
        if let Some(k) = args.keys().next() {
            return self.error_result(&format!(
                "unknown argument '{k}' (scene, nodes, frame, heights, detail)"
            ));
        }
        let resp = self.run(json!({"version": 1, "scene": scene, "outputs": [out]}));
        if !resp["ok"].as_bool().unwrap_or(false) {
            return self.result(&resp, true, vec![], detail);
        }
        let o = &resp["outputs"][0];
        let body = if o["ok"] == true {
            o["inspect"].clone()
        } else {
            o.clone()
        };
        self.result(&body, o["ok"] != true, vec![], detail)
    }

    fn tool_render(&self, mut args: Map<String, Value>) -> Value {
        let scene = args.remove("scene").unwrap_or(json!("default"));
        let preview = take_preview(&mut args);
        let detail = match take_detail(&mut args) {
            Ok(d) => d,
            Err(e) => return self.error_result(&e),
        };
        let mut out = Map::new();
        out.insert("kind".into(), json!("render"));
        out.extend(args);
        let resp = self.run(json!({"version": 1, "scene": scene, "outputs": [Value::Object(out)]}));
        if !resp["ok"].as_bool().unwrap_or(false) {
            return self.result(&resp, true, vec![], detail);
        }
        let o = &resp["outputs"][0];
        let images = self.previews(&resp["outputs"], preview);
        let mut body = o.clone();
        body["revision"] = resp["revision"].clone();
        self.result(&body, o["ok"] != true, images, detail)
    }

    fn tool_artifact(&self, args: &Map<String, Value>) -> Value {
        let Some(id) = args.get("id").and_then(Value::as_str) else {
            return self.error_result("`id` is required");
        };
        let Some(a) = self.rt.artifact(id) else {
            return self.error_result(&format!(
                "no artifact '{id}' (it may have been evicted; render or export again)"
            ));
        };
        let id = a.id.as_str(); // full ID, also when a short handle was given
        if let Some(rel) = args.get("path").and_then(Value::as_str) {
            return match self
                .rt
                .resolve_output(rel)
                .map_err(|e| e.message)
                .and_then(|p| {
                    p.parent()
                        .map_or(Ok(()), std::fs::create_dir_all)
                        .and_then(|_| std::fs::write(&p, a.bytes.as_slice()))
                        .map(|_| p)
                        .map_err(|e| e.to_string())
                }) {
                Ok(p) => self.result(
                    &json!({"id": id, "path": p.display().to_string(), "bytes": a.bytes.len()}),
                    false,
                    vec![],
                    Detail::Full,
                ),
                Err(e) => self.error_result(&e),
            };
        }
        let meta = json!({"id": id, "mime": a.mime, "bytes": a.bytes.len()});
        if a.mime == "image/png" {
            let max = args
                .get("max_edge")
                .and_then(Value::as_u64)
                .map(|v| v.min(u32::MAX as u64) as u32);
            let png = match max {
                Some(m) if m > 0 => downscale_png(&a.bytes, m).unwrap_or_else(|| a.bytes.to_vec()),
                _ => a.bytes.to_vec(),
            };
            return self.result(&meta, false, vec![image(&png)], Detail::Full);
        }
        let blob = json!({"type": "resource", "resource": {
            "uri": format!("engine3d://artifact/{id}"),
            "mimeType": a.mime,
            "blob": base64::engine::general_purpose::STANDARD.encode(a.bytes.as_slice()),
        }});
        self.result(&meta, false, vec![blob], Detail::Full)
    }

    /// A tool result: the body as JSON text (brief or full), then `extra` content
    /// (previews, blobs); with 2025-06-18 clients also `structuredContent`.
    fn result(&self, body: &Value, is_error: bool, extra: Vec<Value>, detail: Detail) -> Value {
        let body = match detail {
            Detail::Brief => brief(body),
            Detail::Full => body.clone(),
        };
        let mut content = vec![text(&body)];
        content.extend(extra);
        let mut r = json!({"content": content});
        if self.structured() {
            r["structuredContent"] = body;
        }
        if is_error {
            r["isError"] = json!(true);
        }
        r
    }

    fn error_result(&self, message: &str) -> Value {
        self.result(
            &json!({"ok": false, "error": {"code": "INVALID_ARGUMENT", "message": message}}),
            true,
            vec![],
            Detail::Full,
        )
    }

    /// Inline previews of the colour images among `outputs`.
    fn previews(&self, outputs: &Value, edge: u32) -> Vec<Value> {
        if edge == 0 {
            return vec![];
        }
        let mut out = Vec::new();
        for o in outputs.as_array().into_iter().flatten() {
            for a in o["artifacts"].as_array().into_iter().flatten() {
                if a["pass"] != "color" || out.len() >= MAX_PREVIEWS {
                    continue;
                }
                let Some(art) = a["id"].as_str().and_then(|id| self.rt.artifact(id)) else {
                    continue;
                };
                if let Some(png) = downscale_png(&art.bytes, edge) {
                    out.push(image(&png));
                }
            }
        }
        out
    }
}

const INSTRUCTIONS: &str = "engine3d: a headless 3D scene engine. Scenes persist across calls \
(name them with `scene`) of this server and of `engine3d serve`; each run of `engine3d apply` on a \
command line starts empty, so give it the whole scene or a .jsonl with one request per line. Edit with `apply` (a transaction: all ops succeed or none). \
Check with `inspect` (exact world bounds, hierarchy, topology) and the `check` output \
(scene problems with fix ops). Look with `render`: \
each image reports projected_bounds [x0,y0,x1,y1] in pixels, visible_pixels and clipped \
per node, so you can fix framing by moving the camera (camera.look_at) and rendering again, or let \
camera.frame fit the camera for you. \
Units: metres, Y up, 30 fps, IDs shared across kinds. Errors carry a code, a JSON \
pointer to the bad field, a hint and close-match candidates. Results are brief by default \
(no renderer diagnostics or timings, 12-digit artifact handles, many copies as one entry \
c_1..c_299 with sums, of crowded pictures the 12 largest things in full, also_seen the names of the \
others, not_seen how many are not in it); pass detail: \"full\" for the \
whole protocol response. Full schema: resource engine3d://schema/request.";

/// Shapes agents otherwise have to guess, stated once in the `apply` description
/// Each line answers a failure or question seen in the agent suite.
pub const CONVENTIONS: &str = "Conventions: primitives are centred on their origin; sizes are full extents. \
Colours: \"#d05a28\" (as in web pages) wherever a colour is asked for, or linear RGB numbers 0..1; glow and light may go above 1. A mesh is not changed in place: make a new one under a new ID and set it with node.update (unused meshes are not exported; mesh.delete removes one). Node translation, rotation and scale are relative to parent; changing parent keeps those numbers, so the node moves unless you set them too. Rotation fields (ops, keys, operands): one of rotation [x,y,z,w], \
rotation_euler_deg [x,y,z] or rotation_axis_angle_deg [ax,ay,az,deg]. \
track.set keys: [[frame,[value...]],...], e.g. a turntable is path rotation_axis_angle_deg, \
keys [[0,[0,1,0,0]],[120,[0,1,0,360]]]. mesh.boolean base/tools: a mesh ID or \
{mesh, translation?, rotation*?, scale?, pattern?}. camera.frame aims at nodes and fits them \
in view (no eye needed; margin 0.15 = 15% padding; direction points from the subject to the camera: [0,0.5,1] is in front (+Z) and above). Without perspective: view:\"isometric\"|front|back|left|right|top|bottom; view:\"top\", cut:1.4 is a floor plan with the walls cut open at that height. mesh.cylinder stands along Y unless axis is set; top_radius:0 makes a cone. \
Other primitives: mesh.sphere, mesh.torus, mesh.plane (one-sided, faces +Y), mesh.cushion (pillow, seat pad: full size, square 0 round..1 sharp corners, default 0.6). \
Smooth shapes: mesh.lathe (profile [[radius,height],...] bottom to top, spun round Y: vases, cups with wall:0.004, shades; the wall grows inwards from the profile, floor included; with a wall one end must stay off the axis, open)\n\
- mesh.tube (path points, radius one number or one per point: cables, handles, tails; ends \"round\" (default, reach one radius past the path) or \"flat\")\n\
- mesh.rope (look rope|chain|spring; a, b: [x,y,z] or {node, at?} such as a hand and a collar; length, to: hangs, swings, blows in wind; world coordinates, node.create without a transform)\n\
- mesh.ocean (open sea or lake: wind m/s 2 calm .. 8 white caps .. 18 storm, heading_deg, to, repeat, foam -> mesh ID_foam, floats:[nodes placed as in calm water] ride it and leave wakes, shore:[land nodes] waves break on, at: near what the camera sees; world coordinates; name no material for its two nodes: they wear their own; render ground:false)\n\
- mesh.terrain (kind mountains|hills|valley|island|dunes|canyon, size, height, seed, wear, snow, level:[{at:[x,z],radius,height}] for houses, roads:[{path:[[x,z],..],width,lines:true}] -> mesh ID_road, lakes:[{at,size:[x,z],depth}], rivers:[{path from the source down, width}] -> mesh ID_water (node `water`: boats on:water, trees avoid:[water]); name no material in the node.create of land, road and water: they wear their own, with grass tufts, sand ripples, cracked rock up close; valley closed:true = mountains at its end too; then node.scatter trees with between_y, groves, avoid:[road, house, cam] (cam: its view stays clear; make the camera first); cars node.move on:road; on:\"land_node\" in model.create, character.create, animal.create, node.create, node.update, node.pattern and camera.look_at stands them on it, y is then the height above the ground: never work out heights yourself; to know them: inspect heights:{on, at:[[x,z],..]})\n\
- mesh.loft (one smooth skin through sections [{at, size:[w,h] + round 0..1, or outline:[[right,up],...], turn_deg, facing, sharp}]: bottles, hulls, car bodies, handles, square-to-round ducts; start/end flat|round|open, sheet:true for open lines; out and back down inside a cup needs facing:[0,1,0])\n\
- mesh.sweep (outline [[right,up],...] run along a path of points: roads, kerbs, lane lines with dash:[2,3], rails, mouldings, picture frames with smooth:false and up:[0,0,1])\n\
- mesh.sculpt (parts {at, radius: number or [x,y,z] half extents, rotation_euler_deg} or limbs {at, to, radius, to_radius}, melted together, carve:true removes, color on a part or the op colours it (linear RGB times base_color: use a white material), paint:true with color only colours the skin inside the part (spots, belly, eyes), mirror:\"x\" does both sides: animals, people, organic bodies in one mesh; blend = width of the soft joins in m, default half a part's radius, joins swell by up to a quarter of it, but limbs listed in a row that share a point and radius run on evenly (legs, tails); detail = grid cells along the longest side, default 64, max 256)\n\
- mesh.subdivide (rounds a mesh off; sharp keeps edges). \
part.create (a solid part in one op, best for mugs, brackets, lids, enclosures, knobs, bolts: steps:[{add:\"box\", to:[.06,.01,.04], round:.002}, {cut:\"hole\", screw:\"M4\", head:\"countersink\", from, to}, {add|cut|keep: cylinder|hex|sphere|torus|tube|extrude|lathe|text|thread|drawing {file:\"plate.dxf\", height, layers}|a mesh ID}, {round|chamfer, edges}], color; replace:true changes it), \
lightning.create (from, to, strikes:[frames]: a forked bolt or spark that lights everything around and flickers by itself; render with glow:true), \
node.deform (node, steps of bend|twist|taper|lattice|pull|move|follow: a whole object of many parts reshaped as one, e.g. a bottle with cap and label or a model.create house)\n\
- mesh.modify (id, source, steps: [{kind, ..}] one after the other, like Blender's modifiers): mirror {keep:\"+x\"}, cut {keep: \"+y\"|[x,y,z]|\"both\", at: number or point} (closed by a lid tagged cut), fill (closes openings), bridge {between:[{at, radius},{at, radius}], soft, middle, bow, path} (handle, neck or tunnel grown together with the mesh; an end can also be faces, or {at} alone for the nearest opening), quads {faces, symmetric} (retopology: a new skin of even four-sided faces that follow the form, for sculpts, scans, cut solids; joints and colours kept, UVs lost), pull {at, by, scale, reach} (like clay), brush {brush, points, size, height} (sculpting; next line), follow {axis, path} (text round an arch, tails), bend {axis, toward, deg}, twist and taper {axis, deg|scale}, lattice {grid:[3,3,3], moves:[{at:[1,2,null], by:[x,y,z], scale:[x,y,z]}]} (soft cage; null = all along that axis), shell {thickness} (hollow; walls for open meshes), wire {thickness}, extrude {faces, inset, depth, each} (windows, panels, buttons), delete {faces}, tag {faces, name}, shade {smooth_deg: 0 shows every facet (low-poly look), 180 all smooth, 40 if not set}, repeat {count, step | axis}, move {by: formula of p and n}, smooth, decimate {ratio | triangles}, remesh {detail}, weld, wrap {onto}. faces: a tag, \"all\", {facing:\"+y\"}, {where: formula > 0} or a list. One object, several materials: node.create {mesh, material, materials:{inside:\"gold\", cut:\"cream\"}} by face tag; name faces with a tag step (labels, stripes, caps; cut keep:\"both\" first for a clean edge). \
Sculpting: steps {kind:\"brush\", brush: clay|crease|inflate|flatten|smooth|pinch (a stroke through points [[x,y,z],..] near the surface, one point is a dab) or scales|pores|wrinkles|cracks|dents|lumps (all over, or along points; grain = size of one), size: half the width, height: metres out, below 0 in, strength 0..1 for flatten, smooth, pinch, mirror:\"x\", around: n}; the mesh gets finer there by itself. mesh.modify {id, node: \"smok_body\", steps} instead of source: the node wears the result and keeps its joints and face shapes (scales on a dragon that walks). \
Anything else by formula (like Geometry Nodes; the language of material.nodes, t = seconds): mesh.formula {id, let, to, and one of solid: \"smin(length(p)-0.4, box(p-vec3(0.5,0,0), vec3(0.2)), 0.1)\" (inside is below 0; box, segment, ring, smin, smax, turn_y; size = box to look in, detail), surface: \"vec3(..u..v..)\", curve: \"vec3(..u..)\" with radius, or source + move (waves, wobble, growth)}, color; with `to` it moves. Swarms, spirals, dominoes, waves of blocks: node.pattern {id, pattern:{kind:\"formula\", count, at, turn, scale: formulas of i, u = 0..1, t; to}}. \
Machines: mesh.gear {id, teeth, module (same for all that meet), kind: wheel|ring|rack, depth, spokes, bore, axis} has real teeth; two wheels stand (teeth+teeth)*module/2 apart; gears.turn {id: the driving node, rpm | turn: formula, to} turns every gear that runs in it, in one op (never key gears by hand; gears on one axle: child of the other). Anything that follows something else (Blender's drivers): motion.formula {id or list or \"lamp_*\", see: {car: \"car_node\"}, at | turn (degrees) | toward + forward | scale | opacity | weights | values: {lumens: ..}, to} with car (place), car_turn.z (degrees turned), car_gone (metres), start, t, i. Crank and piston on x: at: \"vec3(pin.x + sqrt(L^2 - pin.y^2), 0, 0)\", rod: at \"pin\", toward \"piston\", forward \"+x\". \
Flat outlines: mesh.extrude (outline [[x,y],...], holes, depth, bevel; axis:\"y\" lays it flat with points [x,z]: walls with windows, logos, gears, floor plans; smooth:true curves it), mesh.text (solid letters facing +Z, size = capital height, bevel; Hindi, other Indian scripts, Arabic and Hebrew too). mesh.polygons takes raw vertices and faces. \
mesh.displace (noise: terrain from mesh.plane with divisions 100+ and along:\"up\"; rocks from a sphere). node.scatter spreads copies of one node over another's surface (trees on terrain, pebbles: count, scale [min,max], min_distance, seed). \
Along a path: node.pattern {id, pattern:{kind:\"path\", path, spacing | count}} for fence posts, lamps, sleepers, avenues (the node's own translation is its distance from the path, +X left); node.move {id, path, speed (m/s) | to, wheels:[child nodes with their origin at the hub], steers, on:[terrain], lean:1 for bikes and planes, offset:-6 for the next carriage, laps} drives a car, train, boat or plane built facing +Z with its origin on the ground, never set such keys by hand; camera.move follow goes behind it. Give road, markings, lamps and cars the same path. \
Plants: mesh.tree {id, kind: oak|birch|pine|spruce (mountain woods)|cypress|willow|palm|bush, height, seed, leaves 0..1 (0 = winter), leaf_color (autumn [0.6,0.18,0.02], blossom [0.8,0.4,0.5]), detail (0.25 for a wood of them), wind, to} grows one mesh with colours of its own that stands on y=0: give its node a white material; never build trees from cylinders and balls. Grass: grass.create {id, on: ground node, view: camera, height, flowers: per m2, avoid:[house], wind, to} makes a whole meadow with its node and material in one op, thick near that camera, only on green ground (color: on any); after the camera, once per scene. \
Lamps: kelvin (2700 warm, 6500 white) on light.point/spot/area/directional; light.point profile: downlight|narrow|flat|wide|up_down|shade|torch|headlight or a .ies path, with direction/target; parent: node or joint the lamp goes along with (position/direction in its space), e.g. headlights on a car, a torch on tom_hand_r. \
Tracks: ground.tracks {id, on: ground, by: [who], kind: snow|sand|mud|wet|paint} after all moves: footprints, paw prints, tyre tracks that appear as they go. \
Flocks: flock.create {id, kind: bird|pigeon|crow|gull|goose|bat|butterfly|fish or node: own model facing +Z, count, and where: path: [[x,y,z]..] | follow: node | at + within: [x,y,z] box; flee: [nodes], order: loose|v|line, colors, size, to}: they keep together, go round what is there, and beat their wings. rest: {on: [nodes], at, from, until, shy}: they come down and sit on a roof, wires or the ground (no from: from the start), and fly up at until or when something they flee comes near.\nPhysics: physics.simulate {nodes:[\"brick*\", {node, velocity, density, release}], to} lets things fall, collide and roll, stored as keyframes (render it with gif); people, animals and creatures named in nodes go limp and tumble from the pose and speed they have at release (firmness 0 limp to 1 stiff); result:\"settle\" only puts them where they come to rest (fruit in a bowl, heaps): place them apart above it first. All other visible meshes are obstacles; joints hold parts together: {kind, a, b?, at} with kind fixed, ball (swing_deg), hinge (axis, limits_deg; doors, wheels), slide (axis, limits; drawers, lifts), rope or spring (to, length); hinge and slide take spring:{hertz,damping} (door closers, suspension; heavier one is a) or motor:{speed,force,from,to}, any takes breaks (newtons). {node, soft:\"jelly\"|\"rubber\"|\"cushion\"|\"clay\", firmness, pin_side} in nodes makes one squash and wobble (closed mesh). To break something: node.break {id, pieces, around:[hit point], inside:material, grain} cuts a node into pieces, then {node:id, strength:1} in nodes holds them together until they are hit (0.3 glass, 5 mortar, 20 concrete; anchored:true for a window in a frame or a wall in the ground); bursts:[{at, frame, speed, radius}] are explosions. mesh.drape {id, node} turns a node's mesh.plane (divisions 30..60, placed above the things) into cloth lying over them; pin_side:\"+y\" hangs a curtain. Add to:90 to keep its motion for a gif (flag: pin_side:\"-x\", wind, lead_in:2; things with keyframes push it; people do too, in every simulation: a cape is a plane parented to mia_upper_chest with pin_side:\"+y\", draped after character.move). tear:0.1 lets it rip where it is stretched more than that (paper 0.05, a flag that frays in a storm 0.3). mesh.liquid {id, fill:[{in:\"glass\", level:0.6}], pour:[{at, radius, velocity, to}], to} is water that pours, splashes and settles, another mesh at every frame: show it with a node.create without a transform and a material (water: transmission 1, ior 1.33, roughness 0), render frames or video; result:\"settle\" for a still picture; viscosity in Pa s (honey 10); foam:1 adds spray, foam and bubbles as a second mesh ID_foam (a node of its own, white rough material); floats:[{node, density}] drops nodes into it that float below 1000 kg/m3 (wood 600, ice 917) or sink, bob and splash (they get keyframes); within:{min,max} with walls:true is a tank or a stretch of sea; detail 64 is a draft, 100 fine. \
Textures without files: texture.create pattern {kind: bricks|tiles|planks|wood|marble|checker|stripes|dots|noise|cells, repeat, colors, map}; make it again with map:\"normal\" and map:\"roughness\" for bumps and gloss, and set them on the material as base_color_texture, normal_texture, roughness_texture with base_color [1,1,1,1]. Give the mesh mesh.unwrap {source, tile: metres per picture} first, or the picture stretches over each face. To paint a thing all around (packaging, mugs, labels, a globe): mesh.unwrap {source, islands:true} lays it out flat, notes where each part (front, top, side...) lies in a 1000 x 1000 drawing, and a texture.create svg with that viewBox then fits it; export {format:svg, mesh} draws the layout, also as a sheet to print, cut out and fold (angle_deg:180 keeps it in one piece). texture_scale (repeats: number or [across, up]), texture_turn_deg and texture_offset on the material place its pictures, and value.animate moves them (conveyor belts, running signs, flowing water: texture_offset). A screen that plays: texture.create {path: an animated GIF or APNG} or {frames:[files], fps, from, once} as emissive_texture. Richer surfaces: material.nodes {id, mesh, let:{name:formula}, base_color, roughness, metallic, emissive, height, alpha} works the look out for that one mesh with formulas, e.g. rust = smoothstep(0.45, 0.6, noise(p * 9, 5) + edge(0.02) * 0.4), moss where n.y is high, dirt in cavity(0.05), base_color mix(#8d9499, #6b2f14, rust); it bakes textures and UVs itself (its schema lists the functions). Hair, fur, grass: mesh.hair {id, source, count, length, density, comb, color, droop, clump, curl, blades, wind + to}, shown by a node.create with the source's node as parent and a white material. Feathers on any mesh (mask, hat, fan): mesh.hair with feathers:\"round\" (a coat that lies flat, comb says which way) or \"long\" (plumes), worn with the material <id>_mat that it makes. Smoke, fire: volume.smoke {id, sources:[{at, radius, fire, smoke, velocity} or {node, fire}], to, wind}: rises, swirls round the visible meshes, and flames light the scene; needs no node; at night give a dim light and exposure_ev100 about 7, else the default light stays on. Sparks, embers, rain, snow, dust, confetti: mesh.particles {id, kind, source:{at} or {at, size} (a box above the scene for rain and snow) or {node}, rate, burst, velocity, wind, hit, splash:4 (droplets where rain lands), to}: a mesh that moves, shown by a node.create with a material (sparks: base_color black, emissive [14,14,14]; their own colours multiply it). Clouds, fog, haze with shafts of light: volume.create {id, at, size, density: a formula of p (metres) and u (-1..1 in the box)}. detail 64 is a draft, 96+ fine. Edge selectors (mesh.bevel edges, sharp; bevel also works after a boolean, e.g. the rims of its holes: {between:[top,hole]} if the tool operand had tag:hole. Bevel all edges in one go: bevelling a bevelled edge again finds little room): \"all\", \"concave\" (inside corners), \"convex\", a face tag (all edges round it), {between:[tag,tag]}, {parallel:\"y\"}, or a list of these; box tags are top, bottom, left, right, front, back. Curves pass through every point; repeat a point for a sharp corner, end on the first to close. \
Camera: render focus:{node, f_stop} blurs what is nearer or farther (small things close by: f_stop 1.4..4); blades:6 makes lamps out of focus hexagons, squeeze:2 ovals; glare:\"star\"|\"flare\"|\"anamorphic\", motion_blur:0.5 smears what moves. Night: light.moon {elevation_deg, azimuth_deg, lit (phase), size} with preset sky brings moonlight, stars and the disc; light.sun at elevation_deg -4..-10 is dusk. Change over time: value.animate {id: a light or material, keys:{lumens|lux|color|position|elevation_deg|base_color|emissive|opacity|roughness..:[[frame, value],...]}} for lamps that go on, sunsets (sun elevation_deg 170 to 196 = evening to night), colours and glow; flicker:{to:90} for flames and bad tubes. interpolation in it and in track.set, shape.set, node.fade: linear, smooth, step, ease_in, ease_out, ease_in_out, bounce, elastic, overshoot; repeat:3. camera.move {camera, orbit:{to:90}} circles its target, follow:\"mia\" or {node:\"mia\", to:200, turn:true} goes along behind a person, car or any node that moves (point it with camera.look_at first; send it after the motion), or keys:[{frame, eye, target}] fly it along; render with gif or video. Outdoors: light.sun {elevation_deg (8 = golden evening, 50 = noon), azimuth_deg (0 = behind a camera looking along -Z, 180 = in front)} and preset:\"sky\" in render.settings; that is all the light a day needs; render clouds:0.4 puts clouds in it (1: grey day without shadows; {kind:\"wisps\"}; for landscapes {cover:0.4, shadows:true} shades the land in patches) and haze:3000 (metres one sees; 300 fog; {visibility, top} ground fog) gives landscapes and streets depth. Real places: render hdri:{path:\"x.hdr\"} (or in render.settings) instead of preset puts a panorama photo from the asset root all around: light, reflections, background, and its sun's shadows; with ground:true objects stand on the photo's own ground at y=0; camera about 1.5 m up fits most photos; turn_deg turns it. Lights: light.directional (sun, lux) and light.point (bulb at position, lumens; 800 is a 60 W bulb; optional range; radius = bulb size, bigger is softer shadows; invisible itself, so put a small mesh.sphere with an emissive material round it, which lets its light out; up to 16 lights, every lamp casts shadows)\n\
- light.spot (point light in a cone: position, target or direction, angle_deg full cone, blend edge softness), \
only:\"cat\" or except:[\"wall\",\"chair_*\"] on any light: what it lights (a rim light for one person). hide_from:[\"camera\",\"reflections\",\"shadows\"] on a node: who does not see it. light.delete / camera.delete {id or [ids]}. light.area (window, softbox or ceiling panel: position, target or direction, size [w,h] in metres, lumens; bigger is softer; invisible to the camera but seen in reflections, unless reflections:false; for a bright window add an emissive panel outside it). Exposure follows the strongest light, so lumens set the balance between lights and exposure_ev100 the brightness. Sending a light or camera again under its ID replaces it. \
constraint.rest keeps node on top of target through later moves, scaling and animation (offset [x,z] from its centre; slide:true drives only the height so node.update can move it across the top); constraint.align (one axis: node's face min|center|max to target's face `to`, plus offset, signed along +axis), offset (along world axes, not turned by target), attach (point in target space, follows its turn and scale), \
inside (smallest move that keeps the box margin m inside target), mirror (position only, across the plane axis x = 0 unless axis, plane (a number) are given); these five move the node and keep its rotation; \
line (nodes:[...] face to face along axis with gap, centred on target; drives that axis only), circle (nodes:[...] evenly round target at radius, start_deg 0 = +X, counter-clockwise from above; drives X and Z only, add yaw to face them in). \
Axes are world axes, also when target is turned. Rules that drive different things combine on one node: line + align z + rest slide, attach + upright, offset + yaw; \
look_at (aim forward -Z at target; with camera or light instead of node it aims a camera, spot light or area light), upright (top along normal in target space, default its own up), yaw (face target, turning about +Y); \
constraint.frame keeps target (one node; for several, parent them to an empty group node and target that) in view of camera at every frame (camera's own fov and near/far; aspect = render width/height); constraint.delete removes one. \
Rainbows: dispersion:0.6 on glass (gems, prisms; at high and final), iridescence:1 with film_nm (soap bubble: transmission 1, ior 1; oil film_ior 1.5; heated titanium: metallic 1, film_ior 2.4, film_nm [120,330]). \
Glass, water, bottles, windows: material transmission:1, roughness:0 (0.3 = frosted), base_color = tint, ior 1.5 glass, 1.33 water; it is drawn by tracing rays at any quality and casts a tinted shadow. Colour by thickness (sea, tea, gems): attenuation_color + attenuation_distance (metres), base_color white. Foil, gauze: opacity 0.4; pictures or formulas with soft edges: alpha_blend:true. Ghosts, things that appear or vanish: node.fade {node, keys:[[0,0],[20,1]]} fades it and all below it as one. Give vessels a wall (mesh.lathe wall) and make the drink its own closed mesh a hair smaller than the inside. \
Car paint, varnish, glaze, wet: material coat:1. Velvet, satin, felt: sheen [r,g,b] (the light at the edges), sheen_roughness 0.3, base_color dark, roughness 1. Skin, wax, marble, jade, soap, leaves: subsurface = metres light travels inside (skin 0.008, wax 0.02), subsurface_color [1,0.35,0.2] for skin; takes longer to render. \
render.settings {camera, size, tonemap, background, ground, quality, ...} is kept with the scene and fills in what later renders leave out. With render preset:\"none\" only scene lights shine (night, interior scenes); background:[r,g,b] sets the colour behind everything, no backdrop needed. Cartoons, comics, drawings: render drawn:\"cartoon\", \"ink\" or \"pencil\". A mood for the whole picture: grade:\"noir\", \"warm\", \"cold\", \"vintage\", \"film\", \"dream\", \"blockbuster\". \
skin.create weights are automatic unless given. \
A person: character.create {id:\"mia\"} makes a clothed one who is ready to move (skeleton mia_hips, mia_head, mia_hand_l ..., nodes mia_face, _hair, _top ...; hair, eyes, skin and cloth hold up in close-ups at quality high or final); optional: at, facing_deg, sex, age, height, weight, muscle, features, skin, hair, hair_color, beard, top, top_color, bottom, shoes (sneakers, boots, formal, sandals, barefoot), face:{smile:0.6}. What you leave out is made up from the id, so everyone differs; the height fits age and sex (women about 1.64 m, men 1.77 m, a child of eight 1.28 m). Then character.move {character:\"mia\", steps} and shape.set {node:\"mia\", weights:{smile:1}, keys:{blink_l:..., blink_r:...}} (blink_l, blink_r, wide, brows_up, brows_down, brows_worry, smile, frown, open, oo, press, sneer). \
Logos, icons, drawings: model.svg {id, path or svg:\"<svg...>\", width or height, depth, raise (each layer stands out), bevel, without:[\"background\"]}: solids in their colours, materials {id}_{rrggbb}_mat. Write the SVG yourself for signs, badges, stars, hearts, gears.
Sketches, handwriting, blackboards, explainer films, neon: drawing.create {id, at, pen:\"marker|pen|pencil|chalk|brush\", strokes:[{text:\"Hello\", size:0.1, at:[x,y]}, {points:[[x,y],...], arrow:true}, {circle:[x,y,r], fill:[r,g,b]}, {box:[x,y,w,h], hatch:[r,g,b]}], from:0, to:90} draws itself stroke by stroke; {id}_tip goes with the pen (parent a chalk to it); svg or path draws a file; glow:6 neon; tilt_deg:90 on a table; redraw:8 lively lines. \
Labels, numbers, stripes, prints on things: node.decal {id, node, svg:\"<svg...>\" or path or texture, width, from:\"front|back|left|right|top\", shift:[right,up], wrap:true round a bottle}. Sticks to curved, walking and blowing things. texture.create takes svg too.
Used, old, dirty, striped: node.paint {node:\"van\", layers:[{kind:\"wear\"}, {kind:\"rust\", amount:0.3}, {kind:\"mud\"}, {kind:\"dust\"}]} paints over a finished thing and all below it (kinds: wear scratches rust dirt dust mud moss snow streaks splatter; fill; band {from, to, color} a stripe between two planes; stroke {points, width, soft, toward, color} brush or spray; each with color, roughness, metallic, height, amount, scale, where:\"p.y < 0.6\", only:\"van_body\"); what was there stays below, again adds on top. For games, the web, phones: node.bake {id:\"mia_light\", node:\"mia\", triangles:8000, size:1024} turns a person, animal, car or any group into one light mesh with one material and one set of pictures; it takes the parts' place and still walks, talks and rolls. Then export glb. 
Things in a real film or photo: texture.create {id:\"clip\", path:\"clip.mp4\", start?, seconds?} (videos need the program ffmpeg; single pictures: frames:[\"clip/*.jpg\"], fps:30) or {id, path:\"photo.jpg\"}, then camera.track {id:\"shot\", texture:\"clip\", height:1.6 (of the camera at first) or rect:{corners:[4 corners of something right-angled on the floor, as shares [x,y] of the picture from its top left], size:[across, deep] in metres}, marks:{spot:[0.4,0.8]}} finds the camera's moves and lens; the floor is y = 0, marks become empty nodes to put things on with parent (marks_on:\"floor\" keeps them on the floor); sun:{foot, top, tip} (a pole and the tip of its shadow, as places in the picture) makes the light. Then {kind:compose, layers:[{picture:\"clip.mp4\"},{camera:\"shot\", transparent:true, look:{ground:true, preset:\"sky\"}}]} lays the scene over it; a plain box named in without hides what is behind it, like a post in the film. \
A whole city: city.create {id:\"town\", style: downtown|town|suburb, blocks:[3,3], floors, parks, cars, people:8, lit:true for the evening, drive_on: right|left, to:240, seed} makes streets, buildings, trees, lamps, signals, traffic that stops at red and people who walk; the answer tells where the streets run and where a camera sees most. Parts: town_building_3, town_car_7, town_person_2. \
Furniture, vehicles, buildings: model.create {id:\"desk\", kind: chair|armchair|sofa|stool|bench|table|round_table|desk|bed|bookcase|cabinet|wardrobe|table_lamp|floor_lamp|street_lamp|car|van|truck|bus|sailboat|house|apartments|office|shop|barn|room|counter|kitchen|fridge|stove|washing_machine|washbasin|toilet|bathtub|television|laptop|phone|cup|glass|bottle|plate|bowl|tray|vase|potted_plant|book|picture|clock|rug|pillow|pendant_lamp|bin|fence|traffic_light|parasol|curtains|blanket|basket|backdrop (paper sweep for product pictures: put things on it, size wider than the picture)|wall_shelf|coat_rack|boots|teddy|toy_blocks|fireplace|monitor|candle|crate|barrel|chest|traffic_cone|ladder|bicycle|airplane|small_plane|helicopter|hot_air_balloon|rocket|tent|balloons|gift|cake|guitar} makes one, finished, on y = 0, facing +Z (a house only from outside); optional: at, facing_deg, size [w,h,d], color, second_color, floors, lit:true, seed; replace:true puts it in the place of the one with this id (a lamp switched on, another colour). Its notes name what moves (doors, drawers, wheels: node.move {id:\"taxi\", path, wheels:[\"taxi_wheel_*\"], steers:[\"taxi_wheel_f*\"]}), its size, its materials, and where to sit. room = floor and three walls, open to +Z (ceiling, front_wall close it); put furniture in it. A house or flat to walk through: house.create {id:\"home\", rooms:[{name:\"hall\", from:[x,z], to:[x,z], storey?, floor: wood|tiles|stone|concrete|carpet, wall_color}], stairs:[{path:[[x,z],[x,z]]}], outside: plaster|bricks|boards|concrete, roof: gable|hip|flat|none, lamps}: rooms that touch share a wall, +Z is the front, each room is an empty node home_hall in its middle (parent for furniture; a plan: camera.frame {view:\"top\", cut:1.4} and render labels {node:\"home_hall\", text, side:\"on\"}), doors and windows come by themselves (or doors:[{between:[\"hall\",\"outside\"], kind: panels|glass|double|open, open_deg}], windows:[{room, side, count, wide, high, sill}]); to look in from above hide home_roof and the ceilings (home_ceiling_0, home_floor_1); people walk in with character.move on:\"home\". Small things: on:\"table\". A group again elsewhere: node.create {id:\"set\", children:[\"table\", \"chair_*\"]}, then node.copy {id:\"set\", to:\"set_2\", translation | by, rotation_euler_deg, mirror:\"x\", on}. \
An animal: animal.create {id:\"rex\", kind: dog|cat|fox|horse|cow|deer} makes one with skeleton, coat and fur; optional: at, facing_deg, height (at the shoulder), weight, color, second_color, patches, stripes, eye_color, mane_color, fur (0 = none, light files), horns. character.move {character:\"rex\", steps} moves it with the gaits of its kind: walk, trot, run (gallops), jump {to, height}, stand, sit (dog, cat, fox), lie; look:[x,y,z] or a node turns the head. \
A creature of your own: creature.create {id:\"smok\", kind: dragon|wyvern|dinosaur|lizard|alien|troll|spider|serpent|bird|owl|griffin} is only what it starts from; change what you like: height, legs 0|2|4|6|8, arms 0|2|4, upright, leg_length arm_length body_length bulk rump neck tail head muzzle ears spikes claws wings (1 = usual, 0 = none), eyes 0-8, eye_size, horns, horn_length, skin smooth|scales|leather|fur|feathers, wing_kind skin|feathers, beak 0-4 (1 hooked like an eagle, from 2 straight like a stork), tail_feathers, color, head_color, beak_color, tail_color, leg_color, belly_color, stripes, spots, suit_color (clothes). limbs:[{name:\"trunk\", on:\"head\", points:[[x,y,z,radius],..] in metres FROM that joint, mirror:true}] grows trunks, tusks, tentacles. character.move walks and runs it, crawls with 6 or 8 legs, slithers with none; with wings {kind:\"fly\", to:[[0,4,8],[5,0,15]]} takes off, flies and lands (to in the air: hovers there next). character.speak opens its mouth. \
Perching: winged creatures also have the step {kind:\"perch\", seat:\"branch\" (any node, or a joint such as mia_shoulder_l), seconds?, to?}: flies there, lands on top, folds its wings, a bird's toes close round what is thin; fly takes off again. speed:0 = sits there from the start and goes along with what moves.
Riding: first move the mount (character.move for animals and creatures, node.move for a bicycle), then character.ride {character, on, from?, to?, get_on?, get_off?, hands: both|left|right|none, seat?:[x,y,z]}: sits astride, feet in stirrups or on turning pedals, hands on reins or handlebar, makes saddle and bridle. get_on: stands beside it and climbs up in the 72 frames before `from`.
Hands: character.hold {character, node, hand: right|left|both, from, to?, put?:[x,y,z], carry: front|side|up|mouth|ear, bring?:[{at: mouth|ear, from, to, tilt_deg?}]} reaches, grips with the fingers, carries and puts down (call it after character.move; out of reach = in the hand at once); bring = sips, bites (tilt_deg 0), phone calls. Arms keep clear of furniture, so create tables first; who sits at one has the hands on it. Hair, tails, ears, chains: joints.swing {nodes:[\"tail_1\"] or character, wind?, stiffness?, damping?, gravity?, to?} makes them lag behind and swing on; people's hair and skirts do so by themselves (call it with character for wind); call it last. Recorded movement: character.play {character, path:\"dance.bvh\"} (BVH, GLB, FBX or USD from the asset root, or source:\"another character\"; clip:[from,to] seconds, speed, times, in_place) fits it to any body. \
Talking: character.speak {character:\"mia\", text:\"Hello there!\", from:12} moves lips, head, brows and lids (people, animals, any face with shapes); path:\"line.wav\" follows a recording, with its text more exactly; English and Hindi are read. Notes give the frame of every word. To hear it: a film's sound [{say:\"Hello there!\", voice: man|woman|child|deep|robot, frame:12, node:\"mia\"}] or {file:\"line.wav\", frame, node}. Call it after character.move. \
Other characters: sculpt the body as one mesh with the arms out, nodes as joints (hips > hip > knee > foot, chest > arm > elbow > hand), skin.create, then constraint.reach {id, node, target, bones:2, bend, turn}: IK that turns the joints above node so that it lands on target (an empty node: key it, and key the hips; the limbs follow, feet stay planted). bend = where the middle joint points in the pose it was built in (knee [0,0,1], elbow of an outstretched arm [0,0,-1]); turn:true gives node the target's rotation. To make a character walk, run, jump, sit, wave: character.move {character:\"body\", steps:[{kind:\"walk\", to:[0,0,3]}, {kind:\"jump\", to}, {kind:\"sit\", seat:\"chair\"}, {kind:\"stand\", seconds:2, arms:\"wave\", face:\"tom\"}], on:[\"stairs\"]}: no reach constraints or keys needed; to, seat, look and face take a point or the name of a node (seat: it walks to its front by itself); the notes in the answer tell the frames of each step, so key the camera to them. \
Faces: mesh.shapes {id, source, shapes:{smile:[{at, radius, move:[x,y,z] or scale, mirror:\"x\"}]}} copies a mesh and gives it named shapes (each pull fades out towards radius); shape.set {node, weights:{smile:1}, keys:{blink:[[10,0],[12,1],[14,0]]}} turns them on (0 off, 1 full). Axis-angle keys are unwrapped, not slerped: 360 is one full turn. \
For final images render with quality:\"high\" (adds soft contact-hardening shadows, scene reflections, traced bounced light (one lamp fills a room; emissive materials light it too, so add no fill lamps) and a glow round emissive materials), ground:true (ground_color: of the floor, and of the earth under preset:\"sky\"; a pale blue for things that float in the air), and tonemap:\"agx\" (Blender's look) or \"neutral\" (exact colours); check work at the defaults, or while building with quality:\"draft\" (shapes, colours, textures and one shadow in hundredths of a second, without a graphics driver; no lamps, mirrors or smoke). quality:\"final\", samples:64 makes the very last picture from whole light paths (light patterns under glass, true lens blur): slow, once only. Before finishing, add output {kind:check}: it lists floating, sunk, intersecting and duplicate \
objects with ready-to-apply fix ops; fix error and warning issues, info is advisory (for parts sunk into each other on purpose, make one the parent of the other). \
Outputs: {kind:inspect, nodes?, frame?}, {kind:check, nodes?, frame?, floor? (its height; false where there is none: things in the air)}, {kind:render, camera? (left out in a scene without cameras: one that sees everything), frames?, size?, transparent?:true (PNG with alpha; ground:true then leaves only the shadows), passes?:[color,base_color,normal,surface,depth,object_id] (layers for other programs; with quality final also exr: one OpenEXR file with linear light, depth, normals and Cryptomatte masks by node id), gif?:{from,to,step?} (one moving picture), apng?:{from,to,step?} (the same in full colour, with soft edges when transparent: stickers, web pages), video?:{from,to} (.mp4: smaller and in full colour), panorama?:true (360 degrees all around, size 2:1), stereo?:\"red_cyan\"|\"side_by_side\"|{mode, eyes} (in depth, for coloured glasses or headsets), hdri?:{path,turn_deg?} (photo surroundings), labels?:[{text, node|at, side?, from?, to?}] (cards that name things, with lines that follow them; also in a film's look)}, \
{kind:compose, path, size, layers:[{camera, look?, only?:[\"car\"] (just these nodes, cut out), transparent?:true} or {picture:\"photo.jpg\" or \"clip.mp4\", start? (seconds)} or {text, letters?:0.1, align?, baseline?:true, one_line?:true} or {gradient:{colors:[[r,g,b,a],...]}} or {color} or {layers:[...], wide, high} (a group that moves as one: name plates), each with at?:[0.5,0.5] (its middle), wide?, high? (shares of the picture), turn?, corners?, opacity?, blend?, key?:true (takes a green screen or white paper out), mask?, blur?, outline?, shadow?, ground_shadow?:{strength, color}, grade?, keys?:[{frame, at, scale, turn, opacity, ease}], from?, to?], gif?|video?} lays them over one another, first at the back: posters, covers, thumbnails, things put into a photo; the same view again with only over words puts the words behind that thing; mask:{layers:[{text}]} shows a clip inside letters; for layers with sound use a film shot {color, seconds, layers}; films take layers per shot, \
{kind:film, path, shots:[{camera, from, to, seconds? (longer than its frames is slow motion; without to a still), dissolve?, fade_in?, fade_out?, titles?:[{text, place:top|middle|bottom, from?, to?}], look?:{motion_blur, ...}} or {color, seconds, titles}], draft?:true (small and quick, to judge timing), \
sound:[{make:\"wind\"}, {make:\"step\", hits:[\"foot_*\"]} (each time these nodes land: footsteps, thud, crash, splash), {make:\"whoosh\", frame:141}, {tune:\"C4 E4 G4:2 - A3+C4:4\", instrument:piano|guitar|strings|pad|flute|organ|bass|bells, bpm, loop:true}, {file:\"voice.mp3\" (or a video), at:2}]} joins shots into one .mp4 with sound and returns a sheet of pictures, one per shot; look at stills of each camera first, films take long; volume 0.3..0.5 for music under voices, \
{kind:export, format:\"html\", path:\"show.html\", page?:{title, camera, preset:studio|sky, spin:true}} (one web page with a viewer inside: people open it on a phone or computer, turn it and play its movement; the best way to show a person the result in 3D), {kind:export, format:glb|blend (a Blender file)|fbx|usdz|usda, path?, nodes? (one part alone), clips?:{idle:[0,120], open:{from:130, to:160, nodes:[\"chest\"]}} (glb: named animations for games), game?: unity|unreal|godot or {engine, lods:[0.5,0.2,0.07], collision: pieces|hull|box|mesh|none, collision_of:{floor:mesh, \"leaf*\":none}} (glb|fbx|blend|usd: adds lighter copies x_LOD1.. for far away and simple shapes to collide with, named as that engine expects), baked_light?: true or {size, maps, samples, frame, preset} (html|glb: sun, lamps and bounced light kept in pictures on what stands still, so a page looks like a final render; 10 s to minutes)} (under the output root); one moment as plain shapes: {kind:export, format:stl|3mf|obj|ply, path, frame?, nodes?, size_mm? (longest side), solid:true (one closed body for a 3D printer), detail?, printer?:\"bambu_a1\"|{process:plastic|resin|powder, room_mm, nozzle_mm, turn:true} (shape.print tells what will go wrong)}; engineering parts: {kind:export, format:step|drawing|dxf, path, nodes?, drawing?:{views:[front,top,right,iso], hidden, sizes, paper:a4..a1}} (step = true round faces for CAD; drawing = measured SVG sheet; dxf = the same lines for laser cutters, views:[top], sizes:false for one flat part; shape.holes lists holes). scene.import reads scenes (blend: Blender's own files without Blender, its `notes` give the render settings for the same look; glb, fbx, usd, step from CAD programs: parts with names, places, colours, closed for booleans; obj with its .mtl and pictures; also stl {scale}, ply, 3mf as one node; scale and up for those) from under the asset root, mesh.import any of them as one mesh.";

fn take_preview(args: &mut Map<String, Value>) -> u32 {
    args.remove("preview_edge")
        .and_then(|v| v.as_u64())
        .map_or(PREVIEW_EDGE, |v| v.min(1024) as u32)
}

fn is_failure(resp: &Value) -> bool {
    resp["ok"] != true
        || resp["outputs"]
            .as_array()
            .is_some_and(|o| o.iter().any(|x| x["ok"] != true))
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn text(v: &Value) -> Value {
    json!({"type": "text", "text": serde_json::to_string(v).unwrap_or_default()})
}

fn image(png: &[u8]) -> Value {
    json!({"type": "image", "mimeType": "image/png",
           "data": base64::engine::general_purpose::STANDARD.encode(png)})
}

/// `art_` plus 32 lowercase hex digits: a full artifact ID (never a user's node name).
fn is_artifact_id(s: &str) -> bool {
    s.len() == 36
        && s.starts_with("art_")
        && s[4..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// How much of a protocol response a tool result shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// Agent-sized: see [`brief`].
    Brief,
    /// The protocol response, unchanged.
    Full,
}

fn take_detail(args: &mut Map<String, Value>) -> Result<Detail, String> {
    match args.remove("detail") {
        None => Ok(Detail::Brief),
        Some(v) if v == "brief" => Ok(Detail::Brief),
        Some(v) if v == "full" => Ok(Detail::Full),
        Some(v) => Err(format!("`detail` must be \"brief\" or \"full\", not {v}")),
    }
}

/// Keys dropped from brief results: renderer diagnostics, timings and byte counts.
/// `detail: "full"` keeps them.
const BRIEF_DROP: [&str; 3] = ["render", "elapsed_ms", "bytes"];

/// As many copies are listed one by one.
const FEW: usize = 8;

/// Makes `c_1`, `c_2`, .. `c_299` one entry `c_1..c_299`, in lists of IDs and of what a picture
/// shows. The latter then has the sum of the pixels, the rectangle round all, how many are `seen`
/// and whether any is clipped.
fn fold(key: &str, list: Vec<Value>) -> Vec<Value> {
    let name = |v: &Value| {
        let id = match key {
            "created" | "updated" | "deleted" => v.as_str(),
            "objects" => v["node"].as_str(),
            _ => None,
        };
        let (stem, number) = id?.rsplit_once('_')?;
        // `c_01` is not a number that runs.
        let n: u64 = number.parse().ok()?;
        (n.to_string() == number).then(|| (stem.to_owned(), n))
    };
    let mut out = Vec::new();
    let mut rest = &list[..];
    while let Some(first) = rest.first() {
        let start = name(first);
        let follows = |k: &usize| match (&start, rest.get(*k).and_then(name)) {
            (Some((a, n)), Some((b, m))) => *a == b && n + *k as u64 == m,
            _ => false,
        };
        let count = (1..rest.len()).take_while(follows).count() + 1;
        let (run, after) = rest.split_at(count);
        rest = after;
        let Some((stem, n)) = start.filter(|_| count > FEW) else {
            out.extend_from_slice(run);
            continue;
        };
        let all = format!("{stem}_{n}..{stem}_{}", n + count as u64 - 1);
        if key != "objects" {
            out.push(json!(all));
            continue;
        }
        let sum = |k: &str| run.iter().filter_map(|o| o[k].as_f64()).sum::<f64>() as u64;
        let bound = |k: usize| {
            let of = run.iter().filter_map(|o| o["projected_bounds"][k].as_f64());
            json!(if k < 2 {
                of.fold(f64::MAX, f64::min)
            } else {
                of.fold(f64::MIN, f64::max)
            })
        };
        let seen = |o: &&Value| {
            ["visible_pixels", "pixels_through_glass"]
                .iter()
                .any(|k| o[k].as_f64() > Some(0.0))
        };
        let mut one = json!({
            "node": all,
            "seen": run.iter().filter(seen).count(),
            "visible_pixels": sum("visible_pixels"),
            "projected_bounds": [bound(0), bound(1), bound(2), bound(3)],
            "clipped": run.iter().any(|o| o["clipped"] == true),
        });
        if sum("pixels_through_glass") > 0 {
            one["pixels_through_glass"] = json!(sum("pixels_through_glass"));
        }
        out.push(one);
    }
    out
}

/// More things than this in one picture are summed up (see [`sum_up`]).
const MANY: usize = 16;

/// A picture of a furnished house shows a hundred things, and each picture would tell of all of
/// them. In full stay the dozen largest; of the others that are seen the names (`also_seen`), of
/// the rest their number (`not_seen`): so what is listed nowhere is not in the picture.
fn sum_up(artifact: &mut Map<String, Value>) {
    let Some(list) = artifact.get("objects").and_then(Value::as_array) else {
        return;
    };
    if list.len() <= MANY {
        return;
    }
    let pixels = |o: &Value| {
        let of = |k: &str| o[k].as_f64().unwrap_or(0.0);
        of("visible_pixels") + of("pixels_through_glass")
    };
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by(|a, b| pixels(&list[*b]).total_cmp(&pixels(&list[*a])));
    order.truncate(12);
    let (mut large, mut small, mut unseen) = (Vec::new(), Vec::new(), 0);
    for (i, o) in list.iter().enumerate() {
        if pixels(o) == 0.0 {
            // An entry may stand for many copies.
            let name = o["node"].as_str().unwrap_or_default();
            unseen += match name.split_once("..").map(|(a, b)| {
                let n = |s: &str| s.rsplit_once('_').and_then(|x| x.1.parse::<u64>().ok());
                (n(a), n(b))
            }) {
                Some((Some(a), Some(b))) => b - a + 1,
                _ => 1,
            };
        } else if order.contains(&i) {
            let mut o = o.clone();
            if let Some(o) = o.as_object_mut() {
                o.remove("object_id");
                if o.get("clipped") == Some(&json!(false)) {
                    o.remove("clipped");
                }
                if let Some(b) = o.get_mut("projected_bounds").and_then(Value::as_array_mut) {
                    for v in b {
                        *v = json!(v.as_f64().unwrap_or(0.0).round() as i64);
                    }
                }
            }
            large.push(o);
        } else {
            small.push(o["node"].clone());
        }
    }
    artifact.insert("objects".into(), json!(large));
    if !small.is_empty() {
        artifact.insert("also_seen".into(), json!(by_kind(&small)));
    }
    if unseen > 0 {
        artifact.insert("not_seen".into(), json!(unseen));
    }
}

/// Of a city there are hundreds: names alike up to a number are one, with how many there are.
fn by_kind(names: &[Value]) -> Vec<String> {
    let kind = |n: &str| {
        let ends = n.match_indices('_').map(|(i, _)| i + 1);
        let mut numbers = ends.filter(|i| n[*i..].starts_with(|c: char| c.is_ascii_digit()));
        numbers.next().map(|i| n[..i].to_owned())
    };
    let names: Vec<&str> = names.iter().filter_map(Value::as_str).collect();
    let mut count = std::collections::BTreeMap::<String, usize>::new();
    if names.len() > 4 * MANY {
        for k in names.iter().filter_map(|n| kind(n)) {
            *count.entry(k).or_default() += 1;
        }
    }
    let mut out = Vec::new();
    for n in names {
        let of = kind(n).and_then(|k| Some((count.get(&k).copied()?, k)));
        let name = match of.filter(|(n, _)| *n > 3) {
            Some((n, k)) => format!("{k}* ({n})"),
            None => n.to_owned(),
        };
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// The brief form of a protocol response (REVIEW.md A5). It is lossless for an agent's
/// decisions and drops only what agents rarely read:
/// - renderer diagnostics (`render`), `elapsed_ms` and `bytes`;
/// - nulls, empty arrays and objects, and `ok: true` below the top level;
/// - the `mime` of PNG artifacts (the only image type);
/// - float noise: numbers are rounded to 6 decimals (1 µm, or 1e-6 px);
/// - hash width: artifact IDs and `scene_hash` keep 12 hex digits. Artifact handles stay
///   valid, because the store resolves unique prefixes;
/// - documented defaults: `visible: true`, identity `world_translation` / `world_rotation`
///   / `world_scale`, and zero `counts`;
/// - echoes: the top-level `request_id` and `scene` (the agent sent them), and nested
///   `revision` / `scene_hash` equal to the top-level ones;
/// - copies one by one: more than [`FEW`] with running numbers are one entry (see [`fold`]);
/// - in pictures of more than [`MANY`] things, where the small ones are (see [`sum_up`]).
pub fn brief(v: &Value) -> Value {
    fn is_default(parent: &str, k: &str, x: &Value) -> bool {
        match k {
            "visible" => x == true,
            "world_translation" => x == &json!([0.0, 0.0, 0.0]) || x == &json!([0, 0, 0]),
            "world_rotation" => x == &json!([0.0, 0.0, 0.0, 1.0]) || x == &json!([0, 0, 0, 1]),
            "world_scale" => x == &json!([1.0, 1.0, 1.0]) || x == &json!([1, 1, 1]),
            _ => parent == "counts" && x.as_f64() == Some(0.0),
        }
    }
    fn walk(v: &Value, key: &str, top: bool, echo: &Map<String, Value>) -> Option<Value> {
        match v {
            Value::Null => None,
            Value::Object(m) => {
                let mut out = Map::new();
                for (k, x) in m {
                    if BRIEF_DROP.contains(&k.as_str())
                        || (k == "ok" && x == true && !top)
                        || (k == "mime" && x == "image/png")
                        || (top && (k == "request_id" || k == "scene"))
                        || (!top && echo.get(k) == Some(x))
                        || is_default(key, k, x)
                    {
                        // How bright the camera was, to do the next picture alike.
                        if let ("render", Some(ev)) = (k.as_str(), x["exposure_ev100"].as_f64()) {
                            let ev = (ev * 100.0).round() / 100.0;
                            out.insert("exposure_ev100".into(), json!(ev));
                        }
                        continue;
                    }
                    if let Some(y) = walk(x, k, false, echo) {
                        out.insert(k.clone(), y);
                    }
                }
                sum_up(&mut out);
                (top || !out.is_empty()).then_some(Value::Object(out))
            }
            Value::Array(a) => {
                let out: Vec<Value> = a.iter().filter_map(|x| walk(x, key, false, echo)).collect();
                (!out.is_empty()).then(|| Value::Array(fold(key, out)))
            }
            Value::Number(n) if n.is_f64() => {
                let f = n.as_f64().unwrap_or_default();
                let r = (f * 1e6).round() / 1e6;
                Some(if r.fract() == 0.0 && r.abs() < 1e15 {
                    json!(r as i64)
                } else {
                    json!(r)
                })
            }
            Value::String(s) if key == "scene_hash" && s.len() > SHORT_HEX => {
                Some(json!(s[..SHORT_HEX]))
            }
            Value::String(s) if is_artifact_id(s) => Some(json!(s[..4 + SHORT_HEX])),
            _ => Some(v.clone()),
        }
    }
    // Nested copies of these equal to the top-level value are echoes.
    let echo: Map<String, Value> = ["revision", "scene_hash"]
        .iter()
        .filter_map(|k| v.get(*k).map(|x| ((*k).to_string(), x.clone())))
        .collect();
    walk(v, "", true, &echo).unwrap_or_else(|| json!({}))
}

fn read_resource(params: &Value) -> Result<Value, (i64, String)> {
    let uri = params["uri"].as_str().unwrap_or_default();
    let schema = match uri {
        "engine3d://schema/request" => engine3d_protocol::request_schema(),
        "engine3d://schema/response" => engine3d_protocol::response_schema(),
        _ => return Err((RPC_PARAMS, format!("unknown resource '{uri}'"))),
    };
    Ok(
        json!({"contents": [{"uri": uri, "mimeType": "application/json",
                            "text": serde_json::to_string(&schema).unwrap_or_default()}]}),
    )
}

/// One line per op: `name(required, optional?)`, from the request schema.
pub fn op_catalogue() -> String {
    engine3d_protocol::op_signatures()
        .into_iter()
        .map(|(_, sig)| sig)
        .collect::<Vec<_>>()
        .join("\n")
}

fn tools() -> Value {
    let render_props = json!({
        "scene": {"type": "string", "description": "Scene name (default `default`)."},
        "camera": {"type": "string", "description": "This and what else you leave out come from the scene's render.settings, if set."},
        "cameras": {"type": "array", "items": {"type": "string"}},
        "frames": {"type": "array", "items": {"type": "integer"}, "description": "Default [0]."},
        "size": {"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2,
                 "description": "[width, height], default [512, 512]."},
        "passes": {"type": "array", "items": {"enum": ["color", "object_id", "depth", "base_color", "normal", "surface", "exr"]},
                   "description": "Default [\"color\"]. object_id and depth are lossless 16-bit PNG artifacts; exr (with quality final) is one OpenEXR file with linear light, depth, normals and Cryptomatte masks."},
        "preset": {"enum": ["studio", "sky", "flat", "none"]},
        "hdri": {"type": "object", "description": "Panorama photo (.hdr/.exr, 2:1) under the asset root, instead of preset: {path, turn_deg?, lux?, sun?}. Free ones: polyhaven.com/hdris. Or even light from all around: {color:[r,g,b]}."},
        "video": {"type": "object", "description": "{from, to, step?}: one .mp4 per camera instead of pictures. Default step 1."},
        "gif": {"type": "object", "description": "{from, to, step?}: one GIF per camera instead of pictures. Default step 3."},
        "apng": {"type": "object", "description": "{from, to, step?}: one animated PNG per camera, in full colour; with transparent also with soft edges (a transparent gif has hard ones). Default step 3."},
        "quality": {"enum": ["draft", "standard", "high", "final"],
                    "description": "draft: a look at shapes, colours and textures in hundredths of a second, without a graphics driver, for checking while you build; lamps, mirrors and smoke are left out. final: whole light paths like Blender's Cycles (caustics, real lens, all bounces), tens of seconds to minutes a picture: only for the last picture, once high looks right. high: supersampled edges, soft shadows, bounced light and reflections for final images. For clips and drafts standard with bounce:true has nearly the same light and takes a fraction of the time; standard alone lights rooms much flatter than high. Glass and mirrors are traced on the CPU at either quality: close-ups of glass take seconds to tens of seconds, so try small sizes first. Stats are unchanged."},
        "samples": {"type": "integer", "minimum": 4, "maximum": 4096, "description": "Light paths per pixel, only with quality final. Default 64; 16 for a look, 128+ for smooth glass and dim rooms."},
        "tonemap": {"enum": ["aces", "neutral", "agx", "standard"], "description": "neutral keeps base colours as set; agx matches Blender's photographic look; aces (default) is filmic; standard: no curve, for colours exactly as given."},
        "background": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Colour behind everything, linear RGB 0..1, shown as set, e.g. [0,0,0] or [1,1,1]; ground fades into it. Default dark grey. Gives no light."},
        "clouds": {"description": "Clouds in the sky (preset sky): share 0..1, or {kind: heaps|wisps, cover, height, seed, shadows: true (patches of shade on the land, for landscapes), wind: [x,z] m/s (they drift in clips)}."},
        "haze": {"description": "Far things pale: metres one can see (10000 clear, 2000 mist, 300 fog), or {visibility, top (ground fog, metres), color}."},
        "drawn": {"description": "Looks drawn: \"cartoon\" (outlines, light in bands), \"ink\" or \"pencil\" (hatching on paper), or {style, lines (pixels), line_color, bands}."},
        "grade": {"description": "Colours of the finished picture: film, warm, cold, vintage, noir, dream, blockbuster, or {style?, exposure (stops), contrast, saturation, warmth, tint, shadows [r,g,b], highlights [r,g,b], vignette, grain, sharpen, fringe}."},
        "transparent": {"type": "boolean", "description": "PNG with alpha and nothing behind the objects; with ground only its shadows"},
        "panorama": {"type": "boolean", "description": "Everything around the camera in one 360 degree picture (equirectangular), for viewers and VR; size twice as wide as high, default [2048, 1024]"},
        "ground": {"type": "boolean", "description": "Add a shadow-catching floor at y=0 that fades into the background. Not an object."},
        "ao": {"type": "boolean", "description": "Contact shadows (ambient occlusion). Default on with quality high when bounce is false; bounce already darkens contacts."},
        "reflections": {"type": "boolean", "description": "Metal and glossy objects reflect the scene (traced rays). Default on with quality high; glass is always traced."},
        "bounce": {"type": "boolean", "description": "Traced bounced light from the whole scene, emissive materials included. Default on with quality high."},
        "glow": {"type": "boolean", "description": "Soft halo around bright emissive materials (flames, bulbs, neon). Default on with quality high."},
        "exposure_ev100": {"type": ["number", "array"], "description": "Brightness of the camera; higher is darker, 1 is a factor of 2. In a clip also keys [[frame, value], ...]. Left out it follows the strongest light. Sunny outdoors 14-15, overcast 12-13, dusk 8-10, lit rooms at night 5-8, streets at night 3-6, moonlight -2 to 1. Indoors by day it is measured, 7-11 as a rule, and bounce is on. The one used is in the answer: change it from there."},
        "path": {"type": "string", "description": "Also write files under the output root with this prefix."},
        "preview_edge": {"type": "integer", "description": "Longest edge of inline previews (default 256, 0 for none)."},
        "detail": detail_prop(),
    });
    json!([
        {
            "name": "apply",
            "description": format!(
                "Apply one transaction to a scene: ops run in order and commit together or not at all; \
                 outputs (inspect, render, compose, film, export) then run on the new revision. Colour renders come back \
                 as inline previews.\n{CONVENTIONS}\nOps (`?` = optional):\n{}",
                op_catalogue()),
            "inputSchema": {"type": "object", "properties": {
                "scene": {"type": "string", "description": "Scene name (default `default`); created on first use."},
                "ops": {"type": "array", "items": {"type": "object"}, "description": "Edits, e.g. {\"op\":\"mesh.box\",\"id\":\"b\",\"size\":[1,1,1]}."},
                "outputs": {"type": "array", "items": {"type": "object"},
                            "description": "{\"kind\":\"inspect\"|\"check\"|\"render\"|\"compose\"|\"film\"|\"export\", ...}."},
                "request_id": {"type": "string", "description": "Makes retries safe."},
                "base_revision": {"type": "integer", "description": "Fail with REVISION_CONFLICT if the scene moved on."},
                "preview_edge": {"type": "integer", "description": "Longest edge of inline previews (default 256, 0 for none)."},
                "detail": detail_prop()
            }},
            "outputSchema": output_schema()
        },
        {
            "name": "inspect",
            "description": "Report the scene: revision, hash, counts, and per node its world transform (rotation, scale and other fields at their defaults are left out in brief detail), exact world bounds (deformed, for skins) and topology.",
            "inputSchema": {"type": "object", "properties": {
                "scene": {"type": "string"},
                "nodes": {"type": "array", "items": {"type": "string"}, "description": "Default: all nodes."},
                "frame": {"type": "integer", "description": "Evaluate animation at this frame; default rest pose."},
                "heights": {"type": "object", "description": "How high a terrain or anything else is, seen from above: {on: node or nodes, at: [[x, z], ...]}. Only this is reported then, unless nodes are named too."},
                "detail": detail_prop()
            }},
            "outputSchema": output_schema()
        },
        {
            "name": "render",
            "description": "Render cameras x frames on the GPU. Returns, per image, projected_bounds [x0,y0,x1,y1] in pixels, visible_pixels, pixels_through_glass (seen through glass in front of it) and clipped for every drawn node, artifact IDs for full-size images, and small inline PNG previews of the colour images.",
            "inputSchema": {"type": "object", "properties": render_props},
            "outputSchema": output_schema()
        },
        {
            "name": "artifact",
            "description": "Fetch a rendered image or export by artifact ID. PNGs come back as images (max_edge downsizes them); other artifacts (GLB, FBX, USD) as embedded resources. With `path`, writes it under the output root instead.",
            "inputSchema": {"type": "object", "properties": {
                "id": {"type": "string"},
                "max_edge": {"type": "integer"},
                "path": {"type": "string"}
            }, "required": ["id"]},
            "outputSchema": output_schema()
        }
    ])
}

fn detail_prop() -> Value {
    json!({"enum": ["brief", "full"],
           "description": "Default brief (no diagnostics, defaults or echoes; short handles). full: the raw protocol response."})
}

/// Every result is a JSON object. The schema stays minimal, because tool listings cost
/// agent tokens in every session; the field-level contract is the
/// `engine3d://schema/response` resource.
fn output_schema() -> Value {
    json!({"type": "object"})
}

/// Decode an 8-bit RGB/RGBA/grey PNG, box-filter it so its longest edge is at most
/// `edge`, and re-encode it. Images already small enough are returned as they are.
pub fn downscale_png(bytes: &[u8], edge: u32) -> Option<Vec<u8>> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    if w.max(h) <= edge {
        return Some(bytes.to_vec());
    }
    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let ch = info.color_type.samples();
    let scale = edge as f64 / w.max(h) as f64;
    let (nw, nh) = (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    );
    let mut out = vec![0u8; (nw * nh) as usize * ch];
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let n = (y1 - y0) * (x1 - x0);
            for c in 0..ch {
                let mut sum = 0u32;
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        sum += buf[(sy * w + sx) as usize * ch + c] as u32;
                    }
                }
                out[(y * nw + x) as usize * ch + c] = ((sum + n / 2) / n) as u8;
            }
        }
    }
    let mut png_out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_out, nw, nh);
        enc.set_color(info.color_type);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().ok()?;
        wr.write_image_data(&out).ok()?;
    }
    Some(png_out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine3d_runtime::Config;

    fn call(s: &McpServer, id: i64, method: &str, params: Value) -> Value {
        s.handle(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .unwrap()
    }

    #[test]
    fn handshake_lists_tools_and_ignores_notifications() {
        let s = McpServer::new(Runtime::new(Config::default()));
        let r = call(
            &s,
            1,
            "initialize",
            json!({"protocolVersion": "2025-03-26",
            "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}),
        );
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "engine3d");
        let r = call(
            &s,
            1,
            "initialize",
            json!({"protocolVersion": "1999-01-01"}),
        );
        assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
        assert!(s
            .handle(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .is_none());
        let tools = call(&s, 2, "tools/list", json!({}));
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["apply", "inspect", "render", "artifact"]);
        let desc = tools["result"]["tools"][0]["description"].as_str().unwrap();
        assert!(desc.contains("mesh.box(id, size?)"), "{desc}");
        assert!(desc.contains("skin.create("), "{desc}");
        assert_eq!(call(&s, 3, "nope", json!({}))["error"]["code"], RPC_METHOD);
        assert_eq!(s.handle_line("{oops").unwrap()["error"]["code"], RPC_PARSE);
        let schema = call(
            &s,
            4,
            "resources/read",
            json!({"uri": "engine3d://schema/request"}),
        );
        assert!(schema["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("mesh.boolean"));
    }

    #[test]
    fn apply_and_inspect_share_the_session_and_report_errors() {
        let s = McpServer::new(Runtime::new(Config::default()));
        let r = call(
            &s,
            1,
            "tools/call",
            json!({"name": "apply", "arguments": {
            "scene": "a", "ops": [{"op": "mesh.box", "id": "b", "size": [2, 1, 1]},
                                  {"op": "node.create", "id": "n", "mesh": "b"}]}}),
        );
        assert!(r["result"].get("isError").is_none(), "{r:#}");
        let body: Value =
            serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["revision"], 1);
        let r = call(
            &s,
            2,
            "tools/call",
            json!({"name": "inspect", "arguments": {
            "scene": "a", "nodes": ["n"]}}),
        );
        let body: Value =
            serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let max: Vec<f64> = body["nodes"][0]["world_bounds"]["max"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert_eq!(max, [1.0, 0.5, 0.5]);
        let r = call(
            &s,
            3,
            "tools/call",
            json!({"name": "apply", "arguments": {
            "scene": "a", "ops": [{"op": "node.create", "id": "m", "mesh": "bx"}]}}),
        );
        assert_eq!(r["result"]["isError"], true);
        let body: Value =
            serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "UNKNOWN_MESH");
        assert_eq!(body["error"]["path"], "/ops/0/mesh");
        let r = call(
            &s,
            4,
            "tools/call",
            json!({"name": "artifact", "arguments": {"id": "x"}}),
        );
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(
            call(&s, 5, "tools/call", json!({"name": "draw"}))["error"]["code"],
            RPC_PARAMS
        );
    }

    #[test]
    fn brief_drops_noise_and_keeps_decisions() {
        let full = json!({
            "ok": true, "revision": 3, "scene_hash": "0262740a0230f347b10f8acf1150d418",
            "elapsed_ms": 0.010173999999999999, "created": [], "warnings": [], "request_id": null,
            "outputs": [{"ok": true, "kind": "render", "render": {"adapter": "x", "ms": 50.9, "exposure_ev100": 8.12345},
                "artifacts": [{"id": "art_eb353494dc26773d555113067eefcc1b", "mime": "image/png",
                    "bytes": 9411, "pass": "color",
                    "objects": [{"node": "art_not_an_artifact", "clipped": false, "visible_pixels": 0,
                                 "projected_bounds": [-150.66100000000003, 1.0, 2.5, 3.0]}]}]}]
        });
        assert_eq!(
            brief(&full),
            json!({"ok": true, "revision": 3, "scene_hash": "0262740a0230",
                   "outputs": [{"kind": "render", "exposure_ev100": 8.12, "artifacts": [{"id": "art_eb353494dc26", "pass": "color",
                       "objects": [{"node": "art_not_an_artifact", "clipped": false, "visible_pixels": 0,
                                    "projected_bounds": [-150.661, 1, 2.5, 3]}]}]}]})
        );
        // Documented defaults and echoes go; non-default values stay.
        let insp = json!({"revision": 2, "scene_hash": "aaaaaaaaaaaaaaaa", "scene": "s", "request_id": "r",
            "outputs": [{"inspect": {"revision": 2, "scene_hash": "aaaaaaaaaaaaaaaa",
                "counts": {"nodes": 1, "skins": 0},
                "nodes": [{"id": "n", "visible": true, "world_rotation": [0.0, 0.0, 0.0, 1.0],
                           "world_scale": [1.0, 1.0, 1.0], "world_translation": [0.0, 2.0, 0.0]},
                          {"id": "h", "visible": false}]}}]});
        assert_eq!(
            brief(&insp),
            json!({"revision": 2, "scene_hash": "aaaaaaaaaaaa", "outputs": [{"inspect": {
                "counts": {"nodes": 1},
                "nodes": [{"id": "n", "world_translation": [0, 2, 0]}, {"id": "h", "visible": false}]}}]})
        );
        // Many copies are one entry, a few stay as they are.
        let shown = |i: i32| {
            json!({"node": format!("c_{i}"), "visible_pixels": if i == 4 { 0 } else { i },
                "projected_bounds": [i, 5, i + 10, 6 + i], "clipped": i == 9})
        };
        let ids = |to: i32| {
            (1..=to)
                .map(|i| json!(format!("c_{i}")))
                .collect::<Vec<_>>()
        };
        let made = [&[json!("a_1"), json!("c")][..], &ids(300)].concat();
        let many = json!({"ok": true, "created": made,
            "updated": ids(8), "outputs": [{"artifacts": [{"objects": (1..=20).map(shown).collect::<Vec<_>>()}]}]});
        let b = brief(&many);
        assert_eq!(b["created"], json!(["a_1", "c", "c_1..c_300"]));
        assert_eq!(b["updated"].as_array().unwrap().len(), 8);
        assert_eq!(
            b["outputs"][0]["artifacts"][0]["objects"],
            json!([{"node": "c_1..c_20", "seen": 19, "visible_pixels": 206,
                    "projected_bounds": [1.0, 5.0, 30.0, 26.0], "clipped": true}])
        );
        // A crowded picture tells of the largest in full, and of the others whether they show.
        let crowd: Vec<Value> = (0..40)
            .map(|i| {
                json!({"node": format!("thing_{}", i * 2), "object_id": i, "clipped": i == 39,
                    "visible_pixels": if i < 10 { 0 } else { i }, "projected_bounds": [i, 1.4, 2.6, 3]})
            })
            .chain((0..20).map(|i| json!({"node": format!("leaf_{i}"), "visible_pixels": 0})))
            .collect();
        let b = brief(&json!({"ok": true, "outputs": [{"artifacts": [{"objects": crowd}]}]}));
        let a = &b["outputs"][0]["artifacts"][0];
        assert_eq!(a["objects"].as_array().unwrap().len(), 12);
        assert_eq!(
            a["objects"][11],
            json!({"node": "thing_78", "clipped": true, "visible_pixels": 39,
                "projected_bounds": [39, 1, 3, 3]})
        );
        assert_eq!(a["also_seen"].as_array().unwrap().len(), 18);
        assert_eq!(a["also_seen"][0], "thing_20");
        assert_eq!(a["not_seen"], 30);
        let part = |i: usize| ["wall", "roof"][i % 2];
        let city: Vec<Value> = (0..100)
            .map(|i| {
                let name = match i {
                    99 => "town_line".to_owned(),
                    _ => format!("town_house_{}_{}", i / 2, part(i)),
                };
                json!({"node": name, "visible_pixels": 200 - i})
            })
            .collect();
        let b = brief(&json!({"ok": true, "outputs": [{"artifacts": [{"objects": city}]}]}));
        let a = &b["outputs"][0]["artifacts"][0];
        assert_eq!(a["also_seen"], json!(["town_house_* (87)", "town_line"]));
        // Failures keep everything an agent needs to fix the call.
        let err = json!({"ok": false, "error": {"code": "UNKNOWN_NODE", "path": "/ops/0/id",
                         "candidates": ["box"], "hint": "h"}, "outputs": []});
        assert_eq!(brief(&err), json!({"ok": false, "error": err["error"]}));
    }

    #[test]
    fn short_handles_resolve_and_structured_content_follows_the_version() {
        let s = McpServer::new(Runtime::new(Config::default()));
        call(
            &s,
            1,
            "initialize",
            json!({"protocolVersion": "2025-06-18",
            "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}),
        );
        let r = call(
            &s,
            2,
            "tools/call",
            json!({"name": "apply", "arguments": {
            "ops": [{"op": "mesh.box", "id": "b", "size": [1, 1, 1]},
                    {"op": "node.create", "id": "n", "mesh": "b"}],
            "outputs": [{"kind": "export", "format": "glb"}]}}),
        );
        let sc = &r["result"]["structuredContent"];
        let handle = sc["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
        assert_eq!(handle.len(), 16, "{sc:#}");
        assert!(sc.get("elapsed_ms").is_none());
        let text: Value =
            serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(&text, sc, "text and structured content agree");
        let a = call(
            &s,
            3,
            "tools/call",
            json!({"name": "artifact", "arguments": {"id": handle}}),
        );
        assert!(a["result"].get("isError").is_none(), "{a:#}");
        assert_eq!(
            a["result"]["structuredContent"]["mime"],
            "model/gltf-binary"
        );
        // Full detail is the protocol response unchanged.
        let r = call(
            &s,
            4,
            "tools/call",
            json!({"name": "inspect", "arguments": {"detail": "full"}}),
        );
        assert_eq!(
            r["result"]["structuredContent"]["scene_hash"]
                .as_str()
                .unwrap()
                .len(),
            32
        );
        let r = call(
            &s,
            5,
            "tools/call",
            json!({"name": "inspect", "arguments": {"detail": "all"}}),
        );
        assert_eq!(r["result"]["isError"], true);

        // A 2025-03-26 client gets no structuredContent.
        let s = McpServer::new(Runtime::new(Config::default()));
        call(
            &s,
            1,
            "initialize",
            json!({"protocolVersion": "2025-03-26",
            "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}),
        );
        let r = call(
            &s,
            2,
            "tools/call",
            json!({"name": "inspect", "arguments": {}}),
        );
        assert!(r["result"].get("structuredContent").is_none());
        // Every tool declares an output schema.
        let tools = call(&s, 3, "tools/list", json!({}));
        for t in tools["result"]["tools"].as_array().unwrap() {
            assert_eq!(t["outputSchema"]["type"], "object", "{}", t["name"]);
        }
    }

    #[test]
    fn downscale_keeps_the_average() {
        let mut src = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut src, 4, 2);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let px: Vec<u8> = (0..8).flat_map(|i| [i * 10, 100, 200]).collect();
            enc.write_header().unwrap().write_image_data(&px).unwrap();
        }
        let small = downscale_png(&src, 2).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(&small))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (2, 1));
        // Left block: pixels 0,1,4,5 -> red 0,10,40,50 -> 25.
        assert_eq!(&buf[..3], &[25, 100, 200]);
    }
}

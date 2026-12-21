# Persistent constraints for engine3d v1

**Design proposal for Claude and the owner · based on 103afdc · protocol version 1.** The new operations below require implementation. Existing requests keep their meaning. All choices below are proposed acceptance criteria unless explicitly marked future work.

## 1. Contract and rationale

A constraint is a named, persistent, one-way dependency. A driver supplies data. The follower owns an authored base transform and receives a derived pose. Moving the follower never pushes the driver. This makes a request explainable, bounds the work per sample, and avoids convergence, priority and warm-start differences. The first milestone is a table that changes height or position while its lamp stays on top, including after undo and export.

Add a sorted scene map of constraint ID to canonical definition. Use the existing global ID syntax and namespace, including scene kind checks, changes lists, suggestions and collision checks. Each of the ten creation verbs below **upserts by ID**. Replacement is whole-definition, even across constraint types. Omitted options reset to defaults. Return the ID in created or updated using existing conventions. No implicit matching by follower. Remove with `{"op":"constraint.delete","id":"support"}` (both fields required, unknown ID fails). Removal exposes the current authored base including tracks. No implicit bake. Delete then set the desired local transform in the same transaction to preserve a pose.

Each definition is a closed JSON object. Required fields are `op`, `id` and the fields in the Required column. All references are ID strings. `node` is a single follower node, `nodes` is an ordered array of at least two distinct follower node IDs, `camera` is an existing camera resource, and `target` is always a node ID. No creation by reference. Reject nulls, extra fields, nonfinite numbers and repeated members. References must exist when the op runs. Numeric values are f64. Vectors have exactly the indicated length. Axes are strings x, y or z. JSON examples below are individual ops.

| Op | Required | Optional with defaults | Writes |
|---|---|---|---|
| constraint.rest | node, target | offset=[0,0], gap=0 | XYZ |
| constraint.align | node, target, axis | face="center", to=face, offset=0 | axis |
| constraint.offset | node, target, offset (vec3) | none | XYZ |
| constraint.inside | node, target | margin=0 | XYZ |
| constraint.look_at | camera, target | up=[0,1,0] | camera aim and up |
| constraint.mirror | node, target | axis="x", plane=0 | XYZ |
| constraint.line | nodes, target | axis="x", gap=0 | axis per member |
| constraint.circle | nodes, target, radius | start_deg=0 | XZ per member |
| constraint.attach | node, target | point=[0,0,0] | XYZ |
| constraint.frame | camera, target | direction=[0,0.5,1], up=[0,1,0], aspect=1, margin=0.15 | camera eye, aim and up |

All coordinates are world metres except `point` in target local space. `offset` on rest is a vec2 in X,Z order. Face strings are min, center, max. Scalar gap and margin are nonnegative. Radius is positive. Plane, scalar align offset and start_deg are signed. Frame margin is dimensionless in [0,4], aspect is width/height in [0.05,20]. Direction and up are vec3. Apply current engine numeric limits too. The standalone constraint-op.schema.json checks shapes only. To regenerate fixtures in this folder with Python and jsonschema, run `python fixtures.py PATH_TO_REQUEST_SCHEMA` using schemas/request.v1.json from 103afdc. It rewrites the three example files and the proposed op schema, then compares the examples with this document. Use the same field types in the JSON Schemas, MCP and Python. No new required request fields.

### Geometry conventions

P is the node origin in world space. B=[L,H] is the exact world axis-aligned bounding box of the node's **own** transformed mesh vertices, C=(L+H)/2, w=H−L. Include hidden referenced nodes. No descendant aggregation. Use the same bounds routine as inspect, without its visibility filter. Apply a desired change of centre or face by translating P by the same delta. This works with off-centre imported meshes. An axis that is not written retains the incoming world origin coordinate. A reference to bounds requires a nonempty finite unskinned mesh. Point-only rules work on empty transform nodes. Reject a directly skinned follower or target for all ten rules in v1. Ordinary joints may drive or follow via their node transforms. Deform skins after solving joints. A proxy box can represent a group or an animated character. This avoids a hidden descendant or skin feedback loop.

### Equations

1. **rest** uses both boxes. Set C_f.xz=C_t.xz+offset and L_f.y=H_t.y+gap. Require the resulting XZ centre to lie within the target footprint, inclusive. Overhang is allowed. This follows horizontal moves and height edits with a single op. It promises a level AABB top, never a ray hit on a tilted, curved or hollow mesh.

`{"op":"constraint.rest","id":"support","node":"lamp","target":"table","offset":[0.2,0]}`

2. **align** uses both boxes. For axis a, F(B,min)=L[a], F(B,center)=C[a], F(B,max)=H[a]. Add F(B_t,to)+offset−F(B_f,face) to P_f[a]. Different axes compose. Positive offset always means positive world axis, even on a min face.

`{"op":"constraint.align","id":"sill","node":"pot","target":"ledge","axis":"y","face":"min","to":"max"}`

3. **offset** sets P_f=P_t+offset. The separation is the length of the supplied vector. It does not rotate with the driver. A scalar distance alone leaves infinitely many solutions.

`{"op":"constraint.offset","id":"boom","node":"mic","target":"actor","offset":[0,0.6,0]}`

4. **inside** uses both boxes. Per axis let lo=L_t+margin+w_f/2 and hi=H_t−margin−w_f/2. If lo>hi by more than the metre tolerance, fail. For smaller inversions collapse both to their midpoint. Set C_f=clamp(incoming C_f,lo,hi) componentwise. Reserve all three axes even when no clamp occurs. This is the closest legal position to the base at this sample. It can slide as the container moves. It never resizes or remembers the previous frame.

`{"op":"constraint.inside","id":"limit","node":"ball","target":"bin","margin":0.02}`

5. **look_at** keeps the authored camera eye and lens, aims at P_t, and uses the orthonormal basis below. Use an empty child as an aim marker. Aiming alone gives no framing guarantee. Camera resources remain separate from nodes.

`{"op":"constraint.look_at","id":"aim","camera":"cam","target":"marker"}`

6. **mirror** copies P_t except P_f[a]=2·plane−P_t[a]. This mirrors placement about a fixed world plane. It preserves follower rotation, mesh winding and scale. Avoid negative scale and unintended handedness changes.

`{"op":"constraint.mirror","id":"pair","node":"right","target":"left","axis":"x"}`

7. **line** uses member boxes and P_t. For axis a in input order, W=sum(w_i[a])+(n−1)·gap. Set L_i[a]=P_t[a]−W/2+sum over j<i of (w_j[a]+gap). Thus neighbouring faces have equal clear gaps even with unequal widths. The row can extend beyond the target. Use parents or align on free axes to carry the row vertically and in depth.

`{"op":"constraint.line","id":"row","nodes":["a","b","c"],"target":"shelf","gap":0.02}`

8. **circle** uses origins. θ_i=(start_deg mod 360)·π/180+2πi/n with nonnegative remainder and zero-based i. P_i.xz=P_t.xz+radius·(cos θ_i,−sin θ_i). Positive rotation about +Y goes from +X toward −Z. Preserve elevation and orientation. Adjacent chord distance s requires radius=s/(2 sin(π/n)). Four chairs 0.6 m apart use 0.4242640687119285 m. This rule never promises collision clearance.

`{"op":"constraint.circle","id":"ring","nodes":["a","b","c","d"],"target":"table","radius":1.1}`

9. **attach** sets P_f=(M_t·[point,1]).xyz for the fully solved target world matrix. The point follows rotation and scale. Follower orientation stays independent. Use parenting for full transform inheritance.

`{"op":"constraint.attach","id":"socket","node":"badge","target":"door","point":[0.4,0,0]}`

10. **frame** fits the target's own B every sample. Use the camera's authored vertical FOV, near and far. Set target=C_t and back=normalize(direction). For look_at use back=normalize(eye−P_t). For both compute right=normalize(normalize(up)×back), trueUp=back×right. Store trueUp and look along −back. Reject vector length <1e−9 or normalized cross length <1e−6. No arbitrary pole fallback.

For frame, v=tan(vertical_fov_deg·π/360)/(1+margin), h=aspect·v. For each of eight corners q measured relative to C_t let z=q·back. Set d=max over corners of z+max(near, |q·right|/h, |q·trueUp|/v). Set eye=C_t+d·back. Fail if any d−z exceeds far beyond tolerance. This reuses the camera.frame fit geometry but keeps clipping and lens constant for GLB. Guarantee geometric fit at the specified aspect and wider, without promising visibility through occluders. On a narrower render keep the pose and emit warning CONSTRAINT_ASPECT with camera ID and required aspect. Never let render resolution change the solved camera.

`{"op":"constraint.frame","id":"follow","camera":"cam","target":"car","direction":[0,0,1]}`

## 2. Evaluation and state

### When and where

Extend the shared scene evaluator in crates/scene/src/eval.rs to return a fallible solved pose including cameras and diagnostics. Keep the unconstrained path unchanged. Every consumer uses this evaluator, including inspect, check, skin binding, camera.frame, rendering and GLB. A constrained scene may evaluate the whole graph for each sample in v1. Filters restrict reporting only. Cache only immutable results keyed by scene identity plus exact sample (rest is distinct from zero). Never read a previous sample as input.

1. Apply ops to the staged copy in request order. Validate syntax, IDs and reference kinds immediately. Keep existing op errors. Defer ownership, cycle, mesh eligibility and numerical solve until the final staged state. Ops that read a pose (one-shot camera.frame and skin binding) first solve the staged prefix at the requested sample, including rest for binding. An invalid prefix at such a read fails that op. Later edits do not rerun a one-shot op.
2. Before publishing a changed scene solve **rest only**, with no tracks. On any failure discard all staged data including change lists, revision increment, undo/redo edits and log append. Keep existing request ID handling. Reuse the immutable verified snapshot for history restores. No track-range scan at commit. Long clips and fractional samples make a universal promise impractical.
3. For each sampled pose use existing local TRS track sampling first, including endpoint holds. Run the same solver at fractional times too. Inspect/check without frame use rest. Render defaults to [0]. A failed sample fails that output only. Preflight all sampled frames before writing any artifacts for it. Do not undo the transaction, invalidate other outputs, skip a bad frame or substitute rest. Use requested frame order, then ascending order for export.
4. Collect one writer per (node, world translation axis) and one aim writer per camera. Even identical writers conflict. No priorities or iteration. A constraint may read its follower's incoming values, never its own solved result. Two constraints can write disjoint axes because all node writers are pure translations. A constraint with the same target and follower is a cycle.

### Graph and algorithm

Build vertices for all nodes and cameras. Add parent→child and target→each follower edges, including camera followers. A line also needs every member's **incoming width**, which depends on its parent's solved matrix and sampled local linear part, never on any member's solved translation. In v1 disallow ancestor/descendant pairs within a single line (error CONSTRAINT_UNSUPPORTED on the later array index). Edges from every member parent to every member can be represented in linear space by one synthetic width vertex per line, parents→width→members. Roots have identity parents. A circle does not read member widths. A target may be a follower's parent. Deduplicate edges, keeping provenance. Reject even axis-disjoint cycles to avoid a much more complicated component graph.

Use Kahn's algorithm. Pop the smallest ready key by (node=0, width=1, camera=2, then raw UTF-8 ID bytes within kind). On failure run ordered depth-first search on remaining vertices and sorted outgoing edges. Report the first back-edge loop, including the closing ID and the contributing constraint IDs. Use an explicit stack for deep scenes. Graph construction and traversal cost O((V+E) log(V+E)) plus geometry work. Compute member widths once with the sampled local TRS and parent matrix. Cache input-order prefix sums. Never re-sum the row per book.

At each node form M0=M_parent·TRS(sampled). Evaluate all owned components from this same incoming pose and already solved targets. Merge in constraint ID order. For constrained nodes convert desired world origin P' back to local via inverse(M_parent)·[P',1]. Leave local rotation and scale unchanged. Recompose the world matrix for descendants. Do not decompose a sheared world matrix. Fail if parent linear columns have zero length, their normalized absolute determinant is ≤1e−12, or inverse/result is nonfinite. Unconstrained descendants use normal multiplication. A world-axis change may alter several local fields under a rotated parent. Evaluate cameras after their targets, then skin using solved joints.

Verify final postconditions without another solve. Use f64, stable CPU iteration and the engine's pinned math path. No randomization, hash-map iteration, unordered floating reductions, GPU calculations or frame-to-frame accumulation. Tolerance ε=1e−6 m absolute per world coordinate, angular tolerance 1e−6 rad. Use atan2(norm(cross),dot) for unit directions. A hard residual beyond tolerance fails. No partially satisfied success. Near-threshold portability should be tested on supported platforms. Do not promise bit-identical GPU images.

### Authorship, edits and repeatability

- Constraints override sampled translation on owned world axes. Other world coordinates come from the sampled local transform through the solved parent. Scale and rotation tracks stay live, so a changing width can reflow a row. Preserve all pre-existing tracks and authored TRS even if fully masked. Track deletion exposes rest underneath constraints.
- Accept node.update.translation and track.set translation as edits to the **base**. To prevent silent no-ops add a response warning CONSTRAINT_MASKED identifying node, axes and writer IDs when either is authored while constrained. Also warn when an existing translation track first becomes masked by a new or changed writer. Emit one warning per affected resource in ID order. For inside say “clamped” since base values still matter. A new node's initial translation does not warn. Camera upserts likewise edit the base and warn about overridden fields if already constrained. Evaluate masking against final writers, omitting deleted subjects. For replacing a constraint, edit its parameters by resending its full definition. No offsets inferred from a drag. Never rewrite keys on solve.
- A node.delete, including recursive deletion, fails immediately if the deletion set intersects a constraint's target or follower list. Delete or retarget the relation first, even if deleting both ends. Preserve existing validation precedence for other deletion errors. Reparenting changes the incoming pose and graph. node.pattern copies base values under existing rules, never copies constraints. Mesh edits, replacement or removal revalidate affected bounds. Hidden targets remain active. Point and directional lights have no new dependency semantics.
- Store canonical definitions with explicit defaults (resolve to=face), finite numbers, negative zero normalized to zero and start_deg reduced to [0,360). Keep direction/up as supplied, without derived normalization in the hash. Preserve member array order. Store in BTreeMap, skip the entire field when empty as with skins. No solved matrices, caches, warnings, graph order or residuals in the BLAKE3 input. Hash changes for authored intent even if pose matches. Reuse existing canonical transaction log, request retry, replay, undo and redo. No generated node.update log entries. Use existing authored change lists. A moved dependent is visible through inspect without being marked as an authored update.
- All new fields on existing responses are additive and omitted when empty. Use existing warning carriers and element types with a stable code prefix for string warnings. In compact MCP mode retain error paths, hints, writer IDs and status. Expose the new fields in schemas and tool help. Preserve old no-constraint golden hashes and response shapes.

## 3. Check and interchange

**check** uses solved geometry. Keep real intersection, duplicate and support findings, even for constrained nodes. A positive gap can be intentional. Do not invent a global exemption. For support and overlap use all eligible scene context before filtering by selected nodes and descendants. Emit a finding if any affected node is selected. Withhold fixes that move unselected nodes. Withhold an entire multi-op fix if it would write a constrained translation or move an ancestor with a constrained descendant, or if the moved node/subtree is a driver. Include blocking IDs and advice to inspect the relation in the issue message. Preserve the existing empty fix convention. Never suggest deleting a constraint automatically. A failed solve is an output error, never a clean check. Regression case: inspecting only a supported lamp must not suggest dropping it through the tabletop.

**GLB** contains evaluated TRS, without an editable constraint graph. Add CONSTRAINT_BAKED to export warnings when any definition is present. Include the same warning in bridge metadata if that format carries warnings. No new import semantics. Reimport restores sampled motion only.

- With animation=false or no tracks, write solved rest locals and evaluated camera roots. With animation=true and tracks, also bake every constrained follower's local translation (full vector, including free axes) and each constrained camera's world translation and local-to-world rotation as root channels. Replace any original channel for that same property. Keep unrelated channels, ancestor animation, rotations, scale, skin bind matrices and original track interpolation intact. Camera local axes are right, trueUp, back. Use normalized XYZW quaternions with consecutive dot products ≥0 by sign flip. For first sample use positive first nonzero component in W,X,Y,Z order. Retain lens, clipping and existing camera root IDs.
- Use every integer tick from the smallest to largest scene key inclusive, at the existing exporter time origin and fps. Use LINEAR on baked channels (glTF rotation interpolation). One sample is legal. Guarantee integer samples only within f32 precision. Warn CONSTRAINT_SAMPLED that subframe motion, especially STEP jumps, may differ. Preserve normal static export even if an unrequested animated pose would fail.
- Proposed per-export limits: 10,000 ticks and 1,000,000 total baked channel samples, counting two per camera per tick. Use checked wide arithmetic before allocating. On overflow or exceeded limit fail just that export with CONSTRAINT_BAKE_LIMIT. Do not truncate. If an existing tighter exporter limit applies, retain it.

## 4. Diagnostics and inspection

**Error contract.** Retain ErrorInfo.code, message, path, hint, id and op_index. Add optional `constraints` (ordered ID array), `cycle` (closed resource ID walk), `frame` (failed numeric sample) and `axes` (lowercase string in xyz order). Omit irrelevant fields. Use id for the offending resource, include actual and required measurements with units in message. JSON Pointers are zero-based and relative to the original request. Per-op errors use existing parse, missing-field, INVALID_VALUE, DUPLICATE_ID, WRONG_KIND, UNKNOWN_NODE and UNKNOWN_CAMERA handling. A malformed vector element points at its index. For omitted fields use the enclosing object if the current decoder cannot name a missing key.

| Code | Example path | Condition and actionable hint |
|---|---|---|
| UNKNOWN_CONSTRAINT | /ops/0/id | Missing deletion ID. Inspect constraints and use one of the listed IDs. |
| CONSTRAINT_CONFLICT | /ops/3/axis | Two writers of x. Name both. Change axis or replace the first ID. For a group point to /ops/3/nodes/1, for an all-axis writer /ops/3/node, for a camera /ops/3/camera. |
| CONSTRAINT_CYCLE | /ops/2/target | Driver loop. Name loop in order. Remove the closing dependency or choose an independent target. A reparent can instead point at /ops/2/parent. |
| CONSTRAINT_IN_USE | /ops/0/id | Deletion would break references. List all blocking IDs and suggest constraint.delete first. |
| CONSTRAINT_BOUNDS | /ops/1/target | Required mesh absent or empty. Supply a mesh or proxy. Use node or nodes/i for a follower. |
| CONSTRAINT_UNSUPPORTED | /ops/1/nodes/1 | Nested line members or directly skinned endpoint. Use siblings or an unskinned proxy. |
| CONSTRAINT_UNREACHABLE | /ops/1/margin | Container too small. Report required and available spans. Enlarge target or decrease margin. For rest outside footprint use offset/i, for coincident aim use target, for parallel basis use up, for insufficient far use camera. |
| CONSTRAINT_SINGULAR | /ops/4/scale/1 | Parent cannot be inverted. Restore nonzero independent scale axes or reparent. |
| CONSTRAINT_RESIDUAL | /ops/2/node | Nonfinite calculation or failed verification. Report relation, axis and residual. Reduce world magnitude or extreme scales. |
| CONSTRAINT_BAKE_LIMIT | /outputs/0/animation | Bake budget exceeded. Reduce key range or export with animation=false. |

**Provenance.** First use immediate errors in op order. On staged validation check eligibility, writer collisions, cycles, then numerical evaluation. For ties visit definitions in ID order, array members in supplied order, axes xyz. For conflict attribution visit surviving old definitions first by ID, then surviving authored definitions in op order so the later writer fails. For a cycle blame the latest changed edge on the reported loop. For a width edge the contributing edits include the line definition and member parent assignment. Collapse synthetic width edges in the reported walk into parent→member, naming the line. For other failures carry source pointers for the input fields that determine the failed predicate, including upstream transforms, mesh assignments, sampled track keys and definitions. Prefer the latest contributing op in this request, never an unrelated final op. Within a definition prefer the specific parameter in the table, then the implicated reference when defaulted. For upstream edits use the changed component if unique, else the containing field. Fall back to the enclosing triggering op for generated resources. Never point into an old request.

For an output evaluation error use /outputs/i/frame or /outputs/i/frames/j, or /outputs/i/animation for export. If the field is implicit use /outputs/i. Include failed frame and definition IDs. Do not double-prefix the runtime's output path. An inspect failure returns error details, no partial pose. To diagnose a bad frame, inspect rest for the definition. Every successful pose has only satisfied hard constraints.

Example conflict for a second x align on book:

```json
{"code":"CONSTRAINT_CONFLICT","id":"book","op_index":3,"path":"/ops/3/axis","constraints":["row","edge"],"axes":"x","message":"row and edge both set book.x","hint":"Remove book from row or choose a free axis for edge."}
```

### InspectReport

No new request flag. Add `inspect.constraints` sorted by ID, omitted if empty. With a nodes filter include a whole relation if a reported node is any endpoint, including a camera's target. No transitive expansion in the report. Solve all dependencies regardless of filtering. Keep current camera listing rules and show solved eye and target. Add `base_translation` (authored rest local) and `local_translation` (solved local at sample) only on constrained node followers. Existing world fields show the solved pose. For constrained cameras add solved `up` and authored `base_eye`, `base_target`, `base_up`. No extra warnings on every read.

Each relation reports a directly reusable `op` object with defaults omitted, `writes` ("x", "y", "z", "xz", "xyz", "aim" or "eye+aim"), `satisfied` boolean and `error_m` maximum absolute positional residual across members/components. For a camera also report `error_rad` as the larger angular error of back and trueUp. Look-at position uses target-point and unchanged-eye error. Frame includes eye/target and positive clip or frustum excess in metres. Inside uses maximum positive containment violation and deviation from the projected base. Rest includes footprint excess. Line checks each computed min face. Other rules use their defining equations. Add `gap_m` for rest (measured vertical separation) and line (smallest measured adjacent gap). Do not round before testing. For failed samples ErrorInfo is authoritative. There is no valid unsatisfied row in strict v1.

```json
{"constraints":[{"op":{"op":"constraint.rest","id":"support","node":"lamp","target":"table"},"writes":"xyz","satisfied":true,"error_m":0,"gap_m":0}]}
```

## 5. Complete requests

These files are proposed protocol fixtures. After implementation run each in a fresh scene with the normal CLI, for example `engine3d apply dining.json --out out`. Render results require a working adapter. Use the artifact API for in-memory images and GLB. No new lighting setup is needed with the default studio preset.


### Dining set

Four chairs follow the table in XZ. Their backs inherit rotations. The lamp follows the tabletop in XYZ and its hood follows by parenting. The one-shot camera sees the solved layout. The lamp here is geometry, not a driven point light.

```json
{"version":1,"scene":"dining",
  "ops":[
    {"op":"mesh.box","id":"slab","size":[1.4,0.1,1.4]},
    {"op":"mesh.box","id":"post","size":[0.3,0.7,0.3]},
    {"op":"node.create","id":"table","mesh":"slab","translation":[0,0.75,0]},
    {"op":"node.create","id":"base","mesh":"post","parent":"table","translation":[0,-0.4,0]},
    {"op":"mesh.box","id":"seat","size":[0.46,0.46,0.46]},
    {"op":"mesh.box","id":"back","size":[0.06,0.48,0.46]},
    {"op":"node.create","id":"east","mesh":"seat","rotation_euler_deg":[0,0,0],"translation":[0,0.23,0]},
    {"op":"node.create","id":"east_back","mesh":"back","parent":"east","translation":[0.2,0.47,0]},
    {"op":"node.create","id":"north","mesh":"seat","rotation_euler_deg":[0,90,0],"translation":[0,0.23,0]},
    {"op":"node.create","id":"north_back","mesh":"back","parent":"north","translation":[0.2,0.47,0]},
    {"op":"node.create","id":"west","mesh":"seat","rotation_euler_deg":[0,180,0],"translation":[0,0.23,0]},
    {"op":"node.create","id":"west_back","mesh":"back","parent":"west","translation":[0.2,0.47,0]},
    {"op":"node.create","id":"south","mesh":"seat","rotation_euler_deg":[0,270,0],"translation":[0,0.23,0]},
    {"op":"node.create","id":"south_back","mesh":"back","parent":"south","translation":[0.2,0.47,0]},
    {"op":"mesh.cylinder","id":"stem","radius":0.06,"height":0.3},
    {"op":"node.create","id":"lamp","mesh":"stem"},
    {"op":"mesh.cylinder","id":"shade","radius":0.17,"top_radius":0.1,"height":0.18},
    {"op":"node.create","id":"hood","mesh":"shade","parent":"lamp","translation":[0,0.24,0]},
    {"op":"constraint.circle","id":"ring","nodes":["east","north","west","south"],"target":"table","radius":1.1},
    {"op":"constraint.rest","id":"support","node":"lamp","target":"table"},
    {"op":"camera.frame","id":"view"}
  ],
  "outputs":[
    {"kind":"inspect"},
    {"kind":"check"},
    {"kind":"render","camera":"view"}
  ]
}
```

### Shelf with mixed-width books

The parent carries height and depth. The row owns only X. The shelf top and book bottoms meet at y=0.04. The centre book is wider, so the centre distances differ.

```json
{"version":1,"scene":"books",
  "ops":[
    {"op":"mesh.box","id":"board","size":[0.8,0.04,0.3]},
    {"op":"node.create","id":"shelf","mesh":"board","translation":[0,0.02,0]},
    {"op":"mesh.box","id":"a_mesh","size":[0.08,0.24,0.18]},
    {"op":"node.create","id":"a","mesh":"a_mesh","parent":"shelf","translation":[0,0.14,0]},
    {"op":"mesh.box","id":"b_mesh","size":[0.12,0.24,0.18]},
    {"op":"node.create","id":"b","mesh":"b_mesh","parent":"shelf","translation":[0,0.14,0]},
    {"op":"mesh.box","id":"c_mesh","size":[0.1,0.24,0.18]},
    {"op":"node.create","id":"c","mesh":"c_mesh","parent":"shelf","translation":[0,0.14,0]},
    {"op":"constraint.line","id":"row","nodes":["a","b","c"],"target":"shelf","gap":0.02}
  ],
  "outputs":[
    {"kind":"inspect"},
    {"kind":"check"}
  ]
}
```

### Moving car and following camera

The block car travels 4 m in two seconds. The camera targets the box centre with constant framing. At frame 30 its eye is approximately [0,0.5,2.578461].

```json
{"version":1,"scene":"follow",
  "ops":[
    {"op":"mesh.box","id":"body","size":[2,1,1]},
    {"op":"node.create","id":"car","mesh":"body","translation":[-2,0.5,0]},
    {"op":"track.set","node":"car","path":"translation","keys":[[0,[-2,0.5,0]],[60,[2,0.5,0]]]},
    {"op":"camera.look_at","id":"cam","eye":[0,0.5,5],"target":[0,0.5,0],"vertical_fov_deg":60},
    {"op":"constraint.frame","id":"follow_car","camera":"cam","target":"car","direction":[0,0,1],"margin":0.2}
  ],
  "outputs":[
    {"kind":"inspect","frame":30},
    {"kind":"render","camera":"cam","frames":[0,30,60],"size":[512,512]},
    {"kind":"export","format":"glb","animation":true}
  ]
}
```
## 6. Acceptance suite

Each numbered case is independent. Use fresh scenes and centred axis-aligned boxes with identity scale and rotation unless stated. Positions are world metres except authored local updates. For numeric assertions use absolute 1e−6 per coordinate, gap or radian, 1e−5 for decoded GLB sample coordinates and angles. Compare IDs, paths, codes, counts, booleans, hashes and revision deltas exactly. All failing edit cases must preserve prior revision, hash, history cursor and log length. Successful solves must report satisfied=true and residuals within tolerance.

1. **Dining and scoped check.** Run dining.json. Lamp centre (0,0.95,0), hood centre (0,1.19,0). Chair XZ in supplied order (1.1,0),(0,−1.1),(−1.1,0),(0,1.1), all Y=0.23. Check only lamp. No FLOATING fix. Then node.update table translation [2,0.75,3] and scale [1,3,1]. Expect lamp (2,1.05,3), east (3.1,0.23,3). No automatic camera refit.
2. **Row reflow.** Run books.json. Expect X=(−0.13,−0.01,0.12), bottom Y=0.04 and two 0.02 gaps. Set b.scale=[1.5,1,1]. Expect X=(−0.16,−0.01,0.15). Reverse nodes by upserting row with [c,b,a] and gap=0.02. Expect c leftmost and a rightmost, same gap, one definition.
3. **Faces and free axes.** Unit follower f initially (9,8,7), target t size (4,2,2) at (1,1,0). Align f.minY to t.maxY plus 0.1 and f.centerX to t.centerX. Expect (1,2.6,7). Set f.translation=[2,3,4]. Expect (1,2.6,4), CONSTRAINT_MASKED naming xy. Delete Y rule. Expect (1,3,4).
4. **Attachment versus offset.** Parent p at (1,0,0), +90° around Y, scale (2,1,1). Child target t at local (1,0,0). Attach root a to t point [1,0,0]. Offset follower b parented under p from t by [1,0,0]. Expect a=(1,0,−4), b=(2,0,−2), b local=(1,0,1). Verify unchanged rotations and scale.
5. **Mirror chain.** Create a=(3,4,5), b and c at origin. Declare c offset from b by [0,1,0] before declaring b mirror of a across x=1. Expect b=(−1,4,5), c=(−1,5,5). Changing a.x to 2 puts c at (0,5,5).
6. **Containment and failure.** A unit cube at (3,−3,0) inside a centred size (4,4,4) box with margin 0.25 ends at (1.25,−1.25,0). Upsert same definition as op 0 with margin 1.6. Expect CONSTRAINT_UNREACHABLE at /ops/0/margin with required 4.2 and available 4.
7. **Writer collision.** In books, op 0 moves shelf to (1,0.02,0). Op 1 creates align edge on a.x targeting shelf. Expect CONSTRAINT_CONFLICT at /ops/1/axis, IDs [row,edge], axes x. Shelf and row remain unchanged. Replacing op 1 with a y align min to max succeeds.
8. **Cycles.** Given a,b, op 0 offsets b from a by [1,0,0], op 1 offsets a from b by [1,0,0]. Expect CONSTRAINT_CYCLE at /ops/1/target and walk [a,b,a]. Separately commit op 0 alone then parent a under b. Expect same code at /ops/0/parent.
9. **Deletion and replacement.** With the one-way a→b offset from case 8, delete a. Expect CONSTRAINT_IN_USE at /ops/0/id. Delete the relation then a in one request. Expect b at its old authored origin. Repeat from pre-delete state deleting b first, same failure. Recursive ancestor deletion must also fail.
10. **Camera fit and seek order.** Run follow.json. For frames 60,0,30,30 in that order, centres X=2,−2,0,0. Eye=(X,0.5,2.5784609691), target=(X,0.5,0). All eight projected corners satisfy |NDC x| and |NDC y| ≤1/1.2+1e−6. Repeated samples identical. A 256×512 render warns CONSTRAINT_ASPECT and leaves the pose unchanged.
11. **Frame-only failure.** Camera at (0,0,0) initially looking at (0,0,−1). Rule look_at aims at a marker with rest (0,0,−1) and linear translation keys at 0 and 2 of (0,0,−1) and (0,0,1). Request rest inspect, render frames [0,1,2], inspect frame 2. Commit succeeds. Output 1 alone fails CONSTRAINT_UNREACHABLE at /outputs/1/frames/1 with frame=1 and zero artifacts. Output 2 looks along +Z. Separately set up=[0,0,1] at rest. Fail at /ops/0/up.
12. **Animated base under clamp.** Unit cube inside a centred size (3,3,3) box with margin 0. Base translation keys X=−2 at 0 and +2 at 4, Y=Z=0. Sample frames 4,0,1.5,2. Expect X=1,−1,−0.5,0 via evaluator. Delete rule and sample frame 4 again. Expect 2.
13. **Hash, undo and retry.** Start with two coincident unit boxes. Record H0. Add x centre align with request_id r and record H1. Same pose, H1 differs. Retry r with identical payload. No revision increment. Undo restores H0, redo H1. Replay via CLI, MCP full and Python yields H1. In a fresh equivalent scene specify both center faces and offset 0 explicitly. Expect H1. Without constraints compare old golden hashes byte for byte.
14. **GLB bake.** Decode follow.json export. Expect camera root translation and rotation channels each at 61 ticks from 0 through 2 s. Verify view basis and positions against solved poses at all ticks. With animation=false expect zero animation channels and solved rest eye (−2,0.5,2.5784609691). Change last key to 10000. Animated export alone fails CONSTRAINT_BAKE_LIMIT and creates no file.
15. **Domain and provenance.** In dining, upsert support with offset [0.8,0]. Expect CONSTRAINT_UNREACHABLE at /ops/0/offset/0. In a separate request clear table.mesh with null then append an unrelated material.create. Expect CONSTRAINT_BOUNDS at /ops/0/mesh. In books repeat b as the third row member. Expect INVALID_VALUE at /ops/0/nodes/2. Validate all three paths and no partial edits.

Run the project check script and report skipped checks. Add schema round trips and a runnable example to the normal examples suite. Keep timing comparisons separate for unconstrained scenes, solving a long chain, and reflowing a wide row. No speed claims without matched work.

## 7. Boundaries and owner decisions

The protocol is intentionally limited to one-way hard rules. No physics, collision avoidance, force equilibrium, soft priorities, general equation solving, IK, mesh reflection, surface raycasts, editable procedural history, automatic chair yaw, constraint weight tracks, camera smoothing, animated lights or live constraint interchange. No external solver dependency or GPL source is needed.

The following are product decisions for the owner. The proposed defaults above allow a prototype and tests while these remain open.

- Is a level bounding-box promise acceptable for the word rest, or should the public name explicitly say bounds before release? Curved and perforated supports are the important counterexamples.
- Should a direct edit to fully driven translation eventually fail instead of updating a recoverable base with a warning? Try both with agents doing multi-step revisions.
- Should removal eventually offer an explicit keep-pose option, and at which frame? Current deletion exposes the base and never discards keys.
- Are the proposed GLB budgets appropriate for real clips? Should interchange preserve editable definitions in a future versioned sidecar?
- Which user task should drive the next expansion: node orientation, fitting a whole subtree, or animated light attachment? Keep each separate from this first contract.

**Suggested implementation order.** First land a vertical slice covering rest, delete, dependency validation, shared poses, inspect/check and history. Then add the remaining translation rules and group widths, followed by camera evaluation and GLB baking. Gate release on the full suite. Keep existing camera.frame and node.pattern as one-shot conveniences.


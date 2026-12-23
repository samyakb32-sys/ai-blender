# Constraints: decisions and status

ChatGPT's design is in [`constraints/SPEC.md`](constraints/SPEC.md). Its fixtures, the
op schema and a fixture validator are kept with it. The design was written against
commit 103afdc. Claude reviewed it against the branch after spot lights. The owner then
asked Claude to make the open calls ("do it as you like").

This file records those calls and what is built. Where it and the spec differ, this file
wins.

## Decisions

| # | Spec | Decision | Why |
|---|---|---|---|
| 1 | Boxes use the node's own mesh only | Add `bounds`: `self`, `subtree` or `auto` (the default: own mesh if any, else subtree) | Imported models and groups usually have a meshless root. With own-mesh boxes they could not rest or be framed at all. A follower's subtree box may not contain another constrained node (`CONSTRAINT_UNSUPPORTED`). This avoids the feedback loop the spec worried about. A target's subtree adds every member as a dependency. |
| 2 | `rest` drives X, Y and Z | Keep X, Y and Z as the default. Add `slide: true`, which drives Y only and keeps the node's own X and Z | Following the table is the useful default. Without `slide`, an agent that moves a resting object gets only a warning. With `slide`, `node.update` moves the object across the top. The centre must stay over the top in both modes. |
| 3 | New `CONSTRAINT_IN_USE` | Reuse `IN_USE`, with `constraints` and a `constraint.delete` hint | Agents already handle `IN_USE` (skin joints). One code with one meaning is easier to handle. |
| 4 | `CONSTRAINT_CYCLE` for loops closed by reparenting | Kept as specified. `PARENT_CYCLE` stays for pure parent loops | A loop that runs through a constraint needs the constraint walk. |
| 5 | `constraint.frame` versus `camera.frame` | Resolved in the fourth slice: both share one fit (`framing.rs`), and authored clipping stays fixed | Today's `camera.frame` sets near and far itself. Same inputs should give the same pose. |
| 6 | Warnings as objects | String warnings with a `CODE: ` prefix (`CONSTRAINT_MASKED: ...`) | `warnings` is `Vec<String>` in protocol v1. Changing that would break every client. |
| 7 | Fractional frames in acceptance case 12 | Fractional samples are internal (`Pose::try_evaluate_nodes`). Requests use whole frames | Output `frame` and `frames` are integers in protocol v1. |
| 8 | Masked warning on any translation edit | Warn only when an edit changes a driven axis's value, or when a translation track becomes masked | `node.update` takes a whole vector, so moving a sliding book in X and Z resends its unchanged Y. |
| 9 | Point and directional lights have no dependencies | The same applies to spot lights, which arrived after the spec. Resolved: spot lights are aimed by `constraint.look_at` with `light` (decision 16) | Light targets are applied once today. |
| 10 | Owner questions in spec section 7 | `rest` keeps its name and promises a level bounding box. A driven-axis edit warns (no strict mode yet). Delete exposes the base pose, with no keep-pose option yet. Proposed GLB budget accepted (10,000 frames and 1,000,000 channel samples, a camera counting two). | These are the spec's proposals. Nothing has shown a need to change them. |
| 11 | ORIENTATION.md: point lights in `look_at` get an aim that inspect reports but nothing uses | Point lights will be rejected with `WRONG_KIND` (owner decision) | An aim with no visible effect misleads agents. A spot light is the light that has a direction. |
| 12 | ORIENTATION.md: a dependency graph per quantity (origin, rotation, box) | One vertex per node (owner decision). Inside a node: origin rules, then rotation, then box rules. An aim from the origin plus a box rule on the same node is rejected as a cycle, as the proposal also does | The split graph only adds rare cases (B offset from A while A aims at B), at the cost of a larger solver. It can be added later if scenes need it. |
| 13 | ORIENTATION.md: `yaw` alone turns about the node's sampled top | About world +Y | Moving along the turning axis keeps the heading, so a chair can rest on the floor (`slide`) and yaw to a table without a cycle. Tilt is still kept: the heading change is applied on top of the sampled rotation. |
| 14 | Quaternion sign | `inspect` reports `world_rotation` with W ≥ 0, and solved local rotations are stored with W ≥ 0 | One answer per rotation, for agents comparing values. |
| 15 | FRAMING.md: cameras and lights in the dependency graph | Cameras and spot lights are sinks: nothing can target them, so they are solved after every node, from the solved pose | No cycle can pass through a camera or light, and node solving is unchanged. |
| 16 | Follower kinds for `look_at` | `constraint.look_at` takes exactly one of `node`, `camera` or `light`; none is `INVALID_VALUE` at `node`, a second is `INVALID_VALUE` at that field | The field names the kind, so a camera and a node with similar names are never confused, and errors point at the right field. |
| 17 | FRAMING.md: rendering animated constrained views | A render with constrained cameras or spots draws each frame in its own pass with that frame's views, then restores camera x frame x pass order; stats are summed | The renderer takes one camera set per call. Shadow maps are not reused across frames in this case. |
| 18 | SPEC.md: `line` measures each member's own box | `line` takes `bounds` like the other box rules (default `auto`), so a meshless chair or book group can stand in a row | Same reason as decision 1. The row centre is still the target's origin, as the spec says. |
| 19 | SPEC.md: line widths use the members' sampled rotation | Row members cannot also be turned by `look_at`, `upright` or `yaw` (`CONSTRAINT_UNSUPPORTED`, hint: row the parents, turn children) | Each member's place depends on the others' widths. A turned member would be measured one way for its own place and another way for its neighbours'. Rejecting it keeps the row exact. `circle` reads only origins, so `circle` plus `yaw` works (chairs round a table facing it). |
| 20 | Conflict path | A conflict now points at the field that owns the axis in each op: `axis` for `align` (SPEC case 7), `nodes/<i>` for a row or ring member, `node` otherwise | The path should name what to change. |
| 21 | Skinned followers and targets are rejected for every rule | Kept for every node rule and for camera or spot `look_at` targets (`CONSTRAINT_UNSUPPORTED`). `constraint.frame` may target a skinned node | A skinned mesh is drawn from its joints, so its own origin says nothing about where it appears: aiming at it, or moving it, has no visible meaning. Framing measures the deformed vertices at each frame, so it frames a character correctly. The hint points at a joint or marker. |
| 22 | Conflict `causes` list existing constraints first, then in op order | Constraint ID order | Deterministic without storing a creation counter in the model, the hash and the history. The error path and per-cause fields already name the new op. |
| 23 | Cycle tie-break by kind (node, width, camera); width edges named in the walk | Tie-break by ID only; the walk names nodes and the constraints that link them | Cameras and lights are solved after all nodes, so they can never be in a loop and the kind order changes nothing. |
| 24 | `CONSTRAINT_IN_USE`; member errors at `nodes/k` | Unchanged (decision 3, decision 20) | Recorded again after the gap review: one `IN_USE` code across the engine, and the path names the member to change. |

## Built (first slice)

- `constraint.rest` and `constraint.delete`. Definitions are stored with defaults made
  explicit and -0 normalised. They are left out of the hash when there are none, so old
  scenes keep their hashes.
- `crates/scene/src/constrain.rs`: dependency order with Kahn's algorithm (smallest ID
  first); conflict and cycle detection with the loop walk; exact own or subtree boxes; the
  world-to-local conversion under the solved parent, with singular-parent checks; a
  residual check.
- Commit-time solve at rest, which discards the batch on failure. Errors are blamed on the
  latest op that caused them (the constraint's field, or the node's `mesh`, `parent`,
  `translation` or `scale`).
- Every reader uses the solved pose: `inspect` (with constraint reports and base and local
  translations), `check` (whole-scene support, and no fixes for constrained nodes),
  `camera.frame` and `skin.create` within a batch, render (all frames checked before any are
  drawn), and GLB (solved rest pose plus baked translation channels).
- Tests: `crates/runtime/tests/constraints.rs` (10 cases, drawn from acceptance cases 1, 8,
  9, 13 and 15 with rest in place of the other rules). Example:
  `examples/constraints_dining.jsonl`.

## Built (second slice: translation rules)

- `constraint.align`, `constraint.offset`, `constraint.attach`, `constraint.inside` and
  `constraint.mirror`, sharing the first slice's ordering, conflict, cycle, blame, report,
  render and export paths. Box rules (`align`, `inside`) take `bounds`; point rules
  (`offset`, `attach`, `mirror`) use origins only, so they need no mesh.
- `align` writes only its axis, so rules on different axes of one node combine (for
  example `rest` with `slide` plus `align` on X); a second writer of an axis is a conflict.
- `inside` keeps the node's own (possibly animated) position and clamps it per axis. A box
  that cannot fit fails with `CONSTRAINT_UNREACHABLE` at `margin`, giving the size needed
  and the size available. An edit whose new position is clamped warns `CONSTRAINT_MASKED ... was clamped`; creating
  the rule on a node that is already outside clamps it without a warning.
- `mirror` reflects the target's origin only (no rotation flip), so a mirrored chain solves
  in dependency order, not op order.
- Tests: `crates/runtime/tests/constraint_rules.rs` (8 cases: acceptance cases 2–6 and 10–11
  in spirit) and a scene unit test sampling `inside` at fractional frames (case 12).

## Built (third slice: node orientation)

- `constraint.look_at` (rotation), `constraint.upright` (tilt) and `constraint.yaw`
  (heading), following ORIENTATION.md with decisions 11 to 14. Conflicts are checked per
  part (x, y, z, tilt, yaw).
- Turned nodes need parents with equal positive scale and positive own scale
  (`CONSTRAINT_UNSUPPORTED`). Errors: `CONSTRAINT_UNREACHABLE` at `target` (no direction,
  or straight above for yaw) or `up` (aim along up), `CONSTRAINT_SINGULAR` for a zero-scale
  upright target, `INVALID_VALUE` for zero `up` or `normal`.
- Reports: `writes` is `rotation`, `tilt` or `yaw`; `error_rad`; `base_rotation` and
  `local_rotation`. A rotation edit warns `CONSTRAINT_MASKED` only when the whole rotation
  is driven (`look_at`, or `upright` with `yaw`).
- GLB: solved local rotations, and baked rotation channels (sign-continuous) replacing the
  node's rotation track.
- Tests: `crates/runtime/tests/constraint_orientation.rs` (9 cases, covering the node rows of
  ORIENTATION.md's acceptance table). Example: `examples/constraints_orientation.jsonl`.

## Built (fourth slice: cameras and spot lights)

- One shared fit (`crates/scene/src/framing.rs`) for `camera.frame` and the new
  `constraint.frame`, as FRAMING.md specifies: individual box corners, fixed or automatic
  clipping. `camera.frame` gains `bounds` (default `subtree` on listed nodes) and paired
  `near`/`far` (fixed mode); without them its legacy fit and hashes are unchanged. Thin
  end-on subjects warn `FRAME_NEAR`.
- `constraint.frame` (camera, target, direction, up, margin, aspect, bounds) drives the
  camera's eye and aim with its own FOV and clips. `constraint.look_at` with `camera` drives
  the aim; with `light` it aims a spot light (later also an area light). Point and directional lights are `WRONG_KIND`
  at `light` (decision 11). Errors: `CONSTRAINT_UNREACHABLE` at `camera` (subject past the
  far clip, with the far it needs) or `target`/`up`; `CONSTRAINT_BOUNDS` at `target` for an
  empty selection; `CONSTRAINT_CONFLICT` for two aims on one camera or light; turning an
  aimed spot into another kind is `WRONG_KIND`, blamed on that light op.
- Reports: `inspect.cameras` and the new `inspect.lights` show solved views at the
  inspected frame; `writes` is `eye+aim`, `aim` or `direction`. Re-aiming a driven camera
  or spot by hand warns `CONSTRAINT_MASKED`.
- Render: per-frame views (decision 17); a render narrower than a frame constraint's
  aspect warns `CONSTRAINT_ASPECT`. GLB: solved rest views, plus baked camera translation
  and rotation and spot rotation channels.
- Tests: `crates/runtime/tests/constraint_views.rs` (9 cases: FRAMING.md's five reference
  fits through both entry points, the far 4.99 and `self` failures, the spot and point rows
  of ORIENTATION.md, and the bake) and `crates/render-wgpu/tests/views.rs` (2 GPU cases).
  Example: `examples/constraints_cameras.jsonl`.

## Built (fifth slice: line and circle)

- `constraint.line` (nodes, target, axis = x, gap = 0, bounds = auto) puts members face to
  face along one axis, centred on the target's origin, with equal clear gaps for any
  widths. `constraint.circle` (nodes, target, radius, start_deg = 0) puts member origins
  evenly on a horizontal ring, angle 0 at +X, positive toward -Z. Both follow SPEC.md
  equations 7 and 8, with decisions 18 to 20.
- Members: two or more distinct existing nodes (`INVALID_VALUE` / `UNKNOWN_NODE` at
  `nodes/<i>`); nested row members are `CONSTRAINT_UNSUPPORTED` at the later index; a
  member without a mesh is `CONSTRAINT_BOUNDS` at `nodes/<i>`. Each member waits for every
  member's parent, since widths depend on parent scale.
- Reports: `writes` is the axis (`x`) or `xz`; `gap_m` is a row's smallest gap; editing a
  member along a driven axis warns `CONSTRAINT_MASKED`; members are `IN_USE` for deletes.
  GLB bakes member translation channels like any driven node.
- Tests: `crates/runtime/tests/constraint_groups.rs` (7 cases: SPEC acceptance cases 1, 2,
  7 and the row part of 15 on the design's dining.json and books.json, plus the member
  checks, ring spacing with yaw, width edges and the bake). Example:
  `examples/constraints_groups.jsonl`.

## Gap fixes (after the review in constraints/GAPS.md)

- `start_deg` is stored as `start_deg mod 360`, so 10, 370 and −350 hash the same.
- The GLB bake also fails `CONSTRAINT_BAKE_LIMIT` above 1,000,000 channel samples
  (channels × frames; a camera is two channels), checked before anything is allocated.
- Inspect cameras report the solved `up`, and a constrained camera adds `base` with the
  authored `eye`, `target` and `up`.
- SPEC §6 cases 10, 11, 14 and the mesh-clear part of 15 are tests:
  `crates/runtime/tests/constraint_acceptance.rs`, plus the case-10 render in
  `crates/render-wgpu/tests/views.rs`.

## Shared data files (verified)

- `docs/design/constraints/cases2.json`: 12 acceptance cases for the translation rules.
- `bench/tasks/constraints.json`: 8 agent benchmark tasks.
- Both run in `crates/runtime/tests/constraint_files.rs`; all pass unchanged.
- `docs/agent_constraints_guide.md`: agent guide (two stale lines corrected).
- `docs/design/constraints/FRAMING.md` and `ORIENTATION.md`: built in the third and fourth
  slices, with decisions 11 to 17.

## Not built yet

A full gap review against the spec, with what was run to check each item, is in
[constraints/GAPS.md](constraints/GAPS.md).

- Constraints that target a camera or light (they are only followers; naming one as a
  target is `WRONG_KIND` at `target`).
- A strict mode that fails instead of warning `CONSTRAINT_MASKED`.
- Keeping the solved pose when a constraint is deleted (the base pose shows again).

## Built (sixth slice: reach, inverse kinematics)

- `constraint.reach` (node, target, bones = 2, bend, turn = false) turns the `bones` joints above
  `node` so that its origin meets the target's. The limb is swung as a whole from the way it was
  built to the way to its target, by the shortest turn; its joints then bend by shares of one angle,
  the shares taken from the pose it was built in, until the ends are as far apart as they must be
  (law of cosines for two bones, bisection for more). So there is one answer per frame, it does not
  depend on the frame before, and it changes smoothly.
- `bend` is where the middle of the chain points in the built pose, in the space of the top joint's
  parent. A straight chain without it is `CONSTRAINT_UNSUPPORTED` at `bend`.
- No other rule may move or turn a joint of the chain (`CONSTRAINT_CONFLICT`), apart from the top
  joint's place. A target inside the chain is a `CONSTRAINT_CYCLE`.
- Out of reach is a warning, not an error (`CONSTRAINT_OUT_OF_REACH`, `satisfied: false`), since an
  animated target may pass through such a place; the limb points at it.
- Not built: a pole target that moves, joint limits, and blending between a rule and keys.
- Tests: `crates/scene/src/constrain.rs` (leg, chain of five uneven bones, zigzag, errors) and
  `crates/runtime/tests/reach.rs`. Example: `examples/character.jsonl`.

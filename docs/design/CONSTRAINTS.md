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
| 5 | `constraint.frame` versus `camera.frame` | Open until camera constraints are built. They will share one fit function, and authored clipping stays fixed | Today's `camera.frame` sets near and far itself. Same inputs should give the same pose. |
| 6 | Warnings as objects | String warnings with a `CODE: ` prefix (`CONSTRAINT_MASKED: ...`) | `warnings` is `Vec<String>` in protocol v1. Changing that would break every client. |
| 7 | Fractional frames in acceptance case 12 | Fractional samples are internal (`Pose::try_evaluate_nodes`). Requests use whole frames | Output `frame` and `frames` are integers in protocol v1. |
| 8 | Masked warning on any translation edit | Warn only when an edit changes a driven axis's value, or when a translation track becomes masked | `node.update` takes a whole vector, so moving a sliding book in X and Z resends its unchanged Y. |
| 9 | Point and directional lights have no dependencies | The same applies to spot lights, which arrived after the spec. A `look_at` for spot lights is a good next rule | Light targets are applied once today. |
| 10 | Owner questions in spec section 7 | `rest` keeps its name and promises a level bounding box. A driven-axis edit warns (no strict mode yet). Delete exposes the base pose, with no keep-pose option yet. Proposed GLB budget accepted (10,000 frames). Next: the other translation rules, then cameras. | These are the spec's proposals. Nothing has shown a need to change them. |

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
  and the size available. A clamp at commit warns `CONSTRAINT_MASKED ... was clamped`.
- `mirror` reflects the target's origin only (no rotation flip), so a mirrored chain solves
  in dependency order, not op order.
- Tests: `crates/runtime/tests/constraint_rules.rs` (8 cases: acceptance cases 2–6 and 10–11
  in spirit) and a scene unit test sampling `inside` at fractional frames (case 12).

## Shared data files (verified)

- `docs/design/constraints/cases2.json`: 12 acceptance cases for the translation rules.
- `bench/tasks/constraints.json`: 8 agent benchmark tasks.
- Both run in `crates/runtime/tests/constraint_files.rs`; all pass unchanged.
- `docs/agent_constraints_guide.md`: agent guide (two stale lines corrected).
- `docs/design/constraints/FRAMING.md` and `ORIENTATION.md`: proposals for the next
  phases, reviewed but not built.

## Not built yet

`line`, `circle`, `look_at` and `frame`; camera evaluation and camera baking;
`CONSTRAINT_ASPECT`; rotation-driving rules (see ChatGPT's orientation design task).
Acceptance cases 7 and 14 depend on these.

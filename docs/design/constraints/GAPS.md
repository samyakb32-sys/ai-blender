# Constraint gaps: built system vs. SPEC, FRAMING and ORIENTATION

> **Update:** recommended steps 1–4 are done. Cases 10, 11, 14 and 15 are tests in
> `crates/runtime/tests/constraint_acceptance.rs` (case 10's render in
> `crates/render-wgpu/tests/views.rs`); deviations 1 and 6 and missing item 1 are
> fixed. Deviations 2–5 are decided as CONSTRAINTS.md decisions 21–24. Correction to
> deviation 2: node rules already refused skinned nodes (the review misread the code);
> the real gap was camera and spot `look_at` aimed at a skinned node, now refused.
> `constraint.frame` may still target one, because it measures the deformed mesh.

Review of what is built (commits 7d49bc2 … 76b057e) against
[SPEC.md](SPEC.md), [FRAMING.md](FRAMING.md) and [ORIENTATION.md](ORIENTATION.md).
Each item says how it was checked: **run** (a request was applied with the
release CLI), **test** (an existing test covers it), or **code** (read in the
source, not run).

## Acceptance suite (SPEC §6)

| Case | Status | How |
|---|---|---|
| 1, 2, 7, 15 (row part) | pass | test: `constraint_groups.rs` |
| 3–6, 8, 9, 12, 13 | pass | test: `constraints.rs`, `constraint_rules.rs`, `constraint_files.rs` (cases2.json) |
| 10 follow.json seek order | pass: frames 60, 0, 30, 30 give eye X = 2, −2, 0, 0 and z = 2.5784609691; 256×512 render warns CONSTRAINT_ASPECT | test: `constraint_acceptance.rs` (render half in `render-wgpu/tests/views.rs`) |
| 11 frame-only failure | pass: commit ok, render fails CONSTRAINT_UNREACHABLE at `/outputs/1/frames/1` with no artifacts, frame-2 inspect looks along +Z; `up` [0,0,1] fails at `/ops/i/up` | test: `constraint_acceptance.rs` |
| 14 follow.json GLB | pass: animation=false exports; last key 10000 fails CONSTRAINT_BAKE_LIMIT at `/outputs/0/animation` | test: `constraint_acceptance.rs`, decoding all 61 ticks |
| 15 mesh-clear part | differs by design: with the default `bounds` auto, clearing `table.mesh` makes the lamp rest on the table's child post, so the request succeeds. With `bounds: "self"` it fails CONSTRAINT_BOUNDS at `/ops/i/mesh` as SPEC says | test: `constraint_acceptance.rs` (consequence of CONSTRAINTS.md decision 1) |

## Deviations (built, but not as specified)

1. **`start_deg` is not canonical.** A circle with `start_deg` 370 and one with
   10 place the same ring but hash differently (run). SPEC asks for one
   canonical form per meaning. Fix: store `rem_euclid(360)`. One line.
2. **Skinned point rules are allowed.** Only box sets reject skinned nodes
   (code: `constrain.rs` box resolution). SPEC rejects a directly skinned
   follower or target for every rule. Moving a skinned root works in practice,
   so this is a choice to confirm, not obviously a bug.
3. **Conflict order.** Conflicts list constraint IDs in ID order, not "existing
   first, then op order". Case 7 returns `[edge, row]`, SPEC reads
   `[row, edge]`. The error path is right; only the `causes` order differs.
4. **Cycle walk.** Kahn order breaks ties by ID only, without the SPEC's
   node / width / camera kind order (cameras are always solved last here, so
   they cannot be in a cycle). Line width edges are not named separately in the
   reported walk.
5. **Error names.** `IN_USE` instead of `CONSTRAINT_IN_USE` (decision 3);
   line-member conflicts are blamed at `/ops/i/nodes/k`, residuals at `node`.
6. **Inspect cameras** report `eye`, `target`, `vertical_fov_deg` only. SPEC
   also lists the solved `up` and the authored `base_eye`, `base_target`,
   `base_up`.

## Missing

1. **Bake sample budget.** Only the 10,000-frame limit is enforced; SPEC's
   1,000,000 total channel samples is not (code: `formats/src/lib.rs`). With
   many driven nodes a long bake can be large before any limit fires.
2. **Constraints that target a camera or light** (CONSTRAINTS.md "Not built").
3. **Strict mode** (fail instead of warn on CONSTRAINT_MASKED), and
   **keep pose on delete** — both listed as future work in SPEC.

## Already right (checked because they looked risky)

- Check withholds fixes for nodes a constraint places or reads
  (code: `check.rs` "no fix is offered because constraint…").
- Frame-only failures leave the commit and other outputs intact (case 11, run).
- Repeated samples are identical regardless of seek order (case 10, run).

## Recommended order

1. **Turn cases 10, 11, 14 into tests** using `follow.json` as-is, and decode
   the GLB channels for 14 (61 ticks, basis per tick). They pass today; without
   tests they can silently regress. Small.
2. **Canonical `start_deg`** (deviation 1). Tiny, changes hashes only for
   values outside [0, 360).
3. **Bake sample budget** (missing 1). Small; one new count before baking.
4. **Inspect camera `up` and base fields** (deviation 6). Small; helps agents
   see what they authored vs. what the solver produced.
5. **Decide** deviations 2–5 with the owner: each is a defensible choice, so
   either change the code or record it as a decision in CONSTRAINTS.md.
6. Constraints targeting cameras/lights, strict mode: only when a task needs
   them.

## Review fixes

Four reviewers each read one part of the whole constraint diff (solver; ops and
validation; inspect, render and GLB; docs and tests) and reproduced what they found. Each
fix below has a regression test in `crates/runtime/tests/constraint_review.rs` unless noted.

| Finding | Fix |
|---|---|
| A sliding `rest` checked "centre over the target" at the node's base X/Z, ignoring where a `circle`, `line` or `align` on the same node had moved it. Chairs in a ring over a floor were refused; a node aligned off the floor was accepted while left floating | Box rules measure the node at the origin the earlier rules chose, and a sliding `rest` runs last, so its check sees the final X/Z whatever the rule IDs are (first done with a second pass, which still failed when the `rest` sorted before the rule that moved the node; found by a real agent) |
| An edit that broke an existing constraint (a target's `scale` or `mesh`, `skin.create`, a new child in a measured subtree) failed with no `path` | `blame` falls back to the latest op that edits a node the constraint moves or reads, or one of its parents, pointing at the single edited field |
| `upright` refused a target with a tiny even scale (5e-5) as "zero scale" | Same relative test as the parent check |
| `start_deg` −1e-14 was stored as 360 | Stored in [0, 360) exactly |
| Positions that overflow to infinity were reported as a singular parent on a node with no parent | `CONSTRAINT_UNREACHABLE`: "the position … is not a finite number" |
| Key ranges near the `i64` limit wrapped in the bake count, giving a nonsense sample count | Frame range computed without overflow; the 10,000-frame error reports the real range |
| A repeated render frame (`[0,5,0]`) with an aimed camera or spot came back grouped as 0, 0, 5 | Images keep their slot in the frame list (GPU test in `render-wgpu/tests/views.rs`) |
| A huge render solved every frame before the image-count check refused it | Count is checked first (the renderer check stays after the solve, so a frame failure is still reported without a GPU) |
| Docs: stale "still to come" list, bake budget missing from README and the agent guide, `CONSTRAINT_UNSUPPORTED` causes incomplete, stale decision rows, the clamp-warning and mesh-clear wording, an example claim | Corrected |

Left as is: negative key frames export negative glTF sampler times (glTF wants ≥ 0). This
predates constraints and applies to authored tracks too.

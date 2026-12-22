# Harder constraint tasks with real agents

The five `scene_*` tasks, brief mode, one trial each, on the engine as of commit 8fef39a.
Set up as in [the first constraint run](../agent3/summary.md): fresh Claude Code
general-purpose subagents, no access to the repository, graded before and after an edit
they were not told about.

| Task | Rules | Solved | Calls | Failed calls |
|---|---|---|---:|---:|
| scene_dining | circle, yaw, frame on a group | yes | 5 | 1 |
| scene_shelf | line, align on two axes | yes | 6 | 2 |
| scene_chase | offset, yaw, look_at for camera and spot, animated target | yes | 3 | 0 |
| scene_ramp | upright, attach, attach to the attached node | yes | 4 | 0 |
| scene_shrine | mirror, rest on it, rest on that, inside that | yes | 4 | 0 |

5 of 5 solved in 22 calls, 3 of them failed. Four agents also tried an edit of their own and
undid it, which accounts for 9 of the calls and one of the failures.

What the runs found, fixed after them and not re-measured:
- **Engine bug** (shelf): a sliding `rest` was refused when its ID sorted before the `line`
  that moves the node over the target. It now runs after the node's other rules.
- `check` called a node FLOATING (warning) although a constraint holds it there; now `info`.
- `constraint.frame` with a list of targets failed without saying to use a group (dining).
- Reusing a mesh ID failed without saying how to change a mesh (shelf).
- Tool descriptions now say what `line` and `circle` drive, which way a circle runs, that axes
  are world axes, and which rules combine on one node.

Caveats: one trial per task and one agent type. The prompts state exact distances, so this
measures using the rules, not design judgement.

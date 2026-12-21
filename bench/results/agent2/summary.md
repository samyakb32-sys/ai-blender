# Agent suite re-run after the efficiency changes (commit d08d5e4)

Same harness and prompt as [the first subagent run](../agent/summary_subagent.md), brief mode,
one trial per task, on the four tasks the first run found costly. Each agent is a fresh
Claude Code general-purpose subagent driving the engine only through `agent session`.

| | Before (first run) | After | Change |
|---|---:|---:|---:|
| Solved | 4 / 4 | 4 / 4 | |
| Tool calls | 20 | 5 | −75% |
| Failed calls | 3 | 1 | |
| Interface tokens in (est.) | ~8,080 | ~6,851 | −15% |
| Interface tokens out (est.) | ~1,147 | ~474 | −59% |
| Harness wall time, s | 104.8 | 35.7 | −66% |

Per task (calls before → after): turntable 8 → 1, drilled_plate 4 → 1, bend_arm 4 → 1,
framing 4 → 2.

Caveats, so nobody reads more into this than it holds:
- One trial per task; agent behaviour varies between runs. This shows direction, not an
  exact ratio.
- Interface tokens are what the tool interface costs (description, arguments, results),
  estimated at 4 characters per token. Each subagent's whole context (~100k tokens) is
  dominated by its own system prompt, which these changes do not touch.
- Wall time includes the harness, which replays every earlier call per command.

The one failed call: the framing agent passed `camera.frame` `margin: 0.08`, reading it
as a padding fraction, while it was then a multiplier (range 0.5..10), and the error
pointed at `aspect`. Fixed after this run, not re-measured: `margin` is now the padding
fraction agents assume (default 0.15), and `aspect` and `margin` have separate errors.
Other friction reported, also addressed in the `apply` description: cylinder axis
default, automatic skin weights, and that axis-angle keys spanning 360° are unwrapped.

## Scene check (`tidy` task, brief)

After the `check` output was added, one subagent ran the new `tidy` task: the scene has a
crate sunk into a table, a floating lamp and a half-buried barrel. Solved in 2 calls with
0 failures. The first call ran `check`, which returned the three `node.update` fixes. The
second applied them and checked again. One trial only.

Friction reported: an `info` issue (DEFAULT_MATERIAL) is still listed after the fixes,
which could make an agent think the scene is not clean. The `apply` description now says
that only `error` and `warning` issues need fixing.

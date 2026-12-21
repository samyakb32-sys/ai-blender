# Agent task suite: subagent run (2026-12-21)

Agent: Claude Code subagents (general-purpose, the session's Opus model), one per task and
detail mode, 16 episodes, 1 trial each. Each subagent saw only the task prompt, the MCP
server instructions and the tool list (with `detail` hidden), and called the engine through
`python3 -m bench.e3bench.agent session call`. It was told not to read the repository.

Token columns are chars/4 estimates of what crossed the MCP interface (the tool list once,
the calls, the results, images by pixel area), marked `~`. They are not API usage: each
subagent also carried the Claude Code system prompt, so its whole context was about
102k tokens per episode, nearly all of it outside the engine's interface. Wall time includes
the model's own thinking and the wrapper's replay of earlier calls.

| Agent | Detail | Episodes | Solved | Tool calls | Failed calls | Turns | Input tokens | Output tokens | Tokens per solved task | Wall s |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| subagent  | brief | 8 | 8 | 27 | 3 | 27 | ~16599 | ~1785 | ~2298 | 178.9 |
| subagent  | full | 8 | 8 | 27 | 3 | 27 | ~19797 | ~1864 | ~2707 | 188.9 |

| Task | Agent | Detail | Trial | Solved | Calls | Failed | Turns | Tokens in/out | Stop | Why not |
|---|---|---|---:|---|---:|---:|---:|---|---|---|
| bend_arm | subagent | brief | 0 | yes | 4 | 1 | 4 | 2005/371 | end_turn |  |
| colors | subagent | brief | 0 | yes | 1 | 0 | 1 | 1834/218 | end_turn |  |
| drilled_plate | subagent | brief | 0 | yes | 4 | 1 | 4 | 1694/477 | end_turn |  |
| framing | subagent | brief | 0 | yes | 4 | 0 | 4 | 2227/104 | end_turn |  |
| place_crate | subagent | brief | 0 | yes | 2 | 0 | 2 | 2313/78 | end_turn |  |
| roundtrip | subagent | brief | 0 | yes | 3 | 0 | 3 | 2273/59 | end_turn |  |
| table | subagent | brief | 0 | yes | 1 | 0 | 1 | 2099/283 | end_turn |  |
| turntable | subagent | brief | 0 | yes | 8 | 1 | 8 | 2154/195 | end_turn |  |
| bend_arm | subagent | full | 0 | yes | 4 | 1 | 4 | 2450/383 | end_turn |  |
| colors | subagent | full | 0 | yes | 1 | 0 | 1 | 2051/246 | end_turn |  |
| drilled_plate | subagent | full | 0 | yes | 3 | 1 | 3 | 1905/441 | end_turn |  |
| framing | subagent | full | 0 | yes | 4 | 0 | 4 | 2622/106 | end_turn |  |
| place_crate | subagent | full | 0 | yes | 2 | 0 | 2 | 2696/78 | end_turn |  |
| roundtrip | subagent | full | 0 | yes | 3 | 0 | 3 | 2777/59 | end_turn |  |
| table | subagent | full | 0 | yes | 1 | 0 | 1 | 2398/283 | end_turn |  |
| turntable | subagent | full | 0 | yes | 9 | 1 | 9 | 2898/268 | end_turn |  |

## What cost calls

All 16 episodes solved their task. The 6 failed calls (3 per mode) come from two gaps in
the `apply` op catalogue, which lists field names but not their shapes:

- `track.set` keys: 4 of 6 failures (`turntable` and `bend_arm`, both modes). Agents first
  sent `{"frame": .., "value": ..}` objects; the error ("expected a tuple of size 2") led
  them to `[frame, value]`. The turntable agents also did not find
  `rotation_axis_angle_deg` and split the turn into 90 degree quaternion keys themselves.
- `mesh.boolean` operands: 2 of 6 failures (`drilled_plate`, both modes). Agents sent mesh
  IDs as strings; the error ("expected struct Operand") pointed to the schema resource,
  which a tools-only client cannot read.

Other guesses that worked but were unstated: box and cylinder origins are centred, colours
are RGBA, export output fields, inspect does not report camera eye/target/fov.

Brief vs full: same calls, same failures, same success; brief read 16% fewer interface
tokens (16.6k vs 19.8k). With one trial per cell, this shows no cost of brief mode, not
the absence of one.


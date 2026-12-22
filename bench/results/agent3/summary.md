# Constraint tasks with real agents (commit 5c4417d)

The eight tasks in `bench/tasks/constraints.json`, brief mode, one trial each. Each agent
was a fresh Claude Code general-purpose subagent that saw only the prompt, the server
instructions and the tool list, and drove the engine only through `agent session`. The
checker applies a later edit the agent was not told about, then checks positions again.

| Task | Rule | Solved | Calls | Failed calls |
|---|---|---|---:|---:|
| rule_carry | parent | yes | 2 | 0 |
| rule_stack | rest | yes | 1 | 0 |
| rule_edge | align | yes | 1 | 0 |
| rule_world | offset | yes | 1 | 0 |
| rule_socket | attach | yes | 1 | 0 |
| rule_limit | inside | yes | 2 | 0 |
| rule_pair | mirror | yes | 1 | 0 |
| rule_slide | rest, slide | yes | 1 | 0 |

8 of 8 solved in 10 calls with no failures; the two second calls were a first `inspect`.
Interface tokens are in `episodes.jsonl` (estimated at 4 characters per token).

Caveats:
- One trial per task, one agent type. The prompts are short and name one relation each, so
  this shows that the rules can be found and used, not how agents do on larger scenes.
- Not covered: `line`, `circle`, `look_at`, `upright`, `yaw`, `frame`, rules on top of rules.

What agents called unclear, though it cost no call, now stated in the tool descriptions
(not re-measured): which node `face` and `to` belong to and the sign of `offset` in `align`;
that `offset` ignores the target's turn and `attach` follows it; that `mirror` moves only
the position, and its default plane; that `inside` moves the node as little as possible;
that these rules keep the node's rotation; that a node's transform is relative to its parent
and changing the parent keeps the numbers; that brief `inspect` leaves out default fields.

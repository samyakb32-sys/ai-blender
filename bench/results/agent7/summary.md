# Look tasks and a bevelled bracket with real agents

Three `look_*` tasks (`e3bench/looks.py`: glass, soft light, window light) and
`shape_bracket`, brief mode. Every agent was a fresh Claude Code general-purpose subagent
with no access to the repository; it saw the prompt, the server instructions and the tool
list. Checkers test the exported scene and rendered pixels.

Round 1 ran before the fixes marked (1); round 2 ran with new agents on commit a46f430.

| Task | Round 1: calls (failed) | Round 2: calls (failed) |
|---|---:|---:|
| look_room | 3 (0), solved | not run |
| look_product | 13 (1), solved | 13 (0), solved |
| look_drink | stopped after 13 (0), not graded | 9 (0), solved, see below |
| shape_bracket | not run | 6 (2), solved |

- **look_drink, round 2:** `episodes.jsonl` says not solved. The checker was wrong: it looked
  for the glass's floor exactly 1 mm up, and this glass has a recessed foot 1.2 mm high. The
  checker now looks through the lowest 2 cm, and the same scene passes.
- **look_drink, round 1:** I stopped this agent to save time; it had been about to finish.

![A glass of juice made by an agent](../../../docs/images/agent_drink.jpg)
*The round 2 agent's glass, as it rendered it halfway through (standard quality).*

Fixed from the agents' notes:
- (1) A hatch in area-light shadows and in rough mirrors, and dashed outlines.
- (1) Tool text on lathe walls, bright windows, exposure and replacing by ID.
- After round 2: a fold where a bevelled inside corner meets a face; a hatch in dark
  reflections; edge selectors `convex` and `concave`. Not measured with agents again.

Open, from the agents' notes:
- High-quality pictures of glass can take minutes on this CPU renderer; nothing warns of it.
- Dashed specks along the outline of glass.
- `visible_pixels` is 0 for what is seen through glass.
- No background colour for a render, no way to keep render settings in the scene, no
  `mesh.delete`.
- Smooth lathe profiles can dip slightly below their lowest point.
- An error for a bevel that is too wide does not say where on the mesh.

Caveats: one trial per task and round; one agent type. The agents shared the CPU with each
other and with builds, so their times say little.

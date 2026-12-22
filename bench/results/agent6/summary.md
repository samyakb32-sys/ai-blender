# Shape tasks with real agents, before and after fixes

The five `shape_*` tasks (`e3bench/shapes.py`), brief mode, one trial per task and round.
Every agent was a fresh Claude Code general-purpose subagent with no access to the
repository; it saw the prompt, the server instructions and the tool list. The prompts say
what the thing must be and never name an op. Checkers test the exported surface.

Round 1 ran on commit 3c407b2 (episodes in [`../agent5`](../agent5/episodes.jsonl)). Its
feedback was then built in, and round 2 ran with new agents (episodes here).

| Task | Round 1: calls (failed) | Round 2: calls (failed) |
|---|---:|---:|
| shape_mug | 3 (1) | 1 (0) |
| shape_cable | 3 (0) | 4 (1) |
| shape_pillow | 11 (0) | 2 (0) |
| shape_lamp | 12 (4) | 7 (0) |
| shape_dog | 6 (0) | 5 (0) |
| **All** | **35 (5)**, 5 of 5 solved | **19 (1)**, 5 of 5 solved |

Three of the lamp's four failures in round 1 were renders chained after one bad call.

![A dog modelled by an agent in round 2](../../../docs/images/agent_dog.jpg)
*One agent's dog from round 2, drawn again after the last fixes below.*

Changed between the rounds:
- New `mesh.cushion`; the pillow had cost its agent 7 calls of trial shapes.
- Lathe walls end level with the profile (they stuck out below a slanted rim).
- Path points in a row at one height stay at it (a cable on the floor dipped 0.8 mm).
- Mirrored sculpt parts on the mirror plane no longer swell.
- `[["top","front"]]` as an edge selector means the edge between the two; it silently
  meant all edges of both. `mesh.subdivide` refuses a `sharp` selector that matches nothing.
- `check` takes an overlap between a node and its parent as an intended joint.
- Op errors name the field at fault.
- Tool text: tube `ends`, `camera.frame` direction, wall direction, blend and detail
  defaults, ellipsoid parts, edge selectors, how to redo a mesh.

Changed after round 2, not measured with agents again:
- The cable's landing still dipped 0.1 mm; the same path now stays above the floor.
- Sculpt limbs in a row no longer bulge at their joints (both dogs had lumpy legs).
- A box given as `bounds` gets a hint.

Open, from the agents' notes:
- Reflections: a bent metal lamp arm mirrored the lit inside of the shade, seen from the
  arm's middle. One reflection picture per object cannot show this right; it needs traced
  reflections.
- No colour per part of one sculpt, no query for a point on the surface (eyes, collars), no
  measure of clearance between nodes or of light on a surface.

Caveats: one trial per task and round, so single numbers are noisy; one agent type. The
pillow checker was made stricter between the rounds (it must be square from above).

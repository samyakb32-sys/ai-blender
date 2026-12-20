# Agent token suite (REVIEW.md A5)

Run with `python3 -m bench.e3bench.tokens` (needs `target/release/engine3d`; with a GPU or
lavapipe for the render calls). Each session goes through `engine3d mcp` twice: once with
`detail: "full"` (the raw protocol response) and once with the default `detail: "brief"`.

- Text is estimated at 4 characters per token, because no tokenizer is bundled. JSON with
  many digits tokenizes worse than prose, so the absolute numbers are rough. The full/brief
  ratio uses the same estimator on both sides.
- Images are inline previews, costed by pixel area (about width × height / 750 tokens for
  Claude), not by bytes. They are the same in both modes.
- "Tools" is the `tools/list` payload, which a client reads once per session.
- Sessions: `examples/stage6_mcp.jsonl` (framing fix, a typo error, export), and the stage
  1, 4 and 5 request examples sent as `apply` calls.

| Session | Calls | Tools (once) | Requests | Results full | Results brief | Saved | Images | Session full | Session brief |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| stage6_mcp (framing fix) | 7 | 1244 | 256 | 830 | 492 | 41% | 44 | 2374 | 2036 |
| stage1_instances | 5 | 1244 | 222 | 513 | 305 | 41% | 0 | 1979 | 1771 |
| stage4_plate | 4 | 1244 | 428 | 1706 | 1138 | 33% | 0 | 3378 | 2810 |
| stage5_arm | 5 | 1244 | 355 | 1326 | 821 | 38% | 261 | 3186 | 2681 |

All sessions: results 4375 -> 2756 tokens (37% fewer). Tools: the tools/list payload (the same in both modes), read once per session.

Reading:

- Brief results are 33 to 41% smaller. Everything an agent decides with stays:
  ok/error with code, pointer, hint and candidates; IDs; bounds; topology; framing.
- The requests the agent writes are already small: 20 to 160 tokens per call.
- The largest remaining cost is the tool listing, 1,244 tokens per session. About 420 of
  those are the `apply` op catalogue, which lists every op's fields so agents rarely guess
  wrong. Trimming it would trade tokens for failed calls, so it waits until there is an
  agent task suite that counts retries as well as tokens.
- No comparison with Sculta or bpy token counts is claimed: their sessions would need the
  same tasks run by an agent.

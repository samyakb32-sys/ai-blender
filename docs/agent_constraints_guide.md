# Placing objects that follow edits

Use metres, Y up and integer frames. Available: rest, align, offset, attach, inside, mirror, line, circle, look_at, upright, yaw, reach, frame and delete (see the tool schema for fields). Forward is local −Z, top +Y. Create endpoints first. Give the relation its own unique ID. Resending that ID replaces the entire definition.

| Intent | Choose | Frequent mistake and repair |
|---|---|---|
| Carry a rigid assembly | node.update with parent | Translation becomes local. Convert the desired origin through the inverse parent first. |
| Stand on a level top | constraint.rest | Default centres XZ too. For sliding set slide=true and omit offset. Keep the centre over the footprint. |
| Match a face | constraint.align | axis is world x, y or z. Set face for follower and to for target. A negative offset moves toward the negative axis even at min. |
| Keep a world displacement | constraint.offset | Supply a three-vector. Use attach when it should rotate. |
| Follow a socket | constraint.attach | point uses target local coordinates. Use parenting for inherited orientation. |
| Limit travel | constraint.inside | Margin applies on both sides. Use a hidden guide for an abstract boundary. |
| Reflect a position | constraint.mirror | plane is a signed world coordinate. Rotation stays authored. |
| Space items in a row | constraint.line | nodes in order, low end first; drives only that axis, so carry height and depth with a parent or rest. Members cannot be turned: row the parents, turn children. |
| Arrange round a centre | constraint.circle | Drives X and Z of each origin; add constraint.yaw per member to face the centre. Chord s needs radius s/(2 sin(π/n)). |
| Aim at something | constraint.look_at | Owns the whole rotation. Not with upright or yaw. Not with rest, align or inside on the same node: place a parent and aim a child. |
| Stand square to a surface | constraint.upright | normal is in the target's local space. Combine with yaw to set heading too. |
| Put a hand or foot on something (IK) | constraint.reach | Turns the joints above node, so nothing else may move or turn those joints. The target is an empty node outside the limb: key that, not the joints. Give bend when the limb is built straight. CONSTRAINT_OUT_OF_REACH: move the target or the top joint closer. |
| Keep a subject in shot | constraint.frame | Uses the camera's own FOV and near/far: recreate the camera with a larger far if it reports UNREACHABLE. Set aspect to the render's width/height (narrower renders warn CONSTRAINT_ASPECT). |
| Aim a camera, spot light or area light | constraint.look_at with camera or light | Give exactly one of node, camera, light. Only spot and area lights can be aimed; point and directional lights are WRONG_KIND. |
| Face something while level | constraint.yaw | Turns about world +Y. Works with a sliding rest (chairs on a floor), not with X or Z box rules. |

Example for an existing book and shelf

`{"op":"constraint.rest","id":"support","node":"book","target":"shelf","slide":true}`

For box rules auto uses the object's mesh when present and falls back to its subtree. Choose subtree for a whole assembly or self to isolate the root. Bounds describe world boxes. A curved top may need a separate support proxy.

Read inspect.constraints, writes, satisfied and error_m alongside world_translation. Compare rest and the intended frame. Run check for collisions. A CONSTRAINT_MASKED: warning means a driven base value changed or a track became masked. Edit the rule or free that axis. Deleting the rule exposes the authored base. Retry a failed output alone at the committed revision.

| Diagnostic | Repair |
|---|---|
| INVALID_VALUE / WRONG_KIND | Follow path and hint, check axis, vector size and endpoint kind. |
| UNKNOWN_NODE / UNKNOWN_CONSTRAINT / DUPLICATE_ID | Inspect IDs, correct spelling or allocate a fresh ID. |
| IN_USE | Retarget or delete listed relations before deleting endpoints. |
| PARENT_CYCLE / CONSTRAINT_CYCLE | Break the reported loop, including subtree dependencies. A cycle of one node ([n, n]) means an aim plus a box rule on it: place a parent, aim a child. |
| CONSTRAINT_CONFLICT | Give each world axis one writer. Use sliding rest with X or Z align. |
| CONSTRAINT_BOUNDS | Supply a mesh or choose a populated subtree. |
| CONSTRAINT_UNSUPPORTED | Skinned node: constrain a joint, an unskinned parent or a marker (`constraint.frame` may target a skinned node). Turned row member: line up parent nodes and turn a child of each. Turned node under an uneven or negative parent scale: make the parent's scale even and positive. Subtree box holding another driven node: move that node out of the subtree or use `bounds: "self"`. Row member inside another member: members must be separate nodes, so drop the inner one. |
| CONSTRAINT_UNREACHABLE | Reduce margin, enlarge the target or move the centre inside the footprint. |
| CONSTRAINT_SINGULAR / CONSTRAINT_RESIDUAL | Repair parent scales, reduce extreme coordinates and inspect the failed frame. |
| CONSTRAINT_BAKE_LIMIT | Keep the key range to at most 10,000 frames and channels × frames to at most 1,000,000 (a camera counts two): shorten the range, drive fewer nodes, or export without animation. |

# Orientation constraints · proposed phase after translation

Use the existing upsert, delete, reference, rest commit and per-sample failure contracts. The examples show all required fields. Each closed object takes exactly one follower. All targets are existing nodes. Node forward is local −Z, top +Y. Use an oriented child mesh to correct asset axes. Quaternions are XYZW.

| Example | Optional fields and ownership |
|---|---|
| {"op":"constraint.look_at","id":"aim","node":"head","target":"ball"} | up=[0,1,0] world. Owns all three rotation degrees including roll. |
| {"op":"constraint.look_at","id":"beam","light":"spot","target":"ball"} | Spot writes direction (two angular degrees). Point writes inspectable aim only. |
| {"op":"constraint.upright","id":"stand","node":"post","target":"ramp"} | normal=[0,1,0] in target local space. Owns two tilt degrees. |
| {"op":"constraint.yaw","id":"face","node":"chair","target":"table"} | Owns heading about the resolved up axis. |

Retain the camera variant of look_at with camera and optional world up. Reject multiple follower selectors at the second selector in canonical order camera, node, light. Accept lights only for light look_at. Directional lights give WRONG_KIND at light. Spot and point use their authored world position. Existing one-shot targeting supplies the base. A point emitter is isotropic. Report its unit direction as aim with “POINT_AIM_ONLY: use a spot for a beam”. Its emission, shadow cube axes and GLB light stay isotropic. This lets an agent reuse an aim marker when converting a fixture to a spot.

## Equations and ownership

Let A be the solved target linear transform. Normalize all directions before use. Define project(v,u) = v−u(v·u) for unit u. Given orthogonal forward f and up u, construct proper world rotation columns [f×u,u,−f]. For node followers require a positive uniform similarity parent linear transform (column lengths equal to relative 1e−9, normalized pairwise dot magnitudes ≤1e−9, positive determinant) and positive local scales. Reject unsupported shear/reflection/nonuniform parents at parent or causal scale. Then local rotation = inverse(parent rotation) times desired world rotation. Local scale stays sampled.

* Full aim uses f = unit(target origin − follower origin), r = unit(f×unit(up)), u = r×f. For lights use f directly. For exporting a spot build its frame with world +Y as reference, switching to +X when |f·Y| > 0.9999. Axial roll has no optical effect.
* Upright uses u = unit(A⁻ᵀ normal). The caller supplies the local surface normal, e.g. a modelled face normal. This defines tilt independent of contact location. With upright alone preserve heading by projecting sampled world forward onto the plane perpendicular to u and normalizing. At a pole use unit(u×sampledRight) as forward. The rule aligns orientation only. Use a separate attachment for the pivot.
* Yaw alone uses sampled world top u. With upright use its resolved u. Set f = unit(project(target origin − follower origin,u)). Rebuild the basis above. For an untilted chair the angle about +Y is atan2(−f.x,−f.z). Preserve tilt when yaw acts alone. A circle sets the chair origins first. Give each chair one yaw aimed at the table.
* Allow one upright plus one yaw, evaluated together. Duplicate ownership and full aim with either produce CONSTRAINT_CONFLICT at the later follower selector. Track rotation supplies the sampled base. Apply overrides after tracks. Warn CONSTRAINT_MASKED: for a changed driven component or newly masked track. Report writes as rotation, tilt, yaw, direction or aim, solved world quaternion for nodes, direction for lights, and error_rad using atan2 of cross magnitude and dot for each required axis. Verify at 1e−6 rad.

## Dependency order

Compile dependencies between quantities. Each subject has incoming parent-composed pose, solved origin, solved orientation and final bounds. Parent final transform feeds child input. Targets supply solved origins for aiming, final linear transforms for normals and socket points, and final boxes for face placement. Use sorted Kahn traversal by resource ID then quantity order above among ready vertices. Merge upright and yaw into one orientation vertex. Light aim is a sink.

Offset, attach, mirror and circle can determine origins before orientation. Upright reads target linear transform and sampled follower basis so can precede box placement. For align, inside, line and rest compute the follower box relative to its origin with resolved rotation before determining translation. Aiming at a target while the same object's placement reads its rotated box creates a cycle. Reject conservatively even for a symmetric box. Put placement on a self-bounded parent and aim a separate child. For sliding rest validate footprint after merging XZ. For circle plus yaw omit any follower bounds edge because circle uses origins. Include subtree members and existing constrained-descendant restrictions. Never use the last frame as a starting guess.

Reject cycles with CONSTRAINT_CYCLE, closing field path and ordered quantity walk. A target below the follower often reads its parent's rotation. Move the marker outside that branch. Zero explicit vectors give INVALID_VALUE on up or normal. Length below 1e−9 m for separation, normalized projected direction or cross magnitude below 1e−6 gives CONSTRAINT_UNREACHABLE on target or up. Singular normal transform gives CONSTRAINT_SINGULAR. Direct skin followers give CONSTRAINT_UNSUPPORTED. Use latest causal paths, IN_USE on referenced deletion and CONSTRAINT_RESIDUAL for verification failures. Rest failure rolls back. Sample failures identify the integer frame and fail that output.

## GLB and acceptance

Write solved local rest rotations and root spot rotations. For animation bake one LINEAR quaternion channel per driven node or spot at every inclusive integer tick over the scene key range using existing time origin and fps. Replace overlapping rotation channels. Preserve other tracks and bake driven translation independently. Normalize quaternions, first nonzero WXYZ component positive initially, then flip when previous dot is negative. Use existing bake budget and warning conventions. Point aim gets an explicit POINT_AIM_ONLY: export warning. Verify decoded directions to 1e−5 rad at ticks. Use 1e−6 for native components and angles.

| Input | Expected |
|---|---|
| Origin node aims at [2,0,0] | Forward +X, top +Y, yaw −90°. |
| Parent +90° Y, child at zero aims at world [0,0,−2] | Local −90° Y, world identity. |
| Ramp scale [2,1,1], local normal [1,1,0] | Top [1,2,0]/√5, forward −Z. |
| Chair origins +X, −Z, −X, +Z about origin | Inward yaws +90°, 180°, −90°, 0°. |
| Upright top +Z, yaw toward +X | Forward +X, right −Y. |
| Spot and point at [0,2,0] aim at origin | Both report [0,−1,0]. Only spot has a GLB rotation channel when animated. |
| First op aims node at own child | CONSTRAINT_CYCLE at /ops/0/target. |
| Existing upright then first op full node aim | CONSTRAINT_CONFLICT at /ops/0/node. |
| Aim target linearly moves [−1,0,0] to [1,0,0] over 0…30, valid rest at −X | Frame 15 coincides. Inspect output 0 fails at /outputs/0/frame. |
| Animated spot at origin aims from −Z to +X via linear target movement over 30 ticks | 31 keys, midpoint direction [1,0,−1]/√2, consecutive quaternion dots ≥0. |

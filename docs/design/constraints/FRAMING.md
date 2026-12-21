# Shared perspective fit · proposal against 7d49bc2

Use a single fit over solved world boxes, direction, up, vertical FOV, aspect, margin and clipping policy. Return eye, centre, orthogonal up and clip distances. The same boxes and parameters produce the same result at rest or any integer frame. camera.frame samples its staged prefix once. constraint.frame samples each evaluated pose and writes eye, aim and up. Lens and clipping stay constant over an animated shot.

## Inputs and selection

* Add optional bounds to both ops. camera.frame defaults to subtree on each listed root for compatibility. Omitted nodes selects every effectively visible mesh once. constraint.frame requires one target and defaults to auto. For parity pass the same explicit bounds and roots. Self uses the root mesh. Subtree includes the root and descendants. Auto selects self if the root has a mesh, otherwise subtree. Resolve before visibility filtering.
* Drop meshes hidden by themselves or any ancestor. Deduplicate by node ID. Keep dependencies on the entire selected branch including hidden members so visibility edits invalidate the fit. Use one exact world AABB per visible mesh including evaluated skin deformation and joint dependencies. Empty selections fail INVALID_VALUE on nodes for one-shot or CONSTRAINT_BOUNDS on target for persistent. A failed sample uses the existing output frame path.
* Keep camera.frame defaults FOV 40°, direction [0,0.5,1], up [0,1,0], margin 0.15 in [0,4], aspect 1 in [0.05,20]. Persistent uses authored FOV and the same directional and padding defaults. Aspect means width/height. Fit once at declared aspect. Wider images have spare width. For narrower persistent renders issue “CONSTRAINT_ASPECT: ” plus camera ID and required aspect. Resolution never feeds back into the pose.

## Fit and clipping

Let b be normalized direction from subject toward eye, r = normalize(up × b), u = b × r. Preserve camera.frame validation (direction length ≥ 1e−9, raw up × b length ≥ 1e−6, FOV 1 through 170 degrees). C is the midpoint of the union box, R its half diagonal. For every corner of every individual box measure q = corner − C and z = q·b. Using individual corners avoids fitting empty corners of the union.

v = tan(FOV·π/360)/(1+margin), h = aspect·v. Depth d−z must cover both |q·r|/h and |q·u|/v. Start d at the maximum of 0.001, 0.001R and all z + max(|q·r|/h, |q·u|/v). Let Z and z₀ be maximum and minimum z.

* Fixed mode uses authored near and far for constraint.frame. Add optional paired near and far to camera.frame to request exactly this mode. Require 0 < near < far and finite values. A missing partner fails INVALID_VALUE at the supplied field. Increase d to max(d,Z+near). If d−z₀ > far + 1e−6 m the entire depth interval cannot fit. Report required far and advise increasing it. Use INVALID_VALUE at far for one-shot or CONSTRAINT_UNREACHABLE at camera for persistent, with standard upstream attribution.
* Automatic mode applies to camera.frame with both fields omitted, including camera replacement. Use the legacy near = clamp((d−Z)/2,0.001,0.05), far = max(1000,d+2R+1). Preserve the legacy distance for replay. For exceptionally thin end-on geometry with d−Z < 0.001, warn “FRAME_NEAR: use explicit near and far”. This retains legacy hashes while offering a safe explicit fit.
* Return eye = C+d b and target C. Keep the existing stored up convention for one-shot serialization and use u for the view. Preserve original f64 operation order on legacy requests. New one-shot behavior consists of opt-in bounds and clipping fields plus the thin-geometry warning. Replacing a camera via camera.frame still computes a fresh lens. Use matching fixed parameters for shot-to-shot parity.

## Five reference fits

All dimensions are full extents in metres. Use 90° vertical FOV, margin 0, aspect 1, direction +Z, up +Y and fixed clips [0.05,100] unless overridden. Compare eye coordinates within 1e−6. Run both entry points on identical selections.

| Case | Inputs | Calculation | Exact eye |
|---|---|---|---|
| Square | Cube side 2 at origin | 1 + max(1,1) | [0,0,2] |
| Wide | Size [8,2,2] at [3,1,−2], aspect 2, margin 0.25 | d=1+4/1.6=3.5 | [3,1,1.5] |
| Near bound | Cube side 2 at [0,2,0], near 3 | d=max(2,1+3)=4, required far 5 | [0,2,4] |
| Group | Meshless root, side 2 cubes at [−2,0,0] and [4,0,0], hidden side 2 cube at [100,0,0], auto | x spans −3 to 5, Cx=1, d=1+4 | [1,0,5] |
| Oblique | Cube side 2 at origin, direction [1,0,1] | corner [1,1,1] sets d=√2+1, side corners need √2 | [1+1/√2,0,1+1/√2] |

In case three far 4.99 must fail. In case four self must fail. With a visible side 2 mesh added at the group origin auto gives [0,0,2] and subtree gives [1,0,5].

# Image quality: engine3d against Blender 4.0.2 (Eevee and Cycles)

One still-life scene (bevelled wooden table, ceramic cup made by a boolean, chrome sphere,
teal torus, red cone, one sun, floor), built in engine3d from [`scene.json`](scene.json),
exported to GLB, and rendered by Blender from that GLB with [`blender_render.py`](blender_render.py).
Camera, geometry and sun direction are identical: the GLB carries them, and the Blender
images line up with engine3d's pixel for pixel. 960 x 480. One run each, on a 4-core
Xeon with no hardware GPU.

![All four renders](grid.png)

Close-up of the table top (same crop in each):

![Close-up](closeup.png)

## What differs, and why

| Aspect | engine3d (`high`) | Blender Eevee | Blender Cycles |
|---|---|---|---|
| Geometry, silhouettes, bevels | Same | Same | Same |
| Edge anti-aliasing | Clean (MSAA + 2x2 SS) | Clean | Clean, with sampling grain |
| Chrome sphere | Reflects the built-in studio soft boxes only: the table, cup and floor are **not** in it | Reflects the scene (screen-space reflections) | Reflects the scene exactly: table below, cup beside it |
| Shadows | Soft, one width everywhere | Soft | Physically soft: sharp at contact, wider with distance |
| Contact darkening | AO (new) | AO | Exact |
| Bounced light (colour bleeding) | None | None to speak of | Yes: faint warm light from the table on the cup and sphere |
| Colour and exposure | Brighter and more saturated (auto exposure, ACES) | Duller, photographic (AgX) | Same as Eevee |
| Noise | None | None | Visible grain (this Blender build has no denoiser) |

Mean sRGB inside each object (engine3d's object-ID pass, edges excluded):

| Object | engine3d high | Eevee | Cycles |
|---|---|---|---|
| Table top | 190, 159, 116 | 133, 104, 80 | 132, 105, 81 |
| Cup | 189, 189, 188 | 156, 157, 157 | 156, 153, 150 |
| Chrome sphere | 126, 126, 128 | 131, 124, 119 | 133, 125, 120 |
| Torus | 61, 167, 172 | 61, 130, 137 | 62, 127, 132 |
| Cone | 205, 77, 63 | 160, 59, 47 | 158, 58, 46 |

Eevee and Cycles agree within a few levels. engine3d is about 1.3x brighter and keeps more
saturation. Exposure is not matched exactly: the Blender script normalises the sun and sets
the exposure and world by hand, so the brightness gap partly reflects that choice. It is not
a renderer defect. The tone curve difference (ACES against AgX) is real and visible.

## Time

| Renderer | Render time |
|---|---:|
| engine3d `standard` | 0.10 s |
| engine3d `high` (SS, soft shadows, AO) | 0.29 s |
| Blender Eevee, 64 samples | 10.7 s |
| Blender Cycles, 256 samples, CPU | 12.1 s |

Not a like-for-like speed claim: Eevee is a GPU renderer and ran here on Mesa's software
OpenGL, which slows it down far more than it would on real hardware. Cycles is a path tracer
doing much more work. engine3d also ran on a software GPU (lavapipe). Blender start-up
(about 0.45 s) is excluded from its times.

## Update: after fixing the gaps

All four gaps above now have opt-in fixes (the fourth, bounced light, is approximate), all on by default with `quality:"high"`
except the tone mapper, which is chosen with `tonemap:"agx"`:

- **Scene reflections** (`reflections`): up to four reflective objects get a 128² cube map
  rendered from their centre each frame. The chrome sphere now shows the table below it and
  the cup beside it, the right way round (checked by a test with a red wall on one side).
- **AgX** (`tonemap:"agx"`): Blender's default view transform. Colours lose the "CG"
  saturation and move toward Blender's.
- **Contact-hardening shadows** (PCSS): the table's shadow is soft, the legs' shadows are
  sharp where they meet the floor.

The grid and close-up at the top now show engine3d `high` before these fixes (ACES), and
`high` with `tonemap:"agx"` after them, beside Eevee and Cycles.

Mean sRGB inside each object, re-measured (same method as above):

| Object | engine3d high, before | engine3d high + agx, now | Eevee | Cycles |
|---|---|---|---|---|
| Table top | 191, 160, 118 | 165, 140, 114 | 133, 105, 80 | 133, 105, 81 |
| Cup | 190, 190, 190 | 162, 162, 162 | 157, 158, 158 | 157, 153, 150 |
| Chrome sphere | 129, 129, 131 | 109, 105, 103 | 131, 124, 120 | 134, 126, 121 |
| Torus | 62, 169, 174 | 84, 146, 151 | 61, 131, 138 | 62, 128, 133 |
| Cone | 207, 78, 65 | 185, 91, 83 | 161, 60, 47 | 159, 59, 46 |

The cup now matches Blender within 5 levels. The remaining difference is mostly overall
brightness: engine3d's automatic exposure picks a brighter image than the exposure set by
hand in the Blender script, so the table and cone stay lighter. The sphere is darker
than in Blender because it now reflects the brown table and the dark sky over the
built-in studio lights, as Blender's does, but with a lower-resolution probe.

Time for `high` + agx with reflections (2 probes) on this scene: **0.33 s** warm
(3 runs: 320, 332, 331 ms), against 0.29 s for the old `high`. Eevee took 10.7 s and Cycles
12.1 s on the same machine (see the caveats above).

**Bounced light** (`bounce`, on by default with `high`): screen-space, one bounce. Lit
surfaces near a point send their colour back to it, tinted by the point's own material
colour. The cup now warms where it faces the wooden table, as in Cycles:

![Bounce off, bounce on, Cycles](bounce.png)

Warmth of the cup (mean red minus blue, sRGB levels), top half / lower middle / bottom:

| | Top | Lower middle | Bottom |
|---|---:|---:|---:|
| engine3d, bounce off | 0.6 | 1.2 | 1.1 |
| engine3d, bounce on | 2.2 | 8.7 | 5.9 |
| Cycles | 3.9 | 9.7 | 12.3 |

It is weaker than Cycles at the very bottom, where Cycles also gathers light from table
surface the camera cannot see and from more than one bounce. Its cost is within run-to-run
noise (4 warm runs each: 341-350 ms with it, 328-365 ms without).

Still missing: glass and refraction; area lights (point and spot lights have since been added,
with cube-map shadows); exact reflections
(probes are approximate: an object does not reflect itself, and flat mirrors are not
exact); and bounced light from surfaces off screen.

## Verdict

engine3d at `high` is close to Eevee for matte and plastic objects: shape, edges, shadows
and contact darkening hold up side by side. It is clearly behind on:

1. **Reflections of the scene** in metal and glossy surfaces: the most visible gap.
2. **Tone and colour**: Blender's AgX looks more photographic; engine3d looks brighter and
   more "CG".
3. **Shadow softness that grows with distance** (contact-hardening shadows).
4. **Bounced light**, which only Cycles has.

It is far behind Cycles on physical accuracy (bounce light, exact reflections), as expected
of a rasteriser. It is 35x or more faster here, though Eevee on a real GPU would narrow
that gap a lot.

Suggested order of fixes, each as an opt-in option so the defaults keep their speed:
a `tonemap: "agx"` option (small); scene reflections through a reflection probe (a cube map
rendered from the scene, for metal and glossy materials); contact-hardening (PCSS) shadows;
then an approximate bounce light.

Note (22 December 2026): ambient occlusion sampling and round bevel corners have changed since
these pictures and numbers were made. They have not been re-run.

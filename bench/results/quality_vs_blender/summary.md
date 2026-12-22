# Image quality: engine3d against Blender 4.0.2 (Eevee and Cycles)

Two scenes, built in engine3d, exported to GLB and rendered by Blender from that GLB, so the
geometry, materials, cameras and lamps are the same. Run on 22 December 2026 on a 4-core
Xeon with no hardware GPU. Earlier versions of this comparison are in the git history.

## A lamp-lit room

[`examples/reading_corner.py`](../../../examples/reading_corner.py), 900 x 600, rendered in
Cycles with [`blender_room.py`](blender_room.py). Exposure is computed from the scene's EV,
not matched by eye.

![engine3d and Cycles](room.jpg)

| | engine3d `high` + `agx` | Blender Cycles, 512 samples |
|---|---|---|
| Render time | 1.5 s | 472 s |
| Noise | None | Grain (this Blender build has no denoiser) |

The light pools above and below the shade have the same shape and nearly the same soft edge
in both, and most colours agree. Mean sRGB of small patches:

| Patch | engine3d | Cycles |
|---|---|---|
| Lit wall under the shade | 181, 163, 129 | 225, 195, 166 |
| Lit ceiling edge | 205, 182, 139 | 216, 185, 153 |
| Dark wall by the picture | 69, 49, 21 | 84, 51, 24 |
| Chair seat | 145, 87, 49 | 179, 95, 46 |
| Rug | 106, 30, 14 | 104, 34, 5 |
| Floor | 93, 42, 11 | 86, 38, 3 |
| Books | 88, 53, 28 | 65, 29, 7 |
| Ottoman, side facing us | 112, 89, 61 | 32, 13, 2 |

What differs, and why:

- **Fill light.** In engine3d two extra lamps without shadows stand in for the light the room
  sends back. Cycles works that light out itself, so they are switched off there. They light
  everything facing them, so the bookcase and above all the front of the ottoman come out
  too bright in engine3d. This is the largest error in the picture.
- **Glow** round the bulbs, the flame and the horizon is a lens effect that Cycles does not
  add by itself. `"glow": false` turns it off.
- The time is not a like-for-like speed claim: Cycles is a path tracer that does far more
  work, and a denoiser would let it stop much earlier.

## A still life in the sun

[`scene.json`](scene.json) (bevelled table, cup made by a boolean, chrome sphere, torus, cone,
one sun, floor), 960 x 480, rendered with [`blender_render.py`](blender_render.py). Here the
sun, sky and exposure of the Blender images are set by hand.

![All four renders](grid.png)

![Close-up](closeup.png)

Mean sRGB inside each object (engine3d's object-ID pass, edges excluded):

| Object | engine3d high (ACES) | engine3d high + agx | Eevee | Cycles |
|---|---|---|---|---|
| Table top | 193, 161, 119 | 166, 141, 115 | 134, 105, 80 | 133, 106, 82 |
| Cup | 202, 199, 195 | 172, 169, 166 | 157, 158, 158 | 157, 154, 151 |
| Chrome sphere | 159, 149, 140 | 140, 133, 127 | 132, 125, 120 | 134, 126, 122 |
| Torus | 64, 173, 178 | 86, 150, 154 | 61, 132, 139 | 62, 129, 134 |
| Cone | 209, 79, 65 | 187, 92, 84 | 161, 60, 47 | 159, 59, 46 |

engine3d is brighter: its automatic exposure picks a brighter image than the hand-set one.
Brighter colours also look paler under AgX, so the cone and torus are less saturated.

**This run found a bug.** Reflection probes lit every surface from the wrong side, so the
table in the chrome sphere was dark brown (the sphere averaged 121, 117, 116). It is fixed,
with a test, and the sphere is now within 7 levels of Cycles.

**Bounced light** (`bounce`): warmth of the cup (mean red minus blue, sRGB levels) where it
faces the wooden table:

![Bounce off, bounce on, Cycles](bounce.png)

| | Top half | Lower middle | Bottom |
|---|---:|---:|---:|
| engine3d, bounce off | 1.6 | 1.9 | 1.8 |
| engine3d, bounce on | 3.0 | 9.2 | 7.0 |
| Cycles | 3.8 | 8.4 | 10.7 |

| Renderer | Render time |
|---|---:|
| engine3d `standard` | 0.03 s |
| engine3d `high` + `agx` | 0.36 s |
| Blender Eevee, 64 samples | 8.5 s |
| Blender Cycles, 256 samples, CPU | 11.9 s |

engine3d: median of 7 warm runs, PNG encoding included. Blender: one run, start-up excluded.
Eevee is a GPU renderer running on Mesa's software OpenGL here, which slows it far more than
real hardware would, and engine3d also ran on a software GPU (lavapipe).

## What is still missing

1. **Bounced light that knows what it can reach**: from surfaces off screen and with shadows.
   It is why rooms need fill lamps, and those are the biggest error above.
2. **More than one shadow-casting lamp**, and more than four lights.
3. Glass and refraction, area lights, and exact mirrors (probes are approximate, and an
   object does not reflect itself).

In daylight, matte, plastic and metal objects are close to Eevee. In a lamp-lit room the
picture is close to Cycles in mood and shape, but not in its shadows and bounced light.

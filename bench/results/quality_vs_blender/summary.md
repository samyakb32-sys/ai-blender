# Image quality: engine3d against Blender 4.0.2 (Eevee and Cycles)

Four scenes, built in engine3d, exported to GLB and rendered by Blender from that GLB, so the
geometry, materials, cameras and lamps are the same. Run on 22 December 2026 on a 4-core
Xeon with no hardware GPU. Earlier versions of this comparison are in the git history.

**Only the glass scene uses the current renderer.** The other three were rendered before traced
reflections, area lights, adaptive sampling and the corrected `agx`; their pictures and numbers
were not redone.

## A glass of juice in window light

[`glass.json`](glass.json), 640 x 640: a tumbler, a half-clear juice and one area light. Cycles
gets the GLB and its sidecar through the bridge ([`blender_glass.py`](blender_glass.py)), with
the same camera, light and exposure (EV 8, AgX).

![engine3d and Cycles at 20 and 256 samples](glass.jpg)

Mean sRGB of 10 x 10 pixel patches at 320 x 320; Cycles with 1500 samples and no clamp:

| Patch | engine3d `high` | Cycles |
|---|---|---|
| Wall | 134, 131, 126 | 137, 133, 129 |
| Wall through the empty part of the glass | 94, 71, 48 | 106, 85, 63 |
| Floor, left of the glass | 127, 98, 70 | 134, 107, 82 |
| Floor in front | 134, 105, 76 | 144, 114, 85 |
| Floor, far right | 100, 76, 54 | 107, 85, 64 |
| Shadow through the juice | 56, 32, 12 | 76, 50, 32 |
| Juice, left | 178, 129, 59 | 186, 131, 74 |
| Juice, middle | 149, 87, 1 | 147, 82, 1 |
| Juice, right | 119, 55, 0 | 113, 51, 3 |

Over the whole picture, blocks differ by 7.0 levels on average. engine3d is a little darker and its
floor less blue; the shadow behind the juice, where Cycles focuses light, is too dark, and the
sides of the glass are paler and have some specks. Part of that is the reference: Cycles was limited
to 16 bounces here, and with 128 some of its glass edges come out lighter too.

A first version of this comparison had the juice up to 43 levels too bright, for two reasons:

- engine3d's `agx` was a common approximation of AgX that is 7 levels off Blender's on average, and
  up to 57 on strong colours. It is now fitted to Blender's own output (0.7 on average, 19 at worst).
- Cycles' "Filter Glossy" setting, on by default, darkened what is lit through glass. It is off here.

| | Render time | Grain | Blocks off the reference |
|---|---:|---:|---:|
| engine3d `standard` | 10.3 s | 0.0 | 7.0 |
| engine3d `high` | 12.3 s | 0.0 | 7.0 |
| Cycles, 20 samples | 8.1 s | 3.8 | 2.3 |
| Cycles, 256 samples | 94 s | 1.8 | 0.9 |

Grain: median difference of a pixel from its four neighbours, in sRGB levels. engine3d: median of
3 runs; Cycles: one run each. In similar time Cycles is closer to the truth but grainy; engine3d is
clean without a denoiser. At 256 samples Cycles still has some grain.

## A lamp-lit room

[`examples/reading_corner.py`](../../../examples/reading_corner.py), 900 x 600: one lamp, a
dim blue spot for the dusk, and emissive materials. Rendered in Cycles with
[`blender_room.py`](blender_room.py). Exposure is computed from the scene's EV, not matched by
eye, and there are no fill lamps.

![engine3d and Cycles](room.jpg)

The Cycles picture uses Blender's default clamp on bright samples (10), which keeps the grain
down but loses light, so it is too dark. For numbers, Cycles ran again without the clamp, with
3000 samples at 300 x 200, and its linear light was averaged over blocks before tone mapping.
Mean sRGB of 10 x 10 pixel patches of that size:

| Patch | engine3d | Cycles, unclamped |
|---|---|---|
| Lit wall under the shade | 218, 186, 139 | 219, 188, 139 |
| Wall above the picture | 122, 76, 43 | 121, 79, 48 |
| Dark wall near the corner | 113, 67, 26 | 107, 64, 23 |
| Ceiling | 204, 170, 121 | 207, 174, 127 |
| Chair | 174, 99, 58 | 195, 115, 66 |
| Cushion | 68, 74, 41 | 73, 76, 41 |
| Rug | 119, 25, 12 | 121, 32, 14 |
| Ottoman, side facing us | 62, 23, 8 | 58, 20, 2 |
| Books | 81, 41, 13 | 90, 37, 8 |
| Floor | 179, 114, 64 | 175, 107, 57 |

Over the whole picture, blocks differ by 7.3 levels on average (median 4.4); engine3d is
3% darker overall. The chair is the largest difference in the table. Before bounced light was
traced, two hand-placed fill lamps stood in for it, and the ottoman was 112, 89, 61.

| | engine3d `high` + `agx` | Cycles, 512 samples |
|---|---|---|
| Render time | 2.3 s | 472 s |
| Noise | None | Grain (this Blender build has no denoiser) |

This is not a like-for-like speed claim: Cycles is a general path tracer that also handles glass,
exact reflections and any light, and a denoiser would let it stop much earlier. engine3d's
glow round bright things is a lens effect that Cycles does not add by itself.

## Several lamps

[`lamps.json`](lamps.json), 900 x 600: three bulbs and a spot light of different colours, each
casting its own shadow. Cycles: `blender_room.py lamps.glb OUT.png 200 0 2.18 0.05`.

![Four lamps in engine3d and Cycles](lamps.jpg)

Blocks of 22 x 30 pixels inside the room differ by 6.1 sRGB levels on average (median 4.7);
engine3d is a little brighter and its floor less orange. The first try of this picture showed
that the tabletop cast no shadow on the front legs: the soft shadow filter missed blockers
close to a surface when the bulb was bigger than about 3 cm. That is fixed and tested.

| Lamps casting shadows (of 4) | `high` | `high`, `bounce` off | `standard` |
|---|---:|---:|---:|
| 0 | 0.28 s | 0.18 s | 0.041 s |
| 1 | 0.36 s | 0.26 s | 0.043 s |
| 2 | 0.42 s | 0.33 s | 0.046 s |
| 4 | 0.54 s | 0.43 s | 0.053 s |

Median of 5 warm runs with the shadow maps already drawn. Cycles took 44 s for 200 samples.

## A still life in the sun

[`scene.json`](scene.json) (bevelled table, cup made by a boolean, chrome sphere, torus, cone,
one sun, floor), 960 x 480, rendered with [`blender_render.py`](blender_render.py). Here the
sun, sky and exposure of the Blender images are set by hand.

![All four renders](grid.png)

![Close-up](closeup.png)

Mean sRGB inside each object (engine3d's object-ID pass, edges excluded):

| Object | engine3d high (ACES) | engine3d high + agx | Eevee | Cycles |
|---|---|---|---|---|
| Table top | 198, 166, 123 | 170, 145, 118 | 134, 105, 80 | 133, 106, 82 |
| Cup | 217, 212, 207 | 185, 181, 177 | 157, 158, 158 | 157, 154, 151 |
| Chrome sphere | 168, 154, 143 | 148, 137, 129 | 132, 125, 120 | 134, 126, 122 |
| Torus | 73, 189, 192 | 96, 163, 166 | 61, 132, 139 | 62, 129, 134 |
| Cone | 217, 82, 66 | 195, 96, 86 | 161, 60, 47 | 159, 59, 46 |

engine3d is brighter: its automatic exposure picks a brighter image than the hand-set one.
Brighter colours also look paler under AgX, so the cone and torus are less saturated.

**Bounced light** (`bounce`): warmth of the cup (mean red minus blue, sRGB levels) where it
faces the wooden table:

![Bounce off, bounce on, Cycles](bounce.png)

| | Top half | Lower middle | Bottom |
|---|---:|---:|---:|
| engine3d, bounce off | 1.6 | 1.9 | 1.8 |
| engine3d, bounce on | 7.3 | 10.6 | 11.3 |
| Cycles | 3.8 | 8.4 | 10.7 |

| Renderer | Render time |
|---|---:|
| engine3d `standard` | 0.03 s |
| engine3d `high` + `agx` | 0.40 s |
| Blender Eevee, 64 samples | 8.5 s |
| Blender Cycles, 256 samples, CPU | 11.9 s |

engine3d: median of 7 warm runs, PNG encoding included. Blender: one run, start-up excluded.
Eevee is a GPU renderer running on Mesa's software OpenGL here, which slows it far more than
real hardware would, and engine3d also ran on a software GPU (lavapipe).

## What is still missing

1. Glass does not colour with depth.
2. Caustics: light focused by glass or mirrors.
3. Speed on glass: close-ups take about 10 s on 4 CPU cores.
4. The thin dark line right where two objects touch is fainter than in Cycles: bounced light is
   found every few pixels, not at each one.

In daylight, matte, plastic and metal objects are close to Eevee. In a lamp-lit room the
picture is close to Cycles, bounced light included.

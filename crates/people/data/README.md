# people.bin

The body behind `character.create`: points, faces, UVs, joint weights, body shapes and face
shapes, packed by `scripts/people_data.py`.

It is made only from data of the MakeHuman community that is released under
[CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/) (public domain): the `hm08` base
mesh, its `macrodetails` and `expression` targets, the `game_engine` rig with its weights and
the `mpfb_*` masks, as shipped in the folder `anny/data/mpfb2` of the PyPI package `anny` 0.6.2
with its CC0 licence file. The base mesh states: "explicitly released as CC0 in september 2020",
by Data Collection AB, Joel Palmius and Jonas Hauquier. No program code of MakeHuman, MPFB or
anny is used here.

The trunk of the body is left out, since it is always under clothes.

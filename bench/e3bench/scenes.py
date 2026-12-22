"""Harder constraint tasks: several rules at once, rules that depend on other rules, cameras
and animation. Checkers judge the outcome (positions, facings, what the camera sees), never
which ops were used, before and after an edit the agent is not told about.
"""

from __future__ import annotations

import math

TOL = 1e-3


def _rotate(q: list[float], v: list[float]) -> list[float]:
    x, y, z, w = q
    t = [2 * (y * v[2] - z * v[1]), 2 * (z * v[0] - x * v[2]), 2 * (x * v[1] - y * v[0])]
    return [v[0] + w * t[0] + y * t[2] - z * t[1],
            v[1] + w * t[1] + z * t[0] - x * t[2],
            v[2] + w * t[2] + x * t[1] - y * t[0]]


def _angle(a: list[float], b: list[float]) -> float:
    dot = sum(p * q for p, q in zip(a, b)) / (math.hypot(*a) * math.hypot(*b) or 1)
    return math.degrees(math.acos(max(-1, min(1, dot))))


def _sub(a: list[float], b: list[float]) -> list[float]:
    return [p - q for p, q in zip(a, b)]


class Stage:
    """One look at the scene; collects what is wrong."""

    def __init__(self, mcp, scene: str, name: str, frame: int = 0):
        self.name, self.why = name, []
        body = mcp.full("inspect", {"scene": scene, "frame": frame})
        self.nodes = {n["id"]: n for n in body.get("nodes", [])}
        self.body = body
        for c in body.get("constraints", []):
            if not c["satisfied"]:
                self.bad(f"rule `{c['op'].get('id')}` is not satisfied")

    def bad(self, text: str) -> None:
        self.why.append(f"{self.name}: {text}")

    def pos(self, n: str) -> list[float]:
        return self.nodes[n]["world_translation"]

    def box(self, n: str) -> tuple[list[float], list[float]]:
        return self.nodes[n]["world_bounds"]["min"], self.nodes[n]["world_bounds"]["max"]

    def near(self, what: str, got: list[float] | float, want: list[float] | float) -> None:
        g, w = (got, want) if isinstance(got, list) else ([got], [want])
        if any(abs(a - b) > TOL for a, b in zip(g, w)):
            self.bad(f"{what} is {[round(v, 4) for v in g]}, want {[round(v, 4) for v in w]}")

    def aims(self, what: str, got: list[float], want: list[float]) -> None:
        if _angle(got, want) > 0.5:
            self.bad(f"{what} is {_angle(got, want):.1f} degrees off")

    def size(self, n: str, want: list[float]) -> None:
        self.near(f"scale of `{n}`", self.nodes[n]["world_scale"], want)

    def on_top(self, a: str, b: str) -> None:
        (alo, ahi), (blo, bhi) = self.box(a), self.box(b)
        self.near(f"bottom of `{a}`", alo[1], bhi[1])
        for i in (0, 2):
            self.near(f"centre of `{a}` on {'xyz'[i]}", (alo[i] + ahi[i]) / 2, (blo[i] + bhi[i]) / 2)


def check(look, probe: list[dict], ids: list[str], frames: list[int], scene: str, mcp) -> list[str]:
    why = []
    for name, ops in (("before the edit", []), ("after the edit", probe)):
        if ops:
            r = mcp.full("apply", {"scene": scene, "ops": ops})
            if not r["ok"]:
                return why + [f"the later edit was refused: {r['error']['message']}"]
        for f in frames:
            s = Stage(mcp, scene, f"{name}, frame {f}" if len(frames) > 1 else name, f)
            missing = [i for i in ids if i not in s.nodes]
            if missing:
                return why + [f"missing nodes {missing}"]
            look(s, mcp, scene, f)
            why += s.why
    return why


# ------------------------------------------------------------------ dining: circle, yaw, frame

CHAIRS = [f"chair_{i}" for i in range(1, 7)]


def _dining(s: Stage, mcp, scene: str, frame: int) -> None:
    c = s.pos("table")
    for i, n in enumerate(CHAIRS):
        a = math.radians(60 * i)
        s.near(f"`{n}`", s.pos(n), [c[0] + 1.5 * math.cos(a), 0.225, c[2] - 1.5 * math.sin(a)])
        to = _sub(c, s.pos(n))
        s.aims(f"front of `{n}`", _rotate(s.nodes[n]["world_rotation"], [0, 0, -1]), [to[0], 0, to[2]])
        s.size(n, [1, 1, 1])
    r = mcp.full("render", {"scene": scene, "camera": "cam", "size": [320, 320], "preview_edge": 0})
    if not r.get("ok"):
        return s.bad("camera `cam` does not render")
    seen = {o["node"]: o for o in r["artifacts"][0]["objects"]}
    for n in ["table", *CHAIRS]:
        o = seen.get(n)
        if not o or o["clipped"] or o["visible_pixels"] == 0:
            s.bad(f"`{n}` is not fully in the picture")


DINING_SETUP = [
    {"op": "mesh.cylinder", "id": "top", "radius": 0.8, "height": 0.75},
    {"op": "mesh.box", "id": "seat", "size": [0.45, 0.45, 0.45]},
    {"op": "mesh.box", "id": "back", "size": [0.45, 0.5, 0.06]},
    {"op": "node.create", "id": "table", "mesh": "top", "translation": [0.5, 0.375, 0]},
    *(op for i, n in enumerate(CHAIRS) for op in (
        {"op": "node.create", "id": n, "mesh": "seat", "translation": [i - 3, 0.225, 4]},
        {"op": "node.create", "id": f"{n}_back", "mesh": "back", "parent": n, "translation": [0, 0.475, 0.255]})),
    {"op": "camera.look_at", "id": "cam", "eye": [0, 3, 9], "target": [0, 0.5, 0]},
]
DINING_ANSWER = [
    {"op": "constraint.circle", "id": "ring", "nodes": CHAIRS, "target": "table", "radius": 1.5},
    *({"op": "constraint.yaw", "id": f"face_{n}", "node": n, "target": "table"} for n in CHAIRS),
    {"op": "node.create", "id": "dining_set"},
    *({"op": "node.update", "id": n, "parent": "dining_set"} for n in ["table", *CHAIRS]),
    {"op": "constraint.frame", "id": "shot", "camera": "cam", "target": "dining_set"},
]

# ------------------------------------------------------------------ shelf: line and align

BOOKS = [f"book_{i}" for i in range(1, 6)]


def _shelf(s: Stage, *_) -> None:
    (lo, hi), at = s.box("shelf"), s.pos("shelf")
    boxes = [s.box(b) for b in BOOKS]
    for a, b, x, y in zip(BOOKS, BOOKS[1:], boxes, boxes[1:]):
        s.near(f"gap between `{a}` and `{b}`", y[0][0] - x[1][0], 0.01)
    s.near("middle of the row", (boxes[0][0][0] + boxes[-1][1][0]) / 2, at[0])
    for b, (blo, bhi) in zip(BOOKS, boxes):
        s.near(f"bottom of `{b}`", blo[1], hi[1])
        s.near(f"`{b}` front to back", (blo[2] + bhi[2]) / 2, (lo[2] + hi[2]) / 2)


SHELF_SETUP = [
    {"op": "mesh.box", "id": "plank", "size": [1.2, 0.03, 0.3]},
    {"op": "node.create", "id": "shelf", "mesh": "plank", "translation": [0.4, 1, -0.5]},
    *(op for i, (b, w, h) in enumerate(zip(BOOKS, [0.04, 0.06, 0.03, 0.08, 0.05], [0.25, 0.3, 0.22, 0.28, 0.2]))
      for op in ({"op": "mesh.box", "id": f"{b}_mesh", "size": [w, h, 0.18]},
                 {"op": "node.create", "id": b, "mesh": f"{b}_mesh", "translation": [i * 0.3, h / 2, 1]})),
]
SHELF_ANSWER = [
    {"op": "constraint.line", "id": "row", "nodes": BOOKS, "target": "shelf", "axis": "x", "gap": 0.01},
    *({"op": "constraint.align", "id": f"{b}_up", "node": b, "target": "shelf", "axis": "y", "face": "min", "to": "max"}
      for b in BOOKS),
    *({"op": "constraint.align", "id": f"{b}_depth", "node": b, "target": "shelf", "axis": "z"} for b in BOOKS),
]

# ------------------------------------------------------------------ chase: animation, camera, light

CHASE_FRAMES = [0, 25, 60]


def _chase(s: Stage, mcp, scene: str, frame: int) -> None:
    car, tower = s.pos("car"), s.pos("tower")
    s.near("`drone`", s.pos("drone"), [car[0], car[1] + 2, car[2]])
    q, to = s.nodes["drone"]["world_rotation"], _sub(tower, s.pos("drone"))
    s.aims("nose of `drone`", _rotate(q, [0, 0, -1]), [to[0], 0, to[2]])
    s.aims("top of `drone`", _rotate(q, [0, 1, 0]), [0, 1, 0])
    views = {c["id"]: (c["eye"], _sub(c["target"], c["eye"])) for c in s.body.get("cameras", [])}
    views |= {v["id"]: (v["position"], v["direction"]) for v in s.body.get("lights", [])}
    for v, eye in (("cam", [0, 3, 9]), ("spot", [0, 5, -4])):
        if v not in views:  # inspect lists only what a rule drives
            s.bad(f"`{v}` does not follow the car")
            continue
        s.near(f"position of `{v}`", views[v][0], eye)
        s.aims(f"aim of `{v}`", views[v][1], _sub(car, eye))


CHASE_SETUP = [
    {"op": "mesh.box", "id": "body", "size": [1.6, 0.6, 0.8]},
    {"op": "mesh.box", "id": "hull", "size": [0.3, 0.1, 0.5]},
    {"op": "mesh.cylinder", "id": "mast", "radius": 0.2, "height": 6},
    {"op": "node.create", "id": "car", "mesh": "body", "translation": [-4, 0.3, 0]},
    {"op": "track.set", "node": "car", "path": "translation", "keys": [[0, [-4, 0.3, 0]], [60, [4, 0.3, 1]]]},
    {"op": "node.create", "id": "drone", "mesh": "hull", "translation": [0, 0.05, 3]},
    {"op": "node.create", "id": "tower", "mesh": "mast", "translation": [6, 3, -6]},
    {"op": "camera.look_at", "id": "cam", "eye": [0, 3, 9], "target": [0, 0.5, 0]},
    {"op": "light.spot", "id": "spot", "position": [0, 5, -4], "direction": [0, -1, 0], "lumens": 8000},
]
CHASE_ANSWER = [
    {"op": "constraint.offset", "id": "hover", "node": "drone", "target": "car", "offset": [0, 2, 0]},
    {"op": "constraint.yaw", "id": "nose", "node": "drone", "target": "tower"},
    {"op": "constraint.look_at", "id": "cam_aim", "camera": "cam", "target": "car"},
    {"op": "constraint.look_at", "id": "spot_aim", "light": "spot", "target": "car"},
]

# ------------------------------------------------------------------ ramp: attach, upright, chain


def _ramp(s: Stage, *_) -> None:
    ramp = s.nodes["ramp"]
    q, scale = ramp["world_rotation"], ramp["world_scale"]
    up = _rotate(q, [0, 1, 0])
    foot = [a + b for a, b in zip(s.pos("ramp"), _rotate(q, [0.5 * scale[0], 0.05 * scale[1], 0]))]
    along = _rotate(s.nodes["pole"]["world_rotation"], [0, 1, 0])
    s.aims("`pole`", along, up)
    s.near("foot of `pole`", [p - 0.5 * a for p, a in zip(s.pos("pole"), along)], foot)
    s.near("`ball`", s.pos("ball"), [p + 0.6 * a for p, a in zip(s.pos("pole"), along)])
    for n in ("pole", "ball"):
        s.size(n, [1, 1, 1])


RAMP_SETUP = [
    {"op": "mesh.box", "id": "board", "size": [3, 0.1, 1]},
    {"op": "mesh.cylinder", "id": "rod", "radius": 0.04, "height": 1},
    {"op": "mesh.sphere", "id": "globe", "radius": 0.1},
    {"op": "node.create", "id": "ramp", "mesh": "board", "translation": [0, 1, 0], "rotation_euler_deg": [0, 0, 20]},
    {"op": "node.create", "id": "pole", "mesh": "rod", "translation": [3, 0.5, 0]},
    {"op": "node.create", "id": "ball", "mesh": "globe", "translation": [4, 0.1, 0]},
]
# A stretched ramp is only ever scaled along X here, so its thickness stays 0.1.
RAMP_ANSWER = [
    {"op": "constraint.upright", "id": "pole_up", "node": "pole", "target": "ramp"},
    {"op": "constraint.attach", "id": "pole_at", "node": "pole", "target": "ramp", "point": [0.5, 0.55, 0]},
    {"op": "constraint.attach", "id": "ball_at", "node": "ball", "target": "pole", "point": [0, 0.6, 0]},
]

# ------------------------------------------------------------------ shrine: five rules deep


def _shrine(s: Stage, *_) -> None:
    left = s.pos("stand_left")
    s.near("`stand_right`", s.pos("stand_right"), [-left[0], left[1], left[2]])
    s.on_top("vase_left", "stand_left")
    s.on_top("vase_right", "stand_right")
    s.on_top("cage", "vase_right")
    (lo, hi), (clo, chi) = s.box("bird"), s.box("cage")
    for i in range(3):
        if lo[i] < clo[i] + 0.02 - TOL or hi[i] > chi[i] - 0.02 + TOL:
            return s.bad(f"`bird` is not 2 cm inside `cage` on {'xyz'[i]}")


SHRINE_SETUP = [
    {"op": "mesh.box", "id": "stand", "size": [0.5, 1, 0.5]},
    {"op": "mesh.cylinder", "id": "vase", "radius": 0.15, "height": 0.4},
    {"op": "mesh.box", "id": "cage_box", "size": [0.4, 0.4, 0.4]},
    {"op": "mesh.sphere", "id": "bird_ball", "radius": 0.06},
    {"op": "node.create", "id": "stand_left", "mesh": "stand", "translation": [-1.5, 0.5, 0]},
    {"op": "node.create", "id": "stand_right", "mesh": "stand", "translation": [0.8, 0.5, 1]},
    {"op": "node.create", "id": "vase_left", "mesh": "vase", "translation": [0, 0.2, 2]},
    {"op": "node.create", "id": "vase_right", "mesh": "vase", "translation": [1, 0.2, 2]},
    {"op": "node.create", "id": "cage", "mesh": "cage_box", "translation": [2, 0.2, 2], "visible": False},
    {"op": "node.create", "id": "bird", "mesh": "bird_ball", "translation": [1.4, 1.7, 0.4]},
]
SHRINE_ANSWER = [
    {"op": "constraint.mirror", "id": "pair", "node": "stand_right", "target": "stand_left"},
    {"op": "constraint.rest", "id": "vl", "node": "vase_left", "target": "stand_left"},
    {"op": "constraint.rest", "id": "vr", "node": "vase_right", "target": "stand_right"},
    {"op": "constraint.rest", "id": "cg", "node": "cage", "target": "vase_right"},
    {"op": "constraint.inside", "id": "in", "node": "bird", "target": "cage", "margin": 0.02},
]

# (id, prompt, look, later edit, nodes that must exist, frames, setup, answer)
SPECS = [
    ("dining", "Scene `{s}` holds a round `table`, six chairs `chair_1`..`chair_6` (their front is local -Z) and "
     "a camera `cam`. Seat the chairs evenly round the table: each chair's origin 1.5 m from the table's axis, "
     "chair_1 on the +X side and the rest in order counter-clockwise seen from above, all facing the table. "
     "`cam` must show the table and all six chairs, uncut, in a square picture. All of this must keep holding by "
     "itself when someone later moves or resizes the table; the chairs stay on the floor and keep their size.",
     _dining, [{"op": "node.update", "id": "table", "translation": [-3, 0.375, -2], "scale": [1.3, 1, 1.3]}],
     ["table", *CHAIRS], [0], DINING_SETUP, DINING_ANSWER),
    ("shelf", "Scene `{s}` holds a `shelf` and five books of different sizes, `book_1`..`book_5`. Stand them on the "
     "shelf in that order along +X with 1 cm between neighbours, the row centred on the shelf left to right and "
     "each book centred front to back. It must stay exactly like that by itself when someone later moves the "
     "shelf or swaps a book for a thicker or taller one.",
     _shelf, [{"op": "node.update", "id": "shelf", "translation": [-1, 1.6, 0.3]},
              {"op": "node.update", "id": "book_2", "scale": [2, 1.2, 1]}],
     ["shelf", *BOOKS], [0], SHELF_SETUP, SHELF_ANSWER),
    ("chase", "Scene `{s}` holds an animated `car` (frames 0 to 60), a `drone` (nose is local -Z), a `tower`, a camera "
     "`cam` and a spot light `spot`. At every frame the drone must hover with its origin exactly 2 m above the "
     "car's origin, level, nose turned toward the tower. `cam` and `spot` stay where they are but must always "
     "aim at the car. It must keep working by itself when someone later changes the car's animation.",
     _chase, [{"op": "track.set", "node": "car", "path": "translation",
               "keys": [[0, [3, 0.3, 2]], [40, [-2, 1, -2]], [60, [-5, 0.3, 0]]]}],
     ["car", "drone", "tower"], CHASE_FRAMES, CHASE_SETUP, CHASE_ANSWER),
    ("ramp", "Scene `{s}` holds a tilted `ramp` (a 3 x 0.1 x 1 m board), a 1 m `pole` (origin at its middle) and a "
     "`ball` of radius 0.1 m. Plant the pole on the ramp's top face, square to it, its foot at the ramp's local "
     "x = 0.5, z = 0, and put the ball on the pole's tip, touching it. It must keep holding by itself when "
     "someone later tilts, moves or lengthens (scales along X) the ramp, without stretching the pole or the ball. "
     "The foot stays at the ramp's own local x = 0.5, so it moves outward as the ramp gets longer.",
     _ramp, [{"op": "node.update", "id": "ramp", "translation": [1, 2, -1], "rotation_euler_deg": [25, 40, -10],
              "scale": [1.6, 1, 1]}],
     ["ramp", "pole", "ball"], [0], RAMP_SETUP, RAMP_ANSWER),
    ("shrine", "Scene `{s}` holds two stands, two vases, a hidden guide box `cage` and a `bird`. `stand_right` must be "
     "the mirror image of `stand_left`'s position across the plane x = 0. `vase_left` and `vase_right` stand "
     "centred on their stands, `cage` stands centred on top of `vase_right`, and `bird` stays inside `cage` at "
     "least 2 cm from each side, otherwise as near as possible to where it was placed. All of it must keep "
     "holding by itself when someone later moves or resizes a stand or a vase.",
     _shrine, [{"op": "node.update", "id": "stand_left", "translation": [-2.2, 0.5, 0.7]},
               {"op": "node.update", "id": "stand_right", "scale": [1.2, 1.4, 1]},
               {"op": "node.update", "id": "vase_right", "scale": [1, 1.5, 1]}],
     ["stand_left", "stand_right", "vase_left", "vase_right", "cage", "bird"], [0], SHRINE_SETUP, SHRINE_ANSWER),
]

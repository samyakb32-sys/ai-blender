"""Shape tasks: curved and organic things described by what they must be, not by which op
makes them. Checkers test the exported surface itself (is this point inside, does this ray
hit), so any way of building it counts.
"""

from __future__ import annotations

import json
import math
import struct
from collections import Counter
from pathlib import Path


def _mul(a, b):
    return [[sum(a[i][k] * b[k][j] for k in range(4)) for j in range(4)] for i in range(4)]


def _local(n: dict):
    if "matrix" in n:
        m = n["matrix"]
        return [[m[j * 4 + i] for j in range(4)] for i in range(4)]
    x, y, z, w = n.get("rotation", [0, 0, 0, 1])
    s, t = n.get("scale", [1, 1, 1]), n.get("translation", [0, 0, 0])
    r = [[1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
         [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
         [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)]]
    return [[r[i][j] * s[j] for j in range(3)] + [t[i]] for i in range(3)] + [[0, 0, 0, 1]]


class Mesh:
    """World-space triangles of one node, with equal positions merged."""

    def __init__(self, tris):
        ids: dict = {}
        self.points: list = []
        self.faces = []
        for t in tris:
            f = []
            for p in t:
                k = tuple(round(c, 6) for c in p)
                if k not in ids:
                    ids[k] = len(self.points)
                    self.points.append(p)
                f.append(ids[k])
            if len(set(f)) == 3:
                self.faces.append(f)
        self.lo = [min(p[i] for p in self.points) for i in range(3)]
        self.hi = [max(p[i] for p in self.points) for i in range(3)]
        self.size = [b - a for a, b in zip(self.lo, self.hi)]
        self.mid = [(a + b) / 2 for a, b in zip(self.lo, self.hi)]

    def hits(self, o, d) -> list[float]:
        """Distances along the ray where it crosses the surface."""
        out = []
        for f in self.faces:
            a, b, c = (self.points[i] for i in f)
            e1 = (b[0] - a[0], b[1] - a[1], b[2] - a[2])
            e2 = (c[0] - a[0], c[1] - a[1], c[2] - a[2])
            p = (d[1] * e2[2] - d[2] * e2[1], d[2] * e2[0] - d[0] * e2[2], d[0] * e2[1] - d[1] * e2[0])
            det = e1[0] * p[0] + e1[1] * p[1] + e1[2] * p[2]
            if abs(det) < 1e-18:
                continue
            s = (o[0] - a[0], o[1] - a[1], o[2] - a[2])
            u = (s[0] * p[0] + s[1] * p[1] + s[2] * p[2]) / det
            if u < 0 or u > 1:
                continue
            q = (s[1] * e1[2] - s[2] * e1[1], s[2] * e1[0] - s[0] * e1[2], s[0] * e1[1] - s[1] * e1[0])
            v = (d[0] * q[0] + d[1] * q[1] + d[2] * q[2]) / det
            if v < 0 or u + v > 1:
                continue
            t = (e2[0] * q[0] + e2[1] * q[1] + e2[2] * q[2]) / det
            if t > 1e-9:
                out.append(t)
        return sorted(out)

    def inside(self, p) -> bool:
        if any(not a <= c <= b for a, c, b in zip(self.lo, p, self.hi)):
            return False
        return len(self.hits(p, (0.3571, 0.8123, 0.4617))) % 2 == 1

    def pieces(self) -> int:
        root = list(range(len(self.points)))

        def find(x):
            while root[x] != x:
                root[x] = root[root[x]]
                x = root[x]
            return x
        for a, b, c in self.faces:
            root[find(a)] = find(b)
            root[find(b)] = find(c)
        return len({find(f[0]) for f in self.faces})

    def closed(self) -> bool:
        n = Counter((min(a, b), max(a, b)) for f in self.faces for a, b in zip(f, f[1:] + f[:1]))
        return all(c % 2 == 0 for c in n.values())

    def area_volume(self) -> tuple[float, float]:
        area = vol = 0.0
        for f in self.faces:
            a, b, c = (self.points[i] for i in f)
            u, v = [q - p for p, q in zip(a, b)], [q - p for p, q in zip(a, c)]
            n = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
            area += math.hypot(*n) / 2
            vol += sum(p * q for p, q in zip(a, n)) / 6
        return area, abs(vol)


def meshes(mcp, scene: str) -> dict[str, Mesh]:
    r = mcp.full("apply", {"scene": scene, "outputs": [{"kind": "export", "format": "glb", "path": "_shapes.glb"}]})
    if not r.get("ok") or not r["outputs"][0].get("ok"):
        return {}
    data = (Path(mcp.workdir) / "_shapes.glb").read_bytes()
    n = struct.unpack("<I", data[12:16])[0]
    g, blob = json.loads(data[20:20 + n]), data[28 + n:]

    def read(i):
        a = g["accessors"][i]
        v = g["bufferViews"][a["bufferView"]]
        fmt = {5126: "f", 5125: "I", 5123: "H", 5121: "B"}[a["componentType"]]
        k = {"VEC3": 3, "SCALAR": 1}[a["type"]]
        step = v.get("byteStride", struct.calcsize(fmt) * k)
        at = v.get("byteOffset", 0) + a.get("byteOffset", 0)
        rows = [struct.unpack_from(f"<{k}{fmt}", blob, at + j * step) for j in range(a["count"])]
        return rows if k > 1 else [x[0] for x in rows]

    out = {}

    def walk(i, parent):
        nd = g["nodes"][i]
        m = _mul(parent, _local(nd))
        if "mesh" in nd:
            tris = []
            for prim in g["meshes"][nd["mesh"]]["primitives"]:
                pts = [[sum(m[r][c] * p[c] for c in range(3)) + m[r][3] for r in range(3)]
                       for p in read(prim["attributes"]["POSITION"])]
                ix = read(prim["indices"]) if "indices" in prim else range(len(pts))
                tris += [(pts[ix[j]], pts[ix[j + 1]], pts[ix[j + 2]]) for j in range(0, len(ix), 3)]
            if tris:
                out[nd.get("name", str(i))] = Mesh(tris)
        for c in nd.get("children", []):
            walk(c, m)
    one = [[float(i == j) for j in range(4)] for i in range(4)]
    for i in g["scenes"][g.get("scene", 0)].get("nodes", []):
        walk(i, one)
    return out


def _around(r: float, y: float, n: int = 12):
    return [(r * math.cos(k * math.tau / n + 0.13), y, r * math.sin(k * math.tau / n + 0.13)) for k in range(n)]


def _missing(ms: dict, *names: str) -> list[str]:
    return [f"no mesh node `{n}`" for n in names if n not in ms]


def _want(why: list[str], what: str, got: float, want: float, tol: float) -> None:
    if abs(got - want) > tol:
        why.append(f"{what} is {got:.4f}, want {want} (within {tol})")


def _check_output(mcp, scene: str, code: str) -> list[str]:
    r = mcp.full("apply", {"scene": scene, "outputs": [{"kind": "check"}]})
    return [i["message"] for i in r["outputs"][0]["check"]["issues"] if i["code"] == code and i["severity"] != "info"]


def _mug(ms, mcp, scene) -> list[str]:
    if why := _missing(ms, "mug", "handle"):
        return why
    mug, handle = ms["mug"], ms["handle"]
    _want(why, "mug height", mug.size[1], 0.1, 0.002)
    _want(why, "mug bottom", mug.lo[1], 0, 0.001)
    _want(why, "mug width along Z", mug.size[2], 0.08, 0.002)
    for name, m in (("mug", mug), ("handle", handle)):
        if not m.closed():
            why.append(f"`{name}` is not closed")
    if not all(mug.inside(p) for p in _around(0.038, 0.05)):
        why.append("no wall 2 mm in from the outside at mid height")
    if any(mug.inside(p) for h in (0.02, 0.05, 0.097) for p in [*_around(0.03, h, 6), (0.001, h, 0.001)]):
        why.append("the mug is not hollow and open at the top")
    if not mug.inside((0.003, 0.002, 0.002)):
        why.append("the mug has no floor")
    if any(math.hypot(p[0], p[2]) < 0.0355 and 0.011 < p[1] for p in handle.points):
        why.append("the handle pokes into the inside of the mug")
    mid = handle.mid[1]
    ends = [[p for p in handle.points if math.hypot(p[0], p[2]) < 0.0402 and (p[1] > mid) == up] for up in (True, False)]
    if not all(ends):
        why.append("the handle does not reach the mug at both ends")
    gap = False
    for k in range(20):
        y = handle.lo[1] + handle.size[1] * (k + 0.5) / 20
        if all(not handle.inside((x / 1000, y, 0)) for x in range(41, 61, 3)):
            gap |= bool(handle.hits((0.06, y, 0.0001), (1, 0, 0)))
    if not gap:
        why.append("no 2 cm finger gap between handle and mug")
    return why


def _cable(ms, mcp, scene) -> list[str]:
    if why := _missing(ms, "cable", "leg"):
        return why
    c, leg = ms["cable"], ms["leg"]
    if not c.closed() or c.pieces() != 1:
        why.append("the cable is not one closed piece")
    area, vol = c.area_volume()
    _want(why, "cable thickness", 4 * vol / area, 0.008, 0.001)
    if c.lo[1] < -0.0006:
        why.append(f"the cable dips {-c.lo[1] * 1000:.1f} mm below the floor")
    low = [p[0] for p in c.points if p[1] < 0.0015]
    if not low or max(low) - min(low) < 0.8:
        why.append("the cable does not lie on the floor for at least 0.8 m")
    for name, p in (("socket", (-1, 0.3, -0.45)), ("lamp", (0.8, 0.02, 0.1))):
        if min(math.dist(p, q) for q in c.points) > 0.008:
            why.append(f"the cable does not reach the {name}")
    if any(all(a < v < b for a, v, b in zip(leg.lo, p, leg.hi)) for p in c.points):
        why.append("the cable goes through the leg")
    beside = [p[2] for p in c.points if leg.lo[0] <= p[0] <= leg.hi[0]]
    if not beside or min(beside) < leg.hi[2]:
        why.append("the cable does not pass on the +Z side of the leg")
    return why


def _pillow(ms, mcp, scene) -> list[str]:
    if why := _missing(ms, "pillow", "seat"):
        return why
    p = ms["pillow"]
    for i, want in ((0, 0.44), (1, 0.14), (2, 0.44)):
        _want(why, f"pillow size along {'XYZ'[i]}", p.size[i], want, 0.006)
    _want(why, "pillow underside", p.lo[1], 0.45, 0.002)
    for i in (0, 2):
        _want(why, f"pillow centre {'XYZ'[i]}", p.mid[i], ms["seat"].mid[i], 0.005)
    if not p.closed():
        why.append("the pillow is not closed")

    def thick(x, z):
        h = p.hits((p.mid[0] + x, 0, p.mid[2] + z), (1e-5, 1, 1e-5))
        return h[-1] - h[0] if h else 0
    middle = thick(0.001, 0.001)
    if not thick(0.165, 0.165):
        why.append("seen from above the pillow is not square")
    for x, z in ((0.2, 0.001), (0.001, -0.2), (0.19, 0.19)):
        if thick(x, z) > 0.75 * middle:
            why.append(f"at ({x}, {z}) from its centre the pillow is {thick(x, z):.3f} m thick, not thinner than the middle")
    return why


def _lamp(ms, mcp, scene) -> list[str]:
    if why := _missing(ms, "shade"):
        return why
    s = ms["shade"]
    lo, hi = min(m.lo[1] for m in ms.values()), max(m.hi[1] for m in ms.values())
    _want(why, "lamp's lowest point", lo, 0, 0.002)
    _want(why, "lamp height", hi, 0.5, 0.1)
    if max(s.size[0], s.size[2]) < 0.148:
        why.append("the shade is less than 15 cm across")
    lights = mcp.full("inspect", {"scene": scene}).get("lights", [])
    points = [x for x in lights if "position" in x and x.get("kind", x.get("type")) != "directional"]
    if len(points) != 1:
        return why + [f"{len(points)} lamps with a position, want 1"]
    o = points[0]["position"]
    if not s.closed():
        why.append("the shade is not closed (no wall thickness)")
    if s.inside(o):
        why.append("the light sits inside solid shade")
    up = [(0.001, 1, 0.002)] + [(math.cos(a), 0.7, math.sin(a)) for a in (0.1, 1.7, 3.3, 4.9)]
    if not all(s.hits(o, d) for d in up):
        why.append("light leaks out above the shade")
    down = [(0.001, -1, 0.002)] + [(0.4 * math.cos(a), -1, 0.4 * math.sin(a)) for a in (0.1, 1.7, 3.3, 4.9)]
    stopped = {n for n, m in ms.items() for d in down if m.lo[1] > 0.06 and m.hits(o, d)}
    if stopped:
        why.append(f"the light cannot reach the floor below: {sorted(stopped)} in the way")
    return why + _check_output(mcp, scene, "FLOATING")


def _dog(ms, mcp, scene) -> list[str]:
    if why := _missing(ms, "dog"):
        return why
    d = ms["dog"]
    if not d.closed() or d.pieces() != 1:
        why.append("the body is not one closed skin")
    low = min(m.lo[1] for m in ms.values())
    _want(why, "lowest point", low, 0, 0.005)
    _want(why, "height", max(m.hi[1] for m in ms.values()), 0.5, 0.1)
    if len(ms) < 4:
        why.append("two eyes and a nose should be nodes of their own")
    cell = {tuple(round(c / 0.02) for c in p) for p in d.points}
    near = {(a + i, b + j, c + k) for a, b, c in cell for i in (-1, 0, 1) for j in (-1, 0, 1) for k in (-1, 0, 1)}
    same = sum((round(-p[0] / 0.02), round(p[1] / 0.02), round(p[2] / 0.02)) in near for p in d.points)
    if same < 0.85 * len(d.points):
        why.append("the left and right sides differ")
    body = mcp.full("render", {"scene": scene, "camera": "cam", "size": [256, 256], "preview_edge": 0})
    if not body.get("ok"):
        return why + ["camera `cam` does not render"]
    seen = {o["node"]: o for o in body["artifacts"][0]["objects"]}
    if not seen.get("dog", {}).get("visible_pixels") or seen["dog"]["clipped"]:
        why.append("`cam` does not show the whole dog")
    return why


def _bracket(ms, mcp, scene) -> list[str]:
    if why := _missing(ms, "bracket"):
        return why
    b, r = ms["bracket"], 0.003
    for i, want in enumerate((0.16, 0.1, 0.1)):
        _want(why, f"size {'XYZ'[i]}", b.size[i], want, 0.0005)
        _want(why, f"centre {'XYZ'[i]}", b.mid[i], (0, 0.05, 0)[i], 0.0005)
    if not b.closed():
        why.append("the bracket is not a closed solid")
    if b.pieces() != 1:
        why.append("the bracket is not one piece")
    holes = [(0.05, 0.03), (0.05, -0.03), (0.0, 0.0)]
    for x, z in holes:
        if b.inside((x, 0.006, z)):
            why.append(f"no hole at x={x}, z={z}")
        elif not b.inside((x + 0.0115, 0.006, z)):
            why.append(f"the hole at x={x}, z={z} is too wide")
    if why:
        return why

    # A corner rounded with radius r leaves (sqrt 2 - 1) r of the way in; a chamfer more.
    def rounded(name, corner, inwards):
        k = 1 / math.sqrt(2)
        d = tuple(k * v for v in inwards)
        hits = [t for t in b.hits(tuple(c - 0.004 * v for c, v in zip(corner, d)), d) if t > 0]
        depth = hits[0] - 0.004 if hits else math.inf
        if abs(depth - (math.sqrt(2) - 1) * r) > 0.0004:
            why.append(f"{name} is not rounded with 3 mm")

    e = 0.0001
    rounded("the plate's top front edge", (0.03, 0.012, 0.05), (0, -1, -1))
    rounded("the upright's top edge", (-0.068, 0.1, 0.01), (-1, -1, 0))
    for x, z in holes:
        rounded(f"the upper rim of the hole at x={x}", (x + 0.01, 0.012, z + e), (1, -1, 0))
        rounded(f"the lower rim of the hole at x={x}", (x + 0.01, 0, z + e), (1, 1, 0))
    # The inside corner is filled: seen from the air, the surface comes early.
    k = 1 / math.sqrt(2)
    hits = [t for t in b.hits((-0.058, 0.022, 0.02), (-k, -k, 0)) if t > 0]
    gap = 0.01 * math.sqrt(2) - hits[0] if hits else -1
    if abs(gap - (math.sqrt(2) - 1) * r) > 0.0004:
        why.append("the inside corner between plate and upright is not filled with a 3 mm round")
    return why


def check(look, scene: str, mcp) -> list[str]:
    return look(meshes(mcp, scene), mcp, scene)


def _box(i, size, at):
    return [{"op": "mesh.box", "id": f"{i}_box", "size": size},
            {"op": "node.create", "id": i, "mesh": f"{i}_box", "translation": at}]


def _node(i, mesh, at=(0, 0, 0), **kw):
    return {"op": "node.create", "id": i, "mesh": mesh, "translation": list(at), **kw}


MUG = [
    {"op": "mesh.lathe", "id": "cup", "profile": [[0, 0], [0.04, 0], [0.04, 0], [0.04, 0.1], [0.04, 0.1]], "wall": 0.004},
    {"op": "mesh.tube", "id": "ear", "radius": 0.005, "ends": "flat",
     "path": [[0.038, 0.08, 0], [0.07, 0.075, 0], [0.075, 0.045, 0], [0.038, 0.025, 0]]},
    _node("mug", "cup"), _node("handle", "ear"),
]
CABLE_SETUP = [*_box("socket", [0.1, 0.1, 0.04], [-1, 0.3, -0.47]), *_box("leg", [0.06, 0.7, 0.06], [0, 0.35, 0.1]),
               *_box("lamp_base", [0.2, 0.04, 0.2], [0.9, 0.02, 0.1])]
CABLE = [
    {"op": "mesh.tube", "id": "wire", "radius": 0.004, "path": [
        [-1, 0.3, -0.45], [-1, 0.27, -0.40], [-1, 0.06, -0.38], [-0.94, 0.004, -0.33], [-0.94, 0.004, -0.33],
        [-0.5, 0.004, 0.1], [0, 0.004, 0.25], [0.6, 0.004, 0.12], [0.75, 0.004, 0.1], [0.75, 0.004, 0.1], [0.8, 0.02, 0.1]]},
    _node("cable", "wire"),
]
PILLOW_SETUP = [*_box("seat", [0.5, 0.05, 0.5], [0.4, 0.425, -0.3])]
PILLOW = [
    {"op": "mesh.cushion", "id": "soft", "size": [0.44, 0.14, 0.44]},
    _node("pillow", "soft", (0.4, 0.52, -0.3)),
]
LAMP = [
    {"op": "mesh.lathe", "id": "foot_m", "profile": [[0, 0], [0.09, 0], [0.09, 0], [0.08, 0.02], [0, 0.03]]},
    {"op": "mesh.tube", "id": "arm_m", "radius": 0.007, "path": [[0, 0.02, 0], [0, 0.35, 0], [0.1, 0.5, 0], [0.2, 0.48, 0]]},
    {"op": "mesh.lathe", "id": "shade_m", "wall": 0.003, "profile": [[0.09, 0], [0.07, 0.06], [0, 0.1]]},
    _node("foot", "foot_m"), _node("arm", "arm_m"), _node("shade", "shade_m", (0.2, 0.385, 0)),
    {"op": "light.point", "id": "bulb", "position": [0.2, 0.41, 0], "lumens": 400},
]
DOG = [
    {"op": "mesh.sculpt", "id": "dog_m", "mirror": "x", "blend": 0.04, "detail": 80, "parts": [
        {"at": [0, 0.25, -0.12], "to": [0, 0.27, 0.12], "radius": 0.08},
        {"at": [0, 0.3, 0.14], "to": [0, 0.4, 0.2], "radius": 0.05},
        {"at": [0, 0.42, 0.21], "radius": 0.075}, {"at": [0, 0.4, 0.28], "to": [0, 0.39, 0.32], "radius": 0.03},
        {"at": [0.05, 0.22, 0.13], "to": [0.05, 0.022, 0.14], "radius": 0.025},
        {"at": [0.05, 0.22, -0.14], "to": [0.05, 0.022, -0.15], "radius": 0.025},
        {"at": [0.065, 0.46, 0.2], "to": [0.09, 0.39, 0.21], "radius": 0.02, "blend": 0.01},
        {"at": [0, 0.29, -0.18], "to": [0, 0.42, -0.27], "radius": 0.022, "to_radius": 0.01}]},
    {"op": "mesh.sphere", "id": "bead", "radius": 0.011},
    _node("dog", "dog_m"), _node("eye_l", "bead", (-0.03, 0.44, 0.275)), _node("eye_r", "bead", (0.03, 0.44, 0.275)),
    _node("nose", "bead", (0, 0.4, 0.348)),
    {"op": "camera.look_at", "id": "cam", "eye": [0.9, 0.6, 1.3], "target": [0, 0.24, 0]},
]

BRACKET = [
    {"op": "mesh.box", "id": "base_m", "size": [0.16, 0.012, 0.1]}, {"op": "mesh.box", "id": "up_m", "size": [0.012, 0.1, 0.1]},
    {"op": "mesh.cylinder", "id": "drill", "radius": 0.01, "height": 0.1, "segments": 64},
    {"op": "mesh.boolean", "id": "body", "operation": "union", "base": {"mesh": "base_m", "translation": [0, 0.006, 0]},
     "tools": [{"mesh": "up_m", "translation": [-0.074, 0.05, 0]}]},
    {"op": "mesh.boolean", "id": "drilled", "operation": "difference", "base": {"mesh": "body"},
     "tools": [{"mesh": "drill", "translation": p} for p in ([0.05, 0, 0.03], [0.05, 0, -0.03], [0, 0, 0])]},
    {"op": "mesh.bevel", "id": "soft", "source": "drilled", "edges": "all", "width": 0.003, "segments": 6},
    _node("bracket", "soft"),
]

# id, prompt, checker, setup, reference
SPECS = [
    ("mug", "In scene `{s}`, build a round mug standing on the floor (y = 0), centred on the Y axis. Node `mug` is the "
     "cup: 10 cm tall, 8 cm across outside, straight sides, walls 4 mm thick (floor 4 to 10 mm), hollow and open at the top. Node "
     "`handle` is a round bar about 1 cm thick on the +X side, smoothly curved, joined to the cup at its upper and "
     "lower end, with a gap of at least 2 cm between bar and cup for fingers. It must not show inside the cup. "
     "Both must be closed solids.", _mug, [], MUG),
    ("cable", "Scene `{s}` holds a wall `socket`, a table `leg` and a `lamp_base` on the floor (y = 0). Add node `cable`: "
     "one round cable 8 mm thick from the middle of the socket's front face, [-1, 0.3, -0.45], to the lamp base's "
     "left side at [0.8, 0.02, 0.1]. It hangs down, then lies on the floor (touching it, not sinking into it) for "
     "most of the way, passes the leg on its +Z side, and has no sharp kinks.", _cable, CABLE_SETUP, CABLE),
    ("pillow", "Scene `{s}` holds a stool's `seat`. Lay a soft square pillow on it, node `pillow`: 44 cm x 44 cm and "
     "14 cm thick in the middle (outer size along X, Y and Z), centred on the seat and touching it. It should "
     "look stuffed: thickest in the middle, thinner towards its edges, no hard edges.", _pillow, PILLOW_SETUP, PILLOW),
    ("lamp", "In scene `{s}`, build a desk lamp standing on the floor (y = 0), 40 to 60 cm tall in all: a round foot, a "
     "curved arm, and node `shade`, a hollow round shade with thin walls, open at the bottom only and at least "
     "15 cm across there. All parts touch. Put one lamp light in the shade so that it really lights the floor "
     "below and no light leaks out above the shade.", _lamp, [], LAMP),
    ("dog", "In scene `{s}`, model a friendly dog, standing on the floor (y = 0), facing +Z, 40 to 60 cm tall, left and right alike. "
     "Node `dog` is its body in one smooth closed skin: trunk, neck, head with muzzle and ears, four legs, tail. "
     "Two eyes and a nose are nodes of their own. Give it fitting colours, and add a camera `cam` that shows all of it "
     "from the front and a little from the side. Make it look as good as you reasonably can; someone will look at "
     "a picture of it.", _dog, [], DOG),
    ("bracket", "In scene `{s}`, model a machined angle bracket as node `bracket`, one closed solid: a base plate 16 cm (X) x 10 cm (Z), "
     "12 mm thick, lying on the ground centred on the origin, and an upright plate at its left end (-X), 12 mm thick, as wide as the "
     "base and 10 cm high from the ground. Three vertical holes of 20 mm diameter go through the base at x, z = [0.05, 0.03], [0.05, -0.03] and [0, 0]. "
     "All edges are rounded with a 3 mm radius: the outside ones, both rims of every hole, and the inside corner between the plates, which is filled.",
     _bracket, [], BRACKET),
]

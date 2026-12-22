"""Look tasks: glass and soft light, described by what the picture must show. Checkers read
the exported materials, the lights and the pixels of a render, never which op was used.
"""

from __future__ import annotations

import json
import math
import struct
import zlib
from pathlib import Path

from .shapes import _box, _missing, _node, _want, meshes


def pixels(path: Path) -> tuple[int, int, list[list[tuple[int, int, int]]]]:
    """Decode an 8-bit RGB or RGBA PNG."""
    data = path.read_bytes()
    w, h, depth, kind = struct.unpack(">IIBB", data[16:26])
    n = {2: 3, 6: 4}[kind]
    assert depth == 8
    i, packed = 8, b""
    while i < len(data):
        size = struct.unpack(">I", data[i:i + 4])[0]
        if data[i + 4:i + 8] == b"IDAT":
            packed += data[i + 8:i + 8 + size]
        i += 12 + size
    raw, last, rows = zlib.decompress(packed), bytearray(w * n), []
    for y in range(h):
        at = y * (w * n + 1)
        f, row = raw[at], bytearray(raw[at + 1:at + 1 + w * n])
        for x in range(w * n):
            a, b, c = (row[x - n] if x >= n else 0), last[x], (last[x - n] if x >= n else 0)
            if f == 4:
                p = a + b - c
                d = [abs(p - a), abs(p - b), abs(p - c)]
                add = (a, b, c)[d.index(min(d))]
            else:
                add = (0, a, b, (a + b) // 2)[f]
            row[x] = (row[x] + add) & 255
        rows.append([tuple(row[x:x + 3]) for x in range(0, w * n, n)])
        last = row
    return w, h, rows


def light(p) -> float:
    return 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]


def picture(mcp, scene: str, size=(240, 180), **look):
    r = mcp.full("apply", {"scene": scene, "outputs": [
        {"kind": "render", "camera": "cam", "size": list(size), "path": "_look", "quality": "high", **look}]})
    if not r.get("ok") or not r["outputs"][0].get("ok"):
        return None, {}
    a = r["outputs"][0]["artifacts"][0]
    path = Path(a["path"])
    seen = {o["node"]: o for o in a["objects"]}
    return pixels(path if path.is_absolute() else Path(mcp.workdir) / path)[2], seen


def materials(mcp, scene: str) -> dict[str, dict]:
    """glTF material of each mesh node (after `meshes`, which writes the file)."""
    data = (Path(mcp.workdir) / "_shapes.glb").read_bytes()
    g = json.loads(data[20:20 + struct.unpack("<I", data[12:16])[0]])
    out = {}
    for nd in g["nodes"]:
        if "mesh" in nd:
            m = g["meshes"][nd["mesh"]]["primitives"][0].get("material")
            out[nd.get("name", "")] = g["materials"][m] if m is not None else {}
    return out


def _clear(mat: dict) -> float:
    return mat.get("extensions", {}).get("KHR_materials_transmission", {}).get("transmissionFactor", 0)


def _soft(x: dict) -> float:
    """How wide a lamp is, in metres."""
    return max(x.get("size") or [2 * x.get("radius", 0.03)])


def _lights(mcp, scene):
    return mcp.full("inspect", {"scene": scene}).get("lights", [])


def _drink(ms, mcp, scene) -> list[str]:
    if why := _missing(ms, "glass", "drink"):
        return why
    g, d, mats = ms["glass"], ms["drink"], materials(mcp, scene)
    _want(why, "glass height", g.size[1], 0.12, 0.021)
    _want(why, "lowest point of the glass", g.lo[1], 0, 0.001)
    for n in ("glass", "drink"):
        if _clear(mats[n]) < 0.5:
            why.append(f"`{n}` is not see-through")
        if not ms[n].closed():
            why.append(f"`{n}` is not a closed solid")
    x, z = g.mid[0] + 1e-4, g.mid[2] + 1e-4
    # Its underside may be recessed, so the floor is anywhere in the lowest 2 cm.
    floor = any(0 < h < 0.03 for h in g.hits((x, g.lo[1] - 0.01, z), (0, 1, 0)))
    if g.inside((x, g.hi[1] - 0.01, z)) or not floor:
        why.append("the glass is not hollow with a floor and an open top")
    fill = (d.hi[1] - g.lo[1]) / g.size[1]
    if not 0.3 < fill < 0.95:
        why.append(f"the drink reaches {fill:.0%} of the glass's height")
    some = list(d.points)[:: len(d.points) // 60 + 1]  # Fine meshes would take minutes.
    deep = [p for p in some if g.inside(p) and min(math.dist(p, q) for q in g.points) > 0.003]
    if deep or d.lo[1] - g.lo[1] > 0.02 or math.dist((d.mid[0], d.mid[2]), (g.mid[0], g.mid[2])) > 0.003:
        why.append("the drink does not sit in the glass")
    r = math.hypot(d.size[0], 0) / 2
    y = d.lo[1] + d.size[1] * 0.6
    wall = [t for t in g.hits((x, y, z), (1, 0, 0)) if t > 0]
    across = d.hits((x, y, z), (1, 0, 0))
    if not wall or not across or not -0.003 < wall[0] - across[-1] < 0.003:
        why.append(f"the drink (radius {r:.4f} m) does not fill the glass to its wall")
    ls = _lights(mcp, scene)
    if not any(x.get("position", [0])[0] < -0.3 and _soft(x) >= 0.4 for x in ls):
        why.append("no large soft light on the left (-X)")
    rows, seen = picture(mcp, scene)
    if rows is None:
        return why + ["camera `cam` does not render"]
    # What is behind glass counts as hidden, so the drink has no visible pixels.
    if not seen["glass"]["visible_pixels"] or any(seen[n]["clipped"] for n in ("glass", "drink")):
        why.append("`cam` does not show the whole glass and drink")
    elif seen["glass"]["projected_bounds"][3] - seen["glass"]["projected_bounds"][1] < 45:
        why.append("the glass is small in the picture")
    return why


def _product(ms, mcp, scene) -> list[str]:
    why = []
    ls = [x for x in _lights(mcp, scene) if x.get("position") and _soft(x) >= 0.25]
    if not any(x["position"][0] < -0.2 for x in ls) or not any(x["position"][0] > 0.2 for x in ls):
        why.append("no soft light on each side of the ball")
    rows, seen = picture(mcp, scene)
    if rows is None:
        return why + ["camera `cam` does not render"]
    b = seen.get("ball", {})
    if not b.get("visible_pixels") or b["clipped"]:
        return why + ["`cam` does not show the whole ball"]
    x0, y0, x1, y1 = b["projected_bounds"]
    if y1 - y0 < 45:
        return why + ["the ball is small in the picture"]
    cx, cy, r = (x0 + x1) / 2, (y0 + y1) / 2, (x1 - x0) / 2
    on = [(x - cx, light(rows[y][x])) for y in range(180) for x in range(240)
          if math.hypot(x - cx, y - cy) < r * 0.92]
    for side, name in ((-1, "left"), (1, "right")):
        half = [v for dx, v in on if dx * side > r * 0.1]
        if sum(v > 200 for v in half) < 0.01 * len(half):
            why.append(f"no bright light shows in the {name} half of the ball")
    if sum(v < 90 for _, v in on) < 0.2 * len(on):
        why.append("the metal has no dark parts for the lights to stand out from")
    top = [light(p) for row in rows[:20] for p in row]
    if sorted(top)[len(top) // 2] > 110:
        why.append("the background is not dark")
    return why


def _room(ms, mcp, scene) -> list[str]:
    if why := _missing(ms, "pane", "desk"):
        return why
    p, mats = ms["pane"], materials(mcp, scene)
    if _clear(mats["pane"]) < 0.5:
        why.append("the pane is not see-through")
    _want(why, "pane width (Z)", p.size[2], 1.4, 0.05)
    _want(why, "pane height", p.size[1], 1.2, 0.05)
    for i, at in ((1, 1.5), (2, 0)):
        _want(why, f"pane centre {'XYZ'[i]}", p.mid[i], at, 0.03)
    if not -2.16 < p.mid[0] < -1.94:
        why.append("the pane is not in the wall's opening")
    for x in _lights(mcp, scene):
        if x["kind"] != "directional" and x["position"][0] > -1.99:
            why.append(f"light `{x['id']}` is inside the room")
    if not any(x.get("position") and _soft(x) >= 0.6 for x in _lights(mcp, scene)):
        why.append("no large soft light comes in")
    rows, seen = picture(mcp, scene, preset="none")
    if rows is None:
        return why + ["camera `cam` does not render"]
    x0, y0, x1, y1 = (round(v) for v in seen["pane"]["projected_bounds"])
    win = sorted(light(rows[y][x]) for y in range(max(y0, 0) + 4, min(y1, 180) - 4)
                 for x in range(max(x0, 0) + 4, min(x1, 240) - 4))
    if not win or win[len(win) // 2] < 170:
        why.append("the window does not look bright")
    # Floor in front of the desk, on the window's side.
    floor = sorted(light(p) for row in rows[150:176] for p in row[60:180])
    if floor[len(floor) // 2] < 45:
        why.append("the floor stays dark")
    everything = sorted(light(p) for row in rows for p in row)
    if everything[len(everything) // 2] > 225:
        why.append("the picture is washed out")
    return why


def check(look, scene: str, mcp) -> list[str]:
    return look(meshes(mcp, scene), mcp, scene)


def _mat(i, color, rough, **kw):
    return {"op": "material.create", "id": i, "base_color": [*color, 1], "roughness": rough, **kw}


DRINK_SETUP = [
    _mat("oak", (0.45, 0.28, 0.15), 0.5), _mat("plaster", (0.7, 0.68, 0.64), 0.95),
    {"op": "mesh.box", "id": "table_m", "size": [1.6, 0.04, 0.9]}, {"op": "mesh.box", "id": "wall_m", "size": [4, 2.4, 0.05]},
    _node("table", "table_m", (0, -0.02, 0), material="oak"), _node("wall", "wall_m", (0, 0.4, -0.9), material="plaster"),
]
DRINK = [
    _mat("clear", (1, 1, 1), 0, transmission=1), _mat("juice", (1, 0.55, 0.12), 0, transmission=1, ior=1.34),
    {"op": "mesh.lathe", "id": "glass_m", "wall": 0.003, "profile": [[0, 0], [0.034, 0], [0.034, 0], [0.036, 0.12], [0.036, 0.12]]},
    {"op": "mesh.cylinder", "id": "drink_m", "radius": 0.0308, "height": 0.08, "segments": 64},
    _node("glass", "glass_m", material="clear"), _node("drink", "drink_m", (0, 0.0432, 0), material="juice"),
    {"op": "light.area", "id": "window", "position": [-1.2, 0.8, 0.5], "target": [0, 0.05, 0], "size": [0.8, 1], "lumens": 1500},
    {"op": "camera.look_at", "id": "cam", "eye": [0.05, 0.2, 0.55], "target": [0, 0.055, 0], "vertical_fov_deg": 25},
]
PRODUCT_SETUP = [
    _mat("chrome", (0.95, 0.95, 0.95), 0.03, metallic=1), _mat("slate", (0.03, 0.03, 0.035), 0.6),
    {"op": "mesh.sphere", "id": "ball_m", "radius": 0.1, "segments": 96}, {"op": "mesh.cylinder", "id": "plinth_m", "radius": 0.16, "height": 0.06, "segments": 96},
    _node("plinth", "plinth_m", (0, 0.03, 0), material="slate"), _node("ball", "ball_m", (0, 0.16, 0), material="chrome"),
]
PRODUCT = [
    {"op": "light.area", "id": "big", "position": [-0.9, 0.6, 0.6], "target": [0, 0.15, 0], "size": [0.6, 0.8], "lumens": 1200},
    {"op": "light.area", "id": "strip", "position": [0.8, 0.4, 0.4], "target": [0, 0.15, 0], "size": [0.1, 0.9], "lumens": 500},
    {"op": "camera.look_at", "id": "cam", "eye": [0, 0.3, 1], "target": [0, 0.12, 0], "vertical_fov_deg": 22},
    {"op": "mesh.box", "id": "back_m", "size": [6, 4, 0.05]}, _node("back", "back_m", (0, 1, -1.2), material="slate"),
]
ROOM_SETUP = [
    _mat("wall_paint", (0.75, 0.73, 0.7), 0.9), _mat("boards", (0.4, 0.26, 0.16), 0.5), _mat("walnut", (0.25, 0.14, 0.08), 0.45),
    {"op": "mesh.box", "id": "floor_m", "size": [4.2, 0.1, 4.2]}, {"op": "mesh.box", "id": "side_m", "size": [0.1, 2.6, 4.2]},
    {"op": "mesh.box", "id": "back_m", "size": [4.2, 2.6, 0.1]}, {"op": "mesh.box", "id": "hole_m", "size": [0.3, 1.2, 1.4]},
    {"op": "mesh.boolean", "id": "left_m", "operation": "difference", "base": {"mesh": "side_m"},
     "tools": [{"mesh": "hole_m", "translation": [0, 0.2, 0]}]},
    {"op": "mesh.box", "id": "desk_m", "size": [0.7, 0.7, 1.2]},
    _node("floor", "floor_m", (0, -0.05, 0), material="boards"), _node("ceiling", "floor_m", (0, 2.65, 0), material="wall_paint"),
    _node("left", "left_m", (-2.05, 1.3, 0), material="wall_paint"), _node("right", "side_m", (2.05, 1.3, 0), material="wall_paint"),
    _node("back", "back_m", (0, 1.3, -2.05), material="wall_paint"), _node("front", "back_m", (0, 1.3, 2.05), material="wall_paint"),
    _node("desk", "desk_m", (0.4, 0.35, -0.6), material="walnut"),
    {"op": "camera.look_at", "id": "cam", "eye": [1.7, 1.5, 1.8], "target": [-0.7, 0.9, -0.6], "vertical_fov_deg": 60},
]
ROOM = [
    _mat("clear", (1, 1, 1), 0, transmission=1), _mat("sky", (0, 0, 0), 1, emissive=[2.5, 2.7, 3]),
    {"op": "mesh.box", "id": "pane_m", "size": [0.01, 1.2, 1.4]}, {"op": "mesh.box", "id": "sky_m", "size": [0.02, 3, 4]},
    _node("pane", "pane_m", (-2.05, 1.5, 0), material="clear"), _node("sky_card", "sky_m", (-2.6, 1.5, 0), material="sky"),
    {"op": "light.area", "id": "daylight", "position": [-2.2, 1.5, 0], "direction": [1, -0.2, 0], "size": [1.4, 1.2], "lumens": 9000},
]

# id, prompt, checker, setup, reference
SPECS = [
    ("drink", "Scene `{s}` holds a `table` (its top is at y = 0) and a `wall` behind it. Set a drinking glass on the table at "
     "the origin: node `glass`, 10 to 14 cm tall, thin clear glass, hollow and open at the top. Node `drink` is orange juice "
     "in it, see-through, filling it about two thirds, right up to the glass's wall. Light it softly, as from a large window on the left "
     "(-X). Add a camera `cam` that shows glass and drink whole and close. Both are closed solids. Make it look as real as you "
     "reasonably can; someone will look at a high-quality picture of it.", _drink, DRINK_SETUP, DRINK),
    ("product", "Scene `{s}` holds a chrome `ball` (radius 10 cm) on a dark `plinth`. Light and frame it like a studio product "
     "photo: two soft studio lights, a large one on the left (-X) and a tall narrow one on the right, whose clean bright "
     "shapes show in the metal; a dark background; soft shadows. Add a camera `cam` in front (+Z) that shows the whole ball "
     "large. Do not change ball or plinth. Someone will look at a high-quality picture of it.", _product, PRODUCT_SETUP, PRODUCT),
    ("room", "Scene `{s}` is a closed room, 4 m x 4 m and 2.6 m high, with a `desk` and a camera `cam`. The wall `left` "
     "(at x = -2.05, 10 cm thick) has a window opening 1.4 m wide (Z) and 1.2 m high, centred at [-2.05, 1.5, 0]. Fit a clear pane of "
     "glass into it, node `pane`, and let soft daylight fall in through it, so that the room is lit by the window alone and "
     "the window itself looks bright from inside. No light may be inside the room. Leave the camera and the room as they are. "
     "It will be rendered from `cam` in high quality with no studio environment (`\"preset\": \"none\"`).", _room, ROOM_SETUP, ROOM),
]

"""The scenes of the speed comparison, as requests to engine3d. Blender gets the GLB files made of them."""

import random


def room():
    """A furnished kitchen with two lamps: little geometry, light that bounces."""

    def model(name, kind, at, **more):
        return {"op": "model.create", "id": name, "kind": kind, "at": at, **more}

    def lamp(name, at, lumens, radius, color):
        return {
            "op": "light.point",
            "id": name,
            "position": at,
            "lumens": lumens,
            "radius": radius,
            "color": color,
        }

    return [
        {
            "op": "model.create",
            "id": "room",
            "kind": "room",
            "size": [4.6, 2.7, 4.2],
            "ceiling": True,
            "front_wall": True,
        },
        model("kit", "kitchen", [-0.4, 0, -1.76]),
        model("fridge", "fridge", [1.25, 0, -1.74]),
        model("rug", "rug", [0, 0, 0.45]),
        model("table", "table", [0, 0, 0.4], size=[1.5, 0.75, 0.85]),
        model("lap", "laptop", [-0.25, 0, 0.4], facing_deg=25, on="table"),
        model("cup", "cup", [0.22, 0, 0.5], on="table"),
        model("vase", "vase", [0.45, 0, 0.25], on="table"),
        model("clock", "clock", [1.9, 1.9, -2.07]),
        lamp("l1", [0, 2.3, 0.6], 2500, 0.12, [1, 0.85, 0.65]),
        lamp("l2", [1.6, 1.7, 1.2], 900, 0.08, [1, 0.8, 0.6]),
        {
            "op": "camera.look_at",
            "id": "cam",
            "eye": [1.35, 1.55, 1.95],
            "target": [-0.15, 0.85, -0.4],
            "vertical_fov_deg": 55,
        },
    ]


def many():
    """2000 balls and boxes in the sun: 2.2 million triangles, each mesh stored once."""
    r = random.Random(3)
    ops = [
        {"op": "mesh.plane", "id": "g", "size": [60, 60]},
        {
            "op": "material.create",
            "id": "gm",
            "base_color": [0.3, 0.32, 0.28, 1],
            "roughness": 0.9,
        },
        {"op": "node.create", "id": "ground", "mesh": "g", "material": "gm"},
        {"op": "mesh.sphere", "id": "ball", "radius": 0.35},
        {"op": "mesh.box", "id": "box", "size": [0.6, 0.6, 0.6]},
    ]
    for k in range(8):
        color = [r.random() * 0.8, r.random() * 0.8, r.random() * 0.8, 1]
        ops.append(
            {
                "op": "material.create",
                "id": f"m{k}",
                "base_color": color,
                "roughness": 0.2 + 0.08 * k,
            }
        )
    for i in range(2000):
        at = [round(r.uniform(-25, 25), 3), 0.35, round(r.uniform(-25, 25), 3)]
        ops.append(
            {
                "op": "node.create",
                "id": f"n{i}",
                "mesh": ["ball", "box"][i % 2],
                "material": f"m{i % 8}",
                "translation": at,
            }
        )
    ops.append({"op": "light.sun", "id": "sun", "azimuth_deg": 40, "elevation_deg": 40})
    ops.append(
        {
            "op": "camera.look_at",
            "id": "cam",
            "eye": [0, 9, 30],
            "target": [0, 0, 0],
            "vertical_fov_deg": 45,
        }
    )
    return ops


def tower():
    """A tower of 39 blocks that a ball on rails goes through, 60 frames."""
    ops = [
        {"op": "mesh.box", "id": "a", "size": [0.24, 0.15, 0.75]},
        {"op": "mesh.box", "id": "b", "size": [0.75, 0.15, 0.24]},
        {"op": "mesh.sphere", "id": "s", "radius": 0.3},
        {"op": "mesh.box", "id": "f", "size": [20, 1, 20]},
        {"op": "node.create", "id": "floor", "mesh": "f", "translation": [0, -0.5, 0]},
    ]
    names = []
    for row in range(13):
        for k in range(3):
            y, x = 0.075 + row * 0.15, (k - 1) * 0.25
            at = [0, y, x] if row % 2 else [x, y, 0]
            names.append(f"b{row}_{k}")
            ops.append(
                {
                    "op": "node.create",
                    "id": names[-1],
                    "mesh": "b" if row % 2 else "a",
                    "translation": at,
                }
            )
    keys = [[0, [-3, 1.2, 0]], [30, [3, 1.2, 0]]]
    ops += [
        {"op": "node.create", "id": "ball", "mesh": "s", "translation": [-3, 1.2, 0]},
        {
            "op": "track.set",
            "node": "ball",
            "path": "translation",
            "keys": keys,
            "interpolation": "linear",
        },
        {
            "op": "physics.simulate",
            "nodes": [{"node": n, "friction": 0.5} for n in names],
            "obstacles": ["ball", "floor"],
            "to": 60,
        },
    ]
    return ops


def cloth():
    """A tablecloth of 60 x 60 squares falls over a round table, 60 frames."""
    return [
        {
            "op": "mesh.cylinder",
            "id": "t",
            "radius": 0.6,
            "height": 0.05,
            "segments": 64,
        },
        {"op": "node.create", "id": "table", "mesh": "t", "translation": [0, 0.725, 0]},
        {"op": "mesh.plane", "id": "c", "size": [1.8, 1.8], "divisions": 60},
        {"op": "node.create", "id": "cloth", "mesh": "c", "translation": [0, 0.85, 0]},
        {
            "op": "mesh.drape",
            "id": "fallen",
            "node": "cloth",
            "over": ["table"],
            "to": 60,
        },
    ]

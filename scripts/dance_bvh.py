#!/usr/bin/env python3
"""Writes examples/assets/dance.bvh: eight seconds of dancing in the form that motion capture
comes in (centimetres, T-pose, Euler angles). Made up here, so it is free to use.

    python3 scripts/dance_bvh.py examples/assets/dance.bvh
"""

import math
import sys

import numpy as np

FPS, BEAT, BEATS = 30, 0.5, 16
THIGH, SHIN, ANKLE, HIP = 41.0, 42.0, 9.0, 9.5
V = lambda *v: np.array(v, float)


def turn(axis, a):
    c, s = math.cos(a), math.sin(a)
    x, y, z = axis
    k = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]], float)
    return np.eye(3) + s * k + (1 - c) * k @ k


RX, RY, RZ = (lambda a, k=k: turn(np.eye(3)[k], a) for k in range(3))


def smooth(x):
    x = min(max(x, 0.0), 1.0)
    return x * x * (3 - 2 * x)


# Steps: foot (0 left, 1 right), the beat it lifts and lands, where to, and which way it looks.
W = 11.0
STEPS = []
for k in range(4):  # step to the side and touch
    s, a, b = (1, 0, 1) if k % 2 == 0 else (-1, 1, 0)
    x = 14.0 * s
    STEPS += [(a, 2 * k, 2 * k + 0.7, (x + s * W, 0), 0), (b, 2 * k + 1, 2 * k + 1.7, (x + s * W - s * 14, 0), 0)]
for k in range(4):  # once round on the spot
    yaw = -(k + 1) * math.pi / 2
    f = 1 if k % 2 == 0 else 0
    for j, foot in enumerate((f, 1 - f)):
        side = W if foot == 0 else -W
        at = (side * math.cos(yaw), -side * math.sin(yaw))
        STEPS.append((foot, 8 + k + j * 0.5, 8.45 + k + j * 0.5, at, yaw))
for k in range(4):  # on the spot, knees up
    foot = k % 2
    side = W if foot == 0 else -W
    STEPS.append((foot, 12 + k, 12.9 + k, (side, 0), -2 * math.pi))


def foot(which, beat):
    at, yaw, up, pitch = V(W if which == 0 else -W, 0), 0.0, 0.0, 0.0
    for f, a, b, to, y in STEPS:
        if f != which or beat <= a:
            continue
        t = smooth((beat - a) / (b - a))
        high = 26.0 if a >= 12 else 7.0
        go = min(max((beat - a) / (b - a), 0), 1)
        up, pitch = high * math.sin(math.pi * go), 0.5 * math.sin(math.pi * go)
        at, yaw = at + (V(*to) - at) * t, yaw + (y - yaw) * t
    return V(at[0], ANKLE + up, at[1]), yaw, pitch


def body(beat):
    """Hips: between the feet, a little over the one that stands, soft in time."""
    p, y, n = np.zeros(2), 0.0, 0.0
    for d in np.linspace(-1, 1, 21):
        feet = [foot(k, min(max(beat + d, 0), BEATS)) for k in (0, 1)]
        w = math.exp(-4 * d * d)
        low = [math.exp(-(f[0][1] - ANKLE) / 6) + 0.25 for f in feet]
        for f, l in zip(feet, low):
            p += w * l / sum(low) * V(f[0][0], f[0][2])
        y += w * (feet[0][1] + feet[1][1]) / 2
        n += w
    return p / n, y / n


def arms(beat):
    """Where the upper and lower arms point, left one, in the frame of the chest."""
    swing = math.sin(math.pi * beat)
    out = []
    for s in (1, -1):
        q = swing * s
        low = (V(0.35, -0.8, 0.35 * q), V(-0.25, 0.15 + 0.25 * q, 0.9))
        wide = (V(0.95, -0.1 + 0.15 * swing * s, 0.1), V(0.7, 0.65, 0.2))
        high = (V(0.42 + 0.3 * swing * s, 0.85, 0.12), V(0.1 + 0.55 * swing * s, 0.95, 0.1))
        a, b = smooth((beat - 7.2) / 1.2) - smooth((beat - 11.6) / 1.0), smooth((beat - 11.6) / 1.0)
        b -= smooth((beat - 15.2) / 0.8)
        u, l = (low[k] * (1 - a - b) + wide[k] * a + high[k] * b for k in (0, 1))
        out.append((u / np.linalg.norm(u), l / np.linalg.norm(l)))
    return out


def arc(a, b):
    c = np.cross(a, b)
    n = np.linalg.norm(c)
    return np.eye(3) if n < 1e-9 else turn(c / n, math.atan2(n, a @ b))


JOINTS = [  # name, parent, offset
    ("Hips", None, (0, 92, 0)),
    ("Spine", "Hips", (0, 10, 0)),
    ("Chest", "Spine", (0, 18, 0)),
    ("Neck", "Chest", (0, 24, 0)),
    ("Head", "Neck", (0, 10, 2)),
    ("LeftCollar", "Chest", (3, 20, 0)),
    ("LeftShoulder", "LeftCollar", (14, 0, 0)),
    ("LeftElbow", "LeftShoulder", (28, 0, 0)),
    ("LeftWrist", "LeftElbow", (25, 0, 0)),
    ("RightCollar", "Chest", (-3, 20, 0)),
    ("RightShoulder", "RightCollar", (-14, 0, 0)),
    ("RightElbow", "RightShoulder", (-28, 0, 0)),
    ("RightWrist", "RightElbow", (-25, 0, 0)),
    ("LeftHip", "Hips", (HIP, 0, 0)),
    ("LeftKnee", "LeftHip", (0, -THIGH, 0)),
    ("LeftAnkle", "LeftKnee", (0, -SHIN, 0)),
    ("LeftToe", "LeftAnkle", (0, -6, 13)),
    ("RightHip", "Hips", (-HIP, 0, 0)),
    ("RightKnee", "RightHip", (0, -THIGH, 0)),
    ("RightAnkle", "RightKnee", (0, -SHIN, 0)),
    ("RightToe", "RightAnkle", (0, -6, 13)),
]
ENDS = {"Head": (0, 18, 0), "LeftWrist": (17, 0, 0), "RightWrist": (-17, 0, 0), "LeftToe": (0, 0, 7), "RightToe": (0, 0, 7)}
UP = {n: p for n, p, _ in JOINTS}


def pose(beat):
    at, yaw = body(beat)
    swing, bounce = math.sin(math.pi * beat), math.cos(2 * math.pi * beat)
    hips_at = V(at[0], 87.0 - 2.2 * bounce, at[1])
    hips = RY(yaw + 0.12 * swing) @ RZ(0.09 * swing) @ RX(0.03)
    chest = RY(yaw - 0.16 * swing) @ RZ(-0.07 * swing) @ RX(0.04 + 0.03 * bounce)
    r = {"Hips": hips, "Spine": RY(yaw) @ RX(0.03), "Chest": chest}
    r["Neck"] = RY(yaw - 0.05 * swing) @ RX(0.05)
    r["Head"] = RY(yaw) @ RZ(0.10 * swing) @ RX(0.02 + 0.07 * bounce)
    for side, s, (u, l) in zip(("Left", "Right"), (1, -1), arms(beat)):
        flip = V(s, 1, 1)
        r[side + "Collar"] = chest @ RZ(0.12 * s * max(u[1], 0))
        r[side + "Shoulder"] = chest @ arc(V(s, 0, 0), u * flip)
        r[side + "Elbow"] = r[side + "Wrist"] = chest @ arc(V(s, 0, 0), l * flip)
    for k, (side, s) in enumerate((("Left", 1), ("Right", -1))):
        ankle, way, pitch = foot(k, beat)
        top = hips_at + hips @ V(HIP * s, 0, 0)
        to = ankle - top
        far = min(np.linalg.norm(to), (THIGH + SHIN) * 0.9995)
        to = to / np.linalg.norm(to)
        ahead = RY(way) @ V(0.12 * s, 0, 1)
        out = ahead - to * (to @ ahead)
        out /= np.linalg.norm(out)
        c = (THIGH**2 + far**2 - SHIN**2) / (2 * THIGH * far)
        upper = to * c + out * math.sqrt(max(0, 1 - c * c))
        lower = to * far - upper * THIGH
        lower /= np.linalg.norm(lower)
        hinge = np.cross(out, to)
        hinge /= np.linalg.norm(hinge)
        for name, d in (("Hip", upper), ("Knee", lower)):
            r[side + name] = np.column_stack([hinge, -d, np.cross(hinge, -d)])
        r[side + "Ankle"] = RY(way + 0.12 * s) @ RX(pitch)
        r[side + "Toe"] = RY(way + 0.12 * s) @ RX(pitch * 0.3)
    return hips_at, r


def angles(m):
    """Z, X, Y of m = Z @ X @ Y, degrees."""
    x = math.asin(min(max(m[2, 1], -1), 1))
    return [math.degrees(v) for v in (math.atan2(-m[0, 1], m[1, 1]), x, math.atan2(-m[2, 0], m[2, 2]))]


def main():
    lines = ["HIERARCHY"]

    def write(name, deep):
        tab = "\t" * deep
        offset = next(o for n, _, o in JOINTS if n == name)
        lines.append(f"{tab}{'JOINT' if deep else 'ROOT'} {name}")
        lines.append(tab + "{")
        lines.append(tab + "\tOFFSET %.2f %.2f %.2f" % tuple(offset if deep else (0, 0, 0)))
        moves = "" if deep else "Xposition Yposition Zposition "
        lines.append(f"{tab}\tCHANNELS {3 if deep else 6} {moves}Zrotation Xrotation Yrotation")
        for n, p, _ in JOINTS:
            if p == name:
                write(n, deep + 1)
        if name in ENDS:
            lines.extend([tab + "\tEnd Site", tab + "\t{", tab + "\t\tOFFSET %.2f %.2f %.2f" % ENDS[name], tab + "\t}"])
        lines.append(tab + "}")

    write("Hips", 0)
    order = [l.split()[1] for l in lines if l.split()[0] in ("ROOT", "JOINT")]
    count = int(BEATS * BEAT * FPS) + 1
    lines += ["MOTION", f"Frames: {count}", f"Frame Time: {1 / FPS:.7f}"]
    for f in range(count):
        at, r = pose(f / FPS / BEAT)
        row = list(at)
        for n in order:
            row += angles(r[n] if UP[n] is None else r[UP[n]].T @ r[n])
        lines.append(" ".join(f"{v:.2f}" for v in row))
    with open(sys.argv[1], "w") as out:
        out.write("\n".join(lines) + "\n")


main()

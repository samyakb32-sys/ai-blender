#!/usr/bin/env python3
"""Packs crates/people/data/people.bin from MakeHuman's CC0 data.

    python3 scripts/people_data.py .../mpfb2 crates/people/data/people.bin

The folder is `anny/data/mpfb2` of the PyPI package anny 0.6.2 (the data of MPFB 2, released
as CC0; see crates/people/data/README.md). Needs numpy and pillow. The body between the collar bones and
the thighs is left out: it is always under clothes.

The file is a deflate stream: a u32 length, that much JSON, then little-endian arrays in the
order the JSON names them.
"""
import gzip, json, struct, sys, zlib
import numpy as np
from PIL import Image

src, out = sys.argv[1] + "/", sys.argv[2]
V, F, G, T, FT, group = [], [], [], [], [], None
for line in open(src + "3dobjs/base.obj"):
    t = line.split()
    if not t:
        continue
    if t[0] == "v":
        V.append([float(x) for x in t[1:4]])
    elif t[0] == "vt":
        T.append([float(x) for x in t[1:3]])
    elif t[0] == "g":
        group = t[1]
    elif t[0] == "f":
        F.append([int(x.split("/")[0]) - 1 for x in t[1:]])
        FT.append([int(x.split("/")[1]) - 1 for x in t[1:]])
        G.append(group)
V, T = np.array(V), np.array(T)


def target(path):
    d = np.zeros_like(V)
    for line in gzip.open(src + "targets/" + path, "rt"):
        t = line.split()
        if t and t[0][0] != "#":
            d[int(t[0])] = [float(x) for x in t[1:4]]
    return d


BONES = [("hips", "pelvis"), ("spine", "spine_01"), ("chest", "spine_02"), ("upper_chest", "spine_03"),
         ("neck", "neck_01"), ("head", "head")]
for s in "lr":
    BONES += [(f"shoulder_{s}", f"clavicle_{s}"), (f"arm_{s}", f"upperarm_{s}"), (f"elbow_{s}", f"lowerarm_{s}"),
              (f"hand_{s}", f"hand_{s}")]
    BONES += [(f"{f}_{k}_{s}", f"{f}_0{k}_{s}") for f in ("thumb", "index", "middle", "ring", "pinky") for k in (1, 2, 3)]
    BONES += [(f"hip_{s}", f"thigh_{s}"), (f"knee_{s}", f"calf_{s}"), (f"foot_{s}", f"foot_{s}"), (f"toe_{s}", f"ball_{s}")]
theirs = [b for _, b in BONES]
rig = json.load(open(src + "rigs/standard/rig.game_engine.json"))
assert rig["license"] == "CC0" if "license" in rig else True
rig = rig.get("bones", rig)
weights = json.load(open(src + "rigs/standard/weights.game_engine.json"))
assert weights["license"].startswith("CC0"), weights["license"]
W = np.zeros((len(V), len(BONES)))
for bone, pairs in weights["weights"].items():
    for v, w in pairs:
        W[v, theirs.index(bone)] += w

# Faces by what they are; the hidden part of the body stays out.
GROUPS = {"body": "body", "helper-tights": "suit", "helper-skirt": "skirt", "helper-hair": "hair", "helper-tongue": "tongue",
          "helper-upper-teeth": "upper_teeth",
          "helper-lower-teeth": "lower_teeth", "helper-l-eye": "eye_l", "helper-r-eye": "eye_r",
          "helper-l-eyelashes-1": "lashes", "helper-l-eyelashes-2": "lashes", "helper-r-eyelashes-1": "lashes",
          "helper-r-eyelashes-2": "lashes"}
at = lambda cube: V[sorted({v for f, g in zip(F, G) if g == cube for v in f})].mean(0)
neck, thigh, knee = at("joint-neck"), at("joint-l-upper-leg"), at("joint-l-knee")
shoulder, elbow = at("joint-l-shoulder"), at("joint-l-elbow")
low = thigh[1] + 0.12 * (knee[1] - thigh[1])


def hidden(f):
    c = V[f].mean(0)
    c[0] = abs(c[0])
    along = (c - shoulder) @ (elbow - shoulder) / ((elbow - shoulder) @ (elbow - shoulder))
    on_arm = W[f][:, [theirs.index("upperarm_l"), theirs.index("upperarm_r"), theirs.index("lowerarm_l"), theirs.index("lowerarm_r"),
                      theirs.index("hand_l"), theirs.index("hand_r")]].sum(1).mean() > 0.6
    if along > 0.1 and on_arm or c[0] > elbow[0]:
        return False
    return low < c[1] < neck[1] - 1.5


faces, names, seen = [], [], {}
for name in dict.fromkeys(GROUPS.values()):
    start = len(faces)
    for f, t, g in zip(F, FT, G):
        if GROUPS.get(g) != name or name == "body" and hidden(f):
            continue
        faces.append((f, t))
        for v in f:
            seen.setdefault(v, len(seen))
    names.append([name, start, len(faces)])
keep = list(seen)
cubes = [rig[b]["head"]["cube_name"] for b in theirs]
tails = ["joint-head-2", "joint-l-eye", "joint-r-eye"]
points = [sorted({v for f, g in zip(F, G) if g == c for v in f}) for c in cubes + tails]
pick = lambda a: np.vstack([a[keep]] + [a[p].mean(0, keepdims=True) for p in points])

UNIT = 0.001  # of a decimetre: a tenth of a millimetre
shapes, arrays = [], []
quant = lambda a: np.rint(pick(a) / UNIT).astype(np.int32)
for sex in ("female", "male"):
    for age in ("baby", "child", "young", "old"):
        mid = target(f"macrodetails/universal-{sex}-{age}-averagemuscle-averageweight.target.gz")
        shapes.append(f"{sex}-{age}")
        arrays.append(mid)
        for k, m, w in (("fat", "averagemuscle", "maxweight"), ("thin", "averagemuscle", "minweight"),
                        ("strong", "maxmuscle", "averageweight"), ("weak", "minmuscle", "averageweight")):
            shapes.append(f"{sex}-{age}-{k}")
            arrays.append(target(f"macrodetails/universal-{sex}-{age}-{m}-{w}.target.gz") - mid)
        for r in ("african", "asian", "caucasian"):
            shapes.append(f"{sex}-{age}-{r}")
            arrays.append(target(f"macrodetails/{r}-{sex}-{age}.target.gz"))
UNITS = {"blink_l": ["eye-left-closure"], "blink_r": ["eye-right-closure"], "wide": ["eye-left-opened-up", "eye-right-opened-up"],
         "brows_up": ["eyebrows-left-up", "eyebrows-right-up"], "brows_down": ["eyebrows-left-down", "eyebrows-right-down"],
         "brows_worry": ["eyebrows-left-inner-up", "eyebrows-right-inner-up"], "smile": ["mouth-corner-puller"],
         "frown": ["mouth-depression"], "open": ["mouth-open"], "oo": ["mouth-pursing"], "press": ["mouth-compression"],
         "sneer": ["nose-left-elevation", "nose-right-elevation"]}
for name, parts in UNITS.items():
    shapes.append("face-" + name)
    races = ("african", "asian", "caucasian")
    arrays.append(sum(target(f"expression/units/{r}/{p}.target.gz") for r in races for p in parts) / 3)

# Painted masks: how much each point is lip, nail and so on.
MASKS = ["lips", "fingernails", "ears", "eyelids", "inside-mouth", "face"]
spot = {}
for (f, t), g in zip(faces, (n for n, a, b in names for _ in range(a, b))):
    if g == "body":
        spot.update(zip(f, t))
masks = np.zeros((len(MASKS), len(keep)), np.uint8)
for k, m in enumerate(MASKS):
    im = np.asarray(Image.open(src + f"textures/mpfb_{m}.jpg").convert("L"))
    h, w = im.shape
    for v, t in spot.items():
        x, y = T[t]
        masks[k, seen[v]] = im[min(h - 1, int((1 - y) * h)), min(w - 1, int(x * w))]
    print(m, im.shape, "points over half", int((masks[k] > 127).sum()))

near = np.argsort(-W[keep], axis=1, kind="stable")[:, :4]
top = np.take_along_axis(W[keep], near, 1)
bare = top.sum(1) < 1e-6
top = np.rint(top / np.maximum(top.sum(1, keepdims=True), 1e-9) * 255).astype(np.uint8)
print("vertices", len(keep), "without weights", int(bare.sum()), "faces", len(faces), "shapes", len(shapes))
parents = [theirs.index(rig[b]["parent"]) if rig[b]["parent"] in theirs else -1 for b in theirs]
uv = np.rint(np.array([T[t] for _, t in faces]) * 65535).clip(0, 65535).astype(np.uint16)
head = {"vertices": len(keep), "faces": len(faces), "groups": names, "bones": [b for b, _ in BONES], "parents": parents,
        "points": [b for b, _ in BONES] + ["crown", "eye_l", "eye_r"], "shapes": shapes, "masks": MASKS, "unit_m": UNIT / 10}


def planes(a):
    """Differences from the one before, low bytes then high bytes, one axis after the other."""
    d = np.diff(a.T, axis=1, prepend=0).astype(np.int32)
    assert abs(d).max() < 32768, abs(d).max()
    raw = d.astype("<i2").tobytes()
    return raw[0::2] + raw[1::2]


blob = json.dumps(head, separators=(",", ":")).encode()
blob = struct.pack("<I", len(blob)) + blob
blob += np.array([[seen[v] for v in f] for f, _ in faces], "<u2").tobytes() + uv.astype("<u2").tobytes()
blob += near.astype(np.uint8).tobytes() + top.tobytes() + masks.tobytes()
blob += planes(quant(V)) + b"".join(planes(quant(a)) for a in arrays)
packed = zlib.compress(blob, 9)
open(out, "wb").write(packed)
print(len(blob), "->", len(packed), "bytes")

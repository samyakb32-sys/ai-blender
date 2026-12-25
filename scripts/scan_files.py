# Writes examples/assets/shell.ply and gears.3mf: a shell as a scanner would store it (binary PLY
# with colours), and gears as a printing program would (3MF in inches, parts made of parts).
import math, struct, sys, zipfile

out = sys.argv[1]
N, M = 150, 40
P = []
C = []
F = []
for i in range(N + 1):
    t = i / N
    a = t * 3.1 * 2 * math.pi
    r = 0.012 * math.exp(a * 0.155)
    R = r * 0.62
    for j in range(M):
        b = 2 * math.pi * j / M
        w = R * (1 + 0.05 * math.cos(a * 14) * (0.6 + 0.4 * math.cos(b)))
        d = r + w * math.cos(b)
        y = w * math.sin(b) * 0.9
        P.append((d * math.cos(a), d * math.sin(a), y + 0.0))
        s = 0.5 + 0.5 * math.sin(a * 7 + 1.6 * math.sin(b * 3))
        s = s * s * (3 - 2 * s)
        k = 0.5 + 0.5 * math.cos(b)
        dark = (150, 72, 38)
        light = (246, 226, 196)
        C.append(tuple(int(l + (q - l) * s * k) for l, q in zip(light, dark)))
for i in range(N):
    for j in range(M):
        a, b = i * M + j, i * M + (j + 1) % M
        F.append((a, b, b + M, a + M))
for ring, flip in ((0, False), (N, True)):
    c = [ring * M + j for j in range(M)]
    mid = len(P)
    P.append(tuple(sum(P[k][x] for k in c) / M for x in range(3)))
    C.append((120, 60, 40) if flip else C[c[0]])
    for j in range(M):
        a, b = c[j], c[(j + 1) % M]
        F.append((a, b, mid) if flip else (b, a, mid))
# Millimetres, Z up, as from a turntable.
low = min(p[1] for p in P)
b = bytearray(
    f"ply\nformat binary_little_endian 1.0\ncomment a shell on a turntable, millimetres, Z up\nelement vertex {len(P)}\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face {len(F)}\nproperty list uchar int vertex_indices\nend_header\n".encode()
)
for p, c in zip(P, C):
    b += struct.pack("<3f3B", p[0] * 1000, -p[2] * 1000, (p[1] - low) * 1000, *c)
for f in F:
    f = f[::-1]
    b += struct.pack(f"<B{len(f)}i", len(f), *f)
open(out + "/shell.ply", "wb").write(b)


def prism(ring, h):
    n = len(ring)
    v = [(x, y, 0) for x, y in ring] + [(x, y, h) for x, y in ring] + [(0, 0, 0), (0, 0, h)]
    t = []
    for i in range(n):
        j = (i + 1) % n
        t += [(i, j, n + j), (i, n + j, n + i), (j, i, 2 * n), (n + i, n + j, 2 * n + 1)]
    return v, t


teeth = 14
ring = []
for i in range(teeth):
    for a, r in ((0, 0.82), (0.28, 0.82), (0.38, 1), (0.62, 1), (0.72, 0.82)):
        q = 2 * math.pi * (i + a) / teeth
        ring.append((r * math.cos(q), r * math.sin(q)))


def mesh(v, t, c):
    return (
        "<mesh><vertices>"
        + "".join(f'<vertex x="{x:.5f}" y="{y:.5f}" z="{z:.5f}"/>' for x, y, z in v)
        + "</vertices><triangles>"
        + "".join(f'<triangle v1="{a}" v2="{b}" v3="{d}" pid="1" p1="{c}"/>' for a, b, d in t)
        + "</triangles></mesh>"
    )


hexa = [(0.2 * math.cos(k * math.pi / 3), 0.2 * math.sin(k * math.pi / 3)) for k in range(6)]
g = mesh(*prism(ring, 0.35), 0)
a = mesh(*prism(hexa, 1.0), 1)
model = f"""<?xml version="1.0" encoding="UTF-8"?>
<model unit="inch" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources>
<basematerials id="1"><base name="orange" displaycolor="#F77F00"/><base name="steel" displaycolor="#8D99AE"/></basematerials>
<object id="2" type="model">{g}</object><object id="3" type="model">{a}</object>
<object id="4" type="model"><components><component objectid="2"/><component objectid="3" transform="1 0 0 0 1 0 0 0 1 0 0 0.35"/></components></object>
</resources><build><item objectid="4"/><item objectid="4" transform="0.6 0 0 0 0.6 0 0 0 0.6 1.75 0.35 0"/></build></model>"""
with zipfile.ZipFile(out + "/gears.3mf", "w", zipfile.ZIP_DEFLATED) as z:
    for n, s in (
        (
            "[Content_Types].xml",
            '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>',
        ),
        (
            "_rels/.rels",
            '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>',
        ),
        ("3D/3dmodel.model", model),
    ):
        i = zipfile.ZipInfo(n, (2026, 1, 1, 0, 0, 0))
        i.compress_type = zipfile.ZIP_DEFLATED
        z.writestr(i, s)

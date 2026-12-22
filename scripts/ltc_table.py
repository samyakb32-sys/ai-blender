"""Make crates/render-wgpu/src/ltc.bin, the table behind the highlights of area lights.

The renderer shades a rectangle of light in closed form with linearly transformed cosines
(Heitz, Dupuy, Hill and Neubelt, 2016): a matrix turns the GGX lobe of a rough surface into a
clamped cosine, whose integral over a polygon is known. This fits that matrix for every
roughness and viewing angle to the GGX used in shader.wgsl. Needs numpy; takes under a minute.

Layout: SIZE x SIZE cells, roughness fastest (0 to 1), then sqrt(1 - cos view) (0 to 1).
Six little-endian f32 per cell: entries (0,0), (0,2), (2,0), (2,2) of the inverse matrix, whose
(1,1) is 1 and the rest 0; the lobe's total; and its total weighted by (1 - v.h)^5.
"""

import pathlib

import numpy as np

SIZE = 32
SIDE = 32
OUT = pathlib.Path(__file__).parent.parent / "crates/render-wgpu/src/ltc.bin"
u = (np.arange(SIDE) + 0.5) / SIDE
U1, U2 = (a.ravel() for a in np.meshgrid(u, u))


def lobe(v, l, a):
    """GGX without Fresnel times cos l, and the density of facet sampling."""
    h = v + l
    h /= np.linalg.norm(h, axis=-1, keepdims=True)
    a2, nl, nv, nh = a * a, l[:, 2], v[2], h[:, 2]
    d = a2 / (np.pi * (nh * nh * (a2 - 1) + 1) ** 2)
    vh = np.maximum(h @ v, 1e-9)
    up = nl > 0
    nl = np.where(up, nl, 1.0)
    vis = 0.5 / (nl * np.sqrt(nv * nv * (1 - a2) + a2) + nv * np.sqrt(nl * nl * (1 - a2) + a2))
    return np.where(up, d * vis * nl, 0.0), d * nh / (4 * vh), vh


def facets(v, a):
    cos = np.sqrt((1 - U1) / (1 + (a * a - 1) * U1))
    sin, phi = np.sqrt(np.maximum(1 - cos * cos, 0)), 2 * np.pi * U2
    h = np.stack([sin * np.cos(phi), sin * np.sin(phi), cos], -1)
    return 2 * (h @ v)[:, None] * h - v


def matrix(p, frame):
    return frame @ np.array([[p[0], 0, p[2]], [0, p[1], 0], [0, 0, 1]])


R, PHI = np.sqrt(U1), 2 * np.pi * U2
COS = np.stack([R * np.cos(PHI), R * np.sin(PHI), np.sqrt(1 - U1)], -1)


def error(p, frame, v, a, total, spec):
    if min(p[0], p[1]) < 1e-5:
        return 1e9
    m = matrix(p, frame)
    inv, det = np.linalg.inv(m), abs(np.linalg.det(m))

    def cosine(l):
        w = l @ inv.T
        n = np.linalg.norm(w, axis=-1)
        return np.maximum(w[:, 2], 0) / (np.pi * det * n**4)

    own = COS @ m.T
    own /= np.linalg.norm(own, axis=-1, keepdims=True)
    e = 0.0
    for l in (own, spec):
        (f, pdf, _), g = lobe(v, l, a), cosine(l)
        both = pdf + g
        ok = both > 1e-12
        e += np.sum(np.abs(f - total * g)[ok] ** 3 / both[ok])
    return e / len(U1)


def simplex(f, start, step):
    """Nelder-Mead."""
    x = [np.array(start, float)] + [np.array(start, float) + step * np.eye(3)[i] for i in range(3)]
    y = [f(p) for p in x]
    for _ in range(120):
        order = np.argsort(y)
        x, y = [x[i] for i in order], [y[i] for i in order]
        if abs(y[3] - y[0]) < 1e-5 * (abs(y[0]) + abs(y[3])) + 1e-12:
            break
        mid = (x[0] + x[1] + x[2]) / 3
        r = 2 * mid - x[3]
        fr = f(r)
        if fr < y[0]:
            e = 3 * mid - 2 * x[3]
            fe = f(e)
            x[3], y[3] = (e, fe) if fe < fr else (r, fr)
        elif fr < y[2]:
            x[3], y[3] = r, fr
        else:
            c = mid + 0.5 * ((r if fr < y[3] else x[3]) - mid)
            fc = f(c)
            if fc < min(fr, y[3]):
                x[3], y[3] = c, fc
            else:
                for i in (1, 2, 3):
                    x[i] = x[0] + 0.5 * (x[i] - x[0])
                    y[i] = f(x[i])
    return x[int(np.argmin(y))]


def main():
    out = np.zeros((SIZE, SIZE, 6), "<f4")
    start_rough = None
    for i in reversed(range(SIZE)):
        rough = max(i / (SIZE - 1), 0.02)
        a = rough * rough
        guess = start_rough if start_rough is not None else np.array([1.0, 1.0, 0.0])
        for j in range(SIZE):
            cos = max(1 - (j / (SIZE - 1)) ** 2, 1e-3)
            v = np.array([np.sqrt(1 - cos * cos), 0, cos])
            spec = facets(v, a)
            f, pdf, vh = lobe(v, spec, a)
            w = f / np.maximum(pdf, 1e-12)
            total, fres = w.mean(), (w * (1 - np.minimum(vh, 1)) ** 5).mean()
            mean = (w[:, None] * spec).mean(0)
            mean[1] = 0
            z = mean / np.linalg.norm(mean)
            if j == 0:
                z = np.array([0.0, 0, 1])
            frame = np.stack([[z[2], 0, -z[0]], [0, 1, 0], z], -1)
            p = simplex(lambda p: error(p, frame, v, a, total, spec), guess, 0.05 * max(guess[0], 1e-3))
            if j == 0:
                p = np.array([(p[0] + p[1]) / 2] * 2 + [0.0])
                start_rough = p
            guess = p
            inv = np.linalg.inv(matrix(p, frame))
            inv /= inv[1, 1]
            out[j, i] = [inv[0, 0], inv[0, 2], inv[2, 0], inv[2, 2], total, fres]
    OUT.write_bytes(out.tobytes())
    print(f"{OUT}: {OUT.stat().st_size} bytes")


if __name__ == "__main__":
    main()

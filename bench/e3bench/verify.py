"""Independent GLB verifier (numpy only; shares no code with the engine).

Loads a .glb, walks the node hierarchy (TRS or matrix), transforms every mesh
primitive into world space and reports bounds, volume and watertightness. Used to
check every engine's output the same way before any timing is compared.
"""

from __future__ import annotations

import json
import struct
from dataclasses import dataclass, field

import numpy as np

COMPONENT = {5120: np.int8, 5121: np.uint8, 5122: np.int16, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
WIDTH = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}


@dataclass
class WorldMesh:
    node: str
    positions: np.ndarray  # (n, 3) world space, float64
    triangles: np.ndarray  # (m, 3) indices into positions

    def bounds(self):
        return self.positions.min(axis=0), self.positions.max(axis=0)


@dataclass
class GlbReport:
    meshes: list = field(default_factory=list)

    def bounds(self):
        mins = [m.bounds()[0] for m in self.meshes]
        maxs = [m.bounds()[1] for m in self.meshes]
        return np.min(mins, axis=0), np.max(maxs, axis=0)


def read_glb(path: str) -> tuple[dict, bytes]:
    data = open(path, "rb").read()
    magic, version, length = struct.unpack_from("<III", data, 0)
    if magic != 0x46546C67 or version != 2 or length != len(data):
        raise ValueError("not a valid GLB 2.0 file")
    jlen, jtype = struct.unpack_from("<II", data, 12)
    if jtype != 0x4E4F534A:
        raise ValueError("first chunk is not JSON")
    doc = json.loads(data[20 : 20 + jlen])
    bin_chunk = b""
    off = 20 + jlen
    if off < len(data):
        blen, btype = struct.unpack_from("<II", data, off)
        if btype != 0x004E4942:
            raise ValueError("second chunk is not BIN")
        bin_chunk = data[off + 8 : off + 8 + blen]
    return doc, bin_chunk


def accessor(doc: dict, bin_chunk: bytes, index: int) -> np.ndarray:
    acc = doc["accessors"][index]
    view = doc["bufferViews"][acc["bufferView"]]
    dtype = np.dtype(COMPONENT[acc["componentType"]])
    width = WIDTH[acc["type"]]
    start = view.get("byteOffset", 0) + acc.get("byteOffset", 0)
    stride = view.get("byteStride", 0) or dtype.itemsize * width
    count = acc["count"]
    if stride == dtype.itemsize * width:
        arr = np.frombuffer(bin_chunk, dtype=dtype, count=count * width, offset=start)
        return arr.reshape(count, width) if width > 1 else arr
    rows = [np.frombuffer(bin_chunk, dtype=dtype, count=width, offset=start + i * stride) for i in range(count)]
    return np.array(rows)


def quat_matrix(q):
    x, y, z, w = q
    return np.array(
        [
            [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
            [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
            [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
        ]
    )


def local_matrix(node: dict) -> np.ndarray:
    if "matrix" in node:
        return np.array(node["matrix"], dtype=np.float64).reshape(4, 4).T  # column-major
    m = np.eye(4)
    s = np.array(node.get("scale", [1, 1, 1]), dtype=np.float64)
    r = quat_matrix(np.array(node.get("rotation", [0, 0, 0, 1]), dtype=np.float64))
    m[:3, :3] = r * s
    m[:3, 3] = node.get("translation", [0, 0, 0])
    return m


def load(path: str) -> GlbReport:
    doc, bin_chunk = read_glb(path)
    report = GlbReport()
    scene = doc.get("scenes", [{}])[doc.get("scene", 0)]
    stack = [(n, np.eye(4)) for n in scene.get("nodes", [])]
    while stack:
        ni, parent = stack.pop()
        node = doc["nodes"][ni]
        world = parent @ local_matrix(node)
        if "mesh" in node:
            for prim in doc["meshes"][node["mesh"]]["primitives"]:
                if prim.get("mode", 4) != 4:
                    continue
                pos = accessor(doc, bin_chunk, prim["attributes"]["POSITION"]).astype(np.float64)
                if "indices" in prim:
                    idx = accessor(doc, bin_chunk, prim["indices"]).astype(np.int64).reshape(-1, 3)
                else:
                    idx = np.arange(len(pos)).reshape(-1, 3)
                wp = (np.c_[pos, np.ones(len(pos))] @ world.T)[:, :3]
                report.meshes.append(WorldMesh(node.get("name", str(ni)), wp, idx))
        for c in node.get("children", []):
            stack.append((c, world))
    return report


def volume(mesh: WorldMesh) -> float:
    p = mesh.positions[mesh.triangles]
    return float(np.einsum("ij,ij->i", p[:, 0], np.cross(p[:, 1], p[:, 2])).sum() / 6.0)


def watertight(mesh: WorldMesh, weld: float = 1e-6) -> bool:
    """Every undirected edge (after welding coincident vertices) is used by exactly two triangles."""
    key = np.round(mesh.positions / weld).astype(np.int64)
    _, remap = np.unique(key, axis=0, return_inverse=True)
    tri = remap.reshape(-1)[mesh.triangles]
    edges = np.sort(np.concatenate([tri[:, [0, 1]], tri[:, [1, 2]], tri[:, [2, 0]]]), axis=1)
    _, counts = np.unique(edges, axis=0, return_counts=True)
    return bool(len(counts) and np.all(counts == 2))


def close(a, b, tol):
    return bool(np.all(np.abs(np.asarray(a, dtype=np.float64) - np.asarray(b, dtype=np.float64)) <= tol))


def genus(mesh: WorldMesh, weld: float = 1e-6) -> int | None:
    """Total genus of a closed mesh after welding: sum over parts of (2 - chi) / 2."""
    key = np.round(mesh.positions / weld).astype(np.int64)
    _, remap = np.unique(key, axis=0, return_inverse=True)
    tri = remap.reshape(-1)[mesh.triangles]
    tri = tri[(tri[:, 0] != tri[:, 1]) & (tri[:, 1] != tri[:, 2]) & (tri[:, 0] != tri[:, 2])]
    edges = np.unique(np.sort(np.concatenate([tri[:, [0, 1]], tri[:, [1, 2]], tri[:, [2, 0]]]), axis=1), axis=0)
    verts = np.unique(tri)
    # Connected parts by union-find over edges.
    parent = {int(v): int(v) for v in verts}

    def find(x):
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    for a, b in edges:
        ra, rb = find(int(a)), find(int(b))
        if ra != rb:
            parent[ra] = rb
    parts = len({find(int(v)) for v in verts})
    chi = len(verts) - len(edges) + len(tri)
    if (2 * parts - chi) % 2:
        return None
    return (2 * parts - chi) // 2


def surface_points(mesh: WorldMesh) -> np.ndarray:
    """Vertices plus triangle centroids, as samples of the surface."""
    p = mesh.positions[mesh.triangles]
    return np.concatenate([mesh.positions, p.mean(axis=1)])


def read_png(path: str) -> np.ndarray:
    """Decode a non-interlaced 8- or 16-bit PNG to an (h, w, channels) integer array."""
    import zlib

    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    pos, idat, ihdr = 8, b"", None
    while pos < len(data):
        n = struct.unpack(">I", data[pos:pos + 4])[0]
        kind, body = data[pos + 4:pos + 8], data[pos + 8:pos + 8 + n]
        if kind == b"IHDR":
            ihdr = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        pos += 12 + n
    w, h, depth, ctype, _, _, interlace = ihdr
    if interlace or depth not in (8, 16):
        raise ValueError("unsupported PNG layout")
    ch = {0: 1, 2: 3, 4: 2, 6: 4}[ctype]
    bpp = ch * depth // 8
    stride = w * bpp
    raw = np.frombuffer(zlib.decompress(idat), dtype=np.uint8).reshape(h, stride + 1)
    out = np.zeros((h, stride), dtype=np.int32)
    prev = np.zeros(stride, dtype=np.int32)
    for y in range(h):
        f, line = raw[y, 0], raw[y, 1:].astype(np.int32)
        if f == 0:
            cur = line
        elif f == 1:  # Sub: running sum per byte lane
            cur = np.cumsum(line.reshape(w, bpp), axis=0).reshape(-1) & 0xFF
        elif f == 2:
            cur = (line + prev) & 0xFF
        else:
            cur = np.zeros(stride, dtype=np.int32)
            for x in range(stride):
                a = cur[x - bpp] if x >= bpp else 0
                b = prev[x]
                if f == 3:
                    cur[x] = (line[x] + (a + b) // 2) & 0xFF
                else:
                    c = prev[x - bpp] if x >= bpp else 0
                    p = a + b - c
                    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                    pred = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                    cur[x] = (line[x] + pred) & 0xFF
        out[y] = cur
        prev = cur
    if depth == 16:
        out = (out[:, 0::2] << 8) | out[:, 1::2]
    return out.reshape(h, w, ch)

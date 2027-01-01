# engine3d for Python

The engine3d runtime as a Python extension module (PyO3, abi3 for CPython 3.10+). It is the
same Rust runtime the `engine3d` CLI and MCP server run, so a request gives the same
response and scene hash in every front end.

## Build

```bash
pip install maturin
maturin build --release -m crates/python/Cargo.toml -o target/wheels
pip install target/wheels/engine3d-*.whl
# or, inside a virtualenv:
maturin develop --release -m crates/python/Cargo.toml
```

The default build includes the Manifold boolean kernel (cmake and a C++17 compiler).
For a pure-Rust build: `maturin build -m crates/python/Cargo.toml --no-default-features --features boolmesh`.

## Use

```python
import engine3d

eng = engine3d.Engine(out="out", assets="assets", gpu=True)
s = eng.scene("demo")
s.apply([
    {"op": "mesh.box", "id": "body", "size": [2, 1, 0.7]},
    {"op": "node.create", "id": "case", "mesh": "body"},
    {"op": "camera.look_at", "id": "cam", "eye": [3, 2, 4], "target": [0, 0, 0]},
])
print(s.inspect(["case"])["nodes"][0]["world_bounds"])
for rec in s.render(camera="cam", size=[256, 256]):
    png = eng.artifact(rec["id"])
    print(rec["pass"], len(png), rec["objects"])
glb = s.export_glb()                   # or s.export("blend"), s.export("fbx"), s.export("usdz")
```

- `Engine.apply(request)` takes the protocol request (dict or JSON text; `version` and
  `scene` default to 1 and `"default"`) and returns the response dict. Failed requests come
  back with `ok: false`. They do not raise.
- `Scene.apply(ops, outputs, **extra)` raises `engine3d.EngineError` on failure, with
  `.code`, `.error` (code, message, JSON pointer `path`, `hint`, `candidates`) and `.response`.
- `Scene.inspect`, `render`, `export`, `export_glb`, `undo`, `redo`; `Engine.artifact(id)`,
  `artifact_mime`, `scenes`, `close`, `log(scene)`; `Engine.replay(log)` rebuilds a session
  in a fresh scratch engine and returns `(computed_hash, recorded_hash)`.
- `engine3d.request_schema()` and `response_schema()` return the JSON Schemas.

The GIL is released while the engine works. Each scene has its own lock, so threads can
drive separate scenes in parallel; calls on one scene run one at a time.

The request protocol is in [`schemas/request.v1.json`](../../schemas/request.v1.json) and the
top-level [README](../../README.md).

## Tests

```bash
pip install pytest
pytest crates/python/tests
```

`test_stage6_same_hash.py` also needs the CLI (`cargo build --release -p engine3d-cli`, or
set `ENGINE3D_BIN`). Render tests skip without a GPU adapter; set `E3_REQUIRE_GPU=1` to make
that a failure. On machines without a GPU, Mesa lavapipe works.

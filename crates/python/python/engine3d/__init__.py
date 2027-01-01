"""engine3d: an AI-first headless 3D engine, embedded in Python.

The engine is the same Rust runtime the `engine3d` CLI and MCP server run, so a request
gives the same response and scene hash through every front end. Requests and responses
are the JSON protocol in ``schemas/request.v1.json`` and ``schemas/response.v1.json``.

>>> import engine3d
>>> eng = engine3d.Engine(gpu=False)
>>> r = eng.apply({"scene": "demo", "ops": [
...     {"op": "mesh.box", "id": "body", "size": [2, 1, 0.7]},
...     {"op": "node.create", "id": "case", "mesh": "body"}]})
>>> r["ok"], r["revision"]
(True, 1)
>>> eng.scene("demo").inspect(["case"])["nodes"][0]["world_bounds"]["max"]
[1.0, 0.5, 0.35]
"""

from __future__ import annotations

import json
from os import PathLike
from typing import Any, Iterable, Mapping

from ._native import PROTOCOL_VERSION, NativeEngine, __version__
from ._native import request_schema_json as _request_schema_json
from ._native import response_schema_json as _response_schema_json

__all__ = ["Engine", "Scene", "EngineError", "request_schema", "response_schema",
           "PROTOCOL_VERSION", "__version__"]

Json = dict[str, Any]


class EngineError(RuntimeError):
    """A request or output failed. ``error`` holds the structured error (code, message,
    path, hint, candidates); ``response`` the whole response."""

    def __init__(self, error: Mapping[str, Any], response: Mapping[str, Any]):
        self.error = dict(error)
        self.response = dict(response)
        where = f" at {error['path']}" if error.get("path") else ""
        hint = f" ({error['hint']})" if error.get("hint") else ""
        super().__init__(f"{error.get('code')}{where}: {error.get('message')}{hint}")

    @property
    def code(self) -> str:
        return str(self.error.get("code"))


class Engine:
    """Scenes, artifacts and (with ``gpu=True``) a GPU device created on the first render.

    ``out`` is where output ``path``s are written and ``assets`` where file inputs
    (``texture.create``, ``mesh.import``, ``scene.import``) are read; each is disabled
    when None.
    """

    def __init__(self, out: str | PathLike[str] | None = None,
                 assets: str | PathLike[str] | None = None, gpu: bool = True) -> None:
        self._native = NativeEngine(out, assets, gpu)
        self._assets = assets

    def apply(self, request: Mapping[str, Any] | str) -> Json:
        """Apply one request and return the response dict, success or not.

        A dict without ``version`` gets the current protocol version, and without
        ``scene`` the scene ``"default"``. Strings are passed through unchanged.
        """
        if isinstance(request, str):
            text = request
        else:
            req = dict(request)
            req.setdefault("version", PROTOCOL_VERSION)
            req.setdefault("scene", "default")
            text = json.dumps(req)
        return json.loads(self._native.apply_json(text))

    def artifact(self, id: str) -> bytes:
        """Bytes of a rendered image or export. KeyError if unknown or evicted."""
        found = self._native.artifact(id)
        if found is None:
            raise KeyError(f"no artifact {id!r} (it may have been evicted)")
        return found[0]

    def artifact_mime(self, id: str) -> str:
        found = self._native.artifact(id)
        if found is None:
            raise KeyError(f"no artifact {id!r}")
        return found[1]

    def scenes(self) -> list[str]:
        return self._native.scenes()

    def close(self, scene: str) -> bool:
        return self._native.close(scene)

    def log(self, scene: str) -> str:
        """The scene's replayable JSON-lines log."""
        return self._native.log(scene)

    def replay(self, log: str) -> tuple[str, str]:
        """Replay a log in a fresh scratch engine (same asset root, no GPU, so render
        outputs in the log are skipped); returns (computed hash, recorded hash). Equal
        hashes mean the log reproduces the scene exactly."""
        return NativeEngine(None, self._assets, False).replay(log)

    def scene(self, name: str = "default") -> Scene:
        return Scene(self, name)


class Scene:
    """Convenience wrapper for one named scene. Methods raise :class:`EngineError` on
    failure instead of returning an error response."""

    def __init__(self, engine: Engine, name: str) -> None:
        self.engine = engine
        self.name = name

    def apply(self, ops: Iterable[Mapping[str, Any]] = (),
              outputs: Iterable[Mapping[str, Any]] = (), **extra: Any) -> Json:
        r = self.engine.apply({"scene": self.name, "ops": list(ops), "outputs": list(outputs), **extra})
        if not r["ok"]:
            raise EngineError(r["error"], r)
        for o in r["outputs"]:
            if not o["ok"]:
                raise EngineError(o["error"], r)
        return r

    def inspect(self, nodes: Iterable[str] | None = None, frame: int | None = None) -> Json:
        out: Json = {"kind": "inspect"}
        if nodes is not None:
            out["nodes"] = list(nodes)
        if frame is not None:
            out["frame"] = frame
        return self.apply(outputs=[out])["outputs"][0]["inspect"]

    def render(self, **options: Any) -> list[Json]:
        """Render (camera/cameras, frames, size, passes, quality, tonemap, ground, ao, reflections, bounce, glow, ...). Returns the artifact
        records; each has ``id``, ``camera``, ``frame``, ``pass`` and ``objects``. Fetch
        bytes with ``engine.artifact(rec["id"])``."""
        return self.apply(outputs=[{"kind": "render", **options}])["outputs"][0]["artifacts"]

    def export_glb(self, animation: bool = True, path: str | None = None) -> bytes:
        return self.export("glb", animation, path)

    def export(self, format: str = "glb", animation: bool = True, path: str | None = None) -> bytes:
        """The scene as a file: ``glb``, ``blend``, ``fbx``, ``usdz`` or ``usda`` (whose pictures are
        written beside ``path``)."""
        out: Json = {"kind": "export", "format": format, "animation": animation}
        if path is not None:
            out["path"] = path
        art = self.apply(outputs=[out])["outputs"][0]["artifacts"][0]
        return self.engine.artifact(art["id"])

    def undo(self) -> Json:
        return self.apply([{"op": "history.undo"}])

    def redo(self) -> Json:
        return self.apply([{"op": "history.redo"}])


def request_schema() -> Json:
    return json.loads(_request_schema_json())


def response_schema() -> Json:
    return json.loads(_response_schema_json())

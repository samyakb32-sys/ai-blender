"""Python front end: dict requests, structured errors, artifacts, history, threads.

Run after building the wheel (see crates/python/README.md):
    pytest crates/python/tests
Render tests need a GPU or Mesa lavapipe; they skip without one unless E3_REQUIRE_GPU=1.
"""

import json
import os
import threading

import pytest

import engine3d

BOX = [
    {"op": "mesh.box", "id": "body", "size": [2, 1, 0.7]},
    {"op": "node.create", "id": "case", "mesh": "body", "translation": [0, 0.5, 0]},
]


def gpu_engine(**kw):
    eng = engine3d.Engine(gpu=True, **kw)
    s = eng.scene("probe")
    s.apply(BOX + [{"op": "camera.look_at", "id": "c", "eye": [0, 1, 5], "target": [0, 0.5, 0]}])
    try:
        s.render(camera="c", size=[8, 8])
    except engine3d.EngineError as e:
        if e.code != "GPU_UNAVAILABLE":
            raise
        if os.environ.get("E3_REQUIRE_GPU") == "1":
            pytest.fail("E3_REQUIRE_GPU=1 but no GPU")
        pytest.skip("no GPU adapter")
    eng.close("probe")
    return eng


def test_dict_requests_and_defaults():
    eng = engine3d.Engine(gpu=False)
    r = eng.apply({"ops": BOX})
    assert r["ok"] and r["scene"] == "default" and r["revision"] == 1
    assert r["created"] == ["body", "case"]
    # Strings go through unchanged, so the version is required there.
    r2 = eng.apply(json.dumps({"version": 1, "scene": "default", "ops": []}))
    assert r2["scene_hash"] == r["scene_hash"]
    assert eng.scenes() == ["default"]


def test_errors_are_structured():
    eng = engine3d.Engine(gpu=False)
    s = eng.scene("e")
    s.apply(BOX)
    with pytest.raises(engine3d.EngineError) as ex:
        s.apply([{"op": "node.create", "id": "n2", "mesh": "bodyy"}])
    err = ex.value
    assert err.code == "UNKNOWN_MESH"
    assert err.error["path"] == "/ops/0/mesh"
    assert "body" in err.error["candidates"]
    assert "UNKNOWN_MESH at /ops/0/mesh" in str(err)
    # The failed batch changed nothing.
    assert s.inspect()["revision"] == 1
    with pytest.raises(KeyError):
        eng.artifact("art_missing")


def test_history_log_and_replay():
    eng = engine3d.Engine(gpu=False)
    s = eng.scene("h")
    first = s.apply(BOX)["scene_hash"]
    moved = s.apply([{"op": "node.update", "id": "case", "translation": [1, 0, 0]}])["scene_hash"]
    assert moved != first
    assert s.undo()["scene_hash"] == first
    assert s.redo()["scene_hash"] == moved
    computed, recorded = eng.replay(eng.log("h"))
    assert computed == recorded == moved


def test_export_and_schema():
    eng = engine3d.Engine(gpu=False)
    s = eng.scene("x")
    s.apply(BOX)
    glb = s.export_glb()
    assert glb[:4] == b"glTF"
    assert s.export("fbx").startswith(b"Kaydara FBX Binary")
    assert s.export("usdz")[:4] == b"PK\x03\x04"
    assert s.export("usda").startswith(b"#usda 1.0")
    schema = engine3d.request_schema()
    names = [v["properties"]["op"]["const"] for v in schema["$defs"]["Op"]["oneOf"]]
    assert "skin.create" in names and "mesh.boolean" in names


def test_render_artifacts():
    eng = gpu_engine()
    s = eng.scene("r")
    s.apply(BOX + [{"op": "camera.look_at", "id": "cam", "eye": [3, 2, 4], "target": [0, 0.5, 0]}])
    arts = s.render(camera="cam", size=[64, 48], passes=["color", "object_id"])
    assert [a["pass"] for a in arts] == ["color", "object_id"]
    png = eng.artifact(arts[0]["id"])
    assert png[:8] == b"\x89PNG\r\n\x1a\n"
    assert int.from_bytes(png[16:20], "big") == 64
    assert eng.artifact_mime(arts[0]["id"]) == "image/png"
    case = [o for o in arts[0]["objects"] if o["node"] == "case"][0]
    assert case["visible_pixels"] > 0 and not case["clipped"]


def test_threads_run_while_the_engine_works():
    """The GIL is released during apply, so separate engines work in parallel threads."""
    results = []

    def work(i):
        eng = engine3d.Engine(gpu=False)
        s = eng.scene(f"t{i}")
        ops = [{"op": "mesh.box", "id": "cube", "size": [1, 1, 1]}]
        ops += [{"op": "node.create", "id": f"n{k}", "mesh": "cube", "translation": [k, 0, 0]} for k in range(200)]
        results.append(s.apply(ops)["scene_hash"])

    threads = [threading.Thread(target=work, args=(i,)) for i in range(4)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert len(results) == 4 and len(set(results)) == 1

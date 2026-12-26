"""engine3d <-> Blender bridge: a small bpy adapter that exchanges GLB plus a JSON sidecar.

Run inside Blender (tested with Blender 4.0, its bundled glTF add-on):

    blender -b --factory-startup --python engine3d_bridge.py -- import scene.glb [--sidecar S] [--save out.blend] [--report R]
    blender -b file.blend --python engine3d_bridge.py -- export out.glb [--report R]
    blender -b file.blend --python engine3d_bridge.py -- report R [--frames 0,15,30]

or import it as a module from another bpy script (``import engine3d_bridge as e3``).

The GLB carries geometry, hierarchy, PBR materials and textures, skins and animation.
The sidecar (``<stem>.sidecar.json``, written by engine3d's ``export`` with
``sidecar: true`` and by :func:`export_glb` here) carries what the GLB cannot:

- stable engine IDs per glTF node and skin (Blender renames on collisions and caps
  names at 63 bytes; the IDs are kept in the ``engine3d_id`` custom property);
- the original parent of every node (Blender's importer re-parents scene roots under an
  armature when a skin's joints include a root);
- the frame rate and frame range (Blender's importer converts key times with the scene's
  current fps, 24 by default, so it must be set first);
- the unit scale (glTF is always metres; Blender's ``scale_length`` is recorded);
- whether the rest pose is the bind pose (always for engine3d), which picks the
  importer's bind-pose mode;
- what each side dropped.

This file is standalone: it does not import engine3d.
"""

from __future__ import annotations

import json
import os
import struct
import sys
from fractions import Fraction

import bpy

SIDECAR_VERSION = 1
ID_PROP = "engine3d_id"
SKIN_PROP = "engine3d_skin_id"
KIND_PROP = "engine3d_kind"


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def glb_json(path: str) -> dict:
    """The JSON chunk of a GLB file."""
    with open(path, "rb") as f:
        head = f.read(20)
        magic, _version, _length, clen, ctype = struct.unpack("<IIIII", head)
        if magic != 0x46546C67 or ctype != 0x4E4F534A:
            raise ValueError(f"{path} is not a GLB")
        return json.loads(f.read(clen))


def sidecar_path_for(glb: str) -> str:
    stem = glb[:-4] if glb.lower().endswith(".glb") else glb
    return stem + ".sidecar.json"


def _match(name: str, candidates: dict):
    """Exact name, else Blender's collision rename (`name.001`)."""
    if name in candidates:
        return candidates[name]
    for k, v in candidates.items():
        if k.startswith(name + ".") and k[len(name) + 1:].isdigit():
            return v
    return None


def to_gltf(v):
    """Blender Z-up vector to glTF Y-up."""
    return [v[0], v[2], -v[1]]


# ---------------------------------------------------------------------------
# Import (engine3d -> Blender)
# ---------------------------------------------------------------------------


def _restore_area(ob, area: dict):
    """glTF has no area lights, so engine3d writes a wide spot and the sidecar says what it was."""
    old = ob.data
    light = bpy.data.lights.new(old.name, "AREA")
    light.shape = "RECTANGLE"
    light.size, light.size_y = area["size"]
    light.color = old.color
    # Lumens to watts as Blender's glTF importer converts them for the other lights.
    light.energy = area["lumens"] / 683.0
    ob.data = light
    ob.visible_glossy = area.get("reflections", True)
    bpy.data.lights.remove(old)


def import_glb(path: str, sidecar: str | dict | None = None) -> dict:
    """Import a GLB (and its sidecar, if any) into the current scene.

    Returns ``{"objects": {engine_id: object name}, "bones": {engine_id: [armature, bone]},
    "warnings": [...]}``.
    """
    if sidecar is None and os.path.exists(sidecar_path_for(path)):
        sidecar = sidecar_path_for(path)
    side = json.load(open(sidecar)) if isinstance(sidecar, str) else (sidecar or {})
    if side and side.get("engine3d_sidecar") != SIDECAR_VERSION:
        raise ValueError(f"unsupported sidecar version {side.get('engine3d_sidecar')}")
    warnings = []
    scene = bpy.context.scene

    # Frame rate first: the importer converts key times with it.
    if side.get("fps"):
        num, den = side["fps"]
        scene.render.fps = int(num)
        scene.render.fps_base = float(den)
    if side.get("unit_scale") not in (None, 1, 1.0):
        warnings.append(f"sidecar unit_scale {side['unit_scale']} ignored: glTF is metres")

    doc = glb_json(path)
    before = set(bpy.data.objects)
    rest_is_bind = side.get("rest_is_bind_pose", False)
    bpy.ops.import_scene.gltf(filepath=path, guess_original_bind_pose=not rest_is_bind)
    new = [o for o in bpy.data.objects if o not in before]
    objects = {o.name: o for o in new}
    bones = {}
    for o in new:
        if o.type == "ARMATURE":
            for b in o.data.bones:
                bones[b.name] = (o, b)

    # Engine ID per glTF node: from the sidecar, else the node name.
    side_nodes = {n["gltf_node"]: n for n in side.get("nodes", [])}
    out_objects, out_bones = {}, {}
    obj_of_id = {}
    for i, node in enumerate(doc.get("nodes", [])):
        name = node.get("name", f"node{i}")
        info = side_nodes.get(i, {})
        eid = info.get("id", name)
        ob = _match(name, objects)
        if ob is not None:
            ob[ID_PROP] = eid
            out_objects[eid] = ob.name
            obj_of_id[eid] = ob
            if "area" in info and ob.type == "LIGHT":
                _restore_area(ob, info["area"])
            continue
        hit = _match(name, bones)
        if hit is not None:
            arm, bone = hit
            bone[ID_PROP] = eid
            out_bones[eid] = [arm.name, bone.name]
            continue
        warnings.append(f"glTF node {i} ({name}) has no Blender object or bone")

    # Armatures: the importer names them after the skin. Keep the skin's engine ID on the
    # armature and give the object a name that cannot collide with it.
    side_skins = {s["gltf_skin"]: s["id"] for s in side.get("skins", [])}
    for i, sk in enumerate(doc.get("skins", [])):
        name = sk.get("name", f"skin{i}")
        arm = _match(name, {o.name: o for o in new if o.type == "ARMATURE"})
        if arm is None:
            continue
        arm[SKIN_PROP] = side_skins.get(i, name)
        arm[KIND_PROP] = "armature"
        arm.name = f"{arm[SKIN_PROP]}_rig"

    # Restore the original parents of plain nodes (keep world transforms). Skinned
    # meshes stay under their armature, as Blender expects.
    for eid, ob in obj_of_id.items():
        info = next((n for n in side.get("nodes", []) if n["id"] == eid), None)
        if info is None or info.get("kind", "node") != "node":
            continue
        skinned = any(m.type == "ARMATURE" for m in ob.modifiers)
        if skinned:
            continue
        want = obj_of_id.get(info.get("parent")) if info.get("parent") else None
        if ob.parent is not want:
            mw = ob.matrix_world.copy()
            ob.parent = want
            ob.matrix_world = mw

    if side.get("frame_range"):
        a, b = side["frame_range"]
        scene.frame_start, scene.frame_end = int(a), int(b)
    warnings += [f"dropped by engine3d: {d}" for d in side.get("dropped", [])]
    bpy.context.view_layer.update()
    return {"objects": out_objects, "bones": out_bones, "warnings": warnings}


# ---------------------------------------------------------------------------
# Export (Blender -> engine3d)
# ---------------------------------------------------------------------------


def export_glb(path: str) -> dict:
    """Export the scene to ``path`` plus ``<stem>.sidecar.json``; returns the sidecar."""
    scene = bpy.context.scene
    dropped = []
    for ob in scene.objects:
        for m in ob.modifiers:
            if m.type != "ARMATURE" and m.show_viewport:
                dropped.append(f"object '{ob.name}': modifier '{m.name}' ({m.type}) is applied in the export")
        if ob.constraints:
            dropped.append(f"object '{ob.name}': constraints are baked into the animation, not kept")
        if ob.type == "MESH" and ob.data.shape_keys:
            dropped.append(f"object '{ob.name}': shape keys (engine3d has no morph targets)")
        if ob.type == "LIGHT" and ob.data.type == "AREA":
            dropped.append(f"object '{ob.name}': glTF has no area lights; add it again with light.area")
        if ob.type in ("CURVE", "SURFACE", "META", "FONT"):
            dropped.append(f"object '{ob.name}': {ob.type.lower()} is converted to a mesh")
    bpy.ops.export_scene.gltf(
        filepath=path,
        export_format="GLB",
        export_yup=True,
        export_apply=True,
        export_animations=True,
        export_skins=True,
        export_cameras=True,
        export_lights=True,
        export_extras=False,
    )
    doc = glb_json(path)
    objects = {o.name: o for o in scene.objects}
    bones = {}
    for o in scene.objects:
        if o.type == "ARMATURE":
            for b in o.data.bones:
                bones[b.name] = b
    gltf_parent = {}
    for i, n in enumerate(doc.get("nodes", [])):
        for c in n.get("children", []):
            gltf_parent[c] = i
    ids = {}
    nodes = []
    for i, n in enumerate(doc.get("nodes", [])):
        name = n.get("name", f"node{i}")
        ob, bone = objects.get(name), bones.get(name)
        src = ob if ob is not None else bone
        eid = src.get(ID_PROP, name) if src is not None else name
        if ob is not None and ob.type == "ARMATURE":
            kind = "armature"
        elif bone is not None and ob is None:
            kind = "node"
        elif "camera" in n:
            kind = "camera"
        elif "extensions" in n and "KHR_lights_punctual" in n["extensions"]:
            kind = "light"
        else:
            kind = "node"
        ids[i] = eid
        entry = {"gltf_node": i, "id": eid, "kind": kind}
        if bone is not None and ob is None:
            entry["joint"] = True
        nodes.append(entry)
    for e in nodes:
        p = gltf_parent.get(e["gltf_node"])
        e["parent"] = ids[p] if p is not None else None
    skins = []
    for i, sk in enumerate(doc.get("skins", [])):
        arm = objects.get(sk.get("name", ""))
        # An armature is also a node, so a skin made in Blender is named `<armature>_skin`.
        fallback = f"{arm.name if arm else sk.get('name', f'skin{i}')}_skin"
        skins.append({"gltf_skin": i, "id": arm.get(SKIN_PROP, fallback) if arm else fallback})
    fps = Fraction(scene.render.fps / scene.render.fps_base).limit_denominator(1001)
    side = {
        "engine3d_sidecar": SIDECAR_VERSION,
        "generator": f"engine3d_bridge (Blender {bpy.app.version_string})",
        "units": {"length": "meter", "up": "+Y"},
        "unit_scale": scene.unit_settings.scale_length,
        "fps": [fps.numerator, fps.denominator],
        "frame_range": [scene.frame_start, scene.frame_end],
        "nodes": nodes,
        "skins": skins,
        "rest_is_bind_pose": True,
        "dropped": dropped,
    }
    with open(sidecar_path_for(path), "w") as f:
        json.dump(side, f, indent=1)
    return side


# ---------------------------------------------------------------------------
# Report (for tests and agents): what Blender sees, in glTF/engine3d conventions
# ---------------------------------------------------------------------------


def report(frames=(0,)) -> dict:
    """Per object: engine ID, type, parent, world translation (Y-up), materials and
    textures; per mesh and frame: evaluated world bounds (Y-up). Plus armatures and
    actions."""
    scene = bpy.context.scene
    out = {"fps": [scene.render.fps, scene.render.fps_base], "frame_range": [scene.frame_start, scene.frame_end],
           "objects": {}, "armatures": {}, "actions": {}}
    hidden = bpy.data.collections.get("glTF_not_exported")
    for ob in scene.objects:
        if hidden is not None and ob.name in hidden.objects:
            continue
        mats = []
        if ob.type == "MESH":
            for m in ob.data.materials:
                if m is None:
                    continue
                imgs = [n.image.name for n in (m.node_tree.nodes if m.use_nodes else [])
                        if n.type == "TEX_IMAGE" and n.image is not None]
                mats.append({"name": m.name, "images": imgs})
        out["objects"][ob.name] = {
            "id": ob.get(ID_PROP), "type": ob.type,
            "parent": ob.parent.name if ob.parent else None,
            "world_translation": to_gltf(ob.matrix_world.translation),
            "materials": mats, "bounds": {},
            "skinned": any(m.type == "ARMATURE" for m in ob.modifiers),
        }
        if ob.type == "ARMATURE":
            out["armatures"][ob.name] = {
                "skin_id": ob.get(SKIN_PROP),
                "bones": {b.name: {"id": b.get(ID_PROP), "parent": b.parent.name if b.parent else None,
                                   "head": to_gltf(ob.matrix_world @ b.head_local)} for b in ob.data.bones},
            }
    for f in frames:
        scene.frame_set(int(f))
        dg = bpy.context.evaluated_depsgraph_get()
        for ob in scene.objects:
            if ob.name not in out["objects"]:
                continue
            if ob.type == "ARMATURE":
                pose = {pb.name: to_gltf(ob.matrix_world @ pb.head) for pb in ob.pose.bones}
                out["armatures"][ob.name].setdefault("pose_heads", {})[str(f)] = pose
            if ob.type != "MESH":
                continue
            ev = ob.evaluated_get(dg)
            me = ev.to_mesh()
            pts = [to_gltf(ev.matrix_world @ v.co) for v in me.vertices]
            ev.to_mesh_clear()
            if pts:
                out["objects"][ob.name]["bounds"][str(f)] = {
                    "min": [min(p[k] for p in pts) for k in range(3)],
                    "max": [max(p[k] for p in pts) for k in range(3)],
                }
    for a in bpy.data.actions:
        out["actions"][a.name] = {"frame_range": list(a.frame_range), "fcurves": len(a.fcurves)}
    return out


# ---------------------------------------------------------------------------
# Command line
# ---------------------------------------------------------------------------


def _main(argv):
    if not argv:
        print(__doc__)
        return 2
    cmd, rest = argv[0], argv[1:]
    opts = {}
    pos = []
    i = 0
    while i < len(rest):
        if rest[i].startswith("--"):
            opts[rest[i][2:]] = rest[i + 1]
            i += 2
        else:
            pos.append(rest[i])
            i += 1
    frames = [int(x) for x in opts.get("frames", "0").split(",")]
    result = {}
    if cmd == "import":
        bpy.ops.wm.read_factory_settings(use_empty=True)
        result = import_glb(pos[0], opts.get("sidecar"))
        if "save" in opts:
            bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath(opts["save"]))
    elif cmd == "export":
        result = export_glb(pos[0])
    elif cmd == "report":
        opts["report"] = pos[0]
    else:
        print(f"unknown command {cmd!r} (import, export, report)")
        return 2
    if "report" in opts:
        with open(opts["report"], "w") as f:
            json.dump({"result": result, "report": report(frames)}, f, indent=1)
    print("ENGINE3D_BRIDGE_OK", json.dumps(result.get("warnings", [])))
    return 0


if __name__ == "__main__":
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    code = _main(argv)
    if bpy.app.background and code:
        sys.exit(code)

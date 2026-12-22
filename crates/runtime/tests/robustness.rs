//! Bad, extreme and hostile input: found by fuzzing every op and mutated import files
//! against a build with overflow checks. Each test reproduces one finding: a crash, a
//! hang, a non-finite number in an output, or a change the response did not report.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn rt() -> Runtime {
    Runtime::new(Config::default())
}

fn apply(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn cube() -> Value {
    json!([{"op":"mesh.box","id":"m"},{"op":"node.create","id":"n","mesh":"m"}])
}

/// Ops on a scene with one cube `n`; expects a refusal at `path` that changes nothing.
fn refused(ops: Value, code: &str, path: &str) {
    let rt = rt();
    let before = apply(&rt, cube(), json!([]));
    let r = apply(&rt, ops, json!([]));
    assert_eq!(r["error"]["code"], code, "{r:#}");
    assert_eq!(r["error"]["path"], path, "{r:#}");
    assert_eq!(r["scene_hash"], before["scene_hash"]);
}

fn no_nulls(v: &Value) {
    match v {
        Value::Null => panic!("null (a non-finite number) in the output"),
        Value::Array(a) => a.iter().for_each(no_nulls),
        Value::Object(o) => o.values().for_each(no_nulls),
        _ => {}
    }
}

/// Ran until memory was gone: one 90-degree key per quarter turn of 1e30 degrees.
#[test]
fn a_huge_turn_is_refused_not_expanded() {
    for deg in [1e30, 1e12] {
        refused(
            json!([{"op":"track.set","node":"n","path":"rotation_euler_deg",
                    "keys":[[0,[0,0,0]],[10,[0,deg,0]]]}]),
            "INVALID_VALUE",
            "/ops/0/keys/1/1",
        );
        refused(
            json!([{"op":"track.set","node":"n","path":"rotation_axis_angle_deg",
                    "keys":[[0,[0,1,0,0]],[10,[0,1,0,deg]]]}]),
            "INVALID_VALUE",
            "/ops/0/keys/1/1",
        );
    }
    // More steps than ticks between the keys: they could not be strictly increasing.
    refused(
        json!([{"op":"track.set","node":"n","path":"rotation_euler_deg",
                "keys":[[0,[0,0,0]],[1,[0,90000,0]]]}]),
        "INVALID_VALUE",
        "/ops/0/keys/1/1",
    );
    // Ten full turns are ordinary.
    let rt = rt();
    apply(&rt, cube(), json!([]));
    let r = apply(
        &rt,
        json!([{"op":"track.set","node":"n","path":"rotation_axis_angle_deg",
                "keys":[[0,[0,1,0,0]],[100,[0,1,0,3600]]]}]),
        json!([]),
    );
    assert_eq!(r["ok"], true, "{r:#}");
}

/// The product of the counts wrapped around, so the limit did not see it.
#[test]
fn a_grid_count_cannot_overflow_the_limit() {
    refused(
        json!([{"op":"node.pattern","id":"n","pattern":
                {"kind":"grid","count":[4294967295u32, 2147483648u32, 12],"spacing":[1,1,1]}}]),
        "INVALID_VALUE",
        "/ops/0/pattern",
    );
}

/// Values that are finite but overflow once combined gave nulls in inspect and
/// infinities in the GLB.
#[test]
fn extreme_numbers_never_reach_an_output() {
    refused(
        json!([{"op":"node.update","id":"n","translation":[1e200,0,0]}]),
        "INVALID_VALUE",
        "/ops/0/translation",
    );
    refused(
        json!([{"op":"mesh.box","id":"b","size":[1,1e300,1]}]),
        "INVALID_VALUE",
        "/ops/0/size",
    );
    // Length overflows to infinity, so normalising gave the zero quaternion.
    refused(
        json!([{"op":"node.update","id":"n","rotation":[1e200,0,0,1]}]),
        "INVALID_VALUE",
        "/ops/0/rotation",
    );
    // Each scale is allowed; four nested ones are not a usable place.
    let rt = rt();
    let mut ops = cube().as_array().unwrap().clone();
    for i in 0..4 {
        let parent = if i == 0 {
            "n".into()
        } else {
            format!("c{}", i - 1)
        };
        ops.push(json!({"op":"node.create","id":format!("c{i}"),"mesh":"m","parent":parent,"scale":[1e9,1e9,1e9]}));
    }
    let r = apply(&rt, json!(ops), json!([{"kind":"inspect"}]));
    assert_eq!(r["outputs"][0]["error"]["code"], "INVALID_VALUE", "{r:#}");
    assert_eq!(r["outputs"][0]["error"]["id"], "c2");
}

/// A scale track from 1 to -1 is exactly 0 half way, where the matrix has no rotation.
#[test]
fn a_scale_passing_through_zero_still_reports_a_rotation() {
    let rt = rt();
    apply(&rt, cube(), json!([]));
    let r = apply(
        &rt,
        json!([{"op":"node.update","id":"n","rotation_euler_deg":[0,90,0]},
               {"op":"track.set","node":"n","path":"scale","keys":[[0,[1,1,1]],[10,[-1,-1,-1]]]}]),
        json!([{"kind":"inspect","frame":5}]),
    );
    no_nulls(&r["outputs"][0]["inspect"]);
    let q = &r["outputs"][0]["inspect"]["nodes"][0]["world_rotation"];
    assert!((q[1].as_f64().unwrap() - 0.5f64.sqrt()).abs() < 1e-6, "{q}");
}

/// Undoing a constraint or a skin said that nothing had changed.
#[test]
fn undo_reports_constraints_and_skins() {
    let rt = rt();
    apply(&rt, cube(), json!([]));
    apply(
        &rt,
        json!([{"op":"node.create","id":"t"},
               {"op":"constraint.offset","id":"c","node":"n","target":"t","offset":[1,0,0]}]),
        json!([]),
    );
    let undo = json!([{"op":"history.undo"}]);
    let redo = json!([{"op":"history.redo"}]);
    let r = apply(&rt, undo.clone(), json!([]));
    assert_eq!(r["deleted"], json!(["t", "c"]), "{r:#}");
    let r = apply(&rt, redo, json!([]));
    assert_eq!(r["created"], json!(["t", "c"]), "{r:#}");
    apply(&rt, undo.clone(), json!([]));
    apply(
        &rt,
        json!([{"op":"node.create","id":"j"},{"op":"skin.create","id":"k","node":"n","joints":["j"]}]),
        json!([]),
    );
    let r = apply(&rt, undo, json!([]));
    assert_eq!(r["deleted"], json!(["j", "k"]), "{r:#}");
}

/// A retry after a failure replayed the old error even when the cause was gone.
#[test]
fn a_failed_request_keeps_its_id_free() {
    let rt = rt();
    let send = |mesh: &str| {
        let r = rt.apply_value(json!({"version":1,"scene":"s","request_id":"r1",
            "ops":[{"op":"node.create","id":"a","mesh":mesh}]}));
        serde_json::to_value(&r).unwrap()
    };
    assert_eq!(send("m")["error"]["code"], "UNKNOWN_MESH");
    apply(&rt, json!([{"op":"mesh.box","id":"m"}]), json!([]));
    let r = send("m");
    assert_eq!(r["ok"], true, "{r:#}");
    assert_eq!(send("m"), r, "a repeat of a success is not run again");
    assert_eq!(send("x")["error"]["code"], "REQUEST_ID_REUSED");
}

/// Replacing a node in one batch was reported as no change at all.
#[test]
fn delete_then_create_is_an_update() {
    let rt = rt();
    apply(&rt, cube(), json!([]));
    let del = json!({"op":"node.delete","id":"n"});
    let new = json!({"op":"node.create","id":"n","mesh":"m","translation":[1,0,0]});
    let lists = |r: &Value| json!([r["created"], r["updated"], r["deleted"]]);
    let r = apply(&rt, json!([del, new]), json!([]));
    assert_eq!(lists(&r), json!([[], ["n"], []]), "{r:#}");
    let r = apply(&rt, json!([del, new, del]), json!([]));
    assert_eq!(lists(&r), json!([[], [], ["n"]]), "{r:#}");
    let r = apply(&rt, json!([new, del]), json!([]));
    assert_eq!(lists(&r), json!([[], [], []]), "{r:#}");
}

/// Deleting a rule can break another one; the error had no path.
#[test]
fn a_delete_that_breaks_another_rule_is_blamed() {
    let rt = rt();
    let r = apply(
        &rt,
        json!([{"op":"mesh.box","id":"m"},{"op":"mesh.box","id":"big","size":[1.2,4,4]},
               {"op":"node.create","id":"arm","rotation_euler_deg":[0,45,0]},
               {"op":"node.create","id":"in","mesh":"m","parent":"arm"},
               {"op":"node.create","id":"box","mesh":"big"},
               {"op":"node.create","id":"far","translation":[0,0,-5]},
               {"op":"constraint.look_at","id":"aim","node":"arm","target":"far"},
               {"op":"constraint.inside","id":"keep","node":"in","target":"box"}]),
        json!([]),
    );
    assert_eq!(r["ok"], true, "{r:#}");
    let r = apply(
        &rt,
        json!([{"op":"constraint.delete","id":"aim"}]),
        json!([]),
    );
    assert_eq!(r["error"]["code"], "CONSTRAINT_UNREACHABLE", "{r:#}");
    assert_eq!(r["error"]["path"], "/ops/0/id");
}

fn glb_json(r: &Value) -> Value {
    let b = base64::engine::general_purpose::STANDARD
        .decode(
            r["outputs"][0]["artifacts"][0]["data_base64"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
    let n = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&b[20..20 + n]).unwrap()
}

/// glTF times may not be negative: the motion from frame 0 on is kept exactly.
#[test]
fn keys_before_frame_zero_export_as_valid_gltf() {
    let export = json!([{"kind":"export","format":"glb","inline":true}]);
    let rt = rt();
    apply(&rt, cube(), json!([]));
    let r = apply(
        &rt,
        json!([{"op":"track.set","node":"n","path":"translation","keys":[[-10,[-1,0,0]],[10,[1,0,0]]]}]),
        export.clone(),
    );
    let warned = r["outputs"][0]["warnings"].to_string();
    assert!(warned.contains("before frame 0"), "{warned}");
    let doc = glb_json(&r);
    let s = &doc["animations"][0]["samplers"][0];
    let input = &doc["accessors"][s["input"].as_u64().unwrap() as usize];
    assert_eq!(input["min"], json!([0.0]));
    assert_eq!(input["count"], 2);
    // Imported again, frame 5 is where it was: half way from x = 0 to x = 1.
    let back = self::rt();
    let r = apply(
        &back,
        json!([{"op":"scene.import","data_base64":r["outputs"][0]["artifacts"][0]["data_base64"]}]),
        json!([{"kind":"inspect","frame":5}]),
    );
    let x = &r["outputs"][0]["inspect"]["nodes"][0]["world_translation"][0];
    assert!((x.as_f64().unwrap() - 0.5).abs() < 1e-6, "{r:#}");
    // The same with a constraint, whose motion is sampled frame by frame.
    let r = apply(
        &rt,
        json!([{"op":"node.create","id":"f","mesh":"m"},
               {"op":"constraint.offset","id":"c","node":"f","target":"n","offset":[0,2,0]}]),
        export,
    );
    let doc = glb_json(&r);
    for s in doc["animations"][0]["samplers"].as_array().unwrap() {
        let input = &doc["accessors"][s["input"].as_u64().unwrap() as usize];
        assert_eq!(input["min"], json!([0.0]), "{doc:#}");
    }
}

fn import_gltf(doc: Value) -> Value {
    let data = base64::engine::general_purpose::STANDARD.encode(doc.to_string());
    apply(
        &rt(),
        json!([{"op":"scene.import","format":"gltf","data_base64":data}]),
        json!([{"kind":"inspect"}]),
    )
}

/// One triangle; `edit` breaks the document.
fn triangle(edit: impl Fn(&mut Value)) -> Value {
    let bin: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let b64 = base64::engine::general_purpose::STANDARD.encode(bin);
    let mut doc = json!({
        "asset": {"version": "2.0"},
        "buffers": [{"uri": format!("data:application/octet-stream;base64,{b64}"), "byteLength": 36}],
        "bufferViews": [{"buffer": 0, "byteLength": 36}],
        "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
        "nodes": [{"name": "tri", "mesh": 0}],
        "scenes": [{"nodes": [0]}],
    });
    edit(&mut doc);
    doc
}

/// A few bytes of glTF could claim sizes that overflowed or filled memory.
#[test]
fn gltf_sizes_are_checked_before_use() {
    assert_eq!(import_gltf(triangle(|_| {}))["ok"], true);
    let huge = json!(1u64 << 62);
    let max = json!(u64::MAX);
    for (at, v) in [
        ("/accessors/0/count", &huge),
        ("/accessors/0/count", &max),
        ("/accessors/0/byteOffset", &max),
        ("/bufferViews/0/byteOffset", &max),
        ("/bufferViews/0/byteStride", &max),
        ("/bufferViews/0/byteStride", &json!(0)),
    ] {
        let doc = triangle(|d| {
            let (parent, key) = at.rsplit_once('/').unwrap();
            d.pointer_mut(parent).unwrap()[key] = v.clone();
            d["accessors"][0]["count"] = if at.ends_with("byteStride") && *v == json!(0) {
                huge.clone()
            } else {
                d["accessors"][0]["count"].clone()
            };
        });
        let r = import_gltf(doc);
        assert_eq!(r["error"]["code"], "INVALID_VALUE", "{at} = {v}: {r:#}");
    }
    // An accessor with no bytes behind it is all zeros, however many it claims.
    let r = import_gltf(triangle(|d| {
        d["accessors"][0] = json!({"componentType":5126,"count":1u64 << 40,"type":"VEC3"});
    }));
    assert_eq!(r["error"]["code"], "INVALID_VALUE", "{r:#}");
    // Our own tag runs: more triangles than the mesh has.
    let r = import_gltf(triangle(|d| {
        d["meshes"][0]["primitives"][0]["extras"]["engine3d_face_tags"] =
            json!({"tags":["lid"],"runs":[[0, 1u64 << 60]]});
    }));
    assert_eq!(r["ok"], true, "{r:#}");
}

/// A skinned primitive whose index count is not a multiple of three panicked.
#[test]
fn stray_indices_of_a_skinned_primitive_are_ignored() {
    let mut bin: Vec<u8> = Vec::new();
    for v in [0f32, 0., 0., 1., 0., 0., 0., 1., 0., 5., 5., 5.] {
        bin.extend_from_slice(&v.to_le_bytes());
    }
    bin.extend_from_slice(&[0; 16]); // joints
    for _ in 0..4 {
        for v in [1f32, 0., 0., 0.] {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    bin.extend_from_slice(&[0, 1, 2, 3]); // one triangle and a stray index
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bin);
    let r = import_gltf(json!({
        "asset": {"version": "2.0"},
        "buffers": [{"uri": format!("data:application/octet-stream;base64,{b64}"), "byteLength": bin.len()}],
        "bufferViews": [{"buffer":0,"byteLength":48},{"buffer":0,"byteOffset":48,"byteLength":16},
                        {"buffer":0,"byteOffset":64,"byteLength":64},{"buffer":0,"byteOffset":128,"byteLength":4}],
        "accessors": [{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3"},
                      {"bufferView":1,"componentType":5121,"count":4,"type":"VEC4"},
                      {"bufferView":2,"componentType":5126,"count":4,"type":"VEC4"},
                      {"bufferView":3,"componentType":5121,"count":4,"type":"SCALAR"}],
        "meshes": [{"primitives": [{"attributes":{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2},"indices":3}]}],
        "skins": [{"joints": [1]}],
        "nodes": [{"name":"body","mesh":0,"skin":0},{"name":"bone"}],
        "scenes": [{"nodes": [0, 1]}],
    }));
    assert_eq!(r["ok"], true, "{r:#}");
    let body = &r["outputs"][0]["inspect"]["nodes"][0];
    assert_eq!(body["topology"]["vertices"], 3, "{body:#}");
}

/// Names that cannot be IDs, and transforms without a rotation, are common in real files.
#[test]
fn gltf_oddities_import_with_usable_values() {
    let long = "é".repeat(200);
    let fits = "k".repeat(128); // an ID of the full length survives as it is
    let r = import_gltf(triangle(|d| {
        d["nodes"] = json!([
            {"name": "", "mesh": 0}, {"name": long, "mesh": 0}, {"name": "a\nb", "mesh": 0},
            {"name": fits}, {"name": long},
            {"name": "same", "rotation": [0,0,0,0]}, {"name": "same", "matrix": [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1]}
        ]);
        d["scenes"][0]["nodes"] = json!([0, 1, 2, 3, 4, 5, 6]);
    }));
    assert_eq!(r["ok"], true, "{r:#}");
    let made = r["created"].as_array().unwrap();
    for id in ["unnamed", "ab", "same", "same_2"] {
        assert!(made.contains(&json!(id)), "{id} in {made:?}");
    }
    assert!(made.contains(&json!(fits)), "{made:?}");
    assert!(made.contains(&json!("é".repeat(64))), "{made:?}");
    assert!(
        made.contains(&json!(format!("{}_2", "é".repeat(63)))),
        "{made:?}"
    );
    no_nulls(&r["outputs"][0]["inspect"]);
}

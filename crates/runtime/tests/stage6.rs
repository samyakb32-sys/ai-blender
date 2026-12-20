//! Stage 6, engine side of the Blender bridge: `export` with `sidecar: true` writes a
//! sidecar that names every glTF node and skin, and `scene.import` with a sidecar takes
//! its IDs (here deliberately different from the glTF names, as after a Blender rename),
//! repeats what the writer dropped, and rejects indices that are not in the file.

use engine3d_protocol::{ErrorCode, Response};
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ok(r: Response) -> Response {
    assert!(r.ok, "{:?}", r.error);
    r
}

fn arm_ops() -> Value {
    json!([
        {"op":"mesh.cylinder","id":"tube","radius":0.1,"height":2,"segments":12,"rings":8},
        {"op":"node.create","id":"base","translation":[1,0,0]},
        {"op":"node.create","id":"shoulder","parent":"base"},
        {"op":"node.create","id":"elbow","parent":"shoulder","translation":[0,1,0]},
        {"op":"node.create","id":"arm","mesh":"tube","parent":"base","translation":[0,1,0]},
        {"op":"skin.create","id":"arm_skin","node":"arm","joints":["shoulder","elbow"]},
        {"op":"track.set","node":"elbow","path":"rotation_euler_deg","keys":[[0,[0,0,0]],[30,[0,0,90]]]}
    ])
}

#[test]
fn sidecar_round_trip_keeps_ids_and_reports_problems() {
    let out = std::env::temp_dir().join(format!("e3_stage6_{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let rt = Runtime::new(Config {
        output_root: Some(out.clone()),
        ..Config::default()
    });
    let r = ok(
        rt.apply_value(json!({"version":1,"scene":"src","ops":arm_ops(),"outputs":[
        {"kind":"export","format":"glb","path":"arm.glb","sidecar":true},
        {"kind":"inspect","frame":15}]})),
    );
    let arts = &r.outputs[0].artifacts;
    assert_eq!(arts.len(), 2, "GLB and sidecar");
    assert_eq!(arts[1].mime, "application/json");
    assert!(arts[1]
        .path
        .as_deref()
        .unwrap()
        .ends_with("arm.sidecar.json"));
    assert!(out.join("arm.sidecar.json").is_file());
    let glb = rt.artifact(&arts[0].id).unwrap().bytes;
    let mut side: Value = serde_json::from_slice(&rt.artifact(&arts[1].id).unwrap().bytes).unwrap();
    let src_hash = r.scene_hash.clone();
    let before = r.outputs[1].inspect.clone().unwrap();

    assert_eq!(side["engine3d_sidecar"], 1);
    assert_eq!(side["fps"], json!([30, 1]));
    assert_eq!(side["frame_range"], json!([0, 30]));
    assert_eq!(side["rest_is_bind_pose"], true);
    assert_eq!(side["scene_hash"], json!(src_hash));
    let nodes = side["nodes"].as_array().unwrap().clone();
    let id_of = |n: &str| {
        nodes
            .iter()
            .find(|x| x["id"] == n)
            .unwrap_or_else(|| panic!("{n} missing"))
    };
    assert_eq!(id_of("elbow")["joint"], true);
    assert_eq!(id_of("elbow")["parent"], "shoulder");
    assert!(
        id_of("arm").get("joint").is_none(),
        "joint is written only for joints"
    );
    assert_eq!(side["skins"][0]["id"], "arm_skin");

    // Rename everything, as a Blender round trip with renamed objects would.
    for n in side["nodes"].as_array_mut().unwrap() {
        let id = n["id"].as_str().unwrap().to_string();
        n["id"] = json!(format!("b_{id}"));
    }
    side["skins"][0]["id"] = json!("b_skin");
    side["dropped"] = json!(["object 'arm': modifier 'Bevel' (BEVEL) is applied in the export"]);
    side["fps"] = json!([24, 1]);
    let b64 = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(glb.as_slice())
    };
    let r = ok(rt.apply_value(json!({"version":1,"scene":"dst","ops":[
        {"op":"scene.import","data_base64":b64,"sidecar":side}],
        "outputs":[{"kind":"inspect","frame":15}]})));
    for id in ["b_base", "b_shoulder", "b_elbow", "b_arm", "b_skin"] {
        assert!(
            r.created.iter().any(|c| c == id),
            "{id} not in {:?}",
            r.created
        );
    }
    let w = r.warnings.join("\n");
    assert!(
        w.contains("dropped by the writer") && w.contains("Bevel"),
        "{w}"
    );
    assert!(w.contains("frame rate 24/1"), "{w}");

    // Same deformed bounds at frame 15 under the new names.
    let after = r.outputs[0].inspect.clone().unwrap();
    let arm = |i: &engine3d_protocol::InspectReport, id: &str| {
        let n = i.nodes.iter().find(|n| n.id == id).unwrap();
        (
            n.world_bounds.clone().unwrap().min,
            n.world_bounds.clone().unwrap().max,
        )
    };
    let (a, b) = (arm(&before, "arm"), arm(&after, "b_arm"));
    for k in 0..3 {
        assert!(
            (a.0[k] - b.0[k]).abs() < 1e-5 && (a.1[k] - b.1[k]).abs() < 1e-5,
            "{a:?} vs {b:?}"
        );
    }

    // An index outside the file is a structured error at its field.
    let bad = json!({"engine3d_sidecar":1,"nodes":[{"gltf_node":99,"id":"x"}]});
    let r = rt.apply_value(json!({"version":1,"scene":"bad","ops":[
        {"op":"scene.import","data_base64":b64,"sidecar":bad}]}));
    let e = r.error.expect("bad sidecar index must fail");
    assert_eq!(e.code, ErrorCode::InvalidValue);
    assert!(
        e.path
            .as_deref()
            .unwrap()
            .ends_with("sidecar/nodes/0/gltf_node"),
        "{:?}",
        e.path
    );
}

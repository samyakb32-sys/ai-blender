//! Glass materials outside the renderer: fields, errors, unchanged hashes, and GLB both ways.

use base64::{engine::general_purpose::STANDARD, Engine};
use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Response {
    rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}))
}

fn hash(r: &Response) -> String {
    assert!(r.ok, "{:?}", r.error);
    serde_json::to_value(r).unwrap()["scene_hash"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn defaults_leave_the_scene_hash_alone() {
    let rt = Runtime::new(Config::default());
    let make = |name: &str, extra: Value| {
        let mut m = json!({"op":"material.create","id":"m"});
        for (k, v) in extra.as_object().unwrap() {
            m[k] = v.clone();
        }
        hash(&run(&rt, name, json!([m]), json!([])))
    };
    let plain = make("a", json!({}));
    assert_eq!(plain, make("b", json!({"transmission":0,"ior":1.5})));
    assert_ne!(plain, make("c", json!({"transmission":1})));
    assert_ne!(plain, make("d", json!({"ior":1.33})));
}

#[test]
fn bad_values_name_the_field() {
    let rt = Runtime::new(Config::default());
    for (field, value) in [
        ("transmission", 1.2),
        ("coat", 1.5),
        ("subsurface", -0.1),
        ("transmission", -0.1),
        ("ior", 0.9),
        ("ior", 9.0),
    ] {
        let r = run(
            &rt,
            "s",
            json!([{"op":"material.create","id":"m",field:value}]),
            json!([]),
        );
        assert_eq!(
            r.error.unwrap().path,
            Some(format!("/ops/0/{field}")),
            "{value}"
        );
    }
}

#[test]
fn glass_survives_a_glb_round_trip() {
    let rt = Runtime::new(Config::default());
    let export = json!([{"kind":"export","format":"glb","inline":true}]);
    let glb = |scene: &str, ops: Value| {
        let r = run(&rt, scene, ops, export.clone());
        assert!(r.ok, "{:?}", r.error);
        let v = serde_json::to_value(&r).unwrap();
        let data = v["outputs"][0]["artifacts"][0]["data_base64"]
            .as_str()
            .unwrap()
            .to_owned();
        let bytes = STANDARD.decode(&data).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&bytes[20..20 + len]).unwrap();
        (data, doc)
    };
    let (data, doc) = glb(
        "a",
        json!([
            {"op":"material.create","id":"water","base_color":[0.8,0.9,1,1],"roughness":0.1,
             "transmission":0.75,"ior":1.33,"emissive":[0,0,3]},
            {"op":"mesh.box","id":"b"},
            {"op":"node.create","id":"n","mesh":"b","material":"water"}
        ]),
    );
    let ext = &doc["materials"][0]["extensions"];
    assert_eq!(
        ext["KHR_materials_transmission"]["transmissionFactor"],
        0.75
    );
    assert_eq!(ext["KHR_materials_ior"]["ior"], 1.33);
    assert_eq!(
        ext["KHR_materials_emissive_strength"]["emissiveStrength"],
        3.0
    );
    let used = doc["extensionsUsed"].as_array().unwrap();
    for name in ext.as_object().unwrap().keys() {
        assert!(used.contains(&json!(name)), "{name} not in {used:?}");
    }
    let (_, back) = glb("b", json!([{"op":"scene.import","data_base64":data}]));
    let back = &back["materials"][0]["extensions"];
    assert_eq!(
        back["KHR_materials_transmission"],
        ext["KHR_materials_transmission"]
    );
    assert_eq!(back["KHR_materials_ior"], ext["KHR_materials_ior"]);

    let (data, doc) = glb(
        "c",
        json!([
            {"op":"material.create","id":"paint","coat":0.9,"coat_roughness":0.1,
             "sheen":[0.5,0.2,0.1],"sheen_roughness":0.6,
             "subsurface":0.02,"subsurface_color":[1,0.5,0.25]},
            {"op":"material.create","id":"plain"},
            {"op":"mesh.box","id":"b"},
            {"op":"node.create","id":"n","mesh":"b","material":"paint"},
            {"op":"node.create","id":"k","mesh":"b","material":"plain"}
        ]),
    );
    let of = |doc: &Value, name: &str| {
        let all = doc["materials"].as_array().unwrap();
        all.iter().find(|m| m["name"] == name).unwrap().clone()
    };
    let paint = of(&doc, "paint");
    let coat = &paint["extensions"]["KHR_materials_clearcoat"];
    assert_eq!(coat["clearcoatFactor"], 0.9);
    assert_eq!(coat["clearcoatRoughnessFactor"], 0.1);
    let sheen = &paint["extensions"]["KHR_materials_sheen"];
    assert_eq!(sheen["sheenColorFactor"], json!([0.5, 0.2, 0.1]));
    assert!(of(&doc, "plain")["extensions"].is_null());
    let (_, back) = glb("d", json!([{"op":"scene.import","data_base64":data}]));
    assert_eq!(of(&back, "paint"), paint);
}

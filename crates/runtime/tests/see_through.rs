//! See-through materials and fading nodes through the public request API: what is accepted, and
//! what files keep.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

#[test]
fn files_keep_what_shows_through() {
    let rt = Runtime::new(Config::default());
    let made = run(
        &rt,
        "a",
        json!([
            {"op":"mesh.box","id":"b","size":[1,2,0.5]},
            {"op":"material.create","id":"film","base_color":[0.2,0.4,0.6,1],"opacity":0.4},
            {"op":"material.create","id":"juice","transmission":1,"roughness":0,"base_color":[1,1,1,1],
             "attenuation_color":[0.9,0.4,0.1],"attenuation_distance":0.2},
            {"op":"material.nodes","id":"soft","base_color":"vec3(1,0,0)","alpha":"uv.x","alpha_blend":true,"size":64},
            {"op":"node.create","id":"x","mesh":"b","material":"film"},
            {"op":"node.create","id":"y","mesh":"b","material":"juice"},
            {"op":"node.create","id":"z","mesh":"b","material":"soft"},
            {"op":"node.fade","node":"x","keys":[[0,0],[30,1]]}
        ]),
        json!([]),
    );
    assert_eq!(made["ok"], true, "{made}");
    for format in ["glb", "fbx", "usdz"] {
        let v = run(
            &rt,
            "a",
            json!([]),
            json!([{"kind":"export","format":format,"inline":true}]),
        );
        let warned = v["warnings"].to_string() + &v["outputs"][0]["warnings"].to_string();
        assert!(warned.contains("fade"), "{format}: {warned}");
        let data = &v["outputs"][0]["artifacts"][0]["data_base64"];
        let back = run(
            &rt,
            format,
            json!([{"op":"scene.import","format":format,"data_base64":data}]),
            json!([{"kind":"export","format":"glb","inline":true}]),
        );
        assert_eq!(back["ok"], true, "{format}: {back}");
        let glb = back["outputs"][0]["artifacts"][0]["data_base64"]
            .as_str()
            .unwrap();
        let glb = bytes_of(glb);
        let size = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&glb[20..20 + size]).unwrap();
        let named = |n: &str| {
            let all = doc["materials"].as_array().unwrap();
            all.iter().find(|m| m["name"] == n).unwrap().clone()
        };
        let film = named("film");
        let alpha = film["pbrMetallicRoughness"]["baseColorFactor"][3]
            .as_f64()
            .unwrap();
        assert!((alpha - 0.4).abs() < 1e-3, "{format}: {film}");
        assert_eq!(film["alphaMode"], "BLEND", "{format}");
        assert!(
            film["extensions"]["KHR_materials_transmission"].is_null(),
            "{format}"
        );
        let juice = named("juice");
        assert_eq!(
            juice["extensions"]["KHR_materials_transmission"]["transmissionFactor"],
            1.0
        );
        if format == "glb" {
            let deep = &juice["extensions"]["KHR_materials_volume"];
            assert_eq!(deep["attenuationColor"], json!([0.9, 0.4, 0.1]));
            assert_eq!(deep["attenuationDistance"], 0.2);
            assert_eq!(deep["thicknessFactor"], 0.5);
        }
        if format != "fbx" {
            assert_eq!(named("soft")["alphaMode"], "BLEND", "{format}");
        }
    }
}

fn bytes_of(text: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap()
}

#[test]
fn mistakes_are_named() {
    let rt = Runtime::new(Config::default());
    let base = json!([{"op":"mesh.box","id":"b","size":[1,1,1]},{"op":"node.create","id":"n","mesh":"b"},
        {"op":"material.create","id":"m"}]);
    assert_eq!(run(&rt, "s", base, json!([]))["ok"], true);
    for (op, path) in [
        (json!({"op":"node.fade","node":"n"}), "/ops/0/keys"),
        (
            json!({"op":"node.fade","node":"n","opacity":1.5}),
            "/ops/0/opacity",
        ),
        (
            json!({"op":"node.fade","node":"n","keys":[[0,1],[5,-1]]}),
            "/ops/0/keys/1/1",
        ),
        (
            json!({"op":"node.fade","node":"n","keys":[[5,1],[5,0]]}),
            "/ops/0/keys/1/0",
        ),
        (
            json!({"op":"node.fade","node":"n","keys":[[0,1]],"interpolation":"slerp"}),
            "/ops/0/interpolation",
        ),
        (
            json!({"op":"node.fade","node":"m","opacity":0.5}),
            "/ops/0/node",
        ),
        (
            json!({"op":"material.update","id":"m","opacity":2}),
            "/ops/0/opacity",
        ),
        (
            json!({"op":"material.update","id":"m","alpha_blend":true,"alpha_cutoff":0.5}),
            "/ops/0/alpha_cutoff",
        ),
        (
            json!({"op":"material.update","id":"m","attenuation_distance":0}),
            "/ops/0/attenuation_distance",
        ),
        (
            json!({"op":"material.update","id":"m","attenuation_color":[1,2,0]}),
            "/ops/0/attenuation_color/1",
        ),
    ] {
        let v = run(&rt, "s", json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{op}");
        assert_eq!(v["error"]["path"], path, "{v}");
    }
    // Nothing would show: said, not refused.
    let v = run(
        &rt,
        "s",
        json!([{"op":"material.nodes","id":"g","alpha":"0*uv.x","alpha_blend":true,"size":64}]),
        json!([]),
    );
    assert!(
        v["warnings"][0]
            .as_str()
            .unwrap()
            .contains("nothing will show"),
        "{v}"
    );
}

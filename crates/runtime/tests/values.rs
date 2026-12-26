//! Lights and materials that change over time, and motion that eases.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn good(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let v = ask(rt, scene, ops, outputs);
    assert_eq!(v["ok"], true, "{v}");
    for o in v["outputs"].as_array().unwrap() {
        assert_eq!(o["ok"], true, "{o}");
    }
    v
}

fn new() -> Runtime {
    Runtime::new(Config::default())
}

fn at(rt: &Runtime, scene: &str, frame: i64) -> Value {
    let out = json!([{"kind":"inspect","frame":frame}]);
    good(rt, scene, json!([]), out)["outputs"][0]["inspect"].clone()
}

fn near(v: &Value, want: &[f64]) {
    let v: Vec<f64> = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(v.len(), want.len(), "{v:?} {want:?}");
    let off = |(a, b): (&f64, &f64)| (a - b).abs() <= 1e-3 * (1.0 + b.abs());
    assert!(v.iter().zip(want).all(off), "{v:?} {want:?}");
}

fn ops() -> Value {
    json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"material.create","id":"m","base_color":[1,0,0,1]},
        {"op":"node.create","id":"box","mesh":"b","material":"m"},
        {"op":"light.point","id":"lamp","position":[0,3,0],"lumens":100},
        {"op":"light.spot","id":"spot","position":[0,4,0],"direction":[0,-1,0],"lumens":100,"angle_deg":40},
        {"op":"light.sun","id":"sun","elevation_deg":40,"azimuth_deg":90},
        {"op":"value.animate","id":"lamp","keys":{"lumens":[[0,100],[10,300]],"position":[[0,[0,3,0]],[10,[2,3,0]]]}},
        {"op":"value.animate","id":"spot","keys":{"direction":[[0,[0,-1,0]],[10,[1,-1,0]]],"color":[[0,[1,1,1]],[10,[1,0,0]]]}},
        {"op":"value.animate","id":"sun","keys":{"elevation_deg":[[0,40],[10,140]]}},
        {"op":"value.animate","id":"m","keys":{"base_color":[[0,[1,0,0]],[10,[0,0,1]]],"emissive":[[0,0],[10,[8,4,0]]],"opacity":[[0,1],[10,0.5]]}}])
}

#[test]
fn values_lie_between_their_keys_and_outputs_say_so() {
    let rt = new();
    good(&rt, "s", ops(), json!([]));
    let v = at(&rt, "s", 5);
    near(&v["values"]["lamp"]["lumens"], &[200.0]);
    near(&v["values"]["m"]["base_color"], &[0.5, 0.0, 0.5]);
    near(&v["values"]["sun"]["elevation_deg"], &[90.0]);
    let light = |v: &Value, id: &str| {
        let all = v["lights"].as_array().unwrap();
        all.iter().find(|l| l["id"] == id).unwrap().clone()
    };
    near(&light(&v, "lamp")["position"], &[1.0, 3.0, 0.0]);
    near(&light(&v, "sun")["direction"], &[0.0, -1.0, 0.0]);
    // Past the top it goes down on the other side.
    let late = light(&at(&rt, "s", 10), "sun");
    let (y, x) = 40.0_f64.to_radians().sin_cos();
    near(&late["direction"], &[x, -y, 0.0]);
    // At rest nothing changes.
    let v = good(&rt, "s", json!([]), json!([{"kind":"inspect"}]));
    assert!(v["outputs"][0]["inspect"]["values"].is_null(), "{v}");
}

#[test]
fn keys_are_replaced_deleted_and_go_with_what_they_change() {
    let rt = new();
    good(&rt, "s", ops(), json!([]));
    let gone = json!([{"op":"value.animate","id":"lamp","keys":{"position":[]}}]);
    let v = good(&rt, "s", gone, json!([]));
    assert_eq!(v["updated"], json!(["lamp"]), "{v}");
    let now = at(&rt, "s", 10);
    assert_eq!(now["values"]["lamp"], json!({"lumens":[300.0]}));
    // Made anew, a lamp stands still again.
    let anew = json!([{"op":"light.point","id":"lamp","position":[0,3,0],"lumens":100}]);
    good(&rt, "s", anew, json!([]));
    assert!(at(&rt, "s", 10)["values"]["lamp"].is_null());
    good(&rt, "s", json!([{"op":"history.undo"}]), json!([]));
    assert_eq!(at(&rt, "s", 10)["values"]["lamp"]["lumens"], json!([300.0]));
}

#[test]
fn wavering_stays_around_its_value_and_rounds_repeat() {
    let rt = new();
    good(&rt, "s", ops(), json!([]));
    let ops = json!([
        {"op":"value.animate","id":"lamp","flicker":{"to":90,"amount":0.4}},
        {"op":"value.animate","id":"spot","keys":{"lumens":[[0,0],[10,100]]},"repeat":3}]);
    good(&rt, "s", ops, json!([]));
    let lamp = |f| {
        at(&rt, "s", f)["values"]["lamp"]["lumens"][0]
            .as_f64()
            .unwrap()
    };
    let all: Vec<f64> = (0..=90).step_by(3).map(lamp).collect();
    let (low, high) = all
        .iter()
        .fold((f64::MAX, 0.0_f64), |(a, b), v| (a.min(*v), b.max(*v)));
    assert!(low >= 59.9 && high <= 140.1, "{all:?}");
    assert!(high - low > 25.0, "{all:?}");
    for f in [5, 15, 25] {
        near(&at(&rt, "s", f)["values"]["spot"]["lumens"], &[50.0]);
    }
    near(&at(&rt, "s", 40)["values"]["spot"]["lumens"], &[100.0]);
}

#[test]
fn mistakes_are_named_and_nothing_is_changed() {
    let rt = new();
    good(&rt, "s", ops(), json!([]));
    for (op, code) in [
        (
            json!({"id":"lamp","keys":{"brightness":[[0,1]]}}),
            "INVALID_VALUE",
        ),
        (
            json!({"id":"lamp","keys":{"lumens":[[0,-1]]}}),
            "INVALID_VALUE",
        ),
        (
            json!({"id":"lamp","keys":{"color":[[0,[1,1]]]}}),
            "INVALID_VALUE",
        ),
        (json!({"id":"box","keys":{"lumens":[[0,1]]}}), "WRONG_KIND"),
        (json!({"id":"lmap","keys":{"lumens":[[0,1]]}}), "UNKNOWN_ID"),
    ] {
        let mut op = op;
        op["op"] = json!("value.animate");
        let v = ask(&rt, "s", json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{v}");
        assert_eq!(v["error"]["code"], code, "{v}");
        assert_eq!(v["error"]["op_index"], 0, "{v}");
    }
    assert_eq!(at(&rt, "s", 10)["values"]["lamp"]["lumens"], json!([300.0]));
}

/// A box that goes one metre between frames 0 and 20.
fn moved(way: &str, frame: i64) -> f64 {
    let rt = new();
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},{"op":"node.create","id":"box","mesh":"b"},
        {"op":"track.set","node":"box","path":"translation","ease":way,"keys":[[0,[0,0,0]],[20,[1,0,0]]]}]);
    good(&rt, "s", ops, json!([]));
    let v = at(&rt, "s", frame);
    v["nodes"][0]["world_translation"][0]
        .as_f64()
        .or_else(|| v["nodes"][0]["world_matrix"][12].as_f64())
        .or_else(|| {
            let b = &v["nodes"][0]["world_bounds"];
            Some(b["min"][0].as_f64()? + 0.5)
        })
        .unwrap_or_else(|| panic!("{v}"))
}

#[test]
fn motion_eases_the_way_it_is_told() {
    for way in ["smooth", "ease_in_out", "bounce", "elastic", "overshoot"] {
        assert!(moved(way, 0).abs() < 1e-9, "{way}");
        assert!((moved(way, 20) - 1.0).abs() < 1e-9, "{way}");
    }
    assert!(moved("ease_in", 5) < 0.2 && moved("ease_out", 5) > 0.3);
    assert!((moved("smooth", 10) - 0.5).abs() < 1e-3);
    let past = |way| (0..20).map(|f| moved(way, f)).fold(0.0, f64::max);
    assert!(past("overshoot") > 1.03 && past("elastic") > 1.1);
    assert!(past("bounce") <= 1.0 + 1e-9);
}

fn file(rt: &Runtime, scene: &str, format: &str) -> (Vec<u8>, Value) {
    let out = json!([{"kind":"export","format":format,"inline":true}]);
    let v = good(rt, scene, json!([]), out);
    let o = v["outputs"][0].clone();
    let data = o["artifacts"][0]["data_base64"].as_str().unwrap();
    let data = base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap();
    (data, o["warnings"].clone())
}

#[test]
fn a_file_brings_the_changes_back() {
    let rt = new();
    good(&rt, "s", ops(), json!([]));
    let (glb, warnings) = file(&rt, "s", "glb");
    assert!(warnings.is_null(), "{warnings}");
    let data = base64::engine::general_purpose::STANDARD.encode(&glb);
    let op =
        json!({"op":"scene.import","format":"glb","data_base64":data,"lights_and_cameras":true});
    good(&rt, "back", json!([op]), json!([]));
    for f in [0, 3, 5, 10] {
        let (a, b) = (at(&rt, "s", f), at(&rt, "back", f));
        for (id, field) in [
            ("lamp", "lumens"),
            ("lamp", "position"),
            ("spot", "color"),
            ("m", "emissive"),
        ] {
            let want: Vec<f64> = serde_json::from_value(a["values"][id][field].clone()).unwrap();
            assert!(
                b["values"][id][field].is_array(),
                "{id}.{field} at {f}: {b}"
            );
            near(&b["values"][id][field], &want);
        }
        let color = |v: &Value| -> Vec<f64> {
            serde_json::from_value(v["values"]["m"]["base_color"].clone()).unwrap()
        };
        let mut want = color(&a);
        want.push(1.0 - 0.05 * f as f64);
        near(&b["values"]["m"]["base_color"], &want);
        for (x, y) in a["lights"]
            .as_array()
            .unwrap()
            .iter()
            .zip(b["lights"].as_array().unwrap())
        {
            assert_eq!(x["id"], y["id"]);
            if !x["direction"].is_null() {
                let want: Vec<f64> = serde_json::from_value(x["direction"].clone()).unwrap();
                near(&y["direction"], &want);
            }
        }
    }
}

#[test]
fn other_files_have_the_changes_over_time_too() {
    let rt = new();
    good(&rt, "s", ops(), json!([]));
    let (usda, _) = file(&rt, "s", "usda");
    let text = String::from_utf8_lossy(&usda).into_owned();
    for name in [
        "inputs:intensity.timeSamples",
        "inputs:color.timeSamples",
        "inputs:diffuseColor.timeSamples",
        "inputs:emissiveColor.timeSamples",
        "inputs:opacity.timeSamples",
    ] {
        assert!(text.contains(name), "{name}");
    }
    let (fbx, _) = file(&rt, "s", "fbx");
    let has = |s: &str| fbx.windows(s.len()).any(|w| w == s.as_bytes());
    for name in ["d|Intensity", "d|EmissiveFactor", "d|TransparencyFactor"] {
        assert!(has(name), "{name}");
    }
    // What a file cannot tell is said.
    let more = json!([{"op":"value.animate","id":"m","keys":{"coat":[[0,0],[9,1]]}}]);
    good(&rt, "s", more, json!([]));
    let (_, warnings) = file(&rt, "s", "glb");
    assert!(warnings.to_string().contains("m.coat"), "{warnings}");
}

#[test]
fn a_spot_can_be_turned_towards_places() {
    let rt = new();
    let spot = json!({"op":"light.spot","id":"spot","position":[0,4,0],"direction":[0,-1,0],"lumens":100,"angle_deg":40});
    let keys =
        json!({"op":"value.animate","id":"spot","keys":{"target":[[0,[0,0,0]],[10,[4,0,0]]]}});
    good(&rt, "s", json!([spot, keys]), json!([]));
    let half = 0.5f64.sqrt();
    let turned = |f: i64| -> Vec<f64> {
        let v = at(&rt, "s", f)["values"]["spot"]["direction"].clone();
        let v: Vec<f64> = serde_json::from_value(v).unwrap();
        let long = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        v.iter().map(|x| x / long).collect()
    };
    near(&json!(turned(0)), &[0.0, -1.0, 0.0]);
    near(&json!(turned(10)), &[half, -half, 0.0]);
    let bad = json!([{"op":"value.animate","id":"spot","keys":{"target":[[0,[0,4,0]]]}}]);
    let v = ask(&rt, "s", bad, json!([]));
    assert_eq!(v["ok"], false, "{v}");
}

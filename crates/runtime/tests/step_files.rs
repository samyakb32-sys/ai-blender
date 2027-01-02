//! STEP files of other programs, and our own read back: the same size, closed, in place.

use base64::Engine;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("engine3d_step_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(dir: &Path, ops: Value, outputs: Value) -> Value {
    let rt = Runtime::new(Config {
        asset_root: Some(dir.to_path_buf()),
        ..Config::default()
    });
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn nums(v: &Value) -> Vec<f64> {
    (v.as_array().unwrap().iter())
        .map(|x| x.as_f64().unwrap())
        .collect()
}

/// Sends each thing out as STEP and reads it again. What was round is now measured on the true
/// surface, so it may be a little larger, never another shape.
fn there_and_back(name: &str, ops: &Value, ids: &[&str], slack: f64) {
    let dir = folder(name);
    for id in ids {
        let out = json!([
            {"kind":"inspect","nodes":[id]},
            {"kind":"export","format":"step","nodes":[id],"inline":true}]);
        let v = run(&dir, ops.clone(), out);
        assert!(v["error"].is_null(), "{id}: {}", v["error"]);
        let was = &v["outputs"][0]["inspect"]["nodes"][0];
        let data = v["outputs"][1]["artifacts"][0]["data_base64"].as_str();
        let data = data.unwrap_or_else(|| panic!("{}", v["outputs"][1]));
        let data = base64::engine::general_purpose::STANDARD.decode(data);
        std::fs::write(dir.join("it.step"), data.unwrap()).unwrap();
        let v = run(
            &dir,
            json!([
                {"op":"mesh.import","id":"m","path":"it.step"},
                {"op":"node.create","id":"n","mesh":"m"}]),
            json!([{"kind":"inspect","nodes":["n"]}]),
        );
        assert!(v["error"].is_null(), "{id}: {}", v["error"]);
        let is = &v["outputs"][0]["inspect"]["nodes"][0];
        assert_eq!(is["topology"]["closed_manifold"], true, "{id}: {is}");
        assert_eq!(is["topology"]["genus"], was["topology"]["genus"], "{id}");
        let (a, b) = (&was["topology"]["volume"], &is["topology"]["volume"]);
        let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
        assert!((b / a - 1.0).abs() < slack, "{id}: {a} became {b}");
        let size = nums(&was["world_bounds"]["max"])[1].max(0.01);
        for end in ["min", "max"] {
            let (a, b) = (
                nums(&was["world_bounds"][end]),
                nums(&is["world_bounds"][end]),
            );
            for (x, y) in a.iter().zip(&b) {
                assert!((x - y).abs() < size * 5e-3, "{id}: {a:?} became {b:?}");
            }
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn parts_come_back_as_they_went() {
    let first = include_str!("../../../examples/parts.jsonl").lines().next();
    let all: Value = serde_json::from_str(first.unwrap()).unwrap();
    let ops: Vec<Value> = (all["ops"].as_array().unwrap().iter())
        .filter(|o| o["op"] == "part.create")
        .cloned()
        .collect();
    let ids: Vec<&str> = ops.iter().map(|o| o["id"].as_str().unwrap()).collect();
    there_and_back("parts", &json!(ops), &ids, 0.005);
}

#[test]
fn plain_bodies_come_back_as_they_went() {
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[0.1,0.02,0.06]},
        {"op":"mesh.bevel","id":"r2","source":"b","edges":{"parallel":"y"},"width":0.008,"segments":2},
        {"op":"mesh.bevel","id":"r3","source":"b","edges":{"parallel":"y"},"width":0.008,"segments":3},
        {"op":"mesh.bevel","id":"r8","source":"b","edges":"all","width":0.004,"segments":8},
        {"op":"mesh.cylinder","id":"c","radius":0.02,"height":0.05,"segments":96},
        {"op":"mesh.cylinder","id":"k","radius":0.02,"top_radius":0.01,"height":0.05,"segments":96},
        {"op":"mesh.sphere","id":"s","radius":0.03,"segments":96,"rings":48},
        {"op":"mesh.torus","id":"t","radius":0.03,"tube":0.01,"segments":96,"sides":48},
        {"op":"mesh.boolean","id":"d","operation":"difference","base":"s","tools":[{"mesh":"c"}]},
        {"op":"node.create","id":"box","mesh":"b","translation":[0.1,0.2,0.3],"rotation_euler_deg":[20,30,40]},
        {"op":"node.create","id":"two","mesh":"r2"},
        {"op":"node.create","id":"three","mesh":"r3"},
        {"op":"node.create","id":"all","mesh":"r8"},
        {"op":"node.create","id":"rod","mesh":"c"},
        {"op":"node.create","id":"cone","mesh":"k"},
        {"op":"node.create","id":"ball","mesh":"s"},
        {"op":"node.create","id":"ring","mesh":"t"},
        {"op":"node.create","id":"bored","mesh":"d"}]);
    let ids = [
        "box", "two", "three", "all", "rod", "cone", "ball", "ring", "bored",
    ];
    there_and_back("plain", &ops, &ids, 0.006);
}

/// A file as a CAD program writes it: five products, one of them placed four times.
#[test]
fn an_assembly_keeps_names_places_and_colours() {
    let dir = folder("group");
    std::fs::write(
        dir.join("group.step"),
        include_str!("../../../examples/assets/bearing.step"),
    )
    .unwrap();
    let v = run(
        &dir,
        json!([{"op":"scene.import","path":"group.step"}]),
        json!([{"kind":"inspect"}]),
    );
    assert!(v["error"].is_null(), "{}", v["error"]);
    assert_eq!(v["warnings"], json!([]));
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let get = |id: &str| {
        let n = nodes.iter().find(|n| n["id"] == id);
        n.unwrap_or_else(|| panic!("no {id}"))
    };
    assert_eq!(nodes.len(), 9);
    assert!((nodes.iter().skip(1)).all(|n| n["parent"] == "Bearing block"));
    // Its volume, as the program that made it says, in cubic millimetres.
    for (id, size) in [
        ("Housing", 75382.03),
        ("Bush", 10254.16),
        ("Shaft", 27756.89),
        ("Knob", 9698.1),
        ("Bolt M6", 930.97),
    ] {
        let t = &get(id)["topology"];
        assert_eq!(t["closed_manifold"], true, "{id}");
        let is = t["volume"].as_f64().unwrap() * 1e9;
        assert!((is / size - 1.0).abs() < 0.005, "{id}: {is}");
    }
    // One bolt, used four times; the front of the housing has a colour of its own.
    assert_eq!(get("Bolt M6")["mesh"], get("Bolt M6_4")["mesh"]);
    let low = nums(&get("Bolt M6_4")["world_bounds"]["min"]);
    for (a, b) in low.iter().zip([0.0315, -0.005, -0.0165]) {
        assert!((a - b).abs() < 1e-6, "{low:?}");
    }
    let (body, front) = (
        &get("Housing")["material"],
        &get("Housing")["materials"]["color_1"],
    );
    assert!(front.is_string() && front != body, "{front} on {body}");
    std::fs::remove_dir_all(dir).unwrap();
}

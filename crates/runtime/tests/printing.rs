//! STL, 3MF, OBJ and PLY: one moment as plain shapes, and what a printer needs.

use base64::Engine;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(ops: Value, outputs: Value) -> Value {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn bytes(v: &Value, output: usize, file: usize) -> Vec<u8> {
    let data = &v["outputs"][output]["artifacts"][file]["data_base64"];
    let data = data
        .as_str()
        .unwrap_or_else(|| panic!("{}", v["outputs"][output]));
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap()
}

/// A red box of 2 x 1 x 0.5 m that goes up by 3 m in 30 frames, and a sheet.
fn ops() -> Value {
    json!([
        {"op":"mesh.box","id":"b","size":[2,1,0.5]},
        {"op":"material.create","id":"red","base_color":[1,0,0,1]},
        {"op":"node.create","id":"box","mesh":"b","material":"red","translation":[5,0.5,0]},
        {"op":"track.set","node":"box","path":"translation","keys":[[0,[5,0.5,0]],[30,[5,3.5,0]]]},
        {"op":"mesh.plane","id":"p","size":[1,1]},
        {"op":"node.create","id":"sheet","mesh":"p","translation":[5,2,0]}])
}

#[test]
fn a_printer_gets_millimetres_that_stand_on_the_plate() {
    let v = run(
        ops(),
        json!([{"kind":"export","format":"stl","nodes":["box"],"frame":30,"size_mm":80,"inline":true}]),
    );
    let out = &v["outputs"][0];
    assert_eq!(
        out["shape"],
        json!({"size_mm":[80.0,20.0,40.0],"triangles":12,"closed":true,"volume_cm3":64.0}),
        "{out}"
    );
    assert!(out.get("warnings").is_none(), "{out}");
    let stl = bytes(&v, 0, 0);
    assert_eq!(stl.len(), 84 + 12 * 50);
    let f = |o: usize| f32::from_le_bytes(stl[o..o + 4].try_into().unwrap());
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for t in 0..12 {
        for c in 0..3 {
            for k in 0..3 {
                let x = f(84 + t * 50 + 12 + c * 12 + k * 4);
                (lo[k], hi[k]) = (lo[k].min(x), hi[k].max(x));
            }
        }
    }
    // Z up, in the middle of the plate.
    assert_eq!((lo, hi), ([-40.0, -10.0, 0.0], [40.0, 10.0, 40.0]));

    // Read back at its scale it is the same box.
    let data = base64::engine::general_purpose::STANDARD.encode(&stl);
    let v = run(
        json!([{"op":"mesh.import","id":"i","format":"stl","scale":0.025,"up":"z","data_base64":data},{"op":"node.create","id":"n","mesh":"i"}]),
        json!([{"kind":"inspect"}]),
    );
    let b = &v["outputs"][0]["inspect"]["nodes"][0]["world_bounds"];
    let near = |a: &Value, b: [f64; 3]| {
        (0..3).all(|k| (a[k].as_f64().unwrap_or(f64::NAN) - b[k]).abs() < 1e-6)
    };
    assert!(
        near(&b["min"], [-1.0, 0.0, -0.25]) && near(&b["max"], [1.0, 1.0, 0.25]),
        "{b}"
    );
}

#[test]
fn what_is_open_is_named_and_solid_closes_it() {
    let one = |solid: bool| json!({"kind":"export","format":"3mf","size_mm":100,"solid":solid,"inline":true});
    let v = run(ops(), json!([one(false), one(true)]));
    let (loose, solid) = (&v["outputs"][0], &v["outputs"][1]);
    assert_eq!(loose["shape"]["closed"], false, "{loose}");
    let told = loose["warnings"].to_string();
    assert!(told.contains("sheet") && !told.contains("box"), "{told}");
    assert_eq!(solid["shape"]["closed"], true);
    assert!(solid["shape"]["volume_cm3"].as_f64().unwrap() > 100.0);
    // Both parts, with their colours.
    let text = String::from_utf8_lossy(&bytes(&v, 0, 0)).into_owned();
    assert!(text.starts_with("PK"));
    for has in [
        "unit=\"millimeter\"",
        "name=\"box\"",
        "name=\"sheet\"",
        "displaycolor=\"#FF0000\"",
    ] {
        assert!(text.contains(has), "{has}");
    }
}

#[test]
fn other_programs_get_metres_and_colours() {
    let v = run(
        ops(),
        json!([{"kind":"export","format":"obj","nodes":["box"],"inline":true},{"kind":"export","format":"ply","nodes":["box"],"inline":true}]),
    );
    let obj = String::from_utf8(bytes(&v, 0, 0)).unwrap();
    assert!(obj.contains("v 4.000000 0.000000 "), "{obj}");
    assert!(obj.contains("mtllib scene.mtl") && obj.contains("usemtl red"));
    assert_eq!(obj.lines().filter(|l| l.starts_with("f ")).count(), 6);
    let mtl = String::from_utf8(bytes(&v, 0, 1)).unwrap();
    assert!(mtl.contains("newmtl red\nKd 1.0000 0.0000 0.0000"), "{mtl}");
    let ply = bytes(&v, 1, 0);
    let head = String::from_utf8_lossy(&ply[..200]).into_owned();
    assert!(head.contains("element vertex 8"), "{head}");
    // Eight points of 15 bytes, twelve triangles of 13.
    let end = ply.windows(11).position(|w| w == b"end_header\n").unwrap() + 11;
    assert_eq!(ply.len() - end, 8 * 15 + 12 * 13);
    assert_eq!(&ply[end + 12..end + 15], [255, 0, 0]);
}

#[test]
fn a_bent_skin_is_written_as_it_stands() {
    let v = run(
        json!([{"op":"character.create","id":"mia","seed":4},{"op":"character.move","character":"mia","steps":[{"kind":"sit","seconds":2}]}]),
        json!([{"kind":"export","format":"stl","frame":0},{"kind":"export","format":"stl","frame":59}]),
    );
    let high = |k: usize| v["outputs"][k]["shape"]["size_mm"][2].as_f64().unwrap();
    assert!(high(0) > high(1) + 200.0, "{} {}", high(0), high(1));
}

#[test]
fn wrong_wishes_are_named() {
    for (more, at) in [
        (json!({"format":"stl","size_mm":0}), "size_mm"),
        (json!({"format":"stl","detail":100}), "detail"),
        (json!({"format":"stl","solid":true,"detail":2}), "detail"),
        (json!({"format":"ply","nodes":["box","who"]}), "nodes/1"),
        (json!({"format":"ply","nodes":[]}), "nodes"),
        (json!({"format":"obj","sidecar":true}), "sidecar"),
        (json!({"format":"obj","animation":true}), "animation"),
        (json!({"format":"glb","size_mm":100}), "size_mm"),
        (json!({"format":"fbx","solid":true}), "solid"),
    ] {
        let mut out = more.clone();
        out["kind"] = json!("export");
        let v = run(ops(), json!([out]));
        let path = &v["outputs"][0]["error"]["path"];
        assert_eq!(path, &json!(format!("/outputs/0/{at}")), "{more}: {v}");
    }
}

#[test]
fn ply_and_3mf_come_back_as_they_went_out() {
    let out = |f: &str| json!({"kind":"export","format":f,"nodes":["box"],"inline":true});
    let v = run(ops(), json!([out("ply"), out("3mf")]));
    let data = |i: usize| v["outputs"][i]["artifacts"][0]["data_base64"].clone();
    let v = run(
        json!([
            {"op":"mesh.import","id":"scan","format":"ply","data_base64":data(0)},
            {"op":"mesh.import","id":"print","format":"3mf","data_base64":data(1)},
            {"op":"material.create","id":"white","base_color":[1,1,1,1]},
            {"op":"node.create","id":"a","mesh":"scan","material":"white"},
            {"op":"node.create","id":"b","mesh":"print","material":"white"}]),
        json!([{"kind":"inspect"},{"kind":"export","format":"ply","inline":true}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["warnings"].as_array().is_none_or(Vec::is_empty), "{v}");
    for n in [0, 1] {
        let n = &v["outputs"][0]["inspect"]["nodes"][n];
        let (min, max) = (&n["world_bounds"]["min"], &n["world_bounds"]["max"]);
        for (k, size) in [2.0, 1.0, 0.5].into_iter().enumerate() {
            let got = max[k].as_f64().unwrap() - min[k].as_f64().unwrap();
            assert!((got - size).abs() < 1e-6, "{n}");
        }
        assert!((min[1].as_f64().unwrap()).abs() < 1e-6, "{n}");
        assert!((n["topology"]["volume"].as_f64().unwrap() - 1.0).abs() < 1e-6);
    }
    // Both are red still: the colour is in the points.
    let ply = bytes(&v, 1, 0);
    let from = ply.windows(11).position(|w| w == b"end_header\n").unwrap() + 11;
    for i in 0..16 {
        assert_eq!(ply[from + i * 15 + 12..from + i * 15 + 15], [255, 0, 0]);
    }
}

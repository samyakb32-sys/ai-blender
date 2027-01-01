//! `mesh.loft` through the public request API.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let all = json!({"version":1,"scene":"s","ops":ops,"outputs":outputs});
    serde_json::to_value(rt.apply_value(all)).unwrap()
}

#[test]
fn a_bottle_stands_in_the_scene_with_its_parts_named() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([
            {"op":"material.create","id":"cap"},
            {"op":"mesh.loft","id":"m","sections":[
                {"at":[0,0,0],"size":[0.3,0.2],"round":0.5},
                {"at":[0,0.5,0],"size":[0.3,0.2],"round":0.5},
                {"at":[0,0.8,0],"size":0.1}]},
            {"op":"node.create","id":"bottle","mesh":"m","material":"cap","materials":{"end":"cap"}}
        ]),
        json!([{"kind":"inspect","nodes":["bottle"]}, {"kind":"check"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["warnings"], json!([]));
    let bounds = &v["outputs"][0]["inspect"]["nodes"][0]["world_bounds"];
    for (k, want) in [("min", [-0.15, 0.0, -0.1]), ("max", [0.15, 0.8, 0.1])] {
        for (i, w) in want.iter().enumerate() {
            let got = bounds[k][i].as_f64().unwrap();
            assert!((got - w).abs() < 1e-6, "{k} {i}: {bounds}");
        }
    }
    assert_eq!(v["outputs"][1]["check"]["issues"], json!([]), "{v}");
}

#[test]
fn a_tight_bend_is_told() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([{"op":"mesh.loft","id":"m","sections":[
            {"at":[0,0,0],"size":1}, {"at":[1,0,0],"size":1}, {"at":[1,0,0.3],"size":1}]}]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["warnings"][0]
        .as_str()
        .unwrap()
        .contains("folds into itself"));
}

#[test]
fn mistakes_name_the_section() {
    let rt = Runtime::new(Config::default());
    let a = json!({"at":[0,0,0],"size":1});
    let b = json!({"at":[0,1,0],"size":1});
    let tip = json!({"at":[0,2,0],"size":0});
    for (more, sections, path) in [
        (json!({}), json!([a]), "sections"),
        (json!({}), json!([a, {"at":[0,1,0]}]), "sections/1"),
        (
            json!({}),
            json!([a, {"at":[0,1,0],"size":1,"outline":[[0,0],[1,0],[0,1]]}]),
            "sections/1",
        ),
        (
            json!({}),
            json!([a, {"at":[0,1,0],"size":[1,-1]}]),
            "sections/1/size",
        ),
        (
            json!({}),
            json!([a, {"at":[0,1,0],"size":1,"round":2}]),
            "sections/1/round",
        ),
        (
            json!({}),
            json!([a, {"at":[0,1,0],"outline":[[0,0],[1,1],[1,0],[0,1]]}]),
            "sections/1/outline",
        ),
        (json!({}), json!([a, a]), "sections/0/at"),
        (json!({"facing":[0,1,0]}), json!([a, a]), "sections/1"),
        (
            json!({"closed":true}),
            json!([a, b, tip]),
            "sections/2/size",
        ),
        (
            json!({"closed":true,"end":"round"}),
            json!([a, b, {"at":[1,1,0],"size":1}]),
            "end",
        ),
        (json!({"sheet":true}), json!([a, b]), "sections/0/size"),
        (json!({"up":[0,1,0]}), json!([a, b]), "up"),
        (json!({"steps":0}), json!([a, b]), "steps"),
        (json!({"sides":4}), json!([a, b]), "sides"),
    ] {
        let mut op = json!({"op":"mesh.loft","id":"m","sections":sections});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(
            v["error"]["path"],
            json!(format!("/ops/0/{path}")),
            "{op}: {v}"
        );
    }
}

//! Things that stand on the ground, whatever it is like.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn send(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(r).unwrap()
}

/// A slope that rises half a metre with every metre towards +X, 0 at x = 0, and a table on it.
fn slope() -> Runtime {
    let rt = Runtime::new(Config::default());
    let r = send(
        &rt,
        json!([
            {"op":"mesh.polygons","id":"m","vertices":[[-20,-10,-20],[-20,-10,20],[20,10,20],[20,10,-20]],
             "faces":[[0,1,2,3]]},
            {"op":"node.create","id":"hill","mesh":"m"},
            {"op":"mesh.box","id":"cube","size":[1,1,1]},
            {"op":"mesh.box","id":"slab","size":[2,0.1,2]},
            {"op":"node.create","id":"table","mesh":"slab","translation":[0,30,0]}
        ]),
        json!([]),
    );
    assert_eq!(r["ok"], true, "{r}");
    rt
}

fn node(r: &Value, id: &str) -> Value {
    let all = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    all.iter().find(|n| n["id"] == id).unwrap().clone()
}

fn low(r: &Value, id: &str) -> f64 {
    node(r, id)["world_bounds"]["min"][1].as_f64().unwrap()
}

#[test]
fn heights_are_measured_from_above() {
    let rt = slope();
    let ask = |on: Value| {
        let at = json!([[4, 0], [0.5, 0.5], [-7, 3], [99, 0]]);
        let r = send(
            &rt,
            json!([]),
            json!([{"kind":"inspect","heights":{"on":on,"at":at}}]),
        );
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["outputs"][0]["inspect"]["nodes"], json!([]));
        r["outputs"][0]["inspect"]["heights"].clone()
    };
    assert_eq!(ask(json!("hill")), json!([2.0, 0.25, -3.5, null]));
    let both = ask(json!(["hill", "table"]));
    assert_eq!(both, json!([2.0, 30.05, -3.5, null]));
    let wrong = json!([{"kind":"inspect","heights":{"on":"hil","at":[[0,0]]}}]);
    let r = send(&rt, json!([]), wrong);
    let e = &r["outputs"][0]["error"];
    assert_eq!(e["path"], "/outputs/0/heights/on", "{r}");
    assert_eq!(e["candidates"][0], "hill");
}

#[test]
fn nodes_stand_with_their_foot_on_the_ground() {
    let rt = slope();
    let r = send(
        &rt,
        json!([
            {"op":"node.create","id":"a","mesh":"cube","translation":[4,0,0],"on":"hill"},
            {"op":"node.create","id":"b","mesh":"cube","translation":[0,0.3,0],"on":["hill","table"]},
            {"op":"node.create","id":"g","translation":[2,5,0]},
            {"op":"node.create","id":"c","mesh":"cube","parent":"g","translation":[6,0,0],"on":"hill"},
            {"op":"node.create","id":"d","mesh":"cube","translation":[1,7,1]},
            {"op":"node.update","id":"d","on":"table"},
            {"op":"node.create","id":"post","mesh":"cube","scale":[0.1,1,0.1]},
            {"op":"node.pattern","id":"post","on":"hill",
             "pattern":{"kind":"linear","count":4,"step":[2,0,0]}}
        ]),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(r["ok"], true, "{r}");
    // The slope is lowest under their left side.
    assert!((low(&r, "a") - 1.75).abs() < 1e-6, "{r}");
    assert!((low(&r, "b") - 30.35).abs() < 1e-6);
    assert!((low(&r, "c") - 3.75).abs() < 1e-6);
    assert!((low(&r, "d") - 30.05).abs() < 1e-6);
    for (id, x) in [("post", 0.0), ("post_1", 2.0), ("post_3", 6.0)] {
        assert!((low(&r, id) - (x - 0.05) / 2.0).abs() < 1e-6, "{id}");
    }
    let bad = |op: Value, path: &str| {
        let r = send(&rt, json!([op]), json!([]));
        assert_eq!(r["error"]["path"], path, "{r}");
    };
    bad(json!({"op":"node.update","id":"g","on":"c"}), "/ops/0/on");
    bad(
        json!({"op":"node.update","id":"g","on":["hill","nix"]}),
        "/ops/0/on/1",
    );
    bad(
        json!({"op":"node.create","id":"far","translation":[500,0,0],"on":"hill"}),
        "/ops/0/on",
    );
}

#[test]
fn ready_made_things_and_cameras_stand_on_it_too() {
    let rt = slope();
    let r = send(
        &rt,
        json!([
            {"op":"model.create","id":"car","kind":"car","at":[8,0,0],"on":"hill"},
            {"op":"model.create","id":"house","kind":"house","at":[-8,0,0],"on":"hill"},
            {"op":"model.create","id":"lamp","kind":"table_lamp","at":[0.4,0,0],"on":"table","lit":true},
            {"op":"character.create","id":"mia","at":[4,0,2],"on":"hill"},
            {"op":"animal.create","id":"rex","kind":"dog","at":[6,0,2],"on":"hill"},
            {"op":"camera.look_at","id":"cam","eye":[10,1.7,5],"target":[100,2,0],"on":"hill"}
        ]),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(r["ok"], true, "{r}");
    let place = |id: &str| node(&r, id)["world_translation"][1].as_f64().unwrap();
    assert!(
        (place("mia") - 2.0).abs() < 1e-6 && (place("rex") - 3.0).abs() < 1e-6,
        "{r}"
    );
    assert!((place("lamp") - 30.05).abs() < 1e-6);
    // The car lies along the slope: 26.6 degrees.
    let q = node(&r, "car")["world_rotation"].clone();
    let q = q.as_array().unwrap().iter().map(|v| v.as_f64().unwrap());
    let q: Vec<f64> = q.collect();
    let turned = 2.0 * q[3].abs().acos().to_degrees();
    assert!((turned - 26.565).abs() < 0.1, "{turned}");
    assert!((place("car") - 4.0).abs() < 0.05);
    // The house is upright, as low as the ground gets, and says that this is no good place.
    assert!(place("house") < -5.0);
    assert!(
        r["warnings"]
            .to_string()
            .contains("the ground below 'house' rises by"),
        "{r}"
    );
    let i = &r["outputs"][0]["inspect"];
    assert!(i["cameras"].to_string().contains("6.7"), "{}", i["cameras"]);
    let light = i["lights"].to_string();
    assert!(light.contains("30."), "{light}");
}

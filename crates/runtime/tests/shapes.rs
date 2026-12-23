//! `mesh.shapes` and `shape.set`: what the shapes do to points, with skins, in GLB files
//! and back.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn ok(rt: &Runtime, scene: &str, ops: Value) -> Value {
    let v = run(rt, scene, ops, json!([]));
    assert_eq!(v["ok"], true, "{v:#}");
    v
}

fn node(rt: &Runtime, scene: &str, id: &str, frame: Option<i64>) -> Value {
    let mut out = json!({"kind":"inspect","nodes":[id]});
    if let Some(f) = frame {
        out["frame"] = json!(f);
    }
    let v = run(rt, scene, json!([]), json!([out]));
    assert_eq!(v["outputs"][0]["ok"], true, "{v:#}");
    v["outputs"][0]["inspect"]["nodes"][0].clone()
}

fn top(rt: &Runtime, scene: &str, frame: Option<i64>) -> f64 {
    let n = node(rt, scene, "face", frame);
    n["world_bounds"]["max"][1].as_f64().unwrap()
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-5, "{a} != {b}");
}

/// A sheet whose middle rises by a pull, and a second shape that swells it all.
fn face() -> Value {
    json!([
        {"op":"mesh.plane","id":"flat","size":[2,2],"divisions":8},
        {"op":"mesh.shapes","id":"skinless","source":"flat","shapes":{
            "bump":[{"at":[0,0,0],"radius":0.5,"move":[0,0.4,0]}],
            "wide":[{"at":[0,0,0],"radius":[1e6,1e6,1e6],"scale":[1.5,1,1.5]}],
            "ears":[{"at":[0.75,0,0],"radius":0.2,"move":[0.1,0.3,0],"mirror":"x"}]}},
        {"op":"node.create","id":"face","mesh":"skinless"}
    ])
}

#[test]
fn weights_and_keys_move_the_points() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "s", face());
    near(top(&rt, "s", None), 0.0);
    let names = &node(&rt, "s", "face", None)["topology"]["shapes"];
    assert_eq!(*names, json!(["bump", "ears", "wide"]));
    ok(
        &rt,
        "s",
        json!([{"op":"shape.set","node":"face","weights":{"bump":0.5}}]),
    );
    near(top(&rt, "s", None), 0.2);
    near(top(&rt, "s", Some(3)), 0.2);
    // Keys take over from the weight, and end at their last value.
    ok(
        &rt,
        "s",
        json!([{"op":"shape.set","node":"face","keys":{"bump":[[0,0],[10,1]]},"weights":{"wide":1}}]),
    );
    near(top(&rt, "s", Some(5)), 0.2);
    near(top(&rt, "s", Some(20)), 0.4);
    let n = node(&rt, "s", "face", Some(5));
    near(n["shapes"]["bump"].as_f64().unwrap(), 0.5);
    near(n["world_bounds"]["max"][0].as_f64().unwrap(), 1.5);
    // Without keys, the weight counts again; at 0 the shape is off.
    ok(
        &rt,
        "s",
        json!([{"op":"shape.set","node":"face","keys":{"bump":[]},"weights":{"bump":0,"ears":1,"wide":0}}]),
    );
    let b = node(&rt, "s", "face", Some(5))["world_bounds"].clone();
    near(b["max"][1].as_f64().unwrap(), 0.3);
    near(b["max"][0].as_f64().unwrap(), 1.0);
    ok(&rt, "s", json!([{"op":"node.delete","id":"face"}]));
}

#[test]
fn undo_takes_the_scene_back() {
    let rt = Runtime::new(Config::default());
    let before = ok(&rt, "s", face())["scene_hash"].clone();
    let set = json!([{"op":"shape.set","node":"face","keys":{"bump":[[0,0],[10,1]]}}]);
    let v = ok(&rt, "s", set);
    assert_ne!(v["scene_hash"], before);
    assert!(v["updated"].to_string().contains("face"), "{v:#}");
    let v = ok(&rt, "s", json!([{"op":"history.undo"}]));
    assert_eq!(v["scene_hash"], before);
}

#[test]
fn mistakes_are_explained() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "s", face());
    for (op, path, word) in [
        (
            json!({"op":"shape.set","node":"face","weights":{"bmp":1}}),
            "/ops/0/weights/bmp",
            "bump",
        ),
        (
            json!({"op":"shape.set","node":"face","weights":{"bump":3}}),
            "/ops/0/weights/bump",
            "-2..2",
        ),
        (
            json!({"op":"shape.set","node":"face","keys":{"bump":[[4,1],[2,0]]}}),
            "/ops/0/keys/bump/1/0",
            "rise",
        ),
        (
            json!({"op":"mesh.shapes","id":"x","source":"flat","shapes":{"a":[{"at":[0,0,0],"radius":1}]}}),
            "/ops/0/shapes/a/0",
            "does nothing",
        ),
    ] {
        let v = run(&rt, "s", json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{v:#}");
        assert_eq!(v["error"]["path"], path, "{v:#}");
        assert!(v["error"].to_string().contains(word), "{v:#}");
    }
    let v = ok(
        &rt,
        "s",
        json!([
        {"op":"mesh.shapes","id":"x","source":"flat","shapes":{"a":[{"at":[0,5,0],"radius":1,"move":[0,1,0]}]}}]),
    );
    assert!(v["warnings"].to_string().contains("SHAPE_MISSED"), "{v:#}");
}

/// A face on a joint: shape first, then skin. The file keeps both, and reads back the same.
#[test]
fn shapes_under_a_skin_survive_a_glb() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "s", face());
    ok(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"neck"},
            {"op":"skin.create","id":"sk","node":"face","joints":["neck"]},
            {"op":"track.set","node":"neck","path":"translation","keys":[[0,[0,0,0]],[10,[0,2,0]]]},
            {"op":"shape.set","node":"face","weights":{"wide":0.5},"keys":{"bump":[[0,0],[10,1]]}}
        ]),
    );
    near(top(&rt, "s", Some(5)), 1.2);
    near(top(&rt, "s", Some(10)), 2.4);
    let v = run(
        &rt,
        "s",
        json!([]),
        json!([{"kind":"export","format":"glb","animation":true}]),
    );
    assert_eq!(v["outputs"][0]["ok"], true, "{v:#}");
    let id = v["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
    let bytes = rt.artifact(id).unwrap().bytes;
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(&*bytes);
    let v = ok(
        &rt,
        "t",
        json!([{"op":"scene.import","format":"glb","data_base64":data}]),
    );
    assert!(!v["warnings"].to_string().contains("morph"), "{v:#}");
    for f in [None, Some(0), Some(3), Some(5), Some(10)] {
        let (a, b) = (node(&rt, "s", "face", f), node(&rt, "t", "face", f));
        for side in ["min", "max"] {
            for k in 0..3 {
                let at = |n: &Value| n["world_bounds"][side][k].as_f64().unwrap();
                near(at(&a), at(&b));
            }
        }
    }
}

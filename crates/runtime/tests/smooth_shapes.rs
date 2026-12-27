//! Lathe, tube, subdivide and sculpt through the runtime: solid results, use in booleans and
//! export, warnings, and errors that point at the field to fix.

use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Response {
    rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}))
}

fn topology(v: &Value, id: &str) -> Value {
    v["outputs"][0]["inspect"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap()["topology"]
        .clone()
}

fn vase() -> Value {
    json!({"op":"mesh.lathe","id":"vase","wall":0.004,
        "profile":[[0,0],[0.05,0],[0.05,0],[0.09,0.1],[0.03,0.22],[0.05,0.27]]})
}

fn body() -> Value {
    json!({"op":"mesh.sculpt","id":"body","mirror":"x","parts":[
        {"at":[0,0.2,0],"radius":[0.1,0.2,0.08]}, {"at":[0,0.45,0],"radius":0.09},
        {"at":[0.08,0.3,0],"to":[0.2,0.1,0],"radius":0.03},
        {"at":[0.03,0.47,0.09],"radius":0.015,"carve":true}]})
}

#[test]
fn shapes_are_solid_and_work_with_other_ops() {
    let rt = Runtime::new(Config::default());
    let r = run(
        &rt,
        json!([
            vase(), body(),
            {"op":"mesh.tube","id":"tail","path":[[0,0,0],[0.1,0.05,0],[0.2,0,0]],"radius":[0.02,0.015,0]},
            {"op":"mesh.box","id":"b","size":[1,0.4,1]},
            {"op":"mesh.subdivide","id":"seat","source":"b","levels":3,"sharp":"bottom"},
            {"op":"mesh.boolean","id":"bored","operation":"difference","base":"body",
             "tools":[{"mesh":"tail","translation":[-0.1,0.2,0]}]},
            {"op":"node.create","id":"n_vase","mesh":"vase"}, {"op":"node.create","id":"n_body","mesh":"body"},
            {"op":"node.create","id":"n_tail","mesh":"tail"}, {"op":"node.create","id":"n_seat","mesh":"seat"},
            {"op":"node.create","id":"n_bored","mesh":"bored"}]),
        json!([{"kind":"inspect"},{"kind":"export","format":"glb"}]),
    );
    assert!(r.ok, "{:?}", r.error);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let v = serde_json::to_value(r).unwrap();
    for id in ["n_vase", "n_body", "n_tail", "n_seat", "n_bored"] {
        let t = topology(&v, id);
        assert_eq!(t["closed_manifold"], true, "{id}");
        assert!(t["volume"].as_f64().unwrap() > 0.0, "{id}");
    }
    let volume = |id: &str| topology(&v, id)["volume"].as_f64().unwrap();
    assert!(volume("n_bored") < volume("n_body"));
    // Mirrored: as wide on both sides.
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let b = &nodes.iter().find(|n| n["id"] == "n_body").unwrap()["world_bounds"];
    let (lo, hi) = (b["min"][0].as_f64().unwrap(), b["max"][0].as_f64().unwrap());
    assert!((lo + hi).abs() < 0.002 && hi > 0.2, "{lo} {hi}");
}

#[test]
fn the_same_request_gives_the_same_mesh() {
    let export = || {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("smooth_shapes");
        std::fs::create_dir_all(&dir).unwrap();
        let rt = Runtime::new(Config {
            output_root: Some(dir.clone()),
            ..Config::default()
        });
        let ops = json!([body(), {"op":"node.create","id":"n","mesh":"body"}]);
        let r = run(
            &rt,
            ops,
            json!([{"kind":"export","format":"glb","path":"a.glb"}]),
        );
        assert!(r.ok, "{:?}", r.error);
        std::fs::read(dir.join("a.glb")).unwrap()
    };
    assert!(export() == export());
}

#[test]
fn risky_shapes_warn() {
    let rt = Runtime::new(Config::default());
    let r = run(
        &rt,
        json!([
            {"op":"mesh.tube","id":"t","path":[[0,0,0],[1,0,0],[1,0.1,0],[0,0.1,0]],"radius":0.2},
            {"op":"mesh.sculpt","id":"s","parts":[{"at":[0,0,0],"radius":0.5},{"at":[2,0,0],"radius":0.01}]}]),
        json!([]),
    );
    assert!(r.ok, "{:?}", r.error);
    let w = r.warnings.join("\n");
    assert!(w.contains("folds into itself"), "{w}");
    assert!(w.contains("parts {1} are thinner"), "{w}");
}

#[test]
fn errors_point_at_the_field() {
    let rt = Runtime::new(Config::default());
    for (op, path) in [
        (
            json!({"op":"mesh.lathe","id":"a","profile":[[0,0]]}),
            "/ops/0/profile",
        ),
        (
            json!({"op":"mesh.lathe","id":"a","profile":[[0,0],[-1,1]]}),
            "/ops/0/profile",
        ),
        (
            json!({"op":"mesh.lathe","id":"a","profile":[[1,0],[1,1]],"wall":2}),
            "/ops/0/wall",
        ),
        (
            json!({"op":"mesh.tube","id":"a","path":[[0,0,0],[1,0,0]],"radius":[1]}),
            "/ops/0/radius",
        ),
        (
            json!({"op":"mesh.tube","id":"a","path":[[0,0,0],[1,0,0]],"radius":0}),
            "/ops/0/radius",
        ),
        (
            json!({"op":"mesh.tube","id":"a","path":[[0,0,0],[0,0,0]],"radius":1}),
            "/ops/0/path",
        ),
        (
            json!({"op":"mesh.cushion","id":"a","square":1.5}),
            "/ops/0/square",
        ),
        (
            json!({"op":"light.point","id":"a","position":[0,1,0],"color":[1,1,1,0.5]}),
            "/ops/0/color",
        ),
        (
            json!({"op":"mesh.tube","id":"a","path":[[0,0,0],[1,0]],"radius":1}),
            "/ops/0/path",
        ),
        (
            json!({"op":"mesh.subdivide","id":"a","source":"nope"}),
            "/ops/0/source",
        ),
        (
            json!({"op":"mesh.sculpt","id":"a","parts":[]}),
            "/ops/0/parts",
        ),
        (
            json!({"op":"mesh.sculpt","id":"a","parts":[{"at":[0,0,0],"radius":[1,0,1]}]}),
            "/ops/0/parts/0/radius",
        ),
        (
            json!({"op":"mesh.sculpt","id":"a","parts":[{"at":[0,0,0],"radius":1,"to_radius":1}]}),
            "/ops/0/parts/0/to_radius",
        ),
        (
            json!({"op":"mesh.sculpt","id":"a","parts":[{"at":[0,0,0],"radius":1,"carve":true}]}),
            "/ops/0/parts/0/carve",
        ),
    ] {
        let r = run(&rt, json!([op]), json!([]));
        assert!(!r.ok, "{op}");
        assert_eq!(r.error.unwrap().path.as_deref(), Some(path), "{op}");
    }
    let r = run(&rt, json!([{"op":"mesh.revolve","id":"a"}]), json!([]));
    assert!(r
        .error
        .unwrap()
        .hint
        .unwrap_or_default()
        .contains("mesh.lathe"));
}

/// Agents write `["top","front"]` for the edge between two faces.
#[test]
fn a_pair_of_tags_is_the_edge_between_them() {
    let faces = |edges: Value| {
        let r = run(
            &Runtime::new(Config::default()),
            json!([{"op":"mesh.box","id":"b"},
                   {"op":"mesh.bevel","id":"c","source":"b","edges":edges,"width":0.1},
                   {"op":"node.create","id":"n","mesh":"c"}]),
            json!([{"kind":"inspect"}]),
        );
        assert!(r.ok, "{:?}", r.error);
        topology(&serde_json::to_value(r).unwrap(), "n")["faces"].clone()
    };
    let pair = faces(json!([["top", "front"]]));
    assert_eq!(pair, faces(json!({"between":["top","front"]})));
    assert_eq!(pair, 7);
    // At the top level a list stays a union.
    assert_eq!(faces(json!(["top", "bottom"])), 14);
}

#[test]
fn parts_of_one_object_may_overlap() {
    let severity = |parent: Value| {
        let r = run(
            &Runtime::new(Config::default()),
            json!([{"op":"mesh.sphere","id":"m","radius":0.5},
                   {"op":"node.create","id":"head","mesh":"m","translation":[0,0.5,0]},
                   {"op":"node.create","id":"eye","mesh":"m","parent":parent,"translation":[0,0.5,0.4],"scale":[0.3,0.3,0.3]}]),
            json!([{"kind":"check"}]),
        );
        let v = serde_json::to_value(r).unwrap();
        let all = v["outputs"][0]["check"]["issues"]
            .as_array()
            .unwrap()
            .clone();
        let i = all.iter().find(|i| i["code"] == "INTERSECTING").unwrap();
        i["severity"].clone()
    };
    assert_eq!(severity(Value::Null), "warning");
    // Moved a little by the parent's place, and still sunk in.
    let r = severity(json!("head"));
    assert_eq!(r, "info");
}

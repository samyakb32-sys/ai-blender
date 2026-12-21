//! Sphere, torus, cone, frustum and plane primitives through the runtime: they are
//! closed (or flat), measure right, cut cleanly in booleans, and bad sizes are errors.

use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::f64::consts::PI;

fn ok(r: Response) -> Value {
    assert!(r.ok, "{:?}", r.error);
    serde_json::to_value(r).unwrap()
}

fn node<'a>(v: &'a Value, id: &str) -> &'a Value {
    v["outputs"][0]["inspect"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap()
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs()
}

#[test]
fn primitives_are_solid_and_measure_right() {
    let rt = Runtime::new(Config::default());
    let v = ok(rt.apply_value(json!({"version":1,"scene":"p","ops":[
        {"op":"mesh.sphere","id":"ball","radius":0.5},
        {"op":"mesh.torus","id":"ring","radius":0.5,"tube":0.1,"axis":"z"},
        {"op":"mesh.cylinder","id":"cone","radius":0.5,"height":1,"top_radius":0},
        {"op":"mesh.cylinder","id":"cup","radius":0.4,"height":0.5,"top_radius":0.5,"rings":2},
        {"op":"mesh.plane","id":"floor","size":[4,2],"divisions":4},
        {"op":"node.create","id":"n_ball","mesh":"ball"}, {"op":"node.create","id":"n_ring","mesh":"ring"},
        {"op":"node.create","id":"n_cone","mesh":"cone"}, {"op":"node.create","id":"n_cup","mesh":"cup"},
        {"op":"node.create","id":"n_floor","mesh":"floor"}],
        "outputs":[{"kind":"inspect"}]})));
    let topo = |id: &str| node(&v, &format!("n_{id}"))["topology"].clone();

    let t = topo("ball");
    assert_eq!(t["closed_manifold"], true);
    assert_eq!(t["genus"], 0);
    assert!(close(
        t["volume"].as_f64().unwrap(),
        4.0 / 3.0 * PI * 0.125,
        0.02
    ));
    assert_eq!(t["tags"], json!(["surface"]));

    let t = topo("ring");
    assert_eq!(t["genus"], 1);
    assert!(close(
        t["volume"].as_f64().unwrap(),
        2.0 * PI * PI * 0.5 * 0.01,
        0.02
    ));
    // axis z: the ring stands up in the XY plane.
    let b = &node(&v, "n_ring")["world_bounds"];
    assert!(close(b["max"][2].as_f64().unwrap(), 0.1, 1e-6));
    assert!(close(b["max"][1].as_f64().unwrap(), 0.6, 1e-6));

    let t = topo("cone");
    assert_eq!(t["closed_manifold"], true);
    assert_eq!(t["tags"], json!(["bottom", "side"]));
    assert!(close(t["volume"].as_f64().unwrap(), PI * 0.25 / 3.0, 0.01));

    let t = topo("cup");
    assert_eq!(t["closed_manifold"], true);
    let want = PI * 0.5 / 3.0 * (0.16 + 0.2 + 0.25);
    assert!(close(t["volume"].as_f64().unwrap(), want, 0.01));

    let t = topo("floor");
    assert_eq!(t["faces"], 16);
    assert_eq!(t["closed_manifold"], false);
    let b = &node(&v, "n_floor")["world_bounds"];
    assert_eq!(b["min"], json!([-2.0, 0.0, -1.0]));
}

#[test]
fn sphere_cuts_a_box_cleanly() {
    let rt = Runtime::new(Config::default());
    let v = ok(rt.apply_value(json!({"version":1,"scene":"b","ops":[
        {"op":"mesh.box","id":"cube","size":[1,1,1]},
        {"op":"mesh.sphere","id":"ball","radius":0.65},
        {"op":"mesh.boolean","id":"r","operation":"intersection","base":"cube","tools":["ball"]},
        {"op":"node.create","id":"n_r","mesh":"r"}],
        "outputs":[{"kind":"inspect"}]})));
    let t = &node(&v, "n_r")["topology"];
    assert_eq!(t["closed_manifold"], true);
    let vol = t["volume"].as_f64().unwrap();
    assert!(vol > 0.8 && vol < 1.0, "rounded cube volume {vol}");
}

#[test]
fn bad_primitive_sizes_are_errors() {
    let rt = Runtime::new(Config::default());
    for (op, path) in [
        (
            json!({"op":"mesh.torus","id":"t","radius":0.2,"tube":0.3}),
            "/ops/0/tube",
        ),
        (
            json!({"op":"mesh.sphere","id":"s","rings":1}),
            "/ops/0/rings",
        ),
        (
            json!({"op":"mesh.cylinder","id":"c","top_radius":-1}),
            "/ops/0/top_radius",
        ),
        (
            json!({"op":"mesh.plane","id":"p","size":[0,1]}),
            "/ops/0/size",
        ),
    ] {
        let r = rt.apply_value(json!({"version":1,"scene":"e","ops":[op]}));
        assert!(!r.ok);
        assert_eq!(r.error.unwrap().path.as_deref(), Some(path));
    }
    let r = rt.apply_value(json!({"version":1,"scene":"e","ops":[{"op":"mesh.cone","id":"c"}]}));
    let e = r.error.unwrap();
    assert!(
        e.hint.unwrap_or_default().contains("top_radius"),
        "{}",
        e.message
    );
}

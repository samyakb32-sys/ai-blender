//! The `light.point`, `light.spot` and `light.area` ops: defaults, replacement, and bad values as errors with paths.

use engine3d_runtime::{Config, Runtime};
use serde_json::json;

#[test]
fn bad_point_light_values_are_errors() {
    let rt = Runtime::new(Config::default());
    for (op, path) in [
        (
            json!({"op":"light.point","id":"l","position":[0,1,0],"lumens":-1}),
            "/ops/0/lumens",
        ),
        (
            json!({"op":"light.point","id":"l","position":[0,1,0],"range":0}),
            "/ops/0/range",
        ),
        (
            json!({"op":"light.point","id":"l","position":[0,1,0],"color":[1,-1,1]}),
            "/ops/0/color",
        ),
        (
            json!({"op":"light.spot","id":"l","position":[0,1,0],"direction":[0,-1,0],"target":[0,0,0]}),
            "/ops/0/target",
        ),
        (
            json!({"op":"light.spot","id":"l","position":[0,1,0],"target":[0,1,0]}),
            "/ops/0/target",
        ),
        (
            json!({"op":"light.spot","id":"l","position":[0,1,0],"angle_deg":180}),
            "/ops/0/angle_deg",
        ),
        (
            json!({"op":"light.spot","id":"l","position":[0,1,0],"blend":1.5}),
            "/ops/0/blend",
        ),
        (
            json!({"op":"light.area","id":"l","position":[0,1,0],"size":[1,0]}),
            "/ops/0/size/1",
        ),
        (
            json!({"op":"light.area","id":"l","position":[0,1,0],"lumens":-1}),
            "/ops/0/lumens",
        ),
        (
            json!({"op":"light.area","id":"l","position":[0,1,0],"direction":[0,0,0]}),
            "/ops/0/direction",
        ),
        (
            json!({"op":"light.area","id":"l","position":[0,1,0],"target":[0,1,0]}),
            "/ops/0/target",
        ),
    ] {
        let r = rt.apply_value(json!({"version":1,"scene":"e","ops":[op]}));
        assert!(!r.ok);
        assert_eq!(r.error.unwrap().path.as_deref(), Some(path));
    }
}

#[test]
fn a_point_light_replaces_a_light_of_the_same_id() {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"light.directional","id":"key"},
        {"op":"light.point","id":"key","position":[0,2,0]}]}));
    assert!(r.ok, "{:?}", r.error);
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["created"], json!(["key"]), "{v:#}");
}

#[test]
fn an_area_light_can_be_aimed_inspected_and_exported() {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"mesh.box","id":"b"},
        {"op":"node.create","id":"n","mesh":"b","translation":[3,0,0]},
        {"op":"light.area","id":"w","position":[0,0,0],"size":[2,0.5],"lumens":1000},
        {"op":"constraint.look_at","id":"aim","light":"w","target":"n"}],
        "outputs":[{"kind":"inspect"},{"kind":"export","format":"glb","inline":true}]}));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v:#}");
    let l = &v["outputs"][0]["inspect"]["lights"][0];
    assert_eq!(l["kind"], "area");
    assert_eq!(l["size"], json!([2.0, 0.5]));
    assert_eq!(l["direction"], json!([1.0, 0.0, 0.0]));
    // Swapping it for a light that shines every way would break the constraint.
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"light.point","id":"w","position":[0,0,0]}]}));
    assert!(!r.ok);
}

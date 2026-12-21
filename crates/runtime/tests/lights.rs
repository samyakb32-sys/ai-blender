//! The `light.point` and `light.spot` ops: defaults, replacement, and bad values as errors with paths.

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

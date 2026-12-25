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

#[test]
fn the_sun_gets_its_light_from_its_height() {
    let rt = engine3d_runtime::Runtime::new(engine3d_runtime::Config::default());
    let glb = |up: f64, around: f64| -> serde_json::Value {
        let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
            {"op":"light.sun","id":"sun","elevation_deg":up,"azimuth_deg":around}],
            "outputs":[{"kind":"export","format":"glb"}]}));
        assert!(r.ok, "{r:?}");
        let r = serde_json::to_value(r).unwrap();
        let id = r["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
        let b = rt.artifact(id).unwrap().bytes.clone();
        let n = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
        serde_json::from_slice(&b[20..20 + n]).unwrap()
    };
    let light =
        |doc: &serde_json::Value| doc["extensions"]["KHR_lights_punctual"]["lights"][0].clone();
    let (high, low) = (light(&glb(60.0, 0.0)), light(&glb(5.0, 0.0)));
    let lux = |l: &serde_json::Value| {
        let c = |k: usize| l["color"][k].as_f64().unwrap();
        l["intensity"].as_f64().unwrap() * (0.2126 * c(0) + 0.7152 * c(1) + 0.0722 * c(2))
    };
    assert!(
        lux(&high) > 80_000.0 && lux(&low) < 35_000.0,
        "{high} {low}"
    );
    let blue = |l: &serde_json::Value| l["color"][2].as_f64().unwrap();
    assert!(blue(&high) > 0.7 && blue(&low) < 0.4, "{high} {low}");
    // Below the horizon it is dusk, but no lower than night.
    for (field, v) in [("elevation_deg", 91.0), ("elevation_deg", -19.0)] {
        let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
            {"op":"light.sun","id":"sun",field:v}],"outputs":[]}));
        let r = serde_json::to_value(r).unwrap();
        assert_eq!(r["error"]["path"], format!("/ops/0/{field}"));
    }
}

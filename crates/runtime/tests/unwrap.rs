//! Surfaces laid out flat, and the drawing of it.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

#[test]
fn says_and_draws_where_everything_is() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        json!([
            {"op":"mesh.box","id":"b","size":[0.2,0.3,0.1]},
            {"op":"mesh.unwrap","id":"u","source":"b","islands":true}
        ]),
        json!([{"kind":"export","format":"svg","mesh":"u","inline":true}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let note = v["notes"][0].as_str().unwrap();
    assert!(note.starts_with("u: 6 parts in a picture 0."), "{note}");
    for side in ["front", "back", "left", "right", "top", "bottom"] {
        assert!(note.contains(&format!(" {side} ")), "{note}");
    }
    let art = &v["outputs"][0]["artifacts"][0];
    assert_eq!(art["mime"], "image/svg+xml", "{art}");
    // The front is as large in millimetres as it is in the scene.
    let wide: f64 = {
        let from = note.find("picture ").unwrap() + 8;
        note[from..].split(' ').next().unwrap().parse().unwrap()
    };
    let front: Vec<f64> = {
        let from = note.find(" front ").unwrap() + 7;
        let list = note[from..].split(';').next().unwrap();
        list.split(' ').map(|n| n.parse().unwrap()).collect()
    };
    assert!((front[2] / 1000.0 * wide - 0.2).abs() < 0.001, "{note}");
    assert!((front[3] / 1000.0 * wide - 0.3).abs() < 0.001, "{note}");
}

#[test]
fn says_what_does_not_go_together() {
    let rt = Runtime::new(Config::default());
    let v = ask(&rt, json!([{"op":"mesh.box","id":"b"}]), json!([]));
    assert_eq!(v["ok"], true, "{v}");
    for (more, path) in [
        (json!({"islands":true,"tile":1}), "/ops/0/tile"),
        (json!({"angle_deg":0}), "/ops/0/angle_deg"),
        (json!({"stretch":1}), "/ops/0/stretch"),
        (json!({"seams":"frnt"}), "/ops/0/seams"),
    ] {
        let mut op = json!({"op":"mesh.unwrap","id":"u","source":"b"});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let v = ask(&rt, json!([op]), json!([]));
        assert_eq!(v["error"]["path"], path, "{v}");
    }
    for (out, path) in [
        (json!({"kind":"export","format":"svg"}), "/outputs/0/mesh"),
        (
            json!({"kind":"export","format":"svg","mesh":"c"}),
            "/outputs/0/mesh",
        ),
        (
            json!({"kind":"export","format":"svg","mesh":"b","solid":true}),
            "/outputs/0/solid",
        ),
        (
            json!({"kind":"export","format":"stl","mesh":"b"}),
            "/outputs/0/mesh",
        ),
        (
            json!({"kind":"export","format":"glb","mesh":"b"}),
            "/outputs/0/mesh",
        ),
    ] {
        let v = ask(&rt, json!([]), json!([out]));
        assert_eq!(v["outputs"][0]["error"]["path"], path, "{v}");
    }
}

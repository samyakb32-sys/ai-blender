//! Drawings of CAD programs as steps of a part.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(steps: Value) -> Value {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets");
    let rt = Runtime::new(Config {
        asset_root: Some(dir.into()),
        ..Config::default()
    });
    let ops = json!([{"op": "part.create", "id": "p", "steps": steps}]);
    let request = json!({"version": 1, "scene": "s", "ops": ops, "outputs": [{"kind": "inspect"}]});
    serde_json::to_value(rt.apply_value(request)).unwrap()
}

fn node(r: &Value) -> &Value {
    assert_eq!(r["ok"], true, "{r}");
    &r["outputs"][0]["inspect"]["nodes"][0]
}

fn drawing(doing: &str, layer: &str, height: f64) -> Value {
    json!({doing: "drawing", "file": "motor_plate.dxf", "layers": [layer], "height": height,
        "axis": "y", "segments": 360})
}

#[test]
fn a_plate_with_a_pocket() {
    use std::f64::consts::PI;
    let round = |r: f64| (4.0 - PI) * r * r;
    let slot = 26.0 * 7.0 + PI * 3.5 * 3.5;
    let plate = 120.0 * 70.0 - round(8.0) - PI * 121.0 - 8.0 * PI * 1.7 * 1.7 - 3.0 * slot;
    let pocket = 42.0 * 52.0 - round(5.0) - 3.0 * slot;

    let r = run(json!([drawing("add", "PLATE", 0.008)]));
    let n = node(&r);
    let t = &n["topology"];
    assert_eq!(
        (&t["closed_manifold"], &t["genus"]),
        (&json!(true), &json!(12))
    );
    let volume = t["volume"].as_f64().unwrap() * 1e9;
    assert!((volume / (plate * 8.0) - 1.0).abs() < 1e-3, "{volume}");
    // Lies flat; the motor is on the left and reads right from above.
    assert_eq!(t["tags"], json!(["bottom", "hole", "side", "top"]));
    let max = &n["world_bounds"]["max"];
    for (a, b) in [0.06, 0.004, 0.035].into_iter().enumerate() {
        assert!((max[a].as_f64().unwrap() - b).abs() < 1e-6, "{max}");
    }

    // The pocket lies on the upper half: 4 mm deep.
    let r = run(json!([
        drawing("add", "PLATE", 0.008),
        {"cut": "drawing", "file": "motor_plate.dxf", "layers": ["POCKET"], "height": 0.008,
         "axis": "y", "at": [0, 0.004, 0], "segments": 360}
    ]));
    let volume = node(&r)["topology"]["volume"].as_f64().unwrap() * 1e9;
    let want = plate * 8.0 - pocket * 4.0;
    assert!((volume / want - 1.0).abs() < 1e-3, "{volume} {want}");
}

#[test]
fn mistakes_name_their_field() {
    for (step, field, says) in [
        (drawing("add", "LID", 0.003), "layers", "`PLATE`"),
        (
            json!({"add": "drawing", "height": 1}),
            "file",
            "needs `file`",
        ),
        (
            json!({"add": "drawing", "file": "motor_plate.dxf"}),
            "height",
            "needs `height`",
        ),
        (
            json!({"add": "drawing", "file": "nope.dxf", "height": 1}),
            "file",
            "nope.dxf",
        ),
        (
            json!({"add": "drawing", "file": "bearing.step", "height": 1}),
            "file",
            "not a DXF",
        ),
        (
            json!({"add": "drawing", "file": "motor_plate.dxf", "height": 1, "unit": "ell"}),
            "unit",
            "mm, cm",
        ),
    ] {
        let r = run(json!([step]));
        let e = &r["error"];
        assert_eq!(e["path"], format!("/ops/0/steps/0/{field}"), "{e}");
        assert!(e["message"].as_str().unwrap().contains(says), "{e}");
    }
}

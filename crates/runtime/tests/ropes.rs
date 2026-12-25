//! `mesh.rope` through whole requests.

use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(ops: Value, outputs: Value) -> (Response, Value) {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    let v = serde_json::to_value(&r).unwrap();
    (r, v)
}

fn bounds(v: &Value, output: usize) -> [[f64; 3]; 2] {
    let b = &v["outputs"][output]["inspect"]["nodes"][0]["world_bounds"];
    ["min", "max"].map(|k| serde_json::from_value(b[k].clone()).unwrap_or_else(|_| panic!("{v}")))
}

fn look(frame: i64) -> Value {
    json!({"kind":"inspect","nodes":["n"],"frame":frame})
}

#[test]
fn a_rope_follows_what_it_is_tied_to() {
    let ops = json!([
        {"op":"mesh.box","id":"m","size":[0.2,0.2,0.2]},
        {"op":"node.create","id":"cart","mesh":"m","translation":[1,1,0]},
        {"op":"node.move","id":"cart","path":[[1,1,0],[3,1,0]],"from":10,"to":70},
        {"op":"mesh.rope","id":"r","a":[0,3,0],"b":{"node":"cart","at":[1,1.1,0]},"length":4,"radius":0.02,"to":90},
        {"op":"node.create","id":"n","mesh":"r"}]);
    let (r, v) = run(ops, json!([look(0), look(40), look(90)]));
    assert!(r.ok && r.warnings.is_empty(), "{v}");
    for (k, x) in [(0, 1.0), (2, 3.0)] {
        let [lo, hi] = bounds(&v, k);
        assert!(
            (hi[0] - x).abs() < 0.06 && lo[0].abs() < 0.03,
            "{k} {lo:?} {hi:?}"
        );
        assert!((hi[1] - 3.0).abs() < 0.03, "{hi:?}");
    }
    // The lowest points of the catenaries, less the radius.
    for (k, low) in [(0, 0.204), (2, 0.924)] {
        let lo = bounds(&v, k)[0][1];
        assert!((lo - (low - 0.02)).abs() < 0.03, "{k} {lo}");
    }
}

#[test]
fn chains_and_springs_are_as_long_as_they_should_be() {
    let one = |rope: Value| {
        let mut rope = rope;
        rope["op"] = json!("mesh.rope");
        rope["id"] = json!("r");
        let ops = json!([rope, {"op":"node.create","id":"n","mesh":"r"}]);
        let (r, v) = run(ops, json!([look(0)]));
        assert!(r.ok && r.warnings.is_empty(), "{v}");
        bounds(&v, 0)
    };
    let [lo, hi] = one(json!({"look":"chain","a":[0,2,0],"length":1,"radius":0.01}));
    assert!(
        (hi[1] - 2.0).abs() < 0.05 && (lo[1] - 1.0).abs() < 0.05,
        "{lo:?} {hi:?}"
    );
    // Links stand both ways: as wide in one way as in the other.
    let (x, z) = (hi[0] - lo[0], hi[2] - lo[2]);
    assert!(
        (0.055..0.075).contains(&x) && (0.055..0.075).contains(&z),
        "{x} {z}"
    );
    let [lo, hi] = one(json!({"look":"spring","a":[0,0,0],"b":[0,0,2],"coils":8,
        "coil_radius":0.1,"radius":0.01}));
    assert!(
        (hi[2] - 2.0).abs() < 0.02 && lo[2].abs() < 0.02,
        "{lo:?} {hi:?}"
    );
    assert!(
        (hi[0] - 0.11).abs() < 0.01 && (lo[1] + 0.11).abs() < 0.01,
        "{lo:?} {hi:?}"
    );
}

#[test]
fn a_rope_too_short_is_told() {
    let ops = json!([{"op":"mesh.rope","id":"r","a":[0,0,0],"b":[3,0,0],"length":2.5}]);
    let (r, v) = run(ops, json!([]));
    assert!(r.ok && r.warnings.len() == 1, "{v}");
    assert!(r.warnings[0].contains("0.500 m farther"), "{v}");
}

#[test]
fn what_cannot_be_a_rope_says_why() {
    for (rope, code, path, says) in [
        (json!({"a":[0,1,0]}), "INVALID_VALUE", "length", "one end"),
        (
            json!({"a":[0,1,0],"b":[0,1,0]}),
            "INVALID_VALUE",
            "b",
            "one place",
        ),
        (
            json!({"a":{"node":"nobody"},"length":1}),
            "UNKNOWN_NODE",
            "a/node",
            "nobody",
        ),
        (
            json!({"a":[0,1,0],"length":1,"coils":3}),
            "INVALID_VALUE",
            "coils",
            "spring",
        ),
        (
            json!({"look":"spring","a":[0,1,0],"b":[0,0,0],"length":3}),
            "INVALID_VALUE",
            "length",
            "straight",
        ),
        (
            json!({"look":"spring","a":[0,1,0]}),
            "INVALID_VALUE",
            "b",
            "both ends",
        ),
        (
            json!({"look":"chain","a":[0,9,0],"length":9,"radius":0.001}),
            "INVALID_VALUE",
            "radius",
            "links",
        ),
        (
            json!({"a":[0,1,0],"length":1,"radius":0.5}),
            "INVALID_VALUE",
            "radius",
            "quarter",
        ),
        (
            json!({"a":[0,1,0],"length":1,"to":0}),
            "INVALID_VALUE",
            "to",
            "after from",
        ),
    ] {
        let mut op = rope.clone();
        op["op"] = json!("mesh.rope");
        op["id"] = json!("r");
        let (r, v) = run(json!([op]), json!([]));
        assert!(!r.ok, "{rope}");
        let e = &v["error"];
        assert_eq!(e["code"], code, "{v}");
        assert_eq!(e["path"], format!("/ops/0/{path}"), "{v}");
        assert!(e["message"].as_str().unwrap().contains(says), "{v}");
    }
}

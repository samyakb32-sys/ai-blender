//! `mesh.tree` through the public request API.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"a","ops":ops,"outputs":outputs}));
    serde_json::to_value(r).unwrap()
}

fn bounds(rt: &Runtime, node: &str, frame: i64) -> ([f64; 3], [f64; 3]) {
    let r = ask(
        rt,
        json!([]),
        json!([{"kind":"inspect","frame":frame,"nodes":[node]}]),
    );
    let b = &r["outputs"][0]["inspect"]["nodes"][0]["world_bounds"];
    let v = |k: &str| [0, 1, 2].map(|i| b[k][i].as_f64().unwrap());
    (v("min"), v("max"))
}

#[test]
fn trees_grow_sway_and_go_into_the_file() {
    let rt = Runtime::new(Config::default());
    let r = ask(
        &rt,
        json!([
            {"op":"mesh.tree","id":"oak_m","kind":"oak","height":6,"seed":4,"detail":0.3,"wind":[12,0,0],"from":10,"to":40},
            {"op":"node.create","id":"oak","mesh":"oak_m"},
            {"op":"mesh.tree","id":"still_m","kind":"oak","height":6,"seed":4,"detail":0.3},
            {"op":"node.create","id":"still","mesh":"still_m"},
        ]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    assert_eq!(r["ok"], true, "{r}");
    let (lo, hi) = bounds(&rt, "still", 0);
    assert!(
        lo[1].abs() < 0.1 && (4.5..7.5).contains(&hi[1]),
        "{lo:?} {hi:?}"
    );
    // Blown along +X, by another amount at another time.
    let (early, late) = (bounds(&rt, "oak", 10).1, bounds(&rt, "oak", 31).1);
    assert!(early[0] > hi[0] + 0.1, "{early:?} {hi:?}");
    assert!((early[0] - late[0]).abs() > 1e-3, "{early:?} {late:?}");
}

#[test]
fn wood_and_leaves_can_be_had_apart() {
    let rt = Runtime::new(Config::default());
    let part = |id: &str, only: &str| json!({"op":"mesh.tree","id":id,"kind":"birch","seed":2,"detail":0.2,"only":only});
    let r = ask(
        &rt,
        json!([
            part("w", "wood"),
            part("l", "leaves"),
            {"op":"node.create","id":"wood","mesh":"w"},
            {"op":"node.create","id":"leaves","mesh":"l"},
        ]),
        json!([]),
    );
    assert_eq!(r["ok"], true, "{r}");
    let (wood, leaves) = (bounds(&rt, "wood", 0), bounds(&rt, "leaves", 0));
    assert!(
        wood.0[1].abs() < 0.1 && leaves.0[1] > 0.8,
        "{wood:?} {leaves:?}"
    );
    assert!((wood.1[1] - leaves.1[1]).abs() < 1.0, "{wood:?} {leaves:?}");
}

#[test]
fn mistakes_are_named() {
    let rt = Runtime::new(Config::default());
    for (op, path) in [
        (json!({"height":0}), "/ops/0/height"),
        (json!({"height":5000}), "/ops/0/height"),
        (json!({"leaves":1.5}), "/ops/0/leaves"),
        (json!({"detail":0}), "/ops/0/detail"),
        (json!({"leaf_color":[2,0,0]}), "/ops/0/leaf_color"),
        (json!({"to":30}), "/ops/0/wind"),
        (json!({"wind":[3,0,0],"from":10,"to":5}), "/ops/0/to"),
        (json!({"leaves":0,"only":"leaves"}), "/ops/0/only"),
    ] {
        let mut full = json!({"op":"mesh.tree","id":"t","kind":"bush"});
        for (k, v) in op.as_object().unwrap() {
            full[k] = v.clone();
        }
        let v = ask(&rt, json!([full]), json!([]));
        assert_eq!(v["error"]["path"], path, "{v}");
    }
}

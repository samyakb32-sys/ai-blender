//! Liquids through the public request API.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(r).unwrap()
}

fn glass() -> Vec<Value> {
    vec![
        json!({"op":"mesh.lathe","id":"glass_m","profile":[[0,0],[0.03,0],[0.03,0],[0.04,0.12]],"wall":0.003,"segments":32}),
        json!({"op":"node.create","id":"glass","mesh":"glass_m","translation":[0,0.5,0]}),
    ]
}

fn with(mut ops: Vec<Value>, more: Value) -> Value {
    ops.extend(more.as_array().unwrap().clone());
    json!(ops)
}

fn node(r: &Value, id: &str) -> Value {
    let nodes = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    nodes.iter().find(|n| n["id"] == id).unwrap().clone()
}

#[test]
fn a_glass_fills_from_a_stream() {
    let rt = Runtime::new(Config::default());
    let ops = with(
        glass(),
        json!([
            {"op":"mesh.liquid","id":"water","pour":[{"at":[0,0.68,0],"radius":0.01,"to":30}],"to":60,"detail":56},
            {"op":"node.create","id":"w","mesh":"water"}]),
    );
    let r = ask(&rt, "a", ops.clone(), json!([{"kind":"inspect"}]));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(node(&r, "w")["topology"]["moves"], json!([0, 60]));
    let at = |f: i64| {
        let r = ask(&rt, "a", json!([]), json!([{"kind":"inspect","frame":f}]));
        let w = node(&r, "w");
        (
            w["world_bounds"]["min"][1].as_f64().unwrap(),
            w["world_bounds"]["max"][1].as_f64().unwrap(),
        )
    };
    let (early, late) = (at(10), at(60));
    assert!(early.1 > 0.66, "the stream: {early:?}");
    // The lathe rounds the foot of the glass, so ask the glass where it ends.
    let foot = node(&r, "glass")["world_bounds"]["min"][1]
        .as_f64()
        .unwrap();
    assert!(
        late.0 > foot + 0.001 && late.1 < 0.575,
        "in the glass: {late:?} {foot}"
    );
    let topology = &node(&r, "w")["topology"];
    assert_eq!(topology["closed_manifold"], true, "{topology}");
    // Half a metre a second for a second, 1 cm in radius. The wall takes a little room.
    let expected = std::f64::consts::PI * 1e-4 * 0.5;
    let share = topology["volume"].as_f64().unwrap() / expected;
    assert!((0.95..1.3).contains(&share), "{share}");
    // The same again gives the same.
    let again = ask(&rt, "b", ops, json!([{"kind":"inspect"}]));
    assert_eq!(
        again["outputs"][0]["inspect"]["scene_hash"],
        r["outputs"][0]["inspect"]["scene_hash"]
    );
    let r = ask(
        &rt,
        "a",
        json!([]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    assert_eq!(r["outputs"][0]["ok"], true, "{r}");
    assert!(r.to_string().contains("cannot animate"), "{r}");
}

#[test]
fn a_glass_can_start_full_and_keep_only_its_shape_at_rest() {
    let rt = Runtime::new(Config::default());
    let ops = with(
        glass(),
        json!([
            {"op":"mesh.liquid","id":"tea","fill":[{"in":"glass","level":0.5}],"result":"settle","detail":40},
            {"op":"node.create","id":"w","mesh":"tea"}]),
    );
    let r = ask(&rt, "a", ops, json!([{"kind":"inspect"}]));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["warnings"].as_array().map_or(0, Vec::len), 0, "{r}");
    let w = node(&r, "w");
    assert!(w["topology"]["moves"].is_null());
    let (lo, hi) = (&w["world_bounds"]["min"], &w["world_bounds"]["max"]);
    assert!((hi[1].as_f64().unwrap() - 0.56).abs() < 0.006, "{w}");
    // It touches the glass and does not come out of it.
    let wide = hi[0].as_f64().unwrap() - lo[0].as_f64().unwrap();
    assert!((0.062..0.0705).contains(&wide), "{w}");
}

#[test]
fn liquids_that_cannot_be_say_why() {
    let rt = Runtime::new(Config::default());
    let base = json!({"op":"mesh.liquid","id":"x","detail":16,"to":3});
    for (field, more) in [
        ("fill", json!({})),
        ("fill/0/in", json!({"fill":[{"in":"nothing"}]})),
        ("fill/0/in", json!({"fill":[{"in":"glass","radius":1}]})),
        ("fill/0/level", json!({"fill":[{"in":"glass","level":1.5}]})),
        ("fill/0/at", json!({"fill":[{"radius":1}]})),
        ("fill/0/size", json!({"fill":[{"at":[0,1,0]}]})),
        (
            "fill/0/size",
            json!({"fill":[{"at":[0,1,0],"size":[1,0,1]}]}),
        ),
        ("pour/0/radius", json!({"pour":[{"at":[0,1,0],"radius":0}]})),
        (
            "pour/0/velocity",
            json!({"pour":[{"at":[0,1,0],"radius":1,"velocity":[0,0,0]}]}),
        ),
        (
            "pour/0/to",
            json!({"pour":[{"at":[0,1,0],"radius":1,"from":5,"to":5}]}),
        ),
        ("detail", json!({"fill":[{"in":"glass"}],"detail":500})),
        ("walls", json!({"fill":[{"in":"glass"}],"walls":true})),
        (
            "within",
            json!({"fill":[{"in":"glass"}],"within":{"min":[0,0,0],"max":[0,1,1]}}),
        ),
        ("to", json!({"fill":[{"in":"glass"}],"to":100000})),
        ("to", json!({"fill":[{"in":"glass"}],"result":"settle"})),
        ("viscosity", json!({"fill":[{"in":"glass"}],"viscosity":-1})),
    ] {
        let mut op = base.clone();
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let r = ask(&rt, "a", with(glass(), json!([op])), json!([]));
        assert_eq!(r["ok"], false, "{field}");
        assert_eq!(r["error"]["path"], format!("/ops/2/{field}"), "{r}");
    }
    // A plate turned over holds nothing.
    let mut ops = glass();
    ops[1]["rotation_euler_deg"] = json!([180, 0, 0]);
    let op = json!([{"op":"mesh.liquid","id":"x","fill":[{"in":"glass"}],"to":3,"detail":32}]);
    let r = ask(&rt, "a", with(ops, op), json!([]));
    assert_eq!(r["error"]["path"], "/ops/2/fill", "{r}");
}

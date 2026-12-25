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

fn floating(floats: Value, more: Value) -> Value {
    let mut op = json!({"op":"mesh.liquid","id":"water","fill":[{"at":[0,0.1,0],"size":[0.6,0.2,0.4]}],
        "within":{"min":[-0.3,0,-0.2],"max":[0.3,0.45,0.2]},"walls":true,"detail":24,"to":40,
        "floats":floats});
    for (k, v) in more.as_object().unwrap() {
        op[k] = v.clone();
    }
    json!([{"op":"mesh.box","id":"block","size":[0.14,0.1,0.14]},
        {"op":"mesh.plane","id":"sheet","size":[0.1,0.1]},
        {"op":"node.create","id":"cork","mesh":"block","translation":[-0.14,0.27,0]},
        {"op":"node.create","id":"stone","mesh":"block","translation":[0.14,0.27,0]},
        {"op":"node.create","id":"leaf","mesh":"sheet","translation":[0,0.3,0]}, op])
}

#[test]
fn some_things_float_and_some_sink() {
    let height = |r: &Runtime, id: &str, f: i64| {
        let v = ask(
            r,
            "s",
            json!([]),
            json!([{"kind":"inspect","nodes":[id],"frame":f}]),
        );
        node(&v, id)["world_bounds"]["min"][1].as_f64().unwrap()
    };
    let r = Runtime::new(Config::default());
    let ops = floating(
        json!([{"node":"cork","density":250},{"node":"stone","density":2600}]),
        json!({}),
    );
    let v = ask(&r, "s", ops.clone(), json!([]));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["warnings"], json!([]), "{v}");
    assert!((height(&r, "cork", 0) - 0.22).abs() < 1e-3);
    let (cork, stone) = (height(&r, "cork", 40), height(&r, "stone", 40));
    assert!((0.12..0.21).contains(&cork), "{cork}");
    assert!(stone < 0.03, "{stone}");
    let again = ask(&Runtime::new(Config::default()), "s", ops, json!([]));
    assert_eq!(again["scene_hash"], v["scene_hash"]);

    // At rest: the node just stands there.
    let r = Runtime::new(Config::default());
    let ops = json!({"result":"settle","to":null,"solids":[]});
    let v = ask(&r, "s", floating(json!(["cork"]), ops), json!([]));
    assert_eq!(v["ok"], true, "{v}");
    let cork = height(&r, "cork", 0);
    assert!((0.1..0.19).contains(&cork), "half under: {cork}");
}

#[test]
fn floats_that_cannot_be_say_why() {
    for (floats, path, says) in [
        (json!(["leaf"]), "floats/0", "closed"),
        (json!(["gone"]), "floats/0", "gone"),
        (
            json!(["cork",{"node":"stone","soft":"jelly"}]),
            "floats/1/soft",
            "soft",
        ),
        (
            json!([{"node":"cork","density":-1}]),
            "floats/0/density",
            "density",
        ),
    ] {
        let r = Runtime::new(Config::default());
        let v = ask(&r, "s", floating(floats, json!({})), json!([]));
        assert_eq!(v["error"]["path"], format!("/ops/5/{path}"), "{v}");
        assert!(v["error"].to_string().contains(says), "{v}");
    }
}

#[test]
fn foam_is_a_mesh_of_its_own() {
    let rt = Runtime::new(Config::default());
    let sea = |size: Value, foam: Value| {
        json!([{"op":"mesh.liquid","id":"sea","fill":[{"at":[0.3,0.5,0.25],"size":size}],"to":20,"foam":foam,
                "within":{"min":[0,0,0],"max":[1.6,1.6,0.5]},"walls":true,"detail":32},
               {"op":"node.create","id":"w","mesh":"sea"},
               {"op":"node.create","id":"f","mesh":"sea_foam"}])
    };
    let r = ask(
        &rt,
        "a",
        sea(json!([0.6, 1, 0.5]), json!(1)),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["warnings"], json!([]));
    assert_eq!(node(&r, "f")["topology"]["moves"], json!([0, 20]));
    let r = ask(
        &rt,
        "a",
        json!([]),
        json!([{"kind":"inspect","nodes":["f"],"frame":20}]),
    );
    let b = &node(&r, "f")["world_bounds"];
    let at = |k: &str, i: usize| b[k][i].as_f64().unwrap();
    assert!(at("max", 0) - at("min", 0) > 0.5, "{b}");
    assert!(at("min", 1) > -0.05 && at("max", 0) < 1.65, "{b}");
    // Hardly any motion: a mesh that shows nothing, and a word about it.
    let r = ask(&rt, "b", sea(json!([4, 0.1, 4]), json!(1)), json!([]));
    assert_eq!(r["ok"], true, "{r}");
    // None asked for, none made.
    let r = ask(&rt, "c", sea(json!([0.6, 1, 0.5]), json!(0)), json!([]));
    assert_eq!(r["error"]["path"], "/ops/2/mesh", "{r}");
    let one = |more: Value| {
        let mut op =
            json!({"op":"mesh.liquid","id":"s","fill":[{"at":[0,1,0],"radius":0.2}],"foam":1});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let ops = json!([{"op":"mesh.box","id":"s_foam","size":[1,1,1]}, op]);
        ask(&rt, "d", ops, json!([]))["error"].clone()
    };
    assert_eq!(one(json!({}))["code"], "DUPLICATE_ID");
    assert_eq!(
        one(json!({"id":"t","result":"settle"}))["path"],
        "/ops/1/foam"
    );
    assert_eq!(one(json!({"id":"t","foam":5}))["path"], "/ops/1/foam");
}
